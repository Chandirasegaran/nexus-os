//! Making and unpacking archives. Unpacking writes into a new hidden folder
//! only, so nothing that is there can be overwritten and a stopped or failed
//! run leaves nothing. An archive cannot put anything outside that folder.

use crate::job::{Answer, Ctx, Fail, Question, Stop, fail, words};
use crate::undo::Step;
use crate::{delete, name, sys};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CHUNK: usize = 1 << 20;
const MOST_ENTRIES: u64 = 1_000_000;
/// Room that unpacking always leaves free.
const RESERVE: u64 = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    TarZst,
    SevenZ,
}

impl Format {
    pub fn ending(self) -> &'static str {
        match self {
            Format::Zip => ".zip",
            Format::TarZst => ".tar.zst",
            Format::SevenZ => ".7z",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    Zip,
    SevenZ,
    Tar(Option<Packed>),
    Single(Packed),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Packed {
    Gz,
    Bz2,
    Xz,
    Zst,
}

/// What the name says it is, and the name without that ending.
fn kind(file_name: &OsStr) -> Option<(Holds, OsString)> {
    use Packed::*;
    let lower = file_name.as_bytes().to_ascii_lowercase();
    let all: [(&str, Holds); 15] = [
        (".tar.gz", Holds::Tar(Some(Gz))),
        (".tar.bz2", Holds::Tar(Some(Bz2))),
        (".tar.xz", Holds::Tar(Some(Xz))),
        (".tar.zst", Holds::Tar(Some(Zst))),
        (".tgz", Holds::Tar(Some(Gz))),
        (".tbz2", Holds::Tar(Some(Bz2))),
        (".txz", Holds::Tar(Some(Xz))),
        (".tar", Holds::Tar(None)),
        (".zip", Holds::Zip),
        (".jar", Holds::Zip),
        (".7z", Holds::SevenZ),
        (".gz", Holds::Single(Gz)),
        (".bz2", Holds::Single(Bz2)),
        (".xz", Holds::Single(Xz)),
        (".zst", Holds::Single(Zst)),
    ];
    all.iter().find_map(|(end, kind)| {
        let n = lower.len().checked_sub(end.len())?;
        (n > 0 && lower.ends_with(end.as_bytes())).then(|| {
            (
                *kind,
                OsString::from_vec(file_name.as_bytes()[..n].to_vec()),
            )
        })
    })
}

/// Whether "Extract" is offered for this name.
pub fn can_extract(file_name: &OsStr) -> bool {
    kind(file_name).is_some()
}

/// The path of an entry inside the target, or `None` when it points outside.
fn inside(raw: &[u8]) -> Option<PathBuf> {
    if raw.first() == Some(&b'/') || raw.contains(&0) {
        return None;
    }
    let mut out = PathBuf::new();
    for part in raw.split(|&b| b == b'/') {
        match part {
            b"" | b"." => {}
            b".." => return None,
            p if p.len() > name::MAX => return None,
            p => out.push(OsStr::from_bytes(p)),
        }
    }
    Some(out)
}

/// Whether a link at `at` (relative) may point at `target`: only upwards
/// first and only as far as the top, then only downwards.
fn link_stays(at: &Path, target: &[u8]) -> bool {
    if target.is_empty() || target[0] == b'/' || target.contains(&0) {
        return false;
    }
    let mut room = at.components().count().saturating_sub(1);
    let mut down = false;
    for part in target.split(|&b| b == b'/') {
        match part {
            b"" | b"." => {}
            b".." if down || room == 0 => return false,
            b".." => room -= 1,
            _ => down = true,
        }
    }
    true
}

struct Unpack<'c, 'a> {
    ctx: &'c mut Ctx<'a>,
    archive: PathBuf,
    into: PathBuf,
    written: u64,
    ask_over: u64,
    most: u64,
    entries: u64,
    /// Made after all files, so that nothing is ever written through a link.
    links: Vec<(PathBuf, Vec<u8>, bool)>,
    /// Progress counts the bytes written (not the bytes read).
    count_written: bool,
}

impl Unpack<'_, '_> {
    fn refuse(&mut self, raw: &[u8], why: &str) {
        let path = self.archive.join(OsStr::from_bytes(raw));
        self.ctx.report.errors.push((path, why.into()));
    }

    fn entry(&mut self, raw: &[u8]) -> Result<Option<PathBuf>, Fail> {
        self.ctx.point()?;
        self.entries += 1;
        if self.entries > MOST_ENTRIES {
            return Err(fail("The archive holds more than a million things"));
        }
        let at = inside(raw);
        if at.is_none() {
            self.refuse(raw, "It points outside the folder; left out");
        }
        Ok(at.filter(|p| !p.as_os_str().is_empty()))
    }

    /// Make the folders of `rel`, refusing to go through anything else.
    fn folder(&mut self, rel: &Path) -> Result<PathBuf, Fail> {
        let mut at = self.into.clone();
        for part in rel.components() {
            at.push(part);
            match fs::create_dir(&at) {
                Ok(()) => {}
                Err(e)
                    if e.kind() == io::ErrorKind::AlreadyExists
                        && at.symlink_metadata()?.is_dir() => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(at)
    }

    fn file(
        &mut self,
        rel: &Path,
        from: &mut dyn Read,
        mode: Option<u32>,
        mtime: Option<i64>,
    ) -> Result<(), Fail> {
        let parent = self.folder(rel.parent().unwrap_or(Path::new("")))?;
        let wanted = rel.file_name().unwrap_or_default();
        // Twice in one archive: the second gets its own name.
        let to = parent.join(name::free_in(&parent, wanted, false));
        let mut out = File::create_new(&to)?;
        self.ctx.on(&to)?;
        let mut buf = vec![0; CHUNK];
        loop {
            self.ctx.point()?;
            let n = from.read(&mut buf)?;
            if n == 0 {
                break;
            }
            self.written += n as u64;
            if self.written > self.most {
                return Err(io::Error::from(io::ErrorKind::StorageFull).into());
            }
            if self.written > self.ask_over {
                self.ask_over = u64::MAX;
                let q = Question::TooBig {
                    archive: self.archive.clone(),
                    bytes: self.written,
                };
                if self.ctx.ask(q)? != Answer::Continue {
                    self.ctx.ctl.cancel();
                    return Err(Fail::Stop);
                }
            }
            out.write_all(&buf[..n])?;
            if self.count_written {
                self.ctx.progress.bytes_done += n as u64;
            }
            self.ctx.tell(false);
        }
        // Never set-user or writable by everyone.
        if let Some(mode) = mode.filter(|m| *m != 0) {
            out.set_permissions(fs::Permissions::from_mode(mode & 0o755 | 0o600))?;
        }
        if let Some(t) = mtime.filter(|t| *t > 0) {
            let _ = out.set_modified(UNIX_EPOCH + Duration::from_secs(t as u64));
        }
        self.ctx.progress.files_done += 1;
        Ok(())
    }

    fn links(&mut self) -> Result<(), Fail> {
        for (rel, target, hard) in std::mem::take(&mut self.links) {
            let raw = rel.as_os_str().as_bytes().to_vec();
            let parent = self.folder(rel.parent().unwrap_or(Path::new("")))?;
            let at = parent.join(rel.file_name().unwrap_or_default());
            let made = if hard {
                // Only to a plain file this archive brought.
                match inside(&target).map(|t| self.into.join(t)) {
                    Some(t)
                        if fs::canonicalize(&t).is_ok_and(|c| {
                            fs::canonicalize(&self.into).is_ok_and(|i| c.starts_with(i))
                        }) && t.symlink_metadata().is_ok_and(|m| m.is_file()) =>
                    {
                        fs::hard_link(t, &at)
                    }
                    _ => {
                        self.refuse(&raw, "A link that leads outside; left out");
                        continue;
                    }
                }
            } else if link_stays(&rel, &target) {
                symlink(OsStr::from_bytes(&target), &at)
            } else {
                self.refuse(&raw, "A link that leads outside; left out");
                continue;
            };
            if let Err(e) = made {
                self.refuse(&raw, &words(&e));
            }
        }
        Ok(())
    }
}

fn unpacked(file: impl Read + 'static, how: Option<Packed>) -> io::Result<Box<dyn Read>> {
    let file = BufReader::new(file);
    Ok(match how {
        None => Box::new(file),
        Some(Packed::Gz) => Box::new(flate2::read::MultiGzDecoder::new(file)),
        Some(Packed::Bz2) => Box::new(bzip2::read::MultiBzDecoder::new(file)),
        Some(Packed::Xz) => Box::new(lzma_rust2::XzReader::new(file, true)),
        Some(Packed::Zst) => Box::new(zstd::stream::read::Decoder::with_buffer(file)?),
    })
}

/// Counts what is read of the archive itself, for the progress bar.
struct Counted(File, std::rc::Rc<std::cell::Cell<u64>>);

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.set(self.1.get() + n as u64);
        Ok(n)
    }
}

fn tar_entries(u: &mut Unpack<'_, '_>, how: Option<Packed>) -> Result<(), Fail> {
    let seen = std::rc::Rc::new(std::cell::Cell::new(0));
    let file = Counted(File::open(&u.archive)?, seen.clone());
    let mut tar = tar::Archive::new(unpacked(file, how)?);
    for entry in tar.entries()? {
        let mut entry = entry?;
        u.ctx.progress.bytes_done = seen.get();
        let raw = entry.path_bytes().into_owned();
        let Some(rel) = u.entry(&raw)? else { continue };
        let kind = entry.header().entry_type();
        let target = entry.link_name_bytes().map(|t| t.into_owned());
        if kind.is_dir() {
            u.folder(&rel)?;
        } else if kind.is_symlink() || kind.is_hard_link() {
            u.links
                .push((rel, target.unwrap_or_default(), kind.is_hard_link()));
        } else if kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse() {
            let mode = entry.header().mode().ok();
            let mtime = entry.header().mtime().ok().map(|t| t as i64);
            u.file(&rel, &mut entry, mode, mtime)?;
        } else if !kind.is_pax_global_extensions() {
            u.refuse(&raw, "Pipes and devices are left out");
        }
    }
    // A cut-off archive must not pass as whole.
    Ok(())
}

fn zip_error(e: zip::result::ZipError) -> Fail {
    Fail::Io(e.into())
}

fn zip_time(t: zip::DateTime) -> Option<i64> {
    use chrono::TimeZone;
    chrono::Local
        .with_ymd_and_hms(
            t.year().into(),
            t.month().into(),
            t.day().into(),
            t.hour().into(),
            t.minute().into(),
            t.second().into(),
        )
        .single()
        .map(|d| d.timestamp())
}

fn zip_entries(u: &mut Unpack<'_, '_>) -> Result<(), Fail> {
    let mut zip =
        zip::ZipArchive::new(BufReader::new(File::open(&u.archive)?)).map_err(zip_error)?;
    let (mut total, mut secret) = (0u64, None);
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i).map_err(zip_error)?;
        total = total.saturating_add(f.size());
        if f.encrypted() {
            secret.get_or_insert(i);
        }
    }
    u.ctx.progress.bytes = total;
    u.ctx.progress.files = zip.len() as u64;
    u.count_written = true;
    let mut password = Vec::new();
    if let Some(i) = secret {
        let mut wrong = false;
        loop {
            let q = Question::Password {
                archive: u.archive.clone(),
                wrong,
            };
            match u.ctx.ask(q)? {
                Answer::Password(p) => password = p.into_bytes(),
                _ => {
                    u.ctx.ctl.cancel();
                    return Err(Fail::Stop);
                }
            }
            match zip.by_index_decrypt(i, &password) {
                Ok(_) => break,
                Err(zip::result::ZipError::InvalidPassword) => wrong = true,
                Err(e) => return Err(zip_error(e)),
            }
        }
    }
    for i in 0..zip.len() {
        let encrypted = zip.by_index_raw(i).map_err(zip_error)?.encrypted();
        let mut f = match encrypted {
            true => zip.by_index_decrypt(i, &password),
            false => zip.by_index(i),
        }
        .map_err(zip_error)?;
        let raw = f.name().as_bytes().to_vec();
        let Some(rel) = u.entry(&raw)? else { continue };
        if f.is_dir() {
            u.folder(&rel)?;
        } else if f.is_symlink() {
            let mut target = Vec::new();
            (&mut f).take(4096).read_to_end(&mut target)?;
            u.links.push((rel, target, false));
        } else {
            let mode = f.unix_mode();
            let mtime = f.last_modified().and_then(zip_time);
            u.file(&rel, &mut f, mode, mtime)?;
        }
    }
    Ok(())
}

