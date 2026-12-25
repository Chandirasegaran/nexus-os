//! Everything around the text: the title line with tabs and window buttons,
//! menus, dialogs and preferences. The shared controls come from `nexus-ui`;
//! this is the only module that draws them.

use crate::{
    app::{App, CloseWhat, Msg, Overlay, STRIP, TabEvent, UiEvent, Win, kind_color},
    config::{
        Config, CursorShape, EraseKey, NewTabAt, OnExit, Profile, RendererChoice, ThemeChoice,
    },
    layout::{Node, PaneId, TabId},
    palette,
    paste::Warning,
    procs::Kind,
    shortcuts::{ACTIONS, Action},
    view::View,
};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Padding, mouse,
    widget::{Space, button, column, container, mouse_area, opaque, row, scrollable, stack, text},
    window,
};
use nexus_ui::{Kind as Button, Ui, glyph};

pub const SEARCH_ID: &str = "terminal-search";
pub const RENAME_ID: &str = "terminal-rename";
pub const SEARCH_BAR: f32 = 46.0;
pub const TAB_WIDTH: f32 = 180.0;
pub const PINNED_WIDTH: f32 = 46.0;
pub const TAB_GAP: f32 = 3.0;
pub const STRIP_LEFT: f32 = 8.0;
/// The menu's right edge, below its button, from the window's right edge.
const MENU_RIGHT: f32 = 107.0;
const MENU_WIDTH: f32 = 330.0;
/// New tab, a stretch to drag by, the menu and the three window buttons.
const STRIP_RIGHT: f32 = 34.0 * 2.0 + 40.0 + 34.0 * 3.0 + 16.0;
const SHIELD: &str = "M12 3l7 3v5c0 4.500-3 8-7 10-4-2-7-5.500-7-10V6z";
const BOX: &str = "M12 3l8 4.500v9L12 21l-8-4.500v-9zM4 7.500l8 4.500 8-4.500M12 12v9";
const GEAR: &str = "M10.21 5.54L10.44 2.93L13.56 2.93L13.79 5.54L15.3 6.17L17.31 4.49L19.51 6.69L17.83 8.7L18.46 10.21L21.07 10.44L21.07 13.56L18.46 13.79L17.83 15.3L19.51 17.31L17.31 19.51L15.3 17.83L13.79 18.46L13.56 21.07L10.44 21.07L10.21 18.46L8.7 17.83L6.69 19.51L4.49 17.31L6.17 15.3L5.54 13.79L2.93 13.56L2.93 10.44L5.54 10.21L6.17 8.7L4.49 6.69L6.69 4.49L8.7 6.17zM12 9a3 3 0 1 0 .01 0z";
const PLAY: &str = "M8 6l10 6-10 6z";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Text,
    Profiles,
    Shortcuts,
}

/// Width of each tab, in order.
pub fn tab_widths(win: &Win) -> Vec<f32> {
    let pinned = win.tabs.list.iter().filter(|t| t.pinned).count();
    let free = win.tabs.list.len() - pinned;
    let room = win.size.width - STRIP_LEFT - STRIP_RIGHT - pinned as f32 * (PINNED_WIDTH + TAB_GAP);
    let each = (room / free.max(1) as f32 - TAB_GAP).clamp(44.0, TAB_WIDTH);
    win.tabs
        .list
        .iter()
        .map(|t| if t.pinned { PINNED_WIDTH } else { each })
        .collect()
}

pub fn tab_title(app: &App, tab: TabId, window: window::Id) -> String {
    let Some(tab) = app
        .windows
        .get(&window)
        .and_then(|w| w.tabs.index_of(tab).map(|i| &w.tabs.list[i]))
    else {
        return "Terminal".into();
    };
    if let Some(name) = &tab.name {
        return name.clone();
    }
    let Some(p) = app.panes.get(&tab.focus) else {
        return "Terminal".into();
    };
    if let Some(t) = &p.title {
        return t.clone();
    }
    if let Some(c) = &p.container {
        return c.name.clone();
    }
    if !p.running.name.is_empty() {
        return p.running.name.clone();
    }
    match p.session.cwd() {
        Some(dir) if Some(dir.as_os_str()) == std::env::var_os("HOME").as_deref() => "~".into(),
        Some(dir) => dir.file_name().map_or_else(
            || "/".into(),
            |n| crate::filter::clean(&n.to_string_lossy()),
        ),
        None => "Terminal".into(),
    }
}

