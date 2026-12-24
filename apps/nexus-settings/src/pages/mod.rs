//! What every page shares: the state, what reaches it, and what it may ask of
//! the window. Each page turns the state into rows and a row's change into
//! the real setting.

mod about;
mod access;
mod devices;
pub mod display;
mod network;
mod notifications;
mod personalize;
mod power;
mod privacy;
mod sound;
mod system;
mod time;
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
};
use std::path::PathBuf;

pub type Power = Handle<battery::State, battery::Command, battery::Event>;

#[derive(Debug, Clone)]
pub enum Msg {
    Side(usize),
    Query(String),
    Submit,
    Row(String, Value),
    Key(KeyPress),
    Scrolled(f32),
    Sheet(sheet::Act),
    /// Tab in a sheet; `true` goes back.
    Task(bool),
    /// The monitors, from the compositor.
    Outputs(Vec<OutputInfo>),
    Power(Update<battery::State, battery::Event>),
    Network(Update<nm::State, nm::Event>),
    Network2(Box<network::Extra>, Option<String>),
    Hotspot(Update<hotspot::State, hotspot::Event>),
    /// A saved network's password, to make its code.
    Share(String, Result<Secret, String>),
    Bluetooth(Update<bluetooth::State, bluetooth::Event>),
    Printers(Box<devices::Printers>, Option<String>),
    PrintersFound(Result<String, String>),
    Time(Box<time::Time>, Option<String>),
    Privacy(Box<privacy::Privacy>, Option<String>),
    About(Box<about::About>, Option<String>),
    Audio(Update<audio::State, audio::Event>),
    Thumb(PathBuf, iced::widget::image::Handle),
    /// One second of the countdown.
    Tick,
    /// The window is closing with a screen change not yet kept.
    Closing,
}

/// A form's purpose.
#[derive(Debug, Clone)]
pub enum Then {
    WallpaperFile,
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
    pub time: Option<time::Time>,
    pub privacy: Option<privacy::Privacy>,
    pub about: Option<about::About>,
    /// The page on screen.
    pub in_view: &'static str,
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
            time: None,
            privacy: None,
            about: None,
            in_view: "",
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
            "tap" | "dwt" | "touchpad-speed" | "touchpad-natural" | "gesture-workspaces"
            | "gesture-overview" | "gesture-desktop" => devices::has_touchpad(),
            "battery" | "charge-limit" | "battery-percent" => has_battery(),
            _ => true,
        }
    }

    /// Listen to what changes the whole time the window is open.
    pub fn follow(&mut self) -> Task<Msg> {
        Task::run(outputs(), Msg::Outputs)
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

fn has_battery() -> bool {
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

/// The monitors now, and after every change.
fn outputs() -> async_channel::Receiver<Vec<OutputInfo>> {
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let Ok(mut client) = nexus_ipc::Client::connect() else {
            return;
        };
        if let Ok(nexus_ipc::Reply::Outputs { outputs }) = client.request(&Request::Outputs) {
            let _ = tx.send_blocking(outputs);
        }
        if client.request(&Request::Subscribe).is_err() {
            return;
        }
        while let Ok(Some(line)) = client.line() {
            if let Ok(nexus_ipc::Event::Outputs { outputs }) = serde_json::from_str(&line)
                && tx.send_blocking(outputs).is_err()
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

pub fn groups(state: &State, page: &str) -> Vec<Group> {
    match page {
        "display" => display::groups(state),
        "sound" => sound::groups(state),
        "notifications" => notifications::groups(state),
        "personalize" => personalize::groups(state),
        "windows" => windows::groups(state),
        "network" => network::groups(state),
        "devices" => devices::groups(state),
        "power" => power::groups(state),
        "time" => time::groups(state),
        "privacy" => privacy::groups(state),
        "accessibility" => access::groups(state),
        "about" => about::groups(state),
        _ => Vec::new(),
    }
}

/// A page has come into view: start what it needs.
pub fn enter(state: &mut State, page: &'static str, fx: &mut Fx) {
    state.in_view = page;
    match page {
        "network" => network::enter(state, fx),
        "devices" => devices::enter(state, fx),
        "power" => {
            state.power(fx);
        }
        "time" => time::enter(fx),
        "privacy" => privacy::enter(fx),
        "about" => about::enter(fx),
        "display" => display::enter(state, fx),
        "sound" => sound::enter(state, fx),
        "notifications" => notifications::enter(state),
        "personalize" => personalize::enter(state, fx),
        _ => {}
    }
}

/// The page has gone out of view: stop what costs while idle.
pub fn leave(state: &mut State, page: &str) {
    match page {
        "sound" => sound::leave(state),
        "devices" => devices::leave(state),
        _ => {}
    }
}

pub fn act(state: &mut State, page: &str, id: &str, value: Value, fx: &mut Fx) {
    match page {
        "display" => display::act(state, id, value, fx),
        "sound" => sound::act(state, id, value, fx),
        "notifications" => notifications::act(state, id, value, fx),
        "personalize" => personalize::act(state, id, value, fx),
        "windows" => windows::act(state, id, value, fx),
        "network" => network::act(state, id, value, fx),
        "devices" => devices::act(state, id, value, fx),
        "power" => power::act(state, id, value, fx),
        "time" => time::act(state, id, value, fx),
        "privacy" => privacy::act(state, id, value, fx),
        "accessibility" => access::act(state, id, value, fx),
        "about" => about::act(state, id, value, fx),
        _ => {}
    }
}

pub fn message(state: &mut State, msg: Msg, fx: &mut Fx) {
    match msg {
        Msg::Task(back) => fx.task(sheet::tab(back)),
        Msg::Outputs(list) => state.display.outputs = list,
        // Asking monitors over the cable is done unasked; a computer without
        // `ddcutil` has nothing to be told.
        Msg::Power(Update::Event(battery::Event::Failed { message }))
            if !message.starts_with("ddcutil") =>
        {
            fx.say(message);
        }
        Msg::Power(_) => {}
        Msg::Audio(update) => sound::update(state, update),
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
        Msg::Printers(printers, said) => {
            state.devices.printers = Some(*printers);
            fx.toast = said;
        }
        Msg::PrintersFound(list) => devices::found(state, list, fx),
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
        Then::WallpaperFile => personalize::wallpaper_file(state, values, fx),
        Then::Rename => about::rename(values, fx),
        Then::WifiPassword(_)
        | Then::WifiHidden
        | Then::WifiForget(_)
        | Then::Address(_)
        | Then::Hotspot
        | Then::VpnImport
        | Then::VpnRemove(_)
        | Then::Proxy => network::submit(state, then, values, fx),
        Then::BluetoothAnswer(_) | Then::BluetoothForget(_) | Then::PrinterRemove(_) => {
            devices::submit(state, then, values, fx)
        }
    }
}

/// A form was closed without sending it.
pub fn cancel(state: &mut State, then: &Then) {
    if let Then::BluetoothAnswer(id) = then {
        devices::answer(state, *id, false, None);
    }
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