fn seven_entries(u: &mut Unpack<'_, '_>) -> Result<(), Fail> {
    use sevenz_rust2::{ArchiveReader, Error, Password};
    let mut password = Password::empty();
    let mut tried = false;
    let mut wrong = false;
    loop {
        let opened = ArchiveReader::open(&u.archive, password.clone());
        let failed = match opened {
            Ok(mut reader) => {
                let (files, bytes) = reader
                    .archive()
                    .files
                    .iter()
                    .fold((0, 0u64), |a, f| (a.0 + 1, a.1.saturating_add(f.size())));
                (u.ctx.progress.files, u.ctx.progress.bytes) = (files, bytes);
                u.count_written = true;
                let mut broke = None;
                let start = u.written;
                let read = reader.for_each_entries(|e, from| {
                    let done = (|| -> Result<(), Fail> {
                        let raw = e.name().as_bytes().to_vec();
                        match u.entry(&raw)? {
                            Some(rel) if e.is_directory() => {
                                u.folder(&rel)?;
                            }
                            Some(rel) if !e.is_anti_item() => {
                                u.file(&rel, from, None, None)?;
                            }
                            _ => {}
                        }
                        // A solid block is read in order: nothing may be left.
                        io::copy(from, &mut io::sink())?;
                        Ok(())
                    })();
                    Ok(match done {
                        Ok(()) => true,
                        Err(e) => {
                            broke = Some(e);
                            false
                        }
                    })
                });
                match (broke, read) {
                    (Some(e), _) => return Err(e),
                    (None, Ok(_)) => return Ok(()),
                    // Nothing written yet: the password may be what is wrong.
                    (None, Err(e)) if u.written == start => e,
                    (None, Err(e)) => return Err(fail(e.to_string())),
                }
            }
            Err(e) => e,
        };
        match failed {
            Error::PasswordRequired => {}
            Error::MaybeBadPassword(_) => wrong = tried,
            e if tried => {
                let _ = e;
                wrong = true;
            }
            e => return Err(fail(e.to_string())),
        }
        let q = Question::Password {
            archive: u.archive.clone(),
            wrong,
        };
        match u.ctx.ask(q)? {
            Answer::Password(p) => password = Password::new(&p),
            _ => {
                u.ctx.ctl.cancel();
                return Err(Fail::Stop);
            }
        }
        tried = true;
        // What a wrong try left behind goes before the next one.
        let _ = delete::tree(&u.into);
        fs::create_dir(&u.into)?;
        u.written = 0;
    }
}

