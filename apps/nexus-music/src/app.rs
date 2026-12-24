//! The window's state and what each message does to it.

pub use crate::msg::{Detail, Msg, Screen, Section, Sheet, SidePanel};
use crate::keys::SHEET_INPUT_ID;
use crate::view::{self, glyphs};
use crate::worker::{self, CoverCache, LoadedCover, WorkReq};
use iced::keyboard::{Key, Modifiers};
use iced::widget::{Id, operation};
use iced::{Size, Task, window};
use nexus_app::{App, BarButton, Cx, KeyPress, Tabs};
use nexus_music::hub::{self};
use nexus_music::library::{Group, Library};
use nexus_music::lyrics::Lyrics;
use nexus_music::model::{self, Sort};
use nexus_music::player::{self, Cmd, Now};
use nexus_music::queue::Repeat;
use nexus_music::{notify, playlist, state};
use nexus_ui::glyph;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::sync::mpsc::Sender;

const MINI_SIZE: Size = Size::new(400.0, 192.0);
const MINI_ARG: &str = "--mini";
/// Where the full window was, while the small one shows.
static LEFT: Mutex<Option<(Screen, Section, Option<Detail>)>> = Mutex::new(None);

/// A row of the queue being dragged.
#[derive(Debug, Clone, Copy)]
pub struct Drag {
    pub at: usize,
    pub moved: bool,
}

pub struct MusicApp {
    pub screen: Screen,
    pub section: Section,
    pub detail: Option<Detail>,
    pub side: Option<SidePanel>,
    pub mini: bool,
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
    pub queue_y: f32,
    pub queue_h: f32,
    pub drag: Option<Drag>,
    pub list_focus: Option<usize>,
    pub covers: CoverCache,
    pub work_tx: Sender<WorkReq>,
    work_rx: Option<iced::futures::channel::mpsc::UnboundedReceiver<worker::WorkDone>>,
    pub lyrics: Lyrics,
    pub lyrics_song: Option<PathBuf>,
    pub lyrics_gen: u64,
    pub playlist_gen: u64,
    pub args_gen: u64,
    pub play_pending_playlist: bool,
    pub seek_drag: Option<u32>,
    pub sheet: Option<Sheet>,
    pub closing: bool,
    pub quitting: bool,
    /// Stops the listening when the window goes.
    listening: Option<iced::task::Handle>,
    initial_args: Vec<String>,
}

impl MusicApp {
    pub fn current_cover(&self) -> Option<&LoadedCover> {
        let t = self.now.track.as_ref()?;
        self.covers.get(&t.path, t.mtime)
    }

    pub fn group_cover(&self, g: &Group) -> Option<&LoadedCover> {
        let t = self.lib.tracks.get(*g.songs.first()? as usize)?;
        self.covers.get(&t.path, t.mtime)
    }

    pub fn active_group(&self) -> Option<&Group> {
        let (list, key) = match self.detail.as_ref()? {
            Detail::Album(k) => (&self.lib.albums, k),
            Detail::Artist(k) => (&self.lib.artists, k),
            Detail::Genre(k) => (&self.lib.genres, k),
            Detail::Folder(k) => (&self.lib.folders, k),
        };
        list.iter().find(|g| &g.key == key)
    }

    /// The groups shown in place of songs, if this page shows groups.
    pub fn groups(&self) -> Option<&[Group]> {
        if self.detail.is_some() || !self.query.trim().is_empty() {
            return None;
        }
        match self.section {
            Section::Albums => Some(&self.lib.albums),
            Section::Artists => Some(&self.lib.artists),
            Section::Genres => Some(&self.lib.genres),
            Section::Folders => Some(&self.lib.folders),
            _ => None,
        }
    }

    pub fn detail_of(&self, key: String) -> Detail {
        match self.section {
            Section::Artists => Detail::Artist(key),
            Section::Genres => Detail::Genre(key),
            Section::Folders => Detail::Folder(key),
            _ => Detail::Album(key),
        }
    }

