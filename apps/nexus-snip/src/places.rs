//! Where pictures and videos go, and what is remembered.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Kept in `nexus/snip.json` of the config folder.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Save every snip to the pictures folder.
    pub save: bool,
    pub system_sound: bool,
    pub microphone: bool,
    pub pointer: bool,
    /// The last shape used, ready for the next snip.
    pub shape: crate::overlay::Shape,
    /// Mark up on the frozen screen before the picture is taken.
    pub markup: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            save: true,
            system_sound: false,
            microphone: false,
            pointer: false,
            shape: Default::default(),
            markup: false,
        }
    }
}

fn settings_file() -> Option<PathBuf> {
    Some(nexus_config::config_dir()?.join("snip.json"))
}

impl Settings {
    pub fn load() -> Self {
        settings_file()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn store(&self) {
        let Some(file) = settings_file() else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(bytes) = serde_json::to_vec(self) {
            let _ = nexus_config::write_atomic(&file, &bytes);
        }
    }
}

/// The user's folder named `key` in `user-dirs.dirs`, or `~/fallback`.
fn user_dir(key: &str, fallback: &str) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let dirs = nexus_config::config_dir()
        .and_then(|d| std::fs::read_to_string(d.parent()?.join("user-dirs.dirs")).ok())
        .unwrap_or_default();
    Some(
        dirs.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(|v| v.trim_matches('"'))
            .and_then(|v| match v.strip_prefix("$HOME/") {
                Some(rest) => Some(home.join(rest)),
                None => v.starts_with('/').then(|| PathBuf::from(v)),
            })
            .unwrap_or_else(|| home.join(fallback)),
    )
}

pub fn screenshots() -> Option<PathBuf> {
    Some(user_dir("XDG_PICTURES_DIR", "Pictures")?.join("Screenshots"))
}

pub fn recordings() -> Option<PathBuf> {
    Some(user_dir("XDG_VIDEOS_DIR", "Videos")?.join("Recordings"))
}

pub fn stamp(what: &str) -> String {
    chrono::Local::now()
        .format(&format!("{what} %Y-%m-%d %H-%M-%S%.3f"))
        .to_string()
}

pub fn runtime() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from)
}

/// Whether a person just pressed the key for a picture at once.
pub fn key_pressed() -> bool {
    nexus_ipc::Client::connect().is_ok_and(|mut c| {
        matches!(
            c.request(&nexus_ipc::Request::TakeSnapKey),
            Ok(nexus_ipc::Reply::Ok)
        )
    })
}

/// Ask the shell to do something, such as play a sound.
pub fn tell_shell(action: &str) {
    if let Ok(mut c) = nexus_ipc::Client::connect() {
        let _ = c.request(&nexus_ipc::Request::Action {
            name: action.into(),
        });
    }
}

/// Holds the number of our notice while its popup is on the screen.
pub fn popup() -> PathBuf {
    let display = std::env::var("WAYLAND_DISPLAY")
        .unwrap_or_default()
        .replace('/', "_");
    runtime().join(format!("nexus-snip-popup-{display}"))
}
