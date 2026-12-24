//! Safe unpacking into a hidden partial folder, then controlled placement with overwrite policy.

use super::formats::{self, Holds, Packed, ToolKind};
use super::list::unpacked;
use super::place;
use super::safety::{SplitReader, inside, link_stays, safe_file_mode, zip_error, zip_time};
use super::tools;
use crate::job::{Answer, Ctx, Fail, Question, Stop, fail, words};
use crate::{delete, name, sys};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

const CHUNK: usize = 1 << 20;
const MOST_ENTRIES: u64 = 1_000_000;
const RESERVE: u64 = 64 << 20;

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
            .filter(|p| {
                formats::passes_filters(p, &self.ctx.pack.include, &self.ctx.pack.exclude)
            }))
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
    ) -> Result<(), Fail> {
        let parent = self.folder(rel.parent().unwrap_or(Path::new("")))?;
        let wanted = rel.file_name().unwrap_or_default();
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
        if let Some(mode) = mode.filter(|m| *m != 0) {
            out.set_permissions(fs::Permissions::from_mode(safe_file_mode(mode)))?;
        }
        if let Some(t) = mtime.filter(|t| *t > 0) {
            // Setting mtime on a freshly created file is best-effort.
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

struct Counted(Box<dyn Read>, std::rc::Rc<std::cell::Cell<u64>>);

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.set(self.1.get() + n as u64);
        Ok(n)
    }
}

fn open_counted(volumes: &[PathBuf]) -> io::Result<(Box<dyn Read>, std::rc::Rc<std::cell::Cell<u64>>)> {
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
            u.file(&rel, &mut entry, mode, mtime)?;
        } else if !kind.is_pax_global_extensions() {
            u.refuse(&raw, "Pipes and devices are left out");
        }
    }
    Ok(())
}

trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

fn open_zip_reader(volumes: &[PathBuf]) -> Result<zip::ZipArchive<Box<dyn ReadSeek>>, Fail> {
    if volumes.len() <= 1 {
        let r: Box<dyn ReadSeek> = Box::new(BufReader::new(File::open(&volumes[0])?));
        zip::ZipArchive::new(r).map_err(zip_error)
    } else {
        let r: Box<dyn ReadSeek> = Box::new(SplitReader::open(volumes)?);
        zip::ZipArchive::new(r).map_err(zip_error)
    }
}

fn zip_entries(u: &mut Unpack<'_, '_>) -> Result<(), Fail> {
    if u.volumes.len() > 1
        && formats::split_part(u.volumes[0].file_name().unwrap_or_default()).is_none()
    {
        return tool_entries(u, ToolKind::Cab);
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
        return tool_entries(u, ToolKind::Arj);
    }
    use sevenz_rust2::{ArchiveReader, Error, Password};
    let mut password = u.ctx.password.as_deref().map_or_else(Password::empty, Password::new);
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
                                u.file(&rel, from, None, None)?;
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
            Answer::Password(p) => password = Password::new(&p),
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

fn tool_entries(u: &mut Unpack<'_, '_>, kind: ToolKind) -> Result<(), Fail> {
    if kind != ToolKind::Arj && u.ctx.password.is_none() {
        if let Ok(mut tool) = tools::bsdtar_stream(&u.volumes)
            && let Some(out) = tool.stdout.take()
        {
            u.ctx.progress.bytes = 0;
            u.count_written = true;
            let done = tar_from(u, Box::new(BufReader::new(out)), None);
            if done.is_err() {
                let _ = tool.kill();
            }
            let status = tool.wait()?;
            if done.is_ok() && status.success() {
                return Ok(());
            }
            let _ = delete::tree(&u.into);
            fs::create_dir(&u.into)?;
            u.links.clear();
            u.written = 0;
        }
    }
    tool_stage_extract(u, kind)
}

fn tool_stage_extract(u: &mut Unpack<'_, '_>, kind: ToolKind) -> Result<(), Fail> {
    let stage = sys::part_path(u.into.parent().unwrap_or(&u.into), OsStr::new("stage"));
    fs::create_dir_all(&stage)?;
    let mut pw = u.ctx.password.clone();
    let mut wrong = false;
    let res = loop {
        let out = match kind {
            ToolKind::Rar => tools::unar_extract(&u.volumes, &stage, pw.as_deref()),
            _ => tools::sevenz_extract(&u.volumes, &stage, pw.as_deref()),
        };
        match out {
            Ok(()) => break ingest_staged(u, &stage, &stage),
            Err(e) if e == "PASSWORD" => {
                let q = Question::Password {
                    archive: u.archive.clone(),
                    wrong,
                };
                match u.ctx.ask(q)? {
                    Answer::Password(p) => {
                        pw = Some(p);
                        wrong = true;
                        let _ = delete::tree(&stage);
                        fs::create_dir_all(&stage)?;
                    }
                    _ => {
                        u.ctx.ctl.cancel();
                        break Err(Fail::Stop);
                    }
                }
            }
            Err(e) => break Err(fail(if e.is_empty() { "Unpacking failed".into() } else { e })),
        }
    };
    let _ = delete::tree(&stage);
    res
}

fn ingest_staged(u: &mut Unpack<'_, '_>, root: &Path, dir: &Path) -> Result<(), Fail> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        let meta = p.symlink_metadata()?;
        let rel = p.strip_prefix(root).unwrap_or(&p);
        let raw = rel.as_os_str().as_bytes().to_vec();
        let Some(safe) = u.entry(&raw)? else { continue };
        if meta.is_symlink() {
            let target = fs::read_link(&p)?;
            u.links.push((safe, target.as_os_str().as_bytes().to_vec(), false));
        } else if meta.is_dir() {
            u.folder(&safe)?;
            ingest_staged(u, root, &p)?;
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
    let (kind, stem) = formats::kind(file_name)
        .ok_or_else(|| fail("This is not an archive it knows"))?;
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
        Holds::Single(how) => File::open(archive)
            .and_then(|f| unpacked(f, Some(how)))
            .map_err(Fail::from)
            .and_then(|mut r| u.file(Path::new(&stem), &mut r, None, None)),
    }
    .and_then(|()| u.links());
    let done = if finalize_to_dest {
        done.and_then(|()| place::finish(ctx, &part, dest, &stem))
    } else {
        done
    };
    if finalize_to_dest {
        let _ = delete::tree(&part);
    }
    done
}
