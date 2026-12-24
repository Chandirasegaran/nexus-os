//! Types, untrusted-input cleaning and URI encoding shared between the
//! `FileChooser` portal backend and the `nexus-portal-files` window.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_encode};
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

pub const MAX_TITLE: usize = 200;
pub const MAX_LABEL: usize = 80;
pub const MAX_BUTTON: usize = 40;
pub const MAX_PATTERN: usize = 256;
pub const MAX_FILTERS: usize = 64;
pub const MAX_RULES: usize = 256;
pub const MAX_CHOICES: usize = 32;
pub const MAX_OPTIONS: usize = 64;
pub const MAX_FILES: usize = 4096;
pub const MAX_PATH_BYTES: usize = 4096;
pub const MAX_NAME_BYTES: usize = 255;
pub const MAX_IPC_BYTES: usize = 4 << 20;

const URI_KEPT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PickerMode {
    OpenFile { multiple: bool, directory: bool },
    SaveFile { current_name: String },
    SaveFiles { files: Vec<Vec<u8>> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilterKind {
    Glob,
    Mime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterRule {
    pub kind: FilterKind,
    pub pattern: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filter {
    pub name: String,
    pub rules: Vec<FilterRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub options: Vec<(String, String)>,
    pub selected: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickerRequest {
    pub mode: PickerMode,
    pub app_key: String,
    pub app_name: String,
    pub parent_window: Option<String>,
    pub title: String,
    pub accept_label: String,
    pub current_folder: Option<Vec<u8>>,
    pub filters: Vec<Filter>,
    pub current_filter: Option<usize>,
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickerAnswer {
    pub paths: Vec<Vec<u8>>,
    pub current_filter: Option<Filter>,
    pub choices: Vec<(String, String)>,
}

/// Strip bidi overrides and control characters from text sent by other programs.
pub fn clean_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if out.chars().count() >= max_chars {
            break;
        }
        match ch {
            '\n' | '\r' | '\t' => out.push(' '),
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{2066}'..='\u{2069}' => out.push('\u{fffd}'),
            c if c.is_control() => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
    out.trim().to_owned()
}

/// Strip trailing NUL bytes from a D-Bus `ay` byte path and reject invalid paths.
pub fn sanitize_folder_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    let bytes = strip_trailing_nul(raw);
    if bytes.is_empty()
        || bytes.len() > MAX_PATH_BYTES
        || bytes.contains(&0)
        || !bytes.starts_with(b"/")
    {
        return None;
    }
    let path = path_from_bytes(bytes);
    path.components()
        .all(|c| c != Component::ParentDir)
        .then(|| bytes.to_vec())
}

/// Validate a single file name component (not empty, no `/`, no NUL, not `.`/`..`).
pub fn sanitize_file_name(raw: &[u8]) -> Option<Vec<u8>> {
    let bytes = strip_trailing_nul(raw);
    if bytes.is_empty()
        || bytes.len() > MAX_NAME_BYTES
        || bytes == b"."
        || bytes == b".."
        || bytes.contains(&b'/')
        || bytes.contains(&0)
    {
        return None;
    }
    Some(bytes.to_vec())
}

/// Clean a suggested save name from a program.
pub fn sanitize_save_name(raw: &str) -> String {
    let cleaned = clean_text(raw, MAX_NAME_BYTES);
    let base = cleaned.rsplit('/').next().unwrap_or("");
    let bytes = base.as_bytes();
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.len() > MAX_NAME_BYTES {
        String::new()
    } else {
        base.to_owned()
    }
}

/// Extract a Wayland `xdg_foreign` handle from `parent_window`.
pub fn sanitize_parent_window(raw: &str) -> Option<String> {
    let handle = raw.strip_prefix("wayland:")?;
    let valid =
        !handle.is_empty() && handle.len() <= 256 && handle.bytes().all(|b| b.is_ascii_graphic());
    valid.then(|| handle.to_owned())
}

fn strip_trailing_nul(mut raw: &[u8]) -> &[u8] {
    while let Some(rest) = raw.strip_suffix(b"\0") {
        raw = rest;
    }
    raw
}

pub fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes.to_vec()))
}

pub fn bytes_from_path(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}

pub fn os_from_bytes(bytes: &[u8]) -> OsString {
    OsString::from_vec(bytes.to_vec())
}

pub fn shown_bytes(bytes: &[u8]) -> String {
    nexus_fs::name::shown(OsStr::from_bytes(bytes))
}

/// Percent-encode raw path bytes into a `file://` URI.
pub fn file_uri(path_bytes: &[u8]) -> String {
    format!("file://{}", percent_encode(path_bytes, URI_KEPT))
}

pub fn file_uri_path(path: &Path) -> String {
    file_uri(path.as_os_str().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_text_and_names_are_cleaned() {
        assert_eq!(
            clean_text("Open\nfile\u{202e}exe", 50),
            "Open file\u{fffd}exe"
        );
        assert_eq!(clean_text(&"a".repeat(300), 10).chars().count(), 10);
        assert_eq!(sanitize_save_name("../etc/passwd"), "passwd");
        assert_eq!(sanitize_save_name(".."), "");
        assert_eq!(sanitize_save_name("report.pdf"), "report.pdf");
        assert_eq!(sanitize_file_name(b"a\xffb\0"), Some(b"a\xffb".to_vec()));
        assert_eq!(sanitize_file_name(b"a/b"), None);
        assert_eq!(sanitize_file_name(b".."), None);
    }

    #[test]
    fn byte_paths_and_uris_preserve_non_utf8() {
        let raw = b"/tmp/caf\xff/a b#1%\0";
        let folder = sanitize_folder_bytes(raw).unwrap();
        assert_eq!(folder, b"/tmp/caf\xff/a b#1%");
        assert_eq!(file_uri(&folder), "file:///tmp/caf%FF/a%20b%231%25");
        assert_eq!(sanitize_folder_bytes(b"/tmp/../etc\0"), None);
        assert_eq!(sanitize_folder_bytes(b"relative/path"), None);
    }

    #[test]
    fn parent_window_only_takes_safe_wayland_handles() {
        assert_eq!(
            sanitize_parent_window("wayland:abc-123_XYZ"),
            Some("abc-123_XYZ".into())
        );
        assert_eq!(sanitize_parent_window("x11:0x1234"), None);
        assert_eq!(sanitize_parent_window("wayland:bad\nhandle"), None);
        assert_eq!(sanitize_parent_window("wayland:"), None);
    }
}
