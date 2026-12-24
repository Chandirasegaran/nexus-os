//! Copy and move. Everything is built under a hidden partial name and gets its
//! real name only when complete; a move across disks deletes a source only
//! after the copy is flushed and named.

use crate::job::{Answer, Clash, Ctx, Fail, Question, Side, Stop, fail, words};
use crate::undo::Step;
use crate::{name, sys, trash};
use rustix::fs::{Mode, OFlags};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

/// How much is copied between two looks at pause and cancel.
const CHUNK: usize = 4 << 20;

/// A source that has been copied and may be deleted if still the same.
struct Done {
    path: PathBuf,
    dir: bool,
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
}

impl Done {
    fn new(path: &Path, m: &Metadata) -> Self {
        Done {
            path: path.into(),
            dir: m.is_dir(),
            dev: m.dev(),
            ino: m.ino(),
            size: m.len(),
            mtime: (m.mtime(), m.mtime_nsec()),
        }
    }

    fn unchanged(&self, m: &Metadata) -> bool {
        (m.dev(), m.ino(), m.len(), (m.mtime(), m.mtime_nsec()))
            == (self.dev, self.ino, self.size, self.mtime)
    }
}

pub(crate) fn side(path: &Path, m: &Metadata) -> Side {
    Side {
        path: path.into(),
        size: if m.is_dir() { 0 } else { m.len() },
        mtime: m.mtime(),
        dir: m.is_dir(),
    }
}

/// Files and bytes below `path`, links not followed.
fn measure(ctx: &Ctx<'_>, path: &Path, into: &mut (u64, u64)) -> Result<(), Stop> {
    ctx.point()?;
    let Ok(m) = path.symlink_metadata() else {
        return Ok(());
    };
    if m.is_dir() {
        for e in fs::read_dir(path).into_iter().flatten().flatten() {
            measure(ctx, &e.path(), into)?;
        }
    } else {
        into.0 += 1;
        into.1 += if m.is_file() { m.len() } else { 0 };
    }
    Ok(())
}

pub(crate) fn all(
    ctx: &mut Ctx<'_>,
    sources: &[PathBuf],
    dest: &Path,
    moving: bool,
) -> Result<(), Stop> {
    let Some(to) = ctx.attempt(dest, |_| Ok(dest.metadata()?))? else {
        return Ok(());
    };
    loop {
        let mut total = (0, 0);
        for s in sources {
            let Ok(m) = s.symlink_metadata() else {
                continue;
            };
            // A move on the same disk only renames: nothing to read.
            if moving && m.dev() == to.dev() {
                total.0 += 1;
            } else {
                measure(ctx, s, &mut total)?;
            }
        }
        (ctx.progress.files, ctx.progress.bytes) = total;
        match sys::free_space(dest) {
            Some(free) if total.1 > free => {
                let q = Question::NoSpace {
                    needed: total.1,
                    free,
                };
                if ctx.ask(q)? == Answer::Retry {
                    continue;
                }
            }
            _ => {}
        }
        break;
    }
    ctx.tell(true);
    for source in sources {
        let Some(file_name) = source.file_name() else {
            ctx.report
                .errors
                .push((source.clone(), "This cannot be copied".into()));
            continue;
        };
        if let Some(Some(at)) =
            ctx.attempt(source, |ctx| place(ctx, source, dest, file_name, moving))?
        {
            ctx.report.made.push(at);
        }
    }
    Ok(())
}

