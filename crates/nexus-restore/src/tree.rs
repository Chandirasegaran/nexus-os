//! Copying a system folder into a point, recording what is in it, and seeing
//! later whether it is still so.
//!
//! In `/usr` on a disk without reflinks, what dpkg installed is hard linked:
//! dpkg writes a new file and renames it over the old one, so the old one stays.
//! Everything else is a copy of its own: what no package owns (maintainer
//! scripts write those in place), diverted files, and files with setuid, setgid
//! or sticky bits, since dpkg takes those bits from the old file before it
//! unlinks it. A checksum of every file finds what was changed in place all
//! the same.

use crate::{Error, Progress, Result, at};
use rustix::fs::{AtFlags, CWD, FileType, Mode, Timespec, Timestamps, XattrFlags};
use std::{
    collections::{HashMap, HashSet},
    ffi::{CString, OsStr},
    fs,
    io::{self, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

/// How files of one item come into the point.
#[derive(Debug)]
pub enum How<'a> {
    /// Copies of their own, sharing blocks where the file system can.
    Copy,
    /// Hard links for these paths (relative to the item), copies for the rest.
    Link(&'a HashSet<Vec<u8>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Dir,
    File { size: u64, crc: u32 },
    Link { to: Vec<u8> },
    Special,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// Relative to the point's `tree`.
    pub path: Vec<u8>,
    pub kind: Kind,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
}

/// Read, checksum and count; `write` gets the bytes.
fn stream(path: &Path, mut write: impl FnMut(&[u8]) -> io::Result<()>) -> Result<(u64, u32)> {
    let mut f = at(path, fs::File::open(path))?;
    let mut crc = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 1 << 17];
    let mut size = 0;
    loop {
        let n = at(path, f.read(&mut buf))?;
        if n == 0 {
            return Ok((size, crc.finalize()));
        }
        crc.update(&buf[..n]);
        at(path, write(&buf[..n]))?;
        size += n as u64;
    }
}

fn record(path: Vec<u8>, m: &fs::Metadata, kind: Kind) -> Record {
    Record {
        path,
        kind,
        mode: m.mode() & 0o7777,
        uid: m.uid(),
        gid: m.gid(),
    }
}

/// The names in a folder, sorted, so that a list is the same each time.
fn names(dir: &Path) -> Result<Vec<Vec<u8>>> {
    let mut all = Vec::new();
    for e in at(dir, fs::read_dir(dir))? {
        all.push(at(dir, e)?.file_name().into_vec());
    }
    all.sort();
    Ok(all)
}

fn joined(rel: &[u8], name: &[u8]) -> Vec<u8> {
    if rel.is_empty() {
        name.to_vec()
    } else {
        [rel, b"/", name].concat()
    }
}

fn path_of(base: &Path, rel: &[u8]) -> PathBuf {
    if rel.is_empty() {
        base.to_path_buf()
    } else {
        base.join(OsStr::from_bytes(rel))
    }
}

/// Extended attributes, among them ACLs and file capabilities.
fn xattrs(path: &Path) -> Result<Vec<(CString, Vec<u8>)>> {
    let mut names = vec![0u8; 0];
    let need = match rustix::fs::llistxattr_query(path) {
        Ok(n) => n,
        Err(rustix::io::Errno::NOTSUP) => return Ok(Vec::new()),
        Err(e) => return at(path, Err(e)),
    };
    if need == 0 {
        return Ok(Vec::new());
    }
    names.resize(need, 0);
    let got = at(path, rustix::fs::llistxattr(path, &mut names[..]))?;
    let mut all = Vec::new();
    for name in names[..got].split(|b| *b == 0).filter(|n| !n.is_empty()) {
        let name = CString::new(name).map_err(|_| Error::Io("odd attribute name".into()))?;
        let need = at(path, rustix::fs::lgetxattr_query(path, &name))?;
        let mut value = vec![0u8; need];
        if need > 0 {
            let got = at(path, rustix::fs::lgetxattr(path, &name, &mut value[..]))?;
            value.truncate(got);
        }
        all.push((name, value));
    }
    Ok(all)
}

/// Owner, then mode (a change of owner clears setuid), attributes and times.
fn dress(from: &Path, to: &Path, m: &fs::Metadata) -> Result<()> {
    at(to, std::os::unix::fs::lchown(to, Some(m.uid()), Some(m.gid())))?;
    let link = m.file_type().is_symlink();
    if !link {
        at(to, rustix::fs::chmod(to, Mode::from_raw_mode(m.mode() & 0o7777)))?;
    }
    for (name, value) in xattrs(from)? {
        at(to, rustix::fs::lsetxattr(to, &name, &value, XattrFlags::empty()))?;
    }
    let time = |s: i64, n: i64| Timespec {
        tv_sec: s,
        tv_nsec: n as _,
    };
    let times = Timestamps {
        last_access: time(m.atime(), m.atime_nsec()),
        last_modification: time(m.mtime(), m.mtime_nsec()),
    };
    at(to, rustix::fs::utimensat(CWD, to, &times, AtFlags::SYMLINK_NOFOLLOW))
}

/// A walk that copies, or only records.
pub struct Walk<'a> {
    how: How<'a>,
    /// The device of the item: nothing on another one is taken.
    dev: u64,
    /// Files with several names, by inode: the first copy made.
    seen: HashMap<u64, PathBuf>,
    reflink: bool,
    /// Folders that are taken empty, relative to the item.
    empty: &'a [&'a [u8]],
    done: u64,
    total: u64,
    percent: u32,
}

