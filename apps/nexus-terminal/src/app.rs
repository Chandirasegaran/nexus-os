//! The one process behind every window.

use crate::{
    chrome,
    cli::Request,
    config::{self, Config, NewTabAt, OnExit, ThemeChoice},
    containers::{self, Container},
    keys::{self, MouseKind},
    layout::{Node, PaneId, Tab, TabId, Tabs},
    links, palette,
    pane::{Draw, Glide, Pane},
    paste,
    procs::{Kind, Running},
    pty,
    render::{Metric, Raster},
    session::{self, Note, Session, lock},
    shortcuts::{Action, Bindings, DIGIT_TABS},
    store::{self, Saved, SavedPane, SavedTab, SavedWindow},
    system::{self, Bus, Monitor},
    view::{Act, PAD_X, PAD_Y},
};
use alacritty_terminal::{
    index::Point,
    selection::SelectionType,
    term::{Config as TermConfig, Osc52, TermMode},
};
use iced::{
    Element, Size, Subscription, Task, clipboard, event,
    futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded},
    keyboard::{self, Key, Modifiers, key::Named},
    mouse, window,
};
use nexus_exchange::{Drag, Exchange};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub const STRIP: f32 = 40.0;
pub const APP_ID: &str = "org.nexusos.Terminal";

#[derive(Debug, Clone)]
pub enum Msg {
    Note(u64, Note),
    Key {
        window: window::Id,
        key: Key,
        modified: Key,
        text: Option<String>,
        modifiers: Modifiers,
        repeat: bool,
        captured: bool,
    },
    Modifiers(window::Id, Modifiers),
    Pane(PaneId, Act),
    Commit(PaneId, String),
    Do(window::Id, Action),
    Tab(window::Id, TabEvent),
    Ui(window::Id, UiEvent),
    Pasted(PaneId, Option<String>),
    Opened(window::Id),
    CloseRequested(window::Id),
    Gone(window::Id),
    Resized(window::Id, Size),
    Scale(window::Id, f32),
    Focus(window::Id, bool),
    FileDropped(window::Id, PathBuf),
    /// The name [`EXCHANGE`] knows a window by.
    Surface(window::Id, Option<u64>),
    Drag(Drag),
    Ipc(Request),
    Debug(String, mpsc::Sender<String>),
    Config,
    Containers(window::Id, Vec<Container>),
    Animate,
    Blink,
    Later(Later),
}

#[derive(Debug, Clone, Copy)]
pub enum Later {
    Toast(window::Id, u64),
    Flash(PaneId),
}

#[derive(Debug, Clone, Copy)]
pub enum TabEvent {
    Select(TabId),
    Close(TabId),
    Menu(TabId),
    New,
    Drag,
    Maximize,
    Minimize,
    CloseWindow,
    Resize(window::Direction),
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    Dismiss,
    Confirm,
    /// Text typed in the rename box or the search box.
    Input(String),
    Submit,
    Act(Action),
    TabAct(TabId, Action),
    OpenProfile(String),
    OpenContainer(Container),
    Palette(String),
    Theme(ThemeChoice),
    ToggleCase,
    ToggleWord,
    ToggleRegex,
    FindNext,
    FindPrevious,
    CopyLink(String),
    OpenLink(String),
    Page(chrome::Page),
    /// A changed copy of the settings from the preferences page.
    Set(Box<Config>),
    Capture(Option<Action>),
    Pick(usize),
    Block,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CloseWhat {
    Pane(PaneId),
    Tab(TabId),
    Others(TabId),
    Window,
}

pub enum Overlay {
    Menu,
    Context {
        at: iced::Point,
        pane: PaneId,
        link: Option<String>,
    },
    TabMenu(TabId),
    Rename(TabId, String),
    Confirm {
        what: CloseWhat,
        names: Vec<String>,
    },
    Paste {
        pane: PaneId,
        text: String,
        warning: paste::Warning,
    },
    Overview(usize),
    Prefs {
        page: chrome::Page,
        capture: Option<Action>,
    },
    Shortcuts,
    Details(Vec<(String, String)>),
    Containers(Option<Vec<Container>>),
}

pub struct Win {
    pub id: window::Id,
    pub tabs: Tabs,
    pub size: Size,
    pub scale: f32,
    pub zoom: i32,
    pub fullscreen: bool,
    pub focused: bool,
    pub modifiers: Modifiers,
    pub overlay: Option<Overlay>,
    pub search: bool,
    pub toast: Option<(String, u64)>,
    pub attention: Vec<TabId>,
    pointer: iced::Point,
    surface: Option<u64>,
}

struct Closed {
    window: window::Id,
    index: usize,
    tab: SavedTab,
}

/// Timing, for the debug socket.
#[derive(Default)]
pub struct Stats {
    /// Microseconds from a key to the drawing of the frame that answers it.
    pub latency: Vec<u64>,
    key_at: Option<Instant>,
    armed: Option<Instant>,
    /// Microseconds between frames since the counters were cleared.
    pub gaps: Vec<u64>,
    last_frame: Option<Instant>,
}

pub static DRAWS: AtomicU64 = AtomicU64::new(0);
pub static STATS: Mutex<Stats> = Mutex::new(Stats {
    latency: Vec::new(),
    key_at: None,
    armed: None,
    gaps: Vec::new(),
    last_frame: None,
});

/// The widget calls this each time it draws.
pub fn frame_drawn() {
    DRAWS.fetch_add(1, Ordering::Relaxed);
    let mut s = session::lock(&STATS);
    let now = Instant::now();
    if let Some(at) = s.armed.take()
        && s.latency.len() < 10_000
    {
        s.latency.push(at.elapsed().as_micros() as u64);
    }
    if let Some(last) = s.last_frame.replace(now)
        && s.gaps.len() < 100_000
    {
        s.gaps.push(now.duration_since(last).as_micros() as u64);
    }
}

pub fn clear_stats() {
    let mut s = session::lock(&STATS);
    s.latency.clear();
    s.gaps.clear();
    s.last_frame = None;
}

pub struct App {
    pub config: Config,
    pub config_error: Option<String>,
    pub appearance: nexus_config::Appearance,
    pub windows: BTreeMap<window::Id, Win>,
    pub panes: HashMap<PaneId, Pane>,
    pub bindings: Bindings,
    raster: Raster,
    next_id: u64,
    closed: Vec<Closed>,
    notes: mpsc::Sender<(u64, Note)>,
    monitor: Monitor,
    bus: mpsc::Sender<Bus>,
    blink_on: bool,
    last_focused: Option<window::Id>,
    toasts: u64,
    quitting: bool,
    zoomed: Instant,
}

/// Everything from other threads arrives on this one stream.
static INBOX: Mutex<Option<UnboundedReceiver<Msg>>> = Mutex::new(None);
static SENDER: Mutex<Option<UnboundedSender<Msg>>> = Mutex::new(None);
static BOOT: Mutex<Option<Request>> = Mutex::new(None);

/// Drag and drop on the windows' own connection: winit has none on Wayland.
static EXCHANGE: OnceLock<Option<Arc<Exchange>>> = OnceLock::new();

pub fn send(msg: Msg) {
    if let Some(s) = session::lock(&SENDER).as_ref() {
        let _ = s.unbounded_send(msg);
    }
}

fn later(after: Duration, what: Later) {
    std::thread::spawn(move || {
        std::thread::sleep(after);
        send(Msg::Later(what));
    });
}

/// Terminals report output here; at most one redraw per 8 ms is passed on, the
/// first at once so that a key press is shown without delay.
fn pacer() -> mpsc::Sender<(u64, Note)> {
    let (tx, rx) = mpsc::channel::<(u64, Note)>();
    std::thread::spawn(move || {
        const GAP: Duration = Duration::from_millis(8);
        let mut last = Instant::now() - GAP;
        for (id, note) in rx {
            if matches!(note, Note::Output) {
                let since = last.elapsed();
                if since < GAP {
                    std::thread::sleep(GAP - since);
                }
                last = Instant::now();
            }
            send(Msg::Note(id, note));
        }
    });
    tx
}

/// Start the threads that feed the app. Call once, before `run`.
pub fn prepare(request: Request, listener: Option<std::os::unix::net::UnixListener>) {
    let (tx, rx) = unbounded();
    *session::lock(&SENDER) = Some(tx);
    *session::lock(&INBOX) = Some(rx);
    *session::lock(&BOOT) = Some(request);
    if let Some(l) = listener {
        crate::ipc::serve(l, |r| send(Msg::Ipc(r)));
    }
    system::watch_config(|| send(Msg::Config));
    if let Some(path) = std::env::var_os("NEXUS_TERMINAL_DEBUG") {
        crate::debug::serve(path.into());
    }
}

fn inbox() -> impl iced::futures::Stream<Item = Msg> {
    session::lock(&INBOX)
        .take()
        .unwrap_or_else(|| unbounded().1)
}

fn events(event: iced::Event, status: event::Status, window: window::Id) -> Option<Msg> {
    let captured = status == event::Status::Captured;
    match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modified_key,
            text,
            modifiers,
            repeat,
            ..
        }) => Some(Msg::Key {
            window,
            key,
            modified: modified_key,
            text: text.map(|t| t.to_string()),
            modifiers,
            repeat,
            captured,
        }),
        iced::Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
            Some(Msg::Modifiers(window, m))
        }
        iced::Event::Window(e) => match e {
            window::Event::Resized(size) => Some(Msg::Resized(window, size)),
            window::Event::Rescaled(s) => Some(Msg::Scale(window, s)),
            window::Event::Focused => Some(Msg::Focus(window, true)),
            window::Event::Unfocused => Some(Msg::Focus(window, false)),
            window::Event::FileDropped(p) => Some(Msg::FileDropped(window, p)),
            _ => None,
        },
        _ => None,
    }
}

/// Characters that end a word, given those the user counts as part of one.
pub fn word_breaks(word_chars: &str) -> String {
    let mut out = String::from(" \t│");
    out.extend(('!'..='~').filter(|c| c.is_ascii_punctuation() && !word_chars.contains(*c)));
    out
}