    pub fn request_playlist(&mut self, path: PathBuf) {
        self.playlist_gen += 1;
        let generation = self.playlist_gen;
        worker::send(&self.work_tx, WorkReq::Playlist { generation, path });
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
            Section::Favourites => (0..self.lib.tracks.len() as u32)
                .filter(|&i| self.favourites.contains(&self.lib.tracks[i as usize].path))
                .collect(),
            Section::Playlist(_) => self
                .playlist_paths
                .iter()
                .filter_map(|p| self.lib.find(p))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Ask for the covers on screen, the last first: the worker takes the
    /// newest request before the older ones.
    pub fn request_visible_covers(&mut self) {
        let mut wanted: Vec<u32> = Vec::new();
        if self.section == Section::Albums && self.groups().is_some() {
            let seen = view::grid::visible(self.scroll_y, self.view_w, self.view_h, self.lib.albums.len());
            wanted.extend(self.lib.albums[seen].iter().filter_map(|g| g.songs.first()));
        }
        wanted.extend(self.active_group().and_then(|g| g.songs.first()));
        for i in wanted.into_iter().rev() {
            if let Some(t) = self.lib.tracks.get(i as usize) {
                self.covers.want(&t.path, t.mtime, &self.work_tx);
            }
        }
        if let Some(t) = &self.now.track {
            self.covers.want(&t.path, t.mtime, &self.work_tx);
        }
    }

    pub fn sync_track_media(&mut self) {
        let song = self.now.track.as_ref().map(|t| t.path.clone());
        if song != self.lyrics_song {
            self.lyrics_song = song.clone();
            self.lyrics = Lyrics::default();
            self.lyrics_gen += 1;
            if let Some(song) = song {
                let generation = self.lyrics_gen;
                worker::send(&self.work_tx, WorkReq::Lyrics { generation, song });
            }
        }
        if let Some(t) = &self.now.track {
            self.covers.want(&t.path, t.mtime, &self.work_tx);
        }
    }

    fn playback(&mut self, msg: &Msg) -> bool {
        match *msg {
            Msg::PlayAll(shuffle) => self.play_list(0, shuffle),
            Msg::PlayRow(i) => self.play_list(i, false),
            Msg::PlayNext(ref p) => player::send(Cmd::PlayNext(vec![p.clone()])),
            Msg::Enqueue(ref p) => player::send(Cmd::Enqueue(vec![p.clone()])),
            Msg::Toggle => player::send(Cmd::Toggle),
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
            Msg::CycleRepeat => player::send(Cmd::Repeat(match self.now.queue.repeat {
                Repeat::Off => Repeat::All,
                Repeat::All => Repeat::One,
                Repeat::One => Repeat::Off,
            })),
            _ => return self.sound_and_queue(msg),
        }
        true
    }

    fn sound_and_queue(&mut self, msg: &Msg) -> bool {
        match *msg {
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
            Msg::DragStart(at) => self.drag = Some(Drag { at, moved: false }),
            Msg::DragOver(to) => {
                if let Some(d) = self.drag.filter(|d| d.at != to) {
                    player::send(Cmd::Shift(d.at, to));
                    self.drag = Some(Drag { at: to, moved: true });
                }
            }
            Msg::DragEnd => {
                if let Some(d) = self.drag.take().filter(|d| !d.moved) {
                    player::send(Cmd::Jump(d.at));
                }
            }
            Msg::QueueRemove(i) => player::send(Cmd::Remove(i)),
            Msg::QueueClear => player::send(Cmd::Clear),
            Msg::QueueScrolled(y, h) => (self.queue_y, self.queue_h) = (y, h),
            _ => return false,
        }
        true
    }

    /// Show another list from its top.
    fn go_top(&mut self) -> Task<Msg> {
        self.scroll_y = 0.0;
        self.recompute();
        operation::scroll_to(
            Id::new(view::library::LIST_ID),
            operation::AbsoluteOffset { x: 0.0, y: 0.0 },
        )
    }

    fn open_section(&mut self, s: Section) -> Task<Msg> {
        self.screen = Screen::Library;
        self.section = s.clone();
        self.detail = None;
        self.query.clear();
        self.sort = None;
        if let Section::Playlist(p) = s {
            self.playlist_paths.clear();
            self.request_playlist(p);
        }
        self.go_top()
    }

    /// A window cannot be resized in place here (the toolkit does not hear of
    /// it), so the other size is a new window that takes this one's place.
    fn toggle_mini(&mut self, cx: &mut Cx<Msg>) {
        if !self.mini {
            let place = (self.screen, self.section.clone(), self.detail.clone());
            *LEFT.lock().unwrap_or_else(PoisonError::into_inner) = Some(place);
        }
        let args = if self.mini { Vec::new() } else { vec![MINI_ARG.into()] };
        cx.new_window(args);
        self.closing = true;
        cx.close();
    }

    fn navigate(&mut self, msg: &Msg, cx: &mut Cx<Msg>) -> Option<Task<Msg>> {
        Some(match msg {
            Msg::Screen(s) => {
                self.screen = *s;
                self.request_visible_covers();
                Task::none()
            }
            Msg::Section(s) => self.open_section(s.clone()),
            Msg::OpenDetail(d) => {
                self.screen = Screen::Library;
                self.query.clear();
                self.detail = Some(d.clone());
                self.go_top()
            }
            Msg::BackDetail => {
                self.detail = None;
                self.go_top()
            }
            Msg::ToggleSide(panel) => {
                self.side = (self.side != Some(*panel)).then_some(*panel);
                self.drag = None;
                Task::none()
            }
            Msg::ToggleMini => {
                self.toggle_mini(cx);
                Task::none()
            }
            Msg::Query(q) => {
                self.query = q.clone();
                self.screen = Screen::Library;
                self.go_top()
            }
            Msg::SortBy(col) => {
                self.sort = Some(match self.sort {
                    Some((c, asc)) if c == *col => (*col, !asc),
                    _ => (*col, true),
                });
                self.recompute();
                Task::none()
            }
            _ => return None,
        })
    }

    fn sheet_message(&mut self, msg: &Msg, cx: &mut Cx<Msg>) -> Option<Task<Msg>> {
        match msg {
            Msg::NewPlaylist(seed) => {
                let (name, seed) = (String::new(), seed.clone());
                self.sheet = Some(Sheet::NewPlaylist { name, seed });
                return Some(operation::focus(Id::new(SHEET_INPUT_ID)));
            }
            Msg::RenamePlaylistPrompt(path) => {
                let (name, path) = (playlist::name(path), path.clone());
                self.sheet = Some(Sheet::RenamePlaylist { path, name });
                return Some(operation::focus(Id::new(SHEET_INPUT_ID)));
            }
            Msg::DeletePlaylistPrompt(path) => {
                let (name, path) = (playlist::name(path), path.clone());
                self.sheet = Some(Sheet::DeletePlaylist { path, name });
            }
            Msg::SheetInput(v) => {
                if let Some(Sheet::NewPlaylist { name, .. } | Sheet::RenamePlaylist { name, .. }) =
                    &mut self.sheet
                {
                    *name = v.chars().take(80).collect();
                }
            }
            Msg::SheetConfirm => self.confirm_sheet(cx),
            Msg::OpenAddFolder => self.browse(state::home()),
            Msg::BrowseFolder(dir) => self.browse(dir.clone()),
            Msg::CloseSheet => self.sheet = None,
            _ => return None,
        }
        Some(Task::none())
    }

    fn quit(&mut self, cx: &mut Cx<Msg>) {
        self.quitting = true;
        notify::dismiss();
        player::send(Cmd::Quit);
        cx.close();
    }

    fn close_to_background(&mut self, cx: &mut Cx<Msg>) {
        self.closing = true;
        if let Some(t) = &self.now.track {
            notify::background(&t.title, t.artist_name());
        }
        cx.close();
    }
}

impl App for MusicApp {
    type Message = Msg;

