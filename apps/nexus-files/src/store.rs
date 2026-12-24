//! What is remembered between runs, and the places people keep files in.

use crate::fileview::Column;
use crate::tab::Looks;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// How a folder looks that was not changed.
    pub usual: Looks,
    /// Looks of folders that were changed from the usual.
    pub views: BTreeMap<PathBuf, Looks>,
    pub hidden: bool,
    pub details: bool,
    pub zoom: f32,
    pub pins: Vec<PathBuf>,
    pub columns: Vec<(Column, f32)>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            usual: Looks::default(),
            views: BTreeMap::new(),
            hidden: false,
            details: false,
            zoom: 1.0,
            pins: Vec::new(),
            columns: vec![
                (Column::Name, 0.0),
                (Column::Modified, 140.0),
                (Column::Type, 130.0),
                (Column::Size, 90.0),
            ],
        }
    }
}

fn file() -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join("files.json"))
}

impl Prefs {
    pub fn load() -> Self {
        let mut p: Prefs = file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        p.zoom = if p.zoom.is_finite() {
            p.zoom.clamp(0.7, 1.8)
        } else {
            1.0
        };
        if p.columns.first().map(|c| c.0) != Some(Column::Name) {
            p.columns = Prefs::default().columns;
        }
        p
    }

    pub fn save(&self) {
        if let (Some(f), Ok(data)) = (file(), serde_json::to_vec(self)) {
            let _ = nexus_config::write_atomic(&f, &data);
        }
    }
}

/// A folder of `user-dirs.dirs`, or the usual name under home.
pub fn user_dir(home: &Path, key: &str, usual: &str) -> PathBuf {
    let config =
        std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    let text = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    parse_user_dir(&text, home, key).unwrap_or_else(|| home.join(usual))
}

fn parse_user_dir(text: &str, home: &Path, key: &str) -> Option<PathBuf> {
    let start = format!("XDG_{key}_DIR=");
    let line = text.lines().find_map(|l| l.trim().strip_prefix(&start))?;
    let v = line.trim_matches('"');
    let dir = match v.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(v),
    };
    (dir.is_absolute() && dir != home).then_some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_dirs() {
        let t = "# x\nXDG_MUSIC_DIR=\"$HOME/Isai\"\nXDG_VIDEOS_DIR=\"$HOME/\"\n";
        let home = Path::new("/h");
        assert_eq!(
            parse_user_dir(t, home, "MUSIC"),
            Some(PathBuf::from("/h/Isai"))
        );
        assert_eq!(parse_user_dir(t, home, "VIDEOS"), None);
    }
}
