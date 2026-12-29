//! Putting restored files where they belong. They come out of the backup into a
//! folder of our own first; from there they are moved, and nothing that exists
//! is ever written over or removed.

use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    fs, io,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::PermissionsExt,
    },
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Files brought back.
    pub restored: u64,
    /// Already there with the same contents.
    pub same: u64,
    /// Brought back under a name with the date, beside a different one.
    pub renamed: u64,
    /// Could not be put in place.
    pub failed: u64,
    /// The first words of why.
    pub why: String,
}

/// `name (from 2026-12-29 14.05).txt`, then `… 2`, and short enough for a
/// file system.
pub fn dated_name(name: &[u8], stamp: &str, number: u32, dir: bool) -> Vec<u8> {
    let dot = (!dir)
        .then(|| name.iter().rposition(|&b| b == b'.'))
        .flatten()
        .filter(|&d| d > 0 && name.len() - d <= 16);
    let (stem, ext) = name.split_at(dot.unwrap_or(name.len()));
    let mut mark = format!(" (from {stamp})");
    if number > 1 {
        mark.push_str(&format!(" {number}"));
    }
    let mut keep = stem
        .len()
        .min(250usize.saturating_sub(mark.len() + ext.len()));
    // Not in the middle of a letter.
    while keep > 0 && keep < stem.len() && stem[keep] & 0xC0 == 0x80 {
        keep -= 1;
    }
    [&stem[..keep], mark.as_bytes(), ext].concat()
}

/// Move without ever replacing.
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        // A file system that cannot say "only if new": look first.
        Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS | rustix::io::Errno::OPNOTSUPP) => {
            if fs::symlink_metadata(to).is_ok() {
                Err(io::ErrorKind::AlreadyExists.into())
            } else {
                fs::rename(from, to)
            }
        }
        Err(e) => Err(e.into()),
    }
}

/// A read-only folder cannot be moved or emptied; open it for that long.
fn open_up(path: &Path) -> Option<fs::Permissions> {
    let meta = fs::symlink_metadata(path).ok().filter(|m| m.is_dir())?;
    let was = meta.permissions();
    if was.mode() & 0o700 == 0o700 {
        return None;
    }
    let mut open = was.clone();
    open.set_mode(was.mode() | 0o700);
    fs::set_permissions(path, open).ok()?;
    Some(was)
}

fn count(path: &Path) -> u64 {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => {
            let was = open_up(path);
            let n = fs::read_dir(path)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| count(&e.path()))
                .sum();
            if let Some(was) = was {
                let _ = fs::set_permissions(path, was);
            }
            n
        }
        Ok(_) => 1,
        Err(_) => 0,
    }
}

/// Whether both are the same kind with the same contents.
fn same(a: &Path, b: &Path) -> bool {
    let (Ok(x), Ok(y)) = (fs::symlink_metadata(a), fs::symlink_metadata(b)) else {
        return false;
    };
    if x.is_symlink() && y.is_symlink() {
        return fs::read_link(a).ok() == fs::read_link(b).ok();
    }
    if !x.is_file() || !y.is_file() || x.len() != y.len() {
        return false;
    }
    let read = || -> io::Result<bool> {
        use io::Read;
        let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
        let (mut p, mut q) = (vec![0; 1 << 16], vec![0; 1 << 16]);
        loop {
            let n = a.read(&mut p)?;
            if n == 0 {
                return Ok(b.read(&mut q[..1])? == 0);
            }
            if b.read_exact(&mut q[..n]).is_err() || p[..n] != q[..n] {
                return Ok(false);
            }
        }
    };
    read().unwrap_or(false)
}

fn failed(report: &mut Report, n: u64, to: &Path, e: &io::Error) {
    report.failed += n.max(1);
    if report.why.is_empty() {
        report.why = format!("{}: {e}", crate::clean(&to.to_string_lossy()));
    }
}

