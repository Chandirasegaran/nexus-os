//! The library: Pictures and the folders a person adds, by month, with
//! favourites and albums. Nothing leaves the computer.

use crate::decode::is_picture;
use crate::folder;
use chrono::{DateTime, Datelike, Local, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Album {
    pub name: String,
    pub pictures: Vec<PathBuf>,
}

/// What the person told us, kept in `library.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    /// Folders besides Pictures.
    pub folders: Vec<PathBuf>,
    pub favourites: Vec<PathBuf>,
    pub albums: Vec<Album>,
    /// The mouse wheel zooms instead of stepping.
    pub wheel_zooms: bool,
}

impl Store {
    pub fn load(dir: &Path) -> Self {
        let mut text = String::new();
        fs::File::open(dir.join("library.json"))
            .and_then(|f| f.take(16 << 20).read_to_string(&mut text))
            .ok()
            .and_then(|_| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let data = serde_json::to_vec_pretty(self)?;
        nexus_fs::save::save(&dir.join("library.json"), &dir.join("backup"), |w| {
            w.write_all(&data)
        })
        .map(|_| ())
    }

    pub fn is_favourite(&self, path: &Path) -> bool {
        self.favourites.iter().any(|p| p == path)
    }

    pub fn favourite(&mut self, path: &Path) -> bool {
        match self.favourites.iter().position(|p| p == path) {
            Some(i) => {
                self.favourites.remove(i);
                false
            }
            None => {
                self.favourites.push(path.to_owned());
                true
            }
        }
    }
}

pub fn pictures_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()));
    std::env::var_os("XDG_PICTURES_DIR").map_or_else(|| home.join("Pictures"), PathBuf::from)
}

#[derive(Debug, Clone)]
pub struct Item {
    pub path: PathBuf,
    pub mtime: i64,
    /// When it was taken, or else last changed.
    pub date: NaiveDateTime,
}

/// The camera's date, from the file's header alone.
fn taken(path: &Path) -> Option<NaiveDateTime> {
    let ending = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(
        ending.as_str(),
        "jpg" | "jpeg" | "tif" | "tiff" | "heic" | "heif"
    ) {
        return None;
    }
    let mut file = BufReader::new(fs::File::open(path).ok()?);
    let data = exif::Reader::new().read_from_container(&mut file).ok()?;
    let field = data.get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)?;
    let exif::Value::Ascii(parts) = &field.value else {
        return None;
    };
    let text = std::str::from_utf8(parts.first()?).ok()?;
    NaiveDateTime::parse_from_str(text.trim(), "%Y:%m:%d %H:%M:%S").ok()
}

/// Every picture under `roots`, newest first. Hidden things and links to
/// folders are left alone.
pub fn scan(roots: &[PathBuf]) -> Vec<Item> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut todo: Vec<(PathBuf, u8)> = roots.iter().map(|r| (r.clone(), 0)).collect();
    while let Some((dir, depth)) = todo.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < 12 {
                    todo.push((path, depth + 1));
                }
            } else if is_picture(&path)
                && out.len() < 200_000
                && let Ok(meta) = fs::metadata(&path)
                && meta.is_file()
                && seen.insert(path.clone())
            {
                let changed: DateTime<Local> =
                    meta.modified().unwrap_or(std::time::UNIX_EPOCH).into();
                let mtime = changed.timestamp();
                let date = taken(&path).unwrap_or_else(|| changed.naive_local());
                out.push(Item { path, mtime, date });
            }
        }
    }
    out.sort_by(|a, b| {
        b.date
            .cmp(&a.date)
            .then_with(|| folder::natural(&folder::name(&a.path), &folder::name(&b.path)))
    });
    out
}

/// Every word typed is in the name or the date (`2026-12-24`, `24 December`).
pub fn matches(item: &Item, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let hay = format!(
        "{} {}",
        folder::name(&item.path),
        item.date.format("%Y-%m-%d %-d %B %Y")
    )
    .to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| hay.contains(w))
}

pub const CELL: f32 = 152.0;
pub const GAP: f32 = 8.0;
pub const HEAD: f32 = 40.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Month(String),
    /// Indexes into the shown pictures.
    Tiles(std::ops::Range<usize>),
}

impl Row {
    pub fn height(&self) -> f32 {
        match self {
            Row::Month(_) => HEAD,
            Row::Tiles(_) => CELL + GAP,
        }
    }
}

/// The grid as rows, a heading before each month.
pub fn rows<'a>(dates: impl Iterator<Item = &'a NaiveDateTime>, columns: usize) -> Vec<Row> {
    let columns = columns.max(1);
    let mut out: Vec<Row> = Vec::new();
    let mut month = None;
    for (i, d) in dates.enumerate() {
        if month != Some((d.year(), d.month())) {
            month = Some((d.year(), d.month()));
            out.push(Row::Month(d.format("%B %Y").to_string()));
        }
        match out.last_mut() {
            Some(Row::Tiles(r)) if r.len() < columns => r.end = i + 1,
            _ => out.push(Row::Tiles(i..i + 1)),
        }
    }
    out
}

/// The rows that show between `from` and `from + height`, with the room
/// above and below them.
pub fn visible(rows: &[Row], from: f32, height: f32) -> (std::ops::Range<usize>, f32, f32) {
    let mut y = 0.0;
    let (mut first, mut last, mut above, mut until) = (None, 0, 0.0, 0.0);
    for (i, r) in rows.iter().enumerate() {
        let end = y + r.height();
        if end > from - CELL && y < from + height + CELL {
            if first.is_none() {
                first = Some(i);
                above = y;
            }
            last = i + 1;
            until = end;
        }
        y = end;
    }
    match first {
        Some(f) => (f..last, above, y - until),
        None => (0..0, 0.0, y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn months_search_and_what_shows() {
        let d = [
            at("2026-12-24 10:00"),
            at("2026-12-01 10:00"),
            at("2026-12-01 09:00"),
            at("2025-03-14 09:00"),
        ];
        let r = rows(d.iter(), 2);
        assert_eq!(
            r,
            [
                Row::Month("December 2026".into()),
                Row::Tiles(0..2),
                Row::Tiles(2..3),
                Row::Month("March 2025".into()),
                Row::Tiles(3..4),
            ]
        );
        let many = rows(std::iter::repeat_n(&d[0], 10_000), 5);
        let (seen, above, below) = visible(&many, 50_000.0, 600.0);
        assert!(seen.len() < 12 && above > 40_000.0 && below > 0.0);
        let item = Item {
            path: "/x/Beach.jpg".into(),
            mtime: 0,
            date: d[0],
        };
        assert!(matches(&item, "beach 24 december") && matches(&item, "2026-12"));
        assert!(!matches(&item, "march"));
    }
}