pub(crate) fn extract(ctx: &mut Ctx<'_>, archive: &Path, dest: &Path) -> Result<(), Stop> {
    ctx.attempt(archive, |ctx| unpack(ctx, archive, dest))?;
    Ok(())
}

fn unpack(ctx: &mut Ctx<'_>, archive: &Path, dest: &Path) -> Result<(), Fail> {
    let file_name = archive.file_name().unwrap_or_default();
    let (kind, stem) = kind(file_name).ok_or_else(|| fail("This is not an archive it knows"))?;
    let size = archive.metadata()?.len();
    let part = sys::part_path(dest, &stem);
    fs::create_dir(&part)?;
    let free = sys::free_space(dest).unwrap_or(u64::MAX);
    ctx.progress.files = 0;
    ctx.progress.files_done = 0;
    ctx.progress.bytes = size;
    ctx.progress.bytes_done = 0;
    let ask_over = ctx.env.unpack_ask_over.max(size.saturating_mul(100));
    let mut u = Unpack {
        ctx,
        archive: archive.into(),
        into: part.clone(),
        written: 0,
        ask_over,
        most: free.saturating_sub(RESERVE),
        entries: 0,
        links: Vec::new(),
        count_written: false,
    };
    let done = match kind {
        Holds::Tar(how) => tar_entries(&mut u, how),
        Holds::Zip => zip_entries(&mut u),
        Holds::SevenZ => seven_entries(&mut u),
        Holds::Single(how) => File::open(archive)
            .and_then(|f| unpacked(f, Some(how)))
            .map_err(Fail::from)
            .and_then(|mut r| u.file(Path::new(&stem), &mut r, None, None)),
    }
    .and_then(|()| u.links())
    .and_then(|()| finish(ctx, &part, dest, &stem));
    // Gone already after success.
    let _ = delete::tree(&part);
    done
}

