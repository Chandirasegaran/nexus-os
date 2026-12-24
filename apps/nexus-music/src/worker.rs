//! Bounded background worker for cover decoding, lyrics and playlist reads.

use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use iced::widget::image::Handle;
use nexus_music::lyrics::Lyrics;
use nexus_music::{cover, lyrics, model, playlist};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};

const MAX_PENDING: usize = 48;
const MAX_CACHED: usize = 48;

#[derive(Debug, Clone)]
pub struct LoadedCover {
    pub handle: Handle,
    pub colour: [u8; 3],
}

#[derive(Debug, Clone)]
pub enum WorkReq {
    Cover {
        generation: u64,
        song: PathBuf,
        stamp: i64,
    },
    Lyrics {
        generation: u64,
        song: PathBuf,
    },
    Playlist {
        generation: u64,
        path: PathBuf,
    },
    PlaylistEdit {
        generation: u64,
        path: PathBuf,
        add: Option<PathBuf>,
        remove: Option<PathBuf>,
    },
    FolderTracks {
        generation: u64,
        file: PathBuf,
    },
}

#[derive(Debug, Clone)]
pub enum WorkDone {
    Cover {
        generation: u64,
        song: PathBuf,
        stamp: i64,
        cover: Option<LoadedCover>,
    },
    Lyrics {
        generation: u64,
        song: PathBuf,
        lyrics: Lyrics,
    },
    Playlist {
        generation: u64,
        path: PathBuf,
        paths: Vec<PathBuf>,
    },
    PlaylistSaved {
        generation: u64,
        path: PathBuf,
        paths: Vec<PathBuf>,
        note: Result<String, String>,
    },
    FolderTracks {
        generation: u64,
        paths: Vec<PathBuf>,
        at: usize,
    },
}

#[derive(Default)]
pub struct CoverCache {
    entries: HashMap<PathBuf, (i64, Option<LoadedCover>)>,
    order: VecDeque<PathBuf>,
    inflight: HashSet<(PathBuf, i64)>,
}

impl CoverCache {
    pub fn get(&self, song: &Path, stamp: i64) -> Option<&LoadedCover> {
        let (s, cov) = self.entries.get(song)?;
        (*s == stamp).then_some(cov.as_ref()).flatten()
    }

    pub fn want(&mut self, song: &Path, stamp: i64, generation: u64, tx: &Sender<WorkReq>) {
        if self.entries.get(song).is_some_and(|e| e.0 == stamp)
            || !self.inflight.insert((song.to_owned(), stamp))
        {
            return;
        }
        // Dropping on send only happens if the worker shut down.
        let _ = tx.send(WorkReq::Cover {
            generation,
            song: song.to_owned(),
            stamp,
        });
    }

    pub fn put(&mut self, song: PathBuf, stamp: i64, cov: Option<LoadedCover>) {
        self.inflight.remove(&(song.clone(), stamp));
        self.entries.insert(song.clone(), (stamp, cov));
        self.order.retain(|p| p != &song);
        self.order.push_back(song);
        while self.order.len() > MAX_CACHED {
            if let Some(old) = self.order.pop_front() {
                self.entries.remove(&old);
            }
        }
    }
}

fn handle_req(req: WorkReq, reply: &UnboundedSender<WorkDone>) {
    let done = match req {
        WorkReq::Cover {
            generation,
            song,
            stamp,
        } => {
            let loaded = cover::load(&song, stamp).map(|c| LoadedCover {
                handle: Handle::from_rgba(c.width, c.height, c.rgba),
                colour: c.colour,
            });
            WorkDone::Cover {
                generation,
                song,
                stamp,
                cover: loaded,
            }
        }
        WorkReq::Lyrics { generation, song } => WorkDone::Lyrics {
            generation,
            lyrics: lyrics::load(&song),
            song,
        },
        WorkReq::Playlist { generation, path } => WorkDone::Playlist {
            generation,
            paths: playlist::read(&path),
            path,
        },
        WorkReq::PlaylistEdit {
            generation,
            path,
            add,
            remove,
        } => {
            let mut paths = playlist::read(&path);
            if let Some(song) = add
                && !paths.contains(&song)
            {
                paths.push(song);
            }
            if let Some(song) = remove {
                paths.retain(|p| p != &song);
            }
            let note = match playlist::write(&path, &paths) {
                Ok(()) => Ok(playlist::name(&path)),
                Err(e) => Err(e.to_string()),
            };
            WorkDone::PlaylistSaved {
                generation,
                path,
                paths,
                note,
            }
        }
        WorkReq::FolderTracks { generation, file } => {
            let (paths, at) = model::folder_tracks(&file);
            WorkDone::FolderTracks {
                generation,
                paths,
                at,
            }
        }
    };
    // Window may have closed while work ran.
    let _ = reply.unbounded_send(done);
}

/// Start one background worker thread with a bounded LIFO queue.
pub fn spawn() -> (Sender<WorkReq>, UnboundedReceiver<WorkDone>) {
    let (tx, rx) = mpsc::channel::<WorkReq>();
    let (reply, out) = unbounded::<WorkDone>();
    let _ = std::thread::Builder::new()
        .name("music-worker".into())
        .spawn(move || {
            let mut queue: VecDeque<WorkReq> = VecDeque::new();
            loop {
                if queue.is_empty() {
                    let Ok(first) = rx.recv() else {
                        return;
                    };
                    queue.push_back(first);
                }
                for req in rx.try_iter() {
                    if queue.len() >= MAX_PENDING {
                        queue.pop_front();
                    }
                    queue.push_back(req);
                }
                if let Some(req) = queue.pop_back() {
                    handle_req(req, &reply);
                }
            }
        });
    (tx, out)
}
