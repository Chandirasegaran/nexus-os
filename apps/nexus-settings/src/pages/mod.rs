//! What every page shares: the state, what reaches it, and what it may ask of
//! the window. Each page turns the state into rows and a row's change into
//! the real setting.

pub mod about;
mod access;
pub mod accounts;
pub mod backup;
pub mod boot;
pub mod casting;
pub mod developer;
pub mod devices;
pub mod display;
pub mod network;
mod notifications;
pub mod personalize;
pub mod power;
pub mod printers;
pub mod privacy;
pub mod remote;
pub mod shortcuts;
pub mod sound;
mod system;
pub mod time;
pub mod update;
mod wellbeing;
mod windows;

use crate::{
    rows::{Group, Value},
    sheet::{self, Sheet},
};
use iced::Task;
use nexus_app::KeyPress;
use nexus_config::{Loaded, Settings, toml};
use nexus_ipc::{OutputInfo, Request};
use nexus_system::{
    Handle, Secret, Update, audio, bluetooth, hotspot, network as nm, power as battery,
    privacy as switches,
};
use std::path::PathBuf;

pub type Power = Handle<battery::State, battery::Command, battery::Event>;
pub type Switches = Handle<switches::State, switches::Command, switches::Event>;

#[derive(Debug, Clone)]
pub enum Msg {
    Side(usize),
    /// Open a page or category.
    Go(&'static str),
    /// Up one level.
    Back,
    Frame(std::time::Instant),
    Accounts(Box<accounts::Accounts>, Option<String>),
    /// A form of the account pages that was not accepted, and why.
    AccountRefused(Box<Then>, String),
    /// What the fingerprint reader asks now.
    Finger(String),
    FingerDone,
    /// What the face service says while it learns.
    Face(accounts::FaceNews),
    Switches(Update<switches::State, switches::Event>),
    /// What upower has of the battery's last day.
    History(Vec<Option<power::Point>>),
    Developer(developer::Found),
    Query(String),
    Submit,
    Row(String, Value),
    Key(KeyPress),
    Scrolled(f32),
    Sheet(sheet::Act),
    /// Tab in a sheet; `true` goes back.
    Task(bool),
    /// The monitors, from the compositor.
    /// The answer of the file window.
    Picture(Result<Vec<std::path::PathBuf>, String>),
    Outputs(Vec<OutputInfo>),
    /// Whether the compositor sees a touch screen.
    Touch(bool),
    Power(Update<battery::State, battery::Event>),
    Network(Update<nm::State, nm::Event>),
    Network2(Box<network::Extra>, Option<String>),
    Hotspot(Update<hotspot::State, hotspot::Event>),
    /// A saved network's password, to make its code.
    Share(String, Result<Secret, String>),
    Bluetooth(Update<bluetooth::State, bluetooth::Event>),
    Printers(Box<printers::Data>, Option<String>),
    PrintersFound(Result<Vec<nexus_print::Device>, String>),
    Scanners(Vec<String>),
    Time(Box<time::Time>, Option<String>),
    Privacy(Box<privacy::Privacy>, Option<String>),
    About(Box<about::About>, Option<String>),
    Audio(Update<audio::State, audio::Event>),
    Casting(casting::Seen),
    Remote(Box<remote::Seen>, Option<String>),
    Update(update::Event),
    Backup(backup::Event),
    Boot(Box<boot::Seen>),
    Thumb(PathBuf, iced::widget::image::Handle),
    /// One second of the countdown.
    Tick,
    /// The keys the window manager handed over, for the wait of this number.
    Captured(u32, Result<Option<String>, String>),
    /// The window is closing with a screen change not yet kept.
    Closing,
}

/// A form's purpose.
#[derive(Debug, Clone)]
pub enum Then {
    Rename,
    WifiPassword(String),
    WifiHidden,
    WifiForget(String),
    Address(String),
    Hotspot,
    VpnImport,
    VpnRemove(String),
    Proxy,
    BluetoothAnswer(u64),
    BluetoothForget(String),
    PrinterRemove(String),
    PrinterAddress,
    FullName,
    Password,
    PinSet,
    PinRemove,
    PinAtStart(bool),
    PinAuto(bool),
    FingerAdd,
    FingerRemove,
    Shortcut(Box<shortcuts::Change>),
    ShortcutReset,
    BootName(String),
    BootWords,
    BootRestart(String),
    BootRestore,
    RemoteAccount,
    /// A new backup at this place.
    BackupNew(nexus_backup::Where),
    /// One that is there already, in this folder.
    BackupAdopt(nexus_backup::Where, PathBuf),
    BackupSameDisk(PathBuf),
    BackupKeep(nexus_backup::config::Keep),
    BackupStop,
    BackupPassword,
}

/// What a page asks of the window.
#[derive(Default)]
pub struct Fx {
    pub toast: Option<String>,
    pub sheet: Option<Sheet>,
    pub close_sheet: bool,
    /// Open the list of a choice: row id, options, the one chosen.
    pub list: Option<(String, Vec<String>, Option<usize>)>,
    pub tasks: Vec<Task<Msg>>,
    /// A row to put the keyboard on once it is there.
    pub wanted: Option<String>,
    /// Another page and row to go to.
    pub go: Option<(&'static str, &'static str)>,
}

impl Fx {
    pub fn task(&mut self, task: Task<Msg>) {
        self.tasks.push(task);
    }