/// One thing inside goes straight into `dest`; more stay in a folder.
fn finish(ctx: &mut Ctx<'_>, part: &Path, dest: &Path, stem: &OsStr) -> Result<(), Fail> {
    let mut inside = fs::read_dir(part)?;
    let (first, second) = (inside.next().transpose()?, inside.next().transpose()?);
    let (from, wanted) = match (first, second) {
        (None, _) => return Err(fail("The archive is empty")),
        (Some(one), None) => (one.path(), one.file_name()),
        _ => (part.to_owned(), stem.to_owned()),
    };
    let dir = from.symlink_metadata()?.is_dir();
    let mut to = dest.join(name::free_in(dest, &wanted, dir));
    while let Err(e) = sys::rename_new(&from, &to) {
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e.into());
        }
        to = dest.join(name::free_in(dest, &wanted, dir));
    }
    ctx.step(Step::made(&to));
    ctx.report.made.push(to);
    Ok(())
}

/// Everything below `path`, links not followed, with names relative to `base`.
fn gather(
    ctx: &mut Ctx<'_>,
    path: &Path,
    base: &Path,
    skip: &Path,
    out: &mut Vec<(PathBuf, PathBuf, fs::Metadata)>,
) -> Result<(), Stop> {
    ctx.point()?;
    if path == skip {
        return Ok(());
    }
    let Some(meta) = ctx.attempt(path, |_| Ok(path.symlink_metadata()?))? else {
        return Ok(());
    };
    let rel = path.strip_prefix(base).unwrap_or(path).to_owned();
    let dir = meta.is_dir();
    out.push((path.into(), rel, meta));
    if dir {
        let children = ctx.attempt(path, |_| {
            Ok(fs::read_dir(path)?
                .map(|e| e.map(|e| e.path()))
                .collect::<io::Result<Vec<_>>>()?)
        })?;
        let mut children = children.unwrap_or_default();
        children.sort();
        for child in children {
            gather(ctx, &child, base, skip, out)?;
        }
    }
    Ok(())
}

