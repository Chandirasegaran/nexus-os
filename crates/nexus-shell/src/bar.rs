//! Layout and look of the bottom task bar, after `prototypes/desktop`.

use crate::clock;
use iced::{
    Alignment, Background, Border, Color, Element, Font, Length, Subscription, Task, font,
    widget::{Space, button, column, container, row, svg, text},
};
use iced_layershell::{
    application,
    reexport::{Anchor, KeyboardInteractivity},
    settings::{LayerShellSettings, Settings},
    to_layer_message,
};
use shell_core::{
    icons::IconId,
    theme::{self, Theme},
};

const HEIGHT: u32 = theme::TASK_BAR_HEIGHT;
/// Square task bar buttons and the icons inside them.
const BUTTON: f32 = 46.0;
const ICON: f32 = 34.0;
const PINNED: [(IconId, &str); 7] = [
    (IconId::Files, "Files"),
    (IconId::Notes, "Text editor"),
    (IconId::Terminal, "Terminal"),
    (IconId::Photos, "Photos"),
    (IconId::Music, "Music"),
    (IconId::Calendar, "Calendar"),
    (IconId::Settings, "Settings"),
];

#[to_layer_message]
#[derive(Debug, Clone)]
pub enum Message {
    Minute,
    /// Buttons need a message to react to hover; they do nothing else yet.
    Pressed,
}

struct Bar {
    time: String,
    date: String,
}

impl Bar {
    fn new() -> Self {
        let now = chrono::Local::now();
        Self {
            time: now.format("%H:%M").to_string(),
            date: now.format("%a %-d %b").to_string(),
        }
    }
}

const FONT: &[u8] = include_bytes!("../../../assets/fonts/hanken-grotesk/HankenGrotesk.ttf");

pub fn run() -> Result<(), iced_layershell::Error> {
    application(Bar::new, || String::from("nexus-shell"), update, view)
        .style(|_, _| iced::theme::Style {
            background_color: color(Theme::LIGHT.rail),
            text_color: color(Theme::LIGHT.rail_ink),
        })
        .subscription(|_| Subscription::run(clock::minutes).map(|()| Message::Minute))
        .settings(Settings {
            default_text_size: 14.into(),
            fonts: vec![FONT.into()],
            default_font: Font::with_name("Hanken Grotesk"),
            antialiasing: true,
            layer_settings: LayerShellSettings {
                anchor: Anchor::Bottom | Anchor::Left | Anchor::Right,
                size: Some((0, HEIGHT)),
                exclusive_zone: HEIGHT as i32,
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            },
            ..Default::default()
        })
        .run()
}

fn update(bar: &mut Bar, message: Message) -> Task<Message> {
    if let Message::Minute = message {
        *bar = Bar::new();
    }
    Task::none()
}

fn color(c: theme::Color) -> Color {
    let [r, g, b, a] = c.to_f32();
    Color { r, g, b, a }
}

fn icon<'a>(id: IconId, size: f32) -> svg::Svg<'a> {
    svg(svg::Handle::from_memory(id.svg_bytes()))
        .width(size)
        .height(size)
}

/// A single-colour symbol, tinted for the rail.
fn symbol<'a>(id: IconId) -> svg::Svg<'a> {
    icon(id, 18.0).style(|_, _| svg::Style {
        color: Some(color(Theme::LIGHT.rail_ink)),
    })
}

/// A rail button: clear until hovered or pressed.
fn flat<'a>(
    content: impl Into<Element<'a, Message>>,
    radius: f32,
    resting: Option<theme::Color>,
) -> button::Button<'a, Message> {
    button(container(content).center_y(Length::Fill))
        .padding([0, 9])
        .on_press(Message::Pressed)
        .style(move |_, status| {
            let fill = match status {
                button::Status::Hovered => Some(theme::RAIL_HOVER),
                button::Status::Pressed => Some(theme::RAIL_FIELD),
                _ => resting,
            };
            button::Style {
                background: fill.map(|c| Background::Color(color(c))),
                text_color: color(Theme::LIGHT.rail_ink),
                border: Border {
                    radius: radius.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        })
}

fn square<'a>(id: IconId) -> button::Button<'a, Message> {
    flat(container(icon(id, ICON)).center_x(Length::Fill), 12.0, None)
        .padding(0)
        .width(BUTTON)
        .height(BUTTON)
}

fn bold() -> Font {
    Font {
        weight: font::Weight::Semibold,
        ..Font::with_name("Hanken Grotesk")
    }
}

fn view(bar: &Bar) -> Element<'_, Message> {
    let weather = flat(
        row![
            icon(IconId::Weather, 28.0),
            column![text("Weather").font(bold()), text("Not set up").size(13)],
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        8.0,
        None,
    )
    .height(BUTTON);

    let search = flat(
        row![symbol(IconId::Search), text("Search")]
            .spacing(8)
            .align_y(Alignment::Center),
        18.0,
        Some(theme::RAIL_FIELD),
    )
    .padding([0, 12])
    .width(150)
    .height(36);

    let mut centre = row![square(IconId::Start), search]
        .spacing(4)
        .align_y(Alignment::Center);
    for (id, _name) in PINNED {
        centre = centre.push(square(id));
    }

    let status = flat(
        row![symbol(IconId::Wifi), symbol(IconId::Volume)]
            .spacing(8)
            .align_y(Alignment::Center),
        8.0,
        None,
    )
    .height(40);
    let time = flat(
        column![
            text(&bar.time).size(13).font(bold()),
            text(&bar.date).size(13)
        ]
        .align_x(Alignment::End),
        8.0,
        None,
    )
    .height(44);
    let show_desktop = flat(
        container(Space::new().width(2).height(22)).style(|_| container::Style {
            background: Some(Background::Color(color(theme::Color {
                a: 128,
                ..Theme::LIGHT.rail_ink
            }))),
            ..container::Style::default()
        }),
        8.0,
        None,
    )
    .padding([0, 6])
    .height(BUTTON);

    row![
        container(weather).width(Length::Fill),
        centre,
        container(
            row![status, time, show_desktop]
                .spacing(2)
                .align_y(Alignment::Center)
        )
        .align_right(Length::Fill),
    ]
    .spacing(8)
    .padding([0, 8])
    .height(Length::Fill)
    .align_y(Alignment::Center)
    .into()
}