/// Put `src` into `dir` as `file_name`, and record how to take it back.
/// `None`: it was skipped.
pub(crate) fn place(
    ctx: &mut Ctx<'_>,
    src: &Path,
    dir: &Path,
    file_name: &OsStr,
    moving: bool,
) -> Result<Option<PathBuf>, Fail> {
    ctx.on(src)?;
    let meta = src.symlink_metadata()?;
    let dir_meta = dir.metadata()?;
    if meta.is_dir() && sys::inside(dir, &meta) {
        return Err(fail("A folder cannot be put inside itself"));
    }
    let mut file_name = file_name.to_owned();
    let mut dst = dir.join(&file_name);
    let (mut replace, mut merge) = (false, false);
    if let Ok(old) = dst.symlink_metadata() {
        if (old.dev(), old.ino()) == (meta.dev(), meta.ino()) {
            // Itself: a copy gets a second name, a move has nothing to do.
            if moving {
                return Ok(None);
            }
            file_name = name::free_in(dir, &file_name, meta.is_dir());
        } else {
            match ctx.clash(side(src, &meta), side(&dst, &old))? {
                Clash::Skip => {
                    skipped(ctx, &meta);
                    return Ok(None);
                }
                Clash::KeepBoth => file_name = name::free_in(dir, &file_name, meta.is_dir()),
                Clash::Replace if meta.is_dir() => merge = true,
                Clash::Replace => replace = true,
            }
        }
        dst = dir.join(&file_name);
    }

    if merge {
        let mut children: Vec<OsString> = fs::read_dir(src)?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<io::Result<_>>()?;
        children.sort();
        for child in children {
            let from = src.join(&child);
            ctx.attempt(&from, |ctx| place(ctx, &from, &dst, &child, moving))?;
        }
        if moving {
            // Only goes when nothing was left behind.
            let _ = fs::remove_dir(src);
        }
        return Ok(Some(dst));
    }

    if moving && meta.dev() == dir_meta.dev() {
        let kept = match replace {
            true => Some(trash::keep(ctx, &dst)?),
            false => None,
        };
        let renamed = match replace {
            // Only `kept` being there makes it safe to rename over.
            true => fs::rename(src, &dst),
            false => sys::rename_new(src, &dst),
        };
        match renamed {
            Ok(()) => {
                if let Some(k) = kept {
                    k.done(ctx);
                }
                ctx.progress.files_done += 1;
                ctx.step(Step::moved(src, &dst));
                return Ok(Some(dst));
            }
            Err(e) => {
                if let Some(k) = kept {
                    k.undo(&dst);
                }
                // Another mount of the same disk: copy instead.
                if e.kind() != io::ErrorKind::CrossesDevices {
                    return Err(e.into());
                }
                measure(ctx, src, &mut (0, 0))?;
            }
        }
    }

    let part = sys::part_path(dir, &file_name);
    let flush = moving || replace || meta.dev() != dir_meta.dev();
    let mut done = Vec::new();
    let built = build(ctx, src, &meta, &part, flush, &mut done);
    let built = match built {
        Ok(()) => publish(ctx, &part, dir, &mut file_name, &meta, replace),
        Err(e) => Err(e),
    };
    let dst = match built {
        Ok(dst) => dst,
        Err(e) => {
            // Only ever what was made here.
            let _ = crate::delete::tree(&part);
            return match bad_name(ctx, src, &file_name, e)? {
                Some(other) => place(ctx, src, dir, &other, moving),
                None => Ok(None),
            };
        }
    };
    if flush {
        sys::sync_dir(dir)?;
    }
    if moving {
        let whole = delete_sources(ctx, &done, meta.dev());
        ctx.step(if whole {
            Step::moved(src, &dst)
        } else {
            Step::made(&dst)
        });
    } else {
        ctx.step(Step::made(&dst));
    }
    Ok(Some(dst))
}

/// A drive that refuses a name: offer one it takes.
fn bad_name(
    ctx: &mut Ctx<'_>,
    src: &Path,
    file_name: &OsStr,
    e: Fail,
) -> Result<Option<OsString>, Fail> {
    let Fail::Io(e) = e else { return Err(e) };
    let refused = matches!(
        e.raw_os_error().map(rustix::io::Errno::from_raw_os_error),
        Some(rustix::io::Errno::INVAL | rustix::io::Errno::ILSEQ)
    );
    let suggestion = name::for_windows_disks(file_name);
    if !refused || suggestion == file_name {
        return Err(e.into());
    }
    match ctx.ask(Question::BadName {
        path: src.into(),
        suggestion: suggestion.clone(),
    })? {
        Answer::Continue | Answer::KeepBoth(_) => Ok(Some(suggestion)),
        _ => Ok(None),
    }
}

fn skipped(ctx: &mut Ctx<'_>, m: &Metadata) {
    if !m.is_dir() {
        ctx.progress.files_done += 1;
        ctx.progress.bytes_done += m.len();
    }
}