/// Where the panes of the tab in front are inside their window.
pub fn pane_areas(app: &App, window: window::Id) -> Vec<(PaneId, iced::Rectangle)> {
    fn walk(node: &Node, at: iced::Rectangle, out: &mut Vec<(PaneId, iced::Rectangle)>) {
        match node {
            Node::Leaf(p) => out.push((*p, at)),
            Node::Split {
                side_by_side,
                first,
                second,
            } => {
                let (mut a, mut b) = (at, at);
                if *side_by_side {
                    a.width = (at.width - 2.0) / 2.0;
                    b.width = a.width;
                    b.x += a.width + 2.0;
                } else {
                    a.height = (at.height - 2.0) / 2.0;
                    b.height = a.height;
                    b.y += a.height + 2.0;
                }
                walk(first, a, out);
                walk(second, b, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(win) = app.windows.get(&window)
        && let Some(tab) = win.tabs.current()
    {
        walk(&tab.root, body(win), &mut out);
    }
    out
}

fn body(win: &Win) -> iced::Rectangle {
    let top = STRIP + if win.search { SEARCH_BAR } else { 0.0 };
    iced::Rectangle::new(
        iced::Point::new(0.0, top),
        iced::Size::new(win.size.width, win.size.height - top),
    )
}

/// Where a pane's widget starts inside its window.
pub fn pane_origin(app: &App, window: window::Id, pane: PaneId) -> iced::Point {
    pane_areas(app, window)
        .into_iter()
        .find(|(p, _)| *p == pane)
        .map(|(_, at)| at.position())
        .or_else(|| app.windows.get(&window).map(|w| body(w).position()))
        .unwrap_or(iced::Point::ORIGIN)
}

fn plain<'a>(background: Color) -> impl Fn(&iced::Theme) -> container::Style + 'a {
    move |_| container::Style {
        background: Some(background.into()),
        ..container::Style::default()
    }
}

fn rounded<'a>(
    background: Color,
    radius: impl Into<iced::border::Radius>,
) -> impl Fn(&iced::Theme) -> container::Style + 'a {
    let radius = radius.into();
    move |_| container::Style {
        background: Some(background.into()),
        border: Border {
            radius,
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// A button that is only its content, with a veil on hover.
fn quiet<'a>(
    content: impl Into<Element<'a, Msg>>,
    ink: Color,
    message: Msg,
) -> iced::widget::Button<'a, Msg> {
    button(content)
        .padding(0)
        .on_press(message)
        .style(move |_, status| button::Style {
            background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                .then(|| Background::Color(Color { a: 0.14, ..ink })),
            text_color: ink,
            border: Border {
                radius: 8.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        })
}

fn icon_box<'a>(path: &'static str, size: f32, color: Color, message: Msg) -> Element<'a, Msg> {
    quiet(
        container(glyph::line(path, size, color)).center(Length::Fill),
        color,
        message,
    )
    .width(30)
    .height(30)
    .into()
}

/// An icon in the title line, level with the text of the tabs, which stand on
/// the line's lower edge.
fn strip_icon<'a>(path: &'static str, size: f32, color: Color, message: Msg) -> Element<'a, Msg> {
    container(icon_box(path, size, color, message))
        .height(STRIP)
        .padding(Padding {
            bottom: 2.0,
            ..Padding::ZERO
        })
        .align_y(Alignment::End)
        .into()
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

struct Colours {
    ui: Ui,
    term: Color,
    bar: Color,
    ink: Color,
}

fn colours(app: &App, win: &Win) -> Colours {
    let ui = app.ui();
    let pane = win.tabs.current().and_then(|t| app.panes.get(&t.focus));
    let profile = pane.map_or_else(
        || app.config.general.default_profile.clone(),
        |p| p.profile.clone(),
    );
    let c = palette::get(&app.config.profile(&profile).palette, app.dark());
    let term = crate::pane::color(c.bg, 1.0);
    let ink = crate::pane::color(c.fg, 1.0);
    // The title line is a step darker than the text area.
    let mut bar = mix(term, Color::BLACK, if app.dark() { 0.32 } else { 0.09 });
    // ...and changes colour for administrator, SSH and container sessions.
    if let Some(k) = pane.and_then(|p| kind_color(p.kind())) {
        bar = mix(bar, k, 0.55);
    }
    Colours { ui, term, bar, ink }
}

fn strip<'a>(app: &'a App, win: &'a Win, c: &Colours) -> Element<'a, Msg> {
    let id = win.id;
    let mut bar = row![Space::new().width(STRIP_LEFT - TAB_GAP)]
        .spacing(TAB_GAP)
        .align_y(Alignment::Center);
    for (i, (tab, width)) in win.tabs.list.iter().zip(tab_widths(win)).enumerate() {
        let pane = app.panes.get(&tab.focus);
        let kind = pane.map_or(Kind::Shell, |p| p.kind());
        let active = i == win.tabs.active;
        let icon = match kind {
            Kind::Root => Some(SHIELD),
            Kind::Ssh => Some(glyph::GLOBE),
            Kind::Container => Some(BOX),
            Kind::Command => Some(PLAY),
            Kind::Shell => tab.pinned.then_some(glyph::PIN),
        };
        let accent = app.ui().accent();
        let mut label = row![].spacing(7).align_y(Alignment::Center);
        if win.attention.contains(&tab.id) {
            label =
                label.push(container(Space::new().width(8).height(8)).style(rounded(accent, 4.0)));
        }
        if let Some(path) = icon {
            let color = kind_color(kind).map_or(c.ink, |k| mix(k, c.ink, 0.45));
            label = label.push(glyph::line(path, 14.0, color));
        } else if tab.pinned {
            label = label.push(glyph::line(glyph::PIN, 14.0, c.ink));
        }
        if !tab.pinned {
            let mut title = tab_title(app, tab.id, id);
            let fit = ((width - 74.0) / 7.0).max(2.0) as usize;
            if title.chars().count() > fit {
                title = title
                    .chars()
                    .take(fit.saturating_sub(1))
                    .chain(['…'])
                    .collect();
            }
            label = label.push(
                container(
                    text(title)
                        .size(13)
                        .color(c.ink)
                        .wrapping(text::Wrapping::None),
                )
                .width(Length::Fill)
                .clip(true),
            );
            label = label.push(
                quiet(
                    container(glyph::line(glyph::CLOSE, 14.0, c.ink)).center(Length::Fill),
                    c.ink,
                    Msg::Tab(id, TabEvent::Close(tab.id)),
                )
                .width(22)
                .height(22),
            );
        }
        let fill = if active {
            c.term
        } else {
            Color { a: 0.06, ..c.ink }
        };
        let body = container(label)
            .padding(Padding {
                left: 11.0,
                right: 6.0,
                ..Padding::ZERO
            })
            .width(width)
            .height(34)
            .center_y(34)
            .style(rounded(
                fill,
                iced::border::Radius {
                    top_left: 9.0,
                    top_right: 9.0,
                    bottom_left: 0.0,
                    bottom_right: 0.0,
                },
            ));
        let mut area = mouse_area(body)
            .on_press(Msg::Tab(id, TabEvent::Select(tab.id)))
            .on_right_press(Msg::Tab(id, TabEvent::Menu(tab.id)));
        if app.config.general.middle_click_closes {
            area = area.on_middle_press(Msg::Tab(id, TabEvent::Close(tab.id)));
        }
        bar = bar.push(container(area).height(STRIP).align_bottom(STRIP));
    }
    bar = bar.push(strip_icon(
        glyph::PLUS,
        17.0,
        c.ink,
        Msg::Tab(id, TabEvent::New),
    ));
    bar = bar.push(
        mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
            .on_press(Msg::Tab(id, TabEvent::Drag))
            .on_double_click(Msg::Tab(id, TabEvent::Maximize)),
    );
    bar = bar.push(strip_icon(GEAR, 17.0, c.ink, Msg::Do(id, Action::Menu)));
    for (path, event) in [
        (glyph::MINIMIZE, TabEvent::Minimize),
        (glyph::MAXIMIZE, TabEvent::Maximize),
        (glyph::CLOSE, TabEvent::CloseWindow),
    ] {
        bar = bar.push(strip_icon(path, 17.0, c.ink, Msg::Tab(id, event)));
    }
    bar = bar.push(Space::new().width(4));
    container(bar)
        .width(Length::Fill)
        .height(STRIP)
        .clip(true)
        .style(plain(c.bar))
        .into()
}

fn chip<'a>(ui: Ui, label: &'a str, on: bool, message: Msg) -> Element<'a, Msg> {
    ui.button(
        label,
        if on { Button::Solid } else { Button::Plain },
        Some(message),
        false,
    )
    .height(30)
    .into()
}

