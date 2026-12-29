//! The window: its tabs, and what every message does.

use crate::actions::{Job, Sheet};
use crate::fileview::{Column, ViewEvent};
use crate::geometry::{Geometry, Mode};
use crate::load::Loaded;
use crate::sidebar::{Row, SideEvent};
use crate::store::Prefs;
use crate::tab::{GroupBy, Place, Sort, Tab};
use crate::thumbs::{self, Thumbs};
use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use iced::{Element, Rectangle, Task, widget::operation};
use nexus_app::{App, Cx, KeyPress};
use nexus_exchange::{Drag, Exchange};
use nexus_fs::archive::Format;
use nexus_fs::{Answer, Env, Event};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

pub const PATH_ID: &str = "files-path";
pub const SEARCH_ID: &str = "files-search";
pub const RENAME_ID: &str = "files-rename";
pub const INPUT_ID: &str = "files-input";

#[derive(Debug, Clone)]
pub enum Msg {
    Go(Place),
    Back,
    Forward,
    Up,
    Reload,
    NewTab(Option<Place>),
    SelectTab(usize),
    CloseTab(usize),
    CloseOthers(usize),
    ReopenTab,
    TabMenu(usize),
    TabToWindow(usize),
    TabPress(usize),
    TabEnter(usize),
    TabRelease,
    Loaded(u64, u64, Loaded),
    Thumb(thumbs::Made),
    View(ViewEvent),
    Side(SideEvent),
    SetMode(Mode),
    /// This view for folders without their own, or for every folder.
    Usual { every: bool },
    Zoom(f32),
    ZoomDone,
    ToggleHidden,
    ToggleDetails,
    SortBy(Sort),
    Descending(bool),
    Group(GroupBy),
    ToggleColumn(Column),
    EditPath,
    PathTyped(String),
    PathGo,
    Search(String),
    SearchContents,
    NewMenu,
    SortMenu,
    ViewMenu,
    MoreMenu,
    Open,
    OpenWith,
    Wallpaper(PathBuf),
    OpenNewTab,
    OpenNewWindow,
    OpenTerminal,
    CopyPath,
    Cut,
    Copy,
    Paste,
    Pasted(bool, Vec<PathBuf>, PathBuf),
    PasteLink,
    Delete,
    DeleteForGood,
    DeleteNow,
    EmptyNow,
    Edit(PathBuf),
    Run(PathBuf),
    Rename,
    RenameTyped(String),
    RenameDone,
    NewFolder,
    NewFile(Option<PathBuf>),
    MakeLink,
    Compress(Format),
    CompressDialog,
    Extract,
    ExtractTo,
    Restore,
    EmptyTrash,
    Undo,
    Redo,
    SelectAll,
    Invert,
    Properties,
    Preview,
    /// Ask the desktop where to cast this file.
    Cast(PathBuf),
    Pin(PathBuf),
    Unpin(PathBuf),
    PinMove(PathBuf, i32),
    Job(u64, Arc<Event>),
    Answer(u64, Answer),
    ClashAnswer(u64, u8),
    Pause(u64),
    Cancel(u64),
    CancelAll,
    SheetTyped(usize, String),
    SheetOk,
    SheetToggle,
    SheetPick(usize),
    SheetClose,
    /// A button of a sheet: close it and do this.
    Then(Box<Msg>),
    Sheet(Box<Sheet>),
    Toast(String),
    Surface(Option<u64>),
    Drag(Drag),
    Mount(String),
    Eject(String),
    ConnectServer,
    DrivesChanged,
    Drives(crate::sidebar::Drives),
    WantPassword(String),
    Key(KeyPress),
    FilterMenu,
    Previewed(PathBuf, crate::sheets::Content),
    Prop(crate::properties::PropMsg),
    Hashed(String),
    Checksum,
    Chmod(u32),
    Nothing,
}

/// What every window of the program shares.
#[derive(Default)]
pub struct Shared {
    /// Cut and not yet pasted: drawn faded.
    pub cut: HashSet<PathBuf>,
    /// Used when there is no system clipboard.
    pub clipboard: Option<(bool, Vec<PathBuf>)>,
    pub undo: Vec<nexus_fs::Record>,
    pub redo: Vec<nexus_fs::Record>,
    pub closed: Vec<Place>,
}

pub fn shared() -> MutexGuard<'static, Shared> {
    static S: OnceLock<Mutex<Shared>> = OnceLock::new();
    S.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Drags are told to the window they are over.
