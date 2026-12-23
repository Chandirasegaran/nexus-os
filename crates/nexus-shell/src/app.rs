//! The state of the shell and what happens to it.

use crate::{
    apps::{self, Catalogue, Click, Task},
    bar::{self, Pointer},
    clipboard::{Content, History},
    clock,
    effect::Effect,
    ext::{self, Ext},
    flyouts::{self, Input, Kind, Panel, Press, Room, widgets},
    index, link, screens, search,
    session::{self, Verb},
    status,
    surfaces::{self, Role},
    sys::{self, Cmd, Sys},
    topbar, wayland,
};
use iced::{
    Alignment, Element, Event, Length, Padding, Subscription, Task as Do,
    keyboard::{self, Key, Modifiers, key::Named},
    mouse,
    widget::{Space, column, container, mouse_area, row, text},
    window,
};
use iced_layershell::{
    build_pattern::daemon,
    reexport::{KeyboardInteractivity, NewLayerShellSettings},
    settings::{LayerShellSettings, Settings as LayerSettings, StartMode},
    to_layer_message,
};
use nexus_config::Settings;
use nexus_ipc::{Event as Compositor, OutputInfo, Rect, Request, WindowInfo};
use nexus_notifications::{self as notes, Center, Note, Urgency};
use nexus_system::{Update, audio, media, power, sounds};
use nexus_ui::{Ui, glyph, icons::Icons, motion::Appear};
use std::{
    collections::HashMap,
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
    pub clips: History,
    pub sys: Sys,
    pub status: status::Status,
    pub screens: screens::Screens,
    /// The night light's colour temperature now; 0 is off.
    pub night_kelvin: u32,
    pub now: chrono::DateTime<chrono::Local>,
    pub home: PathBuf,
    pub forecast: Option<widgets::Forecast>,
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
    /// When it was asked for, until its first picture is timed.
    asked: Option<Instant>,
}

struct Toast {
    serial: u32,
    note: u32,
}

struct Osd {
    id: window::Id,
    serial: u64,
    content: OsdContent,
}

#[derive(Debug, Clone)]
enum OsdContent {
    Text(&'static str, String),
    /// These read the service's state while shown.
    Volume,
    Microphone,
    Brightness,
    Media,
}

struct Preview {
    id: window::Id,
    task: String,
}

pub struct Shell {
    data: Data,
    surfaces: Vec<Surface>,
    flyout: Option<Open>,
    toasts: Vec<Toast>,
    toast_surface: Option<(window::Id, u32)>,
    next_toast: u32,
    osd: Option<Osd>,
    preview: Option<Preview>,
    server: Option<notes::Server>,
    wayland: Option<wayland::Handle>,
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
    Pointer(String, Pointer),
    PreviewKeep,
    Key(window::Id, Key, Modifiers),
    CursorIn(window::Id),
    CursorOut(window::Id),
    Released,
    /// This window was drawn.
    Frame(window::Id),
    /// The pointer is on a workspace map (output, index), or has left.
    Map(Option<(String, usize)>),
    Sys(sys::Msg),
    /// The next picture of a moving status icon.
    Animate,
    /// The playing song's position has moved on.
    Position,
}

fn listen(event: Event, _: iced::event::Status, id: window::Id) -> Option<Message> {
    match event {
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
            Some(Message::Key(id, key, modifiers))
        }
        Event::Mouse(mouse::Event::CursorEntered) => Some(Message::CursorIn(id)),
        Event::Mouse(mouse::Event::CursorLeft) => Some(Message::CursorOut(id)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => Some(Message::Released),
        _ => None,
    }
}

fn drawn(event: Event, _: iced::event::Status, id: window::Id) -> Option<Message> {
    matches!(event, Event::Window(window::Event::RedrawRequested(_))).then_some(Message::Frame(id))
}

fn open_surface(settings: NewLayerShellSettings) -> (window::Id, Do<Message>) {
    let id = window::Id::unique();
    (id, Do::done(Message::NewLayerShell { settings, id }))
}

fn close_surface(id: window::Id) -> Do<Message> {
    Do::done(Message::RemoveWindow(id))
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
        let done = std::process::Command::new("wtype").args(words).status();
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
            clips,
            sys: Sys::default(),
            status: status::Status::default(),
            screens: screens::Screens::default(),
            night_kelvin: 0,
            now: chrono::Local::now(),
            forecast: widgets::cached(),
            index: index::start(home.clone(), || ext::send(Ext::IndexChanged)),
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
        std::thread::spawn(|| match notes::serve(|r| ext::send(Ext::Notice(r))) {
            Ok(server) => ext::send(Ext::NotifyReady(server)),
            Err(err) => eprintln!("nexus-shell: no notifications: {err}"),
        });
        if let Err(err) = nexus_config::watch(|| ext::send(Ext::SettingsChanged)) {
            eprintln!("nexus-shell: settings changes are not noticed: {err}");
        }
        let mut shell = Self {
            data,
            surfaces: Vec::new(),
            flyout: None,
            toasts: Vec::new(),
            toast_surface: None,
            next_toast: 0,
            osd: None,
            preview: None,
            server: None,
            wayland,
            hovered: None,
            pressed: None,
            dragged: false,
            hover_serial: 0,
            revealed: None,
            bar_focus: None,
            icon_rects: HashMap::new(),
            weather_tried: None,
            night_skip: false,
            flash: None,
            countdown: 0,
            quiet: None,
        };
        shell.outputs_changed(link::outputs());
        shell.data.sys.hotspot_settings();
        shell.start_sounds();
        shell.night();
        // Before the first frame: the intro grows out of the Start button.
        shell.announce_icons();
        shell.fetch_weather();
        let task = shell.sync_surfaces();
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
        self.data.outputs = all.into_iter().filter(OutputInfo::shows_desktop).collect();
    }