impl App {
    pub fn boot() -> (Self, Task<Msg>) {
        let (config, config_error) = config::load();
        crate::render::load_fonts();
        let notes = pacer();
        let monitor = Monitor::default();
        {
            let notes = notes.clone();
            monitor.run(move |id, r| {
                let _ = notes.send((id, Note::Running(r)));
            });
        }
        let mut app = Self {
            bindings: Bindings::new(&config.keys),
            config,
            config_error,
            appearance: nexus_config::load().settings.appearance,
            windows: BTreeMap::new(),
            panes: HashMap::new(),
            raster: Raster::default(),
            next_id: 1,
            closed: Vec::new(),
            notes,
            monitor,
            bus: system::bus(),
            blink_on: true,
            last_focused: None,
            toasts: 0,
            quitting: false,
            zoomed: Instant::now(),
        };
        app.apply_font();
        let request = session::lock(&BOOT).take().unwrap_or_default();
        let task = app.start(request);
        (app, task)
    }

    fn start(&mut self, request: Request) -> Task<Msg> {
        let saved = if self.config.general.restore_session && request.command.is_empty() {
            store::load()
        } else {
            Saved::default()
        };
        if saved.windows.iter().all(|w| w.tabs.is_empty()) {
            return self.open_window(&request);
        }
        let mut tasks = Vec::new();
        for w in saved.windows.into_iter().filter(|w| !w.tabs.is_empty()) {
            let size =
                (self.config.general.restore_window_size && w.width >= 200.0 && w.height >= 120.0)
                    .then(|| Size::new(w.width, w.height));
            let (id, task) = self.create_window(size, &request);
            tasks.push(task);
            for t in &w.tabs {
                let tab = self.spawn_saved(t);
                if let Some(win) = self.windows.get_mut(&id) {
                    win.tabs.add(tab, false);
                }
            }
            if let Some(win) = self.windows.get_mut(&id) {
                win.tabs.select(w.active);
            }
        }
        Task::batch(tasks)
    }

    fn open_window(&mut self, request: &Request) -> Task<Msg> {
        let (id, task) = self.create_window(None, request);
        self.new_tab(id, request);
        if request.preferences
            && let Some(win) = self.windows.get_mut(&id)
        {
            win.overlay = Some(Overlay::Prefs {
                page: chrome::Page::General,
                capture: None,
            });
        }
        task
    }

    fn create_window(&mut self, size: Option<Size>, request: &Request) -> (window::Id, Task<Msg>) {
        let size = size.unwrap_or_else(|| {
            let m = self.metric(1.0, 0);
            let g = &self.config.general;
            Size::new(
                f32::from(g.columns) * m.cw as f32 + 2.0 * self.padding().0,
                f32::from(g.rows) * m.ch as f32 + 2.0 * self.padding().1 + STRIP,
            )
        });
        let (id, task) = window::open(window::Settings {
            size,
            min_size: Some(Size::new(260.0, 140.0)),
            decorations: false,
            transparent: self.config.see_through(),
            maximized: request.maximize,
            fullscreen: request.fullscreen,
            exit_on_close_request: false,
            platform_specific: window::settings::PlatformSpecific {
                application_id: APP_ID.into(),
                ..Default::default()
            },
            ..window::Settings::default()
        });
        self.windows.insert(
            id,
            Win {
                id,
                tabs: Tabs::default(),
                size,
                scale: 1.0,
                zoom: store::zoom(),
                fullscreen: request.fullscreen,
                focused: true,
                modifiers: Modifiers::empty(),
                overlay: None,
                search: false,
                toast: None,
                attention: Vec::new(),
                pointer: iced::Point::ORIGIN,
                surface: None,
            },
        );
        self.last_focused = Some(id);
        (id, task.map(Msg::Opened))
    }

    fn padding(&self) -> (f32, f32) {
        if self.config.general.padding {
            (PAD_X, PAD_Y)
        } else {
            (1.0, 1.0)
        }
    }

    pub fn dark(&self) -> bool {
        match self.config.general.theme {
            ThemeChoice::System => self.appearance.dark,
            ThemeChoice::Light => false,
            ThemeChoice::Dark => true,
        }
    }

    pub fn ui(&self) -> nexus_ui::Ui {
        let mut a = self.appearance.clone();
        a.dark = self.dark();
        nexus_ui::Ui::new(&a)
    }

    pub fn font_px(&self, zoom: i32) -> f32 {
        (self.config.general.font_size * 96.0 / 72.0 * 1.1f32.powi(zoom)).clamp(6.0, 96.0)
    }

    pub fn metric(&mut self, scale: f32, zoom: i32) -> Metric {
        let size = (self.font_px(zoom) * scale * 2.0).round() / 2.0;
        let g = &self.config.general;
        self.raster.measure(size, g.line_height, g.letter_width)
    }

    fn apply_font(&mut self) {
        self.raster.family = self.config.general.font.clone();
        self.raster.ligatures = self.config.general.ligatures;
    }