/// Put `from` (in the staging folder) at `to`. Folders that exist are filled;
/// links are never followed.
pub fn place(from: &Path, to: &Path, stamp: &str, report: &mut Report) {
    let Ok(new) = fs::symlink_metadata(from) else {
        return failed(report, 1, to, &io::ErrorKind::NotFound.into());
    };
    let there = fs::symlink_metadata(to).ok();
    if new.is_dir() && there.as_ref().is_some_and(fs::Metadata::is_dir) {
        let was = open_up(from);
        match fs::read_dir(from) {
            Ok(entries) => {
                for e in entries.flatten() {
                    place(&e.path(), &to.join(e.file_name()), stamp, report);
                }
            }
            Err(e) => failed(report, 1, to, &e),
        }
        if let Some(was) = was {
            let _ = fs::set_permissions(from, was);
        }
        return;
    }
    if there.is_some() && same(from, to) {
        report.same += 1;
        return;
    }
    let files = count(from);
    let was = open_up(from);
    let name = to
        .file_name()
        .map(|n| n.as_bytes().to_vec())
        .unwrap_or_default();
    let mut target = to.to_owned();
    let mut number = 0;
    let moved = loop {
        match move_new(from, &target) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && number < 200 => {
                number += 1;
                // Brought back before: once is enough.
                if same(from, &target) {
                    report.same += files;
                    return;
                }
                let dated = dated_name(&name, stamp, number, new.is_dir());
                target = to.with_file_name(std::ffi::OsString::from_vec(dated));
            }
            other => break other,
        }
    };
    let at: PathBuf = if moved.is_ok() {
        target
    } else {
        from.to_owned()
    };
    if let Some(was) = was {
        let _ = fs::set_permissions(&at, was);
    }
    match moved {
        Ok(()) if number > 0 => report.renamed += files,
        Ok(()) => report.restored += files,
        Err(e) => failed(report, files, to, &e),
    }
}

/// Remove a staging folder of ours, read-only folders of the backup included.
pub fn clear_staging(path: &Path) {
    fn open(path: &Path) {
        if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
            open_up(path);
            for e in fs::read_dir(path).into_iter().flatten().flatten() {
                open(&e.path());
            }
        }
    }
    open(path);
    if let Err(e) = fs::remove_dir_all(path) {
        eprintln!("nexus-backup: {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_the_date() {
        let n = |name: &str, i, dir| {
            String::from_utf8(dated_name(name.as_bytes(), "2026-12-29 14.05", i, dir)).unwrap()
        };
        assert_eq!(n("a b.txt", 1, false), "a b (from 2026-12-29 14.05).txt");
        assert_eq!(
            n("a.tar.gz", 2, false),
            "a.tar (from 2026-12-29 14.05) 2.gz"
        );
        assert_eq!(n(".bashrc", 1, false), ".bashrc (from 2026-12-29 14.05)");
        assert_eq!(n("v1.2", 1, true), "v1.2 (from 2026-12-29 14.05)");
        let long = "\u{ba4}\u{bae}\u{bbf}\u{bb4}\u{bcd}".repeat(40) + ".odt";
        let out = n(&long, 1, false);
        assert!(out.len() <= 250 && out.ends_with(").odt"));
    }

    #[test]
    fn nothing_that_exists_is_written_over_or_followed() {
        let dir = std::env::temp_dir().join(format!("nxbk-place-{}", std::process::id()));
        let (from, to, outside) = (dir.join("from"), dir.join("to"), dir.join("outside"));
        for d in [&from, &to, &outside] {
            fs::create_dir_all(d).unwrap();
        }
        let write = |p: PathBuf, words: &str| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, words).unwrap();
        };
        write(from.join("d/same"), "1");
        write(from.join("d/other"), "old");
        write(from.join("d/gone"), "back");
        write(from.join("d/link/x"), "in the backup a folder");
        write(to.join("d/same"), "1");
        write(to.join("d/other"), "new");
        std::os::unix::fs::symlink(&outside, to.join("d/link")).unwrap();
        let mut r = Report::default();
        place(&from.join("d"), &to.join("d"), "S", &mut r);
        assert_eq!(
            (r.restored, r.same, r.renamed, r.failed),
            (1, 1, 2, 0),
            "{r:?}"
        );
        let read = |p: &str| fs::read_to_string(to.join(p)).unwrap();
        assert_eq!(read("d/other"), "new");
        assert_eq!(read("d/other (from S)"), "old");
        assert_eq!(read("d/gone"), "back");
        assert_eq!(read("d/link (from S)/x"), "in the backup a folder");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }
}
