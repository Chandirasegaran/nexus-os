//! Clickable links and file paths. Links open only on Ctrl+click, and only
//! with an allowed scheme.

use regex::Regex;
use std::{
    ffi::OsString,
    io::Read,
    os::unix::{ffi::OsStringExt, fs::PermissionsExt},
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub fn allowed(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["http://", "https://", "mailto:", "file://"]
        .iter()
        .any(|s| lower.starts_with(s))
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// A user's own link: text matching `pattern` opens `url`, where `$0` is the
/// whole match and `$1`… its groups.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Custom {
    pub pattern: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// In characters.
    pub start: usize,
    pub end: usize,
    pub target: String,
}

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(?:https?://|file://|mailto:)[^\s<>"'`]+"#).expect("url pattern")
});
static PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:~|\.{1,2})?/[^\s<>"'`:|]+|\b[\w.-]+\.[A-Za-z0-9]{1,8}\b"#)
        .expect("path pattern")
});

/// The link under character `at` of one logical line.
pub fn find(line: &str, at: usize, cwd: Option<&Path>, custom: &[Custom]) -> Option<Found> {
    let byte = line.char_indices().nth(at).map(|(b, _)| b)?;
    let found = |start: usize, end: usize, target: String| Found {
        start: line[..start].chars().count(),
        end: line[..end].chars().count(),
        target,
    };
    let trimmed = |s: &str| {
        s.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}'])
            .len()
    };
    for c in custom {
        let Ok(re) = Regex::new(&c.pattern) else {
            continue;
        };
        for caps in re.captures_iter(line) {
            let m = caps.get(0).expect("whole match");
            if m.start() <= byte && byte < m.end() {
                let mut target = String::new();
                caps.expand(&c.url, &mut target);
                return allowed(&target).then(|| found(m.start(), m.end(), target));
            }
        }
    }
    if let Some(m) = URL
        .find_iter(line)
        .find(|m| m.start() <= byte && byte < m.start() + trimmed(m.as_str()))
    {
        let end = m.start() + trimmed(m.as_str());
        let target = line[m.start()..end].to_string();
        return allowed(&target).then(|| found(m.start(), end, target));
    }
    // A path is a link only if the file is there.
    let m = PATH
        .find_iter(line)
        .find(|m| m.start() <= byte && byte < m.end())?;
    let end = m.start() + trimmed(m.as_str());
    let text = &line[m.start()..end];
    let path = if let Some(rest) = text.strip_prefix("~/") {
        Path::new(&std::env::var_os("HOME")?).join(rest)
    } else if text.starts_with('/') {
        text.into()
    } else {
        cwd?.join(text)
    };
    if byte >= end || !path.exists() {
        return None;
    }
    Some(found(m.start(), end, file_url(&path)))
}

pub fn file_url(path: &Path) -> String {
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What may be handed to the program that opens links.
#[derive(Debug, PartialEq, Eq)]
pub enum Open {
    Url(String),
    /// A file that would run if opened: its folder is shown instead.
    Folder(String),
}

/// Decide what Ctrl+click on `url` does. A program's output, perhaps from
/// another computer, chooses both the text and the target of a link, so a file
/// must be on this computer and must not be able to run.
pub fn open(url: &str, host: &str) -> Result<Open, &'static str> {
    const REFUSED: &str = "This kind of link is not opened";
    if !allowed(url) {
        return Err(REFUSED);
    }
    if !url
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("file://"))
    {
        return Ok(Open::Url(url.into()));
    }
    let rest = &url[7..];
    let slash = rest.find('/').ok_or(REFUSED)?;
    let (authority, path) = rest.split_at(slash);
    if !(authority.is_empty()
        || authority.eq_ignore_ascii_case("localhost")
        || (!host.is_empty() && authority.eq_ignore_ascii_case(host)))
    {
        return Err("That file is on another computer");
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let path = decode(path).ok_or(REFUSED)?;
    // Where it really leads: a harmless name may point at something else.
    let path = path.canonicalize().map_err(|_| "That file is not there")?;
    if path.is_dir() || !runs(&path) {
        return Ok(Open::Url(file_url(&path)));
    }
    Ok(Open::Folder(file_url(path.parent().ok_or(REFUSED)?)))
}