    fn term_config(&self, profile: &str) -> TermConfig {
        let p = self.config.profile(profile);
        TermConfig {
            scrolling_history: p.history_lines(),
            semantic_escape_chars: word_breaks(&self.config.general.word_chars),
            kitty_keyboard: true,
            osc52: if self.config.general.osc52_write {
                Osc52::OnlyCopy
            } else {
                Osc52::Disabled
            },
            ..TermConfig::default()
        }
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Start a program in a new pane.
    fn spawn(
        &mut self,
        profile: &str,
        cwd: Option<PathBuf>,
        command: &[String],
        container: Option<Container>,
    ) -> PaneId {
        let id = self.id();
        let p = self.config.profile(profile).clone();
        let (argv, login) = if !command.is_empty() {
            (command.to_vec(), false)
        } else if let Some(argv) = container.as_ref().and_then(Container::enter) {
            (argv, false)
        } else if !p.command.is_empty() {
            (p.command.clone(), false)
        } else {
            (vec![pty::login_shell()], p.login_shell)
        };
        let session = Session::new(
            id,
            session::Options {
                argv,
                login,
                cwd,
                cols: self.config.general.columns,
                rows: self.config.general.rows,
                config: self.term_config(&p.name),
                colors: palette::get(&p.palette, self.dark()),
                notes: &self.notes,
            },
        );
        if let Some((master, shell)) = session.watcher() {
            self.monitor.add(id, master, shell);
        }
        let mut pane = Pane::new(session, p.name.clone(), container);
        pane.command_only = !command.is_empty();
        self.panes.insert(id, pane);
        id
    }

    fn spawn_saved(&mut self, saved: &SavedTab) -> Tab {
        let root = saved.root.map_ref(&mut |p: &SavedPane| {
            self.spawn(&p.profile, p.cwd.clone(), &[], p.container.clone())
        });
        let tab_id = self.id();
        let focus = root.leaves()[0];
        Tab {
            id: tab_id,
            root,
            focus,
            name: saved.name.clone(),
            pinned: saved.pinned,
        }
    }

    fn save_tab(&self, tab: &Tab) -> SavedTab {
        SavedTab {
            name: tab.name.clone(),
            pinned: tab.pinned,
            root: tab.root.map(&mut |id| {
                let p = self.panes.get(&id);
                SavedPane {
                    profile: p.map(|p| p.profile.clone()).unwrap_or_default(),
                    cwd: p.and_then(|p| p.session.cwd()),
                    container: p.and_then(|p| p.container.clone()),
                }
            }),
        }
    }

    fn save_session(&self) {
        if self.quitting {
            return;
        }
        let windows = self
            .windows
            .values()
            .map(|w| SavedWindow {
                width: w.size.width,
                height: w.size.height,
                active: w.tabs.active,
                tabs: w.tabs.list.iter().map(|t| self.save_tab(t)).collect(),
            })
            .collect();
        store::save(&Saved { windows });
    }

    pub fn focused_pane(&self, window: window::Id) -> Option<PaneId> {
        self.windows.get(&window)?.tabs.current().map(|t| t.focus)
    }

    fn window_of(&self, pane: PaneId) -> Option<window::Id> {
        self.windows
            .values()
            .find(|w| w.tabs.of_pane(pane).is_some())
            .map(|w| w.id)
    }

    /// A new tab that keeps the folder, and the container, of the one in front.
    fn new_tab(&mut self, window: window::Id, request: &Request) {
        let Some(win) = self.windows.get(&window) else {
            return;
        };
        let current = win.tabs.current().and_then(|t| self.panes.get(&t.focus));
        let profile = request
            .profile
            .clone()
            .or_else(|| current.map(|p| p.profile.clone()))
            .unwrap_or_else(|| self.config.general.default_profile.clone());
        let keep = self.config.profile(&profile).preserve_directory;
        let cwd = request
            .working_directory
            .clone()
            .filter(|_| current.is_none() || request.new_tab || !request.command.is_empty())
            .or_else(|| current.filter(|_| keep).and_then(|p| p.session.front_cwd()))
            .or_else(|| request.working_directory.clone());
        let container = current
            .and_then(|p| p.container.clone())
            .filter(|_| request.command.is_empty());
        let pane = self.spawn(&profile, cwd, &request.command, container);
        if let Some(t) = &request.title
            && let Some(p) = self.panes.get_mut(&pane)
        {
            p.title = Some(crate::filter::clean(t));
        }
        self.add_pane_tab(window, pane);
    }

    fn add_pane_tab(&mut self, window: window::Id, pane: PaneId) {
        let id = self.id();
        let after = self.config.general.new_tab == NewTabAt::After;
        let mut tab = Tab::new(id, pane);
        if let Some(t) = self.panes.get(&pane).and_then(|p| p.title.clone()) {
            tab.name = Some(t);
        }
        if let Some(w) = self.windows.get_mut(&window) {
            w.tabs.add(tab, after);
            w.overlay = None;
        }
        self.refresh_window(window);
        self.save_session();
    }

    fn drop_pane(&mut self, pane: PaneId) {
        self.monitor.remove(pane);
        self.panes.remove(&pane);
    }

    fn running_names(&self, panes: &[PaneId]) -> Vec<String> {
        panes
            .iter()
            .filter_map(|id| self.panes.get(id))
            .filter(|p| p.busy())
            .map(|p| {
                if p.running.name.is_empty() {
                    "a command".into()
                } else {
                    p.running.name.clone()
                }
            })
            .collect()
    }

    /// Close something, asking first if a program is still running in it.
    fn request_close(&mut self, window: window::Id, what: CloseWhat) -> Task<Msg> {
        let Some(win) = self.windows.get(&window) else {
            return Task::none();
        };
        let panes: Vec<PaneId> = match &what {
            CloseWhat::Pane(p) => vec![*p],
            CloseWhat::Tab(t) => win
                .tabs
                .index_of(*t)
                .map(|i| win.tabs.list[i].root.leaves())
                .unwrap_or_default(),
            CloseWhat::Others(keep) => win
                .tabs
                .list
                .iter()
                .filter(|t| t.id != *keep && !t.pinned)
                .flat_map(|t| t.root.leaves())
                .collect(),
            CloseWhat::Window => win.tabs.list.iter().flat_map(|t| t.root.leaves()).collect(),
        };
        for id in &panes {
            // Asked for now: the last report may be from before a silent change.
            if let Some(running) = self.monitor.current(*id)
                && let Some(p) = self.panes.get_mut(id)
            {
                p.running = running;
            }
        }
        let names = self.running_names(&panes);
        if self.config.general.confirm_close && !names.is_empty() {
            if let Some(win) = self.windows.get_mut(&window) {
                win.overlay = Some(Overlay::Confirm { what, names });
            }
            return Task::none();
        }
        self.close(window, what)
    }

    fn close(&mut self, window: window::Id, what: CloseWhat) -> Task<Msg> {
        let Some(win) = self.windows.get_mut(&window) else {
            return Task::none();
        };
        win.overlay = None;
        match what {
            CloseWhat::Pane(pane) => {
                let Some(i) = win.tabs.of_pane(pane) else {
                    return Task::none();
                };
                if win.tabs.list[i].close_pane(pane) {
                    self.drop_pane(pane);
                } else {
                    let tab = win.tabs.list[i].id;
                    return self.close(window, CloseWhat::Tab(tab));
                }
            }
            CloseWhat::Tab(id) => {
                let Some(i) = win.tabs.index_of(id) else {
                    return Task::none();
                };
                let Some(saved) = self
                    .windows
                    .get(&window)
                    .and_then(|w| w.tabs.list.get(i))
                    .map(|t| self.save_tab(t))
                else {
                    return Task::none();
                };
                let Some(tab) = self.windows.get_mut(&window).and_then(|w| w.tabs.remove(i)) else {
                    return Task::none();
                };
                self.closed.push(Closed {
                    window,
                    index: i,
                    tab: saved,
                });
                if self.closed.len() > 20 {
                    self.closed.remove(0);
                }
                for p in tab.root.leaves() {
                    self.drop_pane(p);
                }
            }
            CloseWhat::Others(keep) => {
                let others: Vec<TabId> = win
                    .tabs
                    .list
                    .iter()
                    .filter(|t| t.id != keep && !t.pinned)
                    .map(|t| t.id)
                    .collect();
                for id in others {
                    let _ = self.close(window, CloseWhat::Tab(id));
                }
            }
            CloseWhat::Window => return self.close_window(window),
        }
        if self
            .windows
            .get(&window)
            .is_none_or(|w| w.tabs.list.is_empty())
        {
            // Closing the last tab leaves nothing to bring back.
            return self.close_window(window);
        }
        self.refresh_window(window);
        self.save_session();
        self.update_inhibitor();
        Task::none()
    }

    fn close_window(&mut self, window: window::Id) -> Task<Msg> {
        if self.windows.len() == 1 {
            // The last window: remember it, then leave.
            self.save_session();
            self.quitting = true;
        }
        let Some(win) = self.windows.remove(&window) else {
            return Task::none();
        };
        for tab in &win.tabs.list {
            for p in tab.root.leaves() {
                self.drop_pane(p);
            }
        }
        self.update_inhibitor();
        if self.windows.is_empty() {
            if let Some(p) = crate::ipc::socket_path() {
                let _ = std::fs::remove_file(p);
            }
            nexus_exchange::stop();
            return window::close(window).chain(iced::exit());
        }
        self.save_session();
        window::close(window)
    }

    fn update_inhibitor(&self) {
        let busy = self.config.general.inhibit_logout && self.panes.values().any(Pane::busy);
        let _ = self.bus.send(Bus::Inhibit(busy));
    }

    /// The panes on screen in a window.
    fn visible(&self, window: window::Id) -> Vec<PaneId> {
        self.windows
            .get(&window)
            .and_then(|w| w.tabs.current())
            .map(|t| t.root.leaves())
            .unwrap_or_default()
    }

    pub fn refresh_pane(&mut self, id: PaneId) {
        let Some(window) = self.window_of(id) else {
            return;
        };
        let Some(win) = self.windows.get(&window) else {
            return;
        };
        let (scale, zoom, focused_window) = (win.scale, win.zoom, win.focused);
        let tab = win.tabs.current();
        if !tab.is_some_and(|t| t.root.leaves().contains(&id)) {
            return;
        }
        let split = matches!(tab.map(|t| &t.root), Some(Node::Split { .. }));
        let focused = tab.is_some_and(|t| t.focus == id);
        let metric = self.metric(scale, zoom);
        let dark = self.dark();
        let padding = self.padding();
        let blink = self.blink_on;
        let Some(pane) = self.panes.get_mut(&id) else {
            return;
        };
        let profile = self.config.profile(&pane.profile).clone();
        let colors = palette::get(&profile.palette, dark);
        let g = &self.config.general;
        let reduce = self.appearance.reduce_motion;
        pane.refresh(
            &mut self.raster,
            &Draw {
                colors,
                metric,
                scale,
                profile: &profile,
                cursor: g.cursor_shape,
                cursor_on: blink || !g.cursor_blink || !focused,
                blink_shown: blink || !g.blink_text,
                blink_text: g.blink_text,
                bold_is_bright: g.bold_is_bright,
                focused: focused && focused_window,
                padding,
                outline: split && focused,
                glide: !reduce,
            },
        );
    }

    pub fn refresh_window(&mut self, window: window::Id) {
        for id in self.visible(window) {
            self.resize_pane(id);
            self.refresh_pane(id);
        }
    }

    fn refresh_all(&mut self) {
        let ids: Vec<_> = self.windows.keys().copied().collect();
        for w in ids {
            self.refresh_window(w);
        }
    }

    /// Fit the emulator to the pane's room.
    fn resize_pane(&mut self, id: PaneId) {
        let Some(window) = self.window_of(id) else {
            return;
        };
        let Some((scale, zoom)) = self.windows.get(&window).map(|w| (w.scale, w.zoom)) else {
            return;
        };
        let m = self.metric(scale, zoom);
        let Some(p) = self.panes.get_mut(&id) else {
            return;
        };
        let (w, h) = (p.area.width * scale, p.area.height * scale);
        let cols = ((w / m.cw as f32) as u16).clamp(2, 1000);
        let rows = ((h / m.ch as f32) as u16).clamp(1, 500);
        if p.session.size() != (cols, rows) {
            p.session.resize(cols, rows, w as u16, h as u16);
            // Re-wrapped text may have moved the history.
            p.search.matches.clear();
            let pos = p.pos;
            p.scroll_to(pos);
        }
    }

    fn toast(&mut self, window: window::Id, text: &str) {
        self.toasts += 1;
        let n = self.toasts;
        if let Some(w) = self.windows.get_mut(&window) {
            w.toast = Some((text.into(), n));
            later(Duration::from_millis(1800), Later::Toast(window, n));
        }
    }

    fn copy(&mut self, window: window::Id, pane: PaneId) -> Task<Msg> {
        match self.panes.get(&pane).and_then(Pane::selection) {
            Some(text) => {
                if self.config.general.copy_toast {
                    self.toast(window, "Copied");
                }
                clipboard::write(text)
            }
            None => Task::none(),
        }
    }

    /// Text on its way in; asks first where that is wise.
    fn paste(&mut self, pane: PaneId, text: String) {
        let Some(p) = self.panes.get(&pane) else {
            return;
        };
        if p.read_only {
            return;
        }
        let bracketed = p.mode().contains(TermMode::BRACKETED_PASTE);
        // A full-screen program that takes pasted text as text is not at risk.
        let safe = bracketed && p.mode().contains(TermMode::ALT_SCREEN);
        if let Some(warning) = paste::warning(&text).filter(|_| !safe) {
            if let Some(w) = self.window_of(pane)
                && let Some(win) = self.windows.get_mut(&w)
            {
                win.overlay = Some(Overlay::Paste {
                    pane,
                    text,
                    warning,
                });
            }
            return;
        }
        self.type_in(pane, paste::encode(&text, bracketed));
    }

    /// Send input to a pane, as if typed.
    fn drop_text(&mut self, id: PaneId, text: &str) {
        if let Some(p) = self.panes.get(&id) {
            let bracketed = p.mode().contains(TermMode::BRACKETED_PASTE);
            self.type_in(id, paste::encode(text, bracketed));
        }
    }

    /// Files dragged over a window go to the pane under the pointer.
    fn dragged(&mut self, drag: Drag) -> Task<Msg> {
        let (Drag::Over {
            window: key, x, y, ..
        }
        | Drag::Drop {
            window: key, x, y, ..
        }) = drag
        else {
            return Task::none();
        };
        let target = self
            .windows
            .values()
            .find(|w| w.surface == Some(key) && w.overlay.is_none())
            .map(|w| w.id)
            .and_then(|w| {
                chrome::pane_areas(self, w)
                    .into_iter()
                    .find(|(_, at)| at.contains(iced::Point::new(x, y)))
                    .map(|(pane, _)| (w, pane))
            });
        if let Drag::Drop { uris, .. } = drag {
            let Some((window, pane)) = target else {
                return Task::none();
            };
            self.focus_pane(window, pane);
            self.drop_text(pane, &paste::dropped(&uris));
            // Typing goes on here, not in the window the files came from.
            nexus_ipc::present(self.title(window));
            return window::gain_focus(window);
        }
        if let Some(Some(e)) = EXCHANGE.get() {
            e.accept(target.map(|_| nexus_exchange::Action::Copy));
        }
        // The pane that would take them is the marked one.
        if let Some((window, pane)) = target {
            self.focus_pane(window, pane);
        }
        Task::none()
    }

    fn focus_pane(&mut self, window: window::Id, pane: PaneId) {
        if self.focused_pane(window) != Some(pane)
            && let Some(tab) = self
                .windows
                .get_mut(&window)
                .and_then(|w| w.tabs.current_mut())
        {
            tab.focus = pane;
            self.refresh_window(window);
        }
    }

    fn type_in(&mut self, id: PaneId, bytes: Vec<u8>) {
        let Some(p) = self.panes.get_mut(&id) else {
            return;
        };
        if p.read_only || bytes.is_empty() {
            return;
        }
        if self.config.profile(&p.profile).scroll_on_keystroke && p.pos > 0.0 {
            p.to_bottom();
        }
        p.select_none();
        p.session.write(bytes);
        self.refresh_pane(id);
    }

    fn open_link(&mut self, window: window::Id, url: &str) {
        let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        let (target, folder) = match links::open(url, host.trim()) {
            Ok(links::Open::Url(u)) => (u, false),
            Ok(links::Open::Folder(u)) => (u, true),
            Err(why) => return self.toast(window, why),
        };
        match std::process::Command::new("xdg-open").arg(target).spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
                if folder {
                    self.toast(window, "A program: showing its folder instead");
                }
            }
            Err(_) => self.toast(window, "No program to open links with"),
        }
    }

    /// Look again under the pointer, if it is over this pane.
    fn rehover(&mut self, id: PaneId) {
        let Some(at) = self.panes.get(&id).and_then(|p| p.hover_at) else {
            return;
        };
        let link = self.link_at(id, at);
        if let Some(p) = self.panes.get_mut(&id) {
            p.hover = link;
        }
    }

    /// The link under a point: an OSC 8 hyperlink, else one found in the text.
    fn link_at(&self, id: PaneId, point: Point) -> Option<(Point, Point, String)> {
        use alacritty_terminal::{
            grid::Dimensions,
            index::{Column, Line},
            term::cell::Flags,
        };
        let p = self.panes.get(&id)?;
        let cwd = p.session.front_cwd();
        let term = lock(&p.session.term);
        let grid = term.grid();
        let cols = term.columns();
        let cell = &grid[point.line][point.column];
        if let Some(h) = cell.hyperlink() {
            let same = |c: usize| grid[point.line][Column(c)].hyperlink().as_ref() == Some(&h);
            let mut a = point.column.0;
            while a > 0 && same(a - 1) {
                a -= 1;
            }
            let mut b = point.column.0;
            while b + 1 < cols && same(b + 1) {
                b += 1;
            }
            return Some((
                Point::new(point.line, Column(a)),
                Point::new(point.line, Column(b)),
                h.uri().to_string(),
            ));
        }
        // The whole wrapped line, one character per cell.
        let wraps = |l: i32| {
            grid[Line(l)][Column(cols - 1)]
                .flags
                .contains(Flags::WRAPLINE)
        };
        let mut first = point.line.0;
        while first > -(term.history_size() as i32) && wraps(first - 1) && point.line.0 - first < 20
        {
            first -= 1;
        }
        let mut last = point.line.0;
        while last + 1 < term.screen_lines() as i32 && wraps(last) && last - point.line.0 < 20 {
            last += 1;
        }
        let text: String = (first..=last)
            .flat_map(|l| (0..cols).map(move |c| (l, c)))
            .map(|(l, c)| grid[Line(l)][Column(c)].c)
            .collect();
        let at = (point.line.0 - first) as usize * cols + point.column.0;
        let found = links::find(
            &text,
            at,
            cwd.as_deref(),
            &self.config.profile(&p.profile).links,
        )?;
        let to_point = |i: usize| Point::new(Line(first + (i / cols) as i32), Column(i % cols));
        Some((
            to_point(found.start),
            to_point(found.end.saturating_sub(1)),
            found.target,
        ))
    }

    fn pane_act(&mut self, id: PaneId, act: Act) -> Task<Msg> {
        let Some(window) = self.window_of(id) else {
            return Task::none();
        };
        let Some((scale, zoom, mods)) = self
            .windows
            .get(&window)
            .map(|w| (w.scale, w.zoom, w.modifiers))
        else {
            return Task::none();
        };
        let m = self.metric(scale, zoom);
        let cell = Size::new(m.cw as f32 / scale, m.ch as f32 / scale);
        if let Act::Sized(area) = act {
            if let Some(p) = self.panes.get_mut(&id) {
                p.area = area;
            }
            self.resize_pane(id);
            self.refresh_pane(id);
            return Task::none();
        }
        if matches!(act, Act::Down(..))
            && let Some(win) = self.windows.get_mut(&window)
            && let Some(tab) = win.tabs.current_mut()
            && tab.focus != id
        {
            tab.focus = id;
            self.refresh_window(window);
        }
        let Some(p) = self.panes.get_mut(&id) else {
            return Task::none();
        };
        let mode = p.mode();
        // Shift takes the mouse back from a program that reads it.
        let reporting = mode.intersects(TermMode::MOUSE_MODE) && !mods.shift() && !p.read_only;
        let button_code = |b: mouse::Button| match b {
            mouse::Button::Left => Some(0),
            mouse::Button::Middle => Some(1),
            mouse::Button::Right => Some(2),
            _ => None,
        };
        let mut task = Task::none();
        match act {
            Act::Sized(_) => {}
            Act::Down(button, at) => {
                let (point, side, col, row) = p.point_at(at, cell);
                if mods.control()
                    && button == mouse::Button::Left
                    && let Some(link) = self.link_at(id, point)
                {
                    // Open only what is on show: if output changed the link
                    // under the pointer, show the new one and wait.
                    let Some(p) = self.panes.get_mut(&id) else {
                        return Task::none();
                    };
                    if p.hover.as_ref().map(|h| &h.2) != Some(&link.2) {
                        p.hover = Some(link);
                        self.refresh_pane(id);
                    } else {
                        self.open_link(window, &link.2);
                    }
                    return Task::none();
                }
                let Some(p) = self.panes.get_mut(&id) else {
                    return Task::none();
                };
                if reporting {
                    if let Some(code) = button_code(button)
                        && let Some(bytes) =
                            keys::mouse(MouseKind::Press, code, col, row, mods, mode)
                    {
                        p.held = Some(code);
                        p.session.write(bytes);
                    }
                    return Task::none();
                }
                match button {
                    mouse::Button::Left => {
                        let now = Instant::now();
                        let count = match p.last_click {
                            Some((t, at, n))
                                if at == point && now - t < Duration::from_millis(400) =>
                            {
                                n % 3 + 1
                            }
                            _ => 1,
                        };
                        p.last_click = Some((now, point, count));
                        if mods.shift() && p.selection().is_some() {
                            p.select_to(point, side);
                            p.selecting = true;
                        } else {
                            let kind = match count {
                                2 => SelectionType::Semantic,
                                3 => SelectionType::Lines,
                                _ if mods.alt() => SelectionType::Block,
                                _ => SelectionType::Simple,
                            };
                            p.select_start(kind, point, side);
                        }
                        self.refresh_pane(id);
                    }
                    mouse::Button::Middle => {
                        task = clipboard::read_primary().map(move |t| Msg::Pasted(id, t));
                    }
                    mouse::Button::Right => {
                        let link = self.link_at(id, point).map(|l| l.2);
                        if let Some(win) = self.windows.get_mut(&window) {
                            let at = win.pointer;
                            win.overlay = Some(Overlay::Context { at, pane: id, link });
                        }
                    }
                    _ => {}
                }
            }
            Act::Up(button, at) => {
                let (_, _, col, row) = p.point_at(at, cell);
                if let Some(code) = p.held.take() {
                    if let Some(bytes) = keys::mouse(MouseKind::Release, code, col, row, mods, mode)
                    {
                        p.session.write(bytes);
                    }
                } else if button == mouse::Button::Left && std::mem::take(&mut p.selecting) {
                    match p.selection() {
                        // Selected text is ready for a middle click.
                        Some(text) => task = clipboard::write_primary(text),
                        None => p.select_none(),
                    }
                    self.refresh_pane(id);
                }
            }
            Act::Move(at, held) => {
                // Where the pointer is in the window, for menus.
                let (point, side, col, row) = p.point_at(at, cell);
                if reporting || p.held.is_some() {
                    let button = p.held.unwrap_or(3);
                    if p.last_report != Some((col, row)) {
                        p.last_report = Some((col, row));
                        if let Some(bytes) =
                            keys::mouse(MouseKind::Move, button, col, row, mods, mode)
                        {
                            p.session.write(bytes);
                        }
                    }
                } else if held && p.selecting {
                    if at.y < 0.0 {
                        p.scroll_to(p.pos + 1.0);
                    } else if at.y > p.area.height {
                        p.scroll_to(p.pos - 1.0);
                    }
                    let (point, side, ..) = if at.y < 0.0 || at.y > p.area.height {
                        p.point_at(at, cell)
                    } else {
                        (point, side, col, row)
                    };
                    p.select_to(point, side);
                    self.refresh_pane(id);
                } else {
                    let link = self.link_at(id, point);
                    if let Some(p) = self.panes.get_mut(&id)
                        && {
                            p.hover_at = Some(point);
                            p.hover != link
                        }
                    {
                        p.hover = link;
                        self.refresh_pane(id);
                    }
                }
            }
            Act::Left => {
                p.hover_at = None;
                if p.hover.take().is_some() {
                    self.refresh_pane(id);
                }
            }
            Act::Wheel(lines) => {
                p.hover = None;
                if mods.control() && self.config.general.zoom_with_scroll {
                    // One notch can arrive as several events.
                    if self.zoomed.elapsed() < Duration::from_millis(60) {
                        return Task::none();
                    }
                    self.zoomed = Instant::now();
                    let action = if lines > 0.0 {
                        Action::ZoomIn
                    } else {
                        Action::ZoomOut
                    };
                    return self.act(window, action);
                }
                self.scroll_input(id, lines * 3.0, false);
            }
            Act::Pan(pixels) => {
                p.hover = None;
                self.scroll_input(id, pixels / cell.height, true)
            }
        }
        task
    }

    /// Wheel or touchpad movement, in lines; positive goes back in time.
    fn scroll_input(&mut self, id: PaneId, lines: f32, touch: bool) {
        let smooth = !self.appearance.reduce_motion;
        let Some(p) = self.panes.get_mut(&id) else {
            return;
        };
        let mode = p.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !p.read_only {
            let button = if lines > 0.0 { 64 } else { 65 };
            let (col, row) = p.last_report.unwrap_or((0, 0));
            let steps = (lines.abs() / 3.0).ceil().min(10.0) as usize;
            for _ in 0..steps {
                if let Some(b) =
                    keys::mouse(MouseKind::Press, button, col, row, Modifiers::empty(), mode)
                {
                    p.session.write(b);
                }
            }
            return;
        }
        if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && !p.read_only {
            // Full-screen programs without the mouse get arrow keys.
            let code: &[u8] = match (lines > 0.0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            p.session
                .write(code.repeat((lines.abs().round() as usize).clamp(1, 30)));
            return;
        }
        if touch {
            p.pan(lines, smooth);
        } else {
            p.wheel(lines, smooth);
        }
        self.refresh_pane(id);
    }

    fn set_config(&mut self, config: Config, save: bool) {
        let old = std::mem::replace(&mut self.config, config);
        self.config.fix();
        if save && let Err(e) = config::save(&self.config) {
            self.config_error = Some(e.to_string());
        }
        self.bindings = Bindings::new(&self.config.keys);
        self.apply_font();
        let dark = self.dark();
        let ids: Vec<PaneId> = self.panes.keys().copied().collect();
        for id in ids {
            let Some(profile) = self.panes.get(&id).map(|p| p.profile.clone()) else {
                continue;
            };
            let term_config = self.term_config(&profile);
            let colors = palette::get(&self.config.profile(&profile).palette, dark);
            let Some(p) = self.panes.get(&id) else {
                continue;
            };
            p.session.set_colors(colors);
            // Only when it changes: setting options marks everything damaged.
            if old != self.config {
                lock(&p.session.term).set_options(term_config);
            }
        }
        self.refresh_all();
    }

    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Note(id, note) => return self.note(id, note),
            Msg::Key {
                window,
                key,
                modified,
                text,
                modifiers,
                repeat,
                captured,
            } => {
                return self.key(window, key, modified, text, modifiers, repeat, captured);
            }
            Msg::Modifiers(window, m) => {
                if let Some(w) = self.windows.get_mut(&window) {
                    w.modifiers = m;
                }
                // Holding Ctrl shows where a click would go, even if the
                // pointer has rested there since before the text arrived.
                if m.control() {
                    for id in self.visible(window) {
                        self.rehover(id);
                        self.refresh_pane(id);
                    }
                }
            }
            Msg::Pane(id, act) => {
                if let Act::Move(p, _) | Act::Down(_, p) = act
                    && let Some(w) = self.window_of(id)
                {
                    // Menus open where the pointer is.
                    let origin = chrome::pane_origin(self, w, id);
                    let (px, py) = self.padding();
                    if let Some(win) = self.windows.get_mut(&w) {
                        win.pointer = iced::Point::new(origin.x + p.x + px, origin.y + p.y + py);
                    }
                }
                return self.pane_act(id, act);
            }
            Msg::Commit(id, text) => self.type_in(id, text.into_bytes()),
            Msg::Do(window, action) => return self.act(window, action),
            Msg::Tab(window, event) => return self.tab_event(window, event),
            Msg::Ui(window, event) => return self.ui_event(window, event),
            Msg::Pasted(id, text) => {
                if let Some(text) = text {
                    self.paste(id, text);
                }
            }
            Msg::Opened(id) => {
                return Task::batch([
                    window::scale_factor(id).map(move |s| Msg::Scale(id, s)),
                    window::gain_focus(id),
                    window::run(id, |w| {
                        EXCHANGE
                            .get_or_init(|| Exchange::new(w, |d| send(Msg::Drag(d))))
                            .as_ref()
                            .and_then(|e| e.register(w))
                    })
                    .map(move |key| Msg::Surface(id, key)),
                ]);
            }
            Msg::CloseRequested(id) => return self.request_close(id, CloseWhat::Window),
            Msg::Gone(id) => {
                if self.windows.contains_key(&id) {
                    return self.close_window(id);
                }
            }
            Msg::Resized(id, size) => {
                if let Some(w) = self.windows.get_mut(&id)
                    && !w.fullscreen
                {
                    w.size = size;
                    self.save_session();
                }
            }
            Msg::Scale(id, scale) => {
                if let Some(w) = self.windows.get_mut(&id)
                    && w.scale != scale
                {
                    w.scale = scale;
                    self.refresh_window(id);
                }
            }
            Msg::Focus(id, focused) => {
                if focused {
                    self.last_focused = Some(id);
                }
                if let Some(w) = self.windows.get_mut(&id) {
                    w.focused = focused;
                    if !focused {
                        w.modifiers = Modifiers::empty();
                    }
                    if let Some(tab) = w.tabs.current().map(|t| t.id) {
                        w.attention.retain(|&t| t != tab);
                    }
                    // Programs that asked hear about focus.
                    if let Some(p) = self.focused_pane(id).and_then(|p| self.panes.get(&p))
                        && p.mode().contains(TermMode::FOCUS_IN_OUT)
                    {
                        p.session.write(if focused {
                            b"\x1b[I".to_vec()
                        } else {
                            b"\x1b[O".to_vec()
                        });
                    }
                    self.refresh_window(id);
                }
            }
            Msg::FileDropped(window, path) => {
                if let Some(id) = self.focused_pane(window) {
                    self.drop_text(id, &paste::quoted(&path.to_string_lossy()));
                }
            }
            Msg::Surface(window, key) => {
                if let Some(w) = self.windows.get_mut(&window) {
                    w.surface = key;
                }
            }
            Msg::Drag(drag) => return self.dragged(drag),
            Msg::Ipc(request) => {
                let target = self
                    .last_focused
                    .filter(|w| self.windows.contains_key(w))
                    .or_else(|| self.windows.keys().next().copied());
                match target {
                    Some(w) if request.new_tab && !request.new_window => {
                        self.new_tab(w, &request);
                        nexus_ipc::present(self.title(w));
                        return window::gain_focus(w);
                    }
                    _ => return self.open_window(&request),
                }
            }
            Msg::Debug(command, reply) => {
                let (answer, task) = crate::debug::answer(self, &command);
                let _ = reply.send(answer);
                return task;
            }
            Msg::Config => {
                let (config, error) = config::load();
                self.config_error = error;
                let appearance = nexus_config::load().settings.appearance;
                if config != self.config || appearance != self.appearance {
                    let changed = appearance != self.appearance;
                    self.appearance = appearance;
                    if self.config_error.is_none() || changed {
                        let config = if self.config_error.is_some() {
                            self.config.clone()
                        } else {
                            config
                        };
                        self.set_config(config, false);
                    }
                }
            }
            Msg::Containers(window, list) => {
                if let Some(w) = self.windows.get_mut(&window)
                    && matches!(w.overlay, Some(Overlay::Containers(_)))
                {
                    w.overlay = Some(Overlay::Containers(Some(list)));
                }
            }
            Msg::Animate => {
                let ids: Vec<PaneId> = self.windows.keys().flat_map(|&w| self.visible(w)).collect();
                for id in ids {
                    if self.panes.get_mut(&id).is_some_and(Pane::animate) {
                        self.refresh_pane(id);
                    }
                }
            }
            Msg::Blink => {
                self.blink_on = !self.blink_on;
                self.refresh_all();
            }
            Msg::Later(Later::Toast(window, n)) => {
                if let Some(w) = self.windows.get_mut(&window)
                    && w.toast.as_ref().is_some_and(|t| t.1 == n)
                {
                    w.toast = None;
                }
            }
            Msg::Later(Later::Flash(id)) => self.refresh_pane(id),
        }
        Task::none()
    }

    fn note(&mut self, id: PaneId, note: Note) -> Task<Msg> {
        let Some(window) = self.window_of(id) else {
            return Task::none();
        };
        let in_sight = self.visible(window).contains(&id)
            && self.windows.get(&window).is_some_and(|w| w.focused);
        let Some(p) = self.panes.get_mut(&id) else {
            return Task::none();
        };
        match note {
            Note::Output => {
                p.ran = p.session.bytes_in.load(Ordering::Relaxed);
                if self.config.profile(&p.profile).scroll_on_output && p.pos > 0.0 {
                    p.to_bottom();
                }
                {
                    let mut s = session::lock(&STATS);
                    if let Some(at) = s.key_at.take() {
                        s.armed = Some(at);
                    }
                }
                if !p.search.matches.is_empty() {
                    // The lines moved under the matches.
                    let current = p.search.current;
                    p.run_search();
                    p.search.current = current.min(p.search.matches.len().saturating_sub(1));
                }
                // The text under the pointer may have changed.
                if p.hover.is_some() {
                    self.rehover(id);
                }
                self.refresh_pane(id);
            }
            Note::Title(t) => {
                if !self.config.general.ignore_program_title {
                    p.title = t.filter(|t| !t.is_empty());
                }
            }
            Note::Bell => {
                // A flood of bells rings now and then: it must neither strobe
                // the screen nor start a sound player for each.
                let ring = p
                    .rang
                    .is_none_or(|t| t.elapsed() > Duration::from_millis(400));
                if ring {
                    p.rang = Some(Instant::now());
                }
                if ring && self.config.general.visual_bell {
                    p.flash = Some(Instant::now());
                    later(Duration::from_millis(130), Later::Flash(id));
                    self.refresh_pane(id);
                }
                if ring && self.config.general.audible_bell {
                    std::thread::spawn(|| {
                        let sound = "/usr/share/sounds/freedesktop/stereo/bell.oga";
                        let _ = std::process::Command::new("pw-play")
                            .arg(sound)
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status();
                    });
                }
                if !in_sight {
                    self.mark_attention(window, id);
                }
            }
            Note::Clipboard { primary, text } => {
                // The emulator only sends this when the setting allows it.
                if self.config.general.osc52_write && in_sight {
                    return if primary {
                        clipboard::write_primary(text)
                    } else {
                        clipboard::write(text)
                    };
                }
            }
            Note::Notify { title, body } => {
                if !in_sight {
                    let title = if title.is_empty() {
                        "Terminal".into()
                    } else {
                        title
                    };
                    let _ = self.bus.send(Bus::Notify { title, body });
                    self.mark_attention(window, id);
                }
            }
            Note::CommandStart => {
                p.marks_commands = true;
                p.command = Some((Instant::now(), String::new()));
            }
            Note::CommandEnd(code) => {
                p.last_exit = code;
                if p.marks_commands {
                    self.command_done(window, id, in_sight, code);
                }
            }
            Note::Running(r) => {
                let was = std::mem::replace(&mut p.running, r);
                if !p.marks_commands {
                    match (was.kind, p.running.kind) {
                        (Kind::Shell, k) if k != Kind::Shell => {
                            p.command = Some((Instant::now(), p.running.name.clone()));
                        }
                        (k, Kind::Shell) if k != Kind::Shell => {
                            self.command_done(window, id, in_sight, None);
                        }
                        _ => {}
                    }
                } else if let Some(c) = &mut p.command {
                    c.1 = p.running.name.clone();
                }
                self.update_inhibitor();
                self.save_session();
            }
            Note::Exited(code) => {
                self.monitor.remove(id);
                p.running = Running::default();
                let lived = p.started.elapsed();
                let action = self.config.profile(&p.profile).on_exit;
                p.last_exit = code;
                match action {
                    OnExit::Close if code != Some(127) || lived > Duration::from_secs(1) => {
                        return self.close(window, CloseWhat::Pane(id));
                    }
                    OnExit::Restart if lived > Duration::from_secs(1) => {
                        let (profile, container, cwd) =
                            (p.profile.clone(), p.container.clone(), p.session.cwd());
                        let new = self.spawn(&profile, cwd, &[], container);
                        let Some(fresh) = self.panes.remove(&new) else {
                            return Task::none();
                        };
                        // Keep the pane's place; swap what runs in it.
                        if let Some(win) = self.windows.get_mut(&window)
                            && let Some(i) = win.tabs.of_pane(id)
                        {
                            let tab = &mut win.tabs.list[i];
                            tab.root = tab.root.map(&mut |l| if l == id { new } else { l });
                            if tab.focus == id {
                                tab.focus = new;
                            }
                        }
                        self.panes.insert(new, fresh);
                        self.panes.remove(&id);
                        self.refresh_window(window);
                    }
                    _ => {
                        let text = format!(
                            "\r\n\x1b[2m[Process ended{}]\x1b[0m\r\n",
                            code.map_or_else(String::new, |c| format!(" with status {c}"))
                        );
                        p.session.inject(text.as_bytes());
                    }
                }
                self.update_inhibitor();
            }
        }
        Task::none()
    }

    fn mark_attention(&mut self, window: window::Id, pane: PaneId) {
        if let Some(w) = self.windows.get_mut(&window)
            && let Some(i) = w.tabs.of_pane(pane)
        {
            let tab = w.tabs.list[i].id;
            if (w.tabs.active != i || !w.focused) && !w.attention.contains(&tab) {
                w.attention.push(tab);
            }
        }
    }

    /// Tell about a long command that ended out of sight.
    fn command_done(&mut self, window: window::Id, id: PaneId, in_sight: bool, code: Option<i32>) {
        let after = self.config.general.notify_after_seconds;
        let Some((since, name)) = self.panes.get_mut(&id).and_then(|p| p.command.take()) else {
            return;
        };
        if after == 0 || since.elapsed() < Duration::from_secs(after) || in_sight {
            return;
        }
        let what = if name.is_empty() {
            "Command".to_string()
        } else {
            name
        };
        let title = match code {
            Some(c) if c != 0 => format!("{what} failed"),
            _ => format!("{what} finished"),
        };
        let body = format!("After {} seconds", since.elapsed().as_secs());
        let _ = self.bus.send(Bus::Notify { title, body });
        self.mark_attention(window, id);
    }

    #[allow(clippy::too_many_arguments)]
    fn key(
        &mut self,
        window: window::Id,
        key: Key,
        modified: Key,
        text: Option<String>,
        modifiers: Modifiers,
        repeat: bool,
        captured: bool,
    ) -> Task<Msg> {
        let Some(win) = self.windows.get_mut(&window) else {
            return Task::none();
        };
        win.modifiers = modifiers;
        let escape = key == Key::Named(Named::Escape);
        if let Some(overlay) = &mut win.overlay {
            match overlay {
                Overlay::Prefs { capture, .. } if capture.is_some() => {
                    let Some(action) = capture.take() else {
                        return Task::none();
                    };
                    if !escape {
                        let mut config = self.config.clone();
                        let name = crate::shortcuts::ACTIONS
                            .iter()
                            .find(|a| a.0 == action)
                            .map_or("", |a| a.1);
                        let off = key == Key::Named(Named::Backspace) && modifiers.is_empty();
                        let Some(k) = crate::shortcuts::key_name(&key) else {
                            return Task::none();
                        };
                        // A lone modifier is not a shortcut yet.
                        if ["control", "shift", "alt", "super", "altgraph", "meta"]
                            .contains(&k.as_str())
                        {
                            *capture = Some(action);
                            return Task::none();
                        }
                        let combo = crate::shortcuts::Combo {
                            ctrl: modifiers.control(),
                            shift: modifiers.shift(),
                            alt: modifiers.alt(),
                            logo: modifiers.logo(),
                            key: k,
                        };
                        let value = if off {
                            String::new()
                        } else {
                            combo.label().to_ascii_lowercase()
                        };
                        config.keys.insert(name.into(), value);
                        self.set_config(config, true);
                    }
                }
                _ if escape => win.overlay = None,
                Overlay::Overview(at) => {
                    let n = win.tabs.list.len();
                    let mut ring = nexus_ui::nav::Ring { at: Some(*at) };
                    match ring.key(&key, modifiers, n, 3) {
                        nexus_ui::nav::Act::Moved => *at = ring.at.unwrap_or(0),
                        nexus_ui::nav::Act::Activate(i) => {
                            win.tabs.select(i);
                            win.overlay = None;
                            self.refresh_window(window);
                        }
                        _ => {}
                    }
                }
                Overlay::Confirm { what, .. } if key == Key::Named(Named::Enter) => {
                    let what = what.clone();
                    return self.close(window, what);
                }
                Overlay::Paste { .. } if key == Key::Named(Named::Enter) => {
                    return self.ui_event(window, UiEvent::Confirm);
                }
                _ => {}
            }
            return Task::none();
        }
        if win.search && escape {
            return self.ui_event(window, UiEvent::Dismiss);
        }
        if let Some(action) = self.bindings.find(&key, &modified, modifiers) {
            return self.act(window, action);
        }
        if captured {
            return Task::none();
        }
        let Some(id) = self.focused_pane(window) else {
            return Task::none();
        };
        let Some(p) = self.panes.get_mut(&id) else {
            return Task::none();
        };
        // Ctrl+C copies when there is a selection to copy.
        if modifiers == Modifiers::CTRL
            && key == Key::Character("c".into())
            && p.selection().is_some()
        {
            let task = self.copy(window, id);
            if let Some(p) = self.panes.get_mut(&id) {
                p.select_none();
            }
            self.refresh_pane(id);
            return task;
        }
        if modifiers.shift()
            && matches!(key, Key::Named(Named::PageUp | Named::PageDown))
            && !p.mode().contains(TermMode::ALT_SCREEN)
        {
            let page = f32::from(p.session.size().1) - 1.0;
            let up = if key == Key::Named(Named::PageUp) {
                page
            } else {
                -page
            };
            p.wheel(up, !self.appearance.reduce_motion);
            self.refresh_pane(id);
            return Task::none();
        }
        if key == Key::Named(Named::Insert) && modifiers == Modifiers::SHIFT {
            return clipboard::read_primary().map(move |t| Msg::Pasted(id, t));
        }
        if key == Key::Named(Named::Insert) && modifiers == Modifiers::CTRL {
            return self.copy(window, id);
        }
        let mode = p.mode();
        let profile = self.config.profile(&p.profile);
        let press = keys::Press {
            key: &key,
            text: text.as_deref(),
            modifiers,
            repeat,
        };
        if let Some(bytes) = keys::encode(&press, mode, profile.backspace, profile.delete) {
            session::lock(&STATS).key_at = Some(Instant::now());
            self.type_in(id, bytes);
        }
        Task::none()
    }

    fn tab_event(&mut self, window: window::Id, event: TabEvent) -> Task<Msg> {
        let Some(win) = self.windows.get_mut(&window) else {
            return Task::none();
        };
        match event {
            TabEvent::Select(id) => {
                if let Some(i) = win.tabs.index_of(id) {
                    win.tabs.select(i);
                    win.attention.retain(|&t| t != id);
                    win.overlay = None;
                    self.refresh_window(window);
                    self.save_session();
                }
            }
            TabEvent::Close(id) => return self.request_close(window, CloseWhat::Tab(id)),
            TabEvent::Menu(id) => win.overlay = Some(Overlay::TabMenu(id)),
            TabEvent::New => return self.act(window, Action::NewTab),
            TabEvent::Drag => return window::drag(window),
            TabEvent::Maximize => return window::toggle_maximize(window),
            TabEvent::Minimize => return window::minimize(window, true),
            TabEvent::CloseWindow => return self.request_close(window, CloseWhat::Window),
            TabEvent::Resize(d) => return window::drag_resize(window, d),
        }
        Task::none()
    }

    pub fn act(&mut self, window: window::Id, action: Action) -> Task<Msg> {
        let Some(win) = self.windows.get_mut(&window) else {
            return Task::none();
        };
        win.overlay = None;
        let Some(tab) = win.tabs.current() else {
            return Task::none();
        };
        let (tab_id, pane, split) = (tab.id, tab.focus, matches!(tab.root, Node::Split { .. }));
        let active = win.tabs.active;
        match action {
            Action::NewTab => {
                let request = Request {
                    new_tab: false,
                    ..Request::default()
                };
                self.new_tab(window, &request);
            }
            Action::NewWindow => {
                let Some(p) = self.panes.get(&pane) else {
                    return Task::none();
                };
                let request = Request {
                    working_directory: p.session.front_cwd(),
                    profile: Some(p.profile.clone()),
                    ..Request::default()
                };
                return self.open_window(&request);
            }
            Action::CloseTab => {
                let what = if split {
                    CloseWhat::Pane(pane)
                } else {
                    CloseWhat::Tab(tab_id)
                };
                return self.request_close(window, what);
            }
            Action::CloseWindow => return self.request_close(window, CloseWhat::Window),
            Action::CloseOtherTabs => return self.request_close(window, CloseWhat::Others(tab_id)),
            Action::UndoClose => {
                if let Some(c) = self.closed.pop() {
                    let target = if self.windows.contains_key(&c.window) {
                        c.window
                    } else {
                        window
                    };
                    let tab = self.spawn_saved(&c.tab);
                    if let Some(w) = self.windows.get_mut(&target) {
                        let id = tab.id;
                        w.tabs.add(tab, false);
                        if let Some(i) = w.tabs.index_of(id) {
                            w.tabs.move_tab(i, c.index as isize - i as isize);
                        }
                    }
                    self.refresh_window(target);
                    self.save_session();
                }
            }
            Action::Copy => return self.copy(window, pane),
            Action::Paste => return clipboard::read().map(move |t| Msg::Pasted(pane, t)),
            Action::SelectAll => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.select_all();
                }
                self.refresh_pane(pane);
            }
            Action::SelectNone => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.select_none();
                }
                self.refresh_pane(pane);
            }
            Action::Search => {
                win.search = true;
                return iced::widget::operation::focus(chrome::SEARCH_ID);
            }
            Action::SearchNext | Action::SearchPrevious => {
                let Some(p) = self.panes.get_mut(&pane) else {
                    return Task::none();
                };
                // "Next" goes up towards older lines, where the search starts.
                p.step_search(action == Action::SearchNext);
                self.refresh_pane(pane);
            }
            Action::ZoomIn | Action::ZoomOut | Action::ZoomReset => {
                win.zoom = match action {
                    Action::ZoomIn => (win.zoom + 1).min(store::ZOOM.1),
                    Action::ZoomOut => (win.zoom - 1).max(store::ZOOM.0),
                    _ => 0,
                };
                store::save_zoom(win.zoom);
                self.refresh_window(window);
            }
            Action::Fullscreen => {
                win.fullscreen = !win.fullscreen;
                let mode = if win.fullscreen {
                    window::Mode::Fullscreen
                } else {
                    window::Mode::Windowed
                };
                return window::set_mode(window, mode);
            }
            Action::Overview => win.overlay = Some(Overlay::Overview(active)),
            Action::PreviousTab | Action::NextTab => {
                win.tabs
                    .step(if action == Action::NextTab { 1 } else { -1 });
                self.refresh_window(window);
            }
            Action::MoveLeft | Action::MoveRight => {
                win.tabs
                    .move_tab(active, if action == Action::MoveRight { 1 } else { -1 });
                self.save_session();
            }
            Action::Detach => return self.detach(window, tab_id),
            Action::Pin => {
                win.tabs.toggle_pin(active);
                self.save_session();
            }
            Action::Rename => {
                let name = chrome::tab_title(self, tab_id, window);
                if let Some(win) = self.windows.get_mut(&window) {
                    win.overlay = Some(Overlay::Rename(tab_id, name));
                }
                return iced::widget::operation::focus(chrome::RENAME_ID);
            }
            a if DIGIT_TABS.contains(&a) => {
                let i = DIGIT_TABS.iter().position(|&d| d == a).unwrap_or(0);
                win.tabs.select(i);
                self.refresh_window(window);
            }
            Action::LastTab => {
                win.tabs.select(win.tabs.list.len().saturating_sub(1));
                self.refresh_window(window);
            }
            Action::SplitRight | Action::SplitDown => {
                let Some(p) = self.panes.get(&pane) else {
                    return Task::none();
                };
                let (profile, cwd, container) = (
                    p.profile.clone(),
                    p.session.front_cwd(),
                    p.container.clone(),
                );
                let new = self.spawn(&profile, cwd, &[], container);
                if let Some(t) = self
                    .windows
                    .get_mut(&window)
                    .and_then(|w| w.tabs.current_mut())
                {
                    t.split(new, action == Action::SplitRight);
                }
                self.refresh_window(window);
                self.save_session();
            }
            Action::NextPane => {
                if let Some(t) = win.tabs.current_mut() {
                    t.next_pane();
                }
                self.refresh_window(window);
            }
            Action::Preferences => {
                win.overlay = Some(Overlay::Prefs {
                    page: chrome::Page::General,
                    capture: None,
                });
            }
            Action::Shortcuts => win.overlay = Some(Overlay::Shortcuts),
            Action::Menu => win.overlay = Some(Overlay::Menu),
            Action::PopupMenu => {
                let at = iced::Point::new(40.0, STRIP + 20.0);
                win.overlay = Some(Overlay::Context {
                    at,
                    pane,
                    link: None,
                });
            }
            Action::TabMenu => win.overlay = Some(Overlay::TabMenu(tab_id)),
            Action::ReadOnly => {
                let Some(p) = self.panes.get_mut(&pane) else {
                    return Task::none();
                };
                p.read_only = !p.read_only;
                let text = if p.read_only {
                    "Read only: typing is off"
                } else {
                    "Typing is on"
                };
                self.toast(window, text);
            }
            Action::Reset | Action::ResetClear => {
                let Some(p) = self.panes.get_mut(&pane) else {
                    return Task::none();
                };
                p.to_bottom();
                p.select_none();
                if action == Action::Reset {
                    // Reset modes and attributes but keep what is on screen.
                    p.session.inject(b"\x1b[!p\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[?1004l\x1b[?1049l\x1b[?25h\x1b[0m\x1b(B\x1b[r\x1b[?7h\x1b[<99u");
                } else {
                    p.session.inject(b"\x1bc\x1b[3J");
                    // Ask the shell to draw its prompt again.
                    if !p.busy() {
                        p.session.write(b"\x0c".to_vec());
                    }
                }
            }
            Action::Details => {
                let rows = self.details(pane);
                if let Some(win) = self.windows.get_mut(&window) {
                    win.overlay = Some(Overlay::Details(rows));
                }
            }
            Action::Containers => {
                win.overlay = Some(Overlay::Containers(None));
                std::thread::spawn(move || send(Msg::Containers(window, containers::list())));
            }
            _ => {}
        }
        Task::none()
    }

    fn details(&self, id: PaneId) -> Vec<(String, String)> {
        let Some(p) = self.panes.get(&id) else {
            return Vec::new();
        };
        let (cols, rows) = p.session.size();
        let folder = p
            .session
            .front_cwd()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        let mut out = vec![
            ("Profile".to_string(), p.profile.clone()),
            ("Folder".to_string(), folder),
            (
                "Program".to_string(),
                if p.running.name.is_empty() {
                    "Shell".into()
                } else {
                    p.running.name.clone()
                },
            ),
            (
                "Process".to_string(),
                p.session.foreground().unwrap_or(p.session.pid).to_string(),
            ),
            ("Shell process".to_string(), p.session.pid.to_string()),
            ("Size".to_string(), format!("{cols} × {rows}")),
            ("History".to_string(), format!("{} lines", p.history())),
        ];
        if let Some(c) = &p.container {
            out.push((
                "Container".into(),
                format!("{} ({})", c.name, c.engine.program()),
            ));
        }
        out
    }

    /// Move a tab, with everything running in it, to a window of its own.
    fn detach(&mut self, window: window::Id, tab: TabId) -> Task<Msg> {
        let Some(win) = self.windows.get_mut(&window) else {
            return Task::none();
        };
        if win.tabs.list.len() < 2 {
            return Task::none();
        }
        let Some(i) = win.tabs.index_of(tab) else {
            return Task::none();
        };
        let size = win.size;
        let Some(moved) = win.tabs.remove(i) else {
            return Task::none();
        };
        let (new, task) = self.create_window(Some(size), &Request::default());
        if let Some(w) = self.windows.get_mut(&new) {
            w.tabs.add(moved, false);
        }
        self.refresh_window(window);
        self.refresh_window(new);
        self.save_session();
        task
    }

    fn ui_event(&mut self, window: window::Id, event: UiEvent) -> Task<Msg> {
        let Some(win) = self.windows.get_mut(&window) else {
            return Task::none();
        };
        let pane = win.tabs.current().map(|t| t.focus);
        match event {
            UiEvent::Block => {}
            UiEvent::Dismiss => {
                if win.overlay.take().is_none() && win.search {
                    win.search = false;
                    if let Some(p) = pane.and_then(|p| self.panes.get_mut(&p)) {
                        p.search.matches.clear();
                        p.search.query.text.clear();
                        p.search.error = None;
                    }
                    self.refresh_window(window);
                }
            }
            UiEvent::Confirm => match win.overlay.take() {
                Some(Overlay::Confirm { what, .. }) => return self.close(window, what),
                Some(Overlay::Paste { pane, text, .. }) => {
                    if let Some(p) = self.panes.get(&pane) {
                        let bracketed = p.mode().contains(TermMode::BRACKETED_PASTE);
                        self.type_in(pane, paste::encode(&text, bracketed));
                    }
                }
                other => win.overlay = other,
            },
            UiEvent::Input(text) => {
                if let Some(Overlay::Rename(_, name)) = &mut win.overlay {
                    *name = crate::filter::clean(&text);
                } else if let Some(p) = pane.and_then(|p| self.panes.get_mut(&p)) {
                    p.search.query.text = text;
                    p.run_search();
                    p.show_match();
                    if let Some(id) = pane {
                        self.refresh_pane(id);
                    }
                }
            }
            UiEvent::Submit => {
                if let Some(Overlay::Rename(tab, name)) = &win.overlay {
                    let (tab, name) = (*tab, name.trim().to_string());
                    if let Some(i) = win.tabs.index_of(tab) {
                        win.tabs.list[i].name = (!name.is_empty()).then_some(name);
                    }
                    win.overlay = None;
                    self.save_session();
                } else {
                    let back = !win.modifiers.shift();
                    return self.ui_event(
                        window,
                        if back {
                            UiEvent::FindPrevious
                        } else {
                            UiEvent::FindNext
                        },
                    );
                }
            }
            UiEvent::FindNext | UiEvent::FindPrevious => {
                if let Some(id) = pane {
                    let Some(p) = self.panes.get_mut(&id) else {
                        return Task::none();
                    };
                    p.step_search(matches!(event, UiEvent::FindPrevious));
                    self.refresh_pane(id);
                    return iced::widget::operation::focus(chrome::SEARCH_ID);
                }
            }
            UiEvent::ToggleCase | UiEvent::ToggleWord | UiEvent::ToggleRegex => {
                if let Some(id) = pane {
                    let Some(p) = self.panes.get_mut(&id) else {
                        return Task::none();
                    };
                    let q = &mut p.search.query;
                    match event {
                        UiEvent::ToggleCase => q.match_case = !q.match_case,
                        UiEvent::ToggleWord => q.whole_word = !q.whole_word,
                        _ => q.regex = !q.regex,
                    }
                    p.run_search();
                    p.show_match();
                    self.refresh_pane(id);
                    return iced::widget::operation::focus(chrome::SEARCH_ID);
                }
            }
            UiEvent::Act(action) => return self.act(window, action),
            UiEvent::TabAct(tab, action) => {
                win.overlay = None;
                if let Some(i) = win.tabs.index_of(tab) {
                    match action {
                        Action::CloseTab => return self.request_close(window, CloseWhat::Tab(tab)),
                        Action::CloseOtherTabs => {
                            return self.request_close(window, CloseWhat::Others(tab));
                        }
                        _ => {
                            win.tabs.select(i);
                            self.refresh_window(window);
                            return self.act(window, action);
                        }
                    }
                }
            }
            UiEvent::OpenProfile(name) => {
                win.overlay = None;
                let request = Request {
                    profile: Some(name),
                    ..Request::default()
                };
                self.new_tab(window, &request);
            }
            UiEvent::OpenContainer(c) => {
                win.overlay = None;
                let profile = pane.and_then(|p| self.panes.get(&p)).map_or_else(
                    || self.config.general.default_profile.clone(),
                    |p| p.profile.clone(),
                );
                let new = self.spawn(&profile, None, &[], Some(c));
                self.add_pane_tab(window, new);
            }
            UiEvent::Palette(name) => {
                let mut config = self.config.clone();
                let current = pane.and_then(|p| self.panes.get(&p)).map_or_else(
                    || config.general.default_profile.clone(),
                    |p| p.profile.clone(),
                );
                let current = config.profile(&current).name.clone();
                if let Some(p) = config.profiles.iter_mut().find(|p| p.name == current) {
                    p.palette = name;
                }
                self.set_config(config, true);
            }
            UiEvent::Theme(t) => {
                let mut config = self.config.clone();
                config.general.theme = t;
                self.set_config(config, true);
            }
            UiEvent::CopyLink(url) => {
                win.overlay = None;
                return clipboard::write(url);
            }
            UiEvent::OpenLink(url) => {
                win.overlay = None;
                self.open_link(window, &url);
            }
            UiEvent::Page(page) => {
                win.overlay = Some(Overlay::Prefs {
                    page,
                    capture: None,
                })
            }
            UiEvent::Set(config) => self.set_config(*config, true),
            UiEvent::Capture(action) => {
                win.overlay = Some(Overlay::Prefs {
                    page: chrome::Page::Shortcuts,
                    capture: action,
                });
            }
            UiEvent::Pick(i) => {
                win.tabs.select(i);
                win.overlay = None;
                self.refresh_window(window);
            }
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Msg> {
        let mut all = vec![
            Subscription::run(inbox),
            event::listen_with(events),
            window::close_requests().map(Msg::CloseRequested),
            window::close_events().map(Msg::Gone),
        ];
        // Frames are asked for only while something is scrolling.
        if self
            .panes
            .values()
            .any(|p| !matches!(p.glide, Glide::Still))
        {
            all.push(window::frames().map(|_| Msg::Animate));
        }
        let blinking = self.config.general.cursor_blink
            || (self.config.general.blink_text && self.panes.values().any(|p| p.blinks));
        if blinking {
            all.push(iced::time::every(Duration::from_millis(530)).map(|_| Msg::Blink));
        }
        Subscription::batch(all)
    }

    pub fn view(&self, window: window::Id) -> Element<'_, Msg> {
        // Clicks stay where they were made.
        nexus_ui::steady(chrome::view(self, window))
    }

    pub fn title(&self, window: window::Id) -> String {
        self.windows
            .get(&window)
            .and_then(|w| w.tabs.current())
            .map_or_else(
                || "Terminal".into(),
                |t| chrome::tab_title(self, t.id, window),
            )
    }
}

