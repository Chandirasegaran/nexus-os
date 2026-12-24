//! Safe unpacking into a hidden partial folder, then controlled placement with overwrite policy.

use super::formats::{self, Holds, Packed, ToolKind};
use super::list::unpacked;
use super::place;
use super::safety::{
    self, ReadSeek, SplitReader, inside, link_stays, safe_file_mode, zip_error, zip_time,
};
use super::tools;
use crate::job::{Answer, Ctx, Fail, Question, Stop, fail, words};
use crate::{delete, name, sys};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

const CHUNK: usize = 1 << 20;
const MOST_ENTRIES: u64 = 1_000_000;
const RESERVE: u64 = 64 << 20;
pub(crate) const RAR_LOCKED: &str = "This RAR is locked with a password. The free RAR tool \
     would show the password to other programs, so it is not opened here.";

pub(crate) struct Unpack<'c, 'a> {
    pub ctx: &'c mut Ctx<'a>,
    pub archive: PathBuf,
    pub volumes: Vec<PathBuf>,
    pub into: PathBuf,
    pub written: u64,
    pub ask_over: u64,
    pub most: u64,
    pub entries: u64,
    pub links: Vec<(PathBuf, Vec<u8>, bool)>,
    pub count_written: bool,
    pub only: Option<HashSet<PathBuf>>,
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
        if at.is_none() && self.only.is_none() {
            self.refuse(raw, "It points outside the folder; left out");
        }
        Ok(at
            .filter(|p| !p.as_os_str().is_empty())
            .filter(|p| {
                let only = self.only.as_ref();
                only.is_none_or(|o| p.ancestors().any(|a| o.contains(a)))
            })
            .filter(|p| formats::passes_filters(p, &self.ctx.pack.include, &self.ctx.pack.exclude)))
    }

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
    ) -> Result<u64, Fail> {
        let parent = self.folder(rel.parent().unwrap_or(Path::new("")))?;
        let wanted = rel.file_name().unwrap_or_default();
        let to = parent.join(name::free_in(&parent, wanted, false));
        let mut out = File::create_new(&to)?;
        self.ctx.on(&to)?;
        let mut buf = vec![0; CHUNK];
        let mut size = 0u64;
        loop {
            self.ctx.point()?;
            let n = from.read(&mut buf)?;
            if n == 0 {
                break;
            }
            self.written += n as u64;
            size += n as u64;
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
        if let Some(mode) = mode.filter(|m| *m != 0) {
            out.set_permissions(fs::Permissions::from_mode(safe_file_mode(mode)))?;
        }
        if let Some(t) = mtime.filter(|t| *t > 0) {
            // Setting mtime on a freshly created file is best-effort.
            let _ = out.set_modified(UNIX_EPOCH + Duration::from_secs(t as u64));
        }
        self.ctx.progress.files_done += 1;
        Ok(size)
    }

    /// The one thing everything is in, when there is one and it is there
    /// already: only it is lifted out, and links may not climb out of it.
    fn single_top(&self) -> Option<PathBuf> {
        let mut there = HashSet::new();
        for e in fs::read_dir(&self.into).ok()? {
            there.insert(e.ok()?.file_name());
        }
        let mut names = there.clone();
        for (rel, ..) in &self.links {
            names.insert(rel.components().next()?.as_os_str().to_owned());
        }
        let one = names.len() == 1 && there.len() == 1;
        there.into_iter().next().filter(|_| one).map(PathBuf::from)
    }

    /// Make the links. `true` when the result may be lifted out of its
    /// folder: decided before, as refused links would change the answer.
    fn links(&mut self) -> Result<bool, Fail> {
        let top = self.single_top();
        for (rel, target, hard) in std::mem::take(&mut self.links) {
            let raw = rel.as_os_str().as_bytes().to_vec();
            let parent = self.folder(rel.parent().unwrap_or(Path::new("")))?;
            let at = parent.join(rel.file_name().unwrap_or_default());
            let seen_from = top.as_ref().and_then(|t| rel.strip_prefix(t).ok());
            let made = if hard {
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
            } else if link_stays(seen_from.unwrap_or(&rel), &target) {
                symlink(OsStr::from_bytes(&target), &at)
            } else {
                self.refuse(&raw, "A link that leads outside; left out");
                continue;
            };
            if let Err(e) = made {
                self.refuse(&raw, &words(&e));
            }
        }
        Ok(top.is_some())
    }
}

struct Counted(Box<dyn Read>, std::rc::Rc<std::cell::Cell<u64>>);

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.set(self.1.get() + n as u64);
        Ok(n)
    }
}

