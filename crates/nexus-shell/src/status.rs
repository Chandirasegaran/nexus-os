//! The status icons of the top bar. Each plays once when its state changes and
//! then stays still; only "connecting" repeats, for 30 seconds at most. While
//! nothing moves there is no timer at all.

use crate::{app::Message, sys::Sys};
use iced::{
    Color, Element, Padding,
    widget::{container, stack},
};
use nexus_system::{
    network::{Internet, Link},
    power::Charge,
};
use nexus_ui::{Ui, glyph};
use std::time::{Duration, Instant};

/// How long a change takes to play.
const TRANSITION: Duration = Duration::from_millis(600);
/// How long "connecting" keeps moving.
const CONNECTING: Duration = Duration::from_secs(30);
/// Time between two pictures of a moving icon.
pub const TICK: Duration = Duration::from_millis(50);
const SIZE: f32 = 18.0;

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
    Wifi {
        state: Net,
        bars: u8,
    },
    Ethernet {
        state: Net,
    },
    Bluetooth {
        connecting: bool,
        connected: bool,
    },
    Hotspot {
        starting: bool,
    },
    Volume {
        level: u8,
    },
    Battery {
        fifth: u8,
        charging: bool,
        warning: u8,
    },
}

impl Look {
    fn slot(self) -> u8 {
        match self {
            Look::Wifi { .. } | Look::Ethernet { .. } => 0,
            Look::Bluetooth { .. } => 1,
            Look::Hotspot { .. } => 2,
            Look::Volume { .. } => 3,
            Look::Battery { .. } => 4,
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
            Look::Battery {
                charging, warning, ..
            } => Look::Battery {
                fifth: 0,
                charging,
                warning,
            },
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
    if b.available && b.powered {
        out.push(Look::Bluetooth {
            connecting: false,
            connected: b.devices.iter().any(|d| d.connected),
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
    if let Some(bat) = &sys.power.battery {
        let charging = matches!(bat.charge, Charge::Charging);
        out.push(Look::Battery {
            fifth: bat.percent.min(100).div_ceil(20),
            charging,
            warning: match bat.percent {
                _ if charging => 0,
                0..=10 => 2,
                11..=20 => 1,
                _ => 0,
            },
        });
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
        !self.reduce && (age < TRANSITION || icon.look.connecting() && age < CONNECTING)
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

    pub fn view<'a>(&self, ui: Ui, ink: Color) -> Vec<Element<'a, Message>> {
        let now = self.now.unwrap_or_else(Instant::now);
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
                draw(ui, ink, icon.look, t, phase)
            })
            .collect()
    }
}

/// One drawn path: the path, its colour, and how far down it still is.
type Layer = (String, Color, f32);

fn layers(ui: Ui, ink: Color, look: Look, t: f32, phase: u8) -> Vec<Layer> {
    let faint = ink.scale_alpha(0.28);
    let amber = ui.color(shell_core::theme::Color::rgb(0xF4C430));
    let red = ui.color(shell_core::theme::Color::rgb(0xF2766B));
    let of = |p: &str, c: Color| (p.to_owned(), c, 0.0);
    let cross = |alpha: f32| of("M16 15l5 5M21 15l-5 5", ink.scale_alpha(alpha));
    let warn = of("M18 13l4 7h-8zM18 16v1.500M18 19v.01", amber);
    match look {
        Look::Wifi { state, bars } => {
            const ARCS: [&str; 3] = [
                "M10 17a3 3 0 0 1 4 0",
                "M6.500 13a8 8 0 0 1 11 0",
                "M3 9a13 13 0 0 1 18 0",
            ];
            let lit = match state {
                Net::Connected | Net::NoInternet => bars,
                Net::Connecting => phase + 1,
                _ => 0,
            };
            let mut out: Vec<Layer> = ARCS
                .iter()
                .enumerate()
                .map(|(i, arc)| {
                    let color = if (i as u8) < lit {
                        ink
                    } else if state == Net::Lost {
                        // The arcs fade away.
                        ink.scale_alpha(1.0 - 0.72 * t)
                    } else {
                        faint
                    };
                    of(arc, color)
                })
                .collect();
            match state {
                Net::NoInternet => out.push(warn),
                Net::Lost => out.push(cross(t)),
                Net::Off => out.push(of("M4 4l16 16", ink)),
                _ => {}
            }
            out
        }
        Look::Ethernet { state } => {
            const PLUG: &str = "M7 8h10v5a3 3 0 0 1-3 3h-4a3 3 0 0 1-3-3zM9.500 8V4M14.500 8V4";
            const CABLE: &str = "M12 16v5";
            let (color, slide) = match state {
                // The plug clicks in from above.
                Net::Connected | Net::NoInternet => (ink, -4.0 * (1.0 - t)),
                Net::Lost => (ink.scale_alpha(1.0 - 0.6 * t), -4.0 * t),
                Net::Connecting => (ink, 0.0),
                _ => (faint, -3.0),
            };
            let mut out = vec![(PLUG.to_owned(), color, slide), of(CABLE, color)];
            match state {
                // Dots travel along the cable.
                Net::Connecting => {
                    out[1].1 = faint;
                    out.push(of(&format!("M12 {}v.01", 21 - 2 * i32::from(phase)), ink));
                }
                Net::Connected if t < 1.0 => {
                    out.push(of("M4 13l-2 1M20 13l2 1", amber.scale_alpha(1.0 - t)));
                }
                Net::NoInternet => out.push(warn),
                Net::Lost => out.push(cross(t)),
                _ => {}
            }
            out
        }
        Look::Bluetooth {
            connecting,
            connected,
        } => {
            let mut out = vec![of(glyph::BLUETOOTH, ink)];
            if connecting {
                let far = 2 + phase;
                out.push(of(
                    &format!("M{} 10v4M{} 10v4", 5 - i32::from(far), 19 + i32::from(far)),
                    ink,
                ));
            } else if connected {
                out.push(of("M4 12h.01M20 12h.01", ink.scale_alpha(t)));
            }
            out
        }
        Look::Hotspot { starting } => {
            let second = if starting && phase == 0 { faint } else { ink };
            let third = if starting && phase < 2 { faint } else { ink };
            vec![
                of("M12 11.500v.01", ink),
                of("M8.500 15a5 5 0 1 1 7 0", second),
                of("M5.500 18a9 9 0 1 1 13 0", third),
            ]
        }
        Look::Volume { level } => {
            let mut out = vec![of(glyph::SPEAKER, ink)];
            match level {
                0 => out.push(of("M16 10l4 4M20 10l-4 4", ink.scale_alpha(t))),
                1 => out.push(of("M17 9a4 4 0 0 1 0 6", ink)),
                _ => out.push(of("M16.500 9a4 4 0 0 1 0 6M19 6.500a8 8 0 0 1 0 11", ink)),
            }
            out
        }
        Look::Battery {
            fifth,
            charging,
            warning,
        } => {
            let level = match warning {
                2 => red,
                1 => amber,
                _ => ink,
            };
            let mut out = vec![of("M3 8h16v8H3zM22 11v2", ink)];
            let strokes: String = (0..fifth).map(|i| format!("M{} 11v2", 6 + 2 * i)).collect();
            if !strokes.is_empty() && !charging {
                out.push(of(&strokes, level));
            }
            if charging {
                // The bolt drops in.
                out.push((
                    "M12 6l-4 7h4l-1 5 5-8h-4z".to_owned(),
                    amber,
                    -6.0 * (1.0 - t),
                ));
            }
            out
        }
    }
}

fn draw<'a>(ui: Ui, ink: Color, look: Look, t: f32, phase: u8) -> Element<'a, Message> {
    let drawn = layers(ui, ink, look, t, phase)
        .into_iter()
        .map(|(path, color, down)| {
            let svg = glyph::path_of(&path, SIZE, color);
            // Negative padding is not possible; shift inside a taller box.
            container(svg)
                .padding(Padding {
                    top: (6.0 + down).max(0.0),
                    ..Padding::ZERO
                })
                .width(SIZE)
                .height(SIZE + 12.0)
                .into()
        });
    stack(drawn).width(SIZE).height(SIZE + 12.0).into()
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