/// Named colours of the running kind, for tabs and the title line.
pub fn kind_color(kind: Kind) -> Option<iced::Color> {
    Some(match kind {
        Kind::Root => iced::Color::from_rgb8(0xC0, 0x3A, 0x2B),
        Kind::Ssh => iced::Color::from_rgb8(0x2C, 0x74, 0xBC),
        Kind::Container => iced::Color::from_rgb8(0x8A, 0x4F, 0xB0),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything that can still be on its way when its window or pane is gone.
    fn late(app: &mut App, w: window::Id, id: PaneId, tab: TabId) {
        let at = iced::Point::new(5.0, 5.0);
        let left = mouse::Button::Left;
        let mut all = vec![
            Msg::Modifiers(w, Modifiers::SHIFT),
            Msg::Commit(id, "x".into()),
            Msg::Pasted(id, Some("a\nb".into())),
            Msg::Pasted(id, Some("a".into())),
            Msg::Later(Later::Flash(id)),
            Msg::Later(Later::Toast(w, 1)),
            Msg::Containers(w, Vec::new()),
            Msg::Opened(w),
            Msg::CloseRequested(w),
            Msg::Gone(w),
            Msg::Resized(w, Size::new(400.0, 300.0)),
            Msg::Scale(w, 2.0),
            Msg::Focus(w, true),
            Msg::Focus(w, false),
            Msg::FileDropped(w, "/tmp/a b".into()),
            Msg::Surface(w, Some(1)),
            Msg::Drag(Drag::Over { window: 1, x: 5.0, y: 90.0 }),
            Msg::Drag(Drag::Drop {
                window: 1,
                x: 5.0,
                y: 90.0,
                uris: b"file:///tmp/a".to_vec(),
                action: nexus_exchange::Action::Copy,
            }),
            Msg::Drag(Drag::Leave),
            Msg::Animate,
            Msg::Blink,
            Msg::Key {
                window: w,
                key: Key::Named(Named::Enter),
                modified: Key::Named(Named::Enter),
                text: None,
                modifiers: Modifiers::empty(),
                repeat: false,
                captured: false,
            },
        ];
        for act in [
            Act::Sized(Size::new(300.0, 200.0)),
            Act::Down(left, at),
            Act::Down(mouse::Button::Right, at),
            Act::Down(mouse::Button::Middle, at),
            Act::Move(at, true),
            Act::Up(left, at),
            Act::Left,
            Act::Wheel(1.0),
            Act::Pan(4.0),
        ] {
            all.push(Msg::Pane(id, act));
        }
        for note in [
            Note::Output,
            Note::Bell,
            Note::Title(Some("late".into())),
            Note::Notify {
                title: "t".into(),
                body: "b".into(),
            },
            Note::CommandStart,
            Note::CommandEnd(Some(1)),
            Note::Running(Running::default()),
            Note::Exited(Some(0)),
        ] {
            all.push(Msg::Note(id, note));
        }
        for action in crate::shortcuts::ACTIONS.iter().map(|a| a.0) {
            all.push(Msg::Do(w, action));
            all.push(Msg::Ui(w, UiEvent::TabAct(tab, action)));
        }
        for event in [
            TabEvent::Select(tab),
            TabEvent::Close(tab),
            TabEvent::Menu(tab),
            TabEvent::New,
            TabEvent::Drag,
            TabEvent::Maximize,
            TabEvent::Minimize,
            TabEvent::CloseWindow,
        ] {
            all.push(Msg::Tab(w, event));
        }
        for event in [
            UiEvent::Dismiss,
            UiEvent::Confirm,
            UiEvent::Input("x".into()),
            UiEvent::Submit,
            UiEvent::ToggleCase,
            UiEvent::FindNext,
            UiEvent::Palette("Nord".into()),
            UiEvent::Pick(3),
            UiEvent::Capture(None),
        ] {
            all.push(Msg::Ui(w, event));
        }
        for msg in all {
            let _ = app.update(msg);
        }
    }

    #[test]
    fn late_messages_for_closed_panes_and_windows_are_ignored() {
        let (mut app, _) = App::boot();
        app.config.general.restore_session = false;
        app.config.general.confirm_close = false;
        let first = app.windows.keys().next().copied();
        let w = match first {
            Some(w) => w,
            None => {
                let _ = app.open_window(&Request::default());
                *app.windows.keys().next().expect("a window")
            }
        };
        // A second window keeps the app alive while the first one goes.
        let _ = app.open_window(&Request::default());
        let _ = app.act(w, Action::SplitRight);
        let (tab, pane) = {
            let t = app.windows[&w].tabs.current().expect("a tab");
            (t.id, t.focus)
        };

        // A closed pane in a window that is still there.
        let _ = app.close(w, CloseWhat::Pane(pane));
        assert!(!app.panes.contains_key(&pane));
        late(&mut app, window::Id::unique(), pane, tab);
        for act in [
            Act::Down(mouse::Button::Left, iced::Point::ORIGIN),
            Act::Left,
        ] {
            let _ = app.update(Msg::Pane(pane, act));
        }
        let _ = app.update(Msg::Note(pane, Note::Exited(Some(1))));
        assert!(app.windows.contains_key(&w));

        // A closed window, with what it held.
        let held: Vec<(TabId, PaneId)> = app.windows[&w]
            .tabs
            .list
            .iter()
            .map(|t| (t.id, t.focus))
            .collect();
        let _ = app.close_window(w);
        assert!(!app.windows.contains_key(&w));
        let windows = app.windows.len();
        for (tab, pane) in held {
            late(&mut app, w, pane, tab);
        }
        assert_eq!(app.windows.len(), windows);
    }
}
