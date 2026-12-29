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
    /// Names beside the icons, as drawn: off when room runs out.
    pub labels: bool,
    pub weather_x: Option<f32>,
    /// Left edge and width of each task in the bar, in task order;
    /// `None` for a task behind the "More" arrow.
    pub tasks: Vec<Option<(f32, f32)>>,
    /// The "More" arrow, when some tasks do not fit.
    pub more: Option<(f32, f32)>,
}

impl Layout {
    /// Left edge of the search box.
    pub fn search_x(&self) -> f32 {
        self.start_x + self.button + 2.0 + GAP
    }

    /// Tasks behind the "More" arrow, in task order.
    pub fn overflow(&self) -> Vec<usize> {
        self.tasks
            .iter()
            .enumerate()
            .filter_map(|(i, at)| at.is_none().then_some(i))
            .collect()
    }

    /// Where a task is, or where the arrow is for one behind it: what a
    /// window minimises into.
    pub fn task_at(&self, index: usize) -> Option<(f32, f32)> {
        self.tasks.get(index).copied().flatten().or(self.more)
    }
}

/// What the bar is asked to fit, apart from the tasks themselves.
struct Want {
    width: f32,
    count: usize,
    focused: Option<usize>,
    align: Align,
    labels: bool,
    search: bool,
    weather: bool,
    height: f32,
    button: f32,
    icon: f32,
    /// Room kept on the right for the join button, clock and tray.
    right: f32,
}

pub fn layout(data: &Data, width: f32, tasks: &[Task]) -> Layout {
    let s = &data.settings.taskbar;
    let (height, button, icon) = s.size.metrics();
    let right = DESKTOP_SLIVER
        + button
        + GAP
        + if data.settings.top_bar.show {
            0.0
        } else {
            CLOCK + data.tray.width(&data.settings)
        };
    plan(Want {
        width,
        count: tasks.len(),
        focused: tasks.iter().position(|t| t.focused()),
        align: s.align,
        labels: s.labels,
        search: s.search_box,
        weather: s.weather,
        height: height as f32,
        button,
        icon,
        right,
    })
}

