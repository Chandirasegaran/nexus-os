//! What is kept so that the last change can be taken back without a network:
//! `<state>/undo/<number>/` with the old packages (made by dpkg-repack) and
//! `manifest.json`. A folder without a manifest is unfinished and worth
//! nothing.

use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const KEEP: usize = 2;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Seconds since 1970.
    pub when: u64,
    /// Packages that had another version before: name, old, new.
    pub changed: Vec<(String, String, String)>,
    /// Packages that were not installed before.
    pub added: Vec<String>,
    /// Packages that were removed: name, version.
    pub removed: Vec<(String, String)>,
}

/// What the window shows of one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Info {
    pub id: u64,
    pub when: u64,
    pub packages: Vec<String>,
}

pub struct Store(pub PathBuf);

impl Store {
    fn ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.parse().ok())
            .collect();
        ids.sort_unstable();
        ids
    }

    pub fn folder(&self, id: u64) -> PathBuf {
        self.0.join(id.to_string())
    }

    /// A new, empty folder.
    pub fn begin(&self) -> io::Result<(u64, PathBuf)> {
        fs::create_dir_all(&self.0)?;
        let id = self.ids().last().map_or(1, |n| n + 1);
        let dir = self.folder(id);
        fs::create_dir(&dir)?;
        Ok((id, dir))
    }

    /// The manifest is written last and whole, so that a power cut leaves no
    /// half of an undo that looks complete.
    pub fn finish(&self, id: u64, manifest: &Manifest) -> io::Result<()> {
        let dir = self.folder(id);
        let new = dir.join("manifest.new");
        fs::write(&new, serde_json::to_vec(manifest)?)?;
        fs::File::open(&new)?.sync_all()?;
        fs::rename(new, dir.join("manifest.json"))?;
        fs::File::open(&dir)?.sync_all()?;
        self.prune()
    }

    pub fn read(&self, id: u64) -> Option<Manifest> {
        serde_json::from_slice(&fs::read(self.folder(id).join("manifest.json")).ok()?).ok()
    }

    /// Complete ones, newest first.
    pub fn list(&self) -> Vec<(u64, Manifest)> {
        self.ids()
            .into_iter()
            .rev()
            .filter_map(|id| Some((id, self.read(id)?)))
            .collect()
    }

    pub fn info(&self) -> Vec<Info> {
        self.list()
            .into_iter()
            .map(|(id, m)| Info {
                id,
                when: m.when,
                packages: m
                    .changed
                    .iter()
                    .map(|c| c.0.clone())
                    .chain(m.added.iter().cloned())
                    .chain(m.removed.iter().map(|r| r.0.clone()))
                    .collect(),
            })
            .collect()
    }

    pub fn remove(&self, id: u64) -> io::Result<()> {
        remove_folder(&self.folder(id))
    }

    /// The last two complete ones stay.
    pub fn prune(&self) -> io::Result<()> {
        let keep: Vec<u64> = self
            .list()
            .into_iter()
            .take(KEEP)
            .map(|(id, _)| id)
            .collect();
        for id in self.ids() {
            if !keep.contains(&id) {
                self.remove(id)?;
            }
        }
        Ok(())
    }
}

fn remove_folder(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_two_and_drops_the_unfinished() {
        let dir = std::env::temp_dir().join(format!("nexus-undo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = Store(dir.clone());
        for when in 1..=3 {
            let (id, _) = store.begin().unwrap();
            store
                .finish(
                    id,
                    &Manifest {
                        when,
                        ..Manifest::default()
                    },
                )
                .unwrap();
        }
        let (half, _) = store.begin().unwrap();
        assert_eq!(
            store.list().iter().map(|x| x.1.when).collect::<Vec<_>>(),
            [3, 2]
        );
        store.prune().unwrap();
        assert!(!store.folder(half).exists());
        assert_eq!(store.ids().len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
}
