//! The library as it lives: read from the cache, checked once against the
//! folders, then kept true by inotify.

use crate::library::{Library, Track, walk};
use crate::watch::Watcher;
use crate::{hub, playlist, state, tags};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};

pub enum Ask {
    /// Folders were added or taken away.
    Look,
    Changed(Option<Vec<PathBuf>>),
}

#[derive(Default)]
struct Index {
    songs: BTreeMap<PathBuf, Track>,
    lists: BTreeSet<PathBuf>,
}

fn cache() -> Option<PathBuf> {
    Some(nexus_config::cache_dir()?.join("music/index.json"))
}

impl Index {
    fn load() -> Self {
        let tracks: Vec<Track> = cache()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default();
        Self {
            songs: tracks
                .into_iter()
                .map(|mut t| {
                    t.index();
                    (t.path.clone(), t)
                })
                .collect(),
            lists: BTreeSet::new(),
        }
    }

    fn save(&self) {
        let all: Vec<&Track> = self.songs.values().collect();
        if let (Some(f), Ok(d)) = (cache(), serde_json::to_vec(&all))
            && let Err(e) = nexus_config::write_atomic(&f, &d)
        {
            eprintln!("music: could not save library index: {e}");
        }
    }

    fn publish(&self, reading: bool) {
        let mut lib = Library::build(
            self.songs.values().cloned().collect(),
            self.lists.iter().cloned().collect(),
        );
        lib.reading = reading;
        hub::send(hub::Update::Library(Arc::new(lib)));
    }

    fn file(&mut self, path: PathBuf) {
        if playlist::is_playlist(&path) {
            self.lists.insert(path);
        } else if tags::is_audio(&path) {
            match Track::of(&path, self.songs.get(&path)) {
                Some(t) => self.songs.insert(path, t),
                None => self.songs.remove(&path),
            };
        }
    }

    /// Everything under the folders; only new and changed files are read.
    fn look(&mut self, watcher: Option<&Watcher>) {
        let mut roots = vec![state::music_dir()];
        roots.extend(state::get().folders.iter().cloned());
        let (mut dirs, mut files) = (Vec::new(), Vec::new());
        for root in &roots {
            walk(root, 0, &mut dirs, &mut files);
        }
        if let Some(w) = watcher {
            dirs.iter().for_each(|d| w.add(d));
            // The Music folder may not exist yet.
            if let Some(home) = state::music_dir().parent()
                && !state::music_dir().exists()
            {
                w.add(home);
            }
        }
        let found: BTreeSet<&PathBuf> = files.iter().collect();
        self.songs.retain(|p, _| found.contains(p));
        self.lists.clear();
        let total = files.len();
        for (n, path) in files.into_iter().enumerate() {
            self.file(path);
            // A first look through many songs shows them as they come.
            if n % 2000 == 1999 && n + 1000 < total {
                self.publish(true);
            }
        }
    }

    fn changed(&mut self, path: &Path, watcher: &Watcher) -> bool {
        let inside = |p: &Path| p == path || p.starts_with(path);
        if path.is_dir() {
            let music = state::music_dir();
            let watched = path.starts_with(&music)
                || state::get().folders.iter().any(|f| path.starts_with(f));
            if !watched {
                return false;
            }
            let (mut dirs, mut files) = (Vec::new(), Vec::new());
            walk(path, 0, &mut dirs, &mut files);
            dirs.iter().for_each(|d| watcher.add(d));
            let any = !files.is_empty();
            files.into_iter().for_each(|f| self.file(f));
            return any;
        }
        let music = state::music_dir();
        let ours = path.starts_with(&music) || state::get().folders.iter().any(|f| path.starts_with(f));
        if !ours {
            return false;
        }
        if path.is_file() {
            let had = tags::is_audio(path) || playlist::is_playlist(path);
            self.file(path.to_owned());
            return had;
        }
        // Gone: the file, or a folder and all in it.
        let before = (self.songs.len(), self.lists.len());
        self.songs.retain(|p, _| !inside(p));
        self.lists.retain(|p| !inside(p));
        before != (self.songs.len(), self.lists.len())
    }
}

static ASK: OnceLock<mpsc::Sender<Ask>> = OnceLock::new();

/// Start once; later calls do nothing.
pub fn start() {
    ASK.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        let back = tx.clone();
        std::thread::spawn(move || {
            let mut index = Index::load();
            if !index.songs.is_empty() {
                index.publish(true);
            }
            let watcher = Watcher::start(move |paths| {
                let _ = back.send(Ask::Changed(paths));
            });
            let mut ask = Some(Ask::Look);
            while let Some(a) = ask.take().or_else(|| rx.recv().ok()) {
                let save = match a {
                    Ask::Look | Ask::Changed(None) => {
                        index.look(watcher.as_ref());
                        true
                    }
                    Ask::Changed(Some(paths)) => {
                        let Some(w) = &watcher else { continue };
                        let mut any = false;
                        for p in &paths {
                            any |= index.changed(p, w);
                        }
                        any
                    }
                };
                if save {
                    index.publish(false);
                    index.save();
                }
            }
        });
        tx
    });
}

pub fn ask(a: Ask) {
    if let Some(tx) = ASK.get() {
        let _ = tx.send(a);
    }
}