/// A stream and how much has been read of it.
type CountedStream = (Box<dyn Read>, std::rc::Rc<std::cell::Cell<u64>>);

fn open_counted(volumes: &[PathBuf]) -> io::Result<CountedStream> {
    let seen = std::rc::Rc::new(std::cell::Cell::new(0));
    let stream: Box<dyn Read> = if volumes.len() <= 1 {
        Box::new(File::open(&volumes[0])?)
    } else {
        Box::new(SplitReader::open(volumes)?)
    };
    Ok((Box::new(Counted(stream, seen.clone())), seen))
}

fn tar_entries(u: &mut Unpack<'_, '_>, how: Option<Packed>) -> Result<(), Fail> {
    let (stream, seen) = open_counted(&u.volumes)?;
    tar_from(u, unpacked(stream, how)?, Some(&seen))
}

fn tar_from(
    u: &mut Unpack<'_, '_>,
    from: Box<dyn Read + '_>,
    seen: Option<&std::cell::Cell<u64>>,
) -> Result<(), Fail> {
    let mut tar = tar::Archive::new(from);
    for entry in tar.entries()? {
        let mut entry = entry?;
        if let Some(seen) = seen {
            u.ctx.progress.bytes_done = seen.get();
        }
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
            let size = entry.size();
            if u.file(&rel, &mut entry, mode, mtime)? < size {
                return Err(fail("The archive is cut short"));
            }
        } else if !kind.is_pax_global_extensions() {
            u.refuse(&raw, "Pipes and devices are left out");
        }
    }
    Ok(())
}

fn open_zip_reader(volumes: &[PathBuf]) -> Result<zip::ZipArchive<Box<dyn ReadSeek>>, Fail> {
    zip::ZipArchive::new(safety::open_zip_stream(volumes)?).map_err(zip_error)
}

fn zip_entries(u: &mut Unpack<'_, '_>) -> Result<(), Fail> {
    if u.volumes.len() > 1
        && formats::split_part(u.volumes[0].file_name().unwrap_or_default()).is_none()
    {
        return tool_entries(u, ToolKind::Split);
    }
    let mut zip = open_zip_reader(&u.volumes)?;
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
    let password = match secret {
        Some(i) => ask_zip_password(u, &mut zip, i)?,
        None => Vec::new(),
    };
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

fn ask_zip_password(
    u: &mut Unpack<'_, '_>,
    zip: &mut zip::ZipArchive<Box<dyn ReadSeek>>,
    idx: usize,
) -> Result<Vec<u8>, Fail> {
    let mut wrong = u.ctx.password.is_some();
    if let Some(p) = u.ctx.password.clone()
        && zip.by_index_decrypt(idx, p.as_bytes()).is_ok()
    {
        return Ok(p.into_bytes());
    }
    loop {
        let q = Question::Password {
            archive: u.archive.clone(),
            wrong,
        };
        let pw = match u.ctx.ask(q)? {
            Answer::Password(p) => p.into_bytes(),
            _ => {
                u.ctx.ctl.cancel();
                return Err(Fail::Stop);
            }
        };
        match zip.by_index_decrypt(idx, &pw) {
            Ok(_) => return Ok(pw),
            Err(zip::result::ZipError::InvalidPassword) => wrong = true,
            Err(e) => return Err(zip_error(e)),
        }
    }
}

fn seven_entries(u: &mut Unpack<'_, '_>) -> Result<(), Fail> {
    if u.volumes.len() > 1 {
        return tool_entries(u, ToolKind::Split);
    }
    use sevenz_rust2::{ArchiveReader, Error, Password};
    let mut password = u
        .ctx
        .password
        .as_deref()
        .map_or_else(Password::empty, Password::new);
    let mut tried = u.ctx.password.is_some();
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
                                let when = e.has_last_modified_date.then(|| {
                                    std::time::SystemTime::from(e.last_modified_date)
                                        .duration_since(UNIX_EPOCH)
                                        .map_or(0, |d| d.as_secs() as i64)
                                });
                                u.file(&rel, from, None, when)?;
                            }
                            _ => {}
                        }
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
                    (None, Err(e)) if u.written == start => e,
                    (None, Err(e)) => return Err(fail(e.to_string())),
                }
            }
            Err(e) => e,
        };
        match failed {
            Error::PasswordRequired => {}
            Error::MaybeBadPassword(_) => wrong = tried,
            _ if tried => wrong = true,
            e => return Err(fail(e.to_string())),
        }
        let q = Question::Password {
            archive: u.archive.clone(),
            wrong,
        };
        match u.ctx.ask(q)? {
            Answer::Password(p) => {
                password = Password::new(&p);
                // Kept, so that a changed archive is locked again.
                u.ctx.password = Some(p);
            }
            _ => {
                u.ctx.ctl.cancel();
                return Err(Fail::Stop);
            }
        }
        tried = true;
        let _ = delete::tree(&u.into);
        fs::create_dir(&u.into)?;
        u.written = 0;
    }
}

