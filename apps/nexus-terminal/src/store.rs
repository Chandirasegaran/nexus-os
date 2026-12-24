//! What comes back after a restart: windows, tabs, splits and folders.

use crate::{containers::Container, layout::Node};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedPane {
    pub profile: String,
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub container: Option<Container>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub name: Option<String>,
    pub pinned: bool,
    pub root: Node<SavedPane>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub width: f32,
    pub height: f32,
    pub active: usize,
    pub tabs: Vec<SavedTab>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub windows: Vec<SavedWindow>,
}

impl<'de> Deserialize<'de> for Node<SavedPane> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        enum Raw {
            Leaf(SavedPane),
            Split {
                side_by_side: bool,
                first: Box<Node<SavedPane>>,
                second: Box<Node<SavedPane>>,
            },
        }
        Ok(match Raw::deserialize(d)? {
            Raw::Leaf(p) => Node::Leaf(p),
            Raw::Split {
                side_by_side,
                first,
                second,
            } => Node::Split {
                side_by_side,
                first,
                second,
            },
        })
    }
}

fn path() -> Option<PathBuf> {
    Some(state()?.join("terminal-session.json"))
}

/// The text size last chosen with the keys or the wheel, in steps from the
/// size in the preferences.
pub fn zoom() -> i32 {
    state()
        .and_then(|d| std::fs::read_to_string(d.join("terminal-zoom")).ok())
        .and_then(|t| t.trim().parse().ok())
        .map_or(0, |z: i32| z.clamp(ZOOM.0, ZOOM.1))
}

pub fn save_zoom(zoom: i32) {
    if let Some(dir) = state() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = nexus_config::write_atomic(&dir.join("terminal-zoom"), zoom.to_string().as_bytes());
    }
}

/// Smallest and largest step of the text size.
pub const ZOOM: (i32, i32) = (-6, 12);

fn state() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))?;
    Some(state.join("nexus"))
}

pub fn load() -> Saved {
    path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save(saved: &Saved) {
    let Some(path) = path() else {
        return;
    };
    let Ok(bytes) = serde_json::to_vec(saved) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = nexus_config::write_atomic(&path, &bytes);
}