    pub fn say(&mut self, words: impl Into<String>) {
        self.toast = Some(words.into());
    }
}

pub struct State {
    pub loaded: Loaded,
    pub wanted: Option<String>,
    pub display: display::State,
    pub sound: sound::State,
    pub personalize: personalize::State,
    pub power: Option<Power>,
    pub network: network::State,
    pub devices: devices::State,
    pub printers: printers::State,
    pub casting: casting::State,
    pub remote: remote::State,
    pub update: update::State,
    pub backup: backup::State,
    pub time: Option<time::Time>,
    pub boot: boot::State,
    pub privacy: Option<privacy::Privacy>,
    pub about: Option<about::About>,
    pub wellbeing: Option<wellbeing::Seen>,
    /// The page or category on screen.
    pub in_view: &'static str,
    pub me: accounts::Me,
    pub accounts: Option<accounts::Accounts>,
    /// Gives up saving a finger.
    pub finger: Option<async_channel::Sender<()>>,
    /// A face being learned.
    pub face: Option<accounts::FaceSetup>,
    pub switches: Option<Switches>,
    pub history: Vec<Option<power::Point>>,
    pub developer: developer::State,
    /// What filters the shortcuts.
    pub filter: String,
    pub shortcuts: shortcuts::Keys,
    /// Whether a touch screen is present (defaults to true without a compositor).
    pub has_touch: bool,
}

impl State {
    pub fn new() -> Self {
        Self {
            loaded: nexus_config::load(),
            wanted: None,
            display: display::State::default(),
            sound: sound::State::default(),
            personalize: personalize::State::default(),
            power: None,
            network: network::State::default(),
            devices: devices::State::default(),
            printers: printers::State::default(),
            casting: casting::State::default(),
            remote: remote::State::default(),
            update: update::State::new(),
            backup: backup::State::default(),
            time: None,
            boot: boot::State::default(),
            privacy: None,
            about: None,
            wellbeing: None,
            in_view: "",
            me: accounts::me(),
            accounts: None,
            finger: None,
            face: None,
            switches: None,
            history: Vec::new(),
            developer: developer::State::default(),
            filter: String::new(),
            shortcuts: shortcuts::Keys::default(),
            has_touch: true,
        }
    }

    pub fn reload(&mut self) {
        self.loaded = nexus_config::load();
    }

    pub fn settings(&self) -> &Settings {
        &self.loaded.settings
    }

    /// A value of a section that another program owns.
    pub fn get(&self, section: &str, key: &str) -> Option<&toml::Value> {
        self.loaded.table.get(section)?.get(key)
    }

    pub fn get_bool(&self, section: &str, key: &str, or: bool) -> bool {
        self.get(section, key)
            .and_then(toml::Value::as_bool)
            .unwrap_or(or)
    }

    pub fn get_number(&self, section: &str, key: &str, or: f64) -> f64 {
        self.get(section, key)
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
            .unwrap_or(or)
    }

    pub fn get_str(&self, section: &str, key: &str, or: &str) -> String {
        self.get(section, key)
            .and_then(toml::Value::as_str)
            .unwrap_or(or)
            .to_owned()
    }

