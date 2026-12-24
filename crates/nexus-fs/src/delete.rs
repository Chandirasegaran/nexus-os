//! Removing for good. Never follows a link and never goes into another disk.

use crate::job::{Ctx, Stop};
use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, openat, statat, unlinkat};
use std::ffi::OsStr;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

fn open_dir(at: impl std::os::fd::AsFd, name: &OsStr) -> io::Result<OwnedFd> {
    Ok(openat(
        at,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}

/// `each` is told every name before it goes, and may stop.
fn walk(
    at: &OwnedFd,
    name: &OsStr,
    path: &Path,
    dev: u64,
    force: bool,
    each: &mut dyn FnMut(&Path) -> Result<(), Stop>,
) -> Result<io::Result<()>, Stop> {
    each(path)?;
    let inner = |e: rustix::io::Errno| Ok(Err(e.into()));
    let st = match statat(at, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(s) => s,
        Err(rustix::io::Errno::NOENT) => return Ok(Ok(())),
        Err(e) => return inner(e),
    };
    if st.st_dev != dev {
        return Ok(Err(io::Error::other(
            "A disk is mounted here; eject it first",
        )));
    }
    let dir = FileType::from_raw_mode(st.st_mode) == FileType::Directory;
    if dir {
        if force {
            let _ = rustix::fs::chmodat(at, name, Mode::RWXU, AtFlags::empty());
        }
        let fd = match open_dir(at, name) {
            Ok(fd) => fd,
            Err(e) => return Ok(Err(e)),
        };
        let names: Result<Vec<_>, _> = match Dir::read_from(&fd) {
            Ok(d) => d.map(|e| e.map(|e| e.file_name().to_owned())).collect(),
            Err(e) => return inner(e),
        };
        let names = match names {
            Ok(n) => n,
            Err(e) => return inner(e),
        };
        let mut first = Ok(());
        for child in names {
            let child = OsStr::from_bytes(child.to_bytes());
            if child == "." || child == ".." {
                continue;
            }
            let r = walk(&fd, child, &path.join(child), dev, force, each)?;
            first = first.and(r);
        }
        if first.is_err() {
            return Ok(first);
        }
    }
    let flags = if dir {
        AtFlags::REMOVEDIR
    } else {
        AtFlags::empty()
    };
    match unlinkat(at, name, flags) {
        Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(Ok(())),
        Err(e) => inner(e),
    }
}

fn start(
    path: &Path,
    force: bool,
    each: &mut dyn FnMut(&Path) -> Result<(), Stop>,
) -> Result<io::Result<()>, Stop> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(Err(io::Error::other("This cannot be deleted")));
    };
    let opened = openat(
        CWD,
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .and_then(|fd| Ok((rustix::fs::fstat(&fd)?.st_dev, fd)));
    match opened {
        Ok((dev, fd)) => walk(&fd, name, path, dev, force, each),
        Err(e) => Ok(Err(e.into())),
    }
}

/// Remove something this program made itself, read-only folders included.
pub(crate) fn tree(path: &Path) -> io::Result<()> {
    start(path, true, &mut |_| Ok(())).unwrap_or(Ok(()))
}

pub(crate) fn all(ctx: &mut Ctx<'_>, paths: &[PathBuf]) -> Result<(), Stop> {
    ctx.progress.files = paths.len() as u64;
    for path in paths {
        loop {
            let r = start(path, false, &mut |p| ctx.on(p))?;
            match r {
                Err(e) if ctx.retry(path, &e)? => {}
                _ => break,
            }
        }
        ctx.progress.files_done += 1;
    }
    Ok(())
}
