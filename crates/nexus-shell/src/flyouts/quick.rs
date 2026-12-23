//! Quick settings: one panel, tiles and sliders on its first page, and a page
//! for each thing that needs choosing, sliding in with a way back.

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
    flyouts::Kind,
    status,
    sys::{self, Cmd},
};
use iced::{
    Alignment, Background, Border, Element, Length, Padding,
    keyboard::key::Named,
    widget::{Space, column, container, image, row, text},
};
use nexus_motion::motion;
use nexus_system::{
    Secret, audio, bluetooth, hotspot, media,
    network::{self, Failure, Link, Network, Security},
    power::{self, Charge},
};
use nexus_ui::{Kind as Button, Ui, glyph, motion::Appear};

pub const WIDTH: f32 = 372.0;
const INNER: f32 = 340.0;
/// Networks and devices listed at most; the nearest come first.
const LIST: usize = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Main,
    Wifi,
    Bluetooth,
    Hotspot,
    Sound,
    Vpn,
    Night,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::Main => "Quick settings",
            Page::Wifi => "Wi-Fi",
            Page::Bluetooth => "Bluetooth",
            Page::Hotspot => "Hotspot",
            Page::Sound => "Sound",
            Page::Vpn => "VPN",
            Page::Night => "Night light",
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
    Brightness(u32),
    Warmth(u32),
    WarmthDone,
    Seek(u32),
    SeekDone,
    Outputs,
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
    password: String,
    name: String,
    show: bool,
    pin: String,
    hotspot_name: String,
    hotspot_password: String,
    qr: Option<(String, image::Handle)>,
    hours: (String, String),
    /// A slider being dragged, shown before the service answers.
    volume: Option<u32>,
    app_volume: Option<(u32, u32)>,
    brightness: Option<u32>,
    warmth: Option<u32>,
    seek: Option<u32>,
    outputs: bool,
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

/// Left, right and case when the device tells; else one level; never a guess.
pub fn battery_words(device: &bluetooth::Device) -> Option<String> {
    if let Some(parts) = device.parts.filter(|p| !p.is_empty()) {
        let one = |name: &str, level: Option<nexus_system::battery_adv::Level>| {
            level.map(|l| {
                let bolt = if l.charging { " charging" } else { "" };
                format!("{name} {}%{bolt}", l.percent)
            })
        };
        let words: Vec<String> = [
            one("L", parts.left),
            one("R", parts.right),
            one("Case", parts.case),
        ]
        .into_iter()
        .flatten()
        .collect();
        return Some(words.join(" · "));
    }
    device.battery.map(|b| format!("Battery {b}%"))
}

