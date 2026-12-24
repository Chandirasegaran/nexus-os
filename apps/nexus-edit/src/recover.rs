//! Unsaved text is kept in the user's state folder, so that nothing typed is
//! lost to a crash, a power cut or a closed window. One pair of files per tab.

use crate::file::{Encoding, Eol, Stamp};
use ropey::Rope;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Tab {
    pub id: u64,
    /// Its place among the tabs.
    pub order: usize,
    pub path: Option<PathBuf>,
    /// The number of an untitled tab.
    pub number: u32,
    pub sel: (usize, usize),
    pub top: usize,
    pub encoding: Option<Encoding>,
    pub eol: Option<Eol>,
    pub stamp: Option<Stamp>,
    /// The content is kept beside this and not yet in any file.
    pub unsaved: bool,
    pub active: bool,
}

/// `$XDG_STATE_HOME/nexus-edit`.
pub fn state_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into()))
                .join(".local/state")
        });
    base.join("nexus-edit")
}

pub fn private_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

fn atomic(path: &Path, write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    let part = path.with_extension("part");
    let _ = fs::remove_file(&part);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    let mut out = BufWriter::new(file);
    write(&mut out)?;
    out.into_inner()?.sync_all()?;
    fs::rename(&part, path)?;
    File::open(path.parent().unwrap_or(Path::new(".")))?.sync_all()
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(state: &Path) -> Self {
        Self {
            dir: state.join("tabs"),
        }
    }

    /// Keep this tab. `text` is given when the unsaved content changed.
    pub fn keep(&self, tab: &Tab, text: Option<&Rope>) -> io::Result<()> {
        private_dir(&self.dir)?;
        let content = self.dir.join(format!("{}.txt", tab.id));
        if let (true, Some(rope)) = (tab.unsaved, text) {
            atomic(&content, |out| {
                for c in rope.chunks() {
                    out.write_all(c.as_bytes())?;
                }
                Ok(())
            })?;
        }
        let meta = serde_json::to_vec(tab)?;
        atomic(&self.dir.join(format!("{}.json", tab.id)), |out| {
            out.write_all(&meta)
        })?;
        if !tab.unsaved {
            let _ = fs::remove_file(content);
        }
        Ok(())
    }

    pub fn forget(&self, id: u64) {
        let _ = fs::remove_file(self.dir.join(format!("{id}.json")));
        let _ = fs::remove_file(self.dir.join(format!("{id}.txt")));
    }

    /// Every tab that was kept, in order, with its unsaved text.
    pub fn restore(&self) -> Vec<(Tab, Option<Rope>)> {
        let mut out: Vec<(Tab, Option<Rope>)> = Vec::new();
        let Ok(dir) = fs::read_dir(&self.dir) else {
            return out;
        };
        let mut ids: Vec<u64> = dir
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                matches!(p.extension()?.to_str()?, "json" | "txt")
                    .then(|| p.file_stem()?.to_str()?.parse().ok())?
            })
            .collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let meta: Option<Tab> = fs::read(self.dir.join(format!("{id}.json")))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok());
            let text = File::open(self.dir.join(format!("{id}.txt")))
                .ok()
                .and_then(|f| Rope::from_reader(io::BufReader::new(f)).ok());
            match (meta, text) {
                (Some(mut m), text) => {
                    m.id = id;
                    m.unsaved &= text.is_some();
                    let text = text.filter(|_| m.unsaved);
                    out.push((m, text));
                }
                // Text without its description is still the user's text.
                (None, Some(text)) => out.push((
                    Tab {
                        id,
                        order: usize::MAX,
                        unsaved: true,
                        ..Tab::default()
                    },
                    Some(text),
                )),
                (None, None) => {}
            }
        }
        out.sort_by_key(|(t, _)| t.order);
        out
    }
}