/// Start over after a helper failed half way.
fn start_over(u: &mut Unpack<'_, '_>) -> Result<(), Fail> {
    // Only the hidden partial folder is emptied.
    let _ = delete::tree(&u.into);
    fs::create_dir(&u.into)?;
    u.links.clear();
    u.written = 0;
    Ok(())
}

fn tool_entries(u: &mut Unpack<'_, '_>, kind: ToolKind) -> Result<(), Fail> {
    if kind.streams()
        && u.ctx.password.is_none()
        && let Ok(mut tool) = tools::bsdtar_stream(&u.volumes)
        && let Some(out) = tool.stdout.take()
    {
        u.ctx.progress.bytes = 0;
        u.count_written = true;
        let done = tar_from(u, Box::new(BufReader::new(out)), None);
        if done.is_err() {
            // It may have ended already.
            let _ = tool.kill();
        }
        let status = tool.wait()?;
        match done {
            // It can leave out everything and still call that a success.
            Ok(()) if status.success() && u.entries > 0 => return Ok(()),
            // Stopped or full: trying again would be against the wish.
            Err(Fail::Stop) => return Err(Fail::Stop),
            Err(Fail::Io(e)) if e.kind() == io::ErrorKind::StorageFull => return Err(e.into()),
            _ => start_over(u)?,
        }
    }
    let stage = sys::part_path(u.into.parent().unwrap_or(&u.into), OsStr::new("stage"));
    let res = tool_stage_extract(u, kind, &stage);
    // Only the hidden staging folder is removed.
    let _ = delete::tree(&stage);
    res
}

/// Why a helper's run into a staging folder did not end well.
pub(crate) enum Helper {
    Locked,
    TooBig,
    Failed(Fail),
}

