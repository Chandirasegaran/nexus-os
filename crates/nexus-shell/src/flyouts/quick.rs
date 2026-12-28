//! Quick settings: one panel, tiles and sliders on its first page, and a page
//! for each thing that needs choosing, sliding in with a way back.

use super::{
    Input, Panel, Place, Press, Room,
    strip::{Strip, Swipe},
    tiles::{self, Edit, Touch},
};
use crate::{
    app::{Data, Message},
    effect::Effect,
    flyouts::Kind,
    status,
    sys::{self, Cmd},
};
use iced::{
    Alignment, Background, Border, Element, Length, Padding,
    keyboard::{Key, key::Named},
    widget::{Space, column, container, image, mouse_area, pin, row, text},
};
use nexus_config::Percent;
use nexus_motion::Spring;
use nexus_motion::motion;
use nexus_system::{
    Secret, audio, bluetooth,
    boost::{self, Why},
    hotspot, keyboard, media,
    network::{self, Failure, Link, Network, Security},
    power::{self, Charge},
};
use nexus_ui::{
    Kind as Button, Ui, glyph,
    motion::Appear,
    status::{self as art, Palette},
    tokens::size,
};
use std::time::Duration;
use std::{collections::HashMap, time::Instant};

/// How long a tile's change plays.
const CHANGE: std::time::Duration = std::time::Duration::from_millis(300);
/// How long a press is held to start editing.
const LONG: u64 = 600;
const PENCIL: &str = "M4 20l1-4L16 5l3 3L8 19zM14 7l3 3";

pub const WIDTH: f32 = 372.0;
const INNER: f32 = 340.0;
/// How long a tile is held at the edge before the page turns.
const HOLD: u64 = 500;
/// Networks and devices listed at most; the nearest come first.
const LIST: usize = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Main,
    Wifi,
    Bluetooth,
    Hotspot,
    Boost,
    Sound,
    Vpn,
    Night,
    Screens,
    Battery,
    Focus,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::Main => "Quick settings",
            Page::Wifi => "Wi-Fi",
            Page::Bluetooth => "Bluetooth",
            Page::Hotspot => "Hotspot",
            Page::Boost => "Network boost",
            Page::Sound => "Sound",
            Page::Vpn => "VPN",
            Page::Night => "Night light",
            Page::Screens => "Brightness",
            Page::Battery => "Battery",
            Page::Focus => "Focus",
        }
    }
}

/// What the panel's own controls report.
#[derive(Debug, Clone)]
pub enum Do {
    Go(Page),
    /// Open or close the row of a network or a device.
    Row(String),
    Hidden,
    Password(String),
    Name(String),
    ShowPassword,
    Join(String),
    JoinHidden,
    Pin(String),
    Answer(bool),
    SaveHotspot,
    HotspotPassword(String),
    HotspotName(String),
    From(String),
    To(String),
    SaveHours,
    Volume(u32),
    AppVolume(u32, u32),
    /// A screen's slider; `None` is the built-in one.
    Dim(Option<u32>, u32),
    Together(bool),
    Percent(Percent),
    Warmth(u32),
    WarmthDone,
    Seek(u32),
    SeekDone,
    Outputs,
    Edit,
    EndEdit,
    Swipe(Swipe),
    TilePage(usize),
    /// A tile has been held at the edge.
    Held(u64),
    AskReset,
    Reset(bool),
    Touch(Touch),
    Hover(&'static str),
    Unhover(&'static str),
    /// A button or finger went down, or came up, anywhere in the panel.
    Pressed,
    Released,
    LongPress(u64),
    /// The time typed for "focus until".
    FocusAt(String),
    /// Focus for so many minutes.
    FocusFor(u32),
    /// Focus until the typed time.
    FocusUntil,
}

#[derive(Debug, Default)]
pub struct Quick {
    page: Page,
    slide: Option<Appear>,
    /// Which way the last page came from.
    back: bool,
    focus: usize,
    open_row: Option<String>,
    hidden: bool,
    /// A search for networks or devices is going on on the page shown.
    looking: bool,
    password: String,
    name: String,
    show: bool,
    pin: String,
    hotspot_name: String,
    hotspot_password: String,
    qr: Option<(String, image::Handle)>,
    hours: (String, String),
    /// "Focus until", as typed.
    focus_at: String,
    /// Apps that can be held back, read when the page opens.
    senders: Vec<String>,
    /// A slider being dragged, shown before the service answers.
    volume: Option<u32>,
    app_volume: Option<(u32, u32)>,
    brightness: Option<(Option<u32>, u32)>,
    edit: Option<Box<Edit>>,
    /// The tile under the pointer, and the number of the press on it.
    hover: Option<&'static str>,
    press: u64,
    /// Whether each tile was on, and since when a change is playing.
    was_on: HashMap<&'static str, bool>,
    changed: HashMap<&'static str, Instant>,
    warmth: Option<u32>,
    seek: Option<u32>,
    outputs: bool,
    /// The page of tiles on show, the spring turning to it, and how far a
    /// swipe has pulled it.
    tile_page: usize,
    turning: Option<(Spring, Instant)>,
    pull: Option<f32>,
    /// Since when the panel is open, for the breathing battery.
    opened: Option<Instant>,
}

fn send(command: Cmd) -> Effect {
    Effect::Sys(command)
}

fn does(what: Do) -> Message {
    Message::Input(Input::Quick(what))
}

/// A QR code as a picture, black on white with its quiet border.
pub fn qr(text: &str) -> Option<image::Handle> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let side = code.width();
    let dots = code.to_colors();
    const DOT: usize = 4;
    const EDGE: usize = 4;
    let size = (side + 2 * EDGE) * DOT;
    let mut pixels = vec![255u8; size * size * 4];
    for (i, dot) in dots.iter().enumerate() {
        if *dot != qrcode::Color::Dark {
            continue;
        }
        let (x, y) = ((i % side + EDGE) * DOT, (i / side + EDGE) * DOT);
        for row in y..y + DOT {
            for col in x..x + DOT {
                let at = (row * size + col) * 4;
                pixels[at..at + 3].fill(0);
            }
        }
    }
    Some(image::Handle::from_rgba(size as u32, size as u32, pixels))
}

fn wifi_glyph<'a>(ui: Ui, strength: u8) -> Element<'a, Message> {
    const ARCS: [&str; 3] = [
        "M10 17a3 3 0 0 1 4 0",
        "M6.500 13a8 8 0 0 1 11 0",
        "M3 9a13 13 0 0 1 18 0",
    ];
    let bars = usize::from(status::bars(strength));
    let layers = ARCS.iter().enumerate().map(|(i, arc)| {
        let color = if i < bars {
            ui.ink()
        } else {
            ui.ink().scale_alpha(0.25)
        };
        glyph::line(arc, 18.0, color).into()
    });
    iced::widget::stack(layers).width(18).height(18).into()
}

/// A sound device wears its battery under its sign.
fn device_sign(ui: Ui, d: &bluetooth::Device) -> Element<'static, Message> {
    if d.connected && d.kind.plays_sound() {
        let palette = Palette::new(ui.ink(), ui.panel_fill());
        return crate::status::sound(&palette, d.kind, d.level(), 22.0);
    }
    glyph::line(device_glyph(d.kind), 22.0, ui.ink()).into()
}

fn device_glyph(kind: bluetooth::Kind) -> &'static str {
    use bluetooth::Kind as K;
    match kind {
        K::Headphones | K::Headset => glyph::HEADPHONES,
        K::Earbuds => glyph::EARBUDS,
        K::Speaker => glyph::SPEAKER,
        K::Keyboard => glyph::KEYBOARD,
        K::Mouse => glyph::MOUSE,
        K::Gamepad => glyph::GAMEPAD,
        K::Phone | K::Tablet => glyph::PHONE,
        K::Computer => glyph::COMPUTER,
        K::Display => glyph::MONITOR,
        _ => glyph::BLUETOOTH,
    }
}

/// Whether the helper that sets the charge limit is on this computer.
fn helper_installed() -> bool {
    std::path::Path::new(nexus_system::helper::HELPER).exists()
}

fn recorder_installed() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("nexus-snip").is_file()))
}

pub fn duration(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m:02} min"),
    }
}

pub fn battery_line(b: &power::Battery) -> String {
    let p = b.percent;
    match b.charge {
        Charge::Charging => match b.seconds_to_full {
            Some(s) if s > 0 => format!("Battery {p}% · full in {}", duration(s)),
            _ => format!("Battery {p}% · charging"),
        },
        Charge::Full => format!("Battery {p}% · full"),
        Charge::Holding => format!("Battery {p}% · plugged in, not charging"),
        _ => match b.seconds_to_empty {
            Some(s) if s > 0 => format!("Battery {p}% · {} left", duration(s)),
            _ => format!("Battery {p}%"),
        },
    }
}

fn clock(us: i64) -> String {
    let s = (us / 1_000_000).max(0);
    format!("{}:{:02}", s / 60, s % 60)
}

fn mode_name(profile: &str) -> &str {
    match profile {
        "power-saver" => "Battery saver",
        "balanced" => "Balanced",
        "performance" => "Performance",
        other => other,
    }
}

/// A service's error message, cut to one line a person can take in.
fn brief(why: &str) -> String {
    let line = why.lines().next().unwrap_or_default();
    match line.char_indices().nth(90) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

fn one_line<'a>(content: impl text::IntoFragment<'a>, size: u32) -> Element<'a, Message> {
    container(text(content).size(size).wrapping(text::Wrapping::None))
        .width(Length::Fill)
        .clip(true)
        .into()
}

/// Whether our Firefox add-on is installed: only a package built with the
/// signed file has it (docs/downloads.md).
fn firefox_takes_part() -> bool {
    static HERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HERE.get_or_init(|| {
        std::path::Path::new("/usr/share/nexus/firefox/nexus-get@nexusos.org.xpi").exists()
    })
}

struct Tile {
    id: &'static str,
    state: String,
    on: bool,
    press: Message,
    page: Option<Page>,
}

impl Quick {
    pub fn new(data: &Data) -> Self {
        let mut quick = Quick::default();
        if data.sys.prompt.is_some() {
            quick.page = Page::Bluetooth;
        }
        quick.refresh(data);
        quick
    }