type Listeners = Mutex<Vec<(u64, UnboundedSender<Drag>)>>;
static LISTENERS: Listeners = Mutex::new(Vec::new());
static EXCHANGE: OnceLock<Option<Arc<Exchange>>> = OnceLock::new();

pub fn exchange() -> Option<&'static Arc<Exchange>> {
    EXCHANGE.get().and_then(Option::as_ref)
}

fn route(drag: Drag) {
    let listeners = LISTENERS.lock().unwrap_or_else(PoisonError::into_inner);
    let window = match &drag {
        Drag::Over { window, .. } | Drag::Drop { window, .. } => Some(*window),
        _ => None,
    };
    for (id, tx) in listeners.iter() {
        if window.is_none_or(|w| w == *id) {
            let _ = tx.unbounded_send(drag.clone());
        }
    }
}

pub struct Files {
    pub env: Env,
    pub prefs: Prefs,
    pub tabs: Vec<Tab>,
    pub active: usize,
    next_tab: u64,
    pub thumbs: Thumbs,
    thumb_tx: Option<UnboundedSender<thumbs::Made>>,
    pub rows: Vec<Row>,
    /// Where the file view and the side bar are in the window.
    pub view_at: Rectangle,
    pub side_at: Rectangle,
    pub sheets: Vec<Sheet>,
    pub jobs: Vec<Job>,
    pub next_job: u64,
    pub closing: bool,
    /// The path being typed.
    pub path_text: Option<String>,
    pub search_text: String,
    pub search_contents: bool,
    /// Tasks made where none can be returned; `update` sends them along.
    pub queued: Vec<Task<Msg>>,
    /// The thing being renamed and its new name.
    pub renaming: Option<(PathBuf, String)>,
    /// Waiting for a yes to be deleted for ever.
    pub doomed: Vec<PathBuf>,
    /// The tab being dragged along the title line.
    pub tab_drag: Option<usize>,
    /// What is dragged from this window.
    pub dragging: Vec<PathBuf>,
    /// Sees network folders come and go.
    pub shares: Option<nexus_fs::watch::Watcher>,
    /// The window's width, for where the tabs are.
    pub width: f32,
    /// The folder a drag is over, for drawing and for the drop.
    pub drop_on: Option<crate::dnd::Target>,
    pub drive: crate::sidebar::Drives,
}

impl Files {
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    /// The folder new things go into.
    pub fn folder(&self) -> Option<PathBuf> {
        match &self.tab().place {
            Place::Folder(p) => Some(p.clone()),
            _ => None,
        }
    }

    pub fn geometry(&self) -> Geometry {
        self.tab().geometry(self.prefs.zoom, self.view_at.width)
    }

    /// The height of the list itself, without the column headings.
    pub fn view_height(&self) -> f32 {
        let head = if self.tab().looks.mode == Mode::Details {
            crate::fileview::COLUMNS_HEIGHT
        } else {
            0.0
        };
        (self.view_at.height - head).max(1.0)
    }

    pub fn show_item(&mut self, i: usize) {
        let r = self.geometry().rect(i);
        let height = self.view_height();
        let t = self.tab_mut();
        if r.y < t.scroll {
            t.scroll = (r.y - 4.0).max(0.0);
        } else if r.y + r.height > t.scroll + height {
            t.scroll = r.y + r.height - height + 4.0;
        }
    }

    pub fn looks_changed(&mut self) {
        let hidden = self.prefs.hidden;
        let t = &mut self.tabs[self.active];
        t.arrange(hidden);
        if let Some(dir) = t.place.folder() {
            if t.looks == self.prefs.usual {
                self.prefs.views.remove(dir);
            } else {
                self.prefs.views.insert(dir.to_owned(), t.looks);
            }
            self.prefs.save();
        }
        if let Some(i) = self.tab().focus {
            self.show_item(i);
        }
    }

    pub fn add_tab(&mut self, place: Place, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.next_tab += 1;
        self.tabs.push(Tab::new(self.next_tab, place));
        self.active = self.tabs.len() - 1;
        self.path_text = None;
        self.renaming = None;
        self.search_text.clear();
        self.load(self.active, cx)
    }

