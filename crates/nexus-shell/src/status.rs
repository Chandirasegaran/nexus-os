//! The status icons of the top bar. Each plays once when its state changes and
//! then stays still; only "connecting" repeats, for 30 seconds at most. While
//! nothing moves there is no timer at all.

use crate::{app::Message, sys::Sys};
use iced::{
    Alignment, Color, Element,
    widget::{row, text},
};
use nexus_config::Percent;
use nexus_system::{
    battery_adv::Level,
    bluetooth::Kind,
    network::{Internet, Link},
};
use nexus_ui::{
    Ui, glyph,
    status::{self as art, Cell, Palette, Signal},
    tokens::size,
};
use std::time::{Duration, Instant};

/// How long a change takes to play.
const TRANSITION: Duration = Duration::from_millis(600);
/// How long "connecting" keeps moving.
const CONNECTING: Duration = Duration::from_secs(30);
/// How long the battery breathes after the charger goes in.
const BREATHING: Duration = Duration::from_secs(5);
/// Time between two pictures of a moving icon.
pub const TICK: Duration = Duration::from_millis(50);
const SIZE: f32 = size::STATUS_ICON;

/// The strength of a charging battery's fill `since` it began to breathe.
pub fn breath(since: Duration) -> f32 {
    0.8 + 0.2 * (since.as_secs_f32() * std::f32::consts::TAU / 2.2).cos()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Net {
    Off,
    Disconnected,
    Connecting,
    Connected,
    /// The router was reached, the internet was not.
    NoInternet,
    Lost,
}

/// What one icon shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Wifi { state: Net, bars: u8 },
    Ethernet { state: Net },
    Bluetooth { connecting: bool, connected: bool },
    Hotspot { starting: bool },
    Volume { level: u8 },
    Battery { percent: u8, cell: Cell },
    /// Headphones, earbuds or a speaker that is connected.
    Sound { kind: Kind, level: Option<Level> },
}

impl Look {
    fn slot(self) -> u8 {
        match self {
            Look::Wifi { .. } | Look::Ethernet { .. } => 0,
            Look::Bluetooth { .. } => 1,
            Look::Hotspot { .. } => 2,
            Look::Volume { .. } => 3,
            Look::Battery { .. } => 4,
            Look::Sound { .. } => 5,
        }
    }

    /// What has to differ for the change to be played; strength and level of
    /// charge just change.
    fn key(self) -> Look {
        match self {
            Look::Wifi { state, .. } => Look::Wifi { state, bars: 0 },
            Look::Volume { level } => Look::Volume {
                level: level.min(1),
            },
            Look::Battery { cell, .. } => Look::Battery { percent: 0, cell },
            Look::Sound { kind, .. } => Look::Sound { kind, level: None },
            other => other,
        }
    }

    fn connecting(self) -> bool {
        matches!(
            self,
            Look::Wifi {
                state: Net::Connecting,
                ..
            } | Look::Ethernet {
                state: Net::Connecting
            } | Look::Bluetooth {
                connecting: true,
                ..
            } | Look::Hotspot { starting: true }
        )
    }
}

fn net(link: Link, internet: Internet) -> Net {
    match link {
        Link::Off => Net::Off,
        Link::Disconnected => Net::Disconnected,
        Link::Connecting => Net::Connecting,
        Link::Stalled => Net::Disconnected,
        Link::Lost => Net::Lost,
        Link::Connected => match internet {
            Internet::Online | Internet::Unknown => Net::Connected,
            _ => Net::NoInternet,
        },
    }
}

/// Signal strength as arcs, 0 to 3.
pub fn bars(strength: u8) -> u8 {
    match strength {
        0..=24 => 1,
        25..=59 => 2,
        _ => 3,
    }
}

