//! Saving the administrator's file, through the small helper and one question.

use nexus_edit::file::{self, Encoding, Eol, Stamp};
use ropey::Rope;
use std::path::Path;

pub fn write(
    path: &Path,
    read: Option<&Stamp>,
    rope: &Rope,
    encoding: Encoding,
    eol: Eol,
) -> Result<(), String> {
    let path = nexus_fs::save::target(path).map_err(|e| e.to_string())?;
    // What the file held when it was read; the helper compares.
    let old = match read.and_then(|s| s.hash) {
        Some(h) => h,
        None => std::fs::File::open(&path)
            .and_then(file::hash)
            .map_err(|e| e.to_string())?,
    };
    let mut bytes = Vec::new();
    file::encode(rope, encoding, eol, &mut bytes).map_err(|e| e.to_string())?;
    nexus_admin::write(&path, &old, &bytes)
}