/// Fit the bar into `width`. When the tasks do not fit, in this order: the
/// search box becomes a round button and names beside the icons go away,
/// the weather goes, and what still does not fit goes behind a "More"
/// arrow. The program in front is always in the bar.
fn plan(w: Want) -> Layout {
    let start_w = w.button + 2.0;
    // One try: how wide the group from Start to the last item is, and
    // whether it fits between the weather and the right-hand buttons.
    let group = |search_w: f32, item_w: f32, items: usize| {
        let search = if search_w > 0.0 { search_w + GAP } else { 0.0 };
        if items == 0 {
            start_w + search_w + if search_w > 0.0 { GAP } else { 0.0 }
        } else {
            start_w + search + items as f32 * (item_w + GAP) - GAP
        }
    };
    let room = |weather: bool| {
        let left = match (w.align, weather) {
            (Align::Center, true) => WEATHER + 12.0,
            _ => 8.0,
        };
        let right = w.width - w.right - GAP;
        let right = match (w.align, weather) {
            (Align::Left, true) => right.min(w.width - w.right - WEATHER - 16.0),
            _ => right,
        };
        (left, right)
    };
    let fits = |search_w: f32, item_w: f32, items: usize, weather: bool| {
        let (left, right) = room(weather);
        left + group(search_w, item_w, items) <= right
    };
    let labelled = if w.labels { LABELLED } else { w.button };
    let search = if w.search { SEARCH } else { 0.0 };
    let (search_w, labels, weather) =
        if fits(search, labelled, w.count, w.weather) {
            (search, w.labels, w.weather)
        } else if fits(
            if w.search { w.button } else { 0.0 },
            w.button,
            w.count,
            w.weather,
        ) {
            (if w.search { w.button } else { 0.0 }, false, w.weather)
        } else {
            (if w.search { w.button } else { 0.0 }, false, false)
        };
    let task_w = if labels { LABELLED } else { w.button };
    // How many tasks fit, with the arrow kept when some are left over.
    let visible = if fits(search_w, task_w, w.count, weather) {
        w.count
    } else {
        let mut k = 0;
        while k < w.count && fits(search_w, w.button, k + 2, weather) {
            k += 1;
        }
        // The arrow itself must fit; on a screen too narrow for even that,
        // the search button goes too, so nothing overlaps.
        k
    };
    let (search_w, more_wanted) = if visible < w.count
        && !fits(search_w, w.button, visible + 1, weather)
    {
        (0.0, fits(0.0, w.button, visible + 1, weather))
    } else {
        (search_w, visible < w.count)
    };
    // The first tasks, with the one in front swapped in for the last.
    let mut shown: Vec<usize> = (0..visible).collect();
    if let Some(f) = w.focused
        && f >= visible
        && visible > 0
    {
        shown[visible - 1] = f;
        shown.sort_unstable();
    }
    let items = visible + usize::from(more_wanted);
    let total = group(search_w, task_w, items);
    let (left, right) = room(weather);
    let centred = total + if items > 0 { GAP } else { 0.0 };
    let start_x = match w.align {
        Align::Center => {
            ((w.width - centred) / 2.0).clamp(left, (right - total).max(left))
        }
        Align::Left => 8.0,
    }
    .clamp(0.0, (w.width - start_w).max(0.0));
    let mut x = start_x + start_w + GAP;
    if search_w > 0.0 {
        x += search_w + GAP;
    }
    let mut tasks = vec![None; w.count];
    for (slot, &i) in shown.iter().enumerate() {
        tasks[i] = Some((x + slot as f32 * (task_w + GAP), task_w));
    }
    let more = more_wanted.then(|| (x + visible as f32 * (w.button + GAP), w.button));
    let weather_x = weather.then(|| match w.align {
        Align::Center => 8.0,
        Align::Left => w.width - w.right - WEATHER - 8.0,
    });
    Layout {
        height: w.height,
        button: w.button,
        icon: w.icon,
        start_x,
        search_w,
        labels,
        weather_x,
        tasks,
        more,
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
    /// The item the keyboard is on: 0 is Start, then the tasks in the
    /// bar, then the "More" arrow when there is one.
    pub focus: Option<usize>,
}

pub fn view<'a>(data: &'a Data, output: &'a OutputInfo, state: State<'_>) -> Element<'a, Message> {
    let ui = data.ui;
    let ink = ui.rail_ink();
    let tasks = data.tasks();
    let l = layout(data, output.rect.w as f32, &tasks);
    // Keyboard stops after Start: the shown tasks in bar order.
    let mut shown: Vec<usize> = l
        .tasks
        .iter()
        .enumerate()
        .filter_map(|(i, at)| at.map(|_| i))
        .collect();
    shown.sort_by(|&a, &b| {
        l.tasks[a]
            .unwrap()
            .0
            .partial_cmp(&l.tasks[b].unwrap().0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let stop = |i: usize| shown.iter().position(|&t| t == i).map(|n| n + 1);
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
        let round = l.search_w <= l.button + 1.0;
        let content: Element<'a, Message> = if round && !open_here {
            glyph::line(glyph::SEARCH, 18.0, ink).into()
        } else if open_here {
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
        let (search_h, radius) = if round {
            (l.button, l.button / 2.0)
        } else {
            (36.0, 18.0)
        };
        let mut search = chip(ui, content, (l.search_w, search_h), radius, 0.14, false);
        if !round {
            search = search.align_x(Alignment::Start).padding([0, 14]);
        }
        layers.push(at(
            l.search_x(),
            (l.height - search_h) / 2.0,
            mouse_area(search)
                .on_release(open(Kind::Find))
                .interaction(iced::mouse::Interaction::Pointer),
        ));
    }

    for (i, (task, at_task)) in tasks.iter().zip(&l.tasks).enumerate() {
        let Some((x, w)) = *at_task else { continue };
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
        if l.labels {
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
            state.focus.is_some_and(|f| stop(i) == Some(f)),
        );
        if l.labels {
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

    if let Some((x, w)) = l.more {
        let behind = l.overflow();
        let ids: Vec<String> = behind.iter().map(|&i| tasks[i].id.clone()).collect();
        let any_open = behind.iter().any(|&i| !tasks[i].windows.is_empty());
        let more = chip(
            ui,
            glyph::line("M6 15l6-6 6 6", 20.0, ink),
            (w, l.button),
            10.0,
            if hovered("@more") { 0.12 } else { 0.0 },
            state.focus == Some(shown.len() + 1),
        );
        layers.push(at(
            x,
            top,
            mouse_area(more)
                .on_release(open(Kind::MoreTasks { x, ids: ids.clone() }))
                .on_right_release(open(Kind::MoreTasks { x, ids }))
                .on_enter(Message::Pointer(
                    output.name.clone(),
                    Pointer::Enter("@more".into()),
                ))
                .on_exit(Message::Pointer(
                    output.name.clone(),
                    Pointer::Exit("@more".into()),
                ))
                .interaction(iced::mouse::Interaction::Pointer),
        ));
        if any_open {
            layers.push(at(x + (w - 6.0) / 2.0, top + l.button - 3.0, dot(6.0, 3.0, ink.scale_alpha(0.7))));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn want(width: f32, count: usize) -> Want {
        Want {
            width,
            count,
            focused: None,
            align: Align::Center,
            labels: false,
            search: true,
            weather: true,
            height: 60.0,
            button: 46.0,
            icon: 34.0,
            // Join button only, as with a top bar.
            right: DESKTOP_SLIVER + 46.0 + GAP,
        }
    }

    fn boxes(l: &Layout) -> Vec<(f32, f32)> {
        let mut all = vec![(l.start_x, l.button + 2.0)];
        if l.search_w > 0.0 {
            all.push((l.search_x(), l.search_w));
        }
        all.extend(l.tasks.iter().flatten().copied());
        all.extend(l.more);
        if let Some(x) = l.weather_x {
            all.push((x, WEATHER));
        }
        all.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        all
    }

    #[test]
    fn nothing_overlaps_or_leaves_the_screen() {
        // 100 % to 200 % of a laptop screen, each bar size, both aligns,
        // with and without names, search, weather, clock and tray.
        for width in [768.0, 1024.0, 1280.0, 1536.0, 1920.0] {
            for button in [40.0, 46.0, 56.0] {
                for align in [Align::Center, Align::Left] {
                    for labels in [false, true] {
                        for clock in [false, true] {
                            for count in [0, 1, 5, 17, 30, 60] {
                                let mut w = want(width, count);
                                w.button = button;
                                w.align = align;
                                w.labels = labels;
                                w.right = DESKTOP_SLIVER
                                    + button
                                    + GAP
                                    + if clock { CLOCK + 120.0 } else { 0.0 };
                                w.focused = (count > 0).then_some(count - 1);
                                let l = plan(w);
                                let all = boxes(&l);
                                for pair in all.windows(2) {
                                    assert!(
                                        pair[0].0 + pair[0].1 <= pair[1].0 + 0.01,
                                        "{width} {button} {align:?} labels={labels} clock={clock} n={count}: {all:?}"
                                    );
                                }
                                for (x, bw) in &all {
                                    assert!(*x >= 0.0 && x + bw <= width, "{all:?} in {width}");
                                }
                                // The join button keeps its place.
                                let join = width
                                    - DESKTOP_SLIVER
                                    - button
                                    - 4.0
                                    - if clock { CLOCK + 120.0 } else { 0.0 };
                                assert!(
                                    all.iter().all(|(x, bw)| x + bw <= join + 0.01
                                        || *x >= width - DESKTOP_SLIVER),
                                    "under the join button: {all:?} join at {join}"
                                );
                                if count > 0 {
                                    assert!(
                                        l.tasks[count - 1].is_some(),
                                        "the program in front is in the bar"
                                    );
                                }
                                assert_eq!(l.more.is_some(), !l.overflow().is_empty());
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn room_to_spare_looks_as_before() {
        let l = plan(want(1920.0, 6));
        assert_eq!(l.search_w, SEARCH);
        assert!(l.weather_x.is_some());
        assert!(l.more.is_none());
        assert!(l.tasks.iter().all(Option::is_some));
        let mut w = want(1920.0, 6);
        w.labels = true;
        let l = plan(w);
        assert!(l.labels);
        assert!(l.tasks.iter().flatten().all(|&(_, bw)| bw == LABELLED));
    }

    #[test]
    fn it_gives_up_search_then_weather_then_tasks() {
        // At 125 % on a laptop the old bar broke at about 17 programs.
        let l = plan(want(1229.0, 17));
        assert!(l.more.is_none(), "17 fit once the search box gives way: {l:?}");
        assert!(l.search_w <= 46.0);
        assert!(l.weather_x.is_some());
        let l = plan(want(1024.0, 30));
        assert!(l.weather_x.is_none());
        assert!(l.more.is_some());
        assert!(!l.overflow().is_empty());
        // Behind the arrow, minimising goes to the arrow.
        let behind = l.overflow()[0];
        assert_eq!(l.task_at(behind), l.more);
    }
}
