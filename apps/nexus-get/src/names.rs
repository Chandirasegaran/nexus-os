//! Names of downloaded files. A server or a page suggests them, so they are
//! never trusted: a name stays in its folder, is not hidden, and never takes
//! the place of a file that is there.

use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use percent_encoding::percent_decode_str;

/// Linux takes 255 bytes; ` (999).part` must still fit.
const LONGEST: usize = 200;
/// How many numbers are tried before giving up.
const MOST: u32 = 999;

/// `name` as a plain file name, or `download`.
pub fn sanitize(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let plain: String = base
        .chars()
        .filter(|c| {
            // Control characters, and those that turn the writing around, so
            // that `gpj.exe` cannot look like `exe.jpg`.
            !c.is_control()
                && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect();
    let plain = plain.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if plain.is_empty() {
        return "download".into();
    }
    if plain.len() <= LONGEST {
        return plain.to_owned();
    }
    let (stem, ending) = split(plain);
    let ending = if ending.len() > 20 { "" } else { ending };
    let mut end = (LONGEST - ending.len()).min(stem.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ending}", &stem[..end])
}

/// `a.tar.gz` into `a` and `.tar.gz`.
fn split(name: &str) -> (&str, &str) {
    let Some(mut at) = name.rfind('.').filter(|&at| at > 0) else {
        return (name, "");
    };
    if name[..at].ends_with(".tar") && at > 4 {
        at -= 4;
    }
    name.split_at(at)
}

/// The name itself for 0, else `a (1).iso`.
pub fn numbered(name: &str, n: u32) -> String {
    if n == 0 {
        return name.to_owned();
    }
    let (stem, ending) = split(name);
    format!("{stem} ({n}){ending}")
}

/// The name a server gives in `Content-Disposition`.
pub fn from_disposition(value: &str) -> Option<String> {
    let mut plain = None;
    let mut rest = value;
    while let Some((_, after)) = rest.split_once(';') {
        let after = after.trim_start();
        let (key, mut tail) = after.split_once('=').unwrap_or((after, ""));
        let key = key.trim().to_ascii_lowercase();
        let word = if let Some(quoted) = tail.strip_prefix('"') {
            let mut out = String::new();
            let mut chars = quoted.char_indices();
            let mut end = quoted.len();
            while let Some((i, c)) = chars.next() {
                match c {
                    '\\' => out.extend(chars.next().map(|(_, c)| c)),
                    '"' => {
                        end = i + 1;
                        break;
                    }
                    c => out.push(c),
                }
            }
            tail = &quoted[end..];
            out
        } else {
            let end = tail.find(';').unwrap_or(tail.len());
            let word = tail[..end].trim().to_owned();
            tail = &tail[end..];
            word
        };
        match key.as_str() {
            // RFC 5987: charset'language'percent-encoded.
            "filename*" => {
                let mut parts = word.splitn(3, '\'');
                if let (Some(set), Some(_), Some(text)) = (parts.next(), parts.next(), parts.next())
                    && set.eq_ignore_ascii_case("utf-8")
                    && let Ok(name) = percent_decode_str(text).decode_utf8()
                {
                    return Some(name.into_owned());
                }
            }
            "filename" => plain = Some(word),
            _ => {}
        }
        rest = tail;
    }
    plain.filter(|n| !n.is_empty())
}

/// The last part of an address's path.
pub fn from_url(url: &str) -> Option<String> {
    let path = url.split_once("://")?.1.split(['?', '#']).next()?;
    let (_, last) = path.rsplit_once('/')?;
    let name = percent_decode_str(last).decode_utf8_lossy().into_owned();
    (!name.is_empty()).then_some(name)
}

/// A new file `<name>.part` in `folder`, numbered if there is one already.
pub fn create_part(folder: &Path, name: &str) -> io::Result<(File, PathBuf)> {
    for n in 0..=MOST {
        let path = folder.join(format!("{}.part", numbered(name, n)));
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((file, path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Give the finished part its name, or the next free number. Never takes the
/// place of anything.
pub fn finish(part: &Path, folder: &Path, name: &str) -> io::Result<PathBuf> {
    for n in 0..=MOST {
        let path = folder.join(numbered(name, n));
        match rename_new(part, &path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Rename only onto a name that is free.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other);
    let (a, b) = (c(from)?, c(to)?);
    // SAFETY: two NUL-terminated strings that live through the call.
    let done = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if done == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        // A file system that cannot promise it, such as NTFS over FUSE: look
        // first. Only a file made in this very moment could be lost.
        Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP) => {
            if to.symlink_metadata().is_ok() {
                Err(io::ErrorKind::AlreadyExists.into())
            } else {
                std::fs::rename(from, to)
            }
        }
        _ => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stays_in_its_folder() {
        for (given, kept) in [
            ("a.iso", "a.iso"),
            ("../../etc/passwd", "passwd"),
            ("..\\..\\boot.ini", "boot.ini"),
            (".bashrc", "bashrc"),
            ("..", "download"),
            ("", "download"),
            ("/", "download"),
            (" . .x. ", "x"),
            ("a\nb\0c\u{7f}", "abc"),
            ("photo\u{202e}gpj.exe", "photogpj.exe"),
            ("தமிழ்.iso", "தமிழ்.iso"),
        ] {
            assert_eq!(sanitize(given), kept, "{given:?}");
        }
        let long = sanitize(&format!("{}.tar.gz", "é".repeat(300)));
        assert!(
            long.len() <= LONGEST && long.ends_with("é.tar.gz"),
            "{long}"
        );
        assert!(sanitize(&"x".repeat(5000)).len() <= LONGEST);
        assert!(sanitize(&format!("a.{}", "y".repeat(500))).len() <= LONGEST);
    }

    #[test]
    fn numbers_go_before_the_ending() {
        assert_eq!(numbered("a.iso", 1), "a (1).iso");
        assert_eq!(numbered("a.tar.xz", 2), "a (2).tar.xz");
        assert_eq!(numbered("a", 1), "a (1)");
        assert_eq!(numbered(".tar.gz", 1), ".tar (1).gz");
    }

    #[test]
    fn names_from_a_server() {
        let name = |v| from_disposition(v);
        assert_eq!(name("attachment; filename=a.iso").as_deref(), Some("a.iso"));
        assert_eq!(
            name(r#"attachment; filename="a;b \"c\".iso"; size=4"#).as_deref(),
            Some(r#"a;b "c".iso"#)
        );
        assert_eq!(
            name("attachment; filename=plain; filename*=UTF-8''%E2%82%AC.iso").as_deref(),
            Some("€.iso")
        );
        assert_eq!(name("attachment"), None);
        assert_eq!(
            name("attachment; filename=\"unfinished"),
            Some("unfinished".into())
        );
        assert_eq!(
            from_url("http://a/b/c%20d.iso?x=/y").as_deref(),
            Some("c d.iso")
        );
        assert_eq!(from_url("http://a/"), None);
        assert_eq!(from_url("http://a"), None);
        assert_eq!(
            sanitize(&from_url("http://a/%2e%2e%2f%2e%2e%2fx").unwrap()),
            "x"
        );
    }

    #[test]
    fn a_file_that_is_there_stays() {
        let folder = std::env::temp_dir().join(format!("nexus-get-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("a.iso"), "old").unwrap();
        std::os::unix::fs::symlink("nowhere", folder.join("a (1).iso")).unwrap();
        let (_, first) = create_part(&folder, "a.iso").unwrap();
        let (_, second) = create_part(&folder, "a.iso").unwrap();
        assert_eq!(first, folder.join("a.iso.part"));
        assert_eq!(second, folder.join("a (1).iso.part"));
        std::fs::write(&first, "new").unwrap();
        assert_eq!(
            finish(&first, &folder, "a.iso").unwrap(),
            folder.join("a (2).iso")
        );
        assert_eq!(std::fs::read(folder.join("a.iso")).unwrap(), b"old");
        assert!(!first.exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
