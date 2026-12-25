//! The task bar. Every item's place is computed here, so that what is drawn
//! and what the compositor is told (for minimising into a button) agree.

use crate::{
    app::{Data, Message},
    apps::Task,
    effect::Effect,
    flyouts::Kind,
};
use iced::{
    Alignment, Element, Length, Padding,
    widget::{Space, container, mouse_area, row, stack, text},
};
use nexus_config::Align;
use nexus_ipc::{OutputInfo, Request};
use nexus_ui::{MenuItem, Ui, glyph};
use shell_core::icons::IconId;

const GAP: f32 = 4.0;
const SEARCH: f32 = 150.0;
const WEATHER: f32 = 150.0;
const LABELLED: f32 = 150.0;
const CLOCK: f32 = 150.0;
pub const DESKTOP_SLIVER: f32 = 14.0;

/// What the pointer did to the bar.
#[derive(Debug, Clone)]
pub enum Pointer {
    Press(String),
    Release(String),
    Enter(String),
    Exit(String),
    Menu(String),
    /// Middle click: another window.
    New(String),
}

/// Where things sit, in the bar's own coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub height: f32,
    pub button: f32,
    pub icon: f32,
    pub start_x: f32,
    pub search_w: f32,
    pub weather_x: Option<f32>,
    /// Left edge and width of each task, in order.
    pub tasks: Vec<(f32, f32)>,
}

impl Layout {
    /// Left edge of the search box.
    pub fn search_x(&self) -> f32 {
        self.start_x + self.button + 2.0 + GAP
    }
}

pub fn layout(data: &Data, width: f32, count: usize) -> Layout {
    let s = &data.settings.taskbar;
    let (height, button, icon) = s.size.metrics();
    let start_w = button + 2.0;
    let task_w = if s.labels { LABELLED } else { button };
    let search_w = if s.search_box { SEARCH } else { 0.0 };
    let mut centre = start_w + count as f32 * (task_w + GAP);
    if search_w > 0.0 {
        centre += search_w + GAP;
    }
    let weather = s.weather.then_some(WEATHER);
    let start_x = match s.align {
        Align::Center => ((width - centre) / 2.0).max(weather.map_or(8.0, |w| w + 12.0)),
        Align::Left => 8.0,
    };
    let mut x = start_x + start_w + GAP;
    if search_w > 0.0 {
        x += search_w + GAP;
    }
    let tasks = (0..count)
        .map(|i| (x + i as f32 * (task_w + GAP), task_w))
        .collect();
    let right = DESKTOP_SLIVER
        + button
        + GAP
        + if data.settings.top_bar.show {
            0.0
        } else {
            CLOCK + data.tray.width(&data.settings)
        };
    let weather_x = weather.map(|w| match s.align {
        Align::Center => 8.0,
        Align::Left => width - right - w - 8.0,
    });
    Layout {
        height: height as f32,
        button,
        icon,
        start_x,
        search_w,
        weather_x,
        tasks,
    }
}

pub fn bar_menu(data: &Data, x: f32) -> Kind {
    let s = &data.settings.taskbar;
    let mut items = Vec::new();
    if crate::apps::in_path("nexus-settings") {
        items.push(MenuItem::new(
            "Task bar settings",
            Effect::Exec(
                [
                    "nexus-settings",
                    "--page",
                    "personalize",
                    "--row",
                    "taskbar-align",
                ]
                .map(String::from)
                .to_vec(),
            ),
        ));
    }
    if crate::apps::in_path("nexus-tasks") {
        items.push(MenuItem::new(
            "Task manager",
            Effect::Exec(vec!["nexus-tasks".into()]),
        ));
    }
    items.push(match s.align {
        Align::Center => MenuItem::new("Align icons left", Effect::Align(Align::Left)),
        Align::Left => MenuItem::new("Centre icons", Effect::Align(Align::Center)),
    });
    items.push(MenuItem::new(
        if s.auto_hide {
            "Always show task bar"
        } else {
            "Hide automatically"
        },
        Effect::AutoHide(!s.auto_hide),
    ));
    items.push(MenuItem::new(
        "Join or separate windows",
        Effect::Action("join-windows".into()),
    ));
    items.push(MenuItem::new(
        "Show desktop",
        Effect::Action("show-desktop".into()),
    ));
    Kind::Menu { items, x, y: None }
}