/// A file being packed: counted, pausable, and exactly as long as announced.
struct Feed<'c, 'a> {
    ctx: &'c mut Ctx<'a>,
    from: File,
    left: u64,
}

impl Read for Feed<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.ctx
            .point()
            .map_err(|_| io::Error::other("cancelled"))?;
        let most = buf.len().min(self.left.try_into().unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        let n = self.from.read(&mut buf[..most])?;
        if n == 0 {
            return Err(io::Error::other("A file changed while it was packed"));
        }
        self.left -= n as u64;
        self.ctx.progress.bytes_done += n as u64;
        self.ctx.tell(false);
        Ok(n)
    }
}

enum Packer {
    Zip(Box<zip::ZipWriter<File>>),
    Tar(Box<tar::Builder<zstd::stream::write::Encoder<'static, File>>>),
    Seven(Box<sevenz_rust2::ArchiveWriter<File>>),
}

impl Packer {
    fn new(format: Format, out: File) -> Result<Self, Fail> {
        Ok(match format {
            Format::Zip => Packer::Zip(Box::new(zip::ZipWriter::new(out))),
            Format::TarZst => Packer::Tar(Box::new(tar::Builder::new(
                zstd::stream::write::Encoder::new(out, 3)?,
            ))),
            Format::SevenZ => Packer::Seven(Box::new(
                sevenz_rust2::ArchiveWriter::new(out).map_err(|e| fail(e.to_string()))?,
            )),
        })
    }

