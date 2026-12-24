//! The corner of both sign-in screens: network and battery signs, the
//! accessibility menu and the power menu. Nothing here starts a program.

use super::{Colours, Control, Message, Screen};
use iced::{
    Alignment, Background, Border, Color, Element, Length,
    widget::{button, column, container, mouse_area, row, space, text},
};
use nexus_ui::{glyph, status, weight};
use std::path::Path;

const PERSON: &str = "M12 3a9 9 0 1 0 .01 0zM12 7.500v.01M7.500 10l4.500 1 4.500-1M12 11v3l-2.500 4M12 14l2.500 4";

/// What is drawn for the network and the battery, read from `/sys`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Signs {
    /// `None` without any network; else whether it is Wi-Fi.
    pub wifi: Option<bool>,
    /// Per cent, and whether it charges.
    pub battery: Option<(u8, bool)>,
}

impl Signs {
    pub fn read() -> Self {
        Self::of(Path::new("/sys/class"))
    }

    fn of(class: &Path) -> Self {
        let word = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap_or_default().trim().to_owned();
        let entries = |dir: &str| {
            std::fs::read_dir(class.join(dir))
                .into_iter()
                .flatten()
                .filter_map(|e| Some(e.ok()?.path()))
        };
        // Only hardware: a device, not a bridge or a container's end.
        let up: Vec<bool> = entries("net")
            .filter(|p| p.join("device").exists() && word(p.join("operstate")) == "up")
            .map(|p| p.join("wireless").exists())
            .collect();
        let battery = entries("power_supply")
            .filter(|p| word(p.join("type")) == "Battery" && word(p.join("scope")) != "Device")
            .find_map(|p| {
                let percent: u8 = word(p.join("capacity")).parse().ok()?;
                Some((percent.min(100), word(p.join("status")) == "Charging"))
            });
        Self {
            // A cable in use wins over Wi-Fi.
            wifi: (!up.is_empty()).then(|| up.iter().all(|w| *w)),
            battery,
        }
    }
}

/// The accessibility choices; only what works is listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Access {
    pub larger: bool,
    pub contrast: bool,
    pub less_motion: bool,
    pub keyboard: bool,
    pub hide_keys: bool,
}

impl Access {
    pub fn listed(&self) -> Vec<(&'static str, bool)> {
        let mut out = vec![
            ("Larger text", self.larger),
            ("High contrast", self.contrast),
            ("Less motion", self.less_motion),
            ("On-screen keyboard", self.keyboard),
        ];
        if self.keyboard {
            out.push(("Hide pressed keys", self.hide_keys));
        }
        out
    }

    pub fn flip(&mut self, i: usize) {
        let field = match i {
            0 => &mut self.larger,
            1 => &mut self.contrast,
            2 => &mut self.less_motion,
            3 => &mut self.keyboard,
            4 => &mut self.hide_keys,
            _ => return,
        };
        *field = !*field;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    Sleep,
    Restart,
    ShutDown,
}

impl Power {
    pub const ALL: [Self; 3] = [Self::Sleep, Self::Restart, Self::ShutDown];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sleep => "Sleep",
            Self::Restart => "Restart",
            Self::ShutDown => "Shut down",
        }
    }

    fn method(self) -> &'static str {
        match self {
            Self::Sleep => "Suspend",
            Self::Restart => "Reboot",
            Self::ShutDown => "PowerOff",
        }
    }

    /// Ask logind over D-Bus. No program is started.
    pub fn perform(self) -> Result<(), String> {
        zbus::blocking::Connection::system()
            .and_then(|c| {
                c.call_method(
                    Some("org.freedesktop.login1"),
                    "/org/freedesktop/login1",
                    Some("org.freedesktop.login1.Manager"),
                    self.method(),
                    // Never a password window from here.
                    &(false),
                )
                .map(|_| ())
            })
            .map_err(|_| format!("{} is not allowed here", self.name()))
    }
}

