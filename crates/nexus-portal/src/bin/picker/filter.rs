//! File type labels, sizes, dates and portal filter matching (globs and MIME).

use nexus_fs::Entry;
use nexus_portal::picker::{Filter, FilterKind};
use shell_core::icons::IconId;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Human type description and icon for an entry.
pub fn type_of(ending: &str, is_dir: bool) -> (String, IconId) {
    use IconId::{Archive, Code, Doc, Folder, Image, Media};
    if is_dir {
        return ("Folder".into(), Folder);
    }
    let (words, icon) = match ending {
        "" => ("File", Doc),
        "pdf" => ("PDF document", Doc),
        "doc" | "docx" => ("Word document", Doc),
        "odt" | "rtf" => ("Text document", Doc),
        "xls" | "xlsx" => ("Excel spreadsheet", Doc),
        "ods" | "csv" => ("Spreadsheet", Doc),
        "ppt" | "pptx" | "odp" => ("Presentation", Doc),
        "txt" | "md" | "log" => ("Text", Doc),
        "jpg" | "jpeg" => ("JPEG image", Image),
        "png" => ("PNG image", Image),
        "gif" => ("GIF image", Image),
        "webp" => ("WebP image", Image),
        "bmp" | "tif" | "tiff" | "heic" => ("Picture", Image),
        "svg" => ("SVG drawing", Image),
        "mp3" | "ogg" | "oga" | "flac" | "wav" | "m4a" | "opus" | "aac" => ("Sound", Media),
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "m4v" => ("Video", Media),
        "zip" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "tar" | "rar" | "jar" | "tar.gz"
        | "tar.xz" | "tar.zst" | "tar.bz2" => ("Archive", Archive),
        "deb" => ("Software package", Archive),
        "iso" | "img" => ("Disc image", Archive),
        "exe" | "msi" => ("Windows program", Code),
        "appimage" => ("AppImage program", Code),
        "desktop" => ("Shortcut", Code),
        "sh" | "py" | "pl" | "rb" => ("Script", Code),
        "rs" | "c" | "h" | "cpp" | "hpp" | "java" | "js" | "ts" | "go" | "html" | "css"
        | "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "conf" => ("Source", Code),
        _ => return (format!("{} file", ending.to_uppercase()), Doc),
    };
    (words.into(), icon)
}

fn globs() -> &'static HashMap<String, String> {
    static GLOBS: OnceLock<HashMap<String, String>> = OnceLock::new();
    GLOBS.get_or_init(|| {
        // Missing MIME database on minimal test systems simply falls back to built-ins.
        let text = std::fs::read_to_string("/usr/share/mime/globs2").unwrap_or_default();
        let mut map = HashMap::new();
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut f = line.split(':').skip(1);
            if let (Some(mime), Some(glob)) = (f.next(), f.next())
                && let Some(end) = glob.strip_prefix("*.")
            {
                map.entry(end.to_lowercase())
                    .or_insert_with(|| mime.to_owned());
            }
        }
        map
    })
}

pub fn mime_of(ending: &str, is_dir: bool) -> Option<String> {
    if is_dir {
        return Some("inode/directory".into());
    }
    if let Some(m) = globs().get(ending) {
        return Some(m.clone());
    }
    let last = ending.rsplit('.').next().unwrap_or(ending);
    globs().get(last).cloned().or_else(|| {
        let m = match last {
            "txt" | "md" | "log" => "text/plain",
            "html" | "htm" => "text/html",
            "csv" => "text/csv",
            "json" => "application/json",
            "pdf" => "application/pdf",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "svg" => "image/svg+xml",
            "mp3" => "audio/mpeg",
            "ogg" | "oga" => "audio/ogg",
            "flac" => "audio/flac",
            "wav" => "audio/wav",
            "mp4" => "video/mp4",
            "webm" => "video/webm",
            "zip" => "application/zip",
            "desktop" => "application/x-desktop",
            "sh" => "application/x-shellscript",
            _ => return None,
        };
        Some(m.into())
    })
}

/// Format byte count for table display (`1.2 MB`).
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut unit = "B";
    for u in UNITS {
        v /= 1000.0;
        unit = u;
        if v < 999.5 {
            break;
        }
    }
    if v < 9.95 {
        format!("{v:.1} {unit}")
    } else {
        format!("{v:.0} {unit}")
    }
}