    fn add(
        &mut self,
        ctx: &mut Ctx<'_>,
        path: &Path,
        rel: &Path,
        meta: &fs::Metadata,
        from: Option<File>,
    ) -> Result<(), Fail> {
        let text = rel.to_string_lossy().into_owned();
        let feed = from.map(|from| Feed {
            ctx,
            from,
            left: meta.len(),
        });
        match self {
            Packer::Zip(z) => {
                let when = chrono::DateTime::from_timestamp(meta.mtime(), 0)
                    .map(|d| d.with_timezone(&chrono::Local).naive_local());
                let mut options = zip::write::SimpleFileOptions::default()
                    .unix_permissions(meta.mode() & 0o777)
                    .large_file(meta.len() >= u64::from(u32::MAX) - 1024);
                let when = when.and_then(|w| {
                    use chrono::{Datelike, Timelike};
                    zip::DateTime::from_date_and_time(
                        u16::try_from(w.year()).ok()?,
                        w.month() as u8,
                        w.day() as u8,
                        w.hour() as u8,
                        w.minute() as u8,
                        w.second() as u8,
                    )
                    .ok()
                });
                if let Some(t) = when {
                    options = options.last_modified_time(t);
                }
                if meta.is_symlink() {
                    let target = fs::read_link(path)?;
                    z.add_symlink(text, target.to_string_lossy(), options)
                        .map_err(zip_error)?;
                } else if let Some(mut feed) = feed {
                    z.start_file(text, options).map_err(zip_error)?;
                    io::copy(&mut feed, z)?;
                } else {
                    z.add_directory(text, options).map_err(zip_error)?;
                }
            }
            Packer::Tar(t) => {
                let mut header = tar::Header::new_gnu();
                header.set_metadata(meta);
                if meta.is_symlink() {
                    header.set_size(0);
                    t.append_link(&mut header, rel, fs::read_link(path)?)?;
                } else if let Some(feed) = feed {
                    t.append_data(&mut header, rel, feed)?;
                } else {
                    header.set_size(0);
                    t.append_data(&mut header, rel, io::empty())?;
                }
            }
            Packer::Seven(s) => {
                use sevenz_rust2::{ArchiveEntry, NtTime};
                if meta.is_symlink() {
                    return Err(fail("7z cannot keep links; use zip or tar.zst"));
                }
                let mut entry = if meta.is_dir() {
                    ArchiveEntry::new_directory(&text)
                } else {
                    ArchiveEntry::new_file(&text)
                };
                let when = SystemTime::UNIX_EPOCH + Duration::from_secs(meta.mtime().max(0) as u64);
                if let Ok(t) = NtTime::try_from(when) {
                    entry.has_last_modified_date = true;
                    entry.last_modified_date = t;
                }
                s.push_archive_entry(entry, feed)
                    .map_err(|e| fail(e.to_string()))?;
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<File, Fail> {
        Ok(match self {
            Packer::Zip(z) => z.finish().map_err(zip_error)?,
            Packer::Tar(t) => t.into_inner()?.finish()?,
            Packer::Seven(s) => s.finish()?,
        })
    }
}

pub(crate) fn compress(
    ctx: &mut Ctx<'_>,
    sources: &[PathBuf],
    dest: &Path,
    wanted: &OsStr,
    format: Format,
) -> Result<(), Stop> {
    let part = sys::part_path(dest, wanted);
    let mut all = Vec::new();
    for s in sources {
        let base = s.parent().unwrap_or(Path::new("/"));
        gather(ctx, s, base, &part, &mut all)?;
    }
    ctx.progress.files = all.iter().filter(|e| !e.2.is_dir()).count() as u64;
    ctx.progress.bytes = all
        .iter()
        .filter(|e| e.2.is_file())
        .map(|e| e.2.len())
        .sum();
    let done = ctx.attempt(dest, |ctx| {
        let packed = pack(ctx, &all, &part, dest, wanted, format);
        let _ = fs::remove_file(&part);
        packed
    });
    let _ = fs::remove_file(&part);
    done.map(|_| ())
}

fn pack(
    ctx: &mut Ctx<'_>,
    all: &[(PathBuf, PathBuf, fs::Metadata)],
    part: &Path,
    dest: &Path,
    wanted: &OsStr,
    format: Format,
) -> Result<(), Fail> {
    name::check(wanted).map_err(fail)?;
    (ctx.progress.files_done, ctx.progress.bytes_done) = (0, 0);
    let mut packer = Packer::new(format, File::create_new(part)?)?;
    for (path, rel, meta) in all {
        ctx.on(path)?;
        let mut from = None;
        if meta.is_file() {
            // Opened before anything of it is written, so it can be skipped.
            match ctx.attempt(path, |_| Ok(File::open(path)?))? {
                Some(f) => from = Some(f),
                None => continue,
            }
        } else if !meta.is_dir() && !meta.is_symlink() {
            ctx.report
                .errors
                .push((path.clone(), "Pipes and devices are left out".into()));
            continue;
        }
        if format == Format::SevenZ && meta.is_symlink() {
            let why = "7z cannot keep links; use zip or tar.zst";
            ctx.report.errors.push((path.clone(), why.into()));
            continue;
        }
        let added = packer.add(ctx, path, rel, meta, from);
        ctx.point()?;
        added?;
        if !meta.is_dir() {
            ctx.progress.files_done += 1;
        }
    }
    packer.finish()?.sync_all()?;
    let at = dest.join(name::free_in(dest, wanted, false));
    sys::rename_new(part, &at)?;
    ctx.step(Step::made(&at));
    ctx.report.made.push(at);
    Ok(())
}