    fn new(args: &[String], cx: &mut Cx<Msg>) -> Self {
        crate::services();
        let kept = state::get().clone();
        let (work_tx, work_rx) = worker::spawn();
        let mut app = Self {
            screen: Screen::Library,
            section: Section::Songs,
            detail: None,
            side: None,
            mini: args.iter().any(|a| a == MINI_ARG),
            lib: hub::library(),
            now: hub::now(),
            favourites: kept.favourites,
            folders: kept.folders,
            query: String::new(),
            sort: None,
            shown_tracks: Vec::new(),
            playlist_paths: Vec::new(),
            scroll_y: 0.0,
            view_h: cx.size.height,
            view_w: cx.size.width,
            queue_y: 0.0,
            queue_h: cx.size.height,
            drag: None,
            list_focus: None,
            covers: CoverCache::default(),
            work_tx,
            work_rx: Some(work_rx),
            lyrics: Lyrics::default(),
            lyrics_song: None,
            lyrics_gen: 0,
            playlist_gen: 0,
            args_gen: 0,
            play_pending_playlist: false,
            seek_drag: None,
            sheet: None,
            closing: false,
            quitting: false,
            listening: None,
            initial_args: args.to_vec(),
        };
        let left = LEFT.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some((screen, section, detail)) = left.filter(|_| !app.mini) {
            (app.screen, app.section, app.detail) = (screen, section, detail);
            if let Section::Playlist(p) = &app.section {
                app.request_playlist(p.clone());
            }
        }
        app.recompute();
        app.sync_track_media();
        app
    }

