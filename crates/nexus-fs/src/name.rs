//! File names: what is allowed, how they are shown and ordered.

use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

/// The longest name Linux file systems take, in bytes.
pub const MAX: usize = 255;

/// A name as it may be shown. Characters that could make a name look like
/// something else (direction overrides, control characters) are made visible,
/// so that `exe.pdf` written backwards cannot pose as a PDF.
pub fn shown(name: &OsStr) -> String {
    name.to_string_lossy()
        .chars()
        .map(|c| match c {
            '\n' | '\r' => '\u{2424}',
            '\t' => ' ',
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' => '\u{fffd}',
            '\u{2028}' | '\u{2029}' | '\u{2066}'..='\u{2069}' => '\u{fffd}',
            c if c.is_control() => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// Why a typed name cannot be used.
pub fn check(name: &OsStr) -> Result<(), &'static str> {
    let b = name.as_bytes();
    if b.is_empty() {
        Err("Type a name")
    } else if b == b"." || b == b".." {
        Err("This name is reserved")
    } else if b.contains(&b'/') {
        Err("A name cannot contain /")
    } else if b.contains(&0) {
        Err("A name cannot contain a zero byte")
    } else if b.len() > MAX {
        Err("The name is too long")
    } else {
        Ok(())
    }
}

/// Where the ending starts: `photo.jpg` → 5, `a.tar.gz` → 1. A leading dot is
/// part of the name, and folders have no ending.
pub fn stem_len(name: &OsStr, is_dir: bool) -> usize {
    let b = name.as_bytes();
    if is_dir {
        return b.len();
    }
    let dot = |b: &[u8]| b.iter().rposition(|&c| c == b'.').filter(|&i| i > 0);
    let Some(i) = dot(b) else { return b.len() };
    // Not an ending when it is long or has a space: "Mr. Smith".
    if b.len() - i > 9 || b[i..].contains(&b' ') {
        return b.len();
    }
    match dot(&b[..i]) {
        Some(j) if &b[j..i] == b".tar" => j,
        _ => i,
    }
}

/// `stem` cut to `max` bytes without splitting a character.
fn cut(stem: &[u8], max: usize) -> &[u8] {
    if stem.len() <= max {
        return stem;
    }
    let mut n = max;
    while n > 0 && (stem[n] & 0xc0) == 0x80 {
        n -= 1;
    }
    &stem[..n]
}

/// `stem + tail + ending`, kept within [`MAX`].
pub fn with_tail(name: &OsStr, tail: &str, is_dir: bool) -> OsString {
    let b = name.as_bytes();
    let at = stem_len(name, is_dir);
    let (mut stem, mut ext) = b.split_at(at);
    if ext.len() + tail.len() >= MAX {
        (stem, ext) = (b, b"");
    }
    let mut out = cut(stem, MAX - tail.len() - ext.len()).to_vec();
    out.extend_from_slice(tail.as_bytes());
    out.extend_from_slice(ext);
    OsString::from_vec(out)
}

/// The first of `name`, `name (2)`, `name (3)` … that is free in `dir`.
pub fn free_in(dir: &Path, name: &OsStr, is_dir: bool) -> OsString {
    let taken = |n: &OsStr| dir.join(n).symlink_metadata().is_ok();
    if !taken(name) {
        return name.to_owned();
    }
    (2u64..)
        .map(|i| with_tail(name, &format!(" ({i})"), is_dir))
        .find(|n| !taken(n))
        .unwrap_or_else(|| name.to_owned())
}

/// The name with everything FAT, exFAT and NTFS refuse replaced by `_`.
pub fn for_windows_disks(name: &OsStr) -> OsString {
    let mut s: String = name
        .to_string_lossy()
        .chars()
        .map(|c| match c {
            '"' | '*' | '/' | ':' | '<' | '>' | '?' | '\\' | '|' => '_',
            c if c.is_control() || c == '\u{fffd}' => '_',
            c => c,
        })
        .collect();
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    if s.is_empty() {
        s.push('_');
    }
    s.into()
}

/// Order as people read: case aside, numbers by value (`a2` before `a10`).
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut s = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        if !(s.is_empty() && c == '0') {
                            s.push(c);
                        }
                    }
                    s
                };
                let (m, n) = (take(&mut x), take(&mut y));
                match m.len().cmp(&n.len()).then_with(|| m.cmp(&n)) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            (Some(c), Some(d)) => {
                match c.to_lowercase().cmp(d.to_lowercase()) {
                    Ordering::Equal => {}
                    o => return o,
                }
                x.next();
                y.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn tricks_are_shown() {
        assert_eq!(shown(OsStr::new("a\u{202e}fdp.exe")), "a\u{fffd}fdp.exe");
        assert_eq!(shown(OsStr::new("two\nlines")), "two\u{2424}lines");
        assert_eq!(shown(OsStr::new("தமிழ் 😀.odt")), "தமிழ் 😀.odt");
        assert_eq!(shown(OsStr::from_bytes(b"a\xffb")), "a\u{fffd}b");
    }

    #[test]
    fn endings_and_numbers() {
        let w = |n: &str, d| {
            with_tail(OsStr::new(n), " (2)", d)
                .to_string_lossy()
                .into_owned()
        };
        assert_eq!(w("photo.jpg", false), "photo (2).jpg");
        assert_eq!(w("a.tar.gz", false), "a (2).tar.gz");
        assert_eq!(w(".bashrc", false), ".bashrc (2)");
        assert_eq!(w("v1.2", true), "v1.2 (2)");
        assert_eq!(w("Mr. Smith", false), "Mr. Smith (2)");
        let long = "க".repeat(90) + ".odt";
        let out = with_tail(OsStr::new(&long), " (2)", false);
        assert!(out.len() <= MAX && out.to_str().unwrap().ends_with(" (2).odt"));
    }

    #[test]
    fn natural_order_and_windows_names() {
        let mut v = ["a10", "A2", "a1", "b", "a02x"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a1", "A2", "a02x", "a10", "b"]);
        assert_eq!(for_windows_disks(OsStr::new("a:b?. ")), "a_b_");
        assert!(check(OsStr::new("a/b")).is_err());
        assert!(check(OsStr::new("..")).is_err());
        assert!(check(OsStr::new("ok")).is_ok());
    }
}
