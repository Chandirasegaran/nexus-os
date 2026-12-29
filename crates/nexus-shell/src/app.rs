//! The state of the shell and what happens to it.

use crate::toolkit;
use crate::tray::Then;
use crate::{
    apps::{self, Catalogue, Click, Task},
    bar::{self, Pointer},
    clipboard::{Content, History},
    clock, desktop,
    effect::Effect,
    ext::{self, Ext},
    flyouts::{self, Input, Kind, Panel, Press, Room, quick},
    index, link, marks,
    notice::{self, Notice, Pill},
    osk, screens, search,
    session::{self, Verb},
    status,
    surfaces::{self, Role},
    sys::{self, Cmd, Sys},
    topbar, wayland,
};
use iced::{
    Alignment, Element, Event, Length, Subscription, Task as Do,
    keyboard::{self, Key, Modifiers, key::Named},
    mouse,
    widget::{Space, column, container, mouse_area, row, text},
    window,
};
use iced_layershell::{
    actions::ActionCallback,
    build_pattern::daemon,
    reexport::{KeyboardInteractivity, NewLayerShellSettings},
    settings::{LayerShellSettings, Settings as LayerSettings, StartMode},
    to_layer_message,
};
use nexus_config::Settings;
use nexus_ipc::{Event as Compositor, OutputInfo, Rect, Request, WindowInfo};
use nexus_notifications::{self as notes, Center, Note, Urgency};
use nexus_system::{Update, audio, boost, keyboard as keylight, media, network, power, sounds};
use nexus_ui::{Ui, glyph, icons::Icons, motion::Appear, status::Cell};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{Duration, Instant},
};

/// What the panels and bars show.
pub struct Data {
    pub settings: Settings,
    pub ui: Ui,
    pub apps: Catalogue,
    pub icons: Icons,
    pub maps: topbar::Maps,
    pub windows: Vec<WindowInfo>,
    pub outputs: Vec<OutputInfo>,
    pub last_focused: Option<u64>,
    pub notes: Center,
    /// An update waits: a dot on Settings, and the power menu offers it.
    pub update_waiting: bool,
    pub clips: History,
    pub sys: Sys,
    pub status: status::Status,
    pub screens: screens::Screens,
    /// The night light's colour temperature now; 0 is off.
    pub night_kelvin: u32,
    /// The window manager was told to show the screens grey.
    pub night_grey: bool,
    pub marks: marks::Marks,
    pub cast: crate::cast::View,
    pub tray: crate::tray::Tray,
    pub now: chrono::DateTime<chrono::Local>,
    pub home: PathBuf,
    /// The output whose search box has its panel open.
    pub searching: Option<String>,
    pub forecast: Option<nexus_forecast::Forecast>,
    pub layout: String,
    pub osk_open: bool,
    pub guarded: bool,
    index: index::Shared,
}

impl Data {
    pub fn time(&self) -> String {
        let format = if self.settings.clock.h24 {
            "%H:%M"
        } else {
            "%-I:%M %P"
        };
        self.now.format(format).to_string()
    }

    pub fn tasks(&self) -> Vec<Task> {
        apps::tasks(&self.apps, &self.settings.taskbar.pins, &self.windows)
    }

    pub fn indexed(&self) -> usize {
        self.index.read().map_or(0, |i| i.len())
    }

    pub fn search(&self, query: &str) -> Vec<search::Hit> {
        let index = self.index.read().ok();
        search::results(
            query,
            &search::Context {
                apps: &self.apps,
                index: index.as_deref(),
                home: &self.home,
                dark: self.settings.appearance.dark,
                dnd: self.settings.notifications.do_not_disturb,
                settings_app: apps::in_path("nexus-settings"),
                running: self
                    .windows
                    .iter()
                    .filter_map(|w| self.apps.of_window(&w.app_id))
                    .map(|a| a.id.clone())
                    .collect(),
            },
        )
    }

    /// `$XDG_DATA_HOME`.
    pub fn data_home(&self) -> PathBuf {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| self.home.join(".local/share"))
    }

    fn output(&self, name: &str) -> Option<&OutputInfo> {
        self.outputs.iter().find(|o| o.name == name)
    }

    fn learn_icons(&mut self) {
        for app in &self.apps.apps {
            self.icons.learn(&app.id, &app.entry.icon);
        }
        for w in &self.windows {
            let id = self
                .apps
                .of_window(&w.app_id)
                .map_or_else(|| w.app_id.clone(), |a| a.id.clone());
            self.icons.learn(&id, &w.app_id);
        }
    }

    fn reload_apps(&mut self) {
        self.apps = Catalogue::load(&nexus_launcher::data_dirs());
        self.learn_icons();
    }
}

/// What makes a surface; a change of these means making it again.
type Shape = (u32, u32);

struct Surface {
    id: window::Id,
    role: Role,
    output: String,
    shape: Shape,
}

struct Open {
    id: window::Id,
    kind: Kind,
    output: String,
    panel: Box<dyn Panel>,
    appear: Appear,
    /// Frames left in which to give the text field the keyboard.
    focusing: u8,
    /// What was typed while the field did not show it yet.
    early: Option<Early>,
    /// When it was asked for, until its first picture is timed.
    asked: Option<Instant>,
}

/// The text size where none is given.
pub const TEXT: f32 = 14.0;
/// Between a toast's edge and its card.
const TOAST_EDGE: f32 = 6.0;

struct Toast {
    serial: u32,
    note: u32,
}

struct Preview {
    id: window::Id,
    task: String,
    output: String,
    /// The windows it has a card for.
    windows: Vec<u64>,
    /// How wide each card is.
    card: f32,
}

/// What a key handled by the firmware changes.
struct Watched {
    brightness: Option<u8>,
    microphone: Option<(String, bool)>,
    airplane: Option<(bool, bool, bool)>,
}

/// The notice a change from outside asks for.
fn outside(before: &Watched, now: &Watched) -> Option<Notice> {
    if let (Some(a), Some(b)) = (before.brightness, now.brightness)
        && a != b
    {
        return Some(Notice::Brightness(None));
    }
    if let (Some(a), Some(b)) = (&before.microphone, &now.microphone)
        && a.0 == b.0
        && a.1 != b.1
    {
        return Some(Notice::Microphone(b.1));
    }
    match (before.airplane, now.airplane) {
        // Not when a service has just come or gone.
        (Some(a), Some(b)) if (a.0, a.1) == (b.0, b.1) && a.2 != b.2 => Some(Notice::Airplane(b.2)),
        _ => None,
    }
}

pub struct Shell {
    data: Data,
    /// The page over an app past its limit.
    limit: crate::limit::Limit,
    surfaces: Vec<Surface>,
    flyout: Option<Open>,
    /// A panel on its way out, and its number.
    leaving: Option<(Open, u64)>,
    left: u64,
    toasts: Vec<Toast>,
    /// Messages of the apps chosen for focus, until it ends.
    held: Vec<Note>,
    toast_surface: Option<(window::Id, u32)>,
    next_toast: u32,
    osd: Option<Pill>,
    preview: Option<Preview>,
    /// The accent that suits the wallpaper.
    tone: Option<shell_core::theme::Color>,
    osk: Option<osk::DesktopOsk>,
    server: Option<notes::Server>,
    memory: Option<nexus_memory::Watcher>,
    /// What is paused because memory is full.
    paused: Option<nexus_memory::Target>,
    wayland: Option<wayland::Handle>,
    /// The windows last told of; `None` before the first time.
    seen_windows: Option<HashSet<u64>>,
    hovered: Option<(String, String)>,
    pressed: Option<String>,
    dragged: bool,
    hover_serial: u64,
    /// The auto-hidden bar that is out, by output.
    revealed: Option<String>,
    bar_focus: Option<(Role, window::Id, usize)>,
    icon_rects: HashMap<String, Rect>,
    weather_tried: Option<std::time::Instant>,
    /// The night light was turned off by hand during its scheduled time.
    night_skip: bool,
    /// What dark mode by time last asked for.
    theme_time: Option<bool>,
    /// The flash in place of a sound.
    flash: Option<(window::Id, u64)>,
    countdown: u64,
    /// The last context told to the sound rules.
    quiet: Option<sounds::Context>,
}

#[to_layer_message(multi)]
#[derive(Debug, Clone)]
pub enum Message {
    Ext(Ext),
    Minute,
    Do(Effect),
    Input(Input),
    /// Open (or close) a panel from a bar on this output.
    Open(String, Kind),
    CloseFlyout,
    /// Right click on an empty place of this output's top bar.
    TopBarMenu(String),
    TaskBarMenu(String),
    Pointer(String, Pointer),
    PreviewKeep,
    Key(window::Id, Key, Modifiers, iced::event::Status),
    CursorIn(window::Id),
    CursorOut(window::Id),
    Released,
    /// A button or finger went down.
    Pressed,
    /// This window was drawn.
    Frame(window::Id),
    /// The pointer is on a workspace map (output, index), or has left.
    Map(Option<(String, usize)>),
    Sys(sys::Msg),
    Marks(marks::Msg),
    Tray(crate::tray::Msg),
    Osk(osk::Msg),
    Limit(crate::limit::Msg),
    /// A click that must go no further.
    Ignore,
    /// The next picture of a moving status icon.
    Animate,
    /// The playing song's position has moved on.
    Position,
}

fn listen(event: Event, status: iced::event::Status, id: window::Id) -> Option<Message> {
    match event {
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
            Some(Message::Key(id, key, modifiers, status))
        }
        Event::Mouse(mouse::Event::CursorEntered) => Some(Message::CursorIn(id)),
        Event::Mouse(mouse::Event::CursorLeft) => Some(Message::CursorOut(id)),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        | Event::Touch(iced::touch::Event::FingerPressed { .. }) => Some(Message::Pressed),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
        | Event::Touch(iced::touch::Event::FingerLifted { .. }) => Some(Message::Released),
        _ => None,
    }
}

/// How long after an early letter the field may still show less than we hold.
const STALE: Duration = Duration::from_millis(150);

/// A field that has just got the keyboard may still show less than was typed,
/// with its cursor anywhere in it, and answers with that plus the new letter.
struct Early {
    /// What has really been typed.
    held: String,
    /// What the field last answered.
    field: String,
    at: Instant,
}

impl Default for Early {
    fn default() -> Self {
        Early {
            held: String::new(),
            field: String::new(),
            at: Instant::now(),
        }
    }
}

impl Early {
    /// The one letter `typed` adds to what the field showed: an old part of
    /// what we hold, or its own last answer. `None` when it is something else,
    /// such as a letter taken away.
    fn news(&mut self, typed: &str) -> Option<char> {
        let found = typed.char_indices().find_map(|(at, c)| {
            let rest = format!("{}{}", &typed[..at], &typed[at + c.len_utf8()..]);
            (self.held.starts_with(&rest) || rest == self.field).then_some(c)
        });
        self.field = typed.to_owned();
        found
    }
}

const CARD_PAD: f32 = 8.0;
const CARD_GAP: f32 = 8.0;
const CARD_TITLE: f32 = 30.0;
const CARD_PICTURE: f32 = 120.0;
const CARD_WIDTH: f32 = 200.0;

/// The preview surface for `windows` cards on a screen `room` wide, and how
/// wide each card is. Without a window it only says the app's name.
fn preview_size(windows: usize, room: f32) -> (u32, u32, f32) {
    if windows == 0 {
        return (260, 52, 0.0);
    }
    let n = windows as f32;
    let fit = (room - 16.0 - 2.0 * CARD_PAD - (n - 1.0) * CARD_GAP) / n;
    let card = fit.min(CARD_WIDTH).floor();
    let width = 2.0 * CARD_PAD + n * card + (n - 1.0) * CARD_GAP;
    let height = 2.0 * CARD_PAD + CARD_TITLE + CARD_GAP / 2.0 + CARD_PICTURE;
    (width as u32, height as u32, card)
}

/// Where the picture of card `n` lies inside the surface.
fn picture_place(n: usize, card: f32) -> Rect {
    Rect {
        x: (CARD_PAD + n as f32 * (card + CARD_GAP)) as i32,
        y: (CARD_PAD + CARD_TITLE + CARD_GAP / 2.0) as i32,
        w: card as i32,
        h: CARD_PICTURE as i32,
    }
}

/// The character of a key that no text field took, while one is still on its
/// way to the keyboard. A taken one is in the field already: adding it again
/// is how "test" became "teest".
fn early(key: &Key, modifiers: Modifiers, status: iced::event::Status) -> Option<String> {
    if status == iced::event::Status::Captured
        || modifiers.control()
        || modifiers.alt()
        || modifiers.logo()
    {
        return None;
    }
    match key {
        Key::Character(c) => Some(c.to_string()),
        Key::Named(Named::Space) => Some(" ".into()),
        _ => None,
    }
}

fn drawn(event: Event, _: iced::event::Status, id: window::Id) -> Option<Message> {
    matches!(event, Event::Window(window::Event::RedrawRequested(_))).then_some(Message::Frame(id))
}

pub(crate) fn open_surface(settings: NewLayerShellSettings) -> (window::Id, Do<Message>) {
    let id = window::Id::unique();
    (id, Do::done(Message::NewLayerShell { settings, id }))
}

pub(crate) fn close_surface(id: window::Id) -> Do<Message> {
    Do::done(Message::RemoveWindow(id))
}

/// Written by the update notifier and the Update page (nexus-appd::update).
pub fn update_waits() -> bool {
    std::env::var_os("XDG_RUNTIME_DIR")
        .is_some_and(|d| std::path::Path::new(&d).join("nexus-update").exists())
}

/// The notice that offers face unlock. Below the ids of [`Shell::say`].
const FACE_NOTE: u32 = u32::MAX / 2;

/// Where it is noted that face unlock was offered to this account.
fn face_offered() -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join("face-offered"))
}

/// At the first sign-in of an account on a computer that can do face unlock,
/// offer to set it up. Without a model the service says there is no camera.
fn offer_face() {
    if face_offered().is_none_or(|marker| marker.exists()) {
        return;
    }
    std::thread::spawn(move || {
        use nexus_auth::{face, user};
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let Some(me) = user::current(&passwd) else {
            return;
        };
        let status = face::status(std::path::Path::new(face::SOCKET), &me.name);
        if status.camera == face::Camera::Infrared && !status.enrolled {
            ext::send(Ext::OfferFace);
        }
    });
}

/// Note who sends messages, so that Settings can offer to quiet each.
/// How many messages are kept aside during focus.
const HELD: usize = 50;

