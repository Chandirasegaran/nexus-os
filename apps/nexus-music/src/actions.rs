//! What the window does with songs, playlists, folders and the answers of the
//! player and the worker.

use crate::app::{Detail, Msg, MusicApp, Section, Sheet};
use crate::worker::{self, WorkDone, WorkReq};
use iced::{Task, window};
use nexus_app::{Cx, Item};
use nexus_music::hub::Update;
use nexus_music::model::{self, OpenTarget};
use nexus_music::player::{self, Cmd};
use nexus_music::service::{self, Ask};
use nexus_music::{notify, playlist, state};
use std::path::{Path, PathBuf};

pub fn folder_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl MusicApp {
    pub fn play_list(&mut self, at: usize, shuffle: bool) {
        let paths: Vec<PathBuf> = self
            .shown_tracks
            .iter()
            .filter_map(|&i| self.lib.tracks.get(i as usize).map(|t| t.path.clone()))
            .collect();
        if paths.is_empty() {
            return;
        }
        if shuffle {
            player::send(Cmd::Shuffled(paths));
        } else {
            let at = at.min(paths.len() - 1);
            player::send(Cmd::Play(paths, at));
        }
    }

    pub fn open_args(&mut self, args: &[String]) {
        let Some(target) = model::resolve_arg(args) else {
            return;
        };
        match target {
            OpenTarget::Audio(file) => {
                self.args_gen += 1;
                let generation = self.args_gen;
                worker::send(&self.work_tx, WorkReq::FolderTracks { generation, file });
            }
            OpenTarget::Playlist(path) => {
                self.section = Section::Playlist(path.clone());
                self.detail = None;
                self.request_playlist(path);
                self.play_pending_playlist = true;
            }
        }
    }

    pub fn toggle_favourite(&mut self, path: PathBuf) {
        if !self.favourites.remove(&path) {
            self.favourites.insert(path);
        }
        state::get().favourites = self.favourites.clone();
        worker::send(&self.work_tx, WorkReq::SaveState);
        if self.section == Section::Favourites {
            self.recompute();
        }
    }

    pub fn track_menu(&self, path: PathBuf, cx: &mut Cx<Msg>) {
        let fav = self.favourites.contains(&path);
        let mut items = vec![
            Item::new("Play next", Msg::PlayNext(path.clone())),
            Item::new("Add to queue", Msg::Enqueue(path.clone())),
            Item::new("Favourite", Msg::ToggleFavourite(path.clone())).checked(fav),
            Item::new("Add to playlist…", Msg::PlaylistPicker(path.clone())),
        ];
        if let Section::Playlist(list) = &self.section {
            let msg = Msg::RemoveFromPlaylist(list.clone(), path.clone());
            items.push(Item::new("Remove from this playlist", msg));
        }
        if let Some(t) = self.lib.get(&path) {
            if !t.album.is_empty() {
                let album = Detail::Album(t.album_key());
                items.push(Item::new("Go to album", Msg::OpenDetail(album)));
            }
            if !t.artist.is_empty() {
                let artist = Detail::Artist(t.artist_name().to_lowercase());
                items.push(Item::new("Go to artist", Msg::OpenDetail(artist)));
            }
        }
        cx.menu(items);
    }

    pub fn playlist_picker(&self, song: PathBuf, cx: &mut Cx<Msg>) {
        let mut items: Vec<Item<Msg>> = self
            .lib
            .playlists
            .iter()
            .map(|p| Item::new(playlist::name(p), Msg::AddToPlaylist(p.clone(), song.clone())))
            .collect();
        items.push(Item::new("New playlist…", Msg::NewPlaylist(Some(song))));
        cx.menu(items);
    }

    pub fn edit_playlist(&mut self, path: PathBuf, add: Option<PathBuf>, remove: Option<PathBuf>) {
        worker::send(&self.work_tx, WorkReq::PlaylistEdit { path, add, remove });
    }

    pub fn confirm_sheet(&mut self, cx: &mut Cx<Msg>) {
        let request = match self.sheet.clone() {
            Some(Sheet::NewPlaylist { name, seed }) if !name.trim().is_empty() => {
                WorkReq::PlaylistNew { name, seed }
            }
            Some(Sheet::RenamePlaylist { path, name }) if !name.trim().is_empty() => {
                WorkReq::PlaylistRename { path, name }
            }
            Some(Sheet::DeletePlaylist { path, .. }) => WorkReq::PlaylistDelete { path },
            Some(Sheet::AddFolder { dir, .. }) => {
                self.add_folder(dir, cx);
                return;
            }
            _ => return,
        };
        self.sheet = None;
        worker::send(&self.work_tx, request);
    }

    pub fn folder_menu(&self, cx: &mut Cx<Msg>) {
        let mut items: Vec<Item<Msg>> = self
            .folders
            .iter()
            .map(|f| Item::new(format!("Remove {}", folder_name(f)), Msg::ForgetFolder(f.clone())))
            .collect();
        items.push(Item::new("Add folder…", Msg::OpenAddFolder));
        cx.menu(items);
    }

    /// The places of the sidebar, for windows too narrow to have one.
    pub fn section_menu(&self, cx: &mut Cx<Msg>) {
        let lists = self.lib.playlists.iter().cloned().map(Section::Playlist);
        let mut items: Vec<Item<Msg>> = Section::FIXED
            .into_iter()
            .chain(lists)
            .map(|s| Item::new(s.name(), Msg::Section(s.clone())).checked(s == self.section))
            .collect();
        items.push(Item::new("New playlist…", Msg::NewPlaylist(None)));
        cx.menu(items);
    }

    /// Show the folders in `dir`; the list comes from the worker.
    pub fn browse(&mut self, dir: PathBuf) {
        self.sheet = Some(Sheet::AddFolder { dir: dir.clone(), entries: Vec::new() });
        worker::send(&self.work_tx, WorkReq::Subfolders { dir });
    }

    fn add_folder(&mut self, dir: PathBuf, cx: &mut Cx<Msg>) {
        if !self.folders.contains(&dir) {
            cx.toast(format!("Added {}", folder_name(&dir)));
            self.folders.push(dir);
            self.save_folders();
        }
        self.sheet = None;
    }

    pub fn forget_folder(&mut self, dir: PathBuf) {
        self.folders.retain(|f| f != &dir);
        self.save_folders();
    }

    fn save_folders(&mut self) {
        state::get().folders = self.folders.clone();
        worker::send(&self.work_tx, WorkReq::SaveState);
        service::ask(Ask::Look);
    }

    pub fn handle_hub(&mut self, u: Update, cx: &mut Cx<Msg>) -> Task<Msg> {
        match u {
            Update::Library(lib) => {
                self.lib = lib;
                let focus = self.list_focus;
                self.recompute();
                self.list_focus = focus;
                if let Section::Playlist(p) = &self.section {
                    self.request_playlist(p.clone());
                }
            }
            Update::Now(now) => {
                let was_playing = self.now.playing;
                self.now = now;
                self.sync_track_media();
                if was_playing && !self.now.playing {
                    notify::dismiss();
                }
            }
            Update::Said(words) => cx.toast(words),
            Update::Raise => return window::gain_focus(cx.window),
        }
        Task::none()
    }

    fn playlist_loaded(&mut self, path: PathBuf, paths: Vec<PathBuf>) {
        if self.section != Section::Playlist(path) {
            return;
        }
        self.playlist_paths = paths;
        self.recompute();
        if std::mem::take(&mut self.play_pending_playlist) {
            self.play_list(0, false);
        }
    }

    fn playlist_made(&mut self, path: PathBuf, note: Result<String, String>, cx: &mut Cx<Msg>) {
        match note {
            Ok(words) => {
                self.section = Section::Playlist(path.clone());
                self.detail = None;
                self.playlist_paths.clear();
                service::ask(Ask::Look);
                self.request_playlist(path);
                cx.toast(words);
            }
            Err(why) => cx.toast(why),
        }
    }

    pub fn handle_work(&mut self, done: WorkDone, cx: &mut Cx<Msg>) {
        match done {
            WorkDone::Cover { song, stamp, cover } => self.covers.put(song, stamp, cover),
            WorkDone::CoverSkipped { song, stamp } => self.covers.forget(song, stamp),
            WorkDone::Lyrics { generation, song, lyrics } => {
                if generation == self.lyrics_gen && self.lyrics_song.as_ref() == Some(&song) {
                    self.lyrics = lyrics;
                }
            }
            WorkDone::Playlist { generation, path, paths } => {
                if generation == self.playlist_gen {
                    self.playlist_loaded(path, paths);
                }
            }
            WorkDone::PlaylistEdited { path, paths, note } => match note {
                Ok(name) => {
                    self.playlist_loaded(path.clone(), paths);
                    service::ask(Ask::Changed(Some(vec![path])));
                    cx.toast(format!("Updated {name}"));
                }
                Err(why) => cx.toast(format!("Could not update the playlist: {why}")),
            },
            WorkDone::PlaylistMade { path, note } => self.playlist_made(path, note, cx),
            WorkDone::PlaylistDeleted { note } => match note {
                Ok(()) => {
                    self.section = Section::Songs;
                    service::ask(Ask::Look);
                    self.recompute();
                    cx.toast("Playlist deleted. The songs stay.");
                }
                Err(why) => cx.toast(why),
            },
            WorkDone::FolderTracks { generation, paths, at } => {
                if generation == self.args_gen && !paths.is_empty() {
                    player::send(Cmd::Play(paths, at));
                }
            }
            WorkDone::Subfolders { dir, entries } => {
                if let Some(Sheet::AddFolder { dir: shown, entries: list }) = &mut self.sheet
                    && *shown == dir
                {
                    *list = entries;
                }
            }
        }
    }
}