/// The icons the state asks for, left to right.
pub fn looks(sys: &Sys) -> Vec<Look> {
    let mut out = Vec::new();
    let n = &sys.network;
    if n.available {
        // A cable that carries the connection wins over Wi-Fi.
        let wired = n
            .wired
            .iter()
            .chain(&n.tethers)
            .map(|d| d.link)
            .find(|l| matches!(l, Link::Connected | Link::Connecting));
        match wired {
            Some(link) => out.push(Look::Ethernet {
                state: net(link, n.internet),
            }),
            None if n.has_wifi => {
                let strength = n
                    .networks
                    .iter()
                    .find(|w| w.link != Link::Off && w.link != Link::Disconnected)
                    .map_or(100, |w| w.strength);
                let link = if n.wifi_enabled {
                    n.wifi_link
                } else {
                    Link::Off
                };
                out.push(Look::Wifi {
                    state: net(link, n.internet),
                    bars: bars(strength),
                });
            }
            None => {
                let link = n.wired.first().map_or(Link::Off, |d| d.link);
                out.push(Look::Ethernet {
                    state: net(link, n.internet),
                });
            }
        }
    }
    let b = &sys.bluetooth;
    let sound = sys.sound_device();
    // The device's own sign says that Bluetooth is on.
    if b.available && b.powered && !sound.as_ref().is_some_and(|s| s.bluetooth) {
        out.push(Look::Bluetooth {
            connecting: false,
            connected: b.devices.iter().any(|d| d.connected),
        });
    }
    if let Some(s) = sound {
        out.push(Look::Sound {
            kind: s.kind,
            level: s.level,
        });
    }
    if sys.hotspot.on || sys.hotspot.starting {
        out.push(Look::Hotspot {
            starting: sys.hotspot.starting && !sys.hotspot.on,
        });
    }
    if let Some(d) = sys.speaker() {
        let level = match (d.muted, d.volume) {
            (true, _) | (_, 0) => 0,
            (_, 1..=49) => 1,
            _ => 2,
        };
        out.push(Look::Volume { level });
    }
    if let Some((percent, cell)) = sys.battery() {
        out.push(Look::Battery { percent, cell });
    }
    out
}

struct Icon {
    look: Look,
    since: Instant,
}

#[derive(Default)]
pub struct Status {
    icons: Vec<Icon>,
    now: Option<Instant>,
    reduce: bool,
    /// The first pictures are not changes.
    seen: bool,
}

impl Status {
    /// Follow the state. Changes are played from `now`.
    pub fn update(&mut self, looks: Vec<Look>, reduce: bool, now: Instant) {
        self.reduce = reduce;
        self.now = Some(now);
        let still = now.checked_sub(CONNECTING).unwrap_or(now);
        let mut next = Vec::new();
        for look in looks {
            let old = self.icons.iter().find(|i| i.look.slot() == look.slot());
            let since = match old {
                Some(old) if old.look.key() == look.key() => old.since,
                // A service that only now answers is not an event.
                None if !self.seen && !look.connecting() => still,
                _ => now,
            };
            next.push(Icon { look, since });
        }
        // Once everything has had a moment to answer.
        self.seen |= !next.is_empty();
        self.icons = next;
    }

    fn moving(&self, icon: &Icon, now: Instant) -> bool {
        let age = now.saturating_duration_since(icon.since);
        let charging = matches!(
            icon.look,
            Look::Battery {
                cell: Cell::Charging,
                ..
            }
        );
        !self.reduce
            && (age < TRANSITION
                || icon.look.connecting() && age < CONNECTING
                || charging && age < BREATHING)
    }

    /// Whether a timer is needed.
    pub fn animating(&self) -> bool {
        let now = self.now.unwrap_or_else(Instant::now);
        self.icons.iter().any(|i| self.moving(i, now))
    }

    pub fn tick(&mut self, now: Instant) {
        self.now = Some(now);
    }

    pub fn is_empty(&self) -> bool {
        self.icons.is_empty()
    }

    pub fn view<'a>(&self, ui: Ui, ink: Color, percent: Percent) -> Vec<Element<'a, Message>> {
        let now = self.now.unwrap_or_else(Instant::now);
        let palette = Palette::new(ink, ui.rail());
        self.icons
            .iter()
            .map(|icon| {
                let age = now.saturating_duration_since(icon.since);
                let moving = self.moving(icon, now);
                let t = if moving {
                    (age.as_secs_f32() / TRANSITION.as_secs_f32()).min(1.0)
                } else {
                    1.0
                };
                // 0, 1, 2: the step of the repeating part.
                let phase = if moving {
                    (age.as_millis() / 300 % 3) as u8
                } else {
                    2
                };
                let fill = if moving { breath(age) } else { 1.0 };
                draw(&palette, icon.look, t, phase, fill, percent)
            })
            .collect()
    }
}

fn signal(state: Net, phase: u8) -> Signal {
    match state {
        Net::Off | Net::Lost => Signal::Off,
        Net::Disconnected => Signal::Idle,
        Net::Connecting => Signal::Connecting(phase),
        Net::Connected => Signal::Up,
        Net::NoInternet => Signal::NoInternet,
    }
}