    /// Change the shared settings, keeping what was changed elsewhere.
    pub fn save(&mut self, fx: &mut Fx, change: impl FnOnce(&mut Settings)) {
        let mut settings = nexus_config::load().settings;
        change(&mut settings);
        if let Err(e) = nexus_config::save(&settings) {
            fx.say(format!("Not saved: {e}"));
        }
        self.reload();
    }

    /// Change one key of the compositor's sections and have it read them.
    pub fn edit(&mut self, fx: &mut Fx, section: &str, key: &str, value: impl Into<toml::Value>) {
        let value = value.into();
        let done = nexus_config::edit(|table| {
            let entry = table
                .entry(section.to_owned())
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if let Some(t) = entry.as_table_mut() {
                t.insert(key.to_owned(), value);
            }
        });
        if let Err(e) = done {
            fx.say(format!("Not saved: {e}"));
        }
        self.reload();
        tell_compositor(&Request::ReloadConfig);
    }

    /// Whether the computer has what a row is about, as far as is known
    /// without asking a service.
    pub fn has(&self, _page: &str, row: &str) -> bool {
        match row {
            "tap" | "dwt" | "touchpad-speed" | "touchpad-natural" => devices::has_touchpad(),
            "gesture-workspaces" | "gesture-overview" | "gesture-desktop" => {
                devices::has_touchpad() || self.has_touch
            }
            "touch-edge-swipes" => self.has_touch,
            "battery" | "charge-limit" | "battery-percent" => has_battery(),
            "pin" | "finger" => std::path::Path::new(nexus_auth::pin::SOCKET).exists(),
            "face" | "face-admin" => has_face(),
            "boot-time" | "boot-scan" | "boot-restore" => boot::offered(),
            "camera-allowed" | "microphone-allowed" | "location-allowed" => {
                std::path::Path::new(nexus_system::helper::HELPER).exists()
            }
            _ => true,
        }
    }

    /// Listen to what changes the whole time the window is open.
    pub fn follow(&mut self) -> Task<Msg> {
        Task::run(outputs(), |m| m)
    }

    /// The layout waiting to be kept has this many seconds.
    pub fn keep_left(&self) -> Option<u64> {
        self.display.left()
    }

    pub fn power(&mut self, fx: &mut Fx) -> &Power {
        self.power.get_or_insert_with(|| {
            let handle = battery::start();
            fx.task(Task::run(handle.updates(), Msg::Power));
            handle
        })
    }
}

pub fn has_battery() -> bool {
    let root = std::env::var_os("NEXUS_SYSFS").map_or_else(|| "/sys".into(), PathBuf::from);
    std::fs::read_dir(root.join("class/power_supply")).is_ok_and(|d| {
        d.flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("BAT"))
    })
}

/// Send one request to the compositor, if there is one.
pub fn tell_compositor(request: &Request) -> Option<String> {
    let reply = nexus_ipc::Client::connect().and_then(|mut c| c.request(request));
    match reply {
        Ok(nexus_ipc::Reply::Error { message }) => Some(message),
        Ok(_) => None,
        Err(e) => Some(e.to_string()),
    }
}

/// The monitors now, and after every change. Also asks whether there is a touch screen.
fn outputs() -> async_channel::Receiver<Msg> {
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let Ok(mut client) = nexus_ipc::Client::connect() else {
            return;
        };
        if let Ok(nexus_ipc::Reply::Outputs { outputs }) = client.request(&Request::Outputs) {
            let _ = tx.send_blocking(Msg::Outputs(outputs));
        }
        if let Ok(nexus_ipc::Reply::Stats { stats }) = client.request(&Request::Stats) {
            let _ = tx.send_blocking(Msg::Touch(stats.touch));
        }
        if client.request(&Request::Subscribe).is_err() {
            return;
        }
        while let Ok(Some(line)) = client.line() {
            if let Ok(nexus_ipc::Event::Outputs { outputs }) = serde_json::from_str(&line)
                && tx.send_blocking(Msg::Outputs(outputs)).is_err()
            {
                return;
            }
        }
    });
    rx
}

/// Bring our window to the front.
pub fn raise(app_id: &str) {
    let Ok(mut client) = nexus_ipc::Client::connect() else {
        return;
    };
    if let Ok(nexus_ipc::Reply::Windows { windows }) = client.request(&Request::Windows)
        && let Some(w) = windows.iter().find(|w| w.app_id == app_id)
    {
        let _ = client.request(&Request::Focus { id: w.id });
    }
}

