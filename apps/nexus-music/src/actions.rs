//! App actions: playlists, folders, playback and track menus.

use crate::app::{Detail, Msg, MusicApp, Section, Sheet};
use crate::worker::WorkReq;
use iced::Task;
use nexus_app::{Cx, Item};
use nexus_music::error::MusicError;
use nexus_music::model::{self, OpenTarget};
use nexus_music::player::{self, Cmd};
use nexus_music::service::{self, Ask};
use nexus_music::{playlist, state};
use std::path::{Path, PathBuf};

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
            player::send(Cmd::Play(paths, at.min(self.shown_tracks.len() - 1)));
        }
    }

    pub fn open_args(&mut self, args: &[String]) {
        let Some(target) = model::resolve_arg(args) else {
            return;
        };
        match target {
            OpenTarget::Audio(file) => {
                self.args_gen += 1;
                // Folder enumeration runs on the worker thread.
                let _ = self.work_tx.send(WorkReq::FolderTracks {
                    generation: self.args_gen,
                    file,
                });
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
        state::save();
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
            items.push(Item::new(
                "Remove from this playlist",
                Msg::RemoveFromPlaylist(list.clone(), path.clone()),
            ));
        }
        if let Some(t) = self.lib.get(&path) {
            if !t.album.is_empty() {
                items.push(Item::new(
                    "Go to album",
                    Msg::OpenDetail(Detail::Album(t.album_key())),
                ));
            }
            if !t.artist.is_empty() {
                items.push(Item::new(
                    "Go to artist",
                    Msg::OpenDetail(Detail::Artist(t.artist_name().to_lowercase())),
                ));
            }
        }
        cx.menu(items);
    }

    pub fn playlist_picker(&self, song: PathBuf, cx: &mut Cx<Msg>) {
        let mut items: Vec<Item<Msg>> = self
            .lib
            .playlists
            .iter()
            .map(|p| {
                Item::new(
                    playlist::name(p),
                    Msg::AddToPlaylist(p.clone(), song.clone()),
                )
            })
            .collect();
        items.push(Item::new("New playlist…", Msg::NewPlaylist(Some(song))));
        cx.menu(items);
    }

    pub fn create_playlist(&mut self, name: String, seed: Option<PathBuf>, cx: &mut Cx<Msg>) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        let dir = state::playlist_dir();
        let path = playlist::free(&dir, &name);
        let songs: Vec<PathBuf> = seed.into_iter().collect();
        match playlist::write(&path, &songs) {
            Ok(()) => {
                self.sheet = None;
                self.section = Section::Playlist(path.clone());
                self.detail = None;
                service::ask(Ask::Look);
                self.request_playlist(path);
                cx.toast(format!("Created “{name}”"));
            }
            Err(e) => cx.toast(MusicError::PlaylistWrite(e.to_string()).to_string()),
        }
    }

    pub fn add_to_playlist(&mut self, list: PathBuf, song: PathBuf) {
        self.playlist_gen += 1;
        // Playlist read and write happen on the worker thread.
        let _ = self.work_tx.send(WorkReq::PlaylistEdit {
            generation: self.playlist_gen,
            path: list,
            add: Some(song),
            remove: None,
        });
    }

    pub fn remove_from_playlist(&mut self, list: PathBuf, song: PathBuf) {
        self.playlist_gen += 1;
        let _ = self.work_tx.send(WorkReq::PlaylistEdit {
            generation: self.playlist_gen,
            path: list,
            add: None,
            remove: Some(song),
        });
    }

    pub fn rename_playlist(&mut self, path: PathBuf, name: String, cx: &mut Cx<Msg>) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        match playlist::rename(&path, &name) {
            Ok(next) => {
                self.sheet = None;
                self.section = Section::Playlist(next.clone());
                service::ask(Ask::Look);
                self.request_playlist(next);
            }
            Err(e) => cx.toast(e.to_string()),
        }
    }

    pub fn delete_playlist(&mut self, path: PathBuf, cx: &mut Cx<Msg>) {
        match playlist::delete(&path) {
            Ok(()) => {
                self.sheet = None;
                self.section = Section::Songs;
                service::ask(Ask::Look);
                self.recompute();
                cx.toast("Playlist deleted. The songs stay.");
            }
            Err(e) => cx.toast(e.to_string()),
        }
    }

    pub fn folder_menu(&self, cx: &mut Cx<Msg>) {
        let mut items: Vec<Item<Msg>> = self
            .folders
            .iter()
            .map(|f| {
                let name = f
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| f.to_string_lossy().into_owned());
                Item::new(format!("Remove {name}"), Msg::ForgetFolder(f.clone()))
            })
            .collect();
        items.push(Item::new("Add folder…", Msg::OpenAddFolder));
        cx.menu(items);
    }

    pub fn open_add_folder(&mut self) {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()));
        let entries = model::subfolders(&home);
        self.sheet = Some(Sheet::AddFolder { dir: home, entries });
    }

    pub fn add_folder(&mut self, dir: PathBuf, cx: &mut Cx<Msg>) -> Task<Msg> {
        if !dir.is_dir() {
            cx.toast(MusicError::FolderAdd("folder does not exist".into()).to_string());
            return Task::none();
        }
        if !self.folders.contains(&dir) {
            self.folders.push(dir);
            state::get().folders = self.folders.clone();
            state::save();
            service::ask(Ask::Look);
        }
        self.sheet = None;
        Task::none()
    }

    pub fn forget_folder(&mut self, dir: PathBuf) {
        self.folders.retain(|f| f != &dir);
        state::get().folders = self.folders.clone();
        state::save();
        service::ask(Ask::Look);
    }

    pub fn close_sheet_or_escape(&mut self) {
        self.sheet = None;
    }

    pub fn folder_name(path: &Path) -> String {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned())
    }
}