    fn tiles(&self, data: &Data) -> Vec<Tile> {
        let sys = &data.sys;
        let n = &sys.network;
        let mut tiles = Vec::new();
        let toggle = |e: Effect| Message::Do(e);
        if n.available && n.has_wifi {
            let ssid = n
                .networks
                .iter()
                .find(|w| w.link == Link::Connected)
                .map(|w| w.ssid.clone());
            let state = match (n.wifi_enabled, n.wifi_link, ssid) {
                (false, ..) => "Off".into(),
                (_, Link::Connecting, _) => "Connecting".into(),
                (_, _, Some(name)) => name,
                _ => "Not connected".into(),
            };
            tiles.push(Tile {
                id: "wifi",
                state,
                on: n.wifi_enabled,
                press: toggle(send(Cmd::Network(network::Command::WifiEnable {
                    on: !n.wifi_enabled,
                }))),
                page: Some(Page::Wifi),
            });
        }
        if n.available && !n.wired.is_empty() {
            let up = n.wired.iter().any(|d| d.link == Link::Connected);
            tiles.push(Tile {
                id: "ethernet",
                state: if up { "Connected" } else { "Not connected" }.into(),
                on: up,
                press: does(Do::Go(Page::Wifi)),
                page: Some(Page::Wifi),
            });
        }
        let b = &sys.bluetooth;
        if b.available {
            let connected: Vec<&str> = b
                .devices
                .iter()
                .filter(|d| d.connected)
                .map(|d| d.name.as_str())
                .collect();
            let state = match (b.powered, connected.len()) {
                (false, _) => "Off".into(),
                (_, 0) => "On".into(),
                (_, 1) => b
                    .devices
                    .iter()
                    .find(|d| d.connected)
                    .and_then(|d| Some(format!("{}, {}%", d.name, d.level()?.percent)))
                    .unwrap_or_else(|| connected[0].to_owned()),
                (_, n) => format!("{n} devices"),
            };
            tiles.push(Tile {
                id: "bluetooth",
                state,
                on: b.powered,
                press: toggle(send(Cmd::Bluetooth(bluetooth::Command::Power {
                    on: !b.powered,
                }))),
                page: Some(Page::Bluetooth),
            });
        }
        let h = &sys.hotspot;
        // No tile for what this computer cannot do at all.
        if h.available && (n.has_wifi || !matches!(h.capability, hotspot::Capability::NoWifi)) {
            let joined = h.clients.iter().filter(|c| c.joined).count();
            let state = match (h.on, h.starting) {
                (true, _) => format!("{joined} joined"),
                (_, true) => "Starting".into(),
                _ => "Off".into(),
            };
            let press = if h.on || h.starting {
                toggle(send(Cmd::Hotspot(hotspot::Command::Stop)))
            } else {
                match &sys.hotspot_settings {
                    Some(s) => toggle(send(Cmd::Hotspot(hotspot::Command::Start(s.clone())))),
                    None => does(Do::Go(Page::Hotspot)),
                }
            };
            tiles.push(Tile {
                id: "hotspot",
                state,
                on: h.on,
                press,
                page: Some(Page::Hotspot),
            });
        }
        // Only while there is something to join.
        let boost = &n.boost;
        if boost.available || boost.on {
            let choice = &data.settings.boost;
            let chosen = boost.lines.iter().filter(|l| l.why().is_none());
            let chosen = chosen.filter(|l| choice.uses(&l.uuid, l.metered)).count();
            let state = match (&boost.note, boost.on) {
                (Some(_), false) => "Could not turn on".into(),
                (_, true) if boost.used.is_empty() && chosen < 2 => "Choose two".into(),
                (_, true) if boost.used.is_empty() => "None in use".into(),
                (_, true) => format!("{} connections", boost.used.len()),
                // The limit, where it is switched on: without our Firefox
                // add-on one download stays on one connection.
                _ if !firefox_takes_part() => "Off · many files".into(),
                _ => "Off".into(),
            };
            tiles.push(Tile {
                id: "boost",
                state,
                on: boost.on,
                press: toggle(Effect::Boost(!boost.on)),
                page: Some(Page::Boost),
            });
        }
        if n.available || b.available {
            let on = sys.airplane();
            tiles.push(Tile {
                id: "airplane",
                state: if on { "On" } else { "Off" }.into(),
                on,
                press: toggle(Effect::Airplane(!on)),
                page: None,
            });
        }
        let dnd = data.settings.notifications.do_not_disturb;
        tiles.push(Tile {
            id: "dnd",
            state: if dnd { "On" } else { "Off" }.into(),
            on: dnd,
            press: toggle(Effect::Dnd(!dnd)),
            page: None,
        });
        let dark = data.settings.appearance.dark;
        tiles.push(Tile {
            id: "dark",
            state: if dark { "On" } else { "Off" }.into(),
            on: dark,
            press: toggle(Effect::Dark(!dark)),
            page: None,
        });
        let night = &data.settings.night_light;
        let on = data.night_kelvin > 0;
        let state = match (on, night.scheduled) {
            (true, true) if !night.on => format!("Until {}", night.to),
            (true, _) => "On".into(),
            (false, true) => format!("From {}", night.from),
            _ => "Off".into(),
        };
        let focus = data
            .settings
            .wellbeing
            .focus_left(chrono::Local::now().timestamp());
        tiles.push(Tile {
            id: "focus",
            state: focus.map_or_else(|| "Off".into(), |l| format!("{} min left", l.div_ceil(60))),
            on: focus.is_some(),
            // Off, it first asks for how long.
            press: match focus {
                Some(_) => toggle(Effect::Focus(0)),
                None => does(Do::Go(Page::Focus)),
            },
            page: Some(Page::Focus),
        });
        tiles.push(Tile {
            id: "night",
            state,
            on,
            press: toggle(Effect::NightToggle),
            page: Some(Page::Night),
        });
        let p = &sys.power;
        if !p.profiles.is_empty() {
            let now = p.profile.clone().unwrap_or_default();
            let at = p.profiles.iter().position(|x| *x == now).unwrap_or(0);
            let next = p.profiles[(at + 1) % p.profiles.len()].clone();
            tiles.push(Tile {
                id: "power",
                state: mode_name(&now).to_owned(),
                on: now == "power-saver",
                press: toggle(send(Cmd::Power(power::Command::SetProfile {
                    profile: next,
                }))),
                page: None,
            });
        }
        if !n.vpns.is_empty() {
            let up = n.vpns.iter().find(|v| v.link == Link::Connected);
            let uuid = up.unwrap_or(&n.vpns[0]).uuid.clone();
            let command = if up.is_some() {
                network::Command::VpnDown { uuid }
            } else {
                network::Command::VpnUp { uuid }
            };
            tiles.push(Tile {
                id: "vpn",
                state: up.map_or_else(|| "Off".into(), |v| v.name.clone()),
                on: up.is_some(),
                press: toggle(send(Cmd::Network(command))),
                page: Some(Page::Vpn),
            });
        }
        let count = data.screens.monitors.len();
        tiles.push(Tile {
            id: "screens",
            state: match data.screens.shown() {
                _ if count < 2 => "One screen".into(),
                Some(p) => super::project::name(p).into(),
                None => format!("{count} screens"),
            },
            on: false,
            press: toggle(Effect::Open(Kind::Project)),
            page: None,
        });
        if crate::cast::installed() {
            let on = data.cast.state == "casting";
            tiles.push(Tile {
                id: "cast",
                state: if on {
                    data.cast.name.clone()
                } else {
                    "Off".into()
                },
                on,
                press: toggle(Effect::Open(Kind::Cast(None))),
                page: None,
            });
        }
        if recorder_installed() {
            // The same as Win+Shift+R: it starts the recorder, or stops it.
            let on = data.marks.recording().is_some();
            tiles.push(Tile {
                id: "record",
                state: if on { "Recording" } else { "Off" }.into(),
                on,
                press: toggle(Effect::Action("record-screen".into())),
                page: None,
            });
        }
        tiles.push(Tile {
            id: "osk",
            state: if data.osk_open { "On" } else { "Off" }.into(),
            on: data.osk_open,
            press: toggle(Effect::Osk(!data.osk_open)),
            page: None,
        });
        if let Some(mic) = sys.microphone() {
            let on = !mic.muted;
            tiles.push(Tile {
                id: "microphone",
                state: if on { "On" } else { "Off" }.into(),
                on,
                press: toggle(send(Cmd::Audio(audio::Command::ToggleMute { input: true }))),
                page: None,
            });
        }
        let privacy = &sys.privacy;
        if privacy.available {
            use nexus_system::privacy::{Command, Device};
            // On means programs may use it.
            for (id, device, off) in [
                ("camera", Device::Camera, privacy.camera_off),
                ("micaccess", Device::Microphone, privacy.microphone_off),
                ("location", Device::Location, privacy.location_off),
            ] {
                tiles.push(Tile {
                    id,
                    state: if off { "Off for all" } else { "On" }.into(),
                    on: !off,
                    press: toggle(send(Cmd::Privacy(Command::Set { device, off: !off }))),
                    page: None,
                });
            }
        }
        if let Some((level, max)) = p.keyboard_light.filter(|k| k.1 > 0) {
            let auto = p.keyboard_auto;
            tiles.push(Tile {
                id: "keyboard",
                state: keyboard::name(level, max, auto),
                on: level > 0 || auto == Some(true),
                press: toggle(send(Cmd::Power(power::Command::StepKeyboardLight {
                    step: keyboard::Step::Cycle,
                }))),
                page: None,
            });
        }
        if let Some(limit) = p.battery.as_ref().and_then(|b| b.charge_limit)
            && helper_installed()
        {
            let on = limit < 100;
            tiles.push(Tile {
                id: "limit",
                state: if on {
                    format!("Stops at {limit}%")
                } else {
                    "Off".into()
                },
                on,
                press: toggle(send(Cmd::Power(power::Command::SetChargeLimit {
                    percent: if on { 100 } else { 80 },
                }))),
                page: None,
            });
        }
        if p.battery.is_some() && p.profiles.iter().any(|x| x == "power-saver") {
            let on = p.profile.as_deref() == Some("power-saver");
            tiles.push(Tile {
                id: "saver",
                state: if on { "On" } else { "Off" }.into(),
                on,
                press: toggle(send(Cmd::Power(power::Command::SetProfile {
                    profile: if on { "balanced" } else { "power-saver" }.into(),
                }))),
                page: None,
            });
        }
        tiles
    }

    /// What can be shown, and the user's own in their order with their sizes.
    fn ordered(&self, data: &Data) -> (Vec<&'static str>, Vec<(Tile, bool)>) {
        let mut all = self.tiles(data);
        let available: Vec<&'static str> = all.iter().map(|t| t.id).collect();
        let list = tiles::list(
            &data.settings.quick_settings.tiles,
            data.sys.network.has_wifi,
        );
        let out = tiles::shown(&list, &available)
            .into_iter()
            .filter_map(|t| {
                let at = all.iter().position(|x| x.id == t.name)?;
                Some((all.swap_remove(at), t.wide))
            })
            .collect();
        (available, out)
    }