fn search_bar<'a>(app: &'a App, win: &'a Win, c: &Colours) -> Element<'a, Msg> {
    let id = win.id;
    let ui = c.ui;
    let search = win
        .tabs
        .current()
        .and_then(|t| app.panes.get(&t.focus))
        .map(|p| &p.search);
    let Some(s) = search else {
        return Space::new().into();
    };
    let found = match (&s.error, s.matches.len()) {
        (Some(e), _) => e.clone(),
        (None, 0) if s.query.text.is_empty() => String::new(),
        (None, 0) => "No matches".into(),
        (None, n) => format!("{} of {n}", n - s.current),
    };
    let field = ui
        .text_field("Find", &s.query.text)
        .id(SEARCH_ID)
        .on_input(move |t| Msg::Ui(id, UiEvent::Input(t)))
        .on_submit(Msg::Ui(id, UiEvent::Submit))
        .padding([5, 10])
        .width(260);
    let bar = row![
        field,
        text(found).size(13).color(ui.mute()).width(Length::Fill),
        chip(
            ui,
            "Aa",
            s.query.match_case,
            Msg::Ui(id, UiEvent::ToggleCase)
        ),
        chip(
            ui,
            "Word",
            s.query.whole_word,
            Msg::Ui(id, UiEvent::ToggleWord)
        ),
        chip(ui, ".*", s.query.regex, Msg::Ui(id, UiEvent::ToggleRegex)),
        chip(ui, "Older", false, Msg::Ui(id, UiEvent::FindPrevious)),
        chip(ui, "Newer", false, Msg::Ui(id, UiEvent::FindNext)),
        icon_box(glyph::CLOSE, 15.0, ui.ink(), Msg::Ui(id, UiEvent::Dismiss)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    container(bar)
        .padding([0, 10])
        .height(SEARCH_BAR)
        .center_y(SEARCH_BAR)
        .style(plain(ui.surface()))
        .into()
}

fn panes<'a>(app: &'a App, node: &'a Node, line: Color) -> Element<'a, Msg> {
    match node {
        Node::Leaf(pane) => match app.panes.get(pane) {
            Some(p) => {
                let pane = *pane;
                View {
                    frame: &p.frame,
                    on: Box::new(move |act| Msg::Pane(pane, act)),
                    on_commit: Box::new(move |t| Msg::Commit(pane, t)),
                }
                .into()
            }
            None => Space::new().into(),
        },
        Node::Split {
            side_by_side,
            first,
            second,
        } => {
            let (a, b) = (panes(app, first, line), panes(app, second, line));
            let inner: Element<'a, Msg> = if *side_by_side {
                row![a, b].spacing(2).into()
            } else {
                column![a, b].spacing(2).into()
            };
            // The gap between the halves shows as a line.
            container(inner)
                .style(plain(line))
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
    }
}

fn item<'a>(ui: Ui, label: impl Into<String>, keys: String, message: Msg) -> Element<'a, Msg> {
    let line = row![
        text(label.into())
            .size(14)
            .color(ui.ink())
            .width(Length::Fill),
        text(keys).size(12).color(ui.mute()),
    ]
    .spacing(16)
    .align_y(Alignment::Center);
    quiet(
        container(line).padding([0, 12]).center_y(30),
        ui.ink(),
        message,
    )
    .width(Length::Fill)
    .into()
}

fn card<'a>(ui: Ui, content: impl Into<Element<'a, Msg>>, width: f32) -> Element<'a, Msg> {
    let background = ui.surface();
    let border = ui.line();
    opaque(
        container(content)
            .padding(10)
            .width(width)
            .style(move |_| container::Style {
                background: Some(background.into()),
                // No shadow: the software renderer draws its blur as a box.
                border: Border {
                    radius: 14.0.into(),
                    width: 1.0,
                    color: border,
                },
                ..container::Style::default()
            }),
    )
}

/// `content` at a place; a click anywhere else closes it.
fn popup<'a>(win: &Win, x: f32, y: f32, content: Element<'a, Msg>) -> Element<'a, Msg> {
    let id = win.id;
    stack![
        mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
            .on_press(Msg::Ui(id, UiEvent::Dismiss))
            .on_right_press(Msg::Ui(id, UiEvent::Dismiss)),
        container(content).padding(Padding {
            left: x.max(4.0),
            top: y.max(4.0),
            ..Padding::ZERO
        }),
    ]
    .into()
}

fn dialog<'a>(app: &App, win: &Win, content: Element<'a, Msg>, width: f32) -> Element<'a, Msg> {
    let id = win.id;
    let veil = container(Space::new())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(plain(Color {
            a: 0.45,
            ..Color::BLACK
        }));
    stack![
        opaque(mouse_area(veil).on_press(Msg::Ui(id, UiEvent::Dismiss))),
        container(card(
            app.ui(),
            container(content).padding(8),
            width.min(win.size.width - 16.0)
        ))
        .center(Length::Fill),
    ]
    .into()
}

fn buttons<'a>(ui: Ui, id: window::Id, yes: &'a str) -> Element<'a, Msg> {
    row![
        Space::new().width(Length::Fill),
        ui.button(
            "Cancel",
            Button::Plain,
            Some(Msg::Ui(id, UiEvent::Dismiss)),
            false
        ),
        ui.button(
            yes,
            Button::Solid,
            Some(Msg::Ui(id, UiEvent::Confirm)),
            false
        ),
    ]
    .spacing(8)
    .into()
}

fn context<'a>(
    app: &'a App,
    win: &'a Win,
    pane: PaneId,
    link: &'a Option<String>,
) -> Element<'a, Msg> {
    let (ui, id) = (app.ui(), win.id);
    let keys = |a: Action| app.bindings.label(a);
    let act = |label: &'a str, a: Action| item(ui, label, keys(a), Msg::Ui(id, UiEvent::Act(a)));
    let mut list = column![].spacing(1);
    if let Some(url) = link {
        list = list
            .push(item(
                ui,
                "Open link",
                "Ctrl+click".into(),
                Msg::Ui(id, UiEvent::OpenLink(url.clone())),
            ))
            .push(item(
                ui,
                "Copy link",
                String::new(),
                Msg::Ui(id, UiEvent::CopyLink(url.clone())),
            ));
    }
    let read_only = app.panes.get(&pane).is_some_and(|p| p.read_only);
    for (label, a) in [
        ("Copy", Action::Copy),
        ("Paste", Action::Paste),
        ("Select all", Action::SelectAll),
        ("Select none", Action::SelectNone),
        ("Find…", Action::Search),
        ("Split side by side", Action::SplitRight),
        ("Split top and bottom", Action::SplitDown),
        (
            if read_only {
                "Allow typing"
            } else {
                "Read only"
            },
            Action::ReadOnly,
        ),
        ("Reset", Action::Reset),
        ("Reset and clear", Action::ResetClear),
        ("Tab details", Action::Details),
        ("Preferences", Action::Preferences),
    ] {
        list = list.push(act(label, a));
    }
    card(ui, list, 270.0)
}

