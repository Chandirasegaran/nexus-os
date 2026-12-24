//! The few system calls the standard library does not offer.

use rustix::fs::{AtFlags, CWD, RenameFlags, Timespec, Timestamps, XattrFlags};
use std::ffi::OsString;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A hidden name next to `name` for something not yet complete.
pub fn part_path(dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let tail = format!(".nexus-part-{}-{n}", std::process::id());
    let keep = name.as_bytes().len().min(crate::name::MAX - tail.len() - 1);
    let short: String = String::from_utf8_lossy(&name.as_bytes()[..keep])
        .chars()
        .scan(0, |used, c| {
            *used += c.len_utf8();
            (*used < 120).then_some(c)
        })
        .collect();
    let mut out = OsString::from(".");
    out.push(short);
    out.push(tail);
    dir.join(out)
}

/// Rename that never takes another thing's place.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::io::Errno;
    match rustix::fs::renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
            if !from.symlink_metadata()?.is_dir() {
                match fs::hard_link(from, to) {
                    Ok(()) => return fs::remove_file(from),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
                    // No hard links here.
                    Err(_) => {}
                }
            }
            if to.symlink_metadata().is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        }
        Err(e) => Err(e.into()),
    }
}

/// Bytes a user may still write to the disk holding `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    let s = rustix::fs::statvfs(path).ok()?;
    Some(s.f_bavail.saturating_mul(s.f_frsize))
}

pub fn sync_dir(dir: &Path) -> io::Result<()> {
    match File::open(dir)?.sync_all() {
        // Some file systems have nothing to sync for a folder.
        Err(e) if e.raw_os_error() == Some(rustix::io::Errno::INVAL.raw_os_error()) => Ok(()),
        r => r,
    }
}

/// Times, rights and extended attributes. Drives that cannot hold them are
/// left as they are.
pub fn copy_meta(from: &File, from_meta: &fs::Metadata, to: &File) {
    let mut names = vec![0u8; 16 * 1024];
    if let Ok(n) = rustix::fs::flistxattr(from, &mut names[..]) {
        let mut value = vec![0u8; 64 * 1024];
        for name in names[..n].split(|&b| b == 0).filter(|n| !n.is_empty()) {
            if let Ok(len) = rustix::fs::fgetxattr(from, name, &mut value[..]) {
                let _ = rustix::fs::fsetxattr(to, name, &value[..len], XattrFlags::empty());
            }
        }
    }
    // A copy of someone else's set-user-id program would run as us.
    let own = to.metadata().is_ok_and(|m| m.uid() == from_meta.uid());
    let mask = if own || from_meta.is_dir() {
        0o7777
    } else {
        0o1777
    };
    let _ = to.set_permissions(fs::Permissions::from_mode(from_meta.mode() & mask));
    let _ = rustix::fs::futimens(to, &times(from_meta));
}

fn times(m: &fs::Metadata) -> Timestamps {
    Timestamps {
        last_access: Timespec {
            tv_sec: m.atime(),
            tv_nsec: m.atime_nsec() as _,
        },
        last_modification: Timespec {
            tv_sec: m.mtime(),
            tv_nsec: m.mtime_nsec() as _,
        },
    }
}

pub fn set_link_times(path: &Path, m: &fs::Metadata) {
    let _ = rustix::fs::utimensat(CWD, path, &times(m), AtFlags::SYMLINK_NOFOLLOW);
}

/// What a thing looked like, to tell later whether anyone changed it. For a
/// folder: every name, size and time below it.
pub fn stamp(path: &Path) -> io::Result<u64> {
    let mut h = DefaultHasher::new();
    let m = path.symlink_metadata()?;
    m.ino().hash(&mut h);
    hash_into(path, &m, &mut h)?;
    Ok(h.finish())
}

fn hash_into(path: &Path, m: &fs::Metadata, h: &mut DefaultHasher) -> io::Result<()> {
    (m.mode() & 0o170000).hash(h);
    if m.is_dir() {
        let mut names: Vec<OsString> = fs::read_dir(path)?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<io::Result<_>>()?;
        names.sort();
        for name in names {
            name.hash(h);
            let child = path.join(&name);
            hash_into(&child, &child.symlink_metadata()?, h)?;
        }
        // Closes the list, so that moving a name between folders shows.
        0u8.hash(h);
    } else {
        m.len().hash(h);
        m.mtime().hash(h);
        if m.is_symlink() {
            fs::read_link(path)?.hash(h);
        }
    }
    Ok(())
}

/// The nearest part of `path` that exists.
pub fn existing(path: &Path) -> &Path {
    path.ancestors()
        .find(|p| p.symlink_metadata().is_ok())
        .unwrap_or(Path::new("/"))
}

/// Whether `dir` is `top` or somewhere inside it, however it is reached.
pub fn inside(dir: &Path, top: &fs::Metadata) -> bool {
    let Ok(real) = fs::canonicalize(existing(dir)) else {
        return false;
    };
    real.ancestors().any(|a| {
        a.metadata()
            .is_ok_and(|m| m.dev() == top.dev() && m.ino() == top.ino())
    })
}