    fn window_size(args: &[String]) -> Option<Size> {
        args.iter().any(|a| a == MINI_ARG).then_some(MINI_SIZE)
    }

    fn opened(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        notify::dismiss();
        player::send(Cmd::Looked);
        let args = std::mem::take(&mut self.initial_args);
        if !args.is_empty() {
            self.open_args(&args);
        }
        let (listen, handle) = Task::run(hub::listen(), Msg::Hub).abortable();
        self.listening = Some(handle.abort_on_drop());
        match self.work_rx.take() {
            Some(rx) => Task::batch([listen, worker::answers(rx)]),
            None => listen,
        }
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.playback(&message) {
            return Task::none();
        }
        if let Some(task) = self.navigate(&message, cx) {
            return task;
        }
        if let Some(task) = self.sheet_message(&message, cx) {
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
            Msg::AddToPlaylist(l, s) => self.edit_playlist(l, Some(s), None),
            Msg::RemoveFromPlaylist(l, s) => self.edit_playlist(l, None, Some(s)),
            Msg::FolderMenu => self.folder_menu(cx),
            Msg::SectionMenu => self.section_menu(cx),
            Msg::ForgetFolder(d) => self.forget_folder(d),
            Msg::Scrolled(y, h) => {
                (self.scroll_y, self.view_h) = (y, h);
                self.request_visible_covers();
            }
            Msg::ListResized(w, h) => {
                (self.view_w, self.view_h) = (w, h);
                self.request_visible_covers();
            }
            Msg::Open(args) => {
                self.open_args(&args);
                return window::gain_focus(cx.window);
            }
            Msg::Key(k) => return self.handle_key(k, cx),
            Msg::Closing => self.close_to_background(cx),
            Msg::Quit => self.quit(cx),
            _ => {}
        }
        Task::none()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        view::root(self, cx)
    }

    fn title(&self) -> Option<String> {
        let t = self.now.track.as_ref().filter(|_| self.mini)?;
        Some(t.title.clone())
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
        let mini = BarButton {
            glyph: glyphs::MINI,
            label: if self.mini { "Full window (Ctrl+M)" } else { "Small window (Ctrl+M)" },
            on: self.mini,
            message: Msg::ToggleMini,
        };
        if self.mini {
            return vec![mini];
        }
        vec![
            BarButton {
                glyph: glyphs::QUEUE,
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
            mini,
        ]
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(iced::Element<'a, Msg>, Msg)> {
        view::sheet::sheet(self, cx.ui).map(|s| (s, Msg::CloseSheet))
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
        let mut out = self.debug_playing();
        if let (Value::Object(all), Value::Object(more)) = (&mut out, self.debug_library()) {
            all.extend(more);
        }
        out
    }
}

impl MusicApp {
    fn debug_playing(&self) -> Value {
        let track = self.now.track.as_deref();
        json!({
            "screen": format!("{:?}", self.screen),
            "side": self.side.map(|s| format!("{s:?}")),
            "mini": self.mini,
            "playing": self.now.playing,
            "title": track.map(|t| t.title.as_str()),
            "artist": track.map(|t| t.artist_name()),
            "position_ms": self.now.position_ms,
            "length_ms": self.now.length_ms,
            "volume": self.now.volume,
            "speed": self.now.speed,
            "shuffle": self.now.queue.shuffle,
            "repeat": format!("{:?}", self.now.queue.repeat),
            "eq": self.now.eq,
            "level": self.now.level,
            "sleep": self.now.sleep,
            "queue_len": self.now.queue.items.len(),
            "queue_at": self.now.queue.at,
            "lyrics_lines": self.lyrics.lines.len(),
            "lyrics_timed": self.lyrics.timed,
            "has_cover": self.current_cover().is_some(),
        })
    }

    fn debug_library(&self) -> Value {
        let shown: Vec<&str> = self
            .shown_tracks
            .iter()
            .take(20)
            .filter_map(|&i| self.lib.tracks.get(i as usize).map(|t| t.title.as_str()))
            .collect();
        let playlists: Vec<String> = self.lib.playlists.iter().map(|p| playlist::name(p)).collect();
        json!({
            "section": self.section.name(),
            "detail": self.detail.is_some(),
            "track_count": self.lib.tracks.len(),
            "shown_count": self.shown_tracks.len(),
            "shown_titles": shown,
            "albums_count": self.lib.albums.len(),
            "artists_count": self.lib.artists.len(),
            "playlists": playlists,
            "favourites_count": self.favourites.len(),
            "query": self.query,
            "sheet": self.sheet.is_some(),
        })
    }
}