fn tab_menu<'a>(app: &'a App, win: &'a Win, tab: TabId) -> Element<'a, Msg> {
    let (ui, id) = (app.ui(), win.id);
    let pinned = win
        .tabs
        .index_of(tab)
        .is_some_and(|i| win.tabs.list[i].pinned);
    let mut list = column![].spacing(1);
    for (label, a) in [
        ("New tab", Action::NewTab),
        ("Rename…", Action::Rename),
        (if pinned { "Unpin" } else { "Pin" }, Action::Pin),
        ("Move left", Action::MoveLeft),
        ("Move right", Action::MoveRight),
        ("Move to new window", Action::Detach),
        ("Reopen closed tab", Action::UndoClose),
        ("Tab details", Action::Details),
        ("Close", Action::CloseTab),
        ("Close others", Action::CloseOtherTabs),
    ] {
        list = list.push(item(
            ui,
            label,
            app.bindings.label(a),
            Msg::Ui(id, UiEvent::TabAct(tab, a)),
        ));
    }
    card(ui, list, 270.0)
}

fn swatch<'a>(ui: Ui, name: &'static str, dark: bool, on: bool, message: Msg) -> Element<'a, Msg> {
    let c = palette::get(name, dark);
    let color = |v| crate::pane::color(v, 1.0);
    let mut dots = row![].spacing(3);
    for &dot in &c.ansi[1..7] {
        dots =
            dots.push(container(Space::new().width(8).height(8)).style(rounded(color(dot), 4.0)));
    }
    let body = column![text(name).size(12).color(color(c.fg)), dots].spacing(4);
    let (bg, ring) = (color(c.bg), if on { ui.accent() } else { ui.line() });
    button(body)
        .padding([6, 9])
        .width(Length::Fill)
        .on_press(message)
        .style(move |_, _| button::Style {
            background: Some(bg.into()),
            border: Border {
                radius: 8.0.into(),
                width: if on { 3.0 } else { 1.0 },
                color: ring,
            },
            ..button::Style::default()
        })
        .into()
}

fn palettes<'a>(
    app: &'a App,
    win: &'a Win,
    per_row: usize,
    chosen: &str,
    pick: impl Fn(&'static str) -> Msg,
) -> Element<'a, Msg> {
    let ui = app.ui();
    let _ = win;
    let mut grid = column![].spacing(6);
    for chunk in palette::PALETTES.chunks(per_row) {
        let mut line = row![].spacing(6);
        for p in chunk {
            line = line.push(swatch(
                ui,
                p.name,
                app.dark(),
                p.name == chosen,
                pick(p.name),
            ));
        }
        for _ in chunk.len()..per_row {
            line = line.push(Space::new().width(Length::Fill));
        }
        grid = grid.push(line);
    }
    grid.into()
}