/// The programs that have sent a message.
pub(crate) fn senders() -> Vec<String> {
    nexus_config::data_dir()
        .and_then(|d| std::fs::read_to_string(d.join("notification-apps.json")).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn remember_sender(app: &str) {
    const MOST: usize = 60;
    if app.is_empty() || app == "NexusOS" || app.len() > 100 {
        return;
    }
    let Some(path) = nexus_config::data_dir().map(|d| d.join("notification-apps.json")) else {
        return;
    };
    let mut all: Vec<String> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if all.len() >= MOST || all.iter().any(|a| a == app) {
        return;
    }
    all.push(app.to_owned());
    if let Ok(text) = serde_json::to_string(&all) {
        let _ = nexus_config::write_atomic(&path, text.as_bytes());
    }
}

fn save(settings: &Settings) {
    if let Err(err) = nexus_config::save(settings) {
        ext::send(Ext::Say {
            title: "Cannot save settings".into(),
            body: err.to_string(),
        });
    }
}

fn start_program(words: &[String]) {
    if let Err(err) = apps::spawn(words) {
        ext::send(Ext::Say {
            title: format!("Cannot start {}", words.first().map_or("", String::as_str)),
            body: err.to_string(),
        });
    }
}

/// Type into the app that has the keyboard, once our panel has given it up.
fn wtype(words: Vec<String>) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        // It reads its words by the locale, and an emoji is none in "C".
        let done = std::process::Command::new("wtype")
            .env("LC_ALL", "C.UTF-8")
            .args(words)
            .status();
        if !done.is_ok_and(|s| s.success()) {
            ext::send(Ext::Say {
                title: "Cannot type into the app".into(),
                body: "It is on the clipboard; paste it with Ctrl+V.".into(),
            });
        }
    });
}

fn clip_dir() -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join("clipboard"))
}

