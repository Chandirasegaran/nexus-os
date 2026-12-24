//! The checked operations. They take no path or process number on trust: a path
//! is walked without following any link and the file must hold what the caller
//! read; a process is named by number and start time and held by a pidfd.

use crate::Signal;
use rustix::fs::{AtFlags, CWD, Mode, OFlags, ResolveFlags, XattrFlags};
use rustix::process::{Pid, PidfdFlags};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// The largest file written this way.
pub const MOST: u64 = 64 << 20;

fn refuse(words: &str) -> io::Error {
    io::Error::other(words.to_owned())
}

fn check_path(path: &Path) -> io::Result<()> {
    let plain = path.is_absolute()
        && path
            .components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    if plain && path.file_name().is_some() {
        Ok(())
    } else {
        Err(refuse("Not a plain path."))
    }
}

/// Rewrite the file at `path` with `content`, if its owner is `owner` and it
/// still holds what hashes to `old`. Copies of files that must be written in
/// place go to `backups`.
pub fn write(
    path: &Path,
    old: &[u8],
    content: &[u8],
    owner: u32,
    backups: &Path,
) -> io::Result<()> {
    check_path(path)?;
    if content.len() as u64 > MOST {
        return Err(refuse("The file is too large."));
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(refuse("Not a plain path."));
    };
    let dir = rustix::fs::openat2(
        CWD,
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )?;
    let look = OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let mut file = File::from(rustix::fs::openat(
        &dir,
        name,
        OFlags::RDONLY | look,
        Mode::empty(),
    )?);
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(refuse("Not an ordinary file."));
    }
    if meta.uid() != owner {
        return Err(refuse("Only the administrator's own files are written."));
    }
    if meta.len() > MOST {
        return Err(refuse("The file is too large."));
    }
    let mut before = Vec::new();
    Read::by_ref(&mut file)
        .take(MOST)
        .read_to_end(&mut before)?;
    if Sha256::digest(&before).as_slice() != old {
        return Err(refuse("The file changed since it was read. Open it again."));
    }
    let same = |m: &rustix::fs::Stat| {
        m.st_ino == meta.ino()
            && m.st_dev == meta.dev()
            && m.st_mtime == meta.mtime()
            && m.st_size as u64 == meta.len()
    };
    if meta.nlink() > 1 {
        // Writing in place reaches every name of the file, so only where no one
        // else can have added a name.
        let d = rustix::fs::fstat(&dir)?;
        if d.st_uid != owner || d.st_mode & 0o022 != 0 {
            return Err(refuse("The file has several names. It was not written."));
        }
        keep(backups, name, &before)?;
        let mut out = File::from(rustix::fs::openat(
            &dir,
            name,
            OFlags::WRONLY | look,
            Mode::empty(),
        )?);
        if !same(&rustix::fs::fstat(&out)?) {
            return Err(refuse("The file changed since it was read. Open it again."));
        }
        out.set_len(0)?;
        out.write_all(content)?;
        return out.sync_all();
    }
    let mut temp = std::ffi::OsString::from(".nexus-part-");
    temp.push(std::process::id().to_string());
    let mut out = File::from(rustix::fs::openat(
        &dir,
        &temp,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | look,
        Mode::RUSR | Mode::WUSR,
    )?);
    let result = (|| {
        out.write_all(content)?;
        std::os::unix::fs::fchown(&out, Some(meta.uid()), Some(meta.gid()))?;
        let mut names = vec![0u8; 64 * 1024];
        if let Ok(n) = rustix::fs::flistxattr(&file, &mut names[..]) {
            let mut value = vec![0u8; 64 * 1024];
            for x in names[..n].split(|&b| b == 0).filter(|x| !x.is_empty()) {
                if let Ok(len) = rustix::fs::fgetxattr(&file, x, &mut value[..]) {
                    let _ = rustix::fs::fsetxattr(&out, x, &value[..len], XattrFlags::empty());
                }
            }
        }
        rustix::fs::fchmod(&out, Mode::from_raw_mode(meta.mode() & 0o7777))?;
        out.sync_all()?;
        if !same(&rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)?) {
            return Err(refuse("The file changed since it was read. Open it again."));
        }
        rustix::fs::renameat(&dir, &temp, &dir, name)?;
        rustix::fs::fsync(&dir)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = rustix::fs::unlinkat(&dir, &temp, AtFlags::empty());
    }
    result
}

fn keep(backups: &Path, name: &std::ffi::OsStr, content: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(backups)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let mut file_name = std::ffi::OsString::from(format!("{stamp}-"));
    file_name.push(name);
    let to: PathBuf = backups.join(file_name);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)?;
    out.write_all(content)?;
    out.sync_all()
}

/// The tick since boot at which `pid` started.
pub fn start_of(pid: i32) -> io::Result<u64> {
    let stat = std::fs::read(format!("/proc/{pid}/stat"))?;
    // The name may hold anything, so count from its closing bracket.
    let after = stat
        .iter()
        .rposition(|&b| b == b')')
        .and_then(|i| stat.get(i + 2..))
        .ok_or_else(|| refuse("Cannot read the process."))?;
    std::str::from_utf8(after)
        .ok()
        .and_then(|s| s.split_ascii_whitespace().nth(19))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| refuse("Cannot read the process."))
}

fn hold(pid: i32, start: u64) -> io::Result<(Pid, rustix::fd::OwnedFd)> {
    if pid <= 1 {
        return Err(refuse("That process is not signalled."));
    }
    let id = Pid::from_raw(pid).ok_or_else(|| refuse("Not a process."))?;
    // Held first: if the start time then matches, this handle is that process.
    let fd = rustix::process::pidfd_open(id, PidfdFlags::empty())?;
    if start_of(pid)? != start {
        return Err(refuse("That process has ended."));
    }
    Ok((id, fd))
}

pub fn signal(pid: i32, start: u64, signal: Signal) -> io::Result<()> {
    let (_, fd) = hold(pid, start)?;
    let signal = match signal {
        Signal::Term => rustix::process::Signal::TERM,
        Signal::Kill => rustix::process::Signal::KILL,
        Signal::Stop => rustix::process::Signal::STOP,
        Signal::Cont => rustix::process::Signal::CONT,
    };
    Ok(rustix::process::pidfd_send_signal(&fd, signal)?)
}

pub fn renice(pid: i32, start: u64, nice: i32) -> io::Result<()> {
    if !(-20..=19).contains(&nice) {
        return Err(refuse("No such priority."));
    }
    let (id, _held) = hold(pid, start)?;
    Ok(rustix::process::setpriority_process(Some(id), nice)?)
}