pub fn task_menu(data: &Data, task: &Task, x: f32) -> Kind {
    let mut items = Vec::new();
    if let Some(app) = data.apps.get(&task.id) {
        let id = app.id.clone();
        items.push(if task.windows.is_empty() {
            MenuItem::new("Open", Effect::Launch(id.clone()))
        } else {
            MenuItem::new("New window", Effect::Exec(app.new_window()))
        });
        for action in app.other_actions() {
            items.push(MenuItem::new(
                action.name.clone(),
                Effect::Exec(app.command_of(&action.exec)),
            ));
        }
        if task.windows.len() > 1 {
            for w in &task.windows {
                items.push(MenuItem::new(
                    short(&w.title),
                    Effect::Ipc(Request::Focus { id: w.id }),
                ));
            }
        }
        let start = data
            .settings
            .start
            .pins
            .iter()
            .any(|p| data.apps.get(p).is_some_and(|a| a.id == app.id));
        let pin = |taskbar, on| Effect::Pin {
            id: id.clone(),
            taskbar,
            on,
        };
        items.push(MenuItem::new(
            if task.pinned {
                "Unpin from task bar"
            } else {
                "Pin to task bar"
            },
            pin(true, !task.pinned),
        ));
        items.push(MenuItem::new(
            if start {
                "Unpin from Start"
            } else {
                "Pin to Start"
            },
            pin(false, !start),
        ));
        // The app manager offers the removal; nothing is removed from here.
        if crate::apps::in_path("nexus-apps") {
            items.push(MenuItem::new(
                "Uninstall",
                Effect::Exec(vec!["nexus-apps".into(), "--uninstall".into(), id.clone()]),
            ));
        }
    }
    if !task.windows.is_empty() {
        let close: Vec<Effect> = task
            .windows
            .iter()
            .map(|w| Effect::Ipc(Request::Close { id: w.id }))
            .collect();
        items.push(MenuItem::new(
            if task.windows.len() == 1 {
                "Close window"
            } else {
                "Close all windows"
            },
            Effect::Chain(close),
        ));
    }
    Kind::Menu { items, x, y: None }
}

/// A window's title, cut to fit a menu line.
fn short(title: &str) -> String {
    match title.char_indices().nth(27) {
        Some((end, _)) => format!("{}…", &title[..end]),
        None => title.to_owned(),
    }
}

fn at<'a>(x: f32, y: f32, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding(Padding {
            top: y,
            left: x.max(0.0),
            ..Padding::ZERO
        })
        .into()
}

fn chip<'a>(
    ui: Ui,
    content: impl Into<Element<'a, Message>>,
    size: (f32, f32),
    radius: f32,
    veil: f32,
    focused: bool,
) -> iced::widget::Container<'a, Message> {
    let fill = ui.rail_ink().scale_alpha(veil);
    let ring = ui.accent();
    container(content)
        .center_x(size.0)
        .center_y(size.1)
        .style(move |_| container::Style {
            background: Some(fill.into()),
            border: iced::Border {
                color: ring,
                width: if focused { 2.0 } else { 0.0 },
                radius: radius.into(),
            },
            ..container::Style::default()
        })
}

fn dot<'a>(w: f32, h: f32, fill: iced::Color) -> iced::widget::Container<'a, Message> {
    container(Space::new().width(w).height(h)).style(move |_| container::Style {
        background: Some(fill.into()),
        border: iced::border::rounded(h / 2.0),
        ..container::Style::default()
    })
}

pub struct State<'a> {
    pub hovered: Option<&'a str>,
    /// The item the keyboard is on: 0 is Start, then the tasks.
    pub focus: Option<usize>,
}