impl Shell {
    fn boot() -> (Self, Do<Message>) {
        let loaded = nexus_config::load();
        for warning in &loaded.warnings {
            ext::send(Ext::Say {
                title: "Settings".into(),
                body: warning.clone(),
            });
        }
        let settings = loaded.settings;
        let home = std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from);
        let mut clips = History::default();
        if let Some(dir) = clip_dir() {
            clips.load(&dir);
        }
        let mut data = Data {
            ui: Ui::new(&settings.appearance),
            apps: Catalogue::load(&nexus_launcher::data_dirs()),
            icons: Icons::default(),
            maps: topbar::Maps::default(),
            windows: Vec::new(),
            outputs: Vec::new(),
            last_focused: None,
            notes: Center::default(),
            update_waiting: update_waits(),
            clips,
            sys: Sys::default(),
            status: status::Status::default(),
            screens: screens::Screens::default(),
            night_kelvin: 0,
            night_grey: false,
            marks: marks::Marks::default(),
            cast: Default::default(),
            tray: Default::default(),
            now: chrono::Local::now(),
            forecast: nexus_forecast::glance(),
            index: index::start(home.clone(), || ext::send(Ext::IndexChanged)),
            searching: None,
            layout: String::new(),
            osk_open: false,
            guarded: false,
            home,
            settings,
        };
        data.icons.set_dark(data.settings.appearance.dark);
        data.learn_icons();
        let wayland = wayland::start(
            data.settings.wallpaper.clone(),
            data.settings.clipboard.history,
        )
        .map_err(|e| eprintln!("nexus-shell: no wallpaper or clipboard: {e}"))
        .ok();
        link::start();
        data.tray.start(&data.settings);
        std::thread::spawn(|| match notes::serve(|r| ext::send(Ext::Notice(r))) {
            Ok(server) => ext::send(Ext::NotifyReady(server)),
            Err(err) => eprintln!("nexus-shell: no notifications: {err}"),
        });
        if let Some(root) = nexus_agenda::store::root()
            && let Err(err) = nexus_agenda::watch(vec![root], || ext::send(Ext::AgendaChanged))
        {
            eprintln!("nexus-shell: cannot watch the calendars: {err}");
        }
        if let Err(err) = nexus_config::watch(|| ext::send(Ext::SettingsChanged)) {
            eprintln!("nexus-shell: settings changes are not noticed: {err}");
        }
        let mut shell = Self {
            data,
            surfaces: Vec::new(),
            flyout: None,
            leaving: None,
            left: 0,
            toasts: Vec::new(),
            held: Vec::new(),
            toast_surface: None,
            next_toast: 0,
            osd: None,
            preview: None,
            tone: None,
            osk: None,
            limit: Default::default(),
            server: None,
            memory: crate::memory::watch(),
            paused: None,
            wayland,
            seen_windows: None,
            hovered: None,
            pressed: None,
            dragged: false,
            hover_serial: 0,
            revealed: None,
            bar_focus: None,
            icon_rects: HashMap::new(),
            weather_tried: None,
            night_skip: false,
            theme_time: None,
            flash: None,
            countdown: 0,
            quiet: None,
        };
        shell.outputs_changed(link::outputs());
        shell.data.sys.hotspot_settings();
        shell.start_sounds();
        offer_face();
        toolkit::follow();
        session::start_colours();
        shell.night();
        // Before the first picture, so that it is drawn in the right colours.
        let theme = shell.theme_by_time();
        // Before the first frame: the intro grows out of the Start button.
        shell.announce_icons();
        shell.fetch_weather();
        marks::Marks::watch();
        crate::cast::watch();
        let focus = shell.focus();
        let task = Do::batch([theme, focus, shell.sync_surfaces()]);
        (shell, task)
    }

    /// Take in the compositor's list of monitors.
    fn outputs_changed(&mut self, all: Vec<OutputInfo>) {
        let pending = self.data.screens.deadline().is_some();
        if let Some(request) = self.data.screens.update(&all)
            && let Err(err) = link::request(&request)
        {
            eprintln!("nexus-shell: the remembered screen layout: {err}");
        }
        if pending && self.data.screens.deadline().is_none() {
            self.countdown += 1;
        }
        let names = |list: &[OutputInfo]| list.iter().map(|o| o.name.clone()).collect::<Vec<_>>();
        let before = names(&self.data.outputs);
        self.data.outputs = all.into_iter().filter(OutputInfo::shows_desktop).collect();
        // Ask a monitor that appears for its brightness, once.
        if names(&self.data.outputs) != before
            && self.data.outputs.iter().any(|o| !sys::internal(&o.name))
        {
            sys::send(Cmd::Power(power::Command::DetectMonitors));
        }
    }

    fn sound_context(&mut self) {
        let hour = chrono::Timelike::hour(&chrono::Local::now());
        let context = sounds::Context {
            do_not_disturb: self.data.settings.notifications.do_not_disturb
                || self.data.settings.wellbeing.evening_at(
                    chrono::Timelike::hour(&chrono::Local::now()) * 60
                        + chrono::Timelike::minute(&chrono::Local::now()),
                )
                || self
                    .data
                    .settings
                    .wellbeing
                    .focus_left(chrono::Local::now().timestamp())
                    .is_some(),
            fullscreen_game: self
                .data
                .windows
                .iter()
                .any(|w| w.focused && w.state == "fullscreen"),
            recording: self.data.marks.recording().is_some(),
            night: !(7..22).contains(&hour),
        };
        if self.quiet != Some(context) {
            self.quiet = Some(context);
            if let Err(err) = sounds::set_context(context) {
                eprintln!("nexus-shell: sound rules: {err}");
            }
        }
    }

    /// Follow the services' events, and greet once for each sign-in: not
    /// again when the shell is started anew.
    fn start_sounds(&mut self) {
        self.sound_context();
        sys::follow_sounds();
        let session = std::env::var("XDG_SESSION_ID").unwrap_or_default();
        let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
            return;
        };
        let marker = PathBuf::from(dir).join(format!("nexus/startup-played-{session}"));
        if let Some(parent) = marker.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let first = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
            .is_ok();
        if first {
            std::thread::spawn(|| {
                let outcome = sys::effects().play(sounds::Event::Startup);
                if std::env::var_os("NEXUS_DEBUG_SEARCH").is_some() {
                    eprintln!("nexus-shell: start-up sound: {outcome:?}");
                }
            });
        }
    }

    /// Warm the screens, or stop, as the settings and the clock say.
    fn night(&mut self) {
        let n = &self.data.settings.night_light;
        let time = chrono::Local::now();
        let minutes = chrono::Timelike::hour(&time) * 60 + chrono::Timelike::minute(&time);
        let scheduled =
            n.in_schedule(minutes) || self.data.settings.wellbeing.evening_at(minutes);
        // Turned off by hand: only until the schedule's time is over.
        self.night_skip &= scheduled;
        let kelvin = if n.on || (scheduled && !self.night_skip) {
            n.temperature.clamp(2500, 6000)
        } else {
            0
        };
        let grey = self.data.settings.wellbeing.grey_at(minutes);
        if kelvin != self.data.night_kelvin || grey != self.data.night_grey {
            self.data.night_kelvin = kelvin;
            self.data.night_grey = grey;
            link::send(&Request::NightLight { kelvin, grey });
        }
    }

    fn update_status(&mut self) {
        let looks = status::looks(&self.data.sys);
        let reduce = nexus_ui::motion::policy(self.data.settings.appearance.reduce_motion)
            != nexus_motion::Policy::Full;
        self.data.status.update(looks, reduce, Instant::now());
    }

    /// One second of the countdown of a new screen layout.
    fn count(&mut self) {
        self.countdown += 1;
        ext::after(1000, Ext::Countdown(self.countdown));
    }

    fn keep(&mut self, keep: bool) -> Do<Message> {
        self.countdown += 1;
        if keep {
            self.data.screens.keep();
        } else if let Some(request) = self.data.screens.revert()
            && let Err(err) = link::request(&request)
        {
            eprintln!("nexus-shell: cannot go back to the old screens: {err}");
        }
        match self.flyout.as_ref().map(|f| &f.kind) {
            Some(Kind::Keep) => self.close_flyout(),
            _ => Do::none(),
        }
    }

    fn project(&mut self, projection: nexus_system::screens::Projection) -> Do<Message> {
        let closed = self.close_flyout();
        let Some(request) = self.data.screens.choose(projection, Instant::now()) else {
            return closed;
        };
        if let Err(err) = link::request(&request) {
            self.data.screens.refused();
            let say = self.say("The screens could not be changed", &err);
            return Do::batch([closed, say]);
        }
        self.count();
        // The question is asked once the new list of screens has arrived.
        closed
    }

    /// Keep the question on a screen that is lit.
    fn ask_to_keep(&mut self) -> Do<Message> {
        if self.data.screens.deadline().is_none() {
            return Do::none();
        }
        let shown = self
            .flyout
            .as_ref()
            .is_some_and(|f| matches!(f.kind, Kind::Keep) && self.data.output(&f.output).is_some());
        if shown {
            return Do::none();
        }
        let Some(output) = self.data.outputs.first().map(|o| o.name.clone()) else {
            return Do::none();
        };
        self.open(output, Kind::Keep)
    }

    fn say(&mut self, title: &str, body: &str) -> Do<Message> {
        self.next_toast += 1;
        // Far above the ids the notification server hands out.
        let id = u32::MAX - self.next_toast;
        self.notify(Note::new(id, "NexusOS", title, body))
    }

    /// News from a system service.
    fn system(&mut self, msg: sys::Msg) -> Do<Message> {
        let field = self.flyout.as_ref().and_then(|f| f.panel.field());
        let before = self.watched();
        let event = self.data.sys.take(msg);
        self.update_status();
        let mut tasks = Vec::new();
        tasks.extend(self.changed_elsewhere(before));
        // Told later, when the screen is no longer shared.
        if !self.data.marks.screen_is_seen() {
            for (name, percent) in self.data.sys.newly_low() {
                tasks.push(self.say(&format!("{name}: battery low"), &format!("{percent}% left.")));
            }
        }
        match event {
            // A device asks to pair: show the question.
            Some(sys::Msg::Bluetooth(_))
                if !matches!(self.flyout.as_ref().map(|f| &f.kind), Some(Kind::Quick)) =>
            {
                let here = self.here();
                tasks.push(self.open(here, Kind::Quick));
            }
            Some(sys::Msg::Power(Update::Event(power::Event::Warning { percent, .. }))) => {
                tasks.push(self.say("Battery low", &format!("{percent}% left. Plug in soon.")));
            }
            Some(sys::Msg::Power(Update::Event(
                e @ (power::Event::ChargerIn | power::Event::ChargerOut),
            ))) => {
                let plugged = matches!(e, power::Event::ChargerIn);
                tasks.push(self.show_notice(Notice::Charger(plugged)));
            }
            Some(sys::Msg::Power(Update::Event(power::Event::KeyboardLight {
                level,
                max,
                auto,
            }))) => {
                let words = keylight::name(level, max, auto);
                tasks.push(self.show_notice(Notice::KeyboardLight(words)));
            }
            Some(sys::Msg::Power(Update::Event(power::Event::Failed { message }))) => {
                eprintln!("nexus-shell: power: {message}");
            }
            Some(sys::Msg::Privacy(Update::Event(nexus_system::privacy::Event::Failed {
                message,
            }))) => {
                tasks.push(self.say("Privacy switch", &message));
            }
            _ => {}
        }
        self.refresh_flyout();
        if let Some(open) = &mut self.flyout
            && open.panel.field() != field
        {
            open.focusing = 4;
        }
        if let Some(pill) = &mut self.osd {
            pill.follow(&self.data);
            pill.announce(&self.data);
        }
        Do::batch(tasks)
    }

    /// What a key that the firmware handles itself would change.
    fn watched(&self) -> Watched {
        let sys = &self.data.sys;
        let (n, b) = (sys.network.available, sys.bluetooth.available);
        Watched {
            // Ours to change while a goal is pending.
            brightness: sys
                .power
                .brightness
                .filter(|_| sys.brightness_goal.is_none()),
            microphone: sys.microphone().map(|d| (d.name.clone(), d.muted)),
            airplane: (n || b).then(|| (n, b, sys.airplane())),
        }
    }

    /// Say what changed from outside, but not what was done in the open panel.
    fn changed_elsewhere(&mut self, before: Watched) -> Option<Do<Message>> {
        if matches!(self.flyout.as_ref().map(|f| &f.kind), Some(Kind::Quick)) {
            return None;
        }
        let notice = outside(&before, &self.watched())?;
        Some(self.show_notice(notice))
    }

    /// The screen a brightness key changes: the one the pointer is on.
    fn dimmed(&self, output: Option<&str>) -> Option<sys::Screen> {
        let screens = self.data.sys.screens();
        let under = output.filter(|o| !sys::internal(o)).and_then(|name| {
            let model = self.data.output(name).map_or("", |o| o.model.as_str());
            screens.iter().find(|s| {
                s.display.is_some()
                    && (s.output.as_deref() == Some(name)
                        || s.output.is_none() && !model.is_empty() && s.name.contains(model))
            })
        });
        under.or_else(|| screens.first()).cloned()
    }

    /// A key of the sound, brightness, music or airplane sort.
    fn hardware_key(&mut self, name: &str, output: Option<&str>) -> Option<Do<Message>> {
        let task = match name {
            "volume-up" | "volume-down" => {
                let delta: i32 = if name == "volume-up" { 5 } else { -5 };
                let now = self
                    .data
                    .sys
                    .speaker()
                    .map(|d| i32::try_from(d.volume).unwrap_or(100));
                sys::send(Cmd::Audio(audio::Command::Step {
                    input: false,
                    delta,
                }));
                let task = self.show_notice(Notice::Volume);
                if let (Some(pill), Some(now)) = (&mut self.osd, now) {
                    let next = now + delta;
                    pill.aim(f64::from(next) / 100.0, Some(false));
                    if (next > 100 && now >= 100) || (next < 0 && now <= 0) {
                        pill.bump(delta > 0);
                    }
                }
                task
            }
            "volume-mute" => {
                let muted = self.data.sys.speaker().map(|d| !d.muted);
                sys::send(Cmd::Audio(audio::Command::ToggleMute { input: false }));
                let task = self.show_notice(Notice::Volume);
                if let (Some(pill), Some(muted)) = (&mut self.osd, muted) {
                    let level = notice::level(&Notice::Volume, &self.data).0;
                    pill.aim(level, Some(muted));
                }
                task
            }
            "volume-mic-mute" => {
                let Some(muted) = self.data.sys.microphone().map(|d| !d.muted) else {
                    return Some(Do::none());
                };
                sys::send(Cmd::Audio(audio::Command::ToggleMute { input: true }));
                self.show_notice(Notice::Microphone(muted))
            }
            "brightness-up" | "brightness-down" => {
                // Nothing to dim: say nothing.
                let screen = self.dimmed(output)?;
                let low = u8::from(screen.display.is_none());
                let next = if name == "brightness-up" {
                    screen.percent.saturating_add(5).min(100)
                } else {
                    screen.percent.saturating_sub(5).max(low)
                };
                let notice = Notice::Brightness(screen.display);
                let task = self.show_notice(notice);
                let together = self.data.settings.quick_settings.all_screens_together;
                self.data.sys.dim(screen.display, next, together);
                if let Some(pill) = &mut self.osd {
                    pill.follow(&self.data);
                    pill.announce(&self.data);
                    if next == screen.percent {
                        pill.bump(name == "brightness-up");
                    }
                }
                self.refresh_flyout();
                task
            }
            "kbdlight-up" | "kbdlight-down" | "kbdlight-toggle" => {
                // The notice comes with the answer, as for the firmware's keys.
                self.data.sys.power.keyboard_light?;
                let step = match name {
                    "kbdlight-up" => keylight::Step::Up,
                    "kbdlight-down" => keylight::Step::Down,
                    _ => keylight::Step::Cycle,
                };
                sys::send(Cmd::Power(power::Command::StepKeyboardLight { step }));
                Do::none()
            }
            "media-play-pause" | "media-pause" | "media-stop" | "media-next" | "media-previous" => {
                let status = self.data.sys.media.active_player().map(|p| p.status)?;
                let command = match name {
                    "media-next" => media::Command::Next,
                    "media-previous" => media::Command::Previous,
                    "media-play-pause" => media::Command::PlayPause,
                    _ if status == media::Status::Playing => media::Command::PlayPause,
                    _ => return Some(Do::none()),
                };
                sys::send(Cmd::Media(command));
                self.show_notice(Notice::Media)
            }
            "airplane-mode" => {
                let on = !self.data.sys.airplane();
                let effect = self.effect(Effect::Airplane(on));
                Do::batch([effect, self.show_notice(Notice::Airplane(on))])
            }
            _ => return None,
        };
        Some(task)
    }

    /// Read what the service cached, and start it if something is due.
    fn fetch_weather(&mut self) {
        self.read_weather();
        let recently = self
            .weather_tried
            .is_some_and(|t| t.elapsed().as_secs() < 600);
        // Turned off: the service also forgets what it knew.
        let off = self.data.settings.weather.city.is_none() && self.data.forecast.is_some();
        if off || (!recently && nexus_forecast::stale(&self.data.settings.weather)) {
            self.weather_tried = Some(std::time::Instant::now());
            std::thread::spawn(|| {
                nexus_forecast::ask();
                ext::send(Ext::Weather);
            });
        }
    }

    fn read_weather(&mut self) {
        let old = |f: &nexus_forecast::Forecast| {
            nexus_forecast::now().saturating_sub(f.at) > nexus_forecast::OLD
        };
        self.data.forecast = self
            .data
            .settings
            .weather
            .city
            .as_ref()
            .and_then(|c| nexus_forecast::cache().of(c).filter(|f| !old(f)).cloned());
    }

    /// Where the bars are now and what they should be.
    fn wanted(&self) -> Vec<(Role, String, Shape)> {
        let s = &self.data.settings;
        let mut want = Vec::new();
        let (height, ..) = s.taskbar.size.metrics();
        for (i, o) in self.data.outputs.iter().enumerate() {
            if s.top_bar.show {
                want.push((Role::TopBar, o.name.clone(), (surfaces::TOP_BAR, 0)));
            }
            if i == 0 || s.taskbar.all_monitors {
                let shape = if s.taskbar.auto_hide {
                    let out = self.revealed.as_deref() == Some(o.name.as_str());
                    (if out { height } else { 4 }, 0)
                } else {
                    (height, height)
                };
                want.push((Role::TaskBar, o.name.clone(), shape));
            }
        }
        want
    }

    fn sync_marks(&mut self) -> Do<Message> {
        let data = &mut self.data;
        let outputs: Vec<(String, bool)> = data
            .outputs
            .iter()
            .map(|o| {
                let full = data.windows.iter().any(|w| {
                    w.output == o.name
                        && w.state == "fullscreen"
                        && !w.minimized
                        && w.workspace == o.active_workspace
                });
                (o.name.clone(), full || !data.settings.top_bar.show)
            })
            .collect();
        let marks = data.marks.sync(&outputs);
        Do::batch([marks, self.sync_limit()])
    }

    fn sync_limit(&mut self) -> Do<Message> {
        let want = crate::limit::place(
            self.limit.due.as_ref().map(|d| d.0),
            &self.data.windows,
            &self.data.outputs,
            self.data.guarded,
            self.data.marks.in_call(),
        );
        self.limit.sync(want)
    }

    fn marks(&mut self, message: marks::Msg) -> Do<Message> {
        match message {
            marks::Msg::Toggle(output) => self.data.marks.toggle(output),
            marks::Msg::Close => self.data.marks.close(),
            marks::Msg::Do(action) => {
                // Off this thread: it talks to the bus or runs a program.
                std::thread::spawn(move || nexus_portal::inuse::perform(&action));
            }
        }
        self.sync_marks()
    }

    fn sync_surfaces(&mut self) -> Do<Message> {
        let want = self.wanted();
        let mut tasks = vec![self.sync_marks()];
        self.surfaces.retain(|s| {
            let keep = want.iter().any(|(r, o, _)| *r == s.role && *o == s.output);
            if !keep {
                tasks.push(close_surface(s.id));
            }
            keep
        });
        for (role, output, shape) in want {
            match self
                .surfaces
                .iter_mut()
                .find(|s| s.role == role && s.output == output)
            {
                Some(s) if s.shape != shape => {
                    s.shape = shape;
                    tasks.push(Do::done(Message::ExclusiveZoneChange {
                        id: s.id,
                        zone_size: shape.1 as i32,
                    }));
                    tasks.push(Do::done(Message::SizeChange {
                        id: s.id,
                        size: (0, shape.0),
                    }));
                }
                Some(_) => {}
                None => {
                    let settings = if role == Role::TopBar {
                        surfaces::top_bar(&output)
                    } else {
                        surfaces::task_bar(&output, shape.0, shape.1)
                    };
                    let (id, task) = open_surface(settings);
                    tasks.push(task);
                    self.surfaces.push(Surface {
                        id,
                        role,
                        output,
                        shape,
                    });
                }
            }
        }
        Do::batch(tasks)
    }

    fn set_osk(&mut self, on: bool) -> Do<Message> {
        if !on {
            let Some(mut osk) = self.osk.take() else {
                return Do::none();
            };
            osk.cleanup(self.wayland.as_ref());
            self.data.osk_open = false;
            self.refresh_flyout();
            return close_surface(osk.surface);
        }
        if self.data.guarded || self.osk.is_some() {
            return Do::none();
        }
        let output = self.here();
        let out_size = self
            .data
            .output(&output)
            .map_or((1280, 800), |o| (o.rect.w.max(1) as u32, o.rect.h.max(1) as u32));
        let (_, height) = osk::surface_height(self.data.settings.appearance.text_scale, out_size.1);
        let (surface, opened) = open_surface(surfaces::keyboard(&output, height));
        self.osk = Some(osk::DesktopOsk::open(
            surface,
            output,
            out_size,
            &self.data.layout,
            &self.data,
            self.wayland.as_ref(),
        ));
        self.data.osk_open = true;
        self.refresh_flyout();
        opened
    }

    fn osk_size_task(&self, surface: window::Id, height: Option<u32>) -> Do<Message> {
        let Some(height) = height else {
            return Do::none();
        };
        Do::batch([
            Do::done(Message::ExclusiveZoneChange {
                id: surface,
                zone_size: height as i32,
            }),
            Do::done(Message::SizeChange {
                id: surface,
                size: (0, height),
            }),
        ])
    }

    fn resize_osk(&mut self) -> Do<Message> {
        let Some(osk) = &mut self.osk else {
            return Do::none();
        };
        let out_size = self
            .data
            .output(&osk.output)
            .map_or((1280, 800), |o| (o.rect.w.max(1) as u32, o.rect.h.max(1) as u32));
        let height = osk.resize(out_size, self.data.settings.appearance.text_scale);
        let surface = osk.surface;
        self.osk_size_task(surface, height)
    }

    fn sync_osk(&mut self) -> Do<Message> {
        let Some(osk) = &mut self.osk else {
            return Do::none();
        };
        let out_size = self
            .data
            .output(&osk.output)
            .map_or((1280, 800), |o| (o.rect.w.max(1) as u32, o.rect.h.max(1) as u32));
        let height = osk.sync_settings(
            &self.data.layout,
            out_size,
            self.data.settings.appearance.text_scale,
            self.wayland.as_ref(),
        );
        let surface = osk.surface;
        self.osk_size_task(surface, height)
    }

    fn osk_msg(&mut self, msg: osk::Msg) -> Do<Message> {
        let Some(osk) = &mut self.osk else {
            return Do::none();
        };
        match msg {
            osk::Msg::Down(id, key) => {
                if let Some(name) = osk.down(id, key, self.wayland.as_ref()) {
                    link::send(&Request::Action { name });
                }
            }
            osk::Msg::Up(id, key) => match osk.up(id, key, self.wayland.as_ref()) {
                osk::UpOutcome::None => {}
                osk::UpOutcome::Hide => return self.set_osk(false),
                osk::UpOutcome::Action(name) => link::send(&Request::Action { name }),
            },
            osk::Msg::RepeatTick => osk.tick(self.wayland.as_ref()),
        }
        Do::none()
    }

    /// Tell the window manager where each app's button is.
    fn announce_icons(&mut self) {
        let Some(output) = self.data.outputs.first() else {
            return;
        };
        let tasks = self.data.tasks();
        let l = bar::layout(&self.data, output.rect.w as f32, &tasks);
        let y =
            output.rect.y + output.rect.h - l.height as i32 + ((l.height - l.button) / 2.0) as i32;
        let rect = |x: f32, w: f32| Rect {
            x: output.rect.x + x as i32,
            y,
            w: w as i32,
            h: l.button as i32,
        };
        let mut wanted = vec![("nexus.start".to_owned(), rect(l.start_x, l.button + 2.0))];
        // Where a dragged window can be dropped to change workspace.
        for o in &self.data.outputs {
            for i in 0..o.workspaces {
                let x = topbar::map_x(o, i);
                wanted.push((
                    format!("nexus.workspace.{}.{i}", o.name),
                    Rect {
                        x: o.rect.x + x as i32 - 4,
                        y: o.rect.y,
                        w: (topbar::MAP.0 + 8.0) as i32,
                        h: surfaces::TOP_BAR as i32,
                    },
                ));
            }
        }
        for (i, task) in tasks.iter().enumerate() {
            // Behind the "More" arrow, a window minimises into the arrow.
            let Some((x, w)) = l.task_at(i) else { continue };
            if task.windows.is_empty() {
                wanted.push((task.id.clone(), rect(x, w)));
            }
            for win in &task.windows {
                wanted.push((win.app_id.clone(), rect(x, w)));
            }
        }
        for (app_id, rect) in wanted {
            if self.icon_rects.get(&app_id) != Some(&rect) {
                link::send(&Request::SetIconRect {
                    app_id: app_id.clone(),
                    rect,
                });
                self.icon_rects.insert(app_id, rect);
            }
        }
    }

    /// The output the user is most likely looking at.
    fn here(&self) -> String {
        self.data
            .last_focused
            .and_then(|id| self.data.windows.iter().find(|w| w.id == id))
            .map(|w| w.output.clone())
            .or_else(|| self.data.outputs.first().map(|o| o.name.clone()))
            .unwrap_or_default()
    }

    fn close_flyout(&mut self) -> Do<Message> {
        match self.flyout.take() {
            Some(mut open) => {
                self.data.searching = None;
                if matches!(open.kind, Kind::TrayMenu(_)) {
                    self.data.tray.close_menu();
                }
                // Nobody is looking for devices any more.
                if matches!(open.kind, Kind::Quick) && self.data.sys.bluetooth.discovering {
                    sys::send(Cmd::Bluetooth(nexus_system::bluetooth::Command::Discover {
                        on: false,
                    }));
                }
                let gone = self.drop_leaving();
                let Some(ms) = open.panel.leave() else {
                    return Do::batch([gone, close_surface(open.id)]);
                };
                // Only a picture from here on: keys and clicks pass it by.
                let id = open.id;
                self.left += 1;
                ext::after(ms, Ext::PanelGone(self.left));
                self.leaving = Some((open, self.left));
                Do::batch([
                    gone,
                    Do::done(Message::KeyboardInteractivityChange {
                        id,
                        keyboard_interactivity: KeyboardInteractivity::None,
                    }),
                    Do::done(Message::SetInputRegion {
                        id,
                        callback: ActionCallback::new(|_| {}),
                    }),
                ])
            }
            None => Do::none(),
        }
    }

    fn tray_then(&mut self, then: Then) -> Do<Message> {
        match then {
            Then::Nothing => Do::none(),
            Then::Refresh => {
                // The last app behind the arrow has gone.
                if self
                    .flyout
                    .as_ref()
                    .is_some_and(|f| matches!(f.kind, Kind::Tray))
                    && self.data.tray.parts(&self.data.settings).1.is_empty()
                {
                    return self.close_flyout();
                }
                self.refresh_flyout();
                Do::none()
            }
            Then::Close => self.close_flyout(),
            Then::Open(output, kind) => self.open(output, kind),
            Then::Menu(output, x, menu) => {
                let closed = self.close_flyout();
                let opened = self.open(output, Kind::TrayMenu(x));
                self.data.tray.menu = Some(*menu);
                Do::batch([closed, opened])
            }
            Then::Keep(settings) => {
                let changed = self.change(*settings);
                let refreshed = self.tray_then(Then::Refresh);
                Do::batch([changed, refreshed])
            }
        }
    }

    fn drop_leaving(&mut self) -> Do<Message> {
        self.leaving
            .take()
            .map_or_else(Do::none, |(open, _)| close_surface(open.id))
    }

    fn open(&mut self, output: String, kind: Kind) -> Do<Message> {
        if let Some(open) = &self.flyout
            && open.kind.same(&kind)
        {
            return self.close_flyout();
        }
        let closed = self.close_flyout();
        // Read when a panel opens too, so that it is never a minute old.
        self.data.update_waiting = update_waits();
        let leave = self.leave_bar();
        let preview = self.close_preview();
        if matches!(kind, Kind::Start | Kind::Search | Kind::Find) {
            self.data.reload_apps();
        }
        if matches!(kind, Kind::Calendar) {
            self.data.notes.mark_read();
        }
        if matches!(kind, Kind::Quick) {
            self.data.sys.hotspot_settings();
            sys::send(Cmd::Media(media::Command::Refresh));
        }
        if matches!(kind, Kind::Widgets) {
            self.weather_tried = None;
            self.fetch_weather();
        }
        let gone = self.drop_leaving();
        if matches!(kind, Kind::Find) {
            self.data.searching = Some(output.clone());
        }
        let asked = Instant::now();
        let data = &self.data;
        let Some(panel) = flyouts::guard(|| flyouts::build(&kind, data)) else {
            self.data.searching = None;
            return Do::batch([closed, gone, leave, preview]);
        };
        let (id, opened) = open_surface(surfaces::overlay(Some(&output)));
        let policy = nexus_ui::motion::policy(self.data.settings.appearance.reduce_motion);
        self.flyout = Some(Open {
            id,
            appear: Appear::new(kind.spec(), policy),
            kind,
            output,
            panel,
            focusing: 4,
            early: None,
            asked: std::env::var_os("NEXUS_DEBUG_SEARCH").map(|_| asked),
        });
        Do::batch([closed, gone, leave, preview, opened])
    }

    /// A letter for a field that could not take it itself yet.
    fn typed_early(&mut self, letter: String) -> Do<Message> {
        let mut cursor = Do::none();
        if let Some(open) = &mut self.flyout {
            let early = open.early.get_or_insert_with(Early::default);
            early.held.push_str(&letter);
            early.at = Instant::now();
            if let Some(field) = open.panel.field() {
                cursor = iced::widget::operation::move_cursor_to_end(field);
            }
        }
        Do::batch([
            self.with_panel(|p, d| p.input(Input::Early(letter), d)),
            cursor,
        ])
    }

    fn refresh_flyout(&mut self) {
        if let Some(open) = &mut self.flyout {
            let data = &self.data;
            if flyouts::guard(|| open.panel.refresh(data)).is_none() {
                eprintln!("nexus-shell: the {} panel failed", open.kind.name());
            }
        }
    }

    /// Run a panel's handler and do what it asks; a panic closes the panel.
    fn with_panel(
        &mut self,
        run: impl FnOnce(&mut dyn Panel, &Data) -> Vec<Effect>,
    ) -> Do<Message> {
        let Some(open) = &mut self.flyout else {
            return Do::none();
        };
        let data = &self.data;
        match flyouts::guard(|| run(open.panel.as_mut(), data)) {
            Some(effects) => {
                let tasks: Vec<_> = effects.into_iter().map(|e| self.effect(e)).collect();
                Do::batch(tasks)
            }
            None => {
                eprintln!("nexus-shell: the {} panel failed", open.kind.name());
                self.close_flyout()
            }
        }
    }

    fn effect(&mut self, effect: Effect) -> Do<Message> {
        // A choice in the search window ends the search, switches too.
        let searching = self
            .flyout
            .as_ref()
            .is_some_and(|f| matches!(f.kind, Kind::Search | Kind::Find));
        // Tidying the list is not a choice.
        let stays = matches!(effect, Effect::Forget(..) | Effect::Pin { .. });
        let closing = if (searching && !stays) || effect.closes_panel() {
            self.close_flyout()
        } else {
            Do::none()
        };
        let task = match effect {
            Effect::Launch(id) => {
                if let Some(app) = self.data.apps.get(&id) {
                    start_program(&app.command());
                }
                Do::none()
            }
            Effect::Task(id) => {
                // As a click in the bar, Shift and all.
                match self.data.tasks().into_iter().find(|t| t.id == id) {
                    Some(task) if !task.windows.is_empty() && link::shift_held() => {
                        self.another(&task.id)
                    }
                    Some(task) => self.click_task(&task),
                    None => Do::none(),
                }
            }
            Effect::TaskNew(id) => self.another(&id),
            Effect::Exec(words) => {
                start_program(&words);
                Do::none()
            }
            Effect::Run(line) => {
                start_program(&apps::split(&line));
                Do::none()
            }
            Effect::Ipc(request) => {
                link::send(&request);
                Do::none()
            }
            Effect::Action(name) => {
                link::send(&Request::Action { name });
                Do::none()
            }
            Effect::Open(kind) => {
                let output = self
                    .flyout
                    .as_ref()
                    .map_or_else(|| self.here(), |f| f.output.clone());
                self.open(output, kind)
            }
            Effect::Close => self.close_flyout(),
            Effect::Tray(act) => {
                let output = self
                    .flyout
                    .as_ref()
                    .map_or_else(|| self.here(), |f| f.output.clone());
                let x = nexus_ui::pointer_x();
                let data = &mut self.data;
                let then = data.tray.act(act, &data.settings, output, x);
                self.tray_then(then)
            }
            Effect::Cast(act) => {
                // The portal's picker comes up for the screen: make room.
                let leaves = matches!(act, crate::cast::Act::Screen(_));
                crate::cast::act(act);
                if leaves { self.close_flyout() } else { Do::none() }
            }
            Effect::Pin { id, taskbar, on } => {
                let mut s = self.data.settings.clone();
                let pins = if taskbar {
                    &mut s.taskbar.pins
                } else {
                    &mut s.start.pins
                };
                let apps = &self.data.apps;
                pins.retain(|p| *p != id && apps.get(p).is_none_or(|a| a.id != id));
                if on {
                    pins.push(id);
                }
                let task = self.change(s);
                self.refresh_flyout();
                task
            }
            Effect::Dark(on) => {
                let mut s = self.data.settings.clone();
                s.appearance.dark = on;
                self.change(s)
            }
            Effect::Forget(kind, id) => {
                if let Err(err) = nexus_config::used::remove(kind, &id) {
                    return self.say("Cannot change the list", &err.to_string());
                }
                self.refresh_flyout();
                Do::none()
            }
            Effect::NextWallpaper(output) => {
                let mut s = self.data.settings.clone();
                let next = desktop::next_picture(s.wallpaper.for_output(&output));
                let Some(next) = next else {
                    return Do::none();
                };
                match s.wallpaper.outputs.get_mut(&output) {
                    Some(own) => *own = next,
                    None => s.wallpaper.picture = next,
                }
                self.change(s)
            }
            Effect::Boost(on) => {
                sys::send(Cmd::Network(network::Command::Boost {
                    on,
                    off: self.data.settings.boost.off.clone(),
                    metered: self.data.settings.boost.metered.clone(),
                }));
                Do::none()
            }
            Effect::BoostUse(uuid, used) => {
                let mut s = self.data.settings.clone();
                let lines = &self.data.sys.network.boost.lines;
                let metered = lines.iter().any(|l| l.uuid == uuid && l.metered);
                // The helper takes no more than `MOST` of either.
                s.boost.switch(&uuid, used, metered, boost::MOST);
                if self.data.sys.network.boost.on {
                    sys::send(Cmd::Network(network::Command::Boost {
                        on: true,
                        off: s.boost.off.clone(),
                        metered: s.boost.metered.clone(),
                    }));
                }
                self.change(s)
            }
            Effect::Dnd(on) => {
                let mut s = self.data.settings.clone();
                s.notifications.do_not_disturb = on;
                self.change(s)
            }
            Effect::Focus(until) => {
                let mut s = self.data.settings.clone();
                s.wellbeing.focus_until = until;
                self.change(s)
            }
            Effect::FocusHide(app) => {
                let mut s = self.data.settings.clone();
                let hide = &mut s.wellbeing.focus_hide;
                match hide.iter().position(|a| *a == app) {
                    Some(i) => {
                        hide.remove(i);
                    }
                    None => hide.push(app),
                }
                self.change(s)
            }
            Effect::Tiles(tiles) => {
                let mut s = self.data.settings.clone();
                s.quick_settings.tiles = tiles;
                self.change(s)
            }
            Effect::Together(on) => {
                let mut s = self.data.settings.clone();
                s.quick_settings.all_screens_together = on;
                self.change(s)
            }
            Effect::BatteryPercent(percent) => {
                let mut s = self.data.settings.clone();
                s.battery.percent = percent;
                self.change(s)
            }
            Effect::Brightness { display, percent } => {
                let together = self.data.settings.quick_settings.all_screens_together;
                self.data.sys.dim(display, percent, together);
                self.refresh_flyout();
                Do::none()
            }
            Effect::SkinTone(tone) => {
                let mut s = self.data.settings.clone();
                s.emoji.skin_tone = tone;
                self.change(s)
            }
            Effect::City(city) => {
                let mut s = self.data.settings.clone();
                s.weather.city = city;
                self.change(s)
            }
            Effect::Fahrenheit(on) => {
                let mut s = self.data.settings.clone();
                s.weather.fahrenheit = on;
                self.change(s)
            }
            Effect::Align(align) => {
                let mut s = self.data.settings.clone();
                s.taskbar.align = align;
                self.change(s)
            }
            Effect::AutoHide(on) => {
                let mut s = self.data.settings.clone();
                s.taskbar.auto_hide = on;
                self.change(s)
            }
            Effect::Copy(value) => {
                self.copy(Content::Text(value.into()));
                Do::none()
            }
            Effect::Paste(id) => {
                if let Some(entry) = self.data.clips.get(id) {
                    let content = entry.content.clone();
                    self.data.clips.push(content.clone());
                    self.set_clipboard(content);
                    let terminal = self
                        .data
                        .last_focused
                        .and_then(|id| self.data.windows.iter().find(|w| w.id == id))
                        .is_some_and(|w| {
                            matches!(w.app_id.as_str(), "foot" | "org.nexusos.Terminal")
                        });
                    // Each modifier is let go again, or it stays held.
                    let keys: &[&str] = if terminal {
                        &[
                            "-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl",
                        ]
                    } else {
                        &["-M", "ctrl", "-k", "v", "-m", "ctrl"]
                    };
                    wtype(keys.iter().map(|s| (*s).to_owned()).collect());
                }
                Do::none()
            }
            Effect::PinClip(id, on) => {
                self.data.clips.pin(id, on);
                self.save_pins();
                Do::none()
            }
            Effect::DeleteClip(id) => {
                self.data.clips.remove(id);
                self.save_pins();
                Do::none()
            }
            Effect::ClearClips => {
                self.data.clips.clear();
                Do::none()
            }
            Effect::Type(chars) => {
                let mut s = self.data.settings.clone();
                s.emoji.recent.retain(|c| *c != chars);
                s.emoji.recent.insert(0, chars.clone());
                s.emoji.recent.truncate(24);
                // Also on the clipboard, for apps that take no typing.
                self.copy(Content::Text(chars.clone().into()));
                wtype(vec!["--".into(), chars]);
                self.change(s)
            }
            Effect::OpenPath(path) => {
                start_program(&["xdg-open".into(), path.to_string_lossy().into_owned()]);
                Do::none()
            }
            Effect::OpenUrl(url) => {
                start_program(&["xdg-open".into(), url]);
                Do::none()
            }
            Effect::Session(verb) => {
                // Nothing may wait on a paused program.
                let resumed = self.memory_go_on();
                if verb == Verb::Lock {
                    sys::effects().play(sounds::Event::Lock);
                }
                if verb.ends_apps() {
                    session::ask(verb);
                } else {
                    session::run(verb);
                }
                resumed
            }
            Effect::Confirmed(verb) => {
                let resumed = self.memory_go_on();
                session::run(verb);
                resumed
            }
            Effect::Dismiss(id) => {
                // The question about a paused program stays until answered.
                if id == crate::memory::PAUSED_NOTE && self.paused.is_some() {
                    return Do::none();
                }
                self.dismiss(id, 2);
                self.sync_toasts()
            }
            Effect::ClearNotes => {
                for id in self.data.notes.clear() {
                    if let Some(server) = &self.server {
                        server.closed(id, 2);
                    }
                }
                self.toasts.clear();
                match self.paused.clone() {
                    Some(paused) => self.say_paused(&paused),
                    None => self.sync_toasts(),
                }
            }
            Effect::Invoke(id, key) => {
                if id == crate::memory::PAUSED_NOTE {
                    return self.answer_paused(&key);
                }
                if id == crate::memory::WARNING_NOTE {
                    // Sorted by memory, and closing there is the window's own
                    // close, which lets the program ask to save.
                    self.dismiss(id, 2);
                    let closed = self.close_flyout();
                    let open = self.effect(Effect::Exec(vec!["nexus-tasks".into()]));
                    return Do::batch([closed, open, self.sync_toasts()]);
                }
                if id == FACE_NOTE {
                    self.dismiss(id, 2);
                    let closed = self.close_flyout();
                    let open = self.effect(Effect::Exec(
                        ["nexus-settings", "--page", "signin"].map(String::from).to_vec(),
                    ));
                    return Do::batch([closed, open, self.sync_toasts()]);
                }
                if let Some(server) = &self.server {
                    server.invoked(id, &key);
                }
                self.dismiss(id, 2);
                let closed = self.close_flyout();
                Do::batch([closed, self.sync_toasts()])
            }
            Effect::Sys(command) => {
                sys::send(command);
                Do::none()
            }
            Effect::Airplane(on) => {
                let s = sys::services();
                nexus_system::set_airplane(&s.network, &s.bluetooth, on);
                Do::none()
            }
            Effect::NightToggle => {
                let mut s = self.data.settings.clone();
                let off = self.data.night_kelvin == 0;
                let time = chrono::Local::now();
                let minutes = chrono::Timelike::hour(&time) * 60 + chrono::Timelike::minute(&time);
                let scheduled =
                    s.night_light.in_schedule(minutes) || s.wellbeing.evening_at(minutes);
                self.night_skip = !off && scheduled;
                s.night_light.on = off && !scheduled;
                let task = self.change(s);
                self.night();
                self.refresh_flyout();
                task
            }
            Effect::Night(night) => {
                let mut s = self.data.settings.clone();
                s.night_light = night;
                self.change(s)
            }
            Effect::Hotspot(settings) => {
                sys::save_hotspot(&settings);
                self.data.sys.hotspot_settings = Some(settings.clone());
                if self.data.sys.hotspot.on {
                    sys::send(Cmd::Hotspot(nexus_system::hotspot::Command::Start(
                        settings,
                    )));
                }
                self.refresh_flyout();
                Do::none()
            }
            Effect::ForgetWifiFailure => {
                self.data.sys.wifi_failure = None;
                Do::none()
            }
            Effect::PromptDone => {
                self.data.sys.prompt = None;
                Do::none()
            }
            Effect::Project(projection) => self.project(projection),
            Effect::Keep(keep) => self.keep(keep),
            Effect::Osk(on) => self.set_osk(on),
            Effect::Chain(effects) => {
                let tasks: Vec<_> = effects.into_iter().map(|e| self.effect(e)).collect();
                Do::batch(tasks)
            }
        };
        Do::batch([closing, task])
    }

    fn save_pins(&self) {
        if let Some(dir) = clip_dir()
            && let Err(err) = self.data.clips.save(&dir)
        {
            eprintln!("nexus-shell: pins not saved: {err}");
        }
    }

    /// Something of ours that the user copied: our own selections are not
    /// reported back, so it is remembered here.
    fn copy(&mut self, content: Content) {
        if self.data.settings.clipboard.history {
            self.data.clips.push(content.clone());
        }
        self.set_clipboard(content);
    }

    fn set_clipboard(&self, content: Content) {
        if let Some(w) = &self.wayland {
            w.send(wayland::Command::SetClipboard(content));
        }
    }

    /// Save new settings and follow them at once.
    fn change(&mut self, settings: Settings) -> Do<Message> {
        if settings == self.data.settings {
            return Do::none();
        }
        save(&settings);
        self.apply(settings)
    }

    /// Take the accent of the wallpaper, when that is wanted.
    fn follow_wallpaper(&mut self) -> Do<Message> {
        let look = &self.data.settings.appearance;
        let Some(tone) = self.tone.filter(|_| look.accent_auto) else {
            return Do::none();
        };
        let accent = format!("#{:02X}{:02X}{:02X}", tone.r, tone.g, tone.b);
        if look.accent.eq_ignore_ascii_case(&accent) {
            return Do::none();
        }
        let mut s = self.data.settings.clone();
        s.appearance.accent = accent;
        self.change(s)
    }

    fn apply(&mut self, settings: Settings) -> Do<Message> {
        if settings == self.data.settings {
            return Do::none();
        }
        let old = std::mem::replace(&mut self.data.settings, settings);
        let new = &self.data.settings;
        self.data.ui = Ui::new(&new.appearance);
        self.data.icons.set_dark(new.appearance.dark);
        if old.appearance != new.appearance {
            self.data.tray.repaint(self.data.ui);
        }
        self.data.tray.start(new);
        if old.wallpaper != new.wallpaper || old.appearance != new.appearance {
            // For the login screen; a picture may be large, so not here.
            std::thread::spawn(|| {
                use nexus_auth::look::{Look, SHARED};
                let shared = std::path::Path::new(SHARED);
                if shared.is_dir() {
                    let _ = Look::own().publish(shared, rustix::process::getuid().as_raw());
                }
            });
        }
        if let Some(w) = &self.wayland {
            if old.wallpaper != new.wallpaper {
                w.send(wayland::Command::Wallpaper(new.wallpaper.clone()));
            }
            if old.clipboard.history != new.clipboard.history {
                w.send(wayland::Command::Watch(new.clipboard.history));
            }
        }
        if !new.clipboard.history {
            self.data.clips.clear();
        }
        if old.appearance != new.appearance {
            session::start_colours();
            link::send(&Request::ReloadConfig);
            toolkit::follow();
        }
        if old.privacy != new.privacy {
            toolkit::follow();
        }
        let focus = old.wellbeing.focus_until != self.data.settings.wellbeing.focus_until;
        if old.weather != new.weather {
            self.weather_tried = None;
            self.fetch_weather();
        }
        let theme = self.theme_by_time();
        self.data.learn_icons();
        self.night();
        self.sound_context();
        self.update_status();
        let surfaces = self.sync_surfaces();
        self.announce_icons();
        self.refresh_flyout();
        let osk = self.sync_osk();
        let focus = if focus { self.focus() } else { Do::none() };
        Do::batch([theme, surfaces, osk, focus])
    }

    /// Dark mode by time changes the theme only as its own time comes, so a
    /// choice by hand lasts until then.
    fn theme_by_time(&mut self) -> Do<Message> {
        let now = chrono::Local::now();
        let minutes = chrono::Timelike::hour(&now) * 60 + chrono::Timelike::minute(&now);
        let wanted = self.data.settings.appearance.dark_by_time(minutes);
        if wanted == self.theme_time {
            return Do::none();
        }
        self.theme_time = wanted;
        let Some(dark) = wanted else {
            return Do::none();
        };
        let mut settings = self.data.settings.clone();
        settings.appearance.dark = dark;
        self.change(settings)
    }

    fn dismiss(&mut self, id: u32, reason: u32) {
        if self.data.notes.remove(id).is_some()
            && let Some(server) = &self.server
        {
            server.closed(id, reason);
        }
        self.toasts.retain(|t| t.note != id);
    }

    fn dismiss_toast(&mut self, note: u32) {
        self.toasts.retain(|t| t.note != note);
    }

    /// Arm the end of focus, or end it now and give out what was held back.
    fn focus(&mut self) -> Do<Message> {
        let now = chrono::Local::now().timestamp();
        let until = self.data.settings.wellbeing.focus_until;
        if let Some(left) = self.data.settings.wellbeing.focus_left(now) {
            ext::after(u64::from(left) * 1000, Ext::FocusEnd(until));
            return Do::none();
        }
        for note in self.held.drain(..) {
            self.data.notes.push(note);
        }
        if until == 0 {
            return Do::none();
        }
        let mut s = self.data.settings.clone();
        s.wellbeing.focus_until = 0;
        self.change(s)
    }

    fn memory_event(&mut self, event: nexus_memory::Event) -> Do<Message> {
        match event {
            nexus_memory::Event::Warning(usage) => {
                let body = crate::memory::warning(&usage, |id| self.data.apps.name_of(id));
                let mut note = Note::new(
                    crate::memory::WARNING_NOTE,
                    "NexusOS",
                    crate::memory::WARNING_TITLE,
                    &body,
                );
                // Urgent: shown in Do not disturb and during focus too, and it
                // stays.
                note.urgency = Urgency::Critical;
                note.actions = vec![
                    ("default".into(), "Choose what to close".into()),
                    ("choose".into(), "Choose what to close".into()),
                ];
                note.timeout_ms = None;
                self.notify(note)
            }
            nexus_memory::Event::Ended(app) => {
                let name = app.map(|id| crate::memory::clean(&self.data.apps.name_of(&id)));
                self.say("Memory was full", &crate::memory::ended(name.as_deref()))
            }
            nexus_memory::Event::Paused(target) => {
                self.paused = Some(target.clone());
                self.say_paused(&target)
            }
            nexus_memory::Event::Resumed => self.forget_paused(),
            nexus_memory::Event::Fine => {
                self.dismiss(crate::memory::WARNING_NOTE, 2);
                self.sync_toasts()
            }
        }
    }

    fn say_paused(&mut self, paused: &nexus_memory::Target) -> Do<Message> {
        let app = crate::memory::clean(&self.data.apps.name_of(&paused.app_id));
        let mut note = Note::new(
            crate::memory::PAUSED_NOTE,
            "NexusOS",
            crate::memory::PAUSED_TITLE,
            &crate::memory::paused(&app, paused.command.as_deref()),
        );
        note.urgency = Urgency::Critical;
        note.actions = crate::memory::answers(paused.command.is_some());
        note.timeout_ms = None;
        self.notify(note)
    }

    fn forget_paused(&mut self) -> Do<Message> {
        self.paused = None;
        self.dismiss(crate::memory::PAUSED_NOTE, 2);
        self.sync_toasts()
    }

    /// Let a paused program go on, if there is one.
    fn memory_go_on(&mut self) -> Do<Message> {
        if let Some(memory) = &self.memory {
            memory.go_on();
        }
        self.forget_paused()
    }

    /// A button under "Firefox is paused".
    fn answer_paused(&mut self, key: &str) -> Do<Message> {
        match key {
            // The question stays: it goes when there is room again.
            "choose" => {
                let closed = self.close_flyout();
                let open = self.effect(Effect::Exec(vec!["nexus-tasks".into()]));
                Do::batch([closed, open])
            }
            "close" => {
                if let Some(paused) = self.paused.clone() {
                    let resumed = self.memory_go_on();
                    // The window's own close, so that it can ask to save.
                    for w in self.data.windows.iter().filter(|w| w.pid == paused.window) {
                        link::send(&Request::Close { id: w.id });
                    }
                    return Do::batch([resumed, self.close_flyout()]);
                }
                Do::none()
            }
            _ => {
                let resumed = self.memory_go_on();
                Do::batch([resumed, self.close_flyout()])
            }
        }
    }

    fn notify(&mut self, note: Note) -> Do<Message> {
        let id = note.id;
        let rules = &self.data.settings.notifications;
        let now = chrono::Local::now();
        let minutes = chrono::Timelike::hour(&now) * 60 + chrono::Timelike::minute(&now);
        let muted = rules.muted.contains(&note.app);
        let wellbeing = &self.data.settings.wellbeing;
        let focusing = wellbeing.focus_left(now.timestamp()).is_some();
        // Kept aside until focus ends; what is urgent still comes.
        self.held.retain(|n| n.id != note.id);
        if focusing && note.urgency != Urgency::Critical && wellbeing.focus_hide.contains(&note.app)
        {
            remember_sender(&note.app);
            self.dismiss_toast(id);
            self.data.notes.remove(id);
            self.held.push(note);
            while self.held.len() > HELD {
                self.held.remove(0);
            }
            return self.sync_toasts();
        }
        let show = note.urgency == Urgency::Critical
            || (!focusing && !self.data.settings.quiet_at(minutes) && rules.toasts && !muted);
        let seconds = rules.seconds.clamp(1, 600);
        remember_sender(&note.app);
        if show && !note.silent {
            // The sound rules keep it quiet when they should.
            let app = note.desktop_entry.clone();
            std::thread::spawn(move || {
                sys::effects().notify(&app);
            });
        }
        let timeout = note
            .timeout_ms
            .filter(|_| note.urgency != Urgency::Critical)
            .map(|t| {
                if t == nexus_notifications::USERS_TIMEOUT {
                    seconds * 1000
                } else {
                    t
                }
            });
        self.data.notes.push(note);
        self.data.update_waiting = update_waits();
        if matches!(self.flyout.as_ref().map(|f| &f.kind), Some(Kind::Calendar)) {
            self.data.notes.mark_read();
        }
        self.toasts.retain(|t| t.note != id);
        if show {
            self.next_toast += 1;
            self.toasts.push(Toast {
                serial: self.next_toast,
                note: id,
            });
            while self.toasts.len() > 4 {
                self.toasts.remove(0);
            }
            if let Some(ms) = timeout {
                ext::after(u64::from(ms), Ext::Expire(self.next_toast));
            }
        }
        self.sync_toasts()
    }

    /// The panel around the card, as tall as the card needs.
    fn toast_height(&self, note: &Note) -> u32 {
        let room = surfaces::TOAST_WIDTH as f32 - 2.0 * TOAST_EDGE;
        let card = flyouts::calendar::toast_height(note, self.data.ui, room);
        (card + 2.0 * TOAST_EDGE) as u32
    }

    fn sync_toasts(&mut self) -> Do<Message> {
        let notes = &self.data.notes;
        self.toasts.retain(|t| notes.get(t.note).is_some());
        let height: u32 = self
            .toasts
            .iter()
            .filter_map(|t| notes.get(t.note))
            .map(|n| self.toast_height(n) + 8)
            .sum();
        match (self.toast_surface, height) {
            (None, 0) => Do::none(),
            (Some((id, _)), 0) => {
                self.toast_surface = None;
                close_surface(id)
            }
            (None, h) => {
                let (id, task) = open_surface(surfaces::toasts(h));
                self.toast_surface = Some((id, h));
                task
            }
            (Some((id, old)), h) => {
                self.toast_surface = Some((id, h));
                if old == h {
                    return Do::none();
                }
                Do::done(Message::SizeChange {
                    id,
                    size: (surfaces::TOAST_WIDTH, h),
                })
            }
        }
    }

    /// Call before something makes the workspace maps appear, so they move in.
    fn show_maps(&mut self) {
        let maps = &mut self.data.maps;
        if maps.flash.is_none() && maps.hover.is_none() {
            let policy = nexus_ui::motion::policy(self.data.settings.appearance.reduce_motion);
            maps.appear = Some(Appear::new(nexus_motion::motion::MENU, policy));
        }
    }

    /// Show a notice, or change the one showing: there is only ever one pill.
    fn show_notice(&mut self, notice: Notice) -> Do<Message> {
        let on = &self.data.settings.notices;
        let allowed = match notice {
            Notice::Volume => on.volume,
            Notice::Brightness(_) | Notice::KeyboardLight(_) => on.brightness,
            Notice::Microphone(_) => on.microphone,
            Notice::Caps(_) => on.caps_lock,
            Notice::Num(_) => on.num_lock,
            Notice::Airplane(_) => on.airplane,
            Notice::Charger(_) => on.charger,
            Notice::Media => on.media,
            Notice::Layout(_) => on.keyboard_layout,
            Notice::Said(_) => true,
        };
        if !allowed {
            return Do::none();
        }
        self.hover_serial += 1;
        let serial = self.hover_serial;
        ext::after(notice.stays(), Ext::OsdTimeout(serial));
        if let Some(pill) = &mut self.osd
            && pill.notice.top() == notice.top()
        {
            pill.serial = serial;
            pill.show(notice, false, &self.data);
            pill.announce(&self.data);
            return Do::none();
        }
        let closed = self
            .osd
            .take()
            .map_or_else(Do::none, |o| close_surface(o.id));
        let (id, opened) = open_surface(surfaces::osd(notice.top()));
        let still = nexus_ui::motion::policy(self.data.settings.appearance.reduce_motion)
            != nexus_motion::Policy::Full;
        let mut pill = Pill::new(id, notice, still, &self.data);
        pill.serial = serial;
        pill.announce(&self.data);
        self.osd = Some(pill);
        Do::batch([closed, opened])
    }

    fn close_preview(&mut self) -> Do<Message> {
        self.preview.take().map_or_else(Do::none, |p| {
            link::send(&Request::Previews { items: Vec::new() });
            close_surface(p.id)
        })
    }

    fn show_preview(&mut self) -> Do<Message> {
        let Some((output, id)) = self.hovered.clone() else {
            return Do::none();
        };
        if self.flyout.is_some() || self.pressed.is_some() {
            return Do::none();
        }
        self.preview_of(output, id)
    }

    fn preview_of(&mut self, output: String, id: String) -> Do<Message> {
        let tasks = self.data.tasks();
        let Some(i) = tasks.iter().position(|t| t.id == id) else {
            return self.close_preview();
        };
        let task = &tasks[i];
        let Some(o) = self.data.output(&output) else {
            return Do::none();
        };
        let l = bar::layout(&self.data, o.rect.w as f32, &tasks);
        let windows: Vec<u64> = task.windows.iter().map(|w| w.id).take(8).collect();
        let (width, height, card) = preview_size(windows.len(), o.rect.w as f32);
        let (at_x, at_w) = l.task_at(i).unwrap_or((0.0, l.button));
        let left = (at_x + at_w / 2.0 - width as f32 / 2.0)
            .clamp(8.0, (o.rect.w as f32 - width as f32 - 8.0).max(8.0));
        let closed = self.close_preview();
        let (surface, opened) =
            open_surface(surfaces::preview(&output, left as i32, width, height));
        link::send(&Request::Previews {
            items: windows
                .iter()
                .enumerate()
                .map(|(n, id)| nexus_ipc::Preview {
                    id: *id,
                    rect: picture_place(n, card),
                })
                .collect(),
        });
        self.preview = Some(Preview {
            id: surface,
            task: id,
            output,
            windows,
            card,
        });
        Do::batch([closed, opened])
    }

    fn focus_bar(&mut self, role: Role) -> Do<Message> {
        let here = self.here();
        let surface = self
            .surfaces
            .iter()
            .find(|s| s.role == role && s.output == here)
            .or_else(|| self.surfaces.iter().find(|s| s.role == role))
            .map(|s| s.id);
        let Some(id) = surface else {
            return Do::none();
        };
        let closed = self.close_flyout();
        let left = self.leave_bar();
        self.bar_focus = Some((role, id, 0));
        let take = Do::done(Message::KeyboardInteractivityChange {
            id,
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
        });
        Do::batch([closed, left, take])
    }

    fn leave_bar(&mut self) -> Do<Message> {
        match self.bar_focus.take() {
            Some((_, id, _)) => Do::done(Message::KeyboardInteractivityChange {
                id,
                keyboard_interactivity: KeyboardInteractivity::None,
            }),
            None => Do::none(),
        }
    }

    fn bar_key(&mut self, key: &Key, shift: bool) -> Do<Message> {
        let Some((role, id, at)) = self.bar_focus else {
            return Do::none();
        };
        let Some(output) = self
            .surfaces
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.output.clone())
        else {
            return Do::none();
        };
        let tasks = self.data.tasks();
        let tray = self.data.tray.stops(&self.data.settings);
        // Keyboard stops in the task bar: Start, the shown tasks in bar
        // order, then the "More" arrow when some are behind it.
        let bar_layout = self
            .data
            .output(&output)
            .map(|o| bar::layout(&self.data, o.rect.w as f32, &tasks));
        let shown: Vec<usize> = bar_layout
            .as_ref()
            .map(|l| {
                let mut shown: Vec<usize> = l
                    .tasks
                    .iter()
                    .enumerate()
                    .filter_map(|(i, at)| at.map(|_| i))
                    .collect();
                shown.sort_by(|&a, &b| {
                    l.tasks[a].unwrap().0.total_cmp(&l.tasks[b].unwrap().0)
                });
                shown
            })
            .unwrap_or_default();
        let has_more = bar_layout.as_ref().is_some_and(|l| l.more.is_some());
        let len = if role == Role::TaskBar {
            shown.len() + 1 + usize::from(has_more)
        } else {
            tray + 3
        };
        let at = at.min(len - 1);
        let step = |by: usize| (at + by) % len;
        let move_to = match key {
            Key::Named(Named::ArrowRight) => Some(step(1)),
            Key::Named(Named::Tab) if !shift => Some(step(1)),
            Key::Named(Named::ArrowLeft) | Key::Named(Named::Tab) => Some(step(len - 1)),
            _ => None,
        };
        if let Some(to) = move_to {
            self.bar_focus = Some((role, id, to));
            return Do::none();
        }
        let chosen = matches!(key, Key::Named(Named::Enter | Named::Space));
        let menu = matches!(key, Key::Named(Named::ContextMenu | Named::ArrowUp));
        if !(chosen || menu || matches!(key, Key::Named(Named::Escape))) {
            return Do::none();
        }
        let left = self.leave_bar();
        if !(chosen || menu) {
            return left;
        }
        let more_at = shown.len() + 1;
        let task = match (role, chosen, menu) {
            (Role::TaskBar, true, _) if at == 0 => self.open(output, Kind::Start),
            (Role::TaskBar, _, _) if has_more && at == more_at => {
                let (x, ids) = bar_layout.as_ref().map_or((0.0, Vec::new()), |l| {
                    (
                        l.more.map_or(0.0, |(x, _)| x),
                        l.overflow().iter().map(|&i| tasks[i].id.clone()).collect(),
                    )
                });
                self.open(output, Kind::MoreTasks { x, ids })
            }
            (Role::TaskBar, true, _) => self.click_task(&tasks[shown[at - 1]]),
            (Role::TaskBar, _, true) if at > 0 => {
                let i = shown[at - 1];
                let x = bar_layout
                    .as_ref()
                    .and_then(|l| l.task_at(i))
                    .map_or(0.0, |(x, _)| x);
                let kind = bar::task_menu(&self.data, &tasks[i], x);
                self.open(output, kind)
            }
            (Role::TopBar, _, _) if at < tray => self.tray_key(output, at, chosen),
            (Role::TopBar, true, _) => match at - tray {
                0 => self.effect(Effect::Action("overview".into())),
                1 => self.open(output, Kind::Quick),
                _ => self.open(output, Kind::Calendar),
            },
            _ => Do::none(),
        };
        Do::batch([left, task])
    }

    /// Enter or the menu key on a tray icon, or on the arrow.
    fn tray_key(&mut self, output: String, at: usize, chosen: bool) -> Do<Message> {
        let key = self
            .data
            .tray
            .parts(&self.data.settings)
            .0
            .get(at)
            .map(|i| i.key.clone());
        let Some(key) = key else {
            return self.open(output, Kind::Tray);
        };
        // The pointer is anywhere: menus go to the right side.
        let x = self
            .data
            .output(&output)
            .map_or(0.0, |o| o.rect.w as f32 - 260.0);
        if chosen {
            self.data.tray.activate(&key, output, x);
        } else {
            self.data.tray.ask_menu(&key, output, x);
        }
        Do::none()
    }

    fn click_task(&mut self, task: &Task) -> Do<Message> {
        match apps::click(task) {
            Click::Launch(id) => self.effect(Effect::Launch(id)),
            Click::Ask(request) => self.effect(Effect::Ipc(request)),
        }
    }

    /// A new window of the app, whether or not it has one.
    fn another(&mut self, id: &str) -> Do<Message> {
        match self.data.apps.get(id).map(apps::App::new_window) {
            Some(words) => self.effect(Effect::Exec(words)),
            None => Do::none(),
        }
    }

    fn pointer(&mut self, output: String, pointer: Pointer) -> Do<Message> {
        match pointer {
            Pointer::Enter(id) => {
                if let Some(pressed) = self.pressed.clone()
                    && pressed != id
                {
                    let mut s = self.data.settings.clone();
                    let apps = &self.data.apps;
                    // Pins may name an app by another id than the button.
                    let pin = |id: &str| {
                        s.taskbar
                            .pins
                            .iter()
                            .find(|p| apps.get(p).is_some_and(|a| a.id == id))
                            .cloned()
                    };
                    if let (Some(from), Some(to)) = (pin(&pressed), pin(&id)) {
                        apps::reorder(&mut s.taskbar.pins, &from, &to);
                        self.dragged = true;
                        return self.change(s);
                    }
                    return Do::none();
                }
                self.hovered = Some((output, id.clone()));
                self.hover_serial += 1;
                if id.starts_with('@') {
                    return Do::none();
                }
                if self.preview.as_ref().is_some_and(|p| p.task != id) {
                    return self.show_preview();
                }
                if self.preview.is_none() {
                    ext::after(300, Ext::Hover(self.hover_serial));
                }
                Do::none()
            }
            Pointer::Exit(id) => {
                if self.hovered.as_ref().is_some_and(|h| h.1 == id) {
                    self.hovered = None;
                    self.hover_serial += 1;
                    if self.preview.is_some() {
                        ext::after(350, Ext::Unhover(self.hover_serial));
                    }
                }
                Do::none()
            }
            Pointer::Press(id) => {
                self.pressed = Some(id);
                self.dragged = false;
                Do::none()
            }
            Pointer::Release(id) => {
                let was = self.pressed.take();
                if std::mem::take(&mut self.dragged) || was.as_deref() != Some(&id) {
                    return Do::none();
                }
                let Some(task) = self.data.tasks().into_iter().find(|t| t.id == id) else {
                    return Do::none();
                };
                let closed = self.close_flyout();
                let preview = self.close_preview();
                // Shift+click starts another one.
                let done = if !task.windows.is_empty() && link::shift_held() {
                    self.another(&task.id)
                } else {
                    self.click_task(&task)
                };
                Do::batch([closed, preview, done])
            }
            Pointer::New(id) => {
                let closed = self.close_flyout();
                let preview = self.close_preview();
                Do::batch([closed, preview, self.another(&id)])
            }
            Pointer::Menu(id) => {
                let tasks = self.data.tasks();
                let Some(i) = tasks.iter().position(|t| t.id == id) else {
                    return Do::none();
                };
                let x = nexus_ui::pointer_x();
                let kind = bar::task_menu(&self.data, &tasks[i], x);
                self.open(output, kind)
            }
        }
    }

    /// A shortcut the window manager passed on.
    fn action(&mut self, name: &str, under: Option<&str>) -> Do<Message> {
        if let Some(place) = name.strip_prefix("desktop-menu ") {
            return self.desktop_menu(place, under);
        }
        let choosing = matches!(self.flyout.as_ref().map(|f| &f.kind), Some(Kind::Project));
        match name {
            "project-screen" if choosing => {
                return self.with_panel(|p, d| p.input(Input::Cycle, d));
            }
            "project-screen-release" if choosing => {
                return self.with_panel(|p, d| p.input(Input::Release, d));
            }
            "project-screen-release" => return Do::none(),
            _ => {}
        }
        let here = under
            .filter(|o| self.data.output(o).is_some())
            .map_or_else(|| self.here(), str::to_owned);
        let kind = match name {
            "start" => Kind::Start,
            "search" => Kind::Find,
            "search-centre" => Kind::Search,
            "quick-settings" => Kind::Quick,
            "project-screen" => Kind::Project,
            "connect-device" if crate::cast::installed() => Kind::Cast(None),
            // For whatever takes screenshots.
            "screenshot-taken" => {
                sys::effects().play(sounds::Event::Screenshot);
                return Do::none();
            }
            "notifications" => Kind::Calendar,
            "widgets" => Kind::Widgets,
            "clipboard-history" => Kind::Clipboard,
            "emoji" => Kind::Emoji,
            "run" => Kind::Run,
            "calculator" => {
                return self.effect(Effect::Exec(vec!["nexus-calc".into()]));
            }
            // The bar opens on the screen with the pointer.
            "snip" | "snip-screen" | "screenshot-screen" | "record-screen" => {
                let mut words = vec!["nexus-snip".into()];
                match name {
                    "snip-screen" => words.push("--full".into()),
                    "screenshot-screen" => words.push("--now".into()),
                    "record-screen" => words.push("--record".into()),
                    _ => {}
                }
                words.extend(["--on".into(), here]);
                return self.effect(Effect::Exec(words));
            }
            "files" => return self.effect(Effect::Exec(vec!["nexus-files".into()])),
            "task-manager" => {
                return self.effect(Effect::Exec(vec!["nexus-tasks".into()]));
            }
            "settings" => return self.effect(Effect::Exec(vec!["nexus-settings".into()])),
            "power-menu" | "secure-menu" => Kind::Power,
            "snap-layouts" => Kind::Snap,
            "focus-taskbar" => return self.focus_bar(Role::TaskBar),
            "in-use" => return self.marks(marks::Msg::Toggle(here)),
            "focus-status" => return self.focus_bar(Role::TopBar),
            "on-screen-keyboard" => return self.set_osk(self.osk.is_none()),
            "lock" if session::can_lock() => return self.effect(Effect::Session(Verb::Lock)),
            _ => {
                // A shortcut of the person's own that starts a program.
                if let Some(id) = name.strip_prefix(nexus_config::shortcuts::APP) {
                    return self.effect(Effect::Launch(id.to_owned()));
                }
                if let Some(done) = self.hardware_key(name, under) {
                    return done;
                }
                if let Some(layout) = name.strip_prefix("layout-changed ") {
                    self.data.layout = layout.to_owned();
                    if let Some(osk) = &mut self.osk {
                        osk.follow_layout(&self.data.layout, self.wayland.as_ref());
                    }
                    return self.show_notice(Notice::Layout(layout.to_owned()));
                }
                if let Some(n) = name
                    .strip_prefix("taskbar-")
                    .and_then(|n| n.parse::<usize>().ok())
                    && let Some(task) = n
                        .checked_sub(1)
                        .and_then(|i| self.data.tasks().into_iter().nth(i))
                {
                    return self.click_task(&task);
                }
                return Do::none();
            }
        };
        self.open(here, kind)
    }

    /// `place` is "x y" in the desktop's own coordinates.
    fn desktop_menu(&mut self, place: &str, under: Option<&str>) -> Do<Message> {
        let mut at = place.split(' ').map_while(|n| n.parse::<i32>().ok());
        let (Some(x), Some(y)) = (at.next(), at.next()) else {
            return Do::none();
        };
        let Some(o) = under.and_then(|name| self.data.output(name)) else {
            return Do::none();
        };
        let kind = desktop::menu(
            &o.name,
            &self.data.settings.wallpaper,
            (x - o.work_area.x) as f32,
            (y - o.work_area.y) as f32,
        );
        let output = o.name.clone();
        self.open(output, kind)
    }

    /// Programs whose windows are new were just used. The windows that were
    /// there when the shell started were not.
    fn note_used(&mut self, windows: &[WindowInfo]) {
        let before = self
            .seen_windows
            .replace(windows.iter().map(|w| w.id).collect());
        let Some(before) = before else { return };
        for w in windows.iter().filter(|w| !before.contains(&w.id)) {
            if let Some(app) = self.data.apps.of_window(&w.app_id) {
                nexus_config::used::record(nexus_config::used::Kind::App, &app.id);
            }
        }
    }

    fn compositor(&mut self, event: Compositor) -> Do<Message> {
        match event {
            Compositor::Windows { windows } => {
                self.note_used(&windows);
                if let Some(memory) = &self.memory {
                    let windows = windows.iter().map(|w| nexus_memory::Window {
                        pid: w.pid,
                        app_id: w.app_id.clone(),
                    });
                    memory.send(nexus_memory::Command::Windows(windows.collect()));
                }
                if let Some(w) = windows.iter().find(|w| w.focused) {
                    self.data.last_focused = Some(w.id);
                }
                self.data.windows = windows;
                self.sound_context();
                let marks = self.sync_marks();
                if self
                    .data
                    .windows
                    .iter()
                    .any(|w| self.data.apps.of_window(&w.app_id).is_none())
                {
                    self.data.reload_apps();
                } else {
                    self.data.learn_icons();
                }
                self.announce_icons();
                self.refresh_flyout();
                // A window closed or opened changes the cards.
                if let Some(p) = &self.preview {
                    let now: Vec<u64> = self
                        .data
                        .tasks()
                        .iter()
                        .find(|t| t.id == p.task)
                        .map(|t| t.windows.iter().map(|w| w.id).take(8).collect())
                        .unwrap_or_default();
                    if now != p.windows {
                        let (output, task, had) =
                            (p.output.clone(), p.task.clone(), !p.windows.is_empty());
                        let preview = if had && now.is_empty() {
                            self.close_preview()
                        } else {
                            self.preview_of(output, task)
                        };
                        return Do::batch([marks, preview]);
                    }
                }
                marks
            }
            Compositor::Outputs { outputs } => {
                let switched = outputs.iter().filter(|o| o.shows_desktop()).find(|o| {
                    self.data
                        .output(&o.name)
                        .is_some_and(|old| old.active_workspace != o.active_workspace)
                });
                let switched = switched.map(|o| o.name.clone());
                self.outputs_changed(outputs);
                self.icon_rects.clear();
                let surfaces = self.sync_surfaces();
                self.announce_icons();
                if let Some(output) = switched {
                    self.show_maps();
                    self.hover_serial += 1;
                    self.data.maps.flash = Some((output, self.hover_serial));
                    ext::after(1200, Ext::MapsTimeout(self.hover_serial));
                }
                self.refresh_flyout();
                let osk = if self
                    .osk
                    .as_ref()
                    .is_some_and(|o| self.data.output(&o.output).is_none())
                {
                    self.set_osk(false)
                } else {
                    self.resize_osk()
                };
                let ask = self.ask_to_keep();
                Do::batch([surfaces, osk, ask])
            }
            Compositor::Notice { title, body, brief } => {
                if brief {
                    return self.show_notice(Notice::Said(body));
                }
                self.next_toast += 1;
                let id = u32::MAX - self.next_toast;
                let mut note = Note::new(id, "NexusOS", &title, &body);
                note.silent = true;
                note.transient = true;
                note.timeout_ms = Some(9000);
                self.notify(note)
            }
            Compositor::Action { name, output } => self.action(&name, output.as_deref()),
            Compositor::Lock { caps, num } => {
                let notice = caps.map(Notice::Caps).or(num.map(Notice::Num));
                notice.map_or_else(Do::none, |n| self.show_notice(n))
            }
            Compositor::Remote { from } => {
                let reduce = self.data.settings.appearance.reduce_motion;
                self.data.marks.set_remote(from, reduce);
                self.sync_marks()
            }
            Compositor::Guarded { on } => {
                self.data.guarded = on;
                if let Some(memory) = &self.memory {
                    memory.send(nexus_memory::Command::Guarded(on));
                }
                let limit = self.sync_limit();
                if on {
                    // Behind the lock screen nobody could answer.
                    let resumed = self.memory_go_on();
                    return Do::batch([limit, resumed, self.set_osk(false)]);
                }
                limit
            }
            Compositor::Break { stand } => {
                // Never into a call or in front of people watching the screen.
                if self.data.marks.in_call() || self.data.marks.screen_is_seen() {
                    return Do::none();
                }
                let (title, body) = if stand {
                    ("Stand up", "You have been at the screen for an hour.")
                } else {
                    ("Look away for 20 seconds", "Look at something far off.")
                };
                self.next_toast += 1;
                let mut note = Note::new(u32::MAX - self.next_toast, "NexusOS", title, body);
                note.silent = true;
                note.transient = true;
                note.timeout_ms = Some(20_000);
                self.notify(note)
            }
            Compositor::Limit { window, app } => {
                self.limit.due = window.map(|w| (w, app));
                self.sync_limit()
            }
        }
    }

    fn ext(&mut self, event: Ext) -> Do<Message> {
        match event {
            Ext::AgendaChanged => {
                if let Some(f) = &mut self.flyout {
                    f.panel.refresh(&self.data);
                }
                Do::none()
            }
            Ext::PanelGone(serial) => {
                if self.leaving.as_ref().is_some_and(|l| l.1 == serial) {
                    return self.drop_leaving();
                }
                Do::none()
            }
            Ext::Cast(view) => {
                self.data.cast = view;
                if let Some(f) = &mut self.flyout {
                    f.panel.refresh(&self.data);
                }
                Do::none()
            }
            Ext::Tray(event) => {
                let data = &mut self.data;
                let then = data.tray.event(event, data.ui, &data.settings);
                self.tray_then(then)
            }
            Ext::CastOffer(file) => {
                let output = self.here();
                self.open(output, Kind::Cast(Some(file)))
            }
            Ext::InUse(uses) => {
                if let Some(memory) = &self.memory {
                    let users = uses
                        .iter()
                        .map(|u| (i32::try_from(u.pid).unwrap_or(0), u.app_id.clone()));
                    memory.send(nexus_memory::Command::Busy(users.collect()));
                }
                for u in &uses {
                    let icon = self
                        .data
                        .apps
                        .get(&u.app_id)
                        .map_or_else(|| u.app_id.clone(), |a| a.entry.icon.clone());
                    self.data.icons.learn(&u.app_id, &icon);
                }
                let reduce = self.data.settings.appearance.reduce_motion;
                let was = self.data.marks.recording().is_some();
                self.data.marks.set(uses, reduce);
                // A sound as it starts, then quiet until it has ended.
                let is = self.data.marks.recording().is_some();
                if is && !was {
                    sys::effects().play(sounds::Event::RecordingStart);
                }
                self.sound_context();
                if was && !is {
                    sys::effects().play(sounds::Event::RecordingStop);
                }
                self.sync_marks()
            }
            Ext::MarkSlot(output, right) => {
                self.data.marks.slot(output, right);
                self.sync_marks()
            }
            Ext::MarkTick(clock) => {
                self.data.marks.tick(clock);
                Do::none()
            }
            Ext::MarkShrink(serial) => {
                self.data.marks.shrink(serial);
                self.sync_marks()
            }
            Ext::Layout(layout) => {
                self.data.layout = layout;
                if let Some(osk) = &mut self.osk {
                    osk.follow_layout(&self.data.layout, self.wayland.as_ref());
                }
                Do::none()
            }
            Ext::Compositor(event) => self.compositor(event),
            Ext::Notice(notes::Request::Notify(note)) => self.notify(*note),
            Ext::Notice(notes::Request::Close(id)) => {
                self.held.retain(|n| n.id != id);
                self.dismiss(id, 3);
                self.sync_toasts()
            }
            Ext::NotifyReady(server) => {
                self.server = Some(server);
                Do::none()
            }
            Ext::Copied(entry) => {
                if self.data.settings.clipboard.history {
                    self.data.clips.push(entry.content);
                }
                Do::none()
            }
            Ext::SettingsChanged => {
                let settings = nexus_config::load().settings;
                if settings == self.data.settings {
                    self.sync_osk()
                } else {
                    let applied = self.apply(settings);
                    Do::batch([applied, self.follow_wallpaper()])
                }
            }
            Ext::Tone(tone) => {
                self.tone = tone;
                self.follow_wallpaper()
            }
            Ext::IndexChanged => {
                if matches!(
                    self.flyout.as_ref().map(|f| &f.kind),
                    Some(Kind::Start | Kind::Search | Kind::Find)
                ) {
                    self.refresh_flyout();
                }
                Do::none()
            }
            Ext::Expire(serial) => {
                let Some(at) = self.toasts.iter().position(|t| t.serial == serial) else {
                    return Do::none();
                };
                let id = self.toasts.remove(at).note;
                if self.data.notes.get(id).is_some_and(|n| n.transient) {
                    self.dismiss(id, 1);
                } else if let Some(server) = &self.server {
                    server.closed(id, 1);
                }
                self.sync_toasts()
            }
            Ext::Memory(event) => self.memory_event(event),
            Ext::OfferFace => {
                let mut note = Note::new(
                    FACE_NOTE,
                    "NexusOS",
                    "Set up face unlock",
                    "Sign in by looking at this computer.",
                );
                // A click on the words does the same as the button.
                note.actions = vec![("default".into(), "Set up".into()), ("setup".into(), "Set up".into())];
                note.timeout_ms = None;
                // Once for an account, whatever the person does with it.
                if let Some(marker) = face_offered() {
                    if let Some(parent) = marker.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(marker, "");
                }
                self.notify(note)
            }
            Ext::Say { title, body } => {
                self.next_toast += 1;
                // Far above the ids the notification server hands out.
                let id = u32::MAX - self.next_toast;
                self.notify(Note::new(id, "NexusOS", &title, &body))
            }
            Ext::Blockers(verb, mut blockers) => {
                blockers.extend(self.data.windows.iter().map(|w| {
                    if w.title.is_empty() {
                        self.data.apps.name_of(&w.app_id)
                    } else {
                        w.title.clone()
                    }
                }));
                if blockers.is_empty() {
                    session::run(verb);
                    Do::none()
                } else {
                    let here = self.here();
                    self.open(here, Kind::Confirm(verb, blockers))
                }
            }
            Ext::Cities(found) => self.with_panel(|p, d| p.input(Input::Cities(found), d)),
            Ext::Weather => {
                self.read_weather();
                Do::none()
            }
            Ext::Hover(serial) => {
                if serial == self.hover_serial && self.preview.is_none() {
                    self.show_preview()
                } else {
                    Do::none()
                }
            }
            Ext::Unhover(serial) => {
                if serial != self.hover_serial {
                    return Do::none();
                }
                if self.revealed.take().is_some() {
                    return self.sync_surfaces();
                }
                self.close_preview()
            }
            Ext::Countdown(serial) => {
                if serial != self.countdown || self.data.screens.deadline().is_none() {
                    return Do::none();
                }
                if let Some(request) = self.data.screens.expire(Instant::now()) {
                    if let Err(err) = link::request(&request) {
                        eprintln!("nexus-shell: cannot go back to the old screens: {err}");
                    }
                    return match self.flyout.as_ref().map(|f| &f.kind) {
                        Some(Kind::Keep) => self.close_flyout(),
                        _ => Do::none(),
                    };
                }
                self.count();
                Do::none()
            }
            Ext::Flash => {
                if self.flash.is_some() {
                    return Do::none();
                }
                self.hover_serial += 1;
                let (id, opened) = open_surface(surfaces::flash());
                self.flash = Some((id, self.hover_serial));
                ext::after(180, Ext::FlashDone(self.hover_serial));
                opened
            }
            Ext::FlashDone(serial) => match self.flash {
                Some((id, at)) if at == serial => {
                    self.flash = None;
                    close_surface(id)
                }
                _ => Do::none(),
            },
            Ext::FocusEnd(until) => {
                if self.data.settings.wellbeing.focus_until == until {
                    return self.focus();
                }
                Do::none()
            }
            Ext::MapsTimeout(serial) => {
                if self.data.maps.flash.as_ref().is_some_and(|f| f.1 == serial) {
                    self.data.maps.flash = None;
                }
                Do::none()
            }
            Ext::OsdTimeout(serial) => {
                if let Some(pill) = &mut self.osd
                    && pill.serial == serial
                {
                    pill.leave();
                    ext::after(notice::LEAVING, Ext::OsdGone(serial));
                }
                Do::none()
            }
            Ext::OsdGone(serial) => {
                if self
                    .osd
                    .as_ref()
                    .is_some_and(|o| o.serial == serial && o.leaving)
                {
                    if std::env::var_os("NEXUS_DEBUG_SEARCH").is_some() {
                        eprintln!("nexus-shell: notice gone");
                    }
                    return self
                        .osd
                        .take()
                        .map_or_else(Do::none, |o| close_surface(o.id));
                }
                Do::none()
            }
            Ext::LongPress(press) => {
                self.with_panel(|p, d| p.input(Input::Quick(quick::Do::LongPress(press)), d))
            }
            Ext::EdgeHold(hold) => {
                self.with_panel(|p, d| p.input(Input::Quick(quick::Do::Held(hold)), d))
            }
        }
    }

    /// A press or release, for quick settings' long press and dragging.
    fn panel_touch(&mut self, what: quick::Do) -> Do<Message> {
        if !matches!(self.flyout.as_ref().map(|f| &f.kind), Some(Kind::Quick)) {
            return Do::none();
        }
        self.with_panel(|p, d| p.input(Input::Quick(what), d))
    }

    fn update(&mut self, message: Message) -> Do<Message> {
        match message {
            Message::Ext(event) => self.ext(event),
            Message::Marks(message) => self.marks(message),
            Message::Osk(message) => self.osk_msg(message),
            Message::Limit(message) => {
                self.limit.choose(message);
                Do::none()
            }
            Message::Ignore => Do::none(),
            Message::Minute => {
                self.data.now = chrono::Local::now();
                self.data.update_waiting = update_waits();
                self.fetch_weather();
                self.night();
                self.sound_context();
                // A timer does not count the time asleep.
                let wellbeing = &self.data.settings.wellbeing;
                let over = wellbeing.focus_until != 0
                    && wellbeing.focus_left(self.data.now.timestamp()).is_none();
                let focus = if over { self.focus() } else { Do::none() };
                Do::batch([focus, self.theme_by_time()])
            }
            Message::Do(effect) => self.effect(effect),
            Message::Input(input) => {
                if let Input::Text(typed) = &input
                    && let Some(early) = self.flyout.as_mut().and_then(|f| f.early.as_mut())
                    && early.at.elapsed() < STALE
                    && let Some(new) = early.news(typed)
                {
                    return self.typed_early(new.to_string());
                }
                if let Some(open) = &mut self.flyout {
                    open.early = None;
                }
                let field = self.flyout.as_ref().and_then(|f| f.panel.field());
                let task = self.with_panel(|p, d| p.input(input, d));
                if let Some(open) = &mut self.flyout
                    && open.panel.field() != field
                {
                    open.focusing = 4;
                }
                task
            }
            Message::Open(output, kind) => self.open(output, kind),
            Message::Tray(message) => {
                let x = nexus_ui::pointer_x();
                let data = &mut self.data;
                let then = data.tray.message(message, &data.settings, x);
                self.tray_then(then)
            }
            Message::TaskBarMenu(output) => {
                let x = nexus_ui::pointer_x();
                let kind = bar::bar_menu(&self.data, x);
                self.open(output, kind)
            }
            Message::TopBarMenu(output) => {
                let x = nexus_ui::pointer_x();
                self.open(output, desktop::top_bar_menu(x))
            }
            Message::CloseFlyout => {
                // Looking away from the question answers it with "no".
                if matches!(self.flyout.as_ref().map(|f| &f.kind), Some(Kind::Keep)) {
                    self.keep(false)
                } else {
                    self.close_flyout()
                }
            }
            Message::Sys(msg) => self.system(msg),
            Message::Animate => {
                self.data.status.tick(Instant::now());
                Do::none()
            }
            Message::Position => Do::none(),
            Message::Pointer(output, pointer) => self.pointer(output, pointer),
            Message::PreviewKeep => {
                self.hover_serial += 1;
                Do::none()
            }
            Message::Key(id, key, modifiers, status) => {
                if self.limit.owns(id) {
                    self.limit.key(&key, modifiers.shift());
                    return Do::none();
                }
                if self.bar_focus.is_some_and(|f| f.1 == id) {
                    return self.bar_key(&key, modifiers.shift());
                }
                if self.data.marks.is_open() && self.data.marks.owns(id) {
                    return match self.data.marks.key(&key, modifiers) {
                        Some(message) => self.marks(message),
                        None => Do::none(),
                    };
                }
                if self.flyout.as_ref().is_none_or(|f| f.id != id) {
                    return Do::none();
                }
                // Typed before the field has been given the keyboard: kept.
                if let Some(open) = &self.flyout
                    && open.focusing > 0
                    && matches!(open.kind, Kind::Start | Kind::Search | Kind::Find)
                    && let Some(early) = early(&key, modifiers, status)
                {
                    return self.typed_early(early);
                }
                if key == Key::Named(Named::Escape) {
                    if matches!(self.flyout.as_ref().map(|f| &f.kind), Some(Kind::Keep)) {
                        return self.keep(false);
                    }
                    let data = &self.data;
                    let back = self.flyout.as_mut().and_then(|f| f.panel.back(data));
                    return match back {
                        Some(effects) => {
                            let tasks: Vec<_> =
                                effects.into_iter().map(|e| self.effect(e)).collect();
                            Do::batch(tasks)
                        }
                        None => self.close_flyout(),
                    };
                }
                let press = Press { key, modifiers };
                self.with_panel(|p, d| p.key(&press, d))
            }
            Message::CursorIn(id) => {
                if self.preview.as_ref().is_some_and(|p| p.id == id) {
                    self.hover_serial += 1;
                    return Do::none();
                }
                let bar = self
                    .surfaces
                    .iter()
                    .find(|s| s.id == id && s.role == Role::TaskBar)
                    .map(|s| s.output.clone());
                match bar {
                    Some(output) if self.data.settings.taskbar.auto_hide => {
                        self.hover_serial += 1;
                        self.revealed = Some(output);
                        self.sync_surfaces()
                    }
                    _ => Do::none(),
                }
            }
            Message::CursorOut(id) => {
                let preview = self.preview.as_ref().is_some_and(|p| p.id == id);
                let hidden_bar = self.revealed.is_some()
                    && self
                        .surfaces
                        .iter()
                        .any(|s| s.id == id && s.role == Role::TaskBar);
                if preview || hidden_bar {
                    self.hover_serial += 1;
                    ext::after(500, Ext::Unhover(self.hover_serial));
                }
                if self.surfaces.iter().any(|s| s.id == id) {
                    self.hovered = None;
                }
                Do::none()
            }
            Message::Map(map) => {
                if map.is_some() {
                    self.show_maps();
                }
                self.data.maps.hover = map;
                Do::none()
            }
            Message::Pressed => self.panel_touch(quick::Do::Pressed),
            Message::Released => {
                self.data.tray.released();
                // A drag let go away from any button.
                if self.hovered.is_none() {
                    self.pressed = None;
                    self.dragged = false;
                }
                self.panel_touch(quick::Do::Released)
            }
            Message::Frame(id) => {
                // Only the panel's own frames count: the bar animates too, often
                // before the panel exists.
                if let Some(open) = &mut self.flyout
                    && open.id == id
                    && let Some(asked) = open.asked.take()
                {
                    eprintln!(
                        "nexus-shell: {} first picture in {:.1} ms",
                        open.kind.name(),
                        asked.elapsed().as_secs_f64() * 1000.0
                    );
                }
                if let Some(open) = &mut self.flyout
                    && open.id == id
                    && open.focusing > 0
                {
                    open.focusing -= 1;
                    if let Some(field) = open.panel.field() {
                        return Do::batch([
                            iced::widget::operation::focus(field),
                            iced::widget::operation::move_cursor_to_end(field),
                        ]);
                    }
                }
                Do::none()
            }
            _ => Do::none(),
        }
    }

    fn panel_view<'a>(&'a self, open: &'a Open) -> Element<'a, Message> {
        let data = &self.data;
        let area = data.output(&open.output).map(|o| o.work_area);
        let room = area.map_or(
            Room {
                width: 1280.0,
                height: 720.0,
            },
            |a| Room {
                width: a.w as f32,
                height: a.h as f32,
            },
        );
        flyouts::overlay(
            open.panel.as_ref(),
            open.kind.name(),
            data,
            &open.appear,
            room,
        )
    }

    /// What the window shows. The layer around it keeps clicks where they were made.
    fn view(&self, window: window::Id) -> Element<'_, Message> {
        nexus_ui::steady(self.parts(window))
    }

    fn parts(&self, window: window::Id) -> Element<'_, Message> {
        let data = &self.data;
        if let Some(open) = self.flyout.as_ref().filter(|f| f.id == window) {
            return self.panel_view(open);
        }
        if let Some((open, _)) = self.leaving.as_ref().filter(|f| f.0.id == window) {
            return self.panel_view(open);
        }
        if data.marks.owns(window) {
            return data.marks.view(data, window);
        }
        if self.limit.owns(window) {
            return self.limit.view(data);
        }
        if let Some(s) = self.surfaces.iter().find(|s| s.id == window) {
            let Some(output) = data.output(&s.output) else {
                return Space::new().into();
            };
            let focus = self.bar_focus.filter(|f| f.1 == window).map(|f| f.2);
            return if s.role == Role::TopBar {
                topbar::view(data, output, focus)
            } else {
                let hovered = self
                    .hovered
                    .as_ref()
                    .filter(|h| h.0 == s.output)
                    .map(|h| h.1.as_str());
                container(bar::view(data, output, bar::State { hovered, focus }))
                    .height(Length::Fill)
                    .into()
            };
        }
        if self.flash.is_some_and(|f| f.0 == window) {
            let tint = data.ui.accent().scale_alpha(0.45);
            return container(Space::new().width(Length::Fill).height(Length::Fill))
                .style(move |_| container::Style {
                    background: Some(tint.into()),
                    ..container::Style::default()
                })
                .into();
        }
        if self.toast_surface.is_some_and(|t| t.0 == window) {
            return self.toast_view();
        }
        if let Some(pill) = self.osd.as_ref().filter(|o| o.id == window) {
            return pill.view(data);
        }
        if let Some(p) = self.preview.as_ref().filter(|p| p.id == window) {
            return self.preview_view(p);
        }
        if let Some(osk) = self.osk.as_ref().filter(|o| o.surface == window) {
            return osk.view(&self.data);
        }
        Space::new().into()
    }

    fn toast_view(&self) -> Element<'_, Message> {
        let ui = self.data.ui;
        let mut list = column![].spacing(8);
        for toast in &self.toasts {
            if let Some(note) = self.data.notes.get(toast.note) {
                list = list.push(
                    ui.panel(flyouts::calendar::note_card(note, ui, false, true), 12.0)
                        .padding(TOAST_EDGE)
                        .width(Length::Fill)
                        .height(self.toast_height(note)),
                );
            }
        }
        container(list)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::End)
            .into()
    }

    fn preview_view(&self, preview: &Preview) -> Element<'_, Message> {
        let data = &self.data;
        let ui = data.ui;
        let task = data.tasks().into_iter().find(|t| t.id == preview.task);
        let mut cards = row![].spacing(CARD_GAP);
        match task {
            Some(task) if !task.windows.is_empty() => {
                for w in task.windows.iter().filter(|w| preview.windows.contains(&w.id)) {
                    let title = if w.title.is_empty() {
                        task.name.clone()
                    } else {
                        w.title.clone()
                    };
                    let id = w.id;
                    let show = || Some(Message::Do(Effect::Ipc(Request::Focus { id })));
                    let name = ui
                        .row_button(
                            container(text(title).size(13).wrapping(text::Wrapping::None))
                                .clip(true),
                            show(),
                            false,
                            false,
                        )
                        .width(Length::Fill)
                        .height(CARD_TITLE);
                    let close = ui
                        .icon_button(
                            ui.symbol(glyph::CLOSE, 14.0),
                            Some(Message::Do(Effect::Ipc(Request::Close { id }))),
                            false,
                            false,
                        )
                        .width(CARD_TITLE)
                        .height(CARD_TITLE);
                    // The window manager draws the picture over this.
                    let picture = ui
                        .row_button(
                            Space::new().width(Length::Fill).height(Length::Fill),
                            show(),
                            false,
                            false,
                        )
                        .height(CARD_PICTURE);
                    cards = cards.push(
                        column![row![name, close].align_y(Alignment::Center), picture]
                            .spacing(CARD_GAP / 2.0)
                            .width(preview.card),
                    );
                }
            }
            Some(task) => {
                cards = cards.push(
                    container(ui.text(task.name))
                        .height(36)
                        .align_y(Alignment::Center)
                        .padding([0, 12]),
                );
            }
            None => {}
        }
        let panel = ui
            .panel(cards, 12.0)
            .padding(CARD_PAD)
            .width(Length::Fill)
            .height(Length::Fill);
        mouse_area(panel).on_enter(Message::PreviewKeep).into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![
            Subscription::run(ext::stream).map(Message::Ext),
            Subscription::run(clock::minutes).map(|()| Message::Minute),
            iced::event::listen_with(listen),
            Subscription::run(sys::stream).map(Message::Sys),
        ];
        // Timers only while something on screen moves by itself.
        let quick = self
            .flyout
            .as_ref()
            .is_some_and(|f| matches!(f.kind, Kind::Quick));
        // The open panel's charging battery breathes.
        let breathing = quick
            && !self.data.settings.appearance.reduce_motion
            && matches!(self.data.sys.battery(), Some((_, Cell::Charging)));
        if breathing && !self.data.status.animating() {
            all.push(iced::time::every(Duration::from_millis(100)).map(|_| Message::Animate));
        }
        if self.data.status.animating() {
            all.push(iced::time::every(status::TICK).map(|_| Message::Animate));
        }
        if self.osk.as_ref().is_some_and(osk::DesktopOsk::repeating) {
            all.push(iced::time::every(Duration::from_millis(25)).map(|_| Message::Osk(osk::Msg::RepeatTick)));
        }
        let playing = self
            .data
            .sys
            .media
            .active_player()
            .is_some_and(|p| p.status == media::Status::Playing);
        if playing
            && self
                .flyout
                .as_ref()
                .is_some_and(|f| matches!(f.kind, Kind::Quick))
        {
            all.push(iced::time::every(Duration::from_secs(1)).map(|_| Message::Position));
        }
        // Frames only while something is still moving in.
        if self
            .flyout
            .as_ref()
            .is_some_and(|f| !f.appear.done() || f.focusing > 0 || f.panel.animating())
            || self.leaving.as_ref().is_some_and(|f| f.0.panel.animating())
            || self.data.maps.appear.is_some_and(|a| !a.done())
            || self.osd.as_ref().is_some_and(Pill::animating)
            || self.data.marks.animating()
            || self.osk.as_ref().is_some_and(|o| !o.appear.done())
        {
            all.push(iced::event::listen_raw(drawn));
        }
        Subscription::batch(all)
    }
}