fn size_of(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.path().symlink_metadata() {
            Ok(m) if m.is_dir() => size_of(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .fold(0, u64::saturating_add)
}

/// Run a helper that writes into `stage`, stopping it when the job is
/// stopped, the disk runs full or more than `allow` bytes come out.
pub(crate) fn watched(
    ctx: &mut Ctx<'_>,
    stage: &Path,
    allow: u64,
    run: impl FnOnce(&mut dyn FnMut() -> bool) -> tools::Unpacked,
) -> Result<(), Helper> {
    let mut over = false;
    let mut looked = Instant::now();
    let done = run(&mut || {
        if ctx.point().is_err() {
            return false;
        }
        if looked.elapsed() >= Duration::from_millis(500) {
            looked = Instant::now();
            let full = sys::free_space(stage).is_some_and(|f| f < RESERVE);
            over = full || size_of(stage) > allow;
        }
        !over
    });
    match done {
        tools::Unpacked::Done => Ok(()),
        tools::Unpacked::Stopped if over => Err(Helper::TooBig),
        tools::Unpacked::Stopped => Err(Helper::Failed(Fail::Stop)),
        tools::Unpacked::Locked => Err(Helper::Locked),
        tools::Unpacked::Failed(e) => Err(Helper::Failed(fail(e))),
    }
}

fn tool_stage_extract(u: &mut Unpack<'_, '_>, kind: ToolKind, stage: &Path) -> Result<(), Fail> {
    let mut wrong = false;
    loop {
        // Only the hidden staging folder is emptied.
        let _ = delete::tree(stage);
        fs::create_dir(stage)?;
        let allow = u.ask_over.min(u.most);
        let password = u.ctx.password.clone();
        let volumes = u.volumes.clone();
        let out = watched(u.ctx, stage, allow, |watch| match kind {
            ToolKind::Rar => tools::unar_extract(&volumes, stage, watch),
            _ => tools::sevenz_extract(&volumes, stage, password.as_deref(), watch),
        });
        match out {
            Ok(()) => return ingest_staged(u, stage, stage),
            Err(Helper::Failed(e)) => return Err(e),
            Err(Helper::Locked) if kind == ToolKind::Rar => return Err(fail(RAR_LOCKED)),
            Err(Helper::Locked) => {
                let q = Question::Password {
                    archive: u.archive.clone(),
                    wrong,
                };
                let Answer::Password(p) = u.ctx.ask(q)? else {
                    u.ctx.ctl.cancel();
                    return Err(Fail::Stop);
                };
                u.ctx.password = Some(p);
                wrong = true;
            }
            Err(Helper::TooBig) if u.ask_over < u.most => {
                let q = Question::TooBig {
                    archive: u.archive.clone(),
                    bytes: u.ask_over,
                };
                if u.ctx.ask(q)? != Answer::Continue {
                    u.ctx.ctl.cancel();
                    return Err(Fail::Stop);
                }
                u.ask_over = u64::MAX;
            }
            Err(Helper::TooBig) => return Err(io::Error::from(io::ErrorKind::StorageFull).into()),
        }
    }
}

fn ingest_staged(u: &mut Unpack<'_, '_>, root: &Path, dir: &Path) -> Result<(), Fail> {
    for entry in fs::read_dir(dir)? {
        let p = entry?.path();
        let meta = p.symlink_metadata()?;
        let rel = p.strip_prefix(root).unwrap_or(&p);
        let raw = rel.as_os_str().as_bytes().to_vec();
        let safe = u.entry(&raw)?;
        if meta.is_dir() {
            // Looked into even when left out itself: what is wanted may be below.
            if let Some(safe) = safe {
                u.folder(&safe)?;
            }
            ingest_staged(u, root, &p)?;
            continue;
        }
        let Some(safe) = safe else { continue };
        if meta.is_symlink() {
            let target = fs::read_link(&p)?;
            u.links
                .push((safe, target.as_os_str().as_bytes().to_vec(), false));
        } else if meta.is_file() {
            let mut f = File::open(&p)?;
            u.file(&safe, &mut f, Some(meta.mode()), Some(meta.mtime()))?;
        } else {
            u.refuse(&raw, "Pipes and devices are left out");
        }
    }
    Ok(())
}

pub(crate) fn extract(ctx: &mut Ctx<'_>, archive: &Path, dest: &Path) -> Result<(), Stop> {
    ctx.attempt(archive, |ctx| unpack(ctx, archive, dest, true))?;
    Ok(())
}

/// Unpack all entries directly into `stage_dir` (for Convert), applying all safety checks.
pub(crate) fn unpack_raw_to(
    ctx: &mut Ctx<'_>,
    archive: &Path,
    stage_dir: &Path,
) -> Result<(), Fail> {
    unpack(ctx, archive, stage_dir, false)
}

fn unpack(
    ctx: &mut Ctx<'_>,
    archive: &Path,
    dest: &Path,
    finalize_to_dest: bool,
) -> Result<(), Fail> {
    let file_name = archive.file_name().unwrap_or_default();
    let (kind, stem) =
        formats::kind(file_name).ok_or_else(|| fail("This is not an archive it knows"))?;
    let volumes = formats::collect_volumes(archive);
    let size: u64 = volumes
        .iter()
        .filter_map(|v| v.metadata().ok().map(|m| m.len()))
        .sum();
    let part = if finalize_to_dest {
        sys::part_path(dest, &stem)
    } else {
        dest.to_path_buf()
    };
    if finalize_to_dest {
        fs::create_dir(&part)?;
    }
    let free = sys::free_space(dest).unwrap_or(u64::MAX);
    (ctx.progress.files, ctx.progress.files_done) = (0, 0);
    (ctx.progress.bytes, ctx.progress.bytes_done) = (size, 0);
    let ask_over = ctx.env.unpack_ask_over.max(size.saturating_mul(100));
    let only = ctx.only.clone();
    let mut u = Unpack {
        ctx,
        archive: archive.into(),
        volumes,
        into: part.clone(),
        written: 0,
        ask_over,
        most: free.saturating_sub(RESERVE),
        entries: 0,
        links: Vec::new(),
        count_written: false,
        only,
    };
    let done = match kind {
        Holds::Tar(how) => tar_entries(&mut u, how),
        Holds::Zip => zip_entries(&mut u),
        Holds::SevenZ => seven_entries(&mut u),
        Holds::Tool(tk) => tool_entries(&mut u, tk),
        Holds::Single(how) => open_counted(&u.volumes)
            .and_then(|(f, _)| unpacked(f, Some(how)))
            .map_err(Fail::from)
            .and_then(|mut r| u.file(Path::new(&stem), &mut r, None, None).map(drop)),
    }
    .and_then(|()| u.links());
    let done = if finalize_to_dest {
        done.and_then(|lift| place::finish(ctx, &part, dest, &stem, lift))
    } else {
        done.map(drop)
    };
    if finalize_to_dest {
        let _ = delete::tree(&part);
    }
    done
}