    fn sound_context(&mut self) {
        let hour = chrono::Timelike::hour(&chrono::Local::now());
        let context = sounds::Context {
            do_not_disturb: self.data.settings.notifications.do_not_disturb,
            fullscreen_game: self
                .data
                .windows
                .iter()
                .any(|w| w.focused && w.state == "fullscreen"),
            recording: false,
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
        let scheduled = n.in_schedule(minutes);
        // Turned off by hand: only until the schedule's time is over.
        self.night_skip &= scheduled;
        let kelvin = if n.on || (scheduled && !self.night_skip) {
            n.temperature.clamp(2500, 6000)
        } else {
            0
        };
        if kelvin != self.data.night_kelvin {
            self.data.night_kelvin = kelvin;
            link::send(&Request::NightLight { kelvin });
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
        let event = self.data.sys.take(msg);
        self.update_status();
        let mut tasks = Vec::new();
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
            Some(sys::Msg::Power(Update::Event(power::Event::Failed { message }))) => {
                eprintln!("nexus-shell: power: {message}");
            }
            _ => {}
        }
        self.refresh_flyout();
        if let Some(open) = &mut self.flyout
            && open.panel.field() != field
        {
            open.focusing = 4;
        }
        Do::batch(tasks)
    }

    /// A key of the sound, brightness, music or airplane sort.
    fn hardware_key(&mut self, name: &str) -> Option<Do<Message>> {
        let sys = &mut self.data.sys;
        let content = match name {
            "volume-up" | "volume-down" => {
                let delta = if name == "volume-up" { 5 } else { -5 };
                sys::send(Cmd::Audio(audio::Command::Step {
                    input: false,
                    delta,
                }));
                OsdContent::Volume
            }
            "volume-mute" => {
                sys::send(Cmd::Audio(audio::Command::ToggleMute { input: false }));
                OsdContent::Volume
            }
            "volume-mic-mute" => {
                sys::send(Cmd::Audio(audio::Command::ToggleMute { input: true }));
                OsdContent::Microphone
            }
            "brightness-up" | "brightness-down" => {
                // Nothing to dim: say nothing.
                let now = sys.brightness_goal.or(sys.power.brightness)?;
                let next = if name == "brightness-up" {
                    now.saturating_add(5).min(100)
                } else {
                    now.saturating_sub(5).max(1)
                };
                sys.brightness_goal = Some(next);
                sys::send(Cmd::Power(power::Command::SetBrightness { percent: next }));
                OsdContent::Brightness
            }
            "media-play-pause" | "media-pause" | "media-stop" | "media-next" | "media-previous" => {
                let status = sys.media.active_player().map(|p| p.status)?;
                let command = match name {
                    "media-next" => media::Command::Next,
                    "media-previous" => media::Command::Previous,
                    "media-play-pause" => media::Command::PlayPause,
                    _ if status == media::Status::Playing => media::Command::PlayPause,
                    _ => return Some(Do::none()),
                };
                sys::send(Cmd::Media(command));
                OsdContent::Media
            }
            "airplane-mode" => {
                let on = !sys.airplane();
                let effect = self.effect(Effect::Airplane(on));
                let label = if on {
                    "Airplane mode on"
                } else {
                    "Airplane mode off"
                };
                let content = OsdContent::Text(glyph::PLANE, label.into());
                return Some(Do::batch([effect, self.show_osd(content, (280, 56))]));
            }
            _ => return None,
        };
        Some(self.show_osd(content, (280, 56)))
    }

    fn fetch_weather(&mut self) {
        let recently = self
            .weather_tried
            .is_some_and(|t| t.elapsed().as_secs() < 600);
        if self.data.settings.weather.city.is_some() && !recently {
            self.weather_tried = Some(std::time::Instant::now());
            widgets::refresh(
                self.data.settings.weather.city.as_ref(),
                self.data.forecast.as_ref(),
            );
        }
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

    fn sync_surfaces(&mut self) -> Do<Message> {
        let want = self.wanted();
        let mut tasks = Vec::new();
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

    /// Tell the window manager where each app's button is.
    fn announce_icons(&mut self) {
        let Some(output) = self.data.outputs.first() else {
            return;
        };
        let tasks = self.data.tasks();
        let l = bar::layout(&self.data, output.rect.w as f32, tasks.len());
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
        for (task, &(x, w)) in tasks.iter().zip(&l.tasks) {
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
            Some(open) => {
                // Nobody is looking for devices any more.
                if matches!(open.kind, Kind::Quick) && self.data.sys.bluetooth.discovering {
                    sys::send(Cmd::Bluetooth(nexus_system::bluetooth::Command::Discover {
                        on: false,
                    }));
                }
                close_surface(open.id)
            }
            None => Do::none(),
        }
    }

    fn open(&mut self, output: String, kind: Kind) -> Do<Message> {
        if let Some(open) = &self.flyout
            && open.kind.same(&kind)
        {
            return self.close_flyout();
        }
        let closed = self.close_flyout();
        let leave = self.leave_bar();
        let preview = self.close_preview();
        if matches!(kind, Kind::Start | Kind::Search) {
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
        let asked = Instant::now();
        let data = &self.data;
        let Some(panel) = flyouts::guard(|| flyouts::build(&kind, data)) else {
            return Do::batch([closed, leave, preview]);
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
            asked: std::env::var_os("NEXUS_DEBUG_SEARCH").map(|_| asked),
        });
        Do::batch([closed, leave, preview, opened])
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
        let closing = if effect.closes_panel() {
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
                self.change(s)
            }
            Effect::Dark(on) => {
                let mut s = self.data.settings.clone();
                s.appearance.dark = on;
                self.change(s)
            }
            Effect::Dnd(on) => {
                let mut s = self.data.settings.clone();
                s.notifications.do_not_disturb = on;
                self.change(s)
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
                if verb == Verb::Lock {
                    sys::effects().play(sounds::Event::Lock);
                }
                if verb.ends_apps() {
                    session::ask(verb);
                } else {
                    session::run(verb);
                }
                Do::none()
            }
            Effect::Confirmed(verb) => {
                session::run(verb);
                Do::none()
            }
            Effect::Dismiss(id) => {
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
                self.sync_toasts()
            }
            Effect::Invoke(id, key) => {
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
                let scheduled = s.night_light.in_schedule(minutes);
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

    fn apply(&mut self, settings: Settings) -> Do<Message> {
        if settings == self.data.settings {
            return Do::none();
        }
        let old = std::mem::replace(&mut self.data.settings, settings);
        let new = &self.data.settings;
        self.data.ui = Ui::new(&new.appearance);
        self.data.icons.set_dark(new.appearance.dark);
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
            link::send(&Request::ReloadConfig);
        }
        if old.weather != new.weather {
            self.weather_tried = None;
            self.fetch_weather();
        }
        self.data.learn_icons();
        self.night();
        self.sound_context();
        self.update_status();
        let surfaces = self.sync_surfaces();
        self.announce_icons();
        self.refresh_flyout();
        surfaces
    }

    fn dismiss(&mut self, id: u32, reason: u32) {
        if self.data.notes.remove(id).is_some()
            && let Some(server) = &self.server
        {
            server.closed(id, reason);
        }
        self.toasts.retain(|t| t.note != id);
    }

    fn notify(&mut self, note: Note) -> Do<Message> {
        let id = note.id;
        let dnd = self.data.settings.notifications.do_not_disturb;
        let show =
            note.urgency == Urgency::Critical || (!dnd && self.data.settings.notifications.toasts);
        if show {
            // The sound rules keep it quiet when they should.
            let app = note.desktop_entry.clone();
            std::thread::spawn(move || {
                sys::effects().notify(&app);
            });
        }
        let timeout = note
            .timeout_ms
            .filter(|_| note.urgency != Urgency::Critical);
        self.data.notes.push(note);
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

    fn toast_height(note: &Note) -> u32 {
        let lines = |s: &str, per: usize| {
            s.lines()
                .map(|l| l.chars().count().div_ceil(per).max(1))
                .sum::<usize>()
        };
        let mut h = 34 + 20 * lines(&note.summary, 30).min(2);
        if !note.body.is_empty() {
            h += 19 * lines(&note.body, 36).min(4);
        }
        if note.actions.iter().any(|a| a.0 != "default") {
            h += 36;
        }
        h.max(64) as u32
    }

    fn sync_toasts(&mut self) -> Do<Message> {
        let notes = &self.data.notes;
        self.toasts.retain(|t| notes.get(t.note).is_some());
        let height: u32 = self
            .toasts
            .iter()
            .filter_map(|t| notes.get(t.note))
            .map(|n| Self::toast_height(n) + 8)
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
        if !maps.dragging && maps.flash.is_none() && maps.hover.is_none() {
            let policy = nexus_ui::motion::policy(self.data.settings.appearance.reduce_motion);
            maps.appear = Some(Appear::new(nexus_motion::motion::MENU, policy));
        }
    }

    fn show_osd(&mut self, content: OsdContent, size: (u32, u32)) -> Do<Message> {
        self.hover_serial += 1;
        // A held key steps the level already shown.
        if let Some(osd) = &mut self.osd
            && std::mem::discriminant(&osd.content) == std::mem::discriminant(&content)
            && !matches!(content, OsdContent::Text(..))
        {
            osd.serial = self.hover_serial;
            ext::after(1100, Ext::OsdTimeout(self.hover_serial));
            return Do::none();
        }
        let closed = self
            .osd
            .take()
            .map_or_else(Do::none, |o| close_surface(o.id));
        let mut settings = surfaces::osd();
        settings.size = Some(size);
        let (id, opened) = open_surface(settings);
        self.osd = Some(Osd {
            id,
            serial: self.hover_serial,
            content,
        });
        ext::after(1100, Ext::OsdTimeout(self.hover_serial));
        Do::batch([closed, opened])
    }

    fn close_preview(&mut self) -> Do<Message> {
        self.preview
            .take()
            .map_or_else(Do::none, |p| close_surface(p.id))
    }

    fn show_preview(&mut self) -> Do<Message> {
        let Some((output, id)) = self.hovered.clone() else {
            return Do::none();
        };
        if self.flyout.is_some() || self.pressed.is_some() {
            return Do::none();
        }
        let tasks = self.data.tasks();
        let Some(i) = tasks.iter().position(|t| t.id == id) else {
            return self.close_preview();
        };
        let task = &tasks[i];
        let Some(o) = self.data.output(&output) else {
            return Do::none();
        };
        let l = bar::layout(&self.data, o.rect.w as f32, tasks.len());
        let width = 260;
        let height = 16 + 36 * task.windows.len().max(1) as u32;
        let left = (l.tasks[i].0 + l.tasks[i].1 / 2.0 - width as f32 / 2.0)
            .clamp(8.0, o.rect.w as f32 - width as f32 - 8.0);
        let closed = self.close_preview();
        let (surface, opened) =
            open_surface(surfaces::preview(&output, left as i32, width, height));
        self.preview = Some(Preview {
            id: surface,
            task: id,
        });
        Do::batch([closed, opened])
    }

    /// Give the bars the keyboard (Win+T, Win+B), or take it back.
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
        let len = if role == Role::TaskBar {
            tasks.len() + 1
        } else {
            3
        };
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
        let task = match (role, chosen, menu) {
            (Role::TaskBar, true, _) if at == 0 => self.open(output, Kind::Start),
            (Role::TaskBar, true, _) => self.click_task(&tasks[at - 1]),
            (Role::TaskBar, _, true) if at > 0 => {
                let x = self.data.output(&output).map_or(0.0, |o| {
                    bar::layout(&self.data, o.rect.w as f32, tasks.len()).tasks[at - 1].0
                });
                let kind = bar::task_menu(&self.data, &tasks[at - 1], x);
                self.open(output, kind)
            }
            (Role::TopBar, true, _) => match at {
                0 => self.effect(Effect::Action("overview".into())),
                1 => self.open(output, Kind::Quick),
                _ => self.open(output, Kind::Calendar),
            },
            _ => Do::none(),
        };
        Do::batch([left, task])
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
                    ext::after(450, Ext::Hover(self.hover_serial));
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
                let Some(o) = self.data.output(&output) else {
                    return Do::none();
                };
                let x = bar::layout(&self.data, o.rect.w as f32, tasks.len()).tasks[i].0;
                let kind = bar::task_menu(&self.data, &tasks[i], x);
                self.open(output, kind)
            }
        }
    }

    /// A shortcut the window manager passed on.
    fn action(&mut self, name: &str) -> Do<Message> {
        let here = self.here();
        let kind = match name {
            "start" => Kind::Start,
            "search" => Kind::Search,
            "quick-settings" => Kind::Quick,
            "project-screen" => Kind::Project,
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
            "power-menu" | "secure-menu" => Kind::Power,
            "snap-layouts" => Kind::Snap,
            "focus-taskbar" => return self.focus_bar(Role::TaskBar),
            "focus-status" => return self.focus_bar(Role::TopBar),
            "lock" if session::can_lock() => return self.effect(Effect::Session(Verb::Lock)),
            _ => {
                if let Some(done) = self.hardware_key(name) {
                    return done;
                }
                if let Some(layout) = name.strip_prefix("layout-changed ") {
                    let content = OsdContent::Text(glyph::GLOBE, layout.to_owned());
                    return self.show_osd(content, (280, 56));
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

    fn compositor(&mut self, event: Compositor) -> Do<Message> {
        match event {
            Compositor::Windows { windows } => {
                if let Some(w) = windows.iter().find(|w| w.focused) {
                    self.data.last_focused = Some(w.id);
                }
                self.data.windows = windows;
                self.sound_context();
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
                let gone = self.preview.as_ref().is_some_and(|p| {
                    !self
                        .data
                        .tasks()
                        .iter()
                        .any(|t| t.id == p.task && !t.windows.is_empty())
                });
                if gone {
                    return self.close_preview();
                }
                Do::none()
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
                let ask = self.ask_to_keep();
                Do::batch([surfaces, ask])
            }
            Compositor::Drag { on } => {
                if on {
                    self.show_maps();
                }
                self.data.maps.dragging = on;
                Do::none()
            }
            Compositor::Action { name } => self.action(&name),
        }
    }

    fn ext(&mut self, event: Ext) -> Do<Message> {
        match event {
            Ext::Compositor(event) => self.compositor(event),
            Ext::Notice(notes::Request::Notify(note)) => self.notify(*note),
            Ext::Notice(notes::Request::Close(id)) => {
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
                self.apply(settings)
            }
            Ext::IndexChanged => {
                if matches!(
                    self.flyout.as_ref().map(|f| &f.kind),
                    Some(Kind::Start | Kind::Search)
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
            Ext::Weather(result) => {
                match result {
                    Ok(forecast) => self.data.forecast = Some(forecast),
                    Err(err) => eprintln!("nexus-shell: weather: {err}"),
                }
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
            Ext::MapsTimeout(serial) => {
                if self.data.maps.flash.as_ref().is_some_and(|f| f.1 == serial) {
                    self.data.maps.flash = None;
                }
                Do::none()
            }
            Ext::OsdTimeout(serial) => {
                if self.osd.as_ref().is_some_and(|o| o.serial == serial) {
                    return self
                        .osd
                        .take()
                        .map_or_else(Do::none, |o| close_surface(o.id));
                }
                Do::none()
            }
        }
    }

    fn update(&mut self, message: Message) -> Do<Message> {
        match message {
            Message::Ext(event) => self.ext(event),
            Message::Minute => {
                self.data.now = chrono::Local::now();
                self.fetch_weather();
                self.night();
                self.sound_context();
                Do::none()
            }
            Message::Do(effect) => self.effect(effect),
            Message::Input(input) => {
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
            Message::Key(id, key, modifiers) => {
                if self.bar_focus.is_some_and(|f| f.1 == id) {
                    return self.bar_key(&key, modifiers.shift());
                }
                if self.flyout.as_ref().is_none_or(|f| f.id != id) {
                    return Do::none();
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
            Message::Released => {
                // A drag let go away from any button.
                if self.hovered.is_none() {
                    self.pressed = None;
                    self.dragged = false;
                }
                Do::none()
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
                        return iced::widget::operation::focus(field);
                    }
                }
                Do::none()
            }
            _ => Do::none(),
        }
    }

    fn view(&self, window: window::Id) -> Element<'_, Message> {
        let data = &self.data;
        if let Some(open) = self.flyout.as_ref().filter(|f| f.id == window) {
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
            return flyouts::overlay(
                open.panel.as_ref(),
                open.kind.name(),
                data,
                &open.appear,
                room,
            );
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
        if let Some(osd) = self.osd.as_ref().filter(|o| o.id == window) {
            return self.osd_view(&osd.content);
        }
        if let Some(p) = self.preview.as_ref().filter(|p| p.id == window) {
            return self.preview_view(p);
        }
        Space::new().into()
    }

    fn toast_view(&self) -> Element<'_, Message> {
        let ui = self.data.ui;
        let mut list = column![].spacing(8);
        for toast in &self.toasts {
            if let Some(note) = self.data.notes.get(toast.note) {
                list = list.push(
                    ui.panel(flyouts::calendar::note_card(note, ui, false), 12.0)
                        .padding(6)
                        .width(Length::Fill)
                        .height(Self::toast_height(note)),
                );
            }
        }
        container(list)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::End)
            .into()
    }

    fn osd_view(&self, content: &OsdContent) -> Element<'_, Message> {
        let data = &self.data;
        let ui = data.ui;
        let words = |icon: &'static str, label: String| -> Element<'_, Message> {
            row![
                ui.symbol(icon, 20.0),
                container(text(label).wrapping(text::Wrapping::None))
                    .max_width(200)
                    .clip(true)
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
        };
        let level = |icon: &'static str, percent: u32| -> Element<'_, Message> {
            let filled = percent.min(100) as f32 * 1.4;
            let bar = |width: f32, color: iced::Color| {
                container(Space::new().width(width).height(6)).style(move |_| container::Style {
                    background: Some(color.into()),
                    border: iced::border::rounded(3),
                    ..container::Style::default()
                })
            };
            row![
                ui.symbol(icon, 20.0),
                iced::widget::stack![bar(140.0, ui.line()), bar(filled, ui.accent())],
                container(ui.text(format!("{percent}%")))
                    .width(44)
                    .align_x(Alignment::End)
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
        };
        let sys = &data.sys;
        let inside = match content {
            OsdContent::Text(icon, label) => words(icon, label.clone()),
            OsdContent::Volume => match sys.speaker() {
                Some(d) if d.muted => words(glyph::SPEAKER, "Muted".into()),
                Some(d) => level(glyph::SPEAKER, d.volume),
                None => words(glyph::SPEAKER, "No sound device".into()),
            },
            OsdContent::Microphone => words(
                glyph::MIC,
                match sys.microphone() {
                    Some(d) if d.muted => "Microphone off".into(),
                    Some(_) => "Microphone on".into(),
                    None => "No microphone".into(),
                },
            ),
            OsdContent::Brightness => level(
                glyph::SUN,
                u32::from(sys.brightness_goal.or(sys.power.brightness).unwrap_or(0)),
            ),
            OsdContent::Media => match sys.media.active_player() {
                Some(p) => words(
                    if p.status == media::Status::Playing {
                        glyph::PLAY
                    } else {
                        glyph::PAUSE
                    },
                    if p.title.is_empty() {
                        p.identity.clone()
                    } else {
                        p.title.clone()
                    },
                ),
                None => words(glyph::PAUSE, "Nothing playing".into()),
            },
        };
        let body: Element<'_, Message> = ui
            .panel(container(inside).padding([0, 18]).center_y(44), 14.0)
            .into();
        container(body).center(Length::Fill).into()
    }

    fn preview_view(&self, preview: &Preview) -> Element<'_, Message> {
        let data = &self.data;
        let ui = data.ui;
        let task = data.tasks().into_iter().find(|t| t.id == preview.task);
        let mut list = column![];
        match task {
            Some(task) if !task.windows.is_empty() => {
                for w in &task.windows {
                    let title = if w.title.is_empty() {
                        task.name.clone()
                    } else {
                        w.title.clone()
                    };
                    let id = w.id;
                    let show = ui
                        .row_button(
                            container(text(title).wrapping(text::Wrapping::None)).clip(true),
                            Some(Message::Do(Effect::Ipc(Request::Focus { id }))),
                            false,
                            false,
                        )
                        .height(36);
                    let close = ui
                        .icon_button(
                            ui.symbol(glyph::CLOSE, 14.0),
                            Some(Message::Do(Effect::Ipc(Request::Close { id }))),
                            false,
                            false,
                        )
                        .width(30)
                        .height(30);
                    list = list.push(row![show, close].align_y(Alignment::Center));
                }
            }
            Some(task) => {
                list = list.push(
                    container(ui.text(task.name))
                        .height(36)
                        .align_y(Alignment::Center)
                        .padding([0, 12]),
                );
            }
            None => {}
        }
        let panel = ui
            .panel(list, 12.0)
            .padding(Padding::from([8, 6]))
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
        if self.data.status.animating() {
            all.push(iced::time::every(status::TICK).map(|_| Message::Animate));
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
            || self.data.maps.appear.is_some_and(|a| !a.done())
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
        default_text_size: 14.0.into(),
        antialiasing: true,
        ..LayerSettings::default()
    })
    .run()
}