    fn tile<'a>(
        &self,
        ui: Ui,
        tile: Tile,
        wide: bool,
        width: f32,
        focused: bool,
    ) -> Element<'a, Message> {
        let (id, on) = (tile.id, tile.on);
        let ink = if on { ui.on_accent() } else { ui.ink() };
        let fill = if on { ui.accent() } else { ui.panel_fill() };
        let t = self.changed.get(id).map_or(1.0, |since| {
            (since.elapsed().as_secs_f32() / CHANGE.as_secs_f32()).min(1.0)
        });
        let solid = iced::Color { a: 1.0, ..ink };
        let icon = art::picture(
            art::tile(id, on, t, solid, fill),
            size::TILE_ICON,
            size::TILE_ICON,
            ink.a,
        );
        let content: Element<'a, Message> = if wide {
            row![
                icon,
                column![one_line(tiles::label(id), 14), one_line(tile.state, 12)].spacing(1)
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        } else {
            icon.into()
        };
        let chevron = tile.page.filter(|_| wide);
        let body = ui
            .tile_button(
                container(content)
                    .center_y(Length::Fill)
                    .align_x(if wide {
                        Alignment::Start
                    } else {
                        Alignment::Center
                    })
                    .width(Length::Fill)
                    .clip(true)
                    .padding(Padding::from([0, if wide { 10 } else { 0 }])),
                Some(tile.press),
                on,
                focused,
            )
            .width(Length::Fill)
            .height(size::TILE_HEIGHT);
        let mut whole = row![body];
        if let Some(page) = chevron {
            whole = whole.push(
                ui.tile_button(
                    container(glyph::line(glyph::CHEVRON_RIGHT, 16.0, ink)).center(Length::Fill),
                    Some(does(Do::Go(page))),
                    on,
                    false,
                )
                .width(28)
                .height(size::TILE_HEIGHT),
            );
        }
        let face = container(whole)
            .width(width)
            .style(move |_| container::Style {
                background: Some(Background::Color(fill)),
                border: Border {
                    radius: size::TILE_RADIUS.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            });
        mouse_area(face)
            .on_enter(does(Do::Hover(id)))
            .on_exit(does(Do::Unhover(id)))
            .on_right_press(does(Do::Edit))
            .into()
    }

    fn labelled<'a>(&self, ui: Ui, name: String, value: String) -> Element<'a, Message> {
        row![
            container(ui.text(name)).width(Length::Fill),
            ui.muted(value).size(13)
        ]
        .into()
    }

    /// Where the pages are, counted in pages.
    fn tiles_at(&self, pages: usize) -> f32 {
        let last = pages.saturating_sub(1) as f32;
        if let Some(pull) = self.pull {
            let at = self.tile_page as f32 - pull / tiles::stride(INNER);
            // Past an end it gives only a little.
            return if at < 0.0 {
                at / 4.0
            } else if at > last {
                last + (at - last) / 4.0
            } else {
                at
            };
        }
        match &self.turning {
            Some((spring, born)) if !spring.is_done(born.elapsed()) => {
                spring.value(born.elapsed()) as f32
            }
            _ => (self.tile_page as f32).min(last),
        }
    }

    fn turn_tiles(&mut self, to: usize, data: &Data) {
        let wide: Vec<bool> = self.ordered(data).1.iter().map(|t| t.1).collect();
        let pages = tiles::page_count(&wide);
        let to = to.min(pages - 1);
        let from = f64::from(self.tiles_at(pages));
        self.pull = None;
        self.tile_page = to;
        self.turning = (!data.settings.appearance.reduce_motion).then(|| {
            let spring = Spring::tuned(from, to as f64, Duration::ZERO, 20.0, 0.9);
            (spring, Instant::now())
        });
    }

    fn swiped(&mut self, swipe: Swipe, data: &Data) -> Vec<Effect> {
        if let Some(edit) = &mut self.edit {
            if let Swipe::Notch(by) = swipe {
                edit.turn(edit.page as isize + by as isize);
            }
            return Vec::new();
        }
        match swipe {
            Swipe::Pull(by) => {
                // A swipe is not a long press.
                self.press += 1;
                self.pull = Some(by);
            }
            Swipe::Let(by) => {
                let far = tiles::stride(INNER) / 4.0;
                let to = if by < -far {
                    self.tile_page + 1
                } else if by > far {
                    self.tile_page.saturating_sub(1)
                } else {
                    self.tile_page
                };
                self.pull = Some(by);
                self.turn_tiles(to, data);
            }
            Swipe::Notch(by) => {
                let to = self.tile_page.saturating_add_signed(by as isize);
                self.turn_tiles(to, data);
            }
        }
        Vec::new()
    }

    fn main<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let sys = &data.sys;
        let (_, ordered) = self.ordered(data);
        let wide: Vec<bool> = ordered.iter().map(|t| t.1).collect();
        // Four rows a page; the sliders below never move.
        let pages = tiles::page_count(&wide);
        let high = tiles::area_height(&wide);
        let (places, _) = tiles::layout(&wide, INNER);
        let stride = tiles::stride(INNER);
        let across = pages as f32 * stride;
        let mut layers: Vec<Element<'a, Message>> =
            vec![Space::new().width(across).height(high).into()];
        for (i, ((tile, wide), place)) in ordered.into_iter().zip(places).enumerate() {
            let (on, mut place) = tiles::paged(place);
            place.x += on as f32 * stride;
            let face = self.tile(ui, tile, wide, place.width, self.focus == i + 1);
            layers.push(pin(face).position(place.position()).into());
        }
        let grid = iced::widget::stack(layers).width(across).height(high);
        let grid = Strip::new(grid, INNER, high, |s| does(Do::Swipe(s)));
        let mut page = column![].spacing(10);
        page = if pages > 1 {
            let current = self.tile_page.min(pages - 1);
            let dots = (0..pages).fold(row![], |dots, i| {
                dots.push(
                    iced::widget::mouse_area(tiles::dot(ui, i == current))
                        .on_press(does(Do::TilePage(i)))
                        .interaction(iced::mouse::Interaction::Pointer),
                )
            });
            page.push(
                column![
                    grid.swipes(self.tiles_at(pages) * stride),
                    container(dots).center_x(Length::Fill),
                ]
                .spacing(4),
            )
        } else {
            page.push(grid)
        };

        if let Some(speaker) = sys.speaker() {
            let value = self.volume.unwrap_or(speaker.volume).min(100);
            let shown = if speaker.muted {
                "Muted".into()
            } else {
                format!("{value}%")
            };
            let mute = ui
                .icon_button(
                    glyph::line(
                        if speaker.muted {
                            "M4 10v4h4l5 4V6l-5 4zM16 10l4 4M20 10l-4 4"
                        } else {
                            "M4 10v4h4l5 4V6l-5 4zM16.500 9a4 4 0 0 1 0 6M19 6.500a8 8 0 0 1 0 11"
                        },
                        18.0,
                        ui.ink(),
                    ),
                    Some(Message::Do(send(Cmd::Audio(audio::Command::ToggleMute {
                        input: false,
                    })))),
                    speaker.muted,
                    false,
                )
                .width(32)
                .height(30);
            let output = ui
                .row_button(
                    row![
                        one_line(speaker.description.clone(), 13),
                        glyph::line(glyph::CHEVRON_RIGHT, 14.0, ui.ink())
                    ]
                    .align_y(Alignment::Center)
                    .spacing(6),
                    Some(does(Do::Go(Page::Sound))),
                    false,
                    false,
                )
                .height(30);
            page = page.push(
                column![
                    self.labelled(ui, "Volume".into(), shown),
                    row![
                        mute,
                        ui.slider(0..=100, value, |v| does(Do::Volume(v)))
                            .on_release(does(Do::SeekDone))
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    output
                ]
                .spacing(2),
            );
        }
        let screens = sys.screens();
        let many = screens.len() > 2;
        if !screens.is_empty() {
            let shown = if many { 1 } else { screens.len() };
            let lone = screens.len() == 1 && screens[0].display.is_none();
            let mut rows = column![].spacing(6);
            for screen in screens.iter().take(shown) {
                let name = if lone {
                    "Brightness".to_owned()
                } else {
                    screen.name.clone()
                };
                rows = rows.push(self.dimmer(ui, name, screen));
            }
            if many {
                rows = rows.push(
                    ui.row_button(
                        row![
                            one_line(format!("{} more screens", screens.len() - 1), 13),
                            glyph::line(glyph::CHEVRON_RIGHT, 14.0, ui.ink())
                        ]
                        .align_y(Alignment::Center)
                        .spacing(6),
                        Some(does(Do::Go(Page::Screens))),
                        false,
                        false,
                    )
                    .height(30),
                );
            } else if screens.len() > 1 {
                rows = rows.push(self.together(data, ui));
            }
            page = page.push(rows);
        }
        if let Some(player) = sys.media.active_player() {
            page = page.push(self.song(data, ui, player));
        }
        let pencil = ui
            .icon_button(
                glyph::line(PENCIL, 16.0, ui.ink()),
                Some(does(Do::Edit)),
                false,
                self.focus == wide.len() + 1,
            )
            .width(30)
            .height(30);
        let mut foot = row![].spacing(8).align_y(Alignment::Center);
        match (&sys.power.battery, sys.battery()) {
            (Some(b), Some((percent, cell))) => {
                let mode = data.settings.battery.percent;
                // The line beside it already says the number.
                let mode = if mode == Percent::Next {
                    Percent::Off
                } else {
                    mode
                };
                let line = row![
                    self.battery_icon(data, ui, percent, cell, mode),
                    container(ui.muted(battery_line(b)).size(13)).width(Length::Fill),
                    glyph::line(glyph::CHEVRON_RIGHT, 14.0, ui.ink())
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                foot = foot.push(
                    ui.row_button(line, Some(does(Do::Go(Page::Battery))), false, false)
                        .height(30),
                );
            }
            _ => foot = foot.push(Space::new().width(Length::Fill)),
        }
        page.push(foot.push(pencil)).into()
    }

    fn battery_icon<'a>(
        &self,
        data: &'a Data,
        ui: Ui,
        percent: u8,
        cell: art::Cell,
        mode: Percent,
    ) -> Element<'a, Message> {
        let ink = iced::Color { a: 1.0, ..ui.ink() };
        let palette = Palette::new(ink, ui.surface());
        let breath = self
            .opened
            .filter(|_| !data.settings.appearance.reduce_motion)
            .map_or(1.0, |at| status::breath(at.elapsed()));
        status::battery(&palette, percent, cell, mode, breath, 22.0)
    }

    /// The battery, and how its percent is written on the icon.
    fn battery_page<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let sys = &data.sys;
        let (Some(b), Some((percent, cell))) = (&sys.power.battery, sys.battery()) else {
            return self.note(ui, "There is no battery.");
        };
        let mode = data.settings.battery.percent;
        let now = match mode {
            Percent::Off => 0,
            Percent::Inside => 1,
            Percent::Next => 2,
        };
        column![
            row![
                self.battery_icon(data, ui, percent, cell, mode),
                container(ui.text(battery_line(b))).width(Length::Fill)
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            row![
                container(ui.text("Percent on the icon")).width(Length::Fill),
                ui.segmented(
                    &["Off", "Inside", "Next to"],
                    now,
                    |i| does(Do::Percent(
                        [Percent::Off, Percent::Inside, Percent::Next][i]
                    )),
                    None
                )
            ]
            .align_y(Alignment::Center)
        ]
        .spacing(12)
        .into()
    }

    /// The sun, the slider and the percent of one screen.
    fn dimmer<'a>(&self, ui: Ui, name: String, screen: &sys::Screen) -> Element<'a, Message> {
        let display = screen.display;
        let value = self
            .brightness
            .filter(|b| b.0 == display)
            .map_or(u32::from(screen.percent), |b| b.1);
        let ink = iced::Color { a: 1.0, ..ui.ink() };
        let sun = art::picture(art::sun(value as f32 / 100.0, ink), 20.0, 20.0, ui.ink().a);
        let low = u32::from(display.is_none());
        column![
            self.labelled(ui, name, format!("{value}%")),
            row![
                container(sun).center_x(32).center_y(30),
                ui.slider(low..=100, value, move |v| does(Do::Dim(display, v)))
                    .on_release(does(Do::SeekDone))
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        ]
        .spacing(2)
        .into()
    }

    fn together<'a>(&self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let on = data.settings.quick_settings.all_screens_together;
        row![
            container(ui.text("All screens together")).width(Length::Fill),
            ui.toggle(on, Some(does(Do::Together(!on))), false)
        ]
        .align_y(Alignment::Center)
        .into()
    }

    fn screens_page<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let mut page = column![].spacing(8);
        for screen in data.sys.screens() {
            page = page.push(self.dimmer(ui, screen.name.clone(), &screen));
        }
        page.push(self.together(data, ui)).into()
    }

    fn editing<'a>(&'a self, data: &'a Data, ui: Ui, edit: &'a Edit) -> Element<'a, Message> {
        let head = row![
            container(ui.heading("Edit tiles")).width(Length::Fill),
            ui.button("Reset", Button::Plain, Some(does(Do::AskReset)), false),
            ui.button("Done", Button::Solid, Some(does(Do::EndEdit)), false)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let mut page = column![head].spacing(10);
        if edit.confirm {
            page = page.push(
                column![
                    ui.text("Put the tiles back as they were at first?"),
                    row![
                        Space::new().width(Length::Fill),
                        ui.button("Cancel", Button::Plain, Some(does(Do::Reset(false))), false),
                        ui.button("Reset", Button::Solid, Some(does(Do::Reset(true))), true)
                    ]
                    .spacing(8)
                ]
                .spacing(8),
            );
        }
        let on: HashMap<&str, bool> = self.tiles(data).iter().map(|t| (t.id, t.on)).collect();
        let area = edit.view(
            ui,
            &|id| on.get(id).copied().unwrap_or(false),
            |t| does(Do::Touch(t)),
            |w| does(Do::Swipe(w)),
        );
        page.push(area).into()
    }

    fn song<'a>(
        &'a self,
        data: &'a Data,
        ui: Ui,
        player: &'a media::Player,
    ) -> Element<'a, Message> {
        let sys = &data.sys;
        let cover: Element<'a, Message> = match &sys.cover {
            Some((_, handle)) => image(handle.clone()).width(56).height(56).into(),
            None => ui
                .well(
                    container(glyph::line(glyph::AUDIO, 24.0, ui.mute())).center(Length::Fill),
                    8.0,
                )
                .width(56)
                .height(56)
                .into(),
        };
        let title = if player.title.is_empty() {
            player.identity.clone()
        } else {
            player.title.clone()
        };
        let words = column![
            one_line(title, 14),
            one_line(player.artist.clone(), 12),
            one_line(player.identity.clone(), 11)
        ];
        let mut card =
            column![row![cover, words].spacing(10).align_y(Alignment::Center)].spacing(6);
        if let Some(length) = player.length_us.filter(|l| *l > 0) {
            let now = player.position_now();
            let value = self.seek.unwrap_or((now / 1_000_000) as u32);
            let end = (length / 1_000_000).max(1) as u32;
            let bar: Element<'a, Message> = if player.can_seek {
                ui.slider(0..=end, value.min(end), |v| does(Do::Seek(v)))
                    .on_release(does(Do::SeekDone))
                    .into()
            } else {
                Space::new().height(4).into()
            };
            card = card.push(
                row![
                    ui.muted(clock(i64::from(value) * 1_000_000)).size(11),
                    container(bar).width(Length::Fill),
                    ui.muted(clock(length)).size(11)
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        let key = |path: &'static str, command: media::Command, can: bool| {
            ui.icon_button(
                glyph::line(path, 18.0, ui.ink()),
                can.then(|| Message::Do(send(Cmd::Media(command)))),
                false,
                false,
            )
        };
        let playing = player.status == media::Status::Playing;
        let mut keys = row![
            Space::new().width(Length::Fill),
            key(
                glyph::PREVIOUS,
                media::Command::Previous,
                player.can_previous
            ),
            key(
                if playing { glyph::PAUSE } else { glyph::PLAY },
                media::Command::PlayPause,
                true
            ),
            key(glyph::NEXT, media::Command::Next, player.can_next),
            Space::new().width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        // Only for players that can.
        if let (Some(shuffle), Some(repeat)) = (player.shuffle, player.repeat) {
            let lit = |path: &'static str, on: bool, command: media::Command| {
                ui.icon_button(
                    glyph::line(path, 18.0, if on { ui.on_accent() } else { ui.ink() }),
                    Some(Message::Do(send(Cmd::Media(command)))),
                    on,
                    false,
                )
            };
            let next = match repeat {
                media::Repeat::Off => media::Repeat::Playlist,
                media::Repeat::Playlist => media::Repeat::Track,
                media::Repeat::Track => media::Repeat::Off,
            };
            let mut all = row![lit(
                glyph::SHUFFLE,
                shuffle,
                media::Command::Shuffle { on: !shuffle }
            )]
            .spacing(10)
            .align_y(Alignment::Center);
            all = all.push(keys).push(lit(
                glyph::REPEAT,
                repeat != media::Repeat::Off,
                media::Command::Repeat { mode: next },
            ));
            if repeat == media::Repeat::Track {
                all = all.push(ui.muted("1").size(11));
            }
            keys = all;
        }
        if player.pid.is_some() && sys.audio.outputs.len() > 1 {
            keys = keys.push(ui.button("Play on", Button::Plain, Some(does(Do::Outputs)), false));
        }
        card = card.push(keys);
        if self.outputs
            && let Some(pid) = player.pid
        {
            for output in sys.audio.outputs.iter().filter(|o| o.ready()) {
                card = card.push(
                    ui.row_button(
                        one_line(output.description.clone(), 13),
                        Some(Message::Do(send(Cmd::Audio(audio::Command::MoveProcess {
                            pid,
                            output: output.name.clone(),
                        })))),
                        false,
                        false,
                    )
                    .height(32),
                );
            }
        }
        if sys.media.players.len() > 1 {
            let mut others = row![].spacing(6);
            for other in sys.media.players.iter().take(4) {
                let on = other.id == player.id;
                others = others.push(
                    ui.button(
                        other.identity.clone(),
                        if on { Button::Solid } else { Button::Plain },
                        Some(Message::Do(send(Cmd::Media(media::Command::Select {
                            id: other.id.clone(),
                        })))),
                        false,
                    )
                    .height(28),
                );
            }
            card = card.push(others);
        }
        container(ui.well(card.padding(10), 12.0).width(Length::Fill)).into()
    }

    fn header<'a>(&self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let back = ui.icon_button(
            glyph::line(glyph::CHEVRON_LEFT, 18.0, ui.ink()),
            Some(does(Do::Go(Page::Main))),
            false,
            false,
        );
        let title = match self.page {
            Page::Wifi if !data.sys.network.has_wifi => "Network",
            page => page.title(),
        };
        let mut head = row![back, container(ui.heading(title)).width(Length::Fill)]
            .spacing(8)
            .align_y(Alignment::Center);
        let toggle =
            |on: bool, command: Cmd| ui.toggle(on, Some(Message::Do(send(command))), false);
        let sys = &data.sys;
        match self.page {
            Page::Wifi if sys.network.has_wifi => {
                let on = sys.network.wifi_enabled;
                if on {
                    head = head.push(self.again(
                        data,
                        ui,
                        sys.network.scanning,
                        Cmd::Network(network::Command::Scan),
                    ));
                }
                head = head.push(toggle(
                    on,
                    Cmd::Network(network::Command::WifiEnable { on: !on }),
                ));
            }
            Page::Bluetooth if sys.bluetooth.available => {
                let on = sys.bluetooth.powered;
                if on {
                    head = head.push(self.again(
                        data,
                        ui,
                        sys.bluetooth.discovering,
                        Cmd::Bluetooth(bluetooth::Command::Discover { on: true }),
                    ));
                }
                head = head.push(toggle(
                    on,
                    Cmd::Bluetooth(bluetooth::Command::Power { on: !on }),
                ));
            }
            Page::Hotspot => {
                if sys.hotspot.on || sys.hotspot.starting {
                    head = head.push(toggle(true, Cmd::Hotspot(hotspot::Command::Stop)));
                } else if let Some(s) = &sys.hotspot_settings {
                    head = head.push(toggle(
                        false,
                        Cmd::Hotspot(hotspot::Command::Start(s.clone())),
                    ));
                }
            }
            Page::Boost => {
                let boost = &sys.network.boost;
                if boost.available || boost.on {
                    head = head.push(ui.toggle(
                        boost.on,
                        Some(Message::Do(Effect::Boost(!boost.on))),
                        false,
                    ));
                }
            }
            Page::Night => {
                head = head.push(ui.toggle(
                    data.night_kelvin > 0,
                    Some(Message::Do(Effect::NightToggle)),
                    false,
                ));
            }
            _ => {}
        }
        head.into()
    }

    /// "Look again" in a page's heading. It turns, and cannot be pressed,
    /// while the looking is still going on.
    fn again<'a>(&self, data: &'a Data, ui: Ui, busy: bool, command: Cmd) -> Element<'a, Message> {
        // In steps, and as a new drawing each: the renderer cannot turn an
        // icon without leaving traces of it behind.
        let step = if busy && !data.settings.appearance.reduce_motion {
            let since = self.opened.map_or(0.0, |at| at.elapsed().as_secs_f32());
            (since.fract() * STEPS as f32) as u32
        } else {
            0
        };
        let ink = if busy { ui.mute() } else { ui.ink() };
        ui.icon_button(
            glyph::path_of(&arrow(step), 18.0, ink),
            (!busy).then(|| Message::Do(send(command))),
            false,
            false,
        )
        .into()
    }

    fn note<'a>(&self, ui: Ui, words: impl text::IntoFragment<'a>) -> Element<'a, Message> {
        ui.muted(words).size(13).width(Length::Fill).into()
    }

    fn password_field<'a>(&'a self, ui: Ui, submit: Message) -> Element<'a, Message> {
        row![
            ui.text_field("Password", &self.password)
                .id("quick-password")
                .secure(!self.show)
                .on_input(|v| does(Do::Password(v)))
                .on_submit(submit.clone()),
            ui.icon_button(
                glyph::line(glyph::EYE, 18.0, ui.ink()),
                Some(does(Do::ShowPassword)),
                self.show,
                false
            ),
            ui.button("Join", Button::Solid, Some(submit), false)
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
    }

    fn network_row<'a>(&'a self, data: &'a Data, ui: Ui, n: &'a Network) -> Element<'a, Message> {
        let failure = data
            .sys
            .wifi_failure
            .as_ref()
            .filter(|f| f.0 == n.ssid)
            .map(|f| &f.1);
        let words = match (n.link, n.saved.is_some()) {
            (Link::Connected, _) => "Connected",
            (Link::Connecting | Link::Stalled, _) => "Connecting",
            (_, true) => "Saved",
            _ => "",
        };
        let mut line = row![
            wifi_glyph(ui, n.strength),
            one_line(n.ssid.clone(), 14),
            text(words).size(12)
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if n.security != Security::Open && n.security != Security::Owe {
            line = line.push(glyph::line(glyph::LOCK, 14.0, ui.mute()));
        }
        let open = self.open_row.as_deref() == Some(n.ssid.as_str());
        let direct = n.link == Link::Disconnected || n.link == Link::Off;
        let press = if direct && (n.saved.is_some() || !n.security.needs_password()) {
            does(Do::Join(n.ssid.clone()))
        } else {
            does(Do::Row(n.ssid.clone()))
        };
        // A saved network that failed opens too, to type a new password.
        let press = if failure.is_some() {
            does(Do::Row(n.ssid.clone()))
        } else {
            press
        };
        let mut out = column![ui.row_button(line, Some(press), false, false).height(36)].spacing(4);
        match failure {
            Some(Failure::WrongPassword) => {
                out = out.push(
                    text("Wrong password. Try again.")
                        .size(13)
                        .color(ui.color(shell_core::theme::Color::rgb(0xC0392B))),
                );
            }
            Some(Failure::PasswordNeeded) | None => {}
            Some(Failure::OutOfRange) => out = out.push(self.note(ui, "It is out of range.")),
            Some(Failure::Timeout) => out = out.push(self.note(ui, "It did not answer in time.")),
            Some(Failure::NoAddress) => out = out.push(self.note(ui, "It gave no address.")),
            Some(Failure::Other(why)) => out = out.push(self.note(ui, brief(why))),
        }
        if open {
            if matches!(n.link, Link::Connected | Link::Connecting | Link::Stalled) {
                let device = data.sys.network.wifi_device.clone().unwrap_or_default();
                out = out.push(
                    row![
                        ui.button(
                            "Disconnect",
                            Button::Plain,
                            Some(Message::Do(send(Cmd::Network(
                                network::Command::Disconnect { device }
                            )))),
                            false
                        ),
                        ui.button(
                            "Forget",
                            Button::Plain,
                            Some(Message::Do(send(Cmd::Network(network::Command::Forget {
                                ssid: n.ssid.clone()
                            })))),
                            false
                        )
                    ]
                    .spacing(8),
                );
            } else if n.security == Security::Enterprise {
                out =
                    out.push(self.note(ui, "Work and school networks cannot be joined here yet."));
            } else {
                out = out.push(self.password_field(ui, does(Do::Join(n.ssid.clone()))));
                if n.saved.is_some() {
                    out = out.push(ui.button(
                        "Forget",
                        Button::Plain,
                        Some(Message::Do(send(Cmd::Network(network::Command::Forget {
                            ssid: n.ssid.clone(),
                        })))),
                        false,
                    ));
                }
            }
        }
        out.into()
    }

    fn wifi<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let n = &data.sys.network;
        // Keyed: a note or a network that comes or goes above the row being
        // typed in must not move the keyboard out of its password field.
        let mut page = iced::widget::keyed::Column::new().spacing(2);
        if !n.available {
            return self.note(ui, "The network service is not running.");
        }
        for device in &n.wired {
            if device.link == Link::Connected {
                page = page.push(
                    key(&device.name),
                    self.note(ui, format!("Wired network connected ({})", device.name)),
                );
            }
        }
        if n.internet == network::Internet::Portal
            && let Some(uri) = &n.check_uri
        {
            page = page.push(key("portal"), ui.button(
                "Sign in to this network",
                Button::Solid,
                Some(Message::Do(Effect::OpenUrl(uri.clone()))),
                false,
            ));
        } else if matches!(
            n.internet,
            network::Internet::None | network::Internet::Limited
        ) {
            page = page.push(key("limited"), self.note(ui, "Connected, but without internet."));
        }
        if !n.has_wifi {
            for device in n.wired.iter().filter(|d| d.link != Link::Connected) {
                page = page.push(
                    key(&device.name),
                    self.note(ui, format!("{}: not connected", device.name)),
                );
            }
            return page
                .push(key("none"), self.note(ui, "This computer has no Wi-Fi."))
                .into();
        }
        if !n.wifi_enabled {
            return page
                .push(key("off"), self.note(ui, "Wi-Fi is off."))
                .into();
        }
        if n.networks.iter().all(|x| !x.in_range) {
            page = page.push(key("looking"), self.note(ui, "Looking for networks"));
        }
        for network in n.networks.iter().filter(|x| x.in_range).take(LIST) {
            page = page.push(key(&network.ssid), self.network_row(data, ui, network));
        }
        page = page.push(
            key("hidden"),
            ui.row_button(
                row![
                    glyph::line(glyph::PLUS, 18.0, ui.ink()),
                    text("Hidden network")
                ]
                .spacing(10),
                Some(does(Do::Hidden)),
                false,
                false,
            )
            .height(36),
        );
        if self.hidden {
            page = page
                .push(
                    key("hidden-name"),
                    ui.text_field("Network name", &self.name)
                        .id("quick-name")
                        .on_input(|v| does(Do::Name(v)))
                        .on_submit(does(Do::JoinHidden)),
                )
                .push(
                    key("hidden-password"),
                    self.password_field(ui, does(Do::JoinHidden)),
                );
            if let Some((name, failure)) = &data.sys.wifi_failure
                && *name == self.name
            {
                page = page.push(key("hidden-failure"), self.note(
                    ui,
                    match failure {
                        Failure::WrongPassword => "Wrong password. Try again.",
                        _ => "That network did not answer.",
                    },
                ));
            }
        }
        page.into()
    }

    fn prompt<'a>(
        &'a self,
        data: &'a Data,
        ui: Ui,
        prompt: &'a sys::Prompt,
    ) -> Element<'a, Message> {
        let name = data
            .sys
            .bluetooth
            .devices
            .iter()
            .find(|d| d.address == prompt.address)
            .map_or_else(|| prompt.address.clone(), |d| d.name.clone());
        let yes_no = |no: &'static str, yes: &'static str| {
            row![
                ui.button(no, Button::Plain, Some(does(Do::Answer(false))), false),
                ui.button(yes, Button::Solid, Some(does(Do::Answer(true))), false)
            ]
            .spacing(8)
        };
        use bluetooth::Question as Q;
        let body: Element<'a, Message> = match &prompt.question {
            Q::Confirm { passkey } => column![
                ui.text(format!("Does {name} show this number?")),
                text(format!("{passkey:06}"))
                    .size(30)
                    .font(nexus_ui::mono()),
                yes_no("No", "Yes, pair")
            ]
            .spacing(8)
            .into(),
            Q::Show { code } => column![
                ui.text(format!("Type this on {name}, then press Enter")),
                text(code.clone()).size(30).font(nexus_ui::mono()),
                ui.button(
                    "Cancel",
                    Button::Plain,
                    Some(does(Do::Answer(false))),
                    false
                )
            ]
            .spacing(8)
            .into(),
            Q::Pin | Q::Passkey => column![
                ui.text(format!("Enter the code {name} asks for")),
                ui.text_field("Code", &self.pin)
                    .id("quick-pin")
                    .on_input(|v| does(Do::Pin(v)))
                    .on_submit(does(Do::Answer(true))),
                yes_no("Cancel", "Pair")
            ]
            .spacing(8)
            .into(),
            Q::Authorize => column![
                ui.text(format!("Allow {name} to pair?")),
                yes_no("No", "Allow")
            ]
            .spacing(8)
            .into(),
        };
        ui.well(container(body).padding(12), 12.0)
            .width(Length::Fill)
            .into()
    }

    fn bluetooth<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let b = &data.sys.bluetooth;
        if !b.available {
            return self.note(ui, "This computer has no Bluetooth.");
        }
        let mut page = column![].spacing(2);
        if let Some(prompt) = &data.sys.prompt {
            page = page.push(self.prompt(data, ui, prompt));
        }
        if let Some(note) = &data.sys.bluetooth_note {
            page = page.push(self.note(ui, brief(note)));
        }
        if !b.powered {
            return page.push(self.note(ui, "Bluetooth is off.")).into();
        }
        let mine = b.devices.iter().filter(|d| d.paired);
        let near = b.devices.iter().filter(|d| !d.paired && !d.name.is_empty());
        for device in mine.take(LIST) {
            page = page.push(self.device(ui, device));
        }
        page = page.push(self.note(
            ui,
            if b.discovering {
                "Looking for devices nearby"
            } else {
                "Devices nearby"
            },
        ));
        for device in near.take(LIST / 2) {
            page = page.push(self.device(ui, device));
        }
        page.into()
    }

    fn device<'a>(&self, ui: Ui, d: &'a bluetooth::Device) -> Element<'a, Message> {
        let mut words = column![one_line(d.name.clone(), 14)];
        let mut under = Vec::new();
        if d.connected {
            under.push("Connected".to_owned());
        }
        if let Some(battery) = d.battery_words() {
            under.push(battery);
        }
        if !under.is_empty() {
            words = words.push(one_line(under.join(" · "), 12));
        }
        let address = d.address.clone();
        let (label, command) = if !d.paired {
            ("Pair", bluetooth::Command::Pair { address })
        } else if d.connected {
            ("Disconnect", bluetooth::Command::Disconnect { address })
        } else {
            ("Connect", bluetooth::Command::Connect { address })
        };
        let line = row![
            device_sign(ui, d),
            words,
            ui.button(
                label,
                Button::Plain,
                Some(Message::Do(send(Cmd::Bluetooth(command)))),
                false
            )
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let mut out = column![
            ui.row_button(line, Some(does(Do::Row(d.address.clone()))), false, false)
                .height(52)
        ];
        if d.paired && self.open_row.as_deref() == Some(d.address.as_str()) {
            out = out.push(ui.button(
                "Remove",
                Button::Plain,
                Some(Message::Do(send(Cmd::Bluetooth(
                    bluetooth::Command::Remove {
                        address: d.address.clone(),
                    },
                )))),
                false,
            ));
        }
        out.into()
    }

    fn hotspot<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let h = &data.sys.hotspot;
        let mut page = column![].spacing(8);
        if let Some(note) = &data.sys.hotspot_note {
            page = page.push(ui.well(container(ui.text(brief(note)).size(13)).padding(10), 10.0));
        }
        if h.on && !h.online {
            page = page.push(self.note(ui, "No internet to share right now."));
        }
        let about = match h.capability {
            _ if h.on && h.shares_radio => {
                Some("One radio does both jobs, so speed is about half.")
            }
            hotspot::Capability::NoWifi => Some("This computer has no Wi-Fi card for a hotspot."),
            hotspot::Capability::OneAtATime => {
                Some("This Wi-Fi chip cannot share while connected to Wi-Fi.")
            }
            hotspot::Capability::Unsupported => Some("This Wi-Fi chip cannot make a hotspot."),
            hotspot::Capability::Concurrent { .. } | hotspot::Capability::SecondCard => {
                Some("Wi-Fi can stay connected while sharing.")
            }
            hotspot::Capability::Unknown => None,
        };
        if let Some(about) = about {
            page = page.push(self.note(ui, about));
        }
        page = page
            .push(
                ui.text_field("Hotspot name", &self.hotspot_name)
                    .id("quick-hotspot-name")
                    .on_input(|v| does(Do::HotspotName(v)))
                    .on_submit(does(Do::SaveHotspot)),
            )
            .push(
                row![
                    ui.text_field("Password", &self.hotspot_password)
                        .id("quick-hotspot-password")
                        .secure(!self.show)
                        .on_input(|v| does(Do::HotspotPassword(v)))
                        .on_submit(does(Do::SaveHotspot)),
                    ui.icon_button(
                        glyph::line(glyph::EYE, 18.0, ui.ink()),
                        Some(does(Do::ShowPassword)),
                        self.show,
                        false
                    )
                ]
                .spacing(6),
            );
        if let Some(saved) = &data.sys.hotspot_settings {
            let changed =
                saved.ssid != self.hotspot_name || saved.password.0 != self.hotspot_password;
            if changed {
                let mut next = saved.clone();
                next.ssid = self.hotspot_name.clone();
                next.password = Secret(self.hotspot_password.clone());
                match next.problem() {
                    Some(why) => page = page.push(self.note(ui, format!("Not saved: {why}."))),
                    None => {
                        page = page.push(ui.button(
                            "Save",
                            Button::Solid,
                            Some(does(Do::SaveHotspot)),
                            false,
                        ));
                    }
                }
            }
        }
        if let Some((_, code)) = &self.qr {
            page = page.push(
                column![
                    image(code.clone()).width(180).height(180),
                    ui.muted(if h.on {
                        "Scan to join"
                    } else {
                        "Scan to join once the hotspot is on"
                    })
                    .size(13)
                ]
                .spacing(4)
                .width(Length::Fill)
                .align_x(Alignment::Center),
            );
        }
        if let Some(saved) = &data.sys.hotspot_settings {
            let choose = |label: &'static str, on: bool, next: hotspot::Settings| {
                ui.button(
                    label,
                    if on { Button::Solid } else { Button::Plain },
                    Some(Message::Do(Effect::Hotspot(next))),
                    false,
                )
                .height(30)
            };
            let mut off = row![].spacing(6);
            for (label, minutes) in [("Never", None), ("10 min", Some(10)), ("30 min", Some(30))] {
                let mut next = saved.clone();
                next.auto_off_minutes = minutes;
                off = off.push(choose(label, saved.auto_off_minutes == minutes, next));
            }
            let mut limit = row![].spacing(6);
            for (label, mb) in [("None", None), ("1 GB", Some(1000)), ("5 GB", Some(5000))] {
                let mut next = saved.clone();
                next.limit_mb = mb;
                limit = limit.push(choose(label, saved.limit_mb == mb, next));
            }
            let mut name = row![].spacing(6);
            for (label, hidden) in [("Shown", false), ("Hidden", true)] {
                let mut next = saved.clone();
                next.hidden = hidden;
                name = name.push(choose(label, saved.hidden == hidden, next));
            }
            page = page
                .push(ui.text("Network name").size(13))
                .push(name)
                .push(ui.text("Turn off when nobody is joined").size(13))
                .push(off)
                .push(ui.text("Data limit").size(13))
                .push(limit);
        }
        if !h.clients.is_empty() {
            page = page.push(ui.heading("Devices"));
            for c in &h.clients {
                let name = c
                    .name
                    .clone()
                    .or_else(|| c.ip.clone())
                    .unwrap_or_else(|| c.mac.clone());
                let used = (c.received + c.sent) / 1_000_000;
                let mac = c.mac.clone();
                let (label, command) = if c.blocked {
                    ("Unblock", hotspot::Command::Unblock { mac })
                } else {
                    ("Block", hotspot::Command::Block { mac })
                };
                page = page.push(
                    row![
                        column![one_line(name, 14), one_line(format!("{used} MB used"), 12)],
                        ui.button(
                            label,
                            Button::Plain,
                            Some(Message::Do(send(Cmd::Hotspot(command)))),
                            false
                        )
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
        }
        page.into()
    }

    fn sound<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let a = &data.sys.audio;
        if !a.available {
            return self.note(ui, "The sound service is not running.");
        }
        let devices = |list: &'a [audio::Device], input: bool| {
            let mut out = column![].spacing(2);
            for d in list {
                let target = if input {
                    audio::Target::Input(d.name.clone())
                } else {
                    audio::Target::Output(d.name.clone())
                };
                // The battery of a Bluetooth device, beside its name.
                let level = data.sys.behind(&d.name).and_then(|b| Some((b, b.level()?)));
                let ink = if d.default { ui.on_accent() } else { ui.ink() };
                let ground = if d.default { ui.accent() } else { ui.panel_fill() };
                let mut name = column![one_line(d.description.clone(), 14)];
                if let Some(detail) = &d.detail {
                    name = name.push(one_line(detail.clone(), 11));
                }
                let mut line = row![name]
                    .spacing(8)
                    .align_y(Alignment::Center);
                if let Some((device, level)) = level {
                    line = line.push(text(format!("{}%", level.percent)).size(13)).push(
                        crate::status::sound(
                            &Palette::new(ink, ground),
                            device.kind,
                            Some(level),
                            18.0,
                        ),
                    );
                }
                out = out.push(
                    ui.row_button(
                        line,
                        Some(Message::Do(send(Cmd::Audio(audio::Command::SetDefault {
                            target,
                        })))),
                        d.default,
                        false,
                    )
                    .height(if d.detail.is_some() { 44 } else { 36 }),
                );
            }
            out
        };
        let mut page = column![ui.heading("Output"), devices(&a.outputs, false)].spacing(6);
        if !a.inputs.is_empty() {
            page = page
                .push(ui.heading("Input"))
                .push(devices(&a.inputs, true));
        }
        if !a.apps.is_empty() {
            page = page.push(ui.heading("Apps"));
            for app in &a.apps {
                let index = app.index;
                let value = self
                    .app_volume
                    .filter(|v| v.0 == index)
                    .map_or(app.volume, |v| v.1)
                    .min(100);
                page = page.push(column![
                    self.labelled(ui, app.name.clone(), format!("{value}%")),
                    ui.slider(0..=100, value, move |v| does(Do::AppVolume(index, v)))
                        .on_release(does(Do::SeekDone))
                ]);
            }
        }
        page = page.push(
            row![
                container(ui.text("Switch when headphones connect").size(13)).width(Length::Fill),
                ui.toggle(
                    a.auto_switch,
                    Some(Message::Do(send(Cmd::Audio(audio::Command::AutoSwitch {
                        on: !a.auto_switch,
                    })))),
                    false
                )
            ]
            .align_y(Alignment::Center),
        );
        page.into()
    }

    fn vpn<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let mut page = column![].spacing(6);
        for v in &data.sys.network.vpns {
            let on = v.link != Link::Off && v.link != Link::Disconnected && v.link != Link::Lost;
            let uuid = v.uuid.clone();
            let command = if on {
                network::Command::VpnDown { uuid }
            } else {
                network::Command::VpnUp { uuid }
            };
            page = page.push(
                row![
                    one_line(v.name.clone(), 14),
                    ui.toggle(on, Some(Message::Do(send(Cmd::Network(command)))), false)
                ]
                .align_y(Alignment::Center),
            );
        }
        page.into()
    }

    fn focus_page<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let settings = &data.settings.wellbeing;
        let button = |label: &'static str, message: Message| {
            ui.button(label, nexus_ui::Kind::Raised, Some(message), false)
        };
        let mut page = column![].spacing(12);
        let now = chrono::Local::now();
        if let Some(left) = settings.focus_left(now.timestamp()) {
            let until = now + chrono::TimeDelta::seconds(i64::from(left));
            page = page.push(
                row![
                    container(ui.text(format!("On until {}", until.format("%H:%M"))))
                        .width(Length::Fill),
                    button("End focus", Message::Do(Effect::Focus(0)))
                ]
                .align_y(Alignment::Center),
            );
        } else {
            page = page
                .push(ui.text("Messages wait quietly for"))
                .push(
                    row![
                        button("25 minutes", does(Do::FocusFor(25))),
                        button("50 minutes", does(Do::FocusFor(50)))
                    ]
                    .spacing(8),
                )
                .push(
                    row![
                        ui.text("Until"),
                        ui.text_field("17:00", &self.focus_at)
                            .id("quick-focus")
                            .on_input(|v| does(Do::FocusAt(v)))
                            .on_submit(does(Do::FocusUntil)),
                        button("Start", does(Do::FocusUntil))
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
        }
        if !self.senders.is_empty() {
            let mut apps = column![ui.text("Also hide until it ends")].spacing(8);
            for app in &self.senders {
                apps = apps.push(
                    row![
                        one_line(app.clone(), 14),
                        ui.toggle(
                            settings.focus_hide.contains(app),
                            Some(Message::Do(Effect::FocusHide(app.clone()))),
                            false
                        )
                    ]
                    .align_y(Alignment::Center),
                );
            }
            page = page.push(
                iced::widget::scrollable(apps).height(Length::Shrink),
            );
        }
        page.into()
    }

    /// What Boost does and does not do, and a switch for each connection.
    fn boost<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let boost = &data.sys.network.boost;
        let choice = &data.settings.boost;
        let taken = boost::Choice {
            off: choice.off.clone(),
            metered: choice.metered.clone(),
        };
        let mut page = column![
            self.note(
                ui,
                if firefox_takes_part() {
                    "Several downloads at once can use different connections, so together \
                     they can finish sooner. A large download in Firefox can use them all, \
                     if the website allows it. Other single downloads do not get faster."
                } else {
                    "Several downloads at once can use different connections, so together \
                     they can finish sooner. A single download does not get faster."
                }
            ),
            self.note(
                ui,
                "Some banks and sign-ins may sign you out. Turn Boost off for those."
            ),
        ]
        .spacing(10);
        for line in &boost.lines {
            let why = match line.why() {
                Some(Why::SignIn) => Some("Needs you to sign in".to_owned()),
                Some(Why::NoInternet) => Some("No internet".into()),
                Some(Why::NoRoute) => Some("Cannot be shared".into()),
                None => boost::twin(&boost.lines, &taken, line)
                    .map(|t| format!("Same router as {}, so no gain", t.title)),
            };
            let mut words = column![one_line(line.title.as_str(), 14)].width(Length::Fill);
            // Only where the name alone does not tell them apart.
            if boost.lines.iter().filter(|l| l.title == line.title).count() > 1 {
                words = words.push(ui.muted(line.interface.as_str()).size(11));
            }
            if line.metered && line.why().is_none() {
                words = words.push(ui.muted("May use up mobile data").size(12));
            }
            if let Some(why) = why {
                words = words.push(ui.muted(why).size(12));
            }
            let mut shown = row![words].spacing(8).align_y(Alignment::Center);
            // No switch for what could not be used anyway.
            if line.why().is_none() {
                // A metered one is off until the person switches it on.
                let used = choice.uses(&line.uuid, line.metered);
                let change = Effect::BoostUse(line.uuid.clone(), !used);
                shown = shown.push(ui.toggle(used, Some(Message::Do(change)), false));
            }
            page = page.push(shown);
        }
        let usable = boost.lines.iter().filter(|l| l.why().is_none());
        let chosen = usable
            .filter(|l| choice.uses(&l.uuid, l.metered))
            .count();
        if !boost.available {
            page = page.push(self.note(ui, "It needs two connections with internet."));
        } else if chosen < 2 {
            page = page.push(self.note(ui, "Choose at least two connections"));
        }
        page = page.push(self.note(
            ui,
            "A connection switched off here stays connected and is only left out of Boost.",
        ));
        if let Some(note) = &boost.note {
            page = page.push(self.note(ui, note.clone()));
        }
        page.into()
    }

    fn night<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let n = &data.settings.night_light;
        // Warmth 0 to 100 is 6000 K down to 2500 K.
        let warmth = self
            .warmth
            .unwrap_or_else(|| 6000u32.saturating_sub(n.temperature.clamp(2500, 6000)) / 35);
        let mut next = n.clone();
        next.scheduled = !n.scheduled;
        let mut page = column![
            column![
                self.labelled(ui, "Warmth".into(), format!("{warmth}%")),
                ui.slider(0..=100, warmth, |v| does(Do::Warmth(v)))
                    .on_release(does(Do::WarmthDone))
            ],
            row![
                container(ui.text("On a schedule")).width(Length::Fill),
                ui.toggle(n.scheduled, Some(Message::Do(Effect::Night(next))), false)
            ]
            .align_y(Alignment::Center)
        ]
        .spacing(12);
        if n.scheduled {
            page = page.push(
                row![
                    ui.text("From"),
                    ui.text_field("20:00", &self.hours.0)
                        .id("quick-from")
                        .on_input(|v| does(Do::From(v)))
                        .on_submit(does(Do::SaveHours)),
                    ui.text("to"),
                    ui.text_field("07:00", &self.hours.1)
                        .id("quick-to")
                        .on_input(|v| does(Do::To(v)))
                        .on_submit(does(Do::SaveHours)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
            let valid = |t: &str| nexus_config::minutes_of(t).is_some();
            if !valid(&self.hours.0) || !valid(&self.hours.1) {
                page = page.push(self.note(ui, "Write times as 20:00."));
            }
        }
        page.into()
    }

    /// A tile held at the edge turns the page after half a second.
    fn time_hold(&mut self) {
        if let Some(hold) = self.edit.as_mut().and_then(|e| e.hold.take()) {
            crate::ext::after(HOLD, crate::ext::Ext::EdgeHold(hold));
        }
    }

    fn start_edit(&mut self, data: &Data) {
        let (available, _) = self.ordered(data);
        let list = tiles::list(
            &data.settings.quick_settings.tiles,
            data.sys.network.has_wifi,
        );
        let still = data.settings.appearance.reduce_motion;
        self.hover = None;
        self.press += 1;
        self.edit = Some(Box::new(Edit::new(list, available, INNER, still)));
    }

    /// Run a change on the edited list and save it at once.
    fn edited(&mut self, change: impl FnOnce(&mut Edit) -> bool) -> Vec<Effect> {
        let Some(edit) = &mut self.edit else {
            return Vec::new();
        };
        if change(edit) {
            vec![Effect::Tiles(edit.list.clone())]
        } else {
            Vec::new()
        }
    }

    fn edit_key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        if self.edit.as_ref().is_some_and(|e| e.confirm) {
            if press.is(Named::Enter) || press.is(Named::Space) {
                return self.input(Input::Quick(Do::Reset(true)), data);
            }
            return Vec::new();
        }
        let typed = |c: &str| matches!(&press.key, Key::Character(k) if k.as_str() == c);
        if press.is(Named::PageDown) || press.is(Named::PageUp) {
            let step = if press.is(Named::PageDown) { 1 } else { -1 };
            self.edited(|e| {
                e.page_key(step);
                false
            })
        } else if press.is(Named::ArrowRight) || press.is(Named::Tab) && !press.modifiers.shift() {
            self.edited(|e| e.arrow(1))
        } else if press.is(Named::ArrowLeft) || press.is(Named::Tab) {
            self.edited(|e| e.arrow(-1))
        } else if press.is(Named::ArrowDown) {
            self.edited(|e| e.arrow(2))
        } else if press.is(Named::ArrowUp) {
            self.edited(|e| e.arrow(-2))
        } else if press.is(Named::Space) || typed(" ") {
            self.edited(|e| {
                e.pick();
                false
            })
        } else if press.is(Named::Delete) || press.is(Named::Backspace) {
            self.edited(Edit::delete)
        } else if typed("+") || typed("=") {
            self.edited(Edit::add)
        } else if typed("s") {
            // The size, for those without the pointer.
            self.edited(Edit::resize_focused)
        } else if press.is(Named::Enter) {
            self.input(Input::Quick(Do::EndEdit), data)
        } else {
            Vec::new()
        }
    }

    fn go(&mut self, page: Page, data: &Data) -> Vec<Effect> {
        let from = self.page;
        if from == page {
            return Vec::new();
        }
        self.back = page == Page::Main;
        self.page = page;
        let policy = nexus_ui::motion::policy(data.settings.appearance.reduce_motion);
        self.slide = Some(Appear::new(motion::MENU, policy));
        self.open_row = None;
        self.hidden = false;
        self.password.clear();
        self.name.clear();
        self.show = false;
        if page == Page::Focus {
            self.senders = crate::app::senders();
            self.senders.extend(data.settings.wellbeing.focus_hide.iter().cloned());
            self.senders.sort();
            self.senders.dedup();
        }
        self.refresh(data);
        let mut effects = Vec::new();
        if from == Page::Bluetooth {
            effects.push(send(Cmd::Bluetooth(bluetooth::Command::Discover {
                on: false,
            })));
        }
        match page {
            // What went wrong last time is old news by now.
            Page::Wifi => effects.extend([
                Effect::ForgetWifiFailure,
                send(Cmd::Network(network::Command::Scan)),
            ]),
            Page::Bluetooth => effects.push(send(Cmd::Bluetooth(bluetooth::Command::Discover {
                on: true,
            }))),
            Page::Hotspot => effects.push(send(Cmd::Hotspot(hotspot::Command::Refresh))),
            _ => {}
        }
        effects
    }

    fn join(&mut self, ssid: &str, data: &Data) -> Vec<Effect> {
        let Some(n) = data.sys.network.networks.iter().find(|n| n.ssid == ssid) else {
            return Vec::new();
        };
        let password = (!self.password.is_empty()).then(|| Secret(self.password.clone()));
        if password.is_none() && n.saved.is_none() && n.security.needs_password() {
            self.open_row = Some(ssid.to_owned());
            return Vec::new();
        }
        self.password.clear();
        self.open_row = None;
        vec![
            Effect::ForgetWifiFailure,
            send(Cmd::Network(network::Command::Connect {
                ssid: ssid.to_owned(),
                password,
                hidden: false,
                security: None,
            })),
        ]
    }
}