/// The battery as the settings ask, `height` tall.
pub fn battery<'a>(
    palette: &Palette,
    percent: u8,
    cell: Cell,
    mode: Percent,
    breath: f32,
    height: f32,
) -> Element<'a, Message> {
    let picture = art::Battery {
        percent,
        cell,
        inside: mode == Percent::Inside,
        breath: if cell == Cell::Charging { breath } else { 1.0 },
    };
    let width = picture.width() * height / 24.0;
    let drawn = art::picture(picture.source(palette), width, height, 1.0);
    if mode != Percent::Next {
        return drawn.into();
    }
    row![
        drawn,
        text(format!("{percent}%"))
            .size(13)
            .wrapping(text::Wrapping::None)
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .into()
}

/// A sound device's sign with its level as a bar below; without the bar when the
/// device does not say. `size` is the sign's; it stays in line with the others.
pub fn sound<'a>(
    palette: &Palette,
    kind: Kind,
    level: Option<Level>,
    size: f32,
) -> Element<'a, Message> {
    let shape = match kind {
        Kind::Earbuds => art::Sound::Earbuds,
        Kind::Speaker => art::Sound::Speaker,
        _ => art::Sound::Headphones,
    };
    let source = art::sound(shape, level.map(|l| (l.percent, l.charging)), palette);
    art::picture(source, size, size * art::SOUND_HEIGHT / 24.0, palette.ink.a).into()
}

fn draw<'a>(
    p: &Palette,
    look: Look,
    t: f32,
    phase: u8,
    breath: f32,
    percent: Percent,
) -> Element<'a, Message> {
    let ink = p.ink;
    let faint = ink.scale_alpha(0.28);
    let source = match look {
        Look::Wifi { state, bars } => art::wifi(signal(state, phase), bars, p, t),
        // Nothing plugged in is struck through too.
        Look::Ethernet { state } => {
            let state = if state == Net::Disconnected {
                Net::Off
            } else {
                state
            };
            art::ethernet(signal(state, phase), p, t)
        }
        Look::Battery {
            percent: level,
            cell,
        } => return battery(p, level, cell, percent, breath, SIZE),
        Look::Sound { kind, level } => return sound(p, kind, level, SIZE),
        Look::Bluetooth {
            connecting,
            connected,
        } => {
            let mut path = glyph::BLUETOOTH.to_owned();
            if connecting {
                let far = 2 + phase;
                path += &format!("M{} 10v4M{} 10v4", 5 - i32::from(far), 19 + i32::from(far));
            } else if connected {
                path += "M4 12h.01M20 12h.01";
            }
            art::glyph_picture(&path, ink)
        }
        Look::Hotspot { starting } => {
            return iced::widget::stack![
                glyph::line("M12 11.500v.01", SIZE, ink),
                glyph::line(
                    "M8.500 15a5 5 0 1 1 7 0",
                    SIZE,
                    if starting && phase == 0 { faint } else { ink }
                ),
                glyph::line(
                    "M5.500 18a9 9 0 1 1 13 0",
                    SIZE,
                    if starting && phase < 2 { faint } else { ink }
                ),
            ]
            .into();
        }
        Look::Volume { level } => {
            let mut path = glyph::SPEAKER.to_owned();
            path += match level {
                0 => "M16 10l4 4M20 10l-4 4",
                1 => "M17 9a4 4 0 0 1 0 6",
                _ => "M16.500 9a4 4 0 0 1 0 6M19 6.500a8 8 0 0 1 0 11",
            };
            art::glyph_picture(&path, ink)
        }
    };
    art::picture(source, SIZE, SIZE, ink.a).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_move_and_connecting_gives_up() {
        let start = Instant::now();
        let mut s = Status::default();
        let wifi = |state| Look::Wifi { state, bars: 3 };
        s.update(vec![wifi(Net::Connected)], false, start);
        assert!(!s.animating(), "the first picture is still");
        s.update(
            vec![Look::Wifi {
                state: Net::Connected,
                bars: 1,
            }],
            false,
            start,
        );
        assert!(!s.animating(), "strength alone does not move");
        s.update(vec![wifi(Net::Connecting)], false, start);
        assert!(s.animating());
        s.tick(start + Duration::from_secs(29));
        assert!(s.animating());
        s.tick(start + Duration::from_secs(31));
        assert!(!s.animating(), "no longer than 30 s");
        let later = start + Duration::from_secs(40);
        s.update(vec![wifi(Net::Lost)], false, later);
        assert!(s.animating());
        s.tick(later + TRANSITION);
        assert!(!s.animating());
        s.update(vec![wifi(Net::Connected)], true, later);
        assert!(!s.animating(), "reduced motion");
    }
}
