//! One background thread for everything slow the window asks for: covers,
//! song words, playlist files and folder listings.

use crate::msg::Msg;
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use iced::widget::image::Handle;
use nexus_music::lyrics::Lyrics;
use nexus_music::{cover, lyrics, model, playlist, state};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};

/// Covers waiting at most; the oldest is given up.
const MAX_PENDING: usize = 128;
const MAX_CACHED: usize = 64;

#[derive(Debug, Clone)]
pub struct LoadedCover {
    pub handle: Handle,
    pub colour: [u8; 3],
}

#[derive(Debug, Clone)]
pub enum WorkReq {
    Cover { song: PathBuf, stamp: i64 },
    Lyrics { generation: u64, song: PathBuf },
    Playlist { generation: u64, path: PathBuf },
    PlaylistEdit { path: PathBuf, add: Option<PathBuf>, remove: Option<PathBuf> },
    PlaylistNew { name: String, seed: Option<PathBuf> },
    PlaylistRename { path: PathBuf, name: String },
    PlaylistDelete { path: PathBuf },
    FolderTracks { generation: u64, file: PathBuf },
    Subfolders { dir: PathBuf },
    SaveState,
}

#[derive(Debug, Clone)]
pub enum WorkDone {
    Cover { song: PathBuf, stamp: i64, cover: Option<LoadedCover> },
    CoverSkipped { song: PathBuf, stamp: i64 },
    Lyrics { generation: u64, song: PathBuf, lyrics: Lyrics },
    Playlist { generation: u64, path: PathBuf, paths: Vec<PathBuf> },
    PlaylistEdited { path: PathBuf, paths: Vec<PathBuf>, note: Result<String, String> },
    PlaylistMade { path: PathBuf, note: Result<String, String> },
    PlaylistDeleted { note: Result<(), String> },
    FolderTracks { generation: u64, paths: Vec<PathBuf>, at: usize },
    Subfolders { dir: PathBuf, entries: Vec<PathBuf> },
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

    pub fn want(&mut self, song: &Path, stamp: i64, tx: &Sender<WorkReq>) {
        if self.entries.get(song).is_some_and(|e| e.0 == stamp)
            || !self.inflight.insert((song.to_owned(), stamp))
        {
            return;
        }
        send(tx, WorkReq::Cover { song: song.to_owned(), stamp });
    }

    pub fn forget(&mut self, song: PathBuf, stamp: i64) {
        self.inflight.remove(&(song, stamp));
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

pub fn send(tx: &Sender<WorkReq>, req: WorkReq) {
    if tx.send(req).is_err() {
        eprintln!("music: the background worker has stopped");
    }
}

fn edit_playlist(path: PathBuf, add: Option<PathBuf>, remove: Option<PathBuf>) -> WorkDone {
    let mut paths = playlist::read(&path);
    if let Some(song) = add
        && !paths.contains(&song)
    {
        paths.push(song);
    }
    if let Some(song) = remove {
        paths.retain(|p| p != &song);
    }
    let note = playlist::write(&path, &paths)
        .map(|()| playlist::name(&path))
        .map_err(|e| e.to_string());
    WorkDone::PlaylistEdited { path, paths, note }
}

fn new_playlist(name: &str, seed: Option<PathBuf>) -> WorkDone {
    let path = playlist::free(&state::playlist_dir(), name);
    let songs: Vec<PathBuf> = seed.into_iter().collect();
    let note = playlist::write(&path, &songs)
        .map(|()| format!("Created “{}”", playlist::name(&path)))
        .map_err(|e| nexus_music::error::MusicError::PlaylistWrite(e.to_string()).to_string());
    WorkDone::PlaylistMade { path, note }
}

fn rename_playlist(path: PathBuf, name: &str) -> WorkDone {
    match playlist::rename(&path, name) {
        Ok(next) => {
            let note = Ok(format!("Renamed to “{}”", playlist::name(&next)));
            WorkDone::PlaylistMade { path: next, note }
        }
        Err(e) => WorkDone::PlaylistMade { path, note: Err(e.to_string()) },
    }
}

/// `None` when there is nothing to answer.
fn handle_req(req: WorkReq) -> Option<WorkDone> {
    Some(match req {
        WorkReq::Cover { song, stamp } => {
            let cover = cover::load(&song, stamp).map(|c| LoadedCover {
                handle: Handle::from_rgba(c.width, c.height, c.rgba),
                colour: c.colour,
            });
            WorkDone::Cover { song, stamp, cover }
        }
        WorkReq::Lyrics { generation, song } => {
            let lyrics = lyrics::load(&song);
            WorkDone::Lyrics { generation, song, lyrics }
        }
        WorkReq::Playlist { generation, path } => {
            let paths = playlist::read(&path);
            WorkDone::Playlist { generation, path, paths }
        }
        WorkReq::PlaylistEdit { path, add, remove } => edit_playlist(path, add, remove),
        WorkReq::PlaylistNew { name, seed } => new_playlist(&name, seed),
        WorkReq::PlaylistRename { path, name } => rename_playlist(path, &name),
        WorkReq::PlaylistDelete { path } => WorkDone::PlaylistDeleted {
            note: playlist::delete(&path).map_err(|e| e.to_string()),
        },
        WorkReq::FolderTracks { generation, file } => {
            let (paths, at) = model::folder_tracks(&file);
            WorkDone::FolderTracks { generation, paths, at }
        }
        WorkReq::Subfolders { dir } => {
            let entries = model::subfolders(&dir);
            WorkDone::Subfolders { dir, entries }
        }
        WorkReq::SaveState => {
            state::save();
            return None;
        }
    })
}

/// Other requests are done in order and at once; covers newest first, so that
/// what is on screen comes before what was scrolled past.
fn serve(rx: &mpsc::Receiver<WorkReq>, reply: &UnboundedSender<WorkDone>) {
    // A closed window no longer listens; its answers are of no use.
    let answer = |done: Option<WorkDone>| done.map(|d| reply.unbounded_send(d));
    let mut covers: VecDeque<WorkReq> = VecDeque::new();
    loop {
        let first = if covers.is_empty() {
            let Ok(first) = rx.recv() else {
                return;
            };
            Some(first)
        } else {
            None
        };
        for req in first.into_iter().chain(rx.try_iter()) {
            if matches!(req, WorkReq::Cover { .. }) {
                covers.push_back(req);
                if covers.len() > MAX_PENDING
                    && let Some(WorkReq::Cover { song, stamp }) = covers.pop_front()
                {
                    answer(Some(WorkDone::CoverSkipped { song, stamp }));
                }
            } else {
                answer(handle_req(req));
            }
        }
        if let Some(req) = covers.pop_back() {
            answer(handle_req(req));
        }
    }
}

/// The thread ends when the sender is dropped.
pub fn spawn() -> (Sender<WorkReq>, UnboundedReceiver<WorkDone>) {
    let (tx, rx) = mpsc::channel::<WorkReq>();
    let (reply, out) = unbounded::<WorkDone>();
    if let Err(e) = std::thread::Builder::new()
        .name("music-worker".into())
        .spawn(move || serve(&rx, &reply))
    {
        eprintln!("music: no background worker: {e}");
    }
    (tx, out)
}

pub fn answers(rx: UnboundedReceiver<WorkDone>) -> iced::Task<Msg> {
    iced::Task::run(rx, Msg::Work)
}
