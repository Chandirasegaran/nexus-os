//! Pure logic for archive browsing, filtering, sorting, formatting, and URI parsing.
//! Contains no iced types.

use nexus_fs::archive::{Listed, glob_match};
use nexus_fs::name;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Browse,
    Create,
    Tools,
    Queue,
}

impl Page {
    pub const ALL: [Page; 4] = [Page::Browse, Page::Create, Page::Tools, Page::Queue];

    pub fn label(self) -> &'static str {
        match self {
            Page::Browse => "Browse",
            Page::Create => "Create",
            Page::Tools => "Tools",
            Page::Queue => "Queue",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterKind {
    #[default]
    All,
    Files,
    Folders,
    Documents,
    Images,
    Code,
    Archives,
}

impl FilterKind {
    pub const ALL: [FilterKind; 7] = [
        FilterKind::All,
        FilterKind::Files,
        FilterKind::Folders,
        FilterKind::Documents,
        FilterKind::Images,
        FilterKind::Code,
        FilterKind::Archives,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FilterKind::All => "All",
            FilterKind::Files => "Files",
            FilterKind::Folders => "Folders",
            FilterKind::Documents => "Docs",
            FilterKind::Images => "Images",
            FilterKind::Code => "Code",
            FilterKind::Archives => "Archives",
        }
    }

    pub fn matches(self, dir: bool, path: &Path) -> bool {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        match self {
            FilterKind::All => true,
            FilterKind::Files => !dir,
            FilterKind::Folders => dir,
            FilterKind::Documents => {
                !dir && matches!(
                    ext.as_str(),
                    "txt" | "md" | "pdf" | "doc" | "docx" | "odt" | "csv" | "rtf"
                )
            }
            FilterKind::Images => {
                !dir && matches!(
                    ext.as_str(),
                    "png"
                        | "jpg"
                        | "jpeg"
                        | "webp"
                        | "gif"
                        | "svg"
                        | "bmp"
                        | "tiff"
                        | "avif"
                        | "heic"
                )
            }
            FilterKind::Code => {
                !dir && matches!(
                    ext.as_str(),
                    "rs" | "py"
                        | "js"
                        | "ts"
                        | "c"
                        | "h"
                        | "cpp"
                        | "go"
                        | "java"
                        | "sh"
                        | "toml"
                        | "json"
                        | "yaml"
                        | "yml"
                        | "html"
                        | "css"
                )
            }
            FilterKind::Archives => {
                !dir && matches!(
                    ext.as_str(),
                    "zip"
                        | "7z"
                        | "rar"
                        | "tar"
                        | "gz"
                        | "xz"
                        | "zst"
                        | "bz2"
                        | "iso"
                        | "deb"
                        | "rpm"
                        | "cab"
                        | "lzh"
                        | "arj"
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub packed: Option<u64>,
    pub crc32: Option<u32>,
    pub mtime: Option<i64>,
    pub encrypted: bool,
}

/// Folders first, then naturally sorted by name. Filters apply across full paths when searching.
pub fn rows(
    items: &[Listed],
    folder: &Path,
    query: &str,
    filter: FilterKind,
    glob_filter: &str,
) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let glob = glob_filter.trim();
    let searching = !query.is_empty() || filter != FilterKind::All || !glob.is_empty();
    let mut found: BTreeMap<(bool, String, PathBuf), Row> = BTreeMap::new();
    let mut put = |path: PathBuf, dir: bool, item: &Listed| {
        let name = if searching {
            path.to_string_lossy()
        } else {
            path.file_name().unwrap_or_default().to_string_lossy()
        }
        .into_owned();
        let row = found
            .entry((!dir, name.to_lowercase(), path.clone()))
            .or_insert(Row {
                path,
                name,
                dir,
                size: 0,
                packed: None,
                crc32: None,
                mtime: None,
                encrypted: false,
            });
        row.size = row.size.saturating_add(item.size);
        if !dir {
            row.packed = item.packed;
            row.crc32 = item.crc32;
        }
        row.mtime = row.mtime.max(item.mtime);
        row.encrypted |= item.encrypted;
    };
    for item in items {
        if searching {
            let full = item.path.to_string_lossy();
            let base = item.path.file_name().unwrap_or_default().to_string_lossy();
            if !query.is_empty() && !full.to_lowercase().contains(&query) {
                continue;
            }
            if !filter.matches(item.dir, &item.path) {
                continue;
            }
            if !glob.is_empty() && !glob_match(glob, &base) && !glob_match(glob, &full) {
                continue;
            }
            put(item.path.clone(), item.dir, item);
            continue;
        }
        let Ok(below) = item.path.strip_prefix(folder) else {
            continue;
        };
        let mut parts = below.components();
        let Some(first) = parts.next() else { continue };
        let deeper = parts.next().is_some();
        put(folder.join(first), deeper || item.dir, item);
    }
    let mut list: Vec<Row> = found.into_values().collect();
    list.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| name::natural(&a.name, &b.name))
    });
    list
}

pub fn size(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if n < 1000.0 {
            return match unit {
                "B" => format!("{bytes} B"),
                _ if n < 10.0 => format!("{n:.1} {unit}"),
                _ => format!("{n:.0} {unit}"),
            };
        }
        n /= 1000.0;
    }
    format!("{n:.1} TB")
}