pub fn format_date(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%d-%m-%Y %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// Iterative glob matching (`*`, `?`, `[abc]`), ASCII case-insensitive.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().take(256).collect();
    let t: Vec<char> = text.chars().take(1024).collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if pi < p.len() && p[pi] == '?' {
            pi += 1;
            ti += 1;
        } else if pi < p.len()
            && p[pi] == '['
            && let Some((matched, next_p)) = match_class(&p[pi + 1..], t[ti])
        {
            if matched {
                pi += 1 + next_p;
                ti += 1;
            } else if let Some(sp) = star_p {
                star_t += 1;
                ti = star_t;
                pi = sp + 1;
            } else {
                return false;
            }
        } else if pi < p.len() && p[pi].eq_ignore_ascii_case(&t[ti]) {
            pi += 1;
            ti += 1;
        } else if let Some(sp) = star_p {
            star_t += 1;
            ti = star_t;
            pi = sp + 1;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn match_class(slice: &[char], ch: char) -> Option<(bool, usize)> {
    let close = slice.iter().position(|&c| c == ']')?;
    let body = &slice[..close];
    if body.is_empty() {
        return None;
    }
    let (neg, chars) = match body.first() {
        Some('!' | '^') => (true, &body[1..]),
        _ => (false, body),
    };
    let mut hit = false;
    let mut i = 0;
    while i < chars.len() {
        if i + 2 < chars.len() && chars[i + 1] == '-' {
            let (lo, hi) = (
                chars[i].to_ascii_lowercase(),
                chars[i + 2].to_ascii_lowercase(),
            );
            let c = ch.to_ascii_lowercase();
            hit |= c >= lo && c <= hi;
            i += 3;
        } else {
            hit |= chars[i].eq_ignore_ascii_case(&ch);
            i += 1;
        }
    }
    Some((if neg { !hit } else { hit }, close + 1))
}

fn mime_matches(rule_mime: &str, entry: &Entry) -> bool {
    let rule = rule_mime.trim().to_lowercase();
    if rule == "*/*" {
        return true;
    }
    let Some(actual) = mime_of(&entry.ending(), entry.is_dir()) else {
        return false;
    };
    if let Some(prefix) = rule.strip_suffix("/*") {
        actual
            .split_once('/')
            .is_some_and(|(kind, _)| kind == prefix)
    } else {
        actual == rule
    }
}

/// Folders always pass so users can browse; files must satisfy at least one rule.
pub fn matches_filter(filter: Option<&Filter>, entry: &Entry) -> bool {
    let Some(filter) = filter else {
        return true;
    };
    if entry.is_dir() || filter.rules.is_empty() {
        return true;
    }
    let name = entry.name.to_string_lossy();
    filter.rules.iter().any(|r| match r.kind {
        FilterKind::Glob => glob_match(&r.pattern, &name),
        FilterKind::Mime => mime_matches(&r.pattern, entry),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_fs::Kind;
    use nexus_portal::picker::FilterRule;

    fn entry(name: &str, dir: bool) -> Entry {
        Entry {
            name: name.into(),
            kind: if dir { Kind::Folder } else { Kind::File },
            link: false,
            size: 100,
            mtime: 0,
            mode: 0o644,
            uid: 0,
        }
    }

    #[test]
    fn glob_and_mime_filters_match_and_keep_folders() {
        assert!(glob_match("*.png", "Photo.PNG"));
        assert!(glob_match("report-202?.txt", "report-2026.txt"));
        assert!(glob_match("img_[0-9].jpg", "img_4.jpg"));
        assert!(!glob_match("*.png", "notes.txt"));
        let img = Filter {
            name: "Images".into(),
            rules: vec![FilterRule {
                kind: FilterKind::Mime,
                pattern: "image/*".into(),
            }],
        };
        assert!(matches_filter(Some(&img), &entry("Folder", true)));
        assert!(matches_filter(Some(&img), &entry("a.png", false)));
        assert!(!matches_filter(Some(&img), &entry("a.txt", false)));
    }
}
