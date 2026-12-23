//! Layout and look of the bottom task bar, after `prototypes/desktop`.

use crate::{
    apps::{self, BUTTON, Click, Icon, Pip, SEARCH_WIDTH, SPACING},
    clock, link,
};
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
use nexus_ipc::{Event, Rect, Reply, Request, WindowInfo};
use shell_core::{
    icons::IconId,
    theme::{self, Theme},
};

const HEIGHT: u32 = theme::TASK_BAR_HEIGHT;
/// The icons inside the square buttons.
const ICON: f32 = 34.0;
const BROWSER: &[u8] = include_bytes!("../assets/browser.svg");
/// What the compositor knows the Start button as; the boot mark flies to it.
const START_ICON: &str = "nexus.start";

#[to_layer_message]
#[derive(Debug, Clone)]
pub enum Message {
    Minute,
    /// Buttons need a message to react to hover; some do nothing else yet.
    Pressed,
    /// Ask the compositor for a shell action, such as `start`.
    Ask(&'static str),
    Open(String),
    Compositor(Event),
}

struct Bar {
    time: String,
    date: String,
    windows: Vec<WindowInfo>,
    /// The screen the bar is on.
    output: Option<Rect>,
    sent: Vec<(String, Rect)>,
}

impl Bar {
    fn new() -> Self {
        let now = chrono::Local::now();
        Self {
            time: now.format("%H:%M").to_string(),
            date: now.format("%a %-d %b").to_string(),
            windows: Vec::new(),
            output: None,
            sent: Vec::new(),
        }
    }

    /// Tell the compositor where the buttons are, when that has changed.
    fn send_rects(&mut self) {
        let Some(output) = self.output else { return };
        let entries = apps::entries(&self.windows);
        let (start, buttons) = apps::button_rects(output, entries.len());
        let rects: Vec<(String, Rect)> = std::iter::once((START_ICON.to_owned(), start))
            .chain(entries.into_iter().map(|a| a.app_id).zip(buttons))
            .collect();
        for (app_id, rect) in &rects {
            if !self.sent.contains(&(app_id.clone(), *rect)) {
                link::send(&Request::SetIconRect {
                    app_id: app_id.clone(),
                    rect: *rect,
                });
            }
        }
        self.sent = rects;
    }
}

/// Say where the Start button is before the bar is first drawn: the boot
/// animation starts as soon as it is.
fn announce_start() {
    let outputs = nexus_ipc::Client::connect().and_then(|mut c| c.request(&Request::Outputs));
    if let Ok(Reply::Outputs { outputs }) = outputs
        && let Some(first) = outputs.first()
    {
        let (start, _) = apps::button_rects(first.rect, apps::entries(&[]).len());
        link::send(&Request::SetIconRect {
            app_id: START_ICON.into(),
            rect: start,
        });
    }
}

const FONT: &[u8] = include_bytes!("../../../assets/fonts/hanken-grotesk/HankenGrotesk.ttf");

pub fn run() -> Result<(), iced_layershell::Error> {
    announce_start();
    application(Bar::new, || String::from("nexus-shell"), update, view)
        .style(|_, _| iced::theme::Style {
            background_color: color(Theme::LIGHT.rail),
            text_color: color(Theme::LIGHT.rail_ink),
        })
        .subscription(|_| {
            Subscription::batch([
                Subscription::run(clock::minutes).map(|()| Message::Minute),
                Subscription::run(link::events).map(Message::Compositor),
            ])
        })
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

/// Start a program, and reap it when it ends.
fn launch(command: &[&str]) {
    let Some((program, args)) = command.split_first() else {
        return;
    };
    match std::process::Command::new(program).args(args).spawn() {
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(err) => eprintln!("nexus-shell: cannot start {program}: {err}"),
    }
}

fn update(bar: &mut Bar, message: Message) -> Task<Message> {
    match message {
        Message::Minute => {
            let now = Bar::new();
            bar.time = now.time;
            bar.date = now.date;
        }
        Message::Ask(name) => link::send(&Request::Action { name: name.into() }),
        Message::Open(app_id) => {
            let entry = apps::entries(&bar.windows)
                .into_iter()
                .find(|a| a.app_id == app_id);
            match entry.map(|a| apps::click(&a, &bar.windows)) {
                Some(Click::Run(command)) => launch(command),
                Some(Click::Ask(request)) => link::send(&request),
                _ => {}
            }
        }
        Message::Compositor(Event::Windows { windows }) => {
            bar.windows = windows;
            bar.send_rects();
        }
        Message::Compositor(Event::Outputs { outputs }) => {
            bar.output = outputs.first().map(|o| o.rect);
            bar.sent.clear();
            bar.send_rects();
        }
        Message::Pressed | Message::Compositor(Event::Action { .. }) => {}
        // The layer-shell messages the macro adds are handled by iced_layershell.
        _ => {}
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

/// An app's button with the pip under its icon.
fn app_button<'a>(app: apps::App, state: Pip) -> button::Button<'a, Message> {
    let picture = match app.icon {
        Icon::Shell(id) => icon(id, ICON),
        Icon::Browser => svg(svg::Handle::from_memory(BROWSER))
            .width(ICON)
            .height(ICON),
    };
    let (width, fill) = match state {
        Pip::None => (6.0, None),
        Pip::Open => (
            6.0,
            Some(theme::Color {
                a: 180,
                ..Theme::LIGHT.rail_ink
            }),
        ),
        Pip::Focused => (18.0, Some(Theme::LIGHT.accent)),
    };
    let pip = container(Space::new().width(width).height(3)).style(move |_| container::Style {
        background: fill.map(|c| Background::Color(color(c))),
        border: Border {
            radius: 1.5.into(),
            ..Border::default()
        },
        ..container::Style::default()
    });
    let content = column![picture, pip].spacing(2).align_x(Alignment::Center);
    flat(container(content).center_x(Length::Fill), 12.0, None)
        .padding(0)
        .width(BUTTON)
        .height(BUTTON)
        .on_press(Message::Open(app.app_id))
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
    .width(SEARCH_WIDTH)
    .height(36)
    .on_press(Message::Ask("search"));

    let start = square(IconId::Start).on_press(Message::Ask("start"));
    let mut centre = row![start, search]
        .spacing(SPACING)
        .align_y(Alignment::Center);
    for app in apps::entries(&bar.windows) {
        let state = apps::pip(&app, &bar.windows);
        centre = centre.push(app_button(app, state));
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