pub fn view<'a>(data: &'a Data, output: &'a OutputInfo, state: State<'_>) -> Element<'a, Message> {
    let ui = data.ui;
    let ink = ui.rail_ink();
    let tasks = data.tasks();
    let l = layout(data, output.rect.w as f32, tasks.len());
    let top = (l.height - l.button) / 2.0;
    // Panels open when the button is let go: the toolkit sends the keys to
    // whichever surface last saw a button event, so a release after the panel
    // appeared would take the keyboard away from it.
    let open = |kind: Kind| Message::Open(output.name.clone(), kind);

    let rail = ui.rail();
    let mut layers: Vec<Element<'a, Message>> = vec![
        mouse_area(
            container(Space::new().width(Length::Fill).height(l.height)).style(move |_| {
                container::Style {
                    background: Some(rail.into()),
                    ..container::Style::default()
                }
            }),
        )
        .on_right_release(Message::TaskBarMenu(output.name.clone()))
        .into(),
    ];

    let hovered = |id: &str| state.hovered == Some(id);
    let pointer = |id: &str, element: iced::widget::Container<'a, Message>| {
        let id = id.to_owned();
        mouse_area(element)
            .on_press(Message::Pointer(
                output.name.clone(),
                Pointer::Press(id.clone()),
            ))
            .on_release(Message::Pointer(
                output.name.clone(),
                Pointer::Release(id.clone()),
            ))
            .on_right_release(Message::Pointer(
                output.name.clone(),
                Pointer::Menu(id.clone()),
            ))
            .on_middle_release(Message::Pointer(
                output.name.clone(),
                Pointer::New(id.clone()),
            ))
            .on_enter(Message::Pointer(
                output.name.clone(),
                Pointer::Enter(id.clone()),
            ))
            .on_exit(Message::Pointer(output.name.clone(), Pointer::Exit(id)))
            .interaction(iced::mouse::Interaction::Pointer)
    };

    let start = chip(
        ui,
        iced::widget::svg(iced::widget::svg::Handle::from_memory(
            IconId::Start.svg_bytes(),
        ))
        .width(l.icon)
        .height(l.icon),
        (l.button + 2.0, l.button),
        12.0,
        if hovered("@start") { 0.16 } else { 0.0 },
        state.focus == Some(0),
    );
    layers.push(at(
        l.start_x,
        top,
        mouse_area(start)
            .on_release(open(Kind::Start))
            .on_right_release(open(Kind::Power))
            .on_enter(Message::Pointer(
                output.name.clone(),
                Pointer::Enter("@start".into()),
            ))
            .on_exit(Message::Pointer(
                output.name.clone(),
                Pointer::Exit("@start".into()),
            ))
            .interaction(iced::mouse::Interaction::Pointer),
    ));
    if l.search_w > 0.0 {
        // While its panel is open the box is where it went: three quiet dots.
        let open_here = data.searching.as_deref() == Some(output.name.as_str());
        let content: Element<'a, Message> = if open_here {
            container(text("\u{2022}\u{2022}\u{2022}").size(14).color(ink))
                .center_x(Length::Fill)
                .into()
        } else {
            row![
                glyph::line(glyph::SEARCH, 16.0, ink),
                text("Search").color(ink)
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into()
        };
        let search = chip(ui, content, (l.search_w, 36.0), 18.0, 0.14, false)
            .align_x(Alignment::Start)
            .padding([0, 14]);
        layers.push(at(
            l.search_x(),
            (l.height - 36.0) / 2.0,
            mouse_area(search)
                .on_release(open(Kind::Find))
                .interaction(iced::mouse::Interaction::Pointer),
        ));
    }

    for (i, (task, &(x, w))) in tasks.iter().zip(&l.tasks).enumerate() {
        let veil = if task.focused() {
            0.16
        } else if hovered(&task.id) {
            0.10
        } else {
            0.0
        };
        let mut content = row![data.icons.get(&task.id).view(l.icon, ui.alpha)]
            .spacing(8)
            .align_y(Alignment::Center);
        if data.settings.taskbar.labels {
            content = content.push(
                container(
                    text(task.name.clone())
                        .color(ink)
                        .size(13)
                        .wrapping(text::Wrapping::None),
                )
                .width(Length::Fill)
                .clip(true),
            );
        }
        let mut body = chip(
            ui,
            content,
            (w, l.button),
            10.0,
            veil,
            state.focus == Some(i + 1),
        );
        if data.settings.taskbar.labels {
            body = body.padding([0, 8]);
        }
        layers.push(at(x, top, pointer(&task.id, body)));
        if !task.windows.is_empty() {
            let (pip, fill) = if task.focused() {
                (20.0, ui.accent())
            } else {
                (6.0, ink.scale_alpha(0.7))
            };
            layers.push(at(
                x + (w - pip) / 2.0,
                top + l.button - 3.0,
                dot(pip, 3.0, fill),
            ));
        }
        let unread = data.notes.unread_for(&task.id, &task.name);
        if unread == 0 && data.update_waiting && task.id == "org.nexusos.Settings" {
            let accent = ui.accent();
            layers.push(at(x + w - 14.0, top + 4.0, dot(8.0, 8.0, accent)));
        }
        if unread > 0 {
            let accent = ui.accent();
            let badge = container(
                text(unread.min(99).to_string())
                    .size(10)
                    .color(ui.on_accent())
                    .font(nexus_ui::bold()),
            )
            .center_x(if unread > 9 { 20 } else { 16 })
            .center_y(16)
            .style(move |_| container::Style {
                background: Some(accent.into()),
                border: iced::border::rounded(8),
                ..container::Style::default()
            });
            layers.push(at(x + w - 18.0, top + 2.0, badge));
        }
    }

    if let Some(x) = l.weather_x {
        // Icon and temperature; only the word until there is something to show.
        let label: Element<'_, Message> = match &data.forecast {
            Some(f) => row![
                glyph::path_of(&nexus_forecast::icon(f.code, f.day), 20.0, ink),
                text(nexus_forecast::degrees(
                    f.temperature,
                    data.settings.weather.fahrenheit
                ))
                .color(ink)
                .wrapping(text::Wrapping::None),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center)
            .into(),
            None => text("Weather")
                .color(ink)
                .wrapping(text::Wrapping::None)
                .into(),
        };
        let chip = chip(
            ui,
            label,
            (WEATHER, l.button),
            10.0,
            if hovered("@weather") { 0.12 } else { 0.0 },
            false,
        );
        layers.push(at(
            x,
            top,
            mouse_area(chip)
                .on_release(open(Kind::Widgets))
                .on_enter(Message::Pointer(
                    output.name.clone(),
                    Pointer::Enter("@weather".into()),
                ))
                .on_exit(Message::Pointer(
                    output.name.clone(),
                    Pointer::Exit("@weather".into()),
                ))
                .interaction(iced::mouse::Interaction::Pointer),
        ));
    }
    let width = output.rect.w as f32;
    if !data.settings.top_bar.show {
        let content = row![
            glyph::line(glyph::SLIDERS, 18.0, ink),
            text(data.time()).color(ink).font(nexus_ui::bold())
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let tray = chip(ui, content, (CLOCK, l.button), 10.0, 0.0, false);
        layers.push(at(
            width - DESKTOP_SLIVER - CLOCK,
            top,
            mouse_area(tray)
                .on_release(open(Kind::Calendar))
                .on_right_release(open(Kind::Quick))
                .interaction(iced::mouse::Interaction::Pointer),
        ));
    }
    let apps = data.tray.width(&data.settings);
    let joined = output.joined;
    let mut taken = DESKTOP_SLIVER;
    if !data.settings.top_bar.show {
        taken += CLOCK + apps;
    }
    let join = chip(
        ui,
        glyph::line(glyph::JOIN, 20.0, ink),
        (l.button, l.button),
        10.0,
        match (joined, hovered("@join")) {
            (true, _) => 0.18,
            (false, true) => 0.10,
            _ => 0.0,
        },
        false,
    );
    layers.push(at(
        width - taken - l.button - 4.0,
        top,
        mouse_area(join)
            .on_release(Message::Do(Effect::Ipc(Request::ToggleJoin {
                output: output.name.clone(),
            })))
            .on_enter(Message::Pointer(
                output.name.clone(),
                Pointer::Enter("@join".into()),
            ))
            .on_exit(Message::Pointer(
                output.name.clone(),
                Pointer::Exit("@join".into()),
            ))
            .interaction(iced::mouse::Interaction::Pointer),
    ));
    if !data.settings.top_bar.show && apps > 0.0 {
        layers.push(at(
            width - DESKTOP_SLIVER - CLOCK - apps,
            (l.height - 30.0) / 2.0,
            data.tray.view(data, &output.name, None, false),
        ));
    }
    let line = container(dot(2.0, 22.0, ink.scale_alpha(0.35)))
        .center_x(DESKTOP_SLIVER)
        .center_y(l.height);
    layers.push(at(
        width - DESKTOP_SLIVER,
        0.0,
        mouse_area(line)
            .on_press(Message::Do(Effect::Action("show-desktop".into())))
            .interaction(iced::mouse::Interaction::Pointer),
    ));
    stack(layers).width(Length::Fill).height(l.height).into()
}
