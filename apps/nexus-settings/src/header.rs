//! The picture at the top of the pages where it helps: this computer, a live
//! preview of the desktop's look, and the battery's day.

use crate::{
    pages::{self, State, power::Point},
    rows,
};
use iced::{
    Alignment, Background, Border, Color, ContentFit, Element, Length,
    widget::{Space, column, container, image, row, stack, text},
};
use nexus_config::Align;
use nexus_ui::{Ui, bold};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Head {
    None,
    Computer,
    Look,
    Battery,
    /// How the backup stands, in large words.
    Backup,
    /// A picture of the boot menu with this many lines.
    Boot(u8),
}

impl Head {
    pub fn of(at: &str, state: &State) -> Self {
        match at {
            "home" => Self::Computer,
            "backup" if state.backup.browse.is_none() => Self::Backup,
            "personalize" | "colours" | "background" | "taskbar" => Self::Look,
            "power" if !state.history.is_empty() => Self::Battery,
            "boot" => match pages::boot::preview(state).map(|p| p.lines.len()) {
                Some(n @ 1..) => Self::Boot(n.min(12) as u8),
                _ => Self::None,
            },
            _ => Self::None,
        }
    }

    /// Its height with the room under it.
    pub fn height(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Computer => 112.0,
            Self::Look => 232.0,
            Self::Battery => 196.0,
            Self::Backup => 96.0,
            Self::Boot(lines) => 70.0 + f32::from(lines) * 22.0 + 16.0,
        }
    }
}

/// The bars of the battery graph while the charger was away.
const ON_BATTERY: Color = Color::from_rgb8(0x6F, 0xB3, 0x98);

fn block<'a, M: 'a>(width: f32, height: f32, colour: Color, radius: f32) -> Element<'a, M> {
    container(Space::new().width(width).height(height))
        .style(move |_| container::Style {
            background: Some(Background::Color(colour)),
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// The desktop as it looks now, `w` wide: wallpaper, bars and a window in the
/// colours of the theme.
fn desktop<'a, M: 'a>(ui: Ui, state: &State, w: f32) -> Element<'a, M> {
    let h = w * 0.625;
    let set = state.settings();
    let picture: Element<'a, M> = match pages::personalize::preview(state) {
        Some(handle) => image(handle)
            .content_fit(ContentFit::Cover)
            .width(w)
            .height(h)
            .into(),
        None => block(w, h, ui.panel_fill(), 0.0),
    };
    let bar = ui.rail();
    let mut layers = stack![picture];
    if set.top_bar.show {
        layers = layers.push(block(w, h * 0.055, bar, 0.0));
    }
    let window = container(
        column![
            block(w * 0.22, h * 0.05, ui.ink(), 3.0),
            block(w * 0.34, h * 0.035, ui.mute(), 2.0),
            Space::new().height(Length::Fill),
            row![
                Space::new().width(Length::Fill),
                block(w * 0.13, h * 0.1, ui.accent(), 4.0)
            ],
        ]
        .spacing(h * 0.045),
    )
    .width(w * 0.52)
    .height(h * 0.52)
    .padding(w * 0.035);
    let (surface, line) = (ui.surface(), ui.line());
    let window = window.style(move |_| container::Style {
        background: Some(Background::Color(surface)),
        border: Border {
            radius: 5.0.into(),
            width: 1.0,
            color: line,
        },
        ..container::Style::default()
    });
    layers = layers.push(container(window).center_x(w).padding([h * 0.2, 0.0]));
    let dot = w * 0.038;
    let apps = row![
        block(dot, dot, ui.rail_ink(), dot / 2.0),
        block(dot, dot, Color::from_rgb8(0x6F, 0xB3, 0x98), 2.0),
        block(dot, dot, ui.accent(), 2.0),
        block(dot, dot, Color::from_rgb8(0xDE, 0x6F, 0x52), 2.0),
    ]
    .spacing(dot * 0.6);
    let across = if set.taskbar.align == Align::Left {
        Alignment::Start
    } else {
        Alignment::Center
    };
    let taskbar = container(apps)
        .width(w)
        .height(h * 0.11)
        .padding([0.0, w * 0.03])
        .align_x(across)
        .align_y(Alignment::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(bar)),
            ..container::Style::default()
        });
    let below = column![Space::new().height(h * 0.89), taskbar];
    container(layers.push(below))
        .width(w)
        .height(h)
        .clip(true)
        .into()
}

