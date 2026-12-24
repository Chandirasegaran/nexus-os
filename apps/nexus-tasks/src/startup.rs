//! What opens at sign-in: autostart files and the user's services.

use crate::clean;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// An autostart file, with its name.
    Autostart(String),
    Service(String),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub source: Source,
    pub on: bool,
    /// How long it took at the last start, as systemd says it.
    pub took: Option<String>,
}

pub struct Dirs {
    /// `~/.config/autostart`.
    pub user: PathBuf,
    /// `/etc/xdg/autostart` and the like.
    pub system: Vec<PathBuf>,
}

impl Dirs {
    pub fn from_env() -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()));
        let config =
            std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
        let dirs = std::env::var("XDG_CONFIG_DIRS").unwrap_or_else(|_| "/etc/xdg".into());
        Self {
            user: config.join("autostart"),
            system: dirs
                .split(':')
                .filter(|d| !d.is_empty())
                .map(|d| Path::new(d).join("autostart"))
                .collect(),
        }
    }
}

/// The `[Desktop Entry]` keys of a file.
fn keys(text: &str) -> BTreeMap<&str, &str> {
    text.lines()
        .skip_while(|l| l.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect()
}

pub fn autostart(dirs: &Dirs) -> Vec<Entry> {
    let mut files: BTreeMap<String, PathBuf> = BTreeMap::new();
    // The user's own file of a name wins.
    for dir in std::iter::once(&dirs.user).chain(&dirs.system) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".desktop") {
                files.entry(name).or_insert_with(|| e.path());
            }
        }
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "NexusOS".into());
    let ours = |list: &str| list.split(';').any(|d| desktop.split(':').any(|c| c == d));
    files
        .into_iter()
        .filter_map(|(file, path)| {
            let text = fs::read_to_string(path).ok()?;
            let k = keys(&text);
            // Entries for other desktops never start here.
            if k.get("OnlyShowIn").is_some_and(|l| !ours(l))
                || k.get("NotShowIn").is_some_and(|l| ours(l))
            {
                return None;
            }
            Some(Entry {
                name: clean(k.get("Name").copied().unwrap_or(&file)),
                on: k.get("Hidden") != Some(&"true"),
                source: Source::Autostart(file),
                took: None,
            })
        })
        .collect()
}

/// Turn an autostart entry on or off with a file of the user's own.
pub fn set_autostart(dirs: &Dirs, file: &str, on: bool) -> io::Result<()> {
    if file.contains('/') || !file.ends_with(".desktop") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let own = dirs.user.join(file);
    let text = fs::read_to_string(&own).or_else(|_| {
        dirs.system
            .iter()
            .find_map(|d| fs::read_to_string(d.join(file)).ok())
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    })?;
    let mut out: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if line.starts_with('[') {
            inside = line.trim() == "[Desktop Entry]";
        }
        if inside && line.split('=').next().map(str::trim) == Some("Hidden") {
            continue;
        }
        out.push(line);
        if line.trim() == "[Desktop Entry]" && !on {
            out.push("Hidden=true");
        }
    }
    fs::create_dir_all(&dirs.user)?;
    nexus_config::write_atomic(&own, (out.join("\n") + "\n").as_bytes())
}
