//! Saving one file without ever losing it: the new content is written beside
//! the old, synced, and swapped in. A symbolic link stays a link and its target
//! is replaced. Where a swap would change what the file is (several hard links,
//! another owner, a folder that cannot be written) it is written in place,
//! after a copy of the old content was put in `backups`.

use crate::sys::{part_path, sync_dir};
use rustix::fs::XattrFlags;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// How the content reached the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    Swapped,
    /// Written over the old file; the old content is kept at this path.
    InPlace(PathBuf),
}

/// What the file is after following links, without it having to exist.
pub fn target(path: &Path) -> io::Result<PathBuf> {
    let mut at = path.to_path_buf();
    for _ in 0..40 {
        match fs::read_link(&at) {
            Ok(to) => {
                at = if to.is_absolute() {
                    to
                } else {
                    at.parent().unwrap_or(Path::new("/")).join(to)
                };
            }
            Err(_) => return Ok(at),
        }
    }
    Err(io::Error::other("too many links"))
}

/// The same owner, rights and extended attributes on `to` as on `from`.
/// Fails if the owner cannot be given.
fn dress(from: &File, meta: &fs::Metadata, to: &File) -> io::Result<()> {
    let now = to.metadata()?;
    if now.uid() != meta.uid() || now.gid() != meta.gid() {
        std::os::unix::fs::fchown(to, Some(meta.uid()), Some(meta.gid()))?;
    }
    let mut names = vec![0u8; 64 * 1024];
    if let Ok(n) = rustix::fs::flistxattr(from, &mut names[..]) {
        let mut value = vec![0u8; 64 * 1024];
        for name in names[..n].split(|&b| b == 0).filter(|n| !n.is_empty()) {
            if let Ok(len) = rustix::fs::fgetxattr(from, name, &mut value[..])
                && let Err(e) = rustix::fs::fsetxattr(to, name, &value[..len], XattrFlags::empty())
                // Security labels are the system's to give.
                && name.starts_with(b"user.")
            {
                return Err(e.into());
            }
        }
    }
    // After the owner, which clears the set-id bits.
    to.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o7777))
}

fn fill(file: &File, write: &mut dyn FnMut(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    let mut out = BufWriter::with_capacity(1 << 20, file);
    write(&mut out)?;
    out.flush()?;
    drop(out);
    file.sync_all()
}

/// Save what `write` produces as `path`. `write` may be called twice.
pub fn save(
    path: &Path,
    backups: &Path,
    mut write: impl FnMut(&mut dyn Write) -> io::Result<()>,
) -> io::Result<How> {
    let path = target(path)?;
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let old = match fs::metadata(&path) {
        Ok(m) if m.is_dir() => return Err(io::ErrorKind::IsADirectory.into()),
        Ok(m) if !m.is_file() => return Err(io::Error::other("not an ordinary file")),
        Ok(m) => Some(m),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    // A file the user made read only stays so.
    if old.is_some() {
        OpenOptions::new().write(true).open(&path)?;
    }
    if old.as_ref().is_none_or(|m| m.nlink() == 1) {
        match swap(&path, &dir, name, old.as_ref(), &mut write) {
            Ok(()) => return Ok(How::Swapped),
            // Only rights may send us the other way: a full disk must not.
            Err(Swap::Cannot(e)) if old.is_none() => return Err(e),
            Err(Swap::Cannot(_)) => {}
            Err(Swap::Failed(e)) => return Err(e),
        }
    }
    let backup = keep(&path, backups, name)?;
    let file = OpenOptions::new().write(true).open(&path)?;
    let done = (|| {
        file.set_len(0)?;
        fill(&file, &mut write)
    })();
    if let Err(e) = done {
        // Put the old content back; the copy stays either way.
        let _ = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .and_then(|mut f| {
                io::copy(&mut File::open(&backup)?, &mut f)?;
                f.sync_all()
            });
        return Err(e);
    }
    Ok(How::InPlace(backup))
}

enum Swap {
    /// No new file can be made or dressed like the old one here.
    Cannot(io::Error),
    Failed(io::Error),
}

fn swap(
    path: &Path,
    dir: &Path,
    name: &std::ffi::OsStr,
    old: Option<&fs::Metadata>,
    write: &mut dyn FnMut(&mut dyn Write) -> io::Result<()>,
) -> Result<(), Swap> {
    let part = part_path(dir, name);
    let mode = if old.is_some() { 0o600 } else { 0o666 };
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&part)
        .map_err(|e| match e.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => Swap::Cannot(e),
            _ => Swap::Failed(e),
        })?;
    let result = (|| {
        fill(&file, write).map_err(Swap::Failed)?;
        if let Some(meta) = old {
            let from = File::open(path).map_err(Swap::Cannot)?;
            dress(&from, meta, &file).map_err(Swap::Cannot)?;
            file.sync_all().map_err(Swap::Failed)?;
        }
        fs::rename(&part, path).map_err(Swap::Failed)?;
        sync_dir(dir).map_err(Swap::Failed)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn keep(path: &Path, backups: &Path, name: &std::ffi::OsStr) -> io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(backups)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let mut file_name = std::ffi::OsString::from(format!("{stamp}-"));
    file_name.push(name);
    let to = backups.join(file_name);
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&to)?;
    io::copy(&mut File::open(path)?, &mut out)?;
    out.sync_all()?;
    sync_dir(backups)?;
    Ok(to)
}