/// The module that holds the rows of a page.
pub fn module(page: &str) -> &'static str {
    match page {
        "display" => "display",
        "sound" => "sound",
        "notifications" => "notifications",
        "power" => "power",
        "windows" => "windows",
        "about" => "about",
        "developer" => "developer",
        "boot" => "boot",
        "shortcuts" => "shortcuts",
        "bluetooth" | "mouse" | "keyboard" => "devices",
        "printers" => "printers",
        "casting" => "casting",
        "remote" => "remote",
        "wifi" | "ethernet" | "hotspot" | "vpn" | "proxy" => "network",
        "colours" | "background" | "taskbar" | "motion" => "personalize",
        "account" | "signin" => "accounts",
        "update" => "update",
        "backup" => "backup",
        "wellbeing" => "wellbeing",
        "date" | "language" => "time",
        "seeing" | "movement" => "accessibility",
        "camera" | "firewall" | "lock" | "recent" => "privacy",
        _ => "",
    }
}

/// Whether a row of a module belongs on this page of it.
fn belongs(page: &str, group: &str, id: &str) -> bool {
    match page {
        "bluetooth" => matches!(group, "Bluetooth" | "Nearby"),
        "mouse" => matches!(
            group,
            "Mouse" | "Pointer" | "Touchpad" | "Touch screen" | "Three fingers"
        ),
        "keyboard" => group == "Keyboard",
        "wifi" => matches!(
            group,
            "" | "Known networks" | "Other networks" | "This connection"
        ),
        "ethernet" => matches!(group, "Cable" | "This connection"),
        "hotspot" => group == "Hotspot",
        "vpn" => group == "VPN",
        "proxy" => group == "Proxy",
        "colours" => group == "Look",
        "background" => group == "Wallpaper",
        "motion" => id == "motion",
        "taskbar" => matches!(group, "Task bar and Start" | "App icons") || matches!(id, "top-bar" | "clock-date"),
        "date" => group == "Date and time",
        "language" => matches!(group, "Language and region" | "Typing"),
        "seeing" => id != "less-motion",
        "movement" => id == "less-motion",
        "camera" => matches!(group, "Camera" | "Microphone" | "Location" | "Screen"),
        "firewall" => group == "Security",
        "lock" => group == "On the lock screen",
        "recent" => group == "Recently used",
        _ => true,
    }
}

/// The rows of one page.
pub fn groups(state: &State, page: &str) -> Vec<Group> {
    let mut all = match module(page) {
        "display" => display::groups(state),
        "sound" => sound::groups(state),
        "notifications" => notifications::groups(state),
        "personalize" => personalize::groups(state),
        "windows" => windows::groups(state),
        "network" => network::groups(state),
        "devices" => devices::groups(state),
        "printers" => printers::groups(state),
        "casting" => casting::groups(state),
        "remote" => remote::groups(state),
        "power" => power::groups(state),
        "time" => time::groups(state),
        "privacy" => privacy::groups(state),
        "accessibility" => access::groups(state),
        "accounts" => accounts::groups(state, page),
        "shortcuts" => shortcuts::groups(state),
        "about" => about::groups(state),
        "developer" => developer::groups(state),
        "update" => update::groups(state),
        "backup" => backup::groups(state),
        "boot" => boot::groups(state),
        "wellbeing" => wellbeing::groups(state),
        _ => Vec::new(),
    };
    for g in &mut all {
        let title = g.title.clone();
        g.rows.retain(|r| belongs(page, &title, &r.id));
    }
    all.retain(|g| !g.rows.is_empty());
    // One group needs no title under the page's own.
    if let [only] = all.as_mut_slice() {
        only.title.clear();
    }
    all
}

