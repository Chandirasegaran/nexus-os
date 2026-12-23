//! What is remembered between runs: the choices made and the history.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Most sums kept; pinned ones are never pushed out.
pub const KEPT: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Past {
    pub sum: String,
    pub result: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub off: bool,
    /// Newest first.
    pub list: Vec<Past>,
}

impl History {
    pub fn add(&mut self, sum: String, result: String) {
        if self.off {
            return;
        }
        let pinned = self
            .list
            .iter()
            .any(|p| p.pinned && p.sum == sum && p.result == result);
        self.list.retain(|p| !(p.sum == sum && p.result == result));
        self.list.insert(
            0,
            Past {
                sum,
                result,
                pinned,
            },
        );
        while self.list.len() > KEPT {
            let Some(i) = self.list.iter().rposition(|p| !p.pinned) else {
                break;
            };
            self.list.remove(i);
        }
    }

    pub fn clear(&mut self) {
        self.list.retain(|p| p.pinned);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub mode: usize,
    pub radians: bool,
    pub bits: u32,
    pub base: usize,
    pub category: usize,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            mode: 0,
            radians: false,
            bits: 64,
            // Decimal.
            base: 1,
            category: 0,
        }
    }
}

/// A folder for our files; none in tests that want nothing written.
#[derive(Debug, Clone, Default)]
pub struct Store(pub Option<PathBuf>);

impl Store {
    pub fn user() -> Self {
        Self(nexus_config::data_dir())
    }

    fn read<T: serde::de::DeserializeOwned + Default>(&self, name: &str) -> T {
        self.0
            .as_deref()
            .and_then(|d| std::fs::read(d.join(name)).ok())
            .filter(|b| b.len() < 4 << 20)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn write(&self, name: &str, value: &impl Serialize) {
        let path: Option<PathBuf> = self.0.as_deref().map(|d: &Path| d.join(name));
        if let (Some(path), Ok(bytes)) = (path, serde_json::to_vec(value)) {
            let _ = nexus_config::write_atomic(&path, &bytes);
        }
    }

    pub fn history(&self) -> History {
        self.read("calculator-history.json")
    }

    pub fn save_history(&self, h: &History) {
        self.write("calculator-history.json", h);
    }

    pub fn choices(&self) -> Choices {
        self.read("calculator.json")
    }

    pub fn save_choices(&self, c: &Choices) {
        self.write("calculator.json", c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_pins_and_no_doubles() {
        let mut h = History::default();
        h.add("1+1".into(), "2".into());
        h.list[0].pinned = true;
        for i in 0..150 {
            h.add(format!("{i}+0"), i.to_string());
        }
        h.add("149+0".into(), "149".into());
        assert_eq!(h.list.len(), KEPT);
        assert_eq!(h.list[0].sum, "149+0");
        assert!(h.list.iter().any(|p| p.sum == "1+1" && p.pinned));
        h.clear();
        assert_eq!(h.list.len(), 1);
        h.off = true;
        h.add("2+2".into(), "4".into());
        assert_eq!(h.list.len(), 1);
    }

    #[test]
    fn files_go_there_and_back() {
        let dir = std::env::temp_dir().join(format!("nexus-calc-{}", std::process::id()));
        let s = Store(Some(dir.clone()));
        let mut h = History::default();
        h.add("2*3".into(), "6".into());
        s.save_history(&h);
        assert_eq!(s.history().list, h.list);
        std::fs::write(dir.join("calculator.json"), "rubbish").unwrap();
        assert_eq!(s.choices().mode, 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