    fn close_tab(&mut self, i: usize, cx: &mut Cx<Msg>) {
        if i >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            cx.close();
            // Through the framework's own question when work runs.
            if !self.jobs.is_empty() {
                self.ask_close();
            }
            return;
        }
        let tab = self.tabs.remove(i);
        tab.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        shared().closed.push(tab.place);
        if self.active > i || self.active >= self.tabs.len() {
            self.active -= 1;
        }
        self.renaming = None;
        self.search_text = match &self.tab().place {
            Place::Search { query, .. } => query.clone(),
            _ => String::new(),
        };
    }

    /// Go somewhere, remembering where from.
    pub fn go(&mut self, place: Place, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.path_text = None;
        self.renaming = None;
        let t = self.tab_mut();
        if t.place == place {
            return self.load(self.active, cx);
        }
        let old = std::mem::replace(&mut t.place, place);
        t.back.push(old);
        t.forward.clear();
        self.search_text.clear();
        self.fresh(cx)
    }

    fn fresh(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let t = self.tab_mut();
        t.all.clear();
        t.view.clear();
        t.groups.clear();
        t.selected.clear();
        t.focus = None;
        t.scroll = 0.0;
        self.load(self.active, cx)
    }

    fn history(&mut self, forward: bool, cx: &mut Cx<Msg>) -> Task<Msg> {
        let t = self.tab_mut();
        let from = if forward { &mut t.forward } else { &mut t.back };
        let Some(place) = from.pop() else {
            return Task::none();
        };
        // The folder we come from stays selected.
        let came: Option<PathBuf> = t.place.folder().map(Path::to_owned);
        let old = std::mem::replace(&mut t.place, place);
        if forward {
            t.back.push(old);
        } else {
            t.forward.push(old);
        }
        if let (Some(came), Some(now)) = (came, t.place.folder())
            && came.parent() == Some(now)
            && let Some(name) = came.file_name()
        {
            t.wanted.insert(name.to_owned());
        }
        self.path_text = None;
        self.renaming = None;
        self.search_text = match &self.tab().place {
            Place::Search { query, .. } => query.clone(),
            _ => String::new(),
        };
        self.fresh(cx)
    }

    fn up(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(dir) = self.folder() else {
            let home = self.env.home.clone();
            return self.go(Place::Folder(home), cx);
        };
        let Some(parent) = dir.parent().map(Path::to_owned) else {
            return self.go(Place::Computer, cx);
        };
        if let Some(name) = dir.file_name() {
            self.tab_mut().wanted.insert(name.to_owned());
        }
        self.go(Place::Folder(parent), cx)
    }

    /// Ask for the thumbnails of what is on screen.
    pub fn want_thumbs(&mut self) {
        let Some(tx) = self.thumb_tx.clone() else {
            return;
        };
        let geo = self.geometry();
        let height = self.view_height();
        let t = &self.tabs[self.active];
        let mode = t.looks.mode;
        if matches!(mode, Mode::List) {
            return;
        }
        for i in geo.within(t.scroll, t.scroll + height).take(150) {
            if let Some(item) = t.item(i)
                && !item.entry.is_dir()
                && thumbs::can(&item.entry.name.to_string_lossy())
                && !gvfs(&item.path)
            {
                self.thumbs.want(&item.path, item.entry.mtime, &tx);
            }
        }
    }

    fn view_event(&mut self, event: ViewEvent, cx: &mut Cx<Msg>) -> Task<Msg> {
        match event {
            ViewEvent::Bounds(b) => {
                self.view_at = b;
                self.want_thumbs();
            }
            ViewEvent::Scroll(to) => {
                self.tab_mut().scroll = to;
                self.want_thumbs();
            }
            ViewEvent::Zoom(step) => {
                let at = Mode::ALL
                    .iter()
                    .position(|&m| m == self.tab().looks.mode)
                    .unwrap_or(0) as i32;
                // Large icons first in the list: up means bigger.
                let order = [4, 3, 5, 2, 1, 0];
                let now = order.iter().position(|&m| m == at).unwrap_or(0) as i32;
                let next = order[(now + step).clamp(0, 5) as usize] as usize;
                return self.handle(Msg::SetMode(Mode::ALL[next]), cx);
            }
            ViewEvent::Press { item, ctrl, shift } => {
                let rename = self.rename_done(cx);
                self.path_text = None;
                let t = self.tab_mut();
                match item {
                    Some(i) => t.choose(i, ctrl, shift),
                    None if !ctrl && !shift => t.clear(),
                    None => {}
                }
                return rename;
            }
            ViewEvent::Only(i) => self.tab_mut().select_only(i),
            ViewEvent::Activate(i) => {
                self.tab_mut().select_only(i);
                return self.open_selected(cx);
            }
            ViewEvent::Middle(i) => {
                if let Some(item) = self.tab().item(i)
                    && item.entry.is_dir()
                {
                    let place = Place::Folder(item.path.clone());
                    let back = self.active;
                    let task = self.add_tab(place, cx);
                    self.active = back;
                    return task;
                }
            }
            ViewEvent::Context(item) => {
                let t = self.tab_mut();
                match item {
                    Some(i) if !t.selected.contains(&i) => t.select_only(i),
                    Some(_) => {}
                    None => t.clear(),
                }
                self.context_menu(item.is_some(), cx);
            }
            ViewEvent::Band(chosen) => {
                let t = self.tab_mut();
                t.focus = chosen.last().copied().or(t.focus);
                t.anchor = chosen.first().copied().unwrap_or(t.anchor);
                t.selected = chosen.into_iter().collect();
            }
            ViewEvent::DragOut => self.drag_out(),
            ViewEvent::SortBy(sort) => return self.handle(Msg::SortBy(sort), cx),
            ViewEvent::ColumnWidth(i, w) => {
                if let Some(c) = self.prefs.columns.get_mut(i) {
                    c.1 = w;
                }
            }
            ViewEvent::ColumnMenu => self.column_menu(cx),
        }
        Task::none()
    }

    fn crumbs_debug(&self) -> Value {
        match &self.tab().place {
            Place::Folder(p) => json!(p.to_string_lossy()),
            Place::Trash => json!("trash"),
            Place::Recent => json!("recent"),
            Place::Computer => json!("disks"),
            Place::Search { query, .. } => json!(format!("search:{query}")),
        }
    }
}

