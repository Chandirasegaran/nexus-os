//! What is remembered between runs.

use crate::queue::Queue;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Folders added beside the Music folder.
    pub folders: Vec<PathBuf>,
    pub favourites: BTreeSet<PathBuf>,
    pub queue: Queue,
    pub position_ms: u32,
    /// 0 to 100.
    pub volume: u32,
    pub speed: f64,
    /// Gains of the ten bands, in dB.
    pub eq: [f32; 10],
    /// Level loudness by the ReplayGain tags.
    pub level: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            favourites: BTreeSet::new(),
            queue: Queue::default(),
            position_ms: 0,
            volume: 100,
            speed: 1.0,
            eq: [0.0; 10],
            level: true,
        }
    }
}

fn file() -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join("music.json"))
}

fn sane(mut s: State) -> State {
    s.volume = s.volume.min(100);
    s.speed = if s.speed.is_finite() { s.speed.clamp(0.5, 2.0) } else { 1.0 };
    s.eq = s.eq.map(|g| if g.is_finite() { g.clamp(-12.0, 12.0) } else { 0.0 });
    s.queue.at = s.queue.at.min(s.queue.items.len().saturating_sub(1));
    s
}

/// The one copy, shared by the window and the player.
pub fn get() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE
        .get_or_init(|| {
            let read = file()
                .and_then(|f| std::fs::read(f).ok())
                .and_then(|d| serde_json::from_slice(&d).ok());
            Mutex::new(sane(read.unwrap_or_default()))
        })
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

pub fn save() {
    // The window's worker and the player both save: one at a time.
    static WRITING: Mutex<()> = Mutex::new(());
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let data = serde_json::to_vec(&*get());
    if let (Some(f), Ok(d)) = (file(), data)
        && let Err(e) = nexus_config::write_atomic(&f, &d)
    {
        eprintln!("music: {}", crate::error::MusicError::StateSave(e.to_string()));
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

/// The Music folder as the desktop names it.
pub fn music_dir() -> PathBuf {
    let dirs = std::env::var_os("XDG_CONFIG_HOME")
        .map_or_else(|| home().join(".config"), PathBuf::from)
        .join("user-dirs.dirs");
    std::fs::read_to_string(dirs)
        .ok()
        .and_then(|text| {
            let line = text.lines().find_map(|l| l.strip_prefix("XDG_MUSIC_DIR="))?;
            let value = line.trim().trim_matches('"');
            let path = match value.strip_prefix("$HOME/") {
                Some(rest) => home().join(rest),
                None => PathBuf::from(value),
            };
            (path.is_absolute() && path != home()).then_some(path)
        })
        .unwrap_or_else(|| home().join("Music"))
}

/// Where new playlists are written.
pub fn playlist_dir() -> PathBuf {
    music_dir().join("Playlists")
}