pub fn format_crc(crc: Option<u32>) -> String {
    crc.map_or_else(String::new, |c| format!("{c:08X}"))
}

pub fn split_patterns(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Parse `text/uri-list` payload into local absolute paths, rejecting `..` and NUL.
pub fn parse_uri_list(data: &[u8]) -> Vec<PathBuf> {
    data.split(|&b| b == b'\n' || b == b'\r' || b == 0)
        .filter(|l| !l.starts_with(b"#"))
        .filter_map(parse_file_uri)
        .collect()
}

pub fn parse_file_uri(uri: &[u8]) -> Option<PathBuf> {
    let rest = uri.strip_prefix(b"file://")?;
    let rest = rest.strip_prefix(b"localhost").unwrap_or(rest);
    if rest.first() != Some(&b'/') {
        return None;
    }
    let decoded: Vec<u8> = percent_encoding::percent_decode(rest).collect();
    if decoded.contains(&0) {
        return None;
    }
    let path = PathBuf::from(OsString::from_vec(decoded));
    path.components()
        .all(|c| c != Component::ParentDir)
        .then_some(path)
}

/// Sanitize a user-entered name for a folder or entry rename.
pub fn clean_entry_name(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a name");
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains('/') || trimmed.contains('\0') {
        return Err("Name cannot contain / or ..");
    }
    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, size: u64, dir: bool) -> Listed {
        Listed {
            path: path.into(),
            size,
            packed: (!dir).then_some(size / 2),
            crc32: (!dir).then_some(0xdead_beef),
            mtime: None,
            dir,
            encrypted: false,
        }
    }

    #[test]
    fn folders_come_from_paths_and_filter() {
        let all = [
            item("b2.txt", 1, false),
            item("b10.txt", 4, false),
            item("a/x.png", 2, false),
            item("a/y/z.rs", 3, false),
        ];
        let top = rows(&all, Path::new(""), "", FilterKind::All, "");
        assert_eq!(top.len(), 3);
        assert_eq!(
            (top[0].name.as_str(), top[0].dir, top[0].size),
            ("a", true, 5)
        );
        // Natural order puts b2.txt before b10.txt.
        assert_eq!(top[1].name, "b2.txt");
        assert_eq!(top[2].name, "b10.txt");
        let imgs = rows(&all, Path::new(""), "", FilterKind::Images, "");
        assert_eq!(imgs.len(), 1);
        assert_eq!(imgs[0].name, "a/x.png");
        let globs = rows(&all, Path::new(""), "", FilterKind::All, "*.rs");
        assert_eq!(globs.len(), 1);
        assert_eq!(globs[0].name, "a/y/z.rs");
        assert_eq!(size(1_500_000), "1.5 MB");
        assert_eq!(format_crc(Some(0x0abc)), "00000ABC");
    }

    #[test]
    fn uri_list_rejects_traversal() {
        let raw = b"file:///tmp/hello%20world.zip\r\nfile:///a/../etc/passwd\r\nhttp://x/y\r\n";
        let got = parse_uri_list(raw);
        assert_eq!(got, vec![PathBuf::from("/tmp/hello world.zip")]);
    }
}
