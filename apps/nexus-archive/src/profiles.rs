//! Saved compression profiles (built-in presets + user-saved profiles).

use nexus_fs::archive::{Format, PackOptions};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_PROFILE_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub format_idx: usize,
    pub level: u8,
    pub solid: bool,
    pub dict_mb: u32,
    pub threads: u32,
    pub hide_names: bool,
    pub split_mb: u64,
    pub par2_pct: u8,
    pub include: String,
    pub exclude: String,
    pub builtin: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: "Balanced zip".into(),
            format_idx: 0,
            level: 6,
            solid: true,
            dict_mb: 0,
            threads: 0,
            hide_names: true,
            split_mb: 0,
            par2_pct: 0,
            include: String::new(),
            exclude: String::new(),
            builtin: false,
        }
    }
}

impl Profile {
    pub fn format(&self) -> Format {
        Format::ALL[self.format_idx.min(Format::ALL.len() - 1)]
    }

    pub fn to_pack_options(&self, comment: Option<String>) -> PackOptions {
        PackOptions {
            level: self.level.min(9),
            solid: self.solid,
            dict_mb: self.dict_mb,
            threads: self.threads,
            hide_names: self.hide_names,
            split_bytes: (self.split_mb > 0).then(|| self.split_mb.saturating_mul(1024 * 1024)),
            include: crate::model::split_patterns(&self.include),
            exclude: crate::model::split_patterns(&self.exclude),
            comment: comment.filter(|c| !c.trim().is_empty()),
            new_password: None,
        }
    }
}

pub fn builtins() -> Vec<Profile> {
    vec![
        Profile {
            name: "Balanced zip".into(),
            format_idx: 0,
            level: 6,
            builtin: true,
            ..Profile::default()
        },
        Profile {
            name: "Compact 7z".into(),
            format_idx: 1,
            level: 9,
            solid: true,
            dict_mb: 16,
            builtin: true,
            ..Profile::default()
        },
        Profile {
            name: "Fast tar.zst".into(),
            format_idx: 4,
            level: 3,
            builtin: true,
            ..Profile::default()
        },
        Profile {
            name: "Clean backup (no git/tmp)".into(),
            format_idx: 4,
            level: 6,
            exclude: ".git, *.tmp, target".into(),
            builtin: true,
            ..Profile::default()
        },
    ]
}

#[derive(Debug, Clone)]
pub struct ProfileStore {
    pub path: PathBuf,
    pub list: Vec<Profile>,
}

impl ProfileStore {
    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| {
                let home = std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from);
                home.join(".config")
            });
        base.join("nexus/archive-profiles.json")
    }

    pub fn load(path: PathBuf) -> Self {
        let mut list = builtins();
        if let Ok(meta) = fs::metadata(&path)
            && meta.len() <= MAX_PROFILE_BYTES
            && let Ok(raw) = fs::read_to_string(&path)
            && let Ok(custom) = serde_json::from_str::<Vec<Profile>>(&raw)
        {
            for mut p in custom {
                p.builtin = false;
                if !p.name.trim().is_empty() {
                    list.push(p);
                }
            }
        }
        Self { path, list }
    }

    pub fn save_profile(&mut self, mut profile: Profile) -> Result<(), String> {
        let name = profile.name.trim().to_owned();
        if name.is_empty() {
            return Err("Enter a profile name".into());
        }
        profile.name = name.clone();
        profile.builtin = false;
        if let Some(pos) = self.list.iter().position(|p| !p.builtin && p.name == name) {
            self.list[pos] = profile;
        } else {
            self.list.push(profile);
        }
        self.persist()
    }

    pub fn delete_custom(&mut self, index: usize) -> Result<bool, String> {
        let Some(p) = self.list.get(index) else {
            return Ok(false);
        };
        if p.builtin {
            return Ok(false);
        }
        self.list.remove(index);
        self.persist()?;
        Ok(true)
    }

    fn persist(&self) -> Result<(), String> {
        let custom: Vec<&Profile> = self.list.iter().filter(|p| !p.builtin).collect();
        let json = serde_json::to_string_pretty(&custom).map_err(|e| e.to_string())?;
        write_atomic(&self.path, json.as_bytes()).map_err(|e| e.to_string())
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let part = dir.join(format!(".archive-profiles-{}.tmp", std::process::id()));
    let mut f = File::create(&part)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(&part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_load_and_delete_custom_profile() {
        let dir = std::env::temp_dir().join(format!("nexus-prof-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("profiles.json");
        let mut store = ProfileStore::load(path.clone());
        let base_count = store.list.len();
        store
            .save_profile(Profile {
                name: "My 7z".into(),
                format_idx: 1,
                level: 7,
                split_mb: 100,
                ..Profile::default()
            })
            .unwrap();
        let reloaded = ProfileStore::load(path);
        assert_eq!(reloaded.list.len(), base_count + 1);
        assert_eq!(reloaded.list.last().unwrap().split_mb, 100);
        let _ = fs::remove_dir_all(&dir);
    }
}