/// Whether a person, and not only the login screen, has a session here.
pub fn someone_signed_in(sessions: &Path) -> bool {
    std::fs::read_dir(sessions)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .any(|s| s.lines().any(|l| l == "CLASS=user"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Access,
    Power,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Menu {
    pub kind: Kind,
    pub at: usize,
    /// Restart or shut down, waiting to be confirmed.
    pub confirm: Option<Power>,
}

impl Screen {
    fn corner_button<'a>(&self, path: &'static str, kind: Kind) -> Element<'a, Message> {
        let Colours {
            ink,
            surface,
            accent,
            ..
        } = self.colours();
        let on = self.focused(Control::Menu(kind)) || self.menu.is_some_and(|m| m.kind == kind);
        button(container(glyph::line(path, 22.0, ink)).center(Length::Fill))
            .width(44)
            .height(44)
            .padding(0)
            .on_press(Message::Toggle(kind))
            .style(move |_, status| button::Style {
                background: Some(Background::Color(if status == button::Status::Hovered {
                    Color { a: 0.18, ..ink }
                } else {
                    surface
                })),
                border: Border {
                    color: if on { accent } else { Color { a: 0.15, ..ink } },
                    width: if on { 2.0 } else { 1.0 },
                    radius: 22.0.into(),
                },
                ..button::Style::default()
            })
            .into()
    }

    /// The corner buttons, with the network and battery signs when there is
    /// room for them.
    pub(super) fn corner_view<'a>(&self, with_signs: bool) -> Element<'a, Message> {
        let Colours {
            ink, surface, card, ..
        } = self.colours();
        let palette = status::Palette::new(ink, card);
        let mut signs = row![].spacing(10).align_y(Alignment::Center);
        let network = match self.signs.wifi {
            Some(true) => status::wifi(status::Signal::Up, 3, &palette, 1.0),
            Some(false) => status::ethernet(status::Signal::Up, &palette, 1.0),
            None => status::wifi(status::Signal::Off, 3, &palette, 1.0),
        };
        signs = signs.push(status::picture(network, 20.0, 20.0, 1.0));
        if let Some((percent, charging)) = self.signs.battery {
            let battery = status::Battery {
                percent,
                cell: status::Cell::of(charging, false, percent, false, false),
                inside: false,
                breath: 1.0,
            };
            signs = signs
                .push(status::picture(battery.source(&palette), battery.width(), 24.0, 1.0))
                .push(text(format!("{percent}%")).size(14).color(ink));
        }
        let signs = container(signs)
            .padding([0, 14])
            .center_y(44)
            .style(move |_| container::background(surface).border(Border::default().rounded(22)));
        let mut all = row![].spacing(8);
        if with_signs {
            all = all.push(signs);
        }
        all.push(self.corner_button(PERSON, Kind::Access))
            .push(self.corner_button(glyph::POWER, Kind::Power))
            .into()
    }

    fn entry<'a>(&self, label: &'a str, mark: Option<bool>, path: Option<&'static str>, i: usize, at: usize) -> Element<'a, Message> {
        let Colours {
            ink,
            accent,
            ..
        } = self.colours();
        let mut line = row![].spacing(12).align_y(Alignment::Center);
        if let Some(path) = path {
            line = line.push(glyph::line(path, 18.0, ink));
        }
        line = line.push(text(label).size(15).color(ink).width(Length::Fill));
        if let Some(on) = mark {
            // A word as well as the tick, never colour alone.
            line = line.push(text(if on { "On" } else { "Off" }).size(13).color(ink));
        }
        let focus = i == at;
        button(line)
            .width(Length::Fill)
            .padding([10, 12])
            .on_press(Message::Pick(i))
            .style(move |_, status| button::Style {
                background: (focus || status == button::Status::Hovered)
                    .then_some(Background::Color(Color { a: 0.14, ..ink })),
                border: Border {
                    color: if focus { accent } else { Color::TRANSPARENT },
                    width: 2.0,
                    radius: 10.0.into(),
                },
                ..button::Style::default()
            })
            .into()
    }

    /// The open menu above the corner, or below it when the corner is at the
    /// top, with a sheet behind it that closes it.
    pub(super) fn menu_view(&self, top: bool) -> Option<Element<'_, Message>> {
        let menu = self.menu?;
        let Colours { ink, soft, card, .. } = self.colours();
        let mut list = column![].spacing(2);
        if let Some(power) = menu.confirm {
            list = list
                .push(
                    container(
                        column![
                            text(format!("{}?", power.name())).size(17).color(ink).font(weight(iced::font::Weight::Semibold)),
                            text("Open programs lose unsaved work.").size(13).color(soft),
                        ]
                        .spacing(4),
                    )
                    .padding([8, 12]),
                )
                .push(self.entry("Cancel", None, None, 0, menu.at))
                .push(self.entry(power.name(), None, None, 1, menu.at));
        } else {
            match menu.kind {
                Kind::Access => {
                    for (i, (label, on)) in self.access.listed().into_iter().enumerate() {
                        list = list.push(self.entry(label, Some(on), None, i, menu.at));
                    }
                }
                Kind::Power => {
                    let paths = [glyph::SLEEP, glyph::RESTART, glyph::POWER];
                    for (i, (power, path)) in Power::ALL.into_iter().zip(paths).enumerate() {
                        list = list.push(self.entry(power.name(), None, Some(path), i, menu.at));
                    }
                }
            }
        }
        let panel = container(list)
            .padding(6)
            .width(260)
            .style(move |_| {
                container::background(card).border(Border {
                    color: Color { a: 0.2, ..ink },
                    width: 1.0,
                    radius: 14.0.into(),
                })
            });
        let sheet = mouse_area(space().width(Length::Fill).height(Length::Fill)).on_press(Message::Dismiss);
        let placed = container(mouse_area(panel).on_press(Message::Nothing))
            .align_right(Length::Fill)
            .padding(iced::Padding {
                top: if top { 64.0 } else { 0.0 },
                right: 20.0,
                bottom: if top { 0.0 } else { 72.0 },
                left: 0.0,
            });
        let placed = if top { placed } else { placed.align_bottom(Length::Fill) };
        Some(iced::widget::stack![sheet, placed].into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_and_sessions_are_read_from_files() {
        let dir = std::env::temp_dir().join(format!("nexus-signs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (file, text) in [
            ("net/wlan0/operstate", "up\n"),
            ("net/wlan0/device/x", ""),
            ("net/wlan0/wireless/x", ""),
            ("net/veth0/operstate", "up\n"),
            ("power_supply/BAT0/type", "Battery\n"),
            ("power_supply/BAT0/capacity", "63\n"),
            ("power_supply/BAT0/status", "Charging\n"),
            ("sessions/1", "UID=1000\nCLASS=greeter\n"),
        ] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let signs = Signs::of(&dir);
        assert_eq!(signs, Signs { wifi: Some(true), battery: Some((63, true)) });
        assert!(!someone_signed_in(&dir.join("sessions")));
        std::fs::write(dir.join("sessions/2"), "UID=1000\nCLASS=user\n").unwrap();
        assert!(someone_signed_in(&dir.join("sessions")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
