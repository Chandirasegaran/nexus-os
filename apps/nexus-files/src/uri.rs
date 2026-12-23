//! `file://` addresses, as the clipboard, drag and drop and other programs
//! write them.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode, percent_encode};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const KEPT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

pub fn of(path: &Path) -> String {
    format!(
        "file://{}",
        percent_encode(path.as_os_str().as_bytes(), KEPT)
    )
}

/// The local path of one address; `None` for anything else.
pub fn path(uri: &[u8]) -> Option<PathBuf> {
    let rest = uri.strip_prefix(b"file://")?;
    // Only this computer.
    let rest = rest.strip_prefix(b"localhost").unwrap_or(rest);
    if rest.first() != Some(&b'/') {
        return None;
    }
    let bytes: Vec<u8> = percent_decode(rest).collect();
    if bytes.contains(&0) {
        return None;
    }
    let path = PathBuf::from(OsString::from_vec(bytes));
    // No `..` tricks from another program.
    path.components()
        .all(|c| c != std::path::Component::ParentDir)
        .then_some(path)
}

pub fn list(paths: &[PathBuf]) -> Vec<u8> {
    paths
        .iter()
        .flat_map(|p| format!("{}\r\n", of(p)).into_bytes())
        .collect()
}

/// The paths of a `text/uri-list`.
pub fn parse_list(data: &[u8]) -> Vec<PathBuf> {
    data.split(|&b| b == b'\n' || b == b'\r' || b == 0)
        .filter(|l| !l.starts_with(b"#"))
        .filter_map(path)
        .collect()
}

/// `x-special/gnome-copied-files`: `cut` or `copy`, then one address a line.
pub fn gnome(cut: bool, paths: &[PathBuf]) -> Vec<u8> {
    let mut out = if cut { "cut" } else { "copy" }.to_owned();
    for p in paths {
        out.push('\n');
        out.push_str(&of(p));
    }
    out.into_bytes()
}

/// What the clipboard or a drop holds: whether it was cut, and the files.
pub fn read(mime: &str, data: &[u8]) -> (bool, Vec<PathBuf>) {
    if mime == nexus_exchange::GNOME_FILES {
        let (first, rest) = data.split_at(data.iter().position(|&b| b == b'\n').unwrap_or(0));
        (first == b"cut", parse_list(rest))
    } else {
        (false, parse_list(data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let paths = vec![PathBuf::from("/a b/தமிழ்\n#1%"), PathBuf::from("/c")];
        assert_eq!(parse_list(&list(&paths)), paths);
        assert_eq!(
            read(nexus_exchange::GNOME_FILES, &gnome(true, &paths)),
            (true, paths.clone())
        );
        assert_eq!(path(b"http://x/a"), None);
        assert_eq!(path(b"file://host/a"), None);
        assert_eq!(path(b"file:///a/../etc"), None);
        assert_eq!(path(b"file://localhost/a"), Some("/a".into()));
    }
}
