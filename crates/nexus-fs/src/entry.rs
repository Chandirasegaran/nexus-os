//! What is in a folder.

use crate::name;
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, openat, statat};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    /// A pipe, socket or device, or a link that leads nowhere.
    Other,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: OsString,
    /// For a link: what it leads to.
    pub kind: Kind,
    pub link: bool,
    pub size: u64,
    /// Seconds since 1970.
    pub mtime: i64,
    pub mode: u32,
    pub uid: u32,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Folder
    }

    pub fn hidden(&self) -> bool {
        self.name.as_bytes().first() == Some(&b'.') || self.name.as_bytes().ends_with(b"~")
    }

    /// The ending, lower case, without the dot.
    pub fn ending(&self) -> String {
        let at = name::stem_len(&self.name, self.is_dir());
        let ext = &self.name.as_bytes()[at..];
        String::from_utf8_lossy(ext.strip_prefix(b".").unwrap_or(ext)).to_lowercase()
    }
}

fn entry_at<Fd: std::os::fd::AsFd>(dir: Fd, name: &OsStr) -> Option<Entry> {
    let own = statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
    let link = FileType::from_raw_mode(own.st_mode) == FileType::Symlink;
    let (st, broken) = match link {
        true => match statat(&dir, name, AtFlags::empty()) {
            Ok(st) => (st, false),
            Err(_) => (own, true),
        },
        false => (own, false),
    };
    let kind = match FileType::from_raw_mode(st.st_mode) {
        _ if broken => Kind::Other,
        FileType::Directory => Kind::Folder,
        FileType::RegularFile => Kind::File,
        _ => Kind::Other,
    };
    Some(Entry {
        name: name.to_owned(),
        kind,
        link,
        size: if kind == Kind::File {
            st.st_size.max(0) as u64
        } else {
            0
        },
        mtime: st.st_mtime,
        mode: st.st_mode & 0o7777,
        uid: st.st_uid,
    })
}

/// One thing by its path.
pub fn stat(path: &Path) -> Option<Entry> {
    let parent = path.parent()?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let dir = openat(
        rustix::fs::CWD,
        parent,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    entry_at(&dir, path.file_name()?)
}

/// Read a folder, handing entries over in batches: a small one first so that
/// rows appear at once. Stops early when `stop` is set.
pub fn list(dir: &Path, stop: &AtomicBool, mut batch: impl FnMut(Vec<Entry>)) -> io::Result<()> {
    let fd = openat(
        rustix::fs::CWD,
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let mut size = 500;
    let mut some = Vec::new();
    for item in Dir::read_from(&fd)? {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let item = item?;
        let name = OsStr::from_bytes(item.file_name().to_bytes());
        if name == "." || name == ".." {
            continue;
        }
        // Gone between the two calls: leave it out.
        if let Some(e) = entry_at(&fd, name) {
            some.push(e);
        }
        if some.len() >= size {
            batch(std::mem::take(&mut some));
            size = 20_000;
        }
    }
    batch(some);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Name,
    Modified,
    Type,
    Size,
}

/// Folders first, then by `by`, names settling ties.
pub fn sort(entries: &mut [Entry], by: SortBy, descending: bool) {
    entries.sort_by_cached_key(|e| Key::new(e, by));
    if descending {
        entries.reverse();
        // Folders stay first.
        entries.sort_by_key(|e| !e.is_dir());
    }
}

#[derive(PartialEq, Eq)]
struct Key {
    file: bool,
    number: i64,
    ending: String,
    name: String,
}

impl Key {
    fn new(e: &Entry, by: SortBy) -> Self {
        Key {
            file: !e.is_dir(),
            number: match by {
                SortBy::Modified => e.mtime,
                SortBy::Size => e.size as i64,
                _ => 0,
            },
            ending: if by == SortBy::Type {
                e.ending()
            } else {
                String::new()
            },
            name: e.name.to_string_lossy().into_owned(),
        }
    }
}

impl Ord for Key {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.file
            .cmp(&o.file)
            .then(self.number.cmp(&o.number))
            .then_with(|| self.ending.cmp(&o.ending))
            .then_with(|| name::natural(&self.name, &o.name))
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