const STEPS: u32 = 16;

/// The "again" arrow, turned by `step` of [`STEPS`].
fn arrow(step: u32) -> String {
    use std::f32::consts::{FRAC_PI_4, TAU};
    let start = step as f32 / STEPS as f32 * TAU;
    let end = start + TAU * 0.8;
    let at = |a: f32| (12.0 + 7.0 * a.cos(), 12.0 + 7.0 * a.sin());
    let ((sx, sy), (ex, ey)) = (at(start), at(end));
    // The two sides of the head point back along the way it came.
    let back = end - TAU / 4.0;
    let side = |a: f32| (ex + 4.5 * a.cos(), ey + 4.5 * a.sin());
    let ((ax, ay), (bx, by)) = (side(back + FRAC_PI_4), side(back - FRAC_PI_4));
    format!(
        "M{sx:.2} {sy:.2}A7 7 0 1 1 {ex:.2} {ey:.2}M{ax:.2} {ay:.2}L{ex:.2} {ey:.2}L{bx:.2} {by:.2}"
    )
}

/// The next time the clock reads `text` (`HH:MM`), seconds since 1970.
fn next_at(text: &str, now: chrono::DateTime<chrono::Local>) -> Option<i64> {
    let minutes = nexus_config::minutes_of(text.trim())?;
    let at = |day: chrono::NaiveDate| {
        let time = day.and_hms_opt(minutes / 60, minutes % 60, 0)?;
        time.and_local_timezone(chrono::Local).earliest()
    };
    let today = at(now.date_naive()).filter(|t| *t > now);
    today
        .or_else(|| at(now.date_naive().succ_opt()?))
        .map(|t| t.timestamp())
}