/// What the desktop can show as a wallpaper.
pub fn can_be_wallpaper(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["png", "jpg", "jpeg"].iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// On every screen, as Settings does it.
fn set_wallpaper(path: &Path) -> Result<(), String> {
    let mut all = nexus_config::load().settings;
    all.wallpaper.picture = path.to_string_lossy().into_owned();
    all.wallpaper.outputs.clear();
    nexus_config::save(&all).map_err(|e| e.to_string())
}

/// On a network or phone mount: not to be read without being asked.
pub fn gvfs(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == "gvfs")
}

/// The argument `--select` or a folder, as the first tab.
fn start_place(args: &[String], home: &Path) -> (Vec<Place>, Vec<std::ffi::OsString>, bool) {
    let mut places = Vec::new();
    let mut select = Vec::new();
    let mut properties = false;
    let mut selecting = false;
    for a in args {
        match a.as_str() {
            "--select" => selecting = true,
            "--properties" => (selecting, properties) = (true, true),
            "trash:///" | "trash:" => places.push(Place::Trash),
            "recent:///" => places.push(Place::Recent),
            // The Disks page, for the notice of a failing disk.
            "--disks" => places.push(Place::Computer),
            a if a.starts_with('-') => {}
            a => {
                let path = crate::uri::path(a.as_bytes()).unwrap_or_else(|| PathBuf::from(a));
                let path = if path.is_absolute() {
                    path
                } else {
                    std::env::current_dir().unwrap_or_default().join(path)
                };
                if selecting || (path.exists() && !path.is_dir()) {
                    if let (Some(dir), Some(name)) = (path.parent(), path.file_name()) {
                        let place = Place::Folder(dir.to_owned());
                        if !places.contains(&place) {
                            places.push(place);
                        }
                        select.push(name.to_owned());
                    }
                } else {
                    places.push(Place::Folder(path));
                }
            }
        }
    }
    if places.is_empty() {
        places.push(Place::Folder(home.to_owned()));
    }
    (places, select, properties)
}

impl App for Files {
    type Message = Msg;