pub fn run() -> Result<(), iced_layershell::Error> {
    daemon(
        Shell::boot,
        || "nexus-shell".to_owned(),
        Shell::update,
        Shell::view,
    )
    .subscription(Shell::subscription)
    .style(move |shell: &Shell, _: &iced::Theme| iced::theme::Style {
        background_color: iced::Color::TRANSPARENT,
        text_color: shell.data.ui.ink(),
    })
    .settings(LayerSettings {
        layer_settings: LayerShellSettings {
            start_mode: StartMode::Background,
            ..LayerShellSettings::default()
        },
        fonts: vec![nexus_ui::FONT_UI.into(), nexus_ui::FONT_MONO.into()],
        default_font: nexus_ui::ui_font(),
        default_text_size: TEXT.into(),
        antialiasing: true,
        ..LayerSettings::default()
    })
    .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_the_firmware_handles_are_told() {
        let watched = |brightness, muted, airplane| Watched {
            brightness: Some(brightness),
            microphone: Some(("mic".into(), muted)),
            airplane: Some((true, true, airplane)),
        };
        let before = watched(50, false, false);
        assert_eq!(outside(&before, &before), None);
        assert_eq!(
            outside(&before, &watched(60, false, false)),
            Some(Notice::Brightness(None))
        );
        assert_eq!(
            outside(&before, &watched(50, true, false)),
            Some(Notice::Microphone(true))
        );
        assert_eq!(
            outside(&before, &watched(50, false, true)),
            Some(Notice::Airplane(true))
        );
        // A service that has only now appeared is not a key.
        let mut late = watched(50, false, true);
        late.airplane = Some((true, false, true));
        assert_eq!(outside(&before, &late), None);
    }
}