pub fn view<'a, M: 'a>(
    head: Head,
    ui: Ui,
    state: &'a State,
    computer: &'a [String; 3],
    width: f32,
) -> Option<Element<'a, M>> {
    let content: Element<'a, M> = match head {
        Head::None => return None,
        Head::Backup => {
            let (title, under) = pages::backup::headline(&state.backup, nexus_backup::now());
            column![
                text(title)
                    .size(26)
                    .font(bold())
                    .color(ui.ink())
                    .wrapping(text::Wrapping::None),
                text(under).size(13).color(ui.mute()),
            ]
            .spacing(6)
            .padding([0, 4])
            .into()
        }
        Head::Computer => {
            let [name, model, system] = computer;
            let line = |t: &'a str| {
                text(t)
                    .size(13)
                    .color(ui.mute())
                    .wrapping(text::Wrapping::None)
            };
            let words = column![
                text(name)
                    .size(22)
                    .font(bold())
                    .color(ui.ink())
                    .wrapping(text::Wrapping::None),
                line(model),
                line(system),
            ]
            .spacing(3);
            row![
                desktop(ui, state, 150.0),
                container(words).width(Length::Fill).clip(true)
            ]
            .spacing(20)
            .align_y(Alignment::Center)
            .into()
        }
        Head::Look => {
            let w = (width - 200.0).clamp(220.0, 344.0);
            let look = if ui.dark { "Dark" } else { "Light" };
            let words = column![
                text(format!("{look}, {}", pages::personalize::wall_name(state)))
                    .size(20)
                    .font(bold())
                    .color(ui.ink()),
                ui.muted("Changes show here at once.").size(13),
            ]
            .spacing(4);
            row![desktop(ui, state, w), container(words).width(Length::Fill)]
                .spacing(20)
                .align_y(Alignment::Center)
                .into()
        }
        Head::Boot(_) => {
            let p = pages::boot::preview(state)?;
            let (r, g, b) = p.colour;
            let (back, ink, chosen) = if p.plain {
                (
                    Color::BLACK,
                    Color::from_rgb8(0xaa, 0xaa, 0xaa),
                    Color::from_rgb8(0x55, 0xff, 0xff),
                )
            } else {
                (
                    Color::from_rgb8(r, g, b),
                    Color::from_rgb8(0xc9, 0xd6, 0xd0),
                    ui.accent(),
                )
            };
            let size = if p.large { 15.0 } else { 12.0 };
            let mut lines = column![].align_x(Alignment::Center).width(Length::Fill);
            for (name, default) in p.lines.into_iter().take(12) {
                let line = text(name)
                    .size(size)
                    .color(if default { chosen } else { ink })
                    .wrapping(iced::widget::text::Wrapping::None);
                let line = if default { line.font(bold()) } else { line };
                lines = lines.push(container(line).height(22).clip(true));
            }
            let picture = container(
                column![
                    lines,
                    Space::new().height(Length::Fill),
                    text(p.words).size(11).color(ink)
                ]
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(head.height() - 16.0)
            .padding(16)
            .clip(true)
            .style(move |_| container::Style {
                background: Some(Background::Color(back)),
                border: Border {
                    radius: 12.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            });
            return Some(picture.into());
        }
        Head::Battery => {
            let day = &state.history;
            let each = ((width - 32.0) / day.len().max(1) as f32 - 2.0).clamp(1.0, 14.0);
            let bar = |p: &Option<Point>| match p {
                Some(p) => {
                    let colour = if p.charging {
                        ui.accent()
                    } else {
                        ON_BATTERY
                    };
                    block(each, p.percent.max(2.0), colour, 2.0)
                }
                // Nothing known: the room stays.
                None => block(each, 0.0, Color::TRANSPARENT, 0.0),
            };
            let across = (each + 2.0) * day.len() as f32 - 2.0;
            let bars = row(day.iter().map(bar)).spacing(2).align_y(Alignment::End);
            // A line under all 24 hours, and their names.
            let axis = block(across, 1.0, ui.line(), 0.0);
            let hour = |t: &'static str| ui.muted(t).size(11);
            let hours = row![
                hour("24 h ago"),
                Space::new().width(Length::Fill),
                hour("18 h"),
                Space::new().width(Length::Fill),
                hour("12 h"),
                Space::new().width(Length::Fill),
                hour("6 h"),
                Space::new().width(Length::Fill),
                hour("Now"),
            ]
            .width(across);
            let bars = column![
                container(bars).height(100).align_y(Alignment::End),
                axis,
                hours
            ]
            .spacing(3);
            let fill = ui.panel_fill();
            let chart = container(bars)
                .width(Length::Fill)
                .height(148)
                .padding([12, 16])
                .align_y(Alignment::End)
                .style(move |_| container::Style {
                    background: Some(Background::Color(fill)),
                    border: Border {
                        radius: 12.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                });
            column![
                chart,
                row![
                    ui.muted("Battery level").size(12).width(Length::Fill),
                    block(10.0, 10.0, ui.accent(), 3.0),
                    ui.muted("Charging").size(12),
                    Space::new().width(6),
                    block(10.0, 10.0, ON_BATTERY, 3.0),
                    ui.muted("On battery").size(12),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
            ]
            .spacing(8)
            .into()
        }
    };
    Some(
        container(content)
            .width(width)
            .height(head.height() - rows::GROUP_GAP)
            .into(),
    )
}