/// Start what the page, category or home page needs.
pub fn enter(state: &mut State, at: &'static str, fx: &mut Fx) {
    state.in_view = at;
    match at {
        "home" => {
            network::enter(state, fx);
            devices::enter(state, fx, false);
            personalize::enter(state, fx);
            state.power(fx);
            display::enter(state, fx);
            sound::start(state, fx);
            accounts::enter(fx);
        }
        "system" => {
            display::enter(state, fx);
            sound::start(state, fx);
            state.power(fx);
            notifications::enter(state);
            about::enter(fx);
        }
        "devices" => {
            devices::enter(state, fx, false);
            printers::enter(state, fx);
        }
        "accounts" => accounts::enter(fx),
        "update" => update::enter(state, fx),
        "backup" => backup::enter(state, fx),
        "wellbeing" => wellbeing::enter(state),
        _ => match if at == "network" || at == "personalize" || at == "time" || at == "privacy" {
            at
        } else {
            module(at)
        } {
            "network" => network::enter(state, fx),
            "devices" => devices::enter(state, fx, at == "bluetooth"),
            "printers" => printers::enter(state, fx),
            "casting" => casting::enter(state, fx),
            "remote" => remote::enter(state, fx),
            "power" => power::enter(state, fx),
            "time" => time::enter(fx),
            "privacy" => privacy::enter(state, fx),
            "about" => about::enter(fx),
            "developer" => developer::enter(state, fx),
            "boot" => boot::enter(state, fx),
            "shortcuts" => shortcuts::enter(state),
            "display" => display::enter(state, fx),
            "sound" => sound::enter(state, fx),
            "notifications" => notifications::enter(state),
            "personalize" => personalize::enter(state, fx),
            "accounts" => accounts::enter(fx),
            _ => {}
        },
    }
}

/// The page has gone out of view: stop what costs while idle.
pub fn leave(state: &mut State, page: &str) {
    match page {
        "sound" => sound::leave(state),
        "bluetooth" => devices::leave(state),
        "casting" => casting::leave(state),
        "update" => update::leave(state),
        "backup" => backup::leave(state),
        "shortcuts" => shortcuts::leave(state),
        _ => {}
    }
}

pub fn act(state: &mut State, page: &str, id: &str, value: Value, fx: &mut Fx) {
    match module(page) {
        "display" => display::act(state, id, value, fx),
        "sound" => sound::act(state, id, value, fx),
        "notifications" => notifications::act(state, id, value, fx),
        "personalize" => personalize::act(state, id, value, fx),
        "windows" => windows::act(state, id, value, fx),
        "network" => network::act(state, id, value, fx),
        "devices" => devices::act(state, id, value, fx),
        "printers" => printers::act(state, id, value, fx),
        "remote" => remote::act(state, id, value, fx),
        "power" => power::act(state, id, value, fx),
        "time" => time::act(state, id, value, fx),
        "privacy" => privacy::act(state, id, value, fx),
        "accessibility" => access::act(state, id, value, fx),
        "accounts" => accounts::act(state, id, value, fx),
        "shortcuts" => shortcuts::act(state, id, value, fx),
        "about" => about::act(state, id, value, fx),
        "developer" => developer::act(state, id, value, fx),
        "update" => update::act(state, id, value, fx),
        "backup" => backup::act(state, id, value, fx),
        "boot" => boot::act(state, id, value, fx),
        "wellbeing" => wellbeing::act(state, id, value, fx),
        _ => {}
    }
}