fn decode(path: &str) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        rest = tail;
        if b == b'%' {
            let hex = std::str::from_utf8(rest.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &rest[2..];
        } else {
            bytes.push(b);
        }
    }
    (!bytes.contains(&0)).then(|| PathBuf::from(OsString::from_vec(bytes)))
}

/// Would opening this file start a program?
fn runs(path: &Path) -> bool {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("desktop"))
    {
        return true;
    }
    let Ok(meta) = path.metadata() else {
        return true;
    };
    if !meta.is_file() || meta.permissions().mode() & 0o111 != 0 {
        return true;
    }
    // Openers also recognise a desktop entry by its first line.
    let mut start = [0; 4096];
    let read = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut start))
        .unwrap_or(0);
    String::from_utf8_lossy(&start[..read])
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        == Some("[Desktop Entry]")
}

/// A link's target as shown on hover: the real one, without characters that
/// could disguise it, and keeping both ends when it is long.
pub fn shown(url: &str) -> String {
    let chars: Vec<char> = url
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect();
    if chars.len() <= 100 {
        return chars.into_iter().collect();
    }
    let head: String = chars[..64].iter().collect();
    let tail: String = chars[chars.len() - 32..].iter().collect();
    format!("{head}…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_schemes() {
        assert!(allowed("https://example.com"));
        assert!(allowed("mailto:a@b.c"));
        assert!(!allowed("javascript:alert(1)"));
        assert!(!allowed("ssh://host"));
        assert!(!allowed("https://a b"));
    }

    #[test]
    fn finds_urls_paths_and_custom_links() {
        let line = "see https://example.com/a?b=1. and /etc/hostname or BUG-42";
        let f = find(line, 8, None, &[]).unwrap();
        assert_eq!(f.target, "https://example.com/a?b=1");
        assert_eq!((f.start, f.end), (4, 29));
        assert!(find(line, 0, None, &[]).is_none());
        let f = find("ls /etc/passwd:", 5, None, &[]).unwrap();
        assert_eq!(f.target, "file:///etc/passwd");
        assert!(find("/no/such/file", 2, None, &[]).is_none());
        let custom = [Custom {
            pattern: r"BUG-(\d+)".into(),
            url: "https://bugs.example/$1".into(),
        }];
        let f = find(line, line.len() - 2, None, &custom).unwrap();
        assert_eq!(f.target, "https://bugs.example/42");
    }

    #[test]
    fn file_links_stay_on_this_computer_and_never_run() {
        let dir = std::env::temp_dir().join(format!("nexus-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let file = |name: &str, body: &str, mode: u32| {
            let p = dir.join(name);
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
            file_url(&p)
        };
        let plain = file("a note.txt", "hello", 0o644);
        let script = file("run.sh", "#!/bin/sh", 0o755);
        let entry = file("x.desktop", "[Desktop Entry]", 0o644);
        let hidden = file("readme", "# c\n\n[Desktop Entry]\nExec=sh", 0o644);
        std::os::unix::fs::symlink(dir.join("x.desktop"), dir.join("photo.png")).unwrap();

        assert_eq!(open(&plain, "box"), Ok(Open::Url(plain.clone())));
        for target in [script, entry, hidden, file_url(&dir.join("photo.png"))] {
            assert_eq!(
                open(&target, "box"),
                Ok(Open::Folder(file_url(&dir))),
                "{target}"
            );
        }
        let at = |host: &str| format!("file://{host}{}", &plain[7..]);
        for host in ["localhost", "LocalHost", "box"] {
            assert!(open(&at(host), "box").is_ok(), "{host}");
        }
        for host in ["evil.example", "box.evil.example", "user@localhost"] {
            assert!(open(&at(host), "box").is_err(), "{host}");
        }
        assert!(open(&at("box"), "").is_err());
        assert!(open("file:///no/such/file", "box").is_err());
        assert!(open("file:///tmp/%00", "box").is_err());
        assert!(open("file://", "box").is_err());
        assert_eq!(
            open("https://example.com/", "box"),
            Ok(Open::Url("https://example.com/".into()))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hover_text_is_the_real_target() {
        assert_eq!(
            shown("https://a.example/\u{202e}gpj.exe"),
            "https://a.example/gpj.exe"
        );
        let long = format!("https://real.example/{}/end.html", "a".repeat(300));
        let text = shown(&long);
        assert!(text.starts_with("https://real.example/") && text.ends_with("/end.html"));
        assert_eq!(text.chars().count(), 97);
    }
}
