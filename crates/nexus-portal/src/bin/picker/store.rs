//! Picker preferences, per-program last folder memory, and sidebar places.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const MAX_REMEMBERED_APPS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ViewMode {
    #[default]
    List,
    Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortBy {
    #[default]
    Name,
    Modified,
    Type,
    Size,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PickerPrefs {
    pub view: ViewMode,
    pub hidden: bool,
    pub sort: SortBy,
    pub descending: bool,
}

impl Default for PickerPrefs {
    fn default() -> Self {
        Self {
            view: ViewMode::List,
            hidden: false,
            sort: SortBy::Name,
            descending: false,
        }
    }
}

fn prefs_path() -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join("picker.json"))
}

fn folders_path() -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join("picker-folders.json"))
}

impl PickerPrefs {
    pub fn load() -> Self {
        // Corrupt or absent prefs cleanly fall back to defaults.
        prefs_path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let (Some(path), Ok(data)) = (prefs_path(), serde_json::to_vec(self))
            && let Err(err) = nexus_config::write_atomic(&path, &data)
        {
            eprintln!("nexus-portal-files: could not save prefs: {err}");
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderMemory {
    pub by_app: BTreeMap<String, Vec<u8>>,
}

impl FolderMemory {
    pub fn load_from(path: &Path) -> Self {
        // Missing or unreadable memory starts empty without failing the picker.
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn folder_for(&self, app_key: &str) -> Option<PathBuf> {
        let bytes = self.by_app.get(app_key)?;
        let path = PathBuf::from(std::ffi::OsString::from_vec(bytes.clone()));
        (path.is_absolute() && path.is_dir()).then_some(path)
    }

    pub fn remember(&mut self, app_key: &str, dir: &Path) {
        if app_key.is_empty() || !dir.is_dir() {
            return;
        }
        if !self.by_app.contains_key(app_key) && self.by_app.len() >= MAX_REMEMBERED_APPS {
            if let Some(first) = self.by_app.keys().next().cloned() {
                self.by_app.remove(&first);
            }
        }
        self.by_app
            .insert(app_key.to_owned(), dir.as_os_str().as_bytes().to_vec());
    }

    pub fn save_to(&self, path: &Path) {
        if let Ok(data) = serde_json::to_vec(self)
            && let Err(err) = nexus_config::write_atomic(path, &data)
        {
            eprintln!("nexus-portal-files: could not save folder memory: {err}");
        }
    }
}

pub fn load_last_folder(app_key: &str) -> Option<PathBuf> {
    let path = folders_path()?;
    FolderMemory::load_from(&path).folder_for(app_key)
}

pub fn save_last_folder(app_key: &str, dir: &Path) {
    let Some(path) = folders_path() else {
        return;
    };
    let mut mem = FolderMemory::load_from(&path);
    mem.remember(app_key, dir);
    mem.save_to(&path);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceTarget {
    Folder(PathBuf),
    Recent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceIcon {
    Home,
    Documents,
    Downloads,
    Music,
    Pictures,
    Videos,
    Recent,
    System,
    Drive,
    Network,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceItem {
    pub label: String,
    pub target: PlaceTarget,
    pub icon: PlaceIcon,
    pub separator_above: bool,
}

pub fn user_dir(home: &Path, key: &str, usual: &str) -> PathBuf {
    let config =
        std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    // Missing user-dirs.dirs falls back to standard home subfolder names.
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

fn mounted_places() -> Vec<PlaceItem> {
    let mut out = Vec::new();
    // Missing /proc/mounts in non-Linux environments yields no extra mounts.
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    for line in mounts.lines() {
        let mut parts = line.split_whitespace();
        let Some(_) = parts.next() else { continue };
        let Some(target) = parts.next() else { continue };
        let decoded = unescape_mount(target);
        let p = PathBuf::from(&decoded);
        let removable = decoded.starts_with("/media/")
            || decoded.starts_with("/mnt/")
            || decoded.starts_with("/run/media/");
        if removable && p.is_dir() {
            let label = p
                .file_name()
                .map_or_else(|| decoded.clone(), nexus_fs::name::shown);
            out.push(PlaceItem {
                label,
                target: PlaceTarget::Folder(p),
                icon: PlaceIcon::Drive,
                separator_above: false,
            });
        }
    }
    if let Some(gvfs) = std::env::var_os("XDG_RUNTIME_DIR").map(|r| PathBuf::from(r).join("gvfs"))
        && let Ok(entries) = std::fs::read_dir(gvfs)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let label = nexus_fs::name::shown(&entry.file_name());
                out.push(PlaceItem {
                    label,
                    target: PlaceTarget::Folder(path),
                    icon: PlaceIcon::Network,
                    separator_above: false,
                });
            }
        }
    }
    out
}

fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// Build the sidebar place list.
pub fn places(home: &Path) -> Vec<PlaceItem> {
    let mut out = vec![PlaceItem {
        label: "Home".into(),
        target: PlaceTarget::Folder(home.to_path_buf()),
        icon: PlaceIcon::Home,
        separator_above: false,
    }];
    for (key, name, icon) in [
        ("DOCUMENTS", "Documents", PlaceIcon::Documents),
        ("DOWNLOAD", "Downloads", PlaceIcon::Downloads),
        ("MUSIC", "Music", PlaceIcon::Music),
        ("PICTURES", "Pictures", PlaceIcon::Pictures),
        ("VIDEOS", "Videos", PlaceIcon::Videos),
    ] {
        let dir = user_dir(home, key, name);
        if dir.is_dir() {
            out.push(PlaceItem {
                label: name.into(),
                target: PlaceTarget::Folder(dir),
                icon,
                separator_above: false,
            });
        }
    }
    out.push(PlaceItem {
        label: "Recent".into(),
        target: PlaceTarget::Recent,
        icon: PlaceIcon::Recent,
        separator_above: false,
    });
    out.push(PlaceItem {
        label: "System".into(),
        target: PlaceTarget::Folder(PathBuf::from("/")),
        icon: PlaceIcon::System,
        separator_above: true,
    });
    out.extend(mounted_places());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_non_utf8_folder_per_program() {
        let base = std::env::temp_dir().join(format!("nexus-picker-store-{}", std::process::id()));
        let sub = base.join(std::ffi::OsStr::from_bytes(b"dir\xff"));
        std::fs::create_dir_all(&sub).unwrap();
        let file = base.join("folders.json");
        let mut mem = FolderMemory::default();
        mem.remember("firefox", &sub);
        mem.save_to(&file);
        let loaded = FolderMemory::load_from(&file);
        assert_eq!(loaded.folder_for("firefox"), Some(sub.clone()));
        assert_eq!(loaded.folder_for("other"), None);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