#[cfg(test)]
mod early_tests {
    use super::*;
    use iced::event::Status;

    #[test]
    fn a_letter_the_field_took_is_not_added_again() {
        let e = Key::Character("e".into());
        let none = Modifiers::default();
        assert_eq!(early(&e, none, Status::Ignored), Some("e".into()));
        assert_eq!(early(&e, none, Status::Captured), None);
        assert_eq!(early(&e, Modifiers::CTRL, Status::Ignored), None);
    }

    #[test]
    fn preview_cards_fit_the_screen() {
        for (n, room) in [(1, 1280.0), (3, 1280.0), (8, 1024.0)] {
            let (width, height, card) = preview_size(n, room);
            assert!(width as f32 <= room - 16.0);
            let last = picture_place(n - 1, card);
            assert!(last.x + last.w <= width as i32);
            assert!(last.y + last.h <= height as i32);
        }
        assert_eq!(preview_size(0, 1280.0).0, 260);
    }

    #[test]
    fn a_field_that_is_behind_adds_only_its_new_letter() {
        let held = |held: &str| Early {
            held: held.into(),
            ..Early::default()
        };
        // "tes" typed early, the field still empty, then "t".
        assert_eq!(held("tes").news("t"), Some('t'));
        // It showed "te" with the cursor in the middle.
        assert_eq!(held("te").news("tse"), Some('s'));
        // Two letters before it was redrawn.
        let mut two = held("t");
        assert_eq!(two.news("e"), Some('e'));
        two.held.push('e');
        assert_eq!(two.news("es"), Some('s'));
        // A letter taken away is not one added.
        assert_eq!(held("tes").news(""), None);
    }
}