impl<'a> Walk<'a> {
    pub fn new(how: How<'a>, reflink: bool, empty: &'a [&'a [u8]], total: u64) -> Self {
        Self {
            how,
            dev: 0,
            seen: HashMap::new(),
            reflink,
            empty,
            done: 0,
            total,
            percent: 0,
        }
    }

    fn count(&mut self, bytes: u64, progress: Progress) {
        self.done += bytes;
        let now = u32::try_from(self.done * 100 / self.total.max(1)).unwrap_or(100);
        if now.min(100) != self.percent {
            self.percent = now.min(100);
            progress(self.percent, "point");
        }
    }

    /// Copy the file or folder `from` to `to`, which must not exist, adding
    /// its records under `name`.
    pub fn copy(
        &mut self,
        from: &Path,
        to: &Path,
        name: &str,
        out: &mut Vec<Record>,
        progress: Progress,
    ) -> Result<()> {
        self.dev = at(from, fs::symlink_metadata(from))?.dev();
        self.one(from, to, name.as_bytes(), Vec::new(), out, progress)
    }

    fn one(
        &mut self,
        from: &Path,
        to: &Path,
        name: &[u8],
        rel: Vec<u8>,
        out: &mut Vec<Record>,
        progress: Progress,
    ) -> Result<()> {
        let source = path_of(from, &rel);
        let target = path_of(to, &rel);
        let m = at(&source, fs::symlink_metadata(&source))?;
        if m.dev() != self.dev {
            return Err(Error::Layout(format!(
                "{} is on another disk or volume",
                source.display()
            )));
        }
        let path = if rel.is_empty() {
            name.to_vec()
        } else {
            joined(name, &rel)
        };
        let kind = m.file_type();
        if kind.is_dir() {
            at(&target, fs::create_dir(&target))?;
            out.push(record(path, &m, Kind::Dir));
            if !self.empty.contains(&rel.as_slice()) {
                for child in names(&source)? {
                    self.one(from, to, name, joined(&rel, &child), out, progress)?;
                }
            }
            return dress(&source, &target, &m);
        }
        if kind.is_symlink() {
            let points = at(&source, fs::read_link(&source))?;
            at(&target, std::os::unix::fs::symlink(&points, &target))?;
            dress(&source, &target, &m)?;
            let to = points.into_os_string().into_vec();
            out.push(record(path, &m, Kind::Link { to }));
            return Ok(());
        }
        if !kind.is_file() {
            // A socket is made again by whoever listens on it.
            if m.mode() & 0o170000 != 0o140000 {
                let kind = FileType::from_raw_mode(m.mode());
                at(
                    &target,
                    rustix::fs::mknodat(CWD, &target, kind, Mode::from_raw_mode(m.mode()), m.rdev()),
                )?;
                dress(&source, &target, &m)?;
                out.push(record(path, &m, Kind::Special));
            }
            return Ok(());
        }
        let link = match &self.how {
            How::Link(owned) => owned.contains(&rel) && m.mode() & 0o7000 == 0,
            How::Copy => false,
        };
        let (size, crc) = if link {
            at(&target, fs::hard_link(&source, &target))?;
            stream(&source, |_| Ok(()))?
        } else if let Some(first) = self.seen.get(&m.ino()).cloned() {
            at(&target, fs::hard_link(&first, &target))?;
            stream(&source, |_| Ok(()))?
        } else {
            let sums = self.file(&source, &target)?;
            dress(&source, &target, &m)?;
            if m.nlink() > 1 {
                self.seen.insert(m.ino(), target.clone());
            }
            sums
        };
        out.push(record(path, &m, Kind::File { size, crc }));
        self.count(size, progress);
        Ok(())
    }

    /// The content, as a reflink where possible.
    fn file(&mut self, source: &Path, target: &Path) -> Result<(u64, u32)> {
        let new = at(
            target,
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(target),
        )?;
        if self.reflink {
            let old = at(source, fs::File::open(source))?;
            if rustix::fs::ioctl_ficlone(&new, &old).is_ok() {
                return stream(source, |_| Ok(()));
            }
        }
        let mut new = new;
        stream(source, |bytes| new.write_all(bytes))
    }
}

/// Record a folder or file that is already in a point.
pub fn scan(path: &Path, name: &str, out: &mut Vec<Record>, progress: Progress) -> Result<()> {
    visit(path, name.as_bytes(), &mut |path, rel, m| {
        let kind = m.file_type();
        let kind = if kind.is_dir() {
            Kind::Dir
        } else if kind.is_symlink() {
            let to = at(path, fs::read_link(path))?.into_os_string().into_vec();
            Kind::Link { to }
        } else if kind.is_file() {
            let (size, crc) = stream(path, |_| Ok(()))?;
            progress(0, "record");
            Kind::File { size, crc }
        } else {
            Kind::Special
        };
        out.push(record(rel.to_vec(), m, kind));
        Ok(())
    })
}

/// The paths of all files below `path`, relative to it.
pub fn scan_paths(path: &Path, out: &mut HashSet<Vec<u8>>) -> Result<()> {
    visit(path, b"", &mut |_, rel, m| {
        if m.is_file() {
            out.insert(rel.to_vec());
        }
        Ok(())
    })
}

/// Every entry below and including `path`, without following links.
fn visit(
    path: &Path,
    rel: &[u8],
    each: &mut impl FnMut(&Path, &[u8], &fs::Metadata) -> Result<()>,
) -> Result<()> {
    let m = at(path, fs::symlink_metadata(path))?;
    each(path, rel, &m)?;
    if m.is_dir() {
        for child in names(path)? {
            visit(&path.join(OsStr::from_bytes(&child)), &joined(rel, &child), each)?;
        }
    }
    Ok(())
}

/// Bytes of all files below `path`, on its own file system.
pub fn file_bytes(path: &Path, only: &mut impl FnMut(&[u8], &fs::Metadata) -> bool) -> Result<u64> {
    let mut sum = 0;
    visit(path, b"", &mut |_, rel, m| {
        if m.is_file() && only(rel, m) {
            sum += m.len();
        }
        Ok(())
    })?;
    Ok(sum)
}

/// Bytes a point holds that nothing outside it shares through a hard link.
/// With reflinks it counts what may be shared too: "up to".
pub fn used(point: &Path) -> Result<u64> {
    let mut inodes: HashMap<u64, (u64, u64, u64)> = HashMap::new();
    visit(point, b"", &mut |_, _, m| {
        if m.is_file() {
            inodes
                .entry(m.ino())
                .or_insert((0, m.nlink(), m.blocks() * 512))
                .0 += 1;
        }
        Ok(())
    })?;
    Ok(inodes
        .values()
        .filter(|(here, all, _)| here >= all)
        .map(|i| i.2)
        .sum())
}

/// Files whose content may differ without harm: nothing runs from them.
fn harmless(path: &[u8]) -> bool {
    ["doc", "man", "info", "locale", "help", "gtk-doc"]
        .iter()
        .any(|d| path.starts_with(format!("usr/share/{d}/").as_bytes()))
}

/// What differs from the list in what matters. Empty: the point is as it was.
/// `tree` is the folder the records are relative to.
pub fn verify(tree: &Path, list: &[Record], items: &[&str], progress: Progress) -> Result<Vec<String>> {
    let want: HashMap<&[u8], &Record> = list.iter().map(|r| (r.path.as_slice(), r)).collect();
    let total: u64 = list
        .iter()
        .map(|r| match r.kind {
            Kind::File { size, .. } => size,
            _ => 0,
        })
        .sum();
    let mut bad = Vec::new();
    let mut found = 0;
    let (mut done, mut last) = (0u64, 101);
    for item in items {
        let top = tree.join(item);
        if fs::symlink_metadata(&top).is_err() {
            bad.push(format!("{item} is missing"));
            continue;
        }
        visit(&top, item.as_bytes(), &mut |path, rel, m| {
            let shown = || String::from_utf8_lossy(rel).into_owned();
            let Some(r) = want.get(rel) else {
                if !harmless(rel) {
                    bad.push(format!("{} was added", shown()));
                }
                return Ok(());
            };
            found += 1;
            let kind = m.file_type();
            let same = match &r.kind {
                Kind::Dir => kind.is_dir(),
                Kind::Link { to } => {
                    kind.is_symlink()
                        && at(path, fs::read_link(path))?.as_os_str().as_bytes() == to.as_slice()
                }
                Kind::File { size, crc } => {
                    let same = kind.is_file() && m.len() == *size && stream(path, |_| Ok(()))?.1 == *crc;
                    done += size;
                    let now = u32::try_from(done * 100 / total.max(1)).unwrap_or(100);
                    if now != last {
                        last = now;
                        progress(now, "verify");
                    }
                    same
                }
                Kind::Special => !kind.is_file() && !kind.is_dir() && !kind.is_symlink(),
            };
            let rights = kind.is_symlink() || m.mode() & 0o7777 == r.mode;
            if !(same && rights && m.uid() == r.uid && m.gid() == r.gid) && !harmless(rel) {
                bad.push(format!("{} was changed", shown()));
            }
            Ok(())
        })?;
    }
    if found < want.len() {
        let there: HashSet<&[u8]> = want.keys().copied().collect();
        for path in there {
            let full = tree.join(OsStr::from_bytes(path));
            if fs::symlink_metadata(full).is_err() && !harmless(path) {
                bad.push(format!("{} is missing", String::from_utf8_lossy(path)));
            }
        }
    }
    bad.sort();
    Ok(bad)
}

/// The list as bytes: `kind mode uid gid size crc`, NUL, path, NUL, link, NUL.
pub fn encode(list: &[Record]) -> Vec<u8> {
    let mut out = Vec::new();
    for r in list {
        let (kind, size, crc, to): (char, u64, u32, &[u8]) = match &r.kind {
            Kind::Dir => ('d', 0, 0, b""),
            Kind::File { size, crc } => ('f', *size, *crc, b""),
            Kind::Link { to } => ('l', 0, 0, to),
            Kind::Special => ('s', 0, 0, b""),
        };
        out.extend(format!("{kind} {} {} {} {size} {crc}", r.mode, r.uid, r.gid).bytes());
        for part in [&r.path[..], to] {
            out.push(0);
            out.extend_from_slice(part);
        }
        out.push(0);
    }
    out
}

pub fn decode(bytes: &[u8]) -> Option<Vec<Record>> {
    let mut parts = bytes.split(|b| *b == 0);
    let mut list = Vec::new();
    loop {
        let head = parts.next()?;
        if head.is_empty() {
            return parts.next().is_none().then_some(list);
        }
        let mut words = std::str::from_utf8(head).ok()?.split(' ');
        let kind = words.next()?;
        let mode = words.next()?.parse().ok()?;
        let uid = words.next()?.parse().ok()?;
        let gid = words.next()?.parse().ok()?;
        let size = words.next()?.parse().ok()?;
        let crc = words.next()?.parse().ok()?;
        let path = parts.next()?.to_vec();
        let to = parts.next()?.to_vec();
        let kind = match kind {
            "d" => Kind::Dir,
            "f" => Kind::File { size, crc },
            "l" => Kind::Link { to },
            "s" => Kind::Special,
            _ => return None,
        };
        list.push(Record {
            path,
            kind,
            mode,
            uid,
            gid,
        });
    }
}

/// The paths below `usr` that dpkg installed and no script is known to write:
/// what may be hard linked. `info` is dpkg's folder of lists.
pub fn owned_in_usr(dpkg: &Path) -> Result<HashSet<Vec<u8>>> {
    let info = dpkg.join("info");
    let mut owned = HashSet::new();
    let usr = |line: &[u8]| -> Option<Vec<u8>> {
        // Lists from before /usr was merged name /bin and /lib.
        line.strip_prefix(b"/usr/").map(<[u8]>::to_vec).or_else(|| {
            [&b"/bin/"[..], b"/sbin/", b"/lib/", b"/lib64/"]
                .iter()
                .any(|p| line.starts_with(p))
                .then(|| line[1..].to_vec())
        })
    };
    for e in at(&info, fs::read_dir(&info))? {
        let path = at(&info, e)?.path();
        if path.extension().is_some_and(|x| x == "list") {
            let text = at(&path, fs::read(&path))?;
            owned.extend(text.split(|b| *b == b'\n').filter_map(usr));
        }
    }
    // A diverted file has another's content under its name, written by a
    // script: both names get copies.
    if let Ok(text) = fs::read(dpkg.join("diversions")) {
        let lines: Vec<&[u8]> = text.split(|b| *b == b'\n').collect();
        for three in lines.chunks(3) {
            for name in three.iter().take(2) {
                if let Some(p) = usr(name) {
                    owned.remove(&p);
                }
            }
        }
    }
    // Written in place by our own package.
    owned.remove(&b"lib/os-release"[..]);
    owned.retain(|p| !p.starts_with(b"share/nexusos/"));
    Ok(owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_comes_back_as_it_was_and_rubbish_is_refused() {
        let list = vec![
            Record {
                path: b"usr/a b\nc\xff".to_vec(),
                kind: Kind::File { size: 7, crc: 9 },
                mode: 0o4755,
                uid: 1,
                gid: 2,
            },
            Record {
                path: b"etc/l".to_vec(),
                kind: Kind::Link { to: b"../x".to_vec() },
                mode: 0o777,
                uid: 0,
                gid: 0,
            },
        ];
        assert_eq!(decode(&encode(&list)), Some(list.clone()));
        assert_eq!(decode(&[]), Some(Vec::new()));
        let bytes = encode(&list);
        assert_eq!(decode(&bytes[..bytes.len() - 3]), None);
        assert_eq!(decode(b"x 1 2 3 4 5\0a\0\0"), None);
    }

    #[test]
    fn only_packaged_files_are_linked() {
        let dir = std::env::temp_dir().join(format!("nexus-owned-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("info")).unwrap();
        fs::write(
            dir.join("info/a.list"),
            "/.\n/usr\n/usr/bin/a\n/bin/b\n/usr/lib/os-release\n/usr/share/nexusos/x\n/usr/sbin/grub-mkconfig\n/etc/a\n",
        )
        .unwrap();
        fs::write(
            dir.join("diversions"),
            "/usr/sbin/grub-mkconfig\n/usr/sbin/grub-mkconfig.debian\n:\n",
        )
        .unwrap();
        let mut got: Vec<_> = owned_in_usr(&dir).unwrap().into_iter().collect();
        got.sort();
        assert_eq!(got, [b"bin/a".to_vec(), b"bin/b".to_vec()]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn documents_are_harmless_programs_are_not() {
        assert!(harmless(b"usr/share/doc/a/x.gz"));
        assert!(!harmless(b"usr/share/a") && !harmless(b"usr/bin/doc") && !harmless(b"etc/x"));
    }
}