    fn new(args: &[String], _cx: &mut Cx<Msg>) -> Self {
        let env = Env::from_system();
        let prefs = Prefs::load();
        let (places, select, properties) = start_place(args, &env.home);
        let mut tabs: Vec<Tab> = places
            .into_iter()
            .enumerate()
            .map(|(i, p)| Tab::new(i as u64 + 1, p))
            .collect();
        tabs[0].wanted = select.into_iter().collect();
        let next_tab = tabs.len() as u64;
        let mut files = Files {
            env,
            prefs,
            tabs,
            active: 0,
            next_tab,
            thumbs: Thumbs::default(),
            thumb_tx: None,
            rows: Vec::new(),
            view_at: Rectangle::with_size(iced::Size::new(700.0, 500.0)),
            side_at: Rectangle::default(),
            sheets: Vec::new(),
            jobs: Vec::new(),
            next_job: 0,
            closing: false,
            path_text: None,
            search_text: String::new(),
            search_contents: false,
            queued: Vec::new(),
            renaming: None,
            doomed: Vec::new(),
            tab_drag: None,
            dragging: Vec::new(),
            drop_on: None,
            shares: None,
            width: 960.0,
            drive: crate::sidebar::Drives::default(),
        };
        files.rows = crate::sidebar::rows(&files.env, &files.prefs, &files.drive);
        if properties {
            files.sheets.push(Sheet::PropertiesWanted);
        }
        files
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let mut tasks: Vec<Task<Msg>> = (0..self.tabs.len()).map(|i| self.load(i, cx)).collect();
        let (tx, rx) = unbounded();
        self.thumb_tx = Some(tx);
        tasks.push(Task::run(rx, Msg::Thumb));
        let (tx, rx) = unbounded();
        tasks.push(Task::run(rx, Msg::Drag));
        tasks.push(
            iced::window::run(cx.window, move |w| {
                let exchange = EXCHANGE.get_or_init(|| Exchange::new(w, route));
                let key = exchange.as_ref().and_then(|e| e.register(w));
                if let Some(key) = key {
                    LISTENERS
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((key, tx));
                }
                key
            })
            .map(Msg::Surface),
        );
        tasks.push(self.watch_drives());
        Task::batch(tasks)
    }

    fn title(&self) -> Option<String> {
        Some(self.tab().place.title(&self.env.home))
    }

    fn page(&self) -> String {
        use crate::tab::Place;
        // Typing in the search does not make a new page each letter.
        let place = match &self.tab().place {
            Place::Search { base, .. } => format!("search {}", base.display()),
            other => format!("{other:?}"),
        };
        format!("{} {place}", self.active)
    }

    fn title_content<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<Element<'a, Msg>> {
        Some(crate::bars::tabs(self, cx))
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(Element<'a, Msg>, Msg)> {
        let sheet = self.sheets.first()?;
        crate::sheets::view(self, sheet, cx)
    }

    fn claims(&self, press: &KeyPress) -> bool {
        use iced::keyboard::{Key, key::Named};
        let close_tab = press.modifiers.control()
            && matches!(&press.key, Key::Character(c) if c.as_str() == "w")
            && self.tabs.len() > 1;
        let context = press.modifiers.shift() && press.key == Key::Named(Named::F10);
        // A sheet or a running job: nothing closes under the person's hands.
        close_tab || context || !self.sheets.is_empty()
    }

    fn may_close(&self) -> Option<Msg> {
        (!self.jobs.is_empty()).then_some(Msg::Sheet(Box::new(Sheet::StillWorking)))
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    #[allow(clippy::too_many_lines)]
    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        let task = self.handle(message, cx);
        if self.queued.is_empty() {
            return task;
        }
        let mut all = std::mem::take(&mut self.queued);
        all.push(task);
        Task::batch(all)
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        crate::bars::window(self, cx)
    }

    fn debug(&self) -> Value {
        self.state()
    }
}