fn duration(seconds: u64) -> String {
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

struct Tile {
    name: &'static str,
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
                name: "Wi-Fi",
                state,
                on: n.wifi_enabled,
                press: toggle(send(Cmd::Network(network::Command::WifiEnable {
                    on: !n.wifi_enabled,
                }))),
                page: Some(Page::Wifi),
            });
        }
        // Without a Wi-Fi card the wired network has the first place.
        if n.available && !n.has_wifi && !n.wired.is_empty() {
            let up = n.wired.iter().any(|d| d.link == Link::Connected);
            tiles.push(Tile {
                name: "Ethernet",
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
                (_, 1) => connected[0].to_owned(),
                (_, n) => format!("{n} devices"),
            };
            tiles.push(Tile {
                name: "Bluetooth",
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
                name: "Hotspot",
                state,
                on: h.on,
                press,
                page: Some(Page::Hotspot),
            });
        }
        if n.available || b.available {
            let on = sys.airplane();
            tiles.push(Tile {
                name: "Airplane mode",
                state: if on { "On" } else { "Off" }.into(),
                on,
                press: toggle(Effect::Airplane(!on)),
                page: None,
            });
        }
        let dnd = data.settings.notifications.do_not_disturb;
        tiles.push(Tile {
            name: "Do not disturb",
            state: if dnd { "On" } else { "Off" }.into(),
            on: dnd,
            press: toggle(Effect::Dnd(!dnd)),
            page: None,
        });
        let dark = data.settings.appearance.dark;
        tiles.push(Tile {
            name: "Dark mode",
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
        tiles.push(Tile {
            name: "Night light",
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
                name: "Power mode",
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
                name: "VPN",
                state: up.map_or_else(|| "Off".into(), |v| v.name.clone()),
                on: up.is_some(),
                press: toggle(send(Cmd::Network(command))),
                page: Some(Page::Vpn),
            });
        }
        let count = data.screens.monitors.len();
        tiles.push(Tile {
            name: "Screens",
            state: match data.screens.shown() {
                _ if count < 2 => "One screen".into(),
                Some(p) => super::project::name(p).into(),
                None => format!("{count} screens"),
            },
            on: false,
            press: toggle(Effect::Open(Kind::Project)),
            page: None,
        });
        tiles
    }

    fn tile<'a>(&self, ui: Ui, tile: Tile, focused: bool) -> Element<'a, Message> {
        let on = tile.on;
        let ink = if on { ui.on_accent() } else { ui.ink() };
        let words = column![one_line(tile.name, 14), one_line(tile.state, 12)].spacing(1);
        let mut content = row![].spacing(8).align_y(Alignment::Center);
        if tile.name == "Do not disturb" {
            content = content.push(if on {
                glyph::bell_off(18.0, ink)
            } else {
                glyph::line(glyph::BELL, 18.0, ink)
            });
        }
        let body = ui
            .tile_button(
                container(content.push(words))
                    .center_y(Length::Fill)
                    .padding(Padding::from([0, 12])),
                Some(tile.press),
                on,
                focused,
            )
            .width(Length::Fill)
            .height(50);
        let mut whole = row![body];
        if let Some(page) = tile.page {
            whole = whole.push(
                ui.tile_button(
                    container(glyph::line(glyph::CHEVRON_RIGHT, 16.0, ink)).center(Length::Fill),
                    Some(does(Do::Go(page))),
                    on,
                    false,
                )
                .width(32)
                .height(50),
            );
        }
        let fill = if on { ui.accent() } else { ui.panel_fill() };
        container(whole)
            .width(Length::FillPortion(1))
            .style(move |_| container::Style {
                background: Some(Background::Color(fill)),
                border: Border {
                    radius: 12.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            })
            .into()
    }

    fn labelled<'a>(&self, ui: Ui, name: String, value: String) -> Element<'a, Message> {
        row![
            container(ui.text(name)).width(Length::Fill),
            ui.muted(value).size(13)
        ]
        .into()
    }

    fn main<'a>(&'a self, data: &'a Data, ui: Ui) -> Element<'a, Message> {
        let sys = &data.sys;
        let mut grid = column![].spacing(7);
        let mut line = row![].spacing(8);
        let mut in_line = 0;
        for (i, tile) in self.tiles(data).into_iter().enumerate() {
            line = line.push(self.tile(ui, tile, self.focus == i + 1));
            in_line += 1;
            if in_line == 2 {
                grid = grid.push(line);
                line = row![].spacing(8);
                in_line = 0;
            }
        }
        if in_line == 1 {
            grid = grid.push(line.push(Space::new().width(Length::FillPortion(1))));
        }
        let mut page = column![grid].spacing(10);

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
        if let Some(percent) = sys.power.brightness {
            let value = self
                .brightness
                .or(sys.brightness_goal.map(u32::from))
                .unwrap_or(u32::from(percent));
            page = page.push(column![
                self.labelled(ui, "Brightness".into(), format!("{value}%")),
                ui.slider(1..=100, value, |v| does(Do::Brightness(v)))
                    .on_release(does(Do::SeekDone))
            ]);
        }
        for monitor in &sys.power.external {
            if let Some(percent) = monitor.percent {
                let display = monitor.display;
                page = page.push(column![
                    self.labelled(ui, monitor.name.clone(), format!("{percent}%")),
                    ui.slider(0..=100, u32::from(percent), move |v| Message::Do(send(
                        Cmd::Power(power::Command::SetMonitorBrightness {
                            display,
                            percent: v as u8,
                        })
                    )))
                ]);
            }
        }
        if let Some(player) = sys.media.active_player() {
            page = page.push(self.song(data, ui, player));
        }
        if let Some(b) = &sys.power.battery {
            page = page.push(ui.muted(battery_line(b)).size(13));
        }
        page.into()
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
            for output in &sys.audio.outputs {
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
                head = head.push(toggle(
                    on,
                    Cmd::Network(network::Command::WifiEnable { on: !on }),
                ));
            }
            Page::Bluetooth if sys.bluetooth.available => {
                let on = sys.bluetooth.powered;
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
        let mut page = column![].spacing(2);
        if !n.available {
            return self.note(ui, "The network service is not running.");
        }
        for device in &n.wired {
            if device.link == Link::Connected {
                page =
                    page.push(self.note(ui, format!("Wired network connected ({})", device.name)));
            }
        }
        if n.internet == network::Internet::Portal
            && let Some(uri) = &n.check_uri
        {
            page = page.push(ui.button(
                "Sign in to this network",
                Button::Solid,
                Some(Message::Do(Effect::OpenUrl(uri.clone()))),
                false,
            ));
        } else if matches!(
            n.internet,
            network::Internet::None | network::Internet::Limited
        ) {
            page = page.push(self.note(ui, "Connected, but without internet."));
        }
        if !n.has_wifi {
            for device in n.wired.iter().filter(|d| d.link != Link::Connected) {
                page = page.push(self.note(ui, format!("{}: not connected", device.name)));
            }
            return page
                .push(self.note(ui, "This computer has no Wi-Fi."))
                .into();
        }
        if !n.wifi_enabled {
            return page.push(self.note(ui, "Wi-Fi is off.")).into();
        }
        if n.networks.iter().all(|x| !x.in_range) {
            page = page.push(self.note(ui, "Looking for networks"));
        }
        for network in n.networks.iter().filter(|x| x.in_range).take(LIST) {
            page = page.push(self.network_row(data, ui, network));
        }
        page = page.push(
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
                    ui.text_field("Network name", &self.name)
                        .id("quick-name")
                        .on_input(|v| does(Do::Name(v)))
                        .on_submit(does(Do::JoinHidden)),
                )
                .push(self.password_field(ui, does(Do::JoinHidden)));
            if let Some((name, failure)) = &data.sys.wifi_failure
                && *name == self.name
            {
                page = page.push(self.note(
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
        if let Some(battery) = battery_words(d) {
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
            glyph::line(device_glyph(d.kind), 22.0, ui.ink()),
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
            page = page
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
                out = out.push(
                    ui.row_button(
                        one_line(d.description.clone(), 14),
                        Some(Message::Do(send(Cmd::Audio(audio::Command::SetDefault {
                            target,
                        })))),
                        d.default,
                        false,
                    )
                    .height(36),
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

impl Panel for Quick {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let body: Element<'a, Message> = match self.page {
            Page::Main => self.main(data, ui),
            page => {
                let content = match page {
                    Page::Wifi => self.wifi(data, ui),
                    Page::Bluetooth => self.bluetooth(data, ui),
                    Page::Hotspot => self.hotspot(data, ui),
                    Page::Sound => self.sound(data, ui),
                    Page::Vpn => self.vpn(data, ui),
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
        self.slide.is_some_and(|s| !s.done())
    }

    /// Escape: from a page back to the first one.
    fn back(&mut self, data: &Data) -> Option<Vec<Effect>> {
        (self.page != Page::Main).then(|| self.go(Page::Main, data))
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        if self.page != Page::Main {
            return Vec::new();
        }
        let tiles = self.tiles(data);
        let count = tiles.len();
        // 0 is nothing; tiles are 1 to `count`, two in a row.
        let to = |step: isize| (self.focus as isize + step).clamp(1, count as isize) as usize;
        if press.is(Named::ArrowRight) || (press.is(Named::Tab) && !press.modifiers.shift()) {
            self.focus = to(1);
        } else if press.is(Named::ArrowLeft) || press.is(Named::Tab) {
            self.focus = to(-1);
        } else if press.is(Named::ArrowDown) {
            self.focus = to(if self.focus == 0 { 1 } else { 2 });
        } else if press.is(Named::ArrowUp) {
            self.focus = to(-2);
        } else if let Some(tile) = self
            .focus
            .checked_sub(1)
            .and_then(|i| tiles.into_iter().nth(i))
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
            Do::Brightness(v) => {
                self.brightness = Some(v);
                return vec![send(Cmd::Power(power::Command::SetBrightness {
                    percent: v as u8,
                }))];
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
        assert_eq!(battery_words(&device).unwrap(), "Battery 70%");
        let level = |percent, charging| Some(Level { percent, charging });
        device.parts = Some(Parts {
            left: level(80, false),
            right: level(75, false),
            case: level(40, true),
        });
        assert_eq!(
            battery_words(&device).unwrap(),
            "L 80% · R 75% · Case 40% charging"
        );
        device.parts = None;
        device.battery = None;
        assert_eq!(battery_words(&device), None);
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
