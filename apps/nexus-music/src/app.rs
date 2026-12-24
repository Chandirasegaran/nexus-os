//! Thin app state and message dispatch.

use crate::keys::SHEET_INPUT_ID;
use crate::worker::{self, CoverCache, WorkDone, WorkReq};
use iced::futures::channel::mpsc::UnboundedReceiver;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{Id, operation};
use iced::{Size, Task, window};
use nexus_app::{App, BarButton, Cx, KeyPress, Tabs};
use nexus_motion::motion;
use nexus_music::hub::{self, Update};
use nexus_music::library::{Group, Library};
use nexus_music::lyrics::Lyrics;
use nexus_music::model::{self, Sort};
use nexus_music::player::{self, Cmd, Now};
use nexus_music::queue::Repeat;
use nexus_music::service::{self, Ask};
use nexus_music::{notify, playlist, state};
use nexus_ui::glyph;
use nexus_ui::motion::{Appear, policy};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;

const QUEUE_ICON: &str = "M4 7h16M4 12h16M4 17h9";
const MINI_ICON: &str = "M4 6h16v12H4zM12 11h6v5h-6z";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Library,
    NowPlaying,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    Recent,
    Songs,
    Albums,
    Artists,
    Genres,
    Folders,
    Favourites,
    Playlist(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    Album(String),
    Artist(String),
    Genre(String),
    Folder(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidePanel {
    Queue,
    Sound,
}

#[derive(Debug, Clone)]
pub enum Sheet {
    NewPlaylist { name: String, seed: Option<PathBuf> },
    RenamePlaylist { path: PathBuf, name: String },
    DeletePlaylist { path: PathBuf, name: String },
    AddFolder { dir: PathBuf, entries: Vec<PathBuf> },
}

#[derive(Debug, Clone)]
pub enum Msg {
    Hub(Update),
    Work(WorkDone),
    Screen(Screen),
    Section(Section),
    OpenDetail(Detail),
    BackDetail,
    ToggleSide(SidePanel),
    ToggleMini,
    Query(String),
    SortBy(Sort),
    PlayAll(bool),
    PlayRow(usize),
    PlayTrack(PathBuf),
    PlayNext(PathBuf),
    Enqueue(PathBuf),
    Toggle,
    Stop,
    Next,
    Prev,
    SeekPreview(u32),
    SeekCommit,
    SeekAt(u32),
    SeekBy(i32),
    Volume(u32),
    ToggleShuffle,
    CycleRepeat,
    Preset(usize),
    Band(usize, f32),
    Speed(f64),
    Level(bool),
    Sleep(u32),
    QueueJump(usize),
    QueueRemove(usize),
    QueueShift(usize, usize),
    QueueClear,
    ToggleFavourite(PathBuf),
    ToggleFavouriteCurrent,
    TrackMenu(PathBuf),
    PlaylistPicker(PathBuf),
    NewPlaylist(Option<PathBuf>),
    RenamePlaylistPrompt(PathBuf),
    DeletePlaylistPrompt(PathBuf),
    ConfirmDeletePlaylist,
    SheetInput(String),
    CreatePlaylist,
    RenamePlaylist,
    AddToPlaylist(PathBuf, PathBuf),
    RemoveFromPlaylist(PathBuf, PathBuf),
    FolderMenu,
    OpenAddFolder,
    BrowseFolder(PathBuf),
    ChooseFolder,
    ForgetFolder(PathBuf),
    CloseSheet,
    Scrolled(f32, f32),
    ListResized(f32, f32),
    FocusRow(usize),
    Tick,
    Open(Vec<String>),
    Key(KeyPress),
    Closing,
    Quit,
}

pub struct MusicApp {
    pub screen: Screen,
    pub section: Section,
    pub detail: Option<Detail>,
    pub side: Option<SidePanel>,
    pub mini: bool,
    pub normal_size: Size,
    pub lib: Arc<Library>,
    pub now: Arc<Now>,
    pub favourites: BTreeSet<PathBuf>,
    pub folders: Vec<PathBuf>,
    pub query: String,
    pub sort: Option<(Sort, bool)>,
    pub shown_tracks: Vec<u32>,
    pub playlist_paths: Vec<PathBuf>,
    pub scroll_y: f32,
    pub view_h: f32,
    pub view_w: f32,
    pub list_focus: Option<usize>,
    pub covers: CoverCache,
    pub work_tx: Sender<WorkReq>,
    work_rx: Option<UnboundedReceiver<WorkDone>>,
    pub cover_gen: u64,
    pub lyrics: Lyrics,
    pub lyrics_song: Option<PathBuf>,
    pub lyrics_gen: u64,
    pub playlist_gen: u64,
    pub args_gen: u64,
    pub play_pending_playlist: bool,
    pub seek_drag: Option<u32>,
    pub sheet: Option<Sheet>,
    pub appear: Option<Appear>,
    pub closing: bool,
    pub quitting: bool,
    initial_args: Vec<String>,
}

impl MusicApp {
    pub fn current_cover(&self) -> Option<&worker::LoadedCover> {
        let t = self.now.track.as_ref()?;
        self.covers.get(&t.path, t.mtime)
    }

    pub fn active_group(&self) -> Option<&Group> {
        let detail = self.detail.as_ref()?;
        match detail {
            Detail::Album(k) => self.lib.albums.iter().find(|g| &g.key == k),
            Detail::Artist(k) => self.lib.artists.iter().find(|g| &g.key == k),
            Detail::Genre(k) => self.lib.genres.iter().find(|g| &g.key == k),
            Detail::Folder(k) => self.lib.folders.iter().find(|g| &g.key == k),
        }
    }

    pub fn request_playlist(&mut self, path: PathBuf) {
        self.playlist_gen += 1;
        let _ = self.work_tx.send(WorkReq::Playlist {
            generation: self.playlist_gen,
            path,
        });
    }

    pub fn recompute(&mut self) {
        let mut ids = if !self.query.trim().is_empty() {
            self.lib.search(&self.query)
        } else if let Some(group) = self.active_group() {
            group.songs.clone()
        } else {
            self.section_tracks()
        };
        if let Some((sort, asc)) = self.sort {
            model::sort_tracks(&self.lib.tracks, &mut ids, sort, asc);
        }
        self.shown_tracks = ids;
        self.list_focus = None;
        self.request_visible_covers();
    }

    fn section_tracks(&self) -> Vec<u32> {
        match &self.section {
            Section::Recent => self.lib.recent.clone(),
            Section::Songs => (0..self.lib.tracks.len() as u32).collect(),
            Section::Favourites => self
                .lib
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| self.favourites.contains(&t.path))
                .map(|(i, _)| i as u32)
                .collect(),
            Section::Playlist(_) => self
                .playlist_paths
                .iter()
                .filter_map(|p| self.lib.find(p))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn request_visible_covers(&mut self) {
        self.cover_gen += 1;
        let gen = self.cover_gen;
        if let Some(t) = &self.now.track {
            self.covers.want(&t.path, t.mtime, gen, &self.work_tx);
        }
        let Some(group) = self.active_group() else {
            if self.section == Section::Albums && self.detail.is_none() {
                let (range, _, _) =
                    model::visible_rows(self.scroll_y, self.view_h, crate::view::CARD_ROW_H, self.lib.albums.len());
                for g in self.lib.albums[range].iter().rev() {
                    if let Some(&idx) = g.songs.first()
                        && let Some(t) = self.lib.tracks.get(idx as usize)
                    {
                        self.covers.want(&t.path, t.mtime, gen, &self.work_tx);
                    }
                }
            }
            return;
        };
        if let Some(&idx) = group.songs.first()
            && let Some(t) = self.lib.tracks.get(idx as usize)
        {
            self.covers.want(&t.path, t.mtime, gen, &self.work_tx);
        }
    }

    fn sync_track_media(&mut self) {
        let song = self.now.track.as_ref().map(|t| t.path.clone());
        if song != self.lyrics_song {
            self.lyrics_song = song.clone();
            self.lyrics = Lyrics::default();
            self.lyrics_gen += 1;
            if let Some(path) = song {
                let _ = self.work_tx.send(WorkReq::Lyrics {
                    generation: self.lyrics_gen,
                    song: path,
                });
            }
        }
        if let Some(t) = &self.now.track {
            self.covers.want(&t.path, t.mtime, self.cover_gen, &self.work_tx);
        }
    }

    fn trigger_appear(&mut self, cx: &Cx<Msg>) {
        self.appear = Some(Appear::new(motion::MENU, policy(cx.reduce_motion)));
    }

    fn handle_hub(&mut self, u: Update, cx: &mut Cx<Msg>) -> Task<Msg> {
        match u {
            Update::Library(lib) => {
                self.lib = lib;
                self.recompute();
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

    fn handle_work(&mut self, done: WorkDone, cx: &mut Cx<Msg>) {
        match done {
            WorkDone::Cover {
                generation,
                song,
                stamp,
                cover,
            } => {
                let is_current = self.now.track.as_ref().is_some_and(|t| t.path == song);
                if generation == self.cover_gen || is_current {
                    self.covers.put(song, stamp, cover);
                }
            }
            WorkDone::Lyrics {
                generation,
                song,
                lyrics,
            } => {
                if generation == self.lyrics_gen && self.lyrics_song.as_ref() == Some(&song) {
                    self.lyrics = lyrics;
                }
            }
            WorkDone::Playlist {
                generation,
                path,
                paths,
            } => {
                if generation == self.playlist_gen && self.section == Section::Playlist(path) {
                    self.playlist_paths = paths;
                    self.recompute();
                    if self.play_pending_playlist {
                        self.play_pending_playlist = false;
                        self.play_list(0, false);
                    }
                }
            }
            WorkDone::PlaylistSaved {
                generation,
                path,
                paths,
                note,
            } => match note {
                Ok(name) => {
                    if generation == self.playlist_gen && self.section == Section::Playlist(path.clone()) {
                        self.playlist_paths = paths;
                        self.recompute();
                    }
                    service::ask(Ask::Changed(Some(vec![path])));
                    cx.toast(format!("Updated {name}"));
                }
                Err(why) => cx.toast(format!("Could not update playlist: {why}")),
            },
            WorkDone::FolderTracks {
                generation,
                paths,
                at,
            } => {
                if generation == self.args_gen && !paths.is_empty() {
                    player::send(Cmd::Play(paths, at));
                }
            }
        }
    }

    fn handle_playback(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::PlayAll(shuffle) => self.play_list(0, shuffle),
            Msg::PlayRow(i) => self.play_list(i, false),
            Msg::PlayTrack(p) => player::send(Cmd::Play(vec![p], 0)),
            Msg::PlayNext(p) => player::send(Cmd::PlayNext(vec![p])),
            Msg::Enqueue(p) => player::send(Cmd::Enqueue(vec![p])),
            Msg::Toggle => player::send(Cmd::Toggle),
            Msg::Stop => player::send(Cmd::Stop),
            Msg::Next => player::send(Cmd::Next),
            Msg::Prev => player::send(Cmd::Prev),
            Msg::SeekPreview(ms) => self.seek_drag = Some(ms),
            Msg::SeekCommit => {
                if let Some(ms) = self.seek_drag.take() {
                    player::send(Cmd::Seek(ms));
                }
            }
            Msg::SeekAt(ms) => player::send(Cmd::Seek(ms)),
            Msg::SeekBy(ms) => player::send(Cmd::SeekBy(ms)),
            Msg::Volume(v) => player::send(Cmd::Volume(v)),
            Msg::ToggleShuffle => player::send(Cmd::Shuffle(!self.now.queue.shuffle)),
            Msg::CycleRepeat => {
                let next = match self.now.queue.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
                player::send(Cmd::Repeat(next));
            }
            Msg::Preset(i) => {
                if let Some((_, bands)) = player::PRESETS.get(i) {
                    player::send(Cmd::Eq(*bands));
                }
            }
            Msg::Band(i, gain) => {
                let mut eq = self.now.eq;
                if let Some(slot) = eq.get_mut(i) {
                    *slot = gain.clamp(-12.0, 12.0);
                    player::send(Cmd::Eq(eq));
                }
            }
            Msg::Speed(s) => player::send(Cmd::Speed(s)),
            Msg::Level(on) => player::send(Cmd::Level(on)),
            Msg::Sleep(m) => player::send(Cmd::Sleep(m)),
            Msg::QueueJump(i) => player::send(Cmd::Jump(i)),
            Msg::QueueRemove(i) => player::send(Cmd::Remove(i)),
            Msg::QueueShift(a, b) => player::send(Cmd::Shift(a, b)),
            Msg::QueueClear => player::send(Cmd::Clear),
            _ => return false,
        }
        true
    }

    fn handle_nav(&mut self, msg: Msg, cx: &mut Cx<Msg>) -> Option<Task<Msg>> {
        match msg {
            Msg::Screen(s) => {
                self.screen = s;
                self.trigger_appear(cx);
                self.request_visible_covers();
            }
            Msg::Section(s) => {
                self.section = s.clone();
                self.detail = None;
                self.query.clear();
                self.sort = None;
                self.scroll_y = 0.0;
                self.trigger_appear(cx);
                if let Section::Playlist(p) = s {
                    self.playlist_paths.clear();
                    self.request_playlist(p);
                } else {
                    self.recompute();
                }
            }
            Msg::OpenDetail(d) => {
                self.detail = Some(d);
                self.scroll_y = 0.0;
                self.recompute();
            }
            Msg::BackDetail => {
                self.detail = None;
                self.scroll_y = 0.0;
                self.recompute();
            }
            Msg::ToggleSide(panel) => {
                self.side = (self.side != Some(panel)).then_some(panel);
            }
            Msg::ToggleMini => {
                self.mini = !self.mini;
                let target = if self.mini {
                    self.normal_size = cx.size;
                    Size::new(400.0, 192.0)
                } else {
                    self.normal_size
                };
                return Some(window::resize(cx.window, target));
            }
            Msg::Query(q) => {
                self.query = q;
                self.scroll_y = 0.0;
                self.recompute();
            }
            Msg::SortBy(col) => {
                self.sort = Some(match self.sort {
                    Some((c, asc)) if c == col => (col, !asc),
                    _ => (col, true),
                });
                self.recompute();
            }
            _ => return None,
        }
        Some(Task::none())
    }

    fn handle_sheet(&mut self, msg: Msg, cx: &mut Cx<Msg>) -> Option<Task<Msg>> {
        match msg {
            Msg::NewPlaylist(seed) => {
                self.sheet = Some(Sheet::NewPlaylist {
                    name: String::new(),
                    seed,
                });
                return Some(operation::focus(Id::new(SHEET_INPUT_ID)));
            }
            Msg::RenamePlaylistPrompt(path) => {
                self.sheet = Some(Sheet::RenamePlaylist {
                    name: playlist::name(&path),
                    path,
                });
                return Some(operation::focus(Id::new(SHEET_INPUT_ID)));
            }
            Msg::DeletePlaylistPrompt(path) => {
                self.sheet = Some(Sheet::DeletePlaylist {
                    name: playlist::name(&path),
                    path,
                });
            }
            Msg::ConfirmDeletePlaylist => {
                if let Some(Sheet::DeletePlaylist { path, .. }) = self.sheet.clone() {
                    self.delete_playlist(path, cx);
                }
            }
            Msg::SheetInput(v) => {
                let v: String = v.chars().take(80).collect();
                match &mut self.sheet {
                    Some(Sheet::NewPlaylist { name, .. })
                    | Some(Sheet::RenamePlaylist { name, .. }) => *name = v,
                    _ => {}
                }
            }
            Msg::CreatePlaylist => {
                if let Some(Sheet::NewPlaylist { name, seed }) = self.sheet.clone() {
                    self.create_playlist(name, seed, cx);
                }
            }
            Msg::RenamePlaylist => {
                if let Some(Sheet::RenamePlaylist { path, name }) = self.sheet.clone() {
                    self.rename_playlist(path, name, cx);
                }
            }
            Msg::OpenAddFolder => self.open_add_folder(),
            Msg::BrowseFolder(dir) => {
                self.sheet = Some(Sheet::AddFolder {
                    entries: model::subfolders(&dir),
                    dir,
                });
            }
            Msg::ChooseFolder => {
                if let Some(Sheet::AddFolder { dir, .. }) = self.sheet.clone() {
                    return Some(self.add_folder(dir, cx));
                }
            }
            Msg::CloseSheet => self.close_sheet_or_escape(),
            _ => return None,
        }
        Some(Task::none())
    }
}

impl App for MusicApp {
    type Message = Msg;

    fn new(args: &[String], cx: &mut Cx<Msg>) -> Self {
        let kept = state::get().clone();
        let (work_tx, work_rx) = worker::spawn();
        let mut app = Self {
            screen: Screen::Library,
            section: Section::Recent,
            detail: None,
            side: None,
            mini: false,
            normal_size: cx.size,
            lib: hub::library(),
            now: hub::now(),
            favourites: kept.favourites,
            folders: kept.folders,
            query: String::new(),
            sort: None,
            shown_tracks: Vec::new(),
            playlist_paths: Vec::new(),
            scroll_y: 0.0,
            view_h: (cx.size.height - nexus_app::BAR - crate::view::PLAYER_H).max(100.0),
            view_w: cx.size.width,
            list_focus: None,
            covers: CoverCache::default(),
            work_tx,
            work_rx: Some(work_rx),
            cover_gen: 0,
            lyrics: Lyrics::default(),
            lyrics_song: None,
            lyrics_gen: 0,
            playlist_gen: 0,
            args_gen: 0,
            play_pending_playlist: false,
            seek_drag: None,
            sheet: None,
            appear: None,
            closing: false,
            quitting: false,
            initial_args: args.to_vec(),
        };
        app.recompute();
        app.sync_track_media();
        app
    }

    fn opened(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        notify::dismiss();
        player::send(Cmd::Looked);
        let args = std::mem::take(&mut self.initial_args);
        if !args.is_empty() {
            self.open_args(&args);
        }
        let mut tasks = vec![Task::run(hub::listen(), Msg::Hub)];
        if let Some(rx) = self.work_rx.take() {
            tasks.push(Task::run(rx, Msg::Work));
        }
        Task::batch(tasks)
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.handle_playback(message.clone()) {
            return Task::none();
        }
        if let Some(task) = self.handle_nav(message.clone(), cx) {
            return task;
        }
        if let Some(task) = self.handle_sheet(message.clone(), cx) {
            return task;
        }
        match message {
            Msg::Hub(u) => return self.handle_hub(u, cx),
            Msg::Work(d) => self.handle_work(d, cx),
            Msg::ToggleFavourite(p) => self.toggle_favourite(p),
            Msg::ToggleFavouriteCurrent => {
                if let Some(t) = &self.now.track {
                    self.toggle_favourite(t.path.clone());
                }
            }
            Msg::TrackMenu(p) => self.track_menu(p, cx),
            Msg::PlaylistPicker(p) => self.playlist_picker(p, cx),
            Msg::AddToPlaylist(l, s) => self.add_to_playlist(l, s),
            Msg::RemoveFromPlaylist(l, s) => self.remove_from_playlist(l, s),
            Msg::FolderMenu => self.folder_menu(cx),
            Msg::ForgetFolder(d) => self.forget_folder(d),
            Msg::Scrolled(y, h) => {
                self.scroll_y = y;
                self.view_h = h;
                self.request_visible_covers();
            }
            Msg::ListResized(w, h) => {
                if (self.view_w, self.view_h) != (w, h) {
                    self.view_w = w;
                    self.view_h = h;
                    self.request_visible_covers();
                }
            }
            Msg::FocusRow(i) => self.list_focus = Some(i),
            Msg::Tick => {
                if self.appear.is_some_and(|a| a.done()) {
                    self.appear = None;
                }
            }
            Msg::Open(args) => self.open_args(&args),
            Msg::Key(k) => return self.handle_key(k, cx),
            Msg::Closing => {
                self.closing = true;
                if let Some(t) = &self.now.track {
                    notify::background(&t.title, t.artist_name());
                }
                cx.close();
            }
            Msg::Quit => {
                self.quitting = true;
                notify::dismiss();
                player::send(Cmd::Quit);
                cx.close();
            }
            _ => {}
        }
        Task::none()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        crate::view::root(self, cx)
    }

    fn title(&self) -> Option<String> {
        if self.mini {
            return Some(
                self.now
                    .track
                    .as_ref()
                    .map_or_else(|| "Music".into(), |t| t.title.clone()),
            );
        }
        None
    }

    fn tabs(&self) -> Option<Tabs<Msg>> {
        (!self.mini).then(|| Tabs {
            labels: vec![
                ("Library".into(), Msg::Screen(Screen::Library)),
                ("Now playing".into(), Msg::Screen(Screen::NowPlaying)),
            ],
            selected: usize::from(self.screen == Screen::NowPlaying),
        })
    }

    fn buttons(&self) -> Vec<BarButton<Msg>> {
        if self.mini {
            return vec![BarButton {
                glyph: MINI_ICON,
                label: "Restore window (Ctrl+M)",
                on: true,
                message: Msg::ToggleMini,
            }];
        }
        vec![
            BarButton {
                glyph: QUEUE_ICON,
                label: "Up next (Q)",
                on: self.side == Some(SidePanel::Queue),
                message: Msg::ToggleSide(SidePanel::Queue),
            },
            BarButton {
                glyph: glyph::SLIDERS,
                label: "Sound (E)",
                on: self.side == Some(SidePanel::Sound),
                message: Msg::ToggleSide(SidePanel::Sound),
            },
            BarButton {
                glyph: MINI_ICON,
                label: "Small window (Ctrl+M)",
                on: false,
                message: Msg::ToggleMini,
            },
        ]
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(iced::Element<'a, Msg>, Msg)> {
        crate::view::library::sheet(self, cx.ui).map(|s| (s, Msg::CloseSheet))
    }

    fn claims(&self, press: &KeyPress) -> bool {
        self.sheet.is_some()
            || (press.modifiers == Modifiers::CTRL
                && matches!(&press.key, Key::Character(c) if matches!(c.as_str(), "n" | "q")))
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn reuse(&mut self, args: &[String], _cx: &mut Cx<Msg>) -> Option<Task<Msg>> {
        if !args.is_empty() {
            self.open_args(args);
        }
        Some(Task::none())
    }

    fn adopt(&self, args: &[String]) -> Option<Msg> {
        Some(Msg::Open(args.to_vec()))
    }

    fn may_close(&self) -> Option<Msg> {
        (self.now.playing && !self.quitting && !self.closing).then_some(Msg::Closing)
    }

    fn keep_alive(&self) -> bool {
        self.now.playing && !self.quitting
    }

    fn debug(&self) -> Value {
        let track = self.now.track.as_deref();
        let repeat = match self.now.queue.repeat {
            Repeat::Off => "off",
            Repeat::All => "all",
            Repeat::One => "one",
        };
        json!({
            "screen": format!("{:?}", self.screen),
            "section": section_name(&self.section),
            "detail": self.detail.as_ref().map(|d| format!("{d:?}")),
            "side": self.side.map(|s| format!("{s:?}")),
            "mini": self.mini,
            "playing": self.now.playing,
            "title": track.map(|t| t.title.as_str()),
            "artist": track.map(|t| t.artist_name()),
            "album": track.map(|t| t.album_name()),
            "position_ms": self.now.position_ms,
            "length_ms": self.now.length_ms,
            "volume": self.now.volume,
            "speed": self.now.speed,
            "shuffle": self.now.queue.shuffle,
            "repeat": repeat,
            "eq": self.now.eq,
            "level": self.now.level,
            "sleep": self.now.sleep,
            "queue_len": self.now.queue.items.len(),
            "queue_at": self.now.queue.at,
            "queue_titles": self.now.queue.items.iter().take(20).map(|i| {
                self.lib.get(&i.path).map_or_else(|| Path::new(&i.path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), |t| t.title.clone())
            }).collect::<Vec<_>>(),
            "track_count": self.lib.tracks.len(),
            "shown_count": self.shown_tracks.len(),
            "shown_titles": self.shown_tracks.iter().take(20).filter_map(|&i| self.lib.tracks.get(i as usize).map(|t| t.title.as_str())).collect::<Vec<_>>(),
            "albums_count": self.lib.albums.len(),
            "artists_count": self.lib.artists.len(),
            "genres_count": self.lib.genres.len(),
            "folders_count": self.lib.folders.len(),
            "playlists": self.lib.playlists.iter().map(|p| playlist::name(p)).collect::<Vec<_>>(),
            "favourites_count": self.favourites.len(),
            "lyrics_lines": self.lyrics.lines.len(),
            "lyrics_timed": self.lyrics.timed,
            "has_cover": self.current_cover().is_some(),
            "cover_colour": self.current_cover().map(|c| c.colour),
            "query": self.query,
            "sheet": self.sheet.is_some(),
            "reading": self.lib.reading,
        })
    }
}

fn section_name(s: &Section) -> String {
    match s {
        Section::Recent => "Recent".into(),
        Section::Songs => "Songs".into(),
        Section::Albums => "Albums".into(),
        Section::Artists => "Artists".into(),
        Section::Genres => "Genres".into(),
        Section::Folders => "Folders".into(),
        Section::Favourites => "Favourites".into(),
        Section::Playlist(p) => format!("Playlist:{}", playlist::name(p)),
    }
}