impl Files {
    #[allow(clippy::too_many_lines)]
    pub fn handle(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Go(place) => return self.go(place, cx),
            Msg::Back => return self.history(false, cx),
            Msg::Forward => return self.history(true, cx),
            Msg::Up => return self.up(cx),
            Msg::Reload => {
                self.rows = crate::sidebar::rows(&self.env, &self.prefs, &self.drive);
                return self.load(self.active, cx);
            }
            Msg::NewTab(place) => {
                let home = self.env.home.clone();
                return self.add_tab(place.unwrap_or(Place::Folder(home)), cx);
            }
            Msg::SelectTab(i) if i < self.tabs.len() => {
                self.active = i;
                self.renaming = None;
                self.path_text = None;
                self.search_text = match &self.tab().place {
                    Place::Search { query, .. } => query.clone(),
                    _ => String::new(),
                };
                self.want_thumbs();
            }
            Msg::SelectTab(_) => {}
            Msg::CloseTab(i) => self.close_tab(i, cx),
            Msg::CloseOthers(i) => {
                if i < self.tabs.len() {
                    let kept = self.tabs.swap_remove(i);
                    for t in self.tabs.drain(..) {
                        shared().closed.push(t.place);
                    }
                    self.tabs.push(kept);
                    self.active = 0;
                }
            }
            Msg::ReopenTab => {
                let place = shared().closed.pop();
                if let Some(place) = place {
                    return self.add_tab(place, cx);
                }
            }
            Msg::TabMenu(i) => self.tab_menu(i, cx),
            Msg::TabToWindow(i) => {
                if let Some(dir) = self.tabs.get(i).and_then(|t| t.place.folder()) {
                    cx.new_window(vec![dir.display().to_string()]);
                    if self.tabs.len() > 1 {
                        self.close_tab(i, cx);
                        shared().closed.pop();
                    }
                }
            }
            Msg::TabPress(i) => {
                self.tab_drag = Some(i);
                return self.handle(Msg::SelectTab(i), cx);
            }
            Msg::TabEnter(i) => {
                if let Some(from) = self.tab_drag
                    && from != i
                    && i < self.tabs.len()
                {
                    let t = self.tabs.remove(from);
                    self.tabs.insert(i, t);
                    self.active = i;
                    self.tab_drag = Some(i);
                }
            }
            Msg::TabRelease => self.tab_drag = None,
            Msg::Loaded(tab, generation, loaded) => self.loaded(tab, generation, loaded, cx),
            Msg::Thumb(made) => self.thumbs.put(made),
            Msg::View(event) => return self.view_event(event, cx),
            Msg::Side(event) => return self.side_event(event, cx),
            Msg::DrivesChanged => return self.read_drives(),
            Msg::Drives(drives) => {
                self.drive = drives;
                self.rows = crate::sidebar::rows(&self.env, &self.prefs, &self.drive);
            }
            Msg::WantPassword(address) => {
                self.ask_server_password(address);
                return operation::focus(INPUT_ID);
            }
            Msg::SetMode(mode) => {
                self.tab_mut().looks.mode = mode;
                self.tab_mut().scroll = 0.0;
                self.looks_changed();
                self.want_thumbs();
            }
            Msg::Usual { every } => {
                self.prefs.usual = self.tab().looks;
                if every {
                    self.prefs.views.clear();
                }
                self.looks_changed();
                cx.toast("Folders open in this view from now on");
            }
            Msg::Zoom(z) => {
                self.prefs.zoom = z.clamp(0.7, 1.8);
                self.want_thumbs();
            }
            Msg::ZoomDone => self.prefs.save(),
            Msg::ToggleHidden => {
                self.prefs.hidden = !self.prefs.hidden;
                self.prefs.save();
                let hidden = self.prefs.hidden;
                for t in &mut self.tabs {
                    t.arrange(hidden);
                }
            }
            Msg::ToggleDetails => {
                self.prefs.details = !self.prefs.details;
                self.prefs.save();
            }
            Msg::SortBy(sort) => {
                let looks = &mut self.tab_mut().looks;
                if looks.sort == sort {
                    looks.descending = !looks.descending;
                } else {
                    looks.sort = sort;
                    // Newest and largest first is what is meant.
                    looks.descending = matches!(sort, Sort::Modified | Sort::Size);
                }
                self.looks_changed();
            }
            Msg::Descending(d) => {
                self.tab_mut().looks.descending = d;
                self.looks_changed();
            }
            Msg::Group(g) => {
                self.tab_mut().looks.group = g;
                self.tab_mut().scroll = 0.0;
                self.looks_changed();
            }
            Msg::ToggleColumn(c) => {
                if let Some(i) = self.prefs.columns.iter().position(|x| x.0 == c) {
                    if i > 0 {
                        self.prefs.columns.remove(i);
                    }
                } else {
                    let w = if c == Column::Rights { 70.0 } else { 200.0 };
                    self.prefs.columns.push((c, w));
                }
                self.prefs.save();
            }
            Msg::EditPath => {
                let text = self
                    .folder()
                    .map_or_else(|| "/".into(), |p| p.to_string_lossy().into_owned());
                self.path_text = Some(text);
                return Task::batch([operation::focus(PATH_ID), operation::select_all(PATH_ID)]);
            }
            Msg::PathTyped(text) => self.path_text = Some(text),
            Msg::PathGo => return self.path_go(cx),
            Msg::Search(text) => return self.search(text, false, cx),
            Msg::SearchContents => {
                let text = self.search_text.clone();
                return self.search(text, true, cx);
            }
            Msg::NewMenu => self.new_menu(cx),
            Msg::SortMenu => self.sort_menu(cx),
            Msg::ViewMenu => self.view_menu(cx),
            Msg::MoreMenu => self.more_menu(cx),
            Msg::Open => return self.open_selected(cx),
            Msg::OpenWith => self.open_with(cx),
            Msg::Wallpaper(path) => cx.toast(match set_wallpaper(&path) {
                Ok(()) => "Set as wallpaper".to_owned(),
                Err(e) => format!("Could not save: {e}"),
            }),
            Msg::OpenNewTab => {
                let dirs: Vec<PathBuf> = self
                    .tab()
                    .chosen()
                    .filter(|i| i.entry.is_dir())
                    .map(|i| i.path.clone())
                    .collect();
                let tasks: Vec<_> = dirs
                    .into_iter()
                    .map(|d| self.add_tab(Place::Folder(d), cx))
                    .collect();
                return Task::batch(tasks);
            }
            Msg::OpenNewWindow => {
                let dir = self
                    .tab()
                    .chosen()
                    .find(|i| i.entry.is_dir())
                    .map(|i| i.path.clone())
                    .or_else(|| self.folder());
                if let Some(dir) = dir {
                    cx.new_window(vec![dir.display().to_string()]);
                }
            }
            Msg::OpenTerminal => self.open_terminal(cx),
            Msg::CopyPath => return self.copy_path(cx),
            Msg::Cut => self.put_on_clipboard(true, cx),
            Msg::Copy => self.put_on_clipboard(false, cx),
            Msg::Paste => return self.paste(),
            Msg::Pasted(cut, paths, dest) => return self.pasted(cut, paths, dest),
            Msg::PasteLink => return self.paste_link(),
            Msg::Delete => return self.delete(false, cx),
            Msg::DeleteForGood => return self.delete(true, cx),
            Msg::DeleteNow => return self.delete_now(),
            Msg::EmptyNow => {
                return self.run_op(nexus_fs::Op::EmptyTrash, crate::actions::Kind::New);
            }
            Msg::Edit(path) => {
                let all = crate::open::programs();
                match crate::open::for_mime(&self.env.home, &all, "text/plain").first() {
                    Some(p) => self.open_using(&p.clone(), &path, cx),
                    None => cx.toast("No editor is installed"),
                }
            }
            Msg::Run(path) => self.run_program(&path, cx),
            Msg::Rename => return self.rename(),
            Msg::RenameTyped(text) => {
                if let Some(r) = &mut self.renaming {
                    r.1 = text;
                }
            }
            Msg::RenameDone => return self.rename_done(cx),
            Msg::NewFolder => return self.new_named(None, true),
            Msg::NewFile(template) => return self.new_named(template, false),
            Msg::MakeLink => return self.make_link(),
            Msg::Compress(format) => self.compress(format),
            Msg::CompressDialog => self.compress_dialog(cx),
            Msg::Extract => return self.extract(),
            Msg::ExtractTo => self.extract_to(cx),
            Msg::Restore => return self.restore(),
            Msg::EmptyTrash => self.ask_empty_trash(),
            Msg::Undo => return self.undo(false, cx),
            Msg::Redo => return self.undo(true, cx),
            Msg::SelectAll => {
                let t = self.tab_mut();
                t.selected = (0..t.len()).collect();
            }
            Msg::Invert => {
                let t = self.tab_mut();
                t.selected = (0..t.len()).filter(|i| !t.selected.contains(i)).collect();
            }
            Msg::FilterMenu => self.filter_menu(cx),
            Msg::Previewed(path, content) => self.previewed(&path, content),
            Msg::Prop(m) => return self.prop(m, cx),
            Msg::Hashed(hash) => {
                if let Some(Sheet::Properties(p)) = self.sheets.first_mut() {
                    p.hash = Some(hash);
                }
            }
            Msg::Checksum => return self.checksum(),
            Msg::Chmod(mode) => self.chmod(mode),
            Msg::Properties => return self.properties(),
            Msg::Preview => return self.preview(cx),
            Msg::Cast(path) => crate::cast::offer(path),
            Msg::Pin(path) => {
                if !self.prefs.pins.contains(&path) {
                    self.prefs.pins.push(path);
                    self.prefs.save();
                    self.rows = crate::sidebar::rows(&self.env, &self.prefs, &self.drive);
                }
            }
            Msg::Unpin(path) => {
                self.prefs.pins.retain(|p| *p != path);
                self.prefs.save();
                self.rows = crate::sidebar::rows(&self.env, &self.prefs, &self.drive);
            }
            Msg::PinMove(path, by) => {
                if let Some(i) = self.prefs.pins.iter().position(|p| *p == path) {
                    let to = (i as i32 + by).clamp(0, self.prefs.pins.len() as i32 - 1);
                    let p = self.prefs.pins.remove(i);
                    self.prefs.pins.insert(to as usize, p);
                    self.prefs.save();
                    self.rows = crate::sidebar::rows(&self.env, &self.prefs, &self.drive);
                }
            }
            Msg::Job(id, event) => return self.job_event(id, &event, cx),
            Msg::Answer(id, answer) => self.answer(id, answer),
            Msg::ClashAnswer(id, choice) => self.clash_answer(id, choice),
            Msg::Pause(id) => {
                if let Some(j) = self.jobs.iter().find(|j| j.id == id) {
                    j.ctl.pause(!j.ctl.paused());
                }
            }
            Msg::Cancel(id) => {
                if let Some(j) = self.jobs.iter().find(|j| j.id == id) {
                    j.ctl.cancel();
                }
                self.sheets.retain(|s| s.job() != Some(id));
            }
            Msg::CancelAll => {
                self.closing = true;
                for j in &self.jobs {
                    j.ctl.cancel();
                }
                self.sheets.clear();
                if self.jobs.is_empty() {
                    cx.close();
                }
            }
            Msg::SheetTyped(field, text) => self.sheet_typed(field, text),
            Msg::SheetOk => return self.sheet_ok(cx),
            Msg::SheetToggle => self.sheet_toggle(),
            Msg::SheetPick(i) => self.sheet_pick(i),
            Msg::SheetClose => return self.sheet_close(cx),
            Msg::Then(msg) => {
                if !self.sheets.is_empty() {
                    self.sheets.remove(0);
                }
                return self.handle(*msg, cx);
            }
            Msg::Sheet(sheet) => self.sheets.push(*sheet),
            Msg::Toast(words) => cx.toast(words),
            Msg::Surface(_) => {}
            Msg::Drag(drag) => return self.dragged(drag, cx),
            Msg::Mount(id) => return self.mount(id),
            Msg::Eject(id) => return self.eject(id),
            Msg::ConnectServer => return self.connect_server(),
            Msg::Key(press) => return self.typed(&press, cx),
            Msg::Nothing => {}
        }
        Task::none()
    }

    fn state(&self) -> Value {
        let t = self.tab();
        let geo = self.geometry();
        let names: Vec<String> = (0..t.len().min(100))
            .filter_map(|i| t.item(i).map(crate::tab::Item::shown))
            .collect();
        // The middle of each thing on screen, in the window.
        let points: Vec<Value> = geo
            .within(t.scroll, t.scroll + self.view_height())
            .take(100)
            .map(|i| {
                let r = geo.rect(i);
                let top = self.view_at.y + self.view_at.height - self.view_height();
                let x = if geo.columns == 1 {
                    30.0
                } else {
                    r.width / 2.0
                };
                json!([
                    t.item(i).map(crate::tab::Item::shown),
                    (self.view_at.x + r.x + x).round(),
                    (top + r.y - t.scroll + r.height / 2.0).round(),
                ])
            })
            .collect();
        let pictured: Vec<String> = (0..t.len())
            .filter_map(|i| t.item(i))
            .filter(|i| self.thumbs.get(&i.path, i.entry.mtime).is_some())
            .map(crate::tab::Item::shown)
            .collect();
        let side: Vec<Value> = crate::sidebar::points(&self.rows, self.side_at);
        json!({
            "place": self.crumbs_debug(),
            "tabs": self.tabs.iter().map(|t| t.place.title(&self.env.home)).collect::<Vec<_>>(),
            "active": self.active,
            "count": t.len(),
            "names": names,
            "selected": t.chosen().take(100).map(crate::tab::Item::shown).collect::<Vec<_>>(),
            "n_selected": t.selected.len(),
            "mode": t.looks.mode.name(),
            "scroll": t.scroll,
            "loading": t.loading,
            "error": t.error,
            "hidden": self.prefs.hidden,
            "search": self.search_text,
            "details": self.prefs.details,
            "points": points,
            "pictured": pictured,
            "side": side,
            "health": crate::computer::health_lines(&self.rows),
            "view": [self.view_at.x, self.view_at.y, self.view_at.width, self.view_at.height],
            "sheet": self.sheets.first().map(Sheet::debug),
            "jobs": self.jobs.len(),
            "renaming": self.renaming.as_ref().map(|r| r.1.clone()),
            "path_text": self.path_text,
        })
    }
}