fn menu<'a>(app: &'a App, win: &'a Win) -> Element<'a, Msg> {
    let (ui, id) = (app.ui(), win.id);
    let keys = |a: Action| app.bindings.label(a);
    let act = |label: &'a str, a: Action| item(ui, label, keys(a), Msg::Ui(id, UiEvent::Act(a)));
    let mut list = column![
        act("New window", Action::NewWindow),
        act("All tabs", Action::Overview)
    ]
    .spacing(1);
    if app.config.profiles.len() > 1 {
        for p in &app.config.profiles {
            list = list.push(item(
                ui,
                format!("New tab: {}", p.name),
                String::new(),
                Msg::Ui(id, UiEvent::OpenProfile(p.name.clone())),
            ));
        }
    }
    list = list
        .push(act("Open in container…", Action::Containers))
        .push(act("Full screen", Action::Fullscreen));
    let size = app.font_px(win.zoom) * 72.0 / 96.0;
    list = list.push(
        container(
            row![
                text("Text size")
                    .size(14)
                    .color(ui.ink())
                    .width(Length::Fill),
                chip(ui, "−", false, Msg::Do(id, Action::ZoomOut)),
                text(format!("{size:.0} pt")).size(13).color(ui.ink()),
                chip(ui, "+", false, Msg::Do(id, Action::ZoomIn)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([4, 12]),
    );
    let theme = app.config.general.theme;
    let mut row_ = row![].spacing(6);
    for (label, t) in [
        ("System", ThemeChoice::System),
        ("Light", ThemeChoice::Light),
        ("Dark", ThemeChoice::Dark),
    ] {
        row_ = row_.push(chip(ui, label, theme == t, Msg::Ui(id, UiEvent::Theme(t))));
    }
    list = list.push(container(row_).padding([4, 12]));
    let profile = win
        .tabs
        .current()
        .and_then(|t| app.panes.get(&t.focus))
        .map_or_else(
            || app.config.general.default_profile.clone(),
            |p| p.profile.clone(),
        );
    let chosen = app.config.profile(&profile).palette.clone();
    list = list.push(
        container(palettes(app, win, 3, &chosen, move |n| {
            Msg::Ui(id, UiEvent::Palette(n.into()))
        }))
        .padding([4, 6]),
    );
    for (label, a) in [
        ("Find…", Action::Search),
        ("Preferences", Action::Preferences),
        ("Keyboard shortcuts", Action::Shortcuts),
    ] {
        list = list.push(act(label, a));
    }
    card(ui, list, 330.0)
}

fn overview<'a>(app: &'a App, win: &'a Win, at: usize) -> Element<'a, Msg> {
    let (ui, id) = (app.ui(), win.id);
    let mut grid = column![].spacing(12);
    let mut line = row![].spacing(12);
    for (i, tab) in win.tabs.list.iter().enumerate() {
        let lines = app
            .panes
            .get(&tab.focus)
            .map(|p| p.text())
            .unwrap_or_default();
        let end = lines
            .iter()
            .rposition(|l| !l.is_empty())
            .map_or(0, |i| i + 1);
        let preview = lines[end.saturating_sub(7)..end]
            .iter()
            .map(|l| l.chars().take(34).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        let body = column![
            text(tab_title(app, tab.id, win.id))
                .size(14)
                .color(ui.ink()),
            container(
                text(preview)
                    .size(10)
                    .font(nexus_ui::mono())
                    .color(ui.mute())
            )
            .height(100)
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(6);
        line = line.push(
            ui.tile_button(
                container(body).padding(10),
                Some(Msg::Ui(id, UiEvent::Pick(i))),
                false,
                i == at,
            )
            .width(230),
        );
        if i % 3 == 2 {
            grid = grid.push(std::mem::replace(&mut line, row![].spacing(12)));
        }
    }
    grid = grid.push(line);
    let body = column![ui.heading("All tabs"), scrollable(grid)].spacing(12);
    dialog(app, win, body.into(), 760.0)
}

fn setting<'a>(ui: Ui, label: &'a str, control: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    row![
        text(label).size(14).color(ui.ink()).width(Length::Fill),
        control.into()
    ]
    .spacing(12)
    .height(34)
    .align_y(Alignment::Center)
    .into()
}

fn prefs<'a>(app: &'a App, win: &'a Win, page: Page, capture: Option<Action>) -> Element<'a, Msg> {
    let (ui, id) = (app.ui(), win.id);
    let config = &app.config;
    let set = move |change: &dyn Fn(&mut Config)| {
        let mut c = config.clone();
        change(&mut c);
        Msg::Ui(id, UiEvent::Set(Box::new(c)))
    };
    let toggle = |label: &'a str, on: bool, change: fn(&mut Config)| {
        setting(ui, label, ui.toggle(on, Some(set(&change)), false))
    };
    let mut tabs = row![].spacing(6);
    for (label, p) in [
        ("General", Page::General),
        ("Text", Page::Text),
        ("Profiles", Page::Profiles),
        ("Shortcuts", Page::Shortcuts),
    ] {
        tabs = tabs.push(chip(ui, label, page == p, Msg::Ui(id, UiEvent::Page(p))));
    }
    let g = &config.general;
    let mut list = column![].spacing(4);
    match page {
        Page::General => {
            list = list
                .push(toggle(
                    "Restore tabs after a restart",
                    g.restore_session,
                    |c| c.general.restore_session ^= true,
                ))
                .push(toggle(
                    "Remember the window size",
                    g.restore_window_size,
                    |c| c.general.restore_window_size ^= true,
                ))
                .push(toggle(
                    "Ask before closing while something runs",
                    g.confirm_close,
                    |c| c.general.confirm_close ^= true,
                ))
                .push(toggle(
                    "Keep the computer from shutting down by accident",
                    g.inhibit_logout,
                    |c| c.general.inhibit_logout ^= true,
                ))
                .push(toggle(
                    "Open new tabs beside the current one",
                    g.new_tab == NewTabAt::After,
                    |c| {
                        c.general.new_tab = if c.general.new_tab == NewTabAt::End {
                            NewTabAt::After
                        } else {
                            NewTabAt::End
                        };
                    },
                ))
                .push(toggle(
                    "Middle click closes a tab",
                    g.middle_click_closes,
                    |c| c.general.middle_click_closes ^= true,
                ))
                .push(toggle("Show “Copied”", g.copy_toast, |c| {
                    c.general.copy_toast ^= true
                }))
                .push(toggle("Sound for the bell", g.audible_bell, |c| {
                    c.general.audible_bell ^= true
                }))
                .push(toggle("Flash for the bell", g.visual_bell, |c| {
                    c.general.visual_bell ^= true
                }))
                .push(toggle(
                    "Tell when a long command ends",
                    g.notify_after_seconds > 0,
                    |c| {
                        c.general.notify_after_seconds = if c.general.notify_after_seconds > 0 {
                            0
                        } else {
                            10
                        };
                    },
                ))
                .push(toggle(
                    "Let programs set the clipboard (never read it)",
                    g.osc52_write,
                    |c| c.general.osc52_write ^= true,
                ))
                .push(toggle(
                    "Ignore titles set by programs",
                    g.ignore_program_title,
                    |c| c.general.ignore_program_title ^= true,
                ))
                .push(cfg!(feature = "wgpu").then(|| {
                    setting(
                        ui,
                        "Drawing (restart to change)",
                        chip(
                            ui,
                            match g.renderer {
                                RendererChoice::Auto => "Automatic",
                                RendererChoice::Software => "Software",
                                RendererChoice::Gpu => "Graphics chip",
                            },
                            false,
                            set(&|c| {
                                c.general.renderer = match c.general.renderer {
                                    RendererChoice::Auto => RendererChoice::Software,
                                    RendererChoice::Software => RendererChoice::Gpu,
                                    RendererChoice::Gpu => RendererChoice::Auto,
                                }
                            }),
                        ),
                    )
                }));
        }
        Page::Text => {
            let stepper = |label: &'a str, value: String, down: Msg, up: Msg| {
                setting(
                    ui,
                    label,
                    row![
                        chip(ui, "−", false, down),
                        text(value).size(13).color(ui.ink()).width(56).center(),
                        chip(ui, "+", false, up)
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
            };
            list = list
                .push(setting(
                    ui,
                    "Font (empty for the built-in one)",
                    ui.text_field("Spline Sans Mono", &g.font)
                        .on_input(move |t| {
                            let mut c = config.clone();
                            c.general.font = t;
                            Msg::Ui(id, UiEvent::Set(Box::new(c)))
                        })
                        .width(220),
                ))
                .push(stepper(
                    "Size",
                    format!("{:.0} pt", g.font_size),
                    set(&|c| c.general.font_size -= 1.0),
                    set(&|c| c.general.font_size += 1.0),
                ))
                .push(stepper(
                    "Line height",
                    format!("{:.2}", g.line_height),
                    set(&|c| c.general.line_height -= 0.05),
                    set(&|c| c.general.line_height += 0.05),
                ))
                .push(stepper(
                    "Letter width",
                    format!("{:.2}", g.letter_width),
                    set(&|c| c.general.letter_width -= 0.05),
                    set(&|c| c.general.letter_width += 0.05),
                ))
                .push(toggle("Ligatures", g.ligatures, |c| {
                    c.general.ligatures ^= true
                }))
                .push(toggle(
                    "Bold text in bright colours",
                    g.bold_is_bright,
                    |c| c.general.bold_is_bright ^= true,
                ))
                .push(toggle("Let text blink", g.blink_text, |c| {
                    c.general.blink_text ^= true
                }))
                .push(setting(
                    ui,
                    "Cursor",
                    chip(
                        ui,
                        match g.cursor_shape {
                            CursorShape::Beam => "Line",
                            CursorShape::Block => "Block",
                            CursorShape::Underline => "Underline",
                        },
                        false,
                        set(&|c| {
                            c.general.cursor_shape = match c.general.cursor_shape {
                                CursorShape::Beam => CursorShape::Block,
                                CursorShape::Block => CursorShape::Underline,
                                CursorShape::Underline => CursorShape::Beam,
                            }
                        }),
                    ),
                ))
                .push(toggle("Cursor blinks", g.cursor_blink, |c| {
                    c.general.cursor_blink ^= true
                }))
                .push(toggle(
                    "Ctrl+scroll changes the text size",
                    g.zoom_with_scroll,
                    |c| c.general.zoom_with_scroll ^= true,
                ))
                .push(toggle("Space around the text", g.padding, |c| {
                    c.general.padding ^= true
                }))
                .push(setting(
                    ui,
                    "Also part of a word",
                    ui.text_field("", &g.word_chars)
                        .on_input(move |t| {
                            let mut c = config.clone();
                            c.general.word_chars = t;
                            Msg::Ui(id, UiEvent::Set(Box::new(c)))
                        })
                        .width(220),
                ));
        }
        Page::Profiles => {
            let current = win
                .tabs
                .current()
                .and_then(|t| app.panes.get(&t.focus))
                .map_or_else(
                    || config.general.default_profile.clone(),
                    |p| p.profile.clone(),
                );
            let current = config.profile(&current).name.clone();
            let index = config
                .profiles
                .iter()
                .position(|p| p.name == current)
                .unwrap_or(0);
            let p: &Profile = &config.profiles[index];
            let with = move |change: &dyn Fn(&mut Profile)| {
                let mut c = config.clone();
                change(&mut c.profiles[index]);
                Msg::Ui(id, UiEvent::Set(Box::new(c)))
            };
            let mut names = row![].spacing(6);
            for other in &config.profiles {
                names = names.push(chip(
                    ui,
                    &other.name,
                    other.name == current,
                    Msg::Ui(id, UiEvent::OpenProfile(other.name.clone())),
                ));
            }
            names = names.push(chip(
                ui,
                "New profile",
                false,
                set(&|c| {
                    let mut n = c.profiles.len() + 1;
                    while c.profiles.iter().any(|p| p.name == format!("Profile {n}")) {
                        n += 1;
                    }
                    c.profiles.push(Profile {
                        name: format!("Profile {n}"),
                        ..Profile::default()
                    });
                }),
            ));
            let flag = |label: &'a str, on: bool, change: fn(&mut Profile)| {
                setting(ui, label, ui.toggle(on, Some(with(&change)), false))
            };
            let cycle = |label: &'a str, value: &'static str, change: fn(&mut Profile)| {
                setting(ui, label, chip(ui, value, false, with(&change)))
            };
            let erase = |e: EraseKey| match e {
                EraseKey::Auto => "Automatic",
                EraseKey::Backspace => "Ctrl+H",
                EraseKey::Delete => "Delete (^?)",
                EraseKey::Sequence => "Escape sequence",
            };
            let next_erase = |e: EraseKey| match e {
                EraseKey::Auto => EraseKey::Backspace,
                EraseKey::Backspace => EraseKey::Delete,
                EraseKey::Delete => EraseKey::Sequence,
                EraseKey::Sequence => EraseKey::Auto,
            };
            let lines = match p.scrollback {
                n if n < 0 => "No limit".to_string(),
                n => format!("{n} lines"),
            };
            list = list
                .push(names)
                .push(setting(
                    ui,
                    "Name",
                    ui.text_field("Name", &p.name)
                        .on_input(move |t| {
                            let mut c = config.clone();
                            let t = crate::filter::clean(&t);
                            if !t.is_empty() && c.profiles.iter().all(|p| p.name != t) {
                                if c.general.default_profile == c.profiles[index].name {
                                    c.general.default_profile = t.clone();
                                }
                                c.profiles[index].name = t;
                            }
                            Msg::Ui(id, UiEvent::Set(Box::new(c)))
                        })
                        .width(220),
                ))
                .push(palettes(app, win, 4, &p.palette, move |n| {
                    with(&|p: &mut Profile| p.palette = n.into())
                }))
                .push(setting(
                    ui,
                    "Opacity",
                    row![
                        chip(ui, "−", false, with(&|p| p.opacity -= 0.05)),
                        text(format!("{:.0}%", p.opacity * 100.0))
                            .size(13)
                            .color(ui.ink())
                            .width(56)
                            .center(),
                        chip(ui, "+", false, with(&|p| p.opacity += 0.05)),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ))
                .push(setting(
                    ui,
                    "Own command (empty for the shell)",
                    ui.text_field("", &p.command.join(" "))
                        .on_input(move |t| {
                            let mut c = config.clone();
                            // Split on spaces; no shell reads it.
                            c.profiles[index].command = if t.is_empty() {
                                Vec::new()
                            } else {
                                t.split(' ').map(String::from).collect()
                            };
                            Msg::Ui(id, UiEvent::Set(Box::new(c)))
                        })
                        .width(220),
                ))
                .push(flag("Login shell", p.login_shell, |p| {
                    p.login_shell ^= true
                }))
                .push(setting(
                    ui,
                    "Scrollback",
                    row![
                        chip(
                            ui,
                            "−",
                            false,
                            with(&|p| p.scrollback = if p.scrollback < 0 {
                                100_000
                            } else {
                                p.scrollback / 10
                            })
                        ),
                        text(lines).size(13).color(ui.ink()).width(110).center(),
                        chip(
                            ui,
                            "+",
                            false,
                            with(&|p| p.scrollback = match p.scrollback {
                                0 => 100,
                                n if !(0..100_000).contains(&n) => -1,
                                n => n * 10,
                            })
                        ),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ));
            if p.scrollback < 0 {
                list = list.push(
                    text("No limit uses more and more memory; it is held at a million lines.")
                        .size(12)
                        .color(Color::from_rgb8(0xD0, 0x6A, 0x3A)),
                );
            }
            list = list
                .push(flag(
                    "Scroll down when there is output",
                    p.scroll_on_output,
                    |p| p.scroll_on_output ^= true,
                ))
                .push(flag(
                    "Scroll down when typing",
                    p.scroll_on_keystroke,
                    |p| p.scroll_on_keystroke ^= true,
                ))
                .push(cycle(
                    "When the program ends",
                    match p.on_exit {
                        OnExit::Close => "Close",
                        OnExit::Restart => "Start again",
                        OnExit::Hold => "Keep open",
                    },
                    |p| {
                        p.on_exit = match p.on_exit {
                            OnExit::Close => OnExit::Restart,
                            OnExit::Restart => OnExit::Hold,
                            OnExit::Hold => OnExit::Close,
                        }
                    },
                ))
                .push(flag(
                    "New tabs keep the folder",
                    p.preserve_directory,
                    |p| p.preserve_directory ^= true,
                ))
                .push(setting(
                    ui,
                    "Backspace sends",
                    chip(
                        ui,
                        erase(p.backspace),
                        false,
                        with(&move |p| p.backspace = next_erase(p.backspace)),
                    ),
                ))
                .push(setting(
                    ui,
                    "Delete sends",
                    chip(
                        ui,
                        erase(p.delete),
                        false,
                        with(&move |p| p.delete = next_erase(p.delete)),
                    ),
                ));
            // Custom links: one line each, plus one empty line to add to.
            list = list.push(
                text("Own links: pattern, and the address ($1 is the first group)")
                    .size(12)
                    .color(ui.mute()),
            );
            for i in 0..=p.links.len() {
                let link = p.links.get(i).cloned().unwrap_or(crate::links::Custom {
                    pattern: String::new(),
                    url: String::new(),
                });
                let edit = move |pattern: bool, value: String| {
                    let mut c = config.clone();
                    let links = &mut c.profiles[index].links;
                    if i == links.len() {
                        links.push(crate::links::Custom {
                            pattern: String::new(),
                            url: String::new(),
                        });
                    }
                    if pattern {
                        links[i].pattern = value;
                    } else {
                        links[i].url = value;
                    }
                    links.retain(|l| !l.pattern.is_empty() || !l.url.is_empty());
                    Msg::Ui(id, UiEvent::Set(Box::new(c)))
                };
                list = list.push(
                    row![
                        ui.text_field("BUG-(\\d+)", &link.pattern)
                            .on_input(move |t| edit(true, t))
                            .width(Length::FillPortion(2)),
                        ui.text_field("https://…/$1", &link.url)
                            .on_input(move |t| edit(false, t))
                            .width(Length::FillPortion(3)),
                    ]
                    .spacing(6),
                );
            }
            if config.profiles.len() > 1 {
                list = list.push(
                    row![
                        chip(
                            ui,
                            "Use for new tabs",
                            config.general.default_profile == current,
                            set(&{
                                let current = current.clone();
                                move |c: &mut Config| c.general.default_profile = current.clone()
                            })
                        ),
                        chip(
                            ui,
                            "Delete profile",
                            false,
                            set(&move |c| {
                                c.profiles.remove(index);
                            })
                        ),
                    ]
                    .spacing(6),
                );
            }
        }
        Page::Shortcuts => {
            list = list.push(
                text("Choose one, then press the new keys. Backspace turns it off.")
                    .size(12)
                    .color(ui.mute()),
            );
            for &(action, _, title, _) in ACTIONS {
                let keys = if capture == Some(action) {
                    "Press keys…".to_string()
                } else {
                    Some(app.bindings.label(action))
                        .filter(|l| !l.is_empty())
                        .unwrap_or_else(|| "Off".into())
                };
                list = list.push(setting(
                    ui,
                    title,
                    ui.button(
                        keys,
                        if capture == Some(action) {
                            Button::Solid
                        } else {
                            Button::Plain
                        },
                        Some(Msg::Ui(id, UiEvent::Capture(Some(action)))),
                        false,
                    )
                    .height(28),
                ));
            }
        }
    }
    let height = (win.size.height - 170.0).max(120.0);
    let mut body = column![
        row![
            ui.heading("Preferences"),
            Space::new().width(Length::Fill),
            icon_box(glyph::CLOSE, 16.0, ui.ink(), Msg::Ui(id, UiEvent::Dismiss))
        ],
        tabs,
        container(ui.scroll(container(list).padding(Padding {
            right: 14.0,
            ..Padding::ZERO
        })))
        .max_height(height),
    ]
    .spacing(10);
    if let Some(e) = &app.config_error {
        body = body.push(
            text(format!("terminal.toml: {e}"))
                .size(12)
                .color(Color::from_rgb8(0xD0, 0x40, 0x30)),
        );
    }
    dialog(app, win, body.into(), 600.0)
}

fn overlay<'a>(app: &'a App, win: &'a Win, o: &'a Overlay) -> Element<'a, Msg> {
    let (ui, id) = (app.ui(), win.id);
    match o {
        Overlay::Menu => popup(
            win,
            win.size.width - MENU_RIGHT - MENU_WIDTH,
            STRIP + 2.0,
            menu(app, win),
        ),
        Overlay::Context { at, pane, link } => {
            let x = at.x.min(win.size.width - 280.0);
            let y = at.y.min(win.size.height - 430.0);
            popup(win, x, y, context(app, win, *pane, link))
        }
        Overlay::TabMenu(tab) => {
            let i = win.tabs.index_of(*tab).unwrap_or(0);
            let x: f32 = STRIP_LEFT
                + tab_widths(win)
                    .iter()
                    .take(i)
                    .map(|w| w + TAB_GAP)
                    .sum::<f32>();
            popup(
                win,
                x.min(win.size.width - 280.0),
                STRIP + 2.0,
                tab_menu(app, win, *tab),
            )
        }
        Overlay::Rename(_, name) => {
            let body = column![
                ui.heading("Rename tab"),
                ui.text_field("Name (empty for automatic)", name)
                    .id(RENAME_ID)
                    .on_input(move |t| Msg::Ui(id, UiEvent::Input(t)))
                    .on_submit(Msg::Ui(id, UiEvent::Submit)),
                row![
                    Space::new().width(Length::Fill),
                    ui.button(
                        "Cancel",
                        Button::Plain,
                        Some(Msg::Ui(id, UiEvent::Dismiss)),
                        false
                    ),
                    ui.button(
                        "Rename",
                        Button::Solid,
                        Some(Msg::Ui(id, UiEvent::Submit)),
                        false
                    ),
                ]
                .spacing(8),
            ]
            .spacing(12);
            dialog(app, win, body.into(), 380.0)
        }
        Overlay::Confirm { what, names } => {
            let (title, yes) = match what {
                CloseWhat::Pane(_) => ("Close this pane?", "Close"),
                CloseWhat::Tab(_) => ("Close this tab?", "Close"),
                CloseWhat::Others(_) => ("Close the other tabs?", "Close"),
                CloseWhat::Window => ("Close this window?", "Close"),
            };
            let body = column![
                ui.heading(title),
                text(format!("Still running: {}", names.join(", ")))
                    .size(14)
                    .color(ui.ink()),
                buttons(ui, id, yes),
            ]
            .spacing(14);
            dialog(app, win, body.into(), 400.0)
        }
        Overlay::Paste {
            text: pasted,
            warning,
            ..
        } => {
            let why = match warning {
                Warning::MultiLine => {
                    "The text has several lines. Each may run as soon as it is pasted."
                }
                Warning::Sudo => {
                    "The text asks for administrator rights. Paste it only if you trust where it came from."
                }
            };
            let shown: String = crate::paste::sanitize(pasted)
                .lines()
                .take(8)
                .map(|l| l.chars().take(70).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            let body = column![
                ui.heading("Paste this?"),
                text(why).size(14).color(ui.ink()),
                container(text(shown).size(12).font(nexus_ui::mono()).color(ui.ink()))
                    .padding(10)
                    .width(Length::Fill)
                    .style(rounded(ui.panel_fill(), 8.0)),
                buttons(ui, id, "Paste"),
            ]
            .spacing(12);
            dialog(app, win, body.into(), 520.0)
        }
        Overlay::Overview(at) => overview(app, win, *at),
        Overlay::Prefs { page, capture } => prefs(app, win, *page, *capture),
        Overlay::Shortcuts => {
            let mut list = column![].spacing(4);
            for &(a, _, title, _) in ACTIONS {
                let keys = app.bindings.label(a);
                if !keys.is_empty() {
                    list = list.push(setting(ui, title, text(keys).size(13).color(ui.mute())));
                }
            }
            let height = (win.size.height - 130.0).max(120.0);
            let body = column![
                ui.heading("Keyboard shortcuts"),
                container(ui.scroll(container(list).padding(Padding {
                    right: 14.0,
                    ..Padding::ZERO
                })))
                .max_height(height),
            ]
            .spacing(10);
            dialog(app, win, body.into(), 460.0)
        }
        Overlay::Details(rows) => {
            let mut list = column![ui.heading("Tab details")].spacing(6);
            for (k, v) in rows {
                list = list.push(
                    row![
                        text(k).size(13).color(ui.mute()).width(120),
                        text(v).size(13).color(ui.ink()).width(Length::Fill),
                    ]
                    .spacing(8),
                );
            }
            dialog(app, win, list.into(), 440.0)
        }
        Overlay::Containers(found) => {
            let mut list = column![ui.heading("Open in container")].spacing(4);
            match found {
                None => list = list.push(text("Looking…").color(ui.mute())),
                Some(all) if all.is_empty() => {
                    list = list.push(
                        text("No running Docker, Podman or Distrobox containers.")
                            .size(14)
                            .color(ui.mute()),
                    );
                }
                Some(all) => {
                    for c in all {
                        list = list.push(item(
                            ui,
                            c.name.clone(),
                            c.engine.program().into(),
                            Msg::Ui(id, UiEvent::OpenContainer(c.clone())),
                        ));
                    }
                }
            }
            dialog(app, win, list.into(), 420.0)
        }
    }
}

/// Thin handles round the window, since it has no frame of its own.
fn edges<'a>(id: window::Id) -> Element<'a, Msg> {
    use window::Direction::*;
    let handle = |w: Length, h: Length, d, cursor| {
        mouse_area(Space::new().width(w).height(h))
            .interaction(cursor)
            .on_press(Msg::Tab(id, TabEvent::Resize(d)))
    };
    let side = |d| {
        handle(
            4.into(),
            Length::Fill,
            d,
            mouse::Interaction::ResizingHorizontally,
        )
    };
    let bottom = row![
        handle(
            14.into(),
            5.into(),
            SouthWest,
            mouse::Interaction::ResizingDiagonallyUp
        ),
        handle(
            Length::Fill,
            5.into(),
            South,
            mouse::Interaction::ResizingVertically
        ),
        handle(
            14.into(),
            5.into(),
            SouthEast,
            mouse::Interaction::ResizingDiagonallyDown
        ),
    ];
    column![
        handle(
            Length::Fill,
            3.into(),
            North,
            mouse::Interaction::ResizingVertically
        ),
        row![side(West), Space::new().width(Length::Fill), side(East)].height(Length::Fill),
        bottom,
    ]
    .into()
}

pub fn view(app: &App, window: window::Id) -> Element<'_, Msg> {
    let Some(win) = app.windows.get(&window) else {
        return Space::new().into();
    };
    let c = colours(app, win);
    let mut page = column![];
    if !win.fullscreen {
        page = page.push(strip(app, win, &c));
    }
    if win.search {
        page = page.push(search_bar(app, win, &c));
    }
    if let Some(tab) = win.tabs.current() {
        page = page.push(panes(app, &tab.root, c.ui.line()));
    }
    let mut layers = stack![page.width(Length::Fill).height(Length::Fill)];
    if !win.fullscreen {
        layers = layers.push(edges(window));
    }
    if let Some((words, _)) = &win.toast {
        let ui = c.ui;
        layers = layers.push(
            container(
                container(text(words).size(13).color(ui.ink()))
                    .padding([8, 14])
                    .style(rounded(ui.surface(), 16.0)),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::End)
            .padding(18),
        );
    }
    // Where a link really goes, whatever its text says.
    let hovered = win.tabs.current().and_then(|t| {
        t.root
            .leaves()
            .iter()
            .find_map(|id| app.panes.get(id)?.hover.as_ref())
    });
    if let Some((_, _, url)) = hovered {
        let ui = c.ui;
        layers = layers.push(
            container(
                container(text(crate::links::shown(url)).size(12).color(ui.ink()))
                    .padding([4, 10])
                    .style(rounded(ui.surface(), 8.0)),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Start)
            .align_y(Alignment::End)
            .padding(8),
        );
    }
    if let Some(o) = &win.overlay {
        layers = layers.push(overlay(app, win, o));
    }
    layers.into()
}