/// Give the finished `part` its name.
fn publish(
    ctx: &mut Ctx<'_>,
    part: &Path,
    dir: &Path,
    file_name: &mut OsString,
    meta: &Metadata,
    replace: bool,
) -> Result<PathBuf, Fail> {
    ctx.point()?;
    let mut dst = dir.join(&*file_name);
    if replace && dst.symlink_metadata().is_ok() {
        let kept = trash::keep(ctx, &dst)?;
        return match fs::rename(part, &dst) {
            Ok(()) => {
                kept.done(ctx);
                Ok(dst)
            }
            Err(e) => {
                kept.undo(&dst);
                Err(e.into())
            }
        };
    }
    loop {
        match sys::rename_new(part, &dst) {
            Ok(()) => return Ok(dst),
            // Someone took the name while we copied.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                *file_name = name::free_in(dir, file_name, meta.is_dir());
                dst = dir.join(&*file_name);
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Make `to`, a new path, a copy of `src`.
fn build(
    ctx: &mut Ctx<'_>,
    src: &Path,
    meta: &Metadata,
    to: &Path,
    flush: bool,
    done: &mut Vec<Done>,
) -> Result<(), Fail> {
    ctx.on(src)?;
    let kind = meta.file_type();
    if kind.is_dir() {
        fs::create_dir(to)?;
        fs::set_permissions(to, fs::Permissions::from_mode(0o700))?;
        let mut children: Vec<OsString> = fs::read_dir(src)?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<io::Result<_>>()?;
        children.sort();
        let dir = to;
        for child in children {
            let from = src.join(&child);
            ctx.attempt(&from, |ctx| {
                let meta = from.symlink_metadata()?;
                let mut child = child.clone();
                loop {
                    // A drive that does not tell `a` from `A`.
                    let child_name = name::free_in(dir, &child, meta.is_dir());
                    let to = dir.join(&child_name);
                    let mark = done.len();
                    match build(ctx, &from, &meta, &to, flush, done) {
                        Ok(()) => return Ok(()),
                        Err(e) => {
                            done.truncate(mark);
                            let _ = crate::delete::tree(&to);
                            match bad_name(ctx, &from, &child_name, e)? {
                                Some(other) => child = other,
                                None => return Ok(()),
                            }
                        }
                    }
                }
            })?;
        }
        let from = File::open(src)?;
        let made = File::open(to)?;
        if flush {
            sys::sync_dir(to)?;
        }
        sys::copy_meta(&from, meta, &made);
    } else if kind.is_symlink() {
        symlink(fs::read_link(src)?, to)?;
        sys::set_link_times(to, meta);
        ctx.progress.files_done += 1;
    } else if kind.is_file() {
        let before = (ctx.progress.bytes_done, ctx.progress.files_done);
        if let Err(e) = file(ctx, src, to, flush) {
            (ctx.progress.bytes_done, ctx.progress.files_done) = before;
            return Err(e);
        }
    } else {
        return Err(fail("Pipes, sockets and devices are not copied"));
    }
    done.push(Done::new(src, meta));
    Ok(())
}

/// Copy one file's contents and attributes to the new path `to`.
pub(crate) fn file(ctx: &mut Ctx<'_>, src: &Path, to: &Path, flush: bool) -> Result<(), Fail> {
    // NONBLOCK: never hang on something that became a pipe meanwhile.
    let mut from = File::from(rustix::fs::open(
        src,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let meta = from.metadata()?;
    if !meta.is_file() {
        return Err(fail("Not an ordinary file"));
    }
    let mut made = File::from(rustix::fs::open(
        to,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    if rustix::fs::ioctl_ficlone(&made, &from).is_ok() {
        ctx.progress.bytes_done += meta.len();
    } else {
        let mut plain = false;
        let mut buf = Vec::new();
        loop {
            ctx.point()?;
            let n = if plain {
                buf.resize(CHUNK, 0);
                let n = from.read(&mut buf)?;
                made.write_all(&buf[..n])?;
                n
            } else {
                match rustix::fs::copy_file_range(&from, None, &made, None, CHUNK) {
                    // Some file systems say "nothing" and mean "cannot".
                    Ok(0) => {
                        plain = true;
                        continue;
                    }
                    Ok(n) => n,
                    Err(rustix::io::Errno::NOSPC) => {
                        return Err(rustix::io::Errno::NOSPC.into());
                    }
                    // Not between these two; read and write instead.
                    Err(_) => {
                        plain = true;
                        continue;
                    }
                }
            };
            if n == 0 {
                break;
            }
            ctx.progress.bytes_done += n as u64;
            ctx.tell(false);
        }
    }
    let after = from.metadata()?;
    if (after.len(), after.mtime(), after.mtime_nsec())
        != (meta.len(), meta.mtime(), meta.mtime_nsec())
    {
        return Err(fail("The file changed while it was being copied"));
    }
    sys::copy_meta(&from, &meta, &made);
    if flush {
        made.sync_all()?;
    }
    ctx.progress.files_done += 1;
    Ok(())
}

/// Delete what was copied, folders after their contents. Anything changed or
/// added since stays. True when nothing of the source is left.
fn delete_sources(ctx: &mut Ctx<'_>, done: &[Done], dev: u64) -> bool {
    let mut whole = true;
    for d in done {
        let gone = match d.path.symlink_metadata() {
            _ if d.dev != dev => Err("It is on another disk; the original is kept".into()),
            Err(_) => Ok(()),
            Ok(_) if d.dir => fs::remove_dir(&d.path).map_err(|e| match e.kind() {
                io::ErrorKind::DirectoryNotEmpty => {
                    "Something is left in it; the folder is kept".into()
                }
                _ => format!("Copied, but the original stays: {}", words(&e)),
            }),
            Ok(m) if !d.unchanged(&m) => {
                Err("It changed during the move; the original is kept".into())
            }
            Ok(_) => fs::remove_file(&d.path)
                .map_err(|e| format!("Copied, but the original stays: {}", words(&e))),
        };
        if let Err(why) = gone {
            whole = false;
            ctx.report.errors.push((d.path.clone(), why));
        }
    }
    // A folder with skipped things in it is not in the list's way out.
    whole
        && done
            .last()
            .is_none_or(|d| d.path.symlink_metadata().is_err())
}

pub(crate) fn new_folder(ctx: &mut Ctx<'_>, dir: &Path, wanted: &OsStr) -> Result<(), Stop> {
    ctx.attempt(dir, |ctx| {
        name::check(wanted).map_err(fail)?;
        let at = dir.join(name::free_in(dir, wanted, true));
        fs::create_dir(&at)?;
        ctx.step(Step::made(&at));
        ctx.report.made.push(at);
        Ok(())
    })?;
    Ok(())
}

pub(crate) fn new_file(
    ctx: &mut Ctx<'_>,
    dir: &Path,
    wanted: &OsStr,
    template: Option<&Path>,
) -> Result<(), Stop> {
    ctx.attempt(dir, |ctx| {
        name::check(wanted).map_err(fail)?;
        let at = dir.join(name::free_in(dir, wanted, false));
        match template {
            Some(t) => {
                let part = sys::part_path(dir, wanted);
                let made =
                    file(ctx, t, &part, false).and_then(|()| Ok(sys::rename_new(&part, &at)?));
                if made.is_err() {
                    let _ = fs::remove_file(&part);
                }
                made?;
                // A new file is new, not as old as its template.
                if let Ok(f) = File::options().write(true).open(&at) {
                    let _ = f.set_modified(std::time::SystemTime::now());
                }
            }
            None => {
                File::create_new(&at)?;
            }
        }
        ctx.step(Step::made(&at));
        ctx.report.made.push(at);
        Ok(())
    })?;
    Ok(())
}

pub(crate) fn links(ctx: &mut Ctx<'_>, targets: &[PathBuf], dir: &Path) -> Result<(), Stop> {
    for target in targets {
        ctx.attempt(target, |ctx| {
            let mut wanted = target.file_name().unwrap_or(OsStr::new("link")).to_owned();
            if target.parent() == Some(dir) {
                wanted = name::with_tail(&wanted, " - link", target.is_dir());
            }
            let at = dir.join(name::free_in(dir, &wanted, target.is_dir()));
            symlink(target, &at)?;
            ctx.step(Step::made(&at));
            ctx.report.made.push(at);
            Ok(())
        })?;
    }
    Ok(())
}