pub fn message(state: &mut State, msg: Msg, fx: &mut Fx) {
    match msg {
        Msg::Task(back) => fx.task(sheet::tab(back)),
        Msg::Picture(got) => personalize::picked(state, got, fx),
        Msg::Captured(wait, got) => shortcuts::captured(state, wait, got, fx),
        Msg::Outputs(list) => state.display.outputs = list,
        Msg::Touch(on) => state.has_touch = on,
        // Asking monitors over the cable is done unasked; a computer without
        // `ddcutil` has nothing to be told.
        Msg::Power(Update::Event(battery::Event::Failed { message }))
            if !message.starts_with("ddcutil") =>
        {
            fx.say(message);
        }
        Msg::Power(_) => {}
        Msg::Audio(update) => sound::update(state, update),
        Msg::Casting(seen) => casting::update(state, seen),
        Msg::Remote(seen, said) => {
            remote::update(state, *seen);
            fx.toast = said;
        }
        Msg::Update(event) => update::event(state, event, fx),
        Msg::Backup(event) => backup::event(state, event, fx),
        Msg::Boot(seen) => boot::update(state, *seen, fx),
        Msg::Thumb(path, handle) => {
            state.personalize.thumbs.insert(path, handle);
        }
        Msg::Network(update) => network::update(state, update, fx),
        Msg::Network2(extra, said) => {
            state.network.extra = Some(*extra);
            fx.toast = said;
        }
        Msg::Hotspot(update) => network::hotspot_update(update, fx),
        Msg::Share(ssid, key) => network::shared(&ssid, key, fx),
        Msg::Bluetooth(update) => devices::update(state, update, fx),
        Msg::Printers(data, said) => {
            fx.toast = said;
            printers::update(state, *data, fx);
        }
        Msg::PrintersFound(list) => printers::found(state, list, fx),
        Msg::Scanners(list) => printers::scanners(state, list),
        Msg::Time(t, said) => {
            state.time = Some(*t);
            fx.toast = said;
        }
        Msg::Privacy(p, said) => {
            state.privacy = Some(*p);
            fx.toast = said;
        }
        Msg::About(a, said) => {
            state.about = Some(*a);
            fx.toast = said;
        }
        Msg::Tick => display::tick(state, fx),
        Msg::Accounts(accounts, said) => {
            state.me = accounts.me.clone();
            state.accounts = Some(*accounts);
            fx.toast = said;
        }
        Msg::AccountRefused(then, why) => {
            state.finger = None;
            fx.sheet = Some(accounts::refused(&then, why));
        }
        Msg::Finger(words) => {
            // Not shown again once the person has given up.
            if state.finger.is_some() {
                fx.sheet = Some(Sheet::Finger(words));
            }
        }
        Msg::FingerDone => {
            state.finger = None;
            fx.close_sheet = true;
        }
        Msg::Face(news) => accounts::face_news(state, news, fx),
        Msg::Switches(update) => privacy::switched(update, fx),
        Msg::History(history) => state.history = history,
        Msg::Developer(found) => developer::found(state, found),
        Msg::Closing => display::keep(state, false, fx),
        _ => {}
    }
}

/// A form was sent; `Err` keeps it open with the reason.
pub fn submit(
    state: &mut State,
    then: &Then,
    values: &[String],
    fx: &mut Fx,
) -> Result<(), String> {
    match then {
        Then::Rename => about::rename(values, fx),
        Then::WifiPassword(_)
        | Then::WifiHidden
        | Then::WifiForget(_)
        | Then::Address(_)
        | Then::Hotspot
        | Then::VpnImport
        | Then::VpnRemove(_)
        | Then::Proxy => network::submit(state, then, values, fx),
        Then::BluetoothAnswer(_) | Then::BluetoothForget(_) => {
            devices::submit(state, then, values, fx)
        }
        Then::PrinterRemove(_) | Then::PrinterAddress => printers::submit(state, then, values, fx),
        Then::FullName
        | Then::Password
        | Then::PinSet
        | Then::PinRemove
        | Then::PinAtStart(_)
        | Then::PinAuto(_)
        | Then::FingerAdd
        | Then::FingerRemove => accounts::submit(state, then, values, fx),
        Then::Shortcut(_) | Then::ShortcutReset => shortcuts::submit(state, then, fx),
        Then::BootName(_) | Then::BootWords | Then::BootRestart(_) | Then::BootRestore => {
            boot::submit(state, then, values, fx)
        }
        Then::RemoteAccount => remote::submit(state, values, fx),
        Then::BackupNew(_)
        | Then::BackupAdopt(..)
        | Then::BackupSameDisk(_)
        | Then::BackupKeep(_)
        | Then::BackupStop
        | Then::BackupPassword => backup::submit(state, then, values, fx),
    }
}

/// A form was closed without sending it.
pub fn cancel(state: &mut State, then: &Then) {
    if let Then::BluetoothAnswer(id) = then {
        devices::answer(state, *id, false, None);
    }
}

/// An infrared or ordinary camera that face unlock has something to say about.
/// Asked once, and only of a service that is there.
fn has_face() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        let me = accounts::me().login;
        let status = nexus_auth::face::status(std::path::Path::new(nexus_auth::face::SOCKET), &me);
        status.camera != nexus_auth::face::Camera::None
    })
}

/// Half hours of a day, for the time lists.
pub fn times() -> Vec<String> {
    (0..48)
        .map(|i| format!("{:02}:{:02}", i / 2, i % 2 * 30))
        .collect()
}

pub fn time_row(id: &str, name: &str, now: &str) -> crate::rows::Row {
    let times = times();
    let at = times.iter().position(|t| t == now);
    crate::rows::Row::list(id, name, times, at)
}