/// What a row of the Wi-Fi page is, so that it stays itself when rows move.
fn key(what: &str) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(what)
}

impl Panel for Quick {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let body: Element<'a, Message> = match self.page {
            Page::Main => match &self.edit {
                Some(edit) => self.editing(data, ui, edit),
                None => self.main(data, ui),
            },
            page => {
                let content = match page {
                    Page::Wifi => self.wifi(data, ui),
                    Page::Bluetooth => self.bluetooth(data, ui),
                    Page::Hotspot => self.hotspot(data, ui),
                    Page::Boost => self.boost(data, ui),
                    Page::Sound => self.sound(data, ui),
                    Page::Vpn => self.vpn(data, ui),
                    Page::Screens => self.screens_page(data, ui),
                    Page::Battery => self.battery_page(data, ui),
                    Page::Focus => self.focus_page(data, ui),
                    Page::Night | Page::Main => self.night(data, ui),
                };
                column![self.header(data, ui), content].spacing(10).into()
            }
        };
        // A new page slides in from the side it lies on.
        let left = self.slide.map_or(0.0, |s| (1.0 - s.progress()) * 40.0);
        // Room on the right for the scroll bar, which lies over the content.
        const BAR: f32 = 12.0;
        let pad = if self.back {
            Padding {
                right: BAR + left,
                ..Padding::ZERO
            }
        } else {
            Padding {
                left,
                right: BAR,
                ..Padding::ZERO
            }
        };
        let inner = container(body).padding(pad);
        let scrolled = container(ui.scroll(inner).width(INNER + BAR))
            .max_height((room.height - 48.0).max(200.0));
        ui.panel(
            scrolled.padding(Padding {
                top: 16.0,
                bottom: 16.0,
                left: 16.0,
                right: WIDTH - 16.0 - INNER - BAR,
            }),
            16.0,
        )
        .width(WIDTH)
        .into()
    }

    fn place(&self, _data: &Data, _room: Room) -> Place {
        Place::top_right()
    }

    fn refresh(&mut self, data: &Data) {
        self.opened.get_or_insert_with(Instant::now);
        let still = data.settings.appearance.reduce_motion;
        self.looking = !still
            && match self.page {
                Page::Wifi => data.sys.network.wifi_enabled && data.sys.network.scanning,
                Page::Bluetooth => data.sys.bluetooth.powered && data.sys.bluetooth.discovering,
                _ => false,
            };
        let now: Vec<(&'static str, bool)> =
            self.tiles(data).iter().map(|t| (t.id, t.on)).collect();
        for &(id, on) in &now {
            if self.was_on.insert(id, on).is_some_and(|was| was != on) && !still {
                self.changed.insert(id, Instant::now());
            }
        }
        if let Some(edit) = &mut self.edit {
            edit.offer(now.iter().map(|t| t.0).collect());
        }
        if let Some(s) = &data.sys.hotspot_settings {
            // Follow the saved ones unless the user is typing.
            if self.hotspot_name.is_empty() && self.hotspot_password.is_empty() {
                self.hotspot_name.clone_from(&s.ssid);
                self.hotspot_password.clone_from(&s.password.0);
            }
            let code = if data.sys.hotspot.on && !data.sys.hotspot.qr.0.is_empty() {
                data.sys.hotspot.qr.0.clone()
            } else if s.problem().is_none() {
                s.qr_text()
            } else {
                String::new()
            };
            if self.qr.as_ref().is_none_or(|q| q.0 != code) {
                self.qr = qr(&code).filter(|_| !code.is_empty()).map(|h| (code, h));
            }
        }
        if self.hours.0.is_empty() {
            self.hours = (
                data.settings.night_light.from.clone(),
                data.settings.night_light.to.clone(),
            );
        }
        // A wrong password opens its field again.
        if let Some((name, Failure::WrongPassword | Failure::PasswordNeeded)) =
            &data.sys.wifi_failure
            && self.page == Page::Wifi
            && !self.hidden
        {
            self.open_row = Some(name.clone());
        }
        if data.sys.prompt.is_some() && self.page != Page::Bluetooth {
            self.page = Page::Bluetooth;
            self.slide = None;
        }
    }

    fn field(&self) -> Option<&'static str> {
        match self.page {
            Page::Wifi if self.hidden && self.name.is_empty() => Some("quick-name"),
            Page::Wifi if self.hidden || self.open_row.is_some() => Some("quick-password"),
            Page::Bluetooth => Some("quick-pin"),
            _ => None,
        }
    }

    fn animating(&self) -> bool {
        self.looking
            || self.slide.is_some_and(|s| !s.done())
            || self.changed.values().any(|at| at.elapsed() < CHANGE)
            || self.edit.as_ref().is_some_and(|e| e.animating())
            || self
                .turning
                .as_ref()
                .is_some_and(|(s, born)| !s.is_done(born.elapsed()))
    }

    /// Escape: from a page back to the first one.
    fn back(&mut self, data: &Data) -> Option<Vec<Effect>> {
        // Esc ends editing and keeps the changes.
        if self.edit.take().is_some() {
            return Some(Vec::new());
        }
        (self.page != Page::Main).then(|| self.go(Page::Main, data))
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        if self.page != Page::Main {
            return Vec::new();
        }
        if self.edit.is_some() {
            return self.edit_key(press, data);
        }
        let (_, ordered) = self.ordered(data);
        let count = ordered.len();
        let wide: Vec<bool> = ordered.iter().map(|t| t.1).collect();
        let on = tiles::pages_of(&wide);
        if press.is(Named::PageDown) || press.is(Named::PageUp) {
            let step = if press.is(Named::PageDown) { 1 } else { -1 };
            self.turn_tiles(self.tile_page.saturating_add_signed(step), data);
            if self.focus > 0
                && let Some(first) = on.iter().position(|p| *p == self.tile_page)
            {
                self.focus = first + 1;
            }
            return Vec::new();
        }
        // After the tiles comes the pencil.
        if self.focus == count + 1 && (press.is(Named::Enter) || press.is(Named::Space)) {
            self.start_edit(data);
            return Vec::new();
        }
        // 0 is nothing; tiles are 1 to `count`, two in a row.
        let to = |step: isize| (self.focus as isize + step).clamp(1, count as isize + 1) as usize;
        let next =
            if press.is(Named::ArrowRight) || (press.is(Named::Tab) && !press.modifiers.shift()) {
                Some(to(1))
            } else if press.is(Named::ArrowLeft) || press.is(Named::Tab) {
                Some(to(-1))
            } else if press.is(Named::ArrowDown) {
                Some(to(if self.focus == 0 { 1 } else { 2 }))
            } else if press.is(Named::ArrowUp) {
                Some(to(-2))
            } else {
                None
            };
        if let Some(next) = next {
            self.focus = next;
            if let Some(&page) = on.get(next - 1)
                && page != self.tile_page
            {
                self.turn_tiles(page, data);
            }
        } else if let Some(tile) = self
            .focus
            .checked_sub(1)
            .and_then(|i| ordered.into_iter().nth(i).map(|t| t.0))
        {
            if press.is(Named::ContextMenu) || (press.is(Named::Enter) && press.modifiers.shift()) {
                return tile.page.map_or_else(Vec::new, |p| self.go(p, data));
            }
            if press.is(Named::Enter) || press.is(Named::Space) {
                return match tile.press {
                    Message::Do(effect) => vec![effect],
                    Message::Input(input) => self.input(input, data),
                    _ => Vec::new(),
                };
            }
        }
        Vec::new()
    }

    fn input(&mut self, input: Input, data: &Data) -> Vec<Effect> {
        let Input::Quick(what) = input else {
            return Vec::new();
        };
        match what {
            Do::Go(page) => return self.go(page, data),
            Do::Row(name) => {
                self.password.clear();
                self.hidden = false;
                self.open_row = (self.open_row.as_ref() != Some(&name)).then_some(name);
            }
            Do::Hidden => {
                self.hidden = !self.hidden;
                self.open_row = None;
                self.password.clear();
                self.name.clear();
            }
            Do::Password(v) => self.password = v,
            Do::Name(v) => self.name = v,
            Do::ShowPassword => self.show = !self.show,
            Do::Join(ssid) => return self.join(&ssid, data),
            Do::JoinHidden => {
                if self.name.is_empty() {
                    return Vec::new();
                }
                let password = (!self.password.is_empty()).then(|| Secret(self.password.clone()));
                let security = Some(if password.is_some() {
                    Security::Wpa
                } else {
                    Security::Open
                });
                return vec![
                    Effect::ForgetWifiFailure,
                    send(Cmd::Network(network::Command::Connect {
                        ssid: self.name.clone(),
                        password,
                        hidden: true,
                        security,
                    })),
                ];
            }
            Do::Pin(v) => self.pin = v,
            Do::Answer(accept) => {
                if let Some(p) = &data.sys.prompt {
                    let code = (!self.pin.is_empty()).then(|| Secret(self.pin.clone()));
                    self.pin.clear();
                    return vec![
                        send(Cmd::Bluetooth(bluetooth::Command::Answer {
                            id: p.id,
                            accept,
                            code,
                        })),
                        Effect::PromptDone,
                    ];
                }
            }
            Do::HotspotName(v) => self.hotspot_name = v,
            Do::HotspotPassword(v) => self.hotspot_password = v,
            Do::SaveHotspot => {
                if let Some(saved) = &data.sys.hotspot_settings {
                    let mut next = saved.clone();
                    next.ssid = self.hotspot_name.clone();
                    next.password = Secret(self.hotspot_password.clone());
                    if next.problem().is_none() {
                        return vec![Effect::Hotspot(next)];
                    }
                }
            }
            Do::From(v) => self.hours.0 = v,
            Do::To(v) => self.hours.1 = v,
            Do::SaveHours => {
                let valid = |t: &str| nexus_config::minutes_of(t).is_some();
                if valid(&self.hours.0) && valid(&self.hours.1) {
                    let mut next = data.settings.night_light.clone();
                    next.from = self.hours.0.clone();
                    next.to = self.hours.1.clone();
                    return vec![Effect::Night(next)];
                }
            }
            Do::Volume(v) => {
                self.volume = Some(v);
                if let Some(d) = data.sys.speaker() {
                    return vec![send(Cmd::Audio(audio::Command::SetVolume {
                        target: audio::Target::Output(d.name.clone()),
                        percent: v,
                    }))];
                }
            }
            Do::AppVolume(index, v) => {
                self.app_volume = Some((index, v));
                return vec![send(Cmd::Audio(audio::Command::SetVolume {
                    target: audio::Target::App(index),
                    percent: v,
                }))];
            }
            Do::Dim(display, v) => {
                self.brightness = Some((display, v));
                return vec![Effect::Brightness {
                    display,
                    percent: v.min(100) as u8,
                }];
            }
            Do::Together(on) => return vec![Effect::Together(on)],
            Do::Percent(mode) => return vec![Effect::BatteryPercent(mode)],
            Do::Edit => {
                if self.edit.is_none() {
                    self.start_edit(data);
                }
            }
            Do::EndEdit => self.edit = None,
            Do::AskReset => {
                if let Some(edit) = &mut self.edit {
                    edit.confirm = true;
                }
            }
            Do::Reset(yes) => {
                if let Some(edit) = &mut self.edit {
                    edit.confirm = false;
                    if yes {
                        edit.list = tiles::default_list(data.sys.network.has_wifi);
                        edit.touch(Touch::Move(iced::Point::new(-1.0, -1.0)));
                        return vec![Effect::Tiles(Vec::new())];
                    }
                }
            }
            Do::Touch(touch) => {
                let effects = self.edited(|e| e.touch(touch));
                self.time_hold();
                return effects;
            }
            Do::Swipe(swipe) => return self.swiped(swipe, data),
            Do::TilePage(page) => self.turn_tiles(page, data),
            Do::Held(hold) => {
                if let Some(edit) = &mut self.edit {
                    edit.held(hold);
                }
                self.time_hold();
            }
            Do::Hover(id) => self.hover = Some(id),
            Do::Unhover(id) => {
                if self.hover == Some(id) {
                    self.hover = None;
                    self.press += 1;
                }
            }
            Do::Pressed => {
                self.press += 1;
                if self.edit.is_none() && self.page == Page::Main && self.hover.is_some() {
                    crate::ext::after(LONG, crate::ext::Ext::LongPress(self.press));
                }
            }
            Do::Released => {
                self.press += 1;
                return self.edited(|e| e.touch(Touch::Up));
            }
            Do::LongPress(press) => {
                if press == self.press && self.hover.is_some() {
                    self.start_edit(data);
                }
            }
            Do::FocusAt(text) => self.focus_at = text,
            Do::FocusFor(minutes) => {
                let until = chrono::Local::now().timestamp() + i64::from(minutes) * 60;
                return vec![Effect::Focus(until)];
            }
            Do::FocusUntil => {
                if let Some(until) = next_at(&self.focus_at, chrono::Local::now()) {
                    return vec![Effect::Focus(until)];
                }
            }
            Do::Warmth(v) => self.warmth = Some(v),
            Do::WarmthDone => {
                if let Some(v) = self.warmth.take() {
                    let mut next = data.settings.night_light.clone();
                    next.temperature = 6000 - v.min(100) * 35;
                    return vec![Effect::Night(next)];
                }
            }
            Do::Seek(v) => self.seek = Some(v),
            // Any slider let go: the services' values count again.
            Do::SeekDone => {
                self.volume = None;
                self.app_volume = None;
                self.brightness = None;
                if let Some(v) = self.seek.take() {
                    return vec![send(Cmd::Media(media::Command::Seek {
                        position_us: i64::from(v) * 1_000_000,
                    }))];
                }
            }
            Do::Outputs => self.outputs = !self.outputs,
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_system::battery_adv::{Level, Parts};

    #[test]
    fn earbuds_show_their_parts_and_nothing_is_guessed() {
        let mut device = bluetooth::Device {
            battery: Some(70),
            ..Default::default()
        };
        assert_eq!(device.battery_words().unwrap(), "Battery 70%");
        let level = |percent, charging| Some(Level { percent, charging });
        device.parts = Some(Parts {
            left: level(80, false),
            right: level(75, false),
            case: level(40, true),
        });
        assert_eq!(
            device.battery_words().unwrap(),
            "L 80% · R 75% · Case 40% charging"
        );
        device.parts = None;
        device.battery = None;
        assert_eq!(device.battery_words(), None);
    }

    #[test]
    fn a_long_error_is_one_short_line() {
        assert_eq!(brief("Traceback:\n  more"), "Traceback:");
        assert_eq!(brief(&"x".repeat(200)).chars().count(), 91);
    }

    #[test]
    fn a_qr_code_is_made() {
        assert!(qr("WIFI:T:WPA;S:a;P:bbbbbbbb;;").is_some());
    }
}
