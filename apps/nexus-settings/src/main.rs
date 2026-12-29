//! NexusOS Settings. A side bar of categories; a category is a page of large
//! rows that open pages of settings. Every control changes the real setting at
//! once.
#![forbid(unsafe_code)]

// The same few lines that Archive asks the portal with.
mod arrange;
#[path = "../../nexus-archive/src/chooser.rs"]
mod chooser;
mod header;
mod overview;
mod pages;
mod rows;
mod sheet;

use header::Head;
use iced::{
    Alignment, Element, Length, Padding, Size, Task,
    keyboard::{Key, Modifiers, key::Named},
    widget::{Id, Space, column, container, image, operation, row, scrollable, text, text_input},
};
use nexus_app::{App, BAR, Cx, Info, Item, KeyPress};
use nexus_config::pages::{CATEGORIES, ENTRIES, PAGES, Page, find, page_name};
use nexus_motion::Spec;
use nexus_ui::{
    Ui,
    anim_icon::{self, Motion},
    bold,
    motion::Appear,
};
use overview::icon;
use pages::{Fx, Msg, State};
use rows::{Control, Group, Row, Value};
use std::{
    collections::HashMap,
    process::ExitCode,
    time::{Duration, Instant},
};

const SEARCH: &str = "settings-search";
const BODY: &str = "settings-body";
const APP_ID: &str = "org.nexusos.Settings";
/// A page arrives: up a little and into view.
const ARRIVE: Spec = Spec {
    duration: Duration::from_millis(150),
    scale: 1.0,
    rise: 8.0,
    fade: true,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    None,
    Side(usize),
    /// A place among the rows the keyboard can use.
    Row(usize),
}

struct Settings {
    state: State,
    /// The category or page on screen.
    at: &'static str,
    query: String,
    groups: Vec<Group>,
    focus: Focus,
    /// Which button of a row with several.
    sub: usize,
    scroll: f32,
    size: Size,
    sheet: Option<sheet::Sheet>,
    /// Chosen when the home page opens.
    most: Vec<&'static Page>,
    /// This computer: name, model, system.
    computer: [String; 3],
    reduce: bool,
    /// The pictures of the page, of the side bar, and of rows that changed.
    motion: Motion,
    side_motion: Motion,
    changed: HashMap<String, Motion>,
    values: HashMap<String, String>,
    arrive: Option<Appear>,
}

/// The page a row is on, or the page or category asked for.
fn locate(page: Option<&str>, row: Option<&str>) -> Option<&'static str> {
    let page = page.and_then(find);
    let entry = row.and_then(|r| ENTRIES.iter().find(|e| e.row == r));
    if let Some(e) = entry {
        return find(e.page).map(|p| p.id);
    }
    // Rows the services name.
    let by_name = row.and_then(|r| match r.split_once(':')?.0 {
        "printer" => Some("printers"),
        "net" => Some("wifi"),
        "vpn" => Some("vpn"),
        "bt" => Some("bluetooth"),
        "layout" => Some("keyboard"),
        "ethernet" => Some("ethernet"),
        _ => None,
    });
    by_name.or_else(|| page.map(|p| p.id))
}

/// What the command line asks for: `--page display --row scale`.
fn asked(args: &[String]) -> (Option<&'static str>, Option<String>) {
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    // A bare word is a page too.
    let page = value("--page").or_else(|| args.first().filter(|a| !a.starts_with('-')).cloned());
    let row = value("--row");
    (locate(page.as_deref(), row.as_deref()), row)
}

/// For the search's list of what was used last, and "Used most".
fn used(page: &str) {
    if PAGES.iter().any(|p| p.id == page) {
        nexus_config::used::record(nexus_config::used::Kind::Page, page);
    }
}

impl Settings {
    fn narrow(&self) -> bool {
        self.size.width < 700.0
    }

    /// Side bar width.
    fn side(&self) -> f32 {
        if self.narrow() { 60.0 } else { 236.0 }
    }

    /// Width of the column of rows.
    fn width(&self) -> f32 {
        (self.size.width - self.side() - 48.0).clamp(240.0, 760.0)
    }

    fn view_height(&self) -> f32 {
        (self.size.height - BAR).max(100.0)
    }

    fn head(&self) -> Head {
        if self.query.trim().is_empty() {
            Head::of(self.at, &self.state)
        } else {
            Head::None
        }
    }

    fn places(&self) -> Vec<rows::Place> {
        rows::offsets(&self.groups, self.width(), self.head().height())
    }

    fn category(&self) -> usize {
        overview::category_at(self.at)
    }

    fn is_category(&self) -> bool {
        CATEGORIES.iter().any(|c| c.id == self.at)
    }

    /// The rows of what is shown: the page, or what the search found.
    fn build(&self) -> Vec<Group> {
        if self.query.trim().is_empty() {
            return match self.at {
                "home" => overview::home(&self.state, &self.most),
                // A category that is a page itself.
                "update" | "wellbeing" | "backup" => pages::groups(&self.state, self.at),
                at if self.is_category() => overview::category(&self.state, at),
                at => pages::groups(&self.state, at),
            };
        }
        let found: Vec<Row> = nexus_config::pages::search(&self.query)
            .into_iter()
            .filter(|e| self.state.has(e.page, e.row))
            .take(20)
            .map(|e| {
                Row::new(
                    format!("go:{}:{}", e.page, e.row),
                    e.name,
                    Control::Open(page_name(e.page).unwrap_or_default().to_owned()),
                )
                .icon(icon(e.page))
            })
            .collect();
        let title = if found.is_empty() {
            String::new()
        } else {
            "Found".into()
        };
        vec![rows::group(title, found)]
    }

    fn rows(&self) -> impl Iterator<Item = &Row> {
        self.groups.iter().flat_map(|g| g.rows.iter())
    }

    fn row(&self, id: &str) -> Option<&Row> {
        self.rows().find(|r| r.id == id)
    }

    fn focusable(&self) -> Vec<&Row> {
        self.rows().filter(|r| r.focusable()).collect()
    }

    /// Build the rows again after anything changed; the keyboard stays on the
    /// same row, and a picture whose value changed moves.
    fn refresh(&mut self) {
        let held = match self.focus {
            Focus::Row(i) => self.focusable().get(i).map(|r| r.id.clone()),
            _ => None,
        };
        self.groups = self.build();
        let now = Instant::now();
        let seen: Vec<(String, String)> = self
            .rows()
            .filter(|r| r.icon.is_some())
            .map(|r| (r.id.clone(), r.shown()))
            .collect();
        for (id, value) in seen {
            if self.values.get(&id).is_some_and(|old| *old != value) {
                let mut m = Motion::new(self.reduce);
                m.play(now);
                if m.moving() {
                    self.changed.insert(id.clone(), m);
                }
            }
            self.values.insert(id, value);
        }
        if let Some(id) = held {
            let rows = self.focusable();
            self.focus = match rows.iter().position(|r| r.id == id) {
                Some(i) => Focus::Row(i),
                None => match self.focus {
                    Focus::Row(i) if !rows.is_empty() => Focus::Row(i.min(rows.len() - 1)),
                    _ => Focus::None,
                },
            };
        }
    }

    /// Scroll so that the row is in view.
    fn reveal(&mut self, id: &str, middle: bool) -> Task<Msg> {
        let places = self.places();
        let Some(at) = self.rows().position(|r| r.id == id) else {
            return Task::none();
        };
        let (top, height) = (places[at].y, places[at].h);
        let view = self.view_height();
        let mut to = self.scroll;
        if middle {
            to = top - (view - height) / 3.0;
        } else if top < self.scroll + 8.0 {
            to = top - 40.0;
        } else if top + height > self.scroll + view - 8.0 {
            to = top + height - view + 16.0;
        }
        let total = places.last().map_or(0.0, |l| l.y + l.h + 32.0);
        let to = to.clamp(0.0, (total - view).max(0.0));
        self.scroll = to;
        operation::scroll_to(
            Id::new(BODY),
            scrollable::AbsoluteOffset {
                x: Some(0.0),
                y: Some(to),
            },
        )
    }

    /// The pictures start over and the page arrives.
    fn play(&mut self) {
        let now = Instant::now();
        self.changed.clear();
        self.values.clear();
        self.motion.play(now);
        self.arrive = self
            .motion
            .moving()
            .then(|| Appear::new(ARRIVE, nexus_ui::motion::policy(self.reduce)));
    }

    fn show(&mut self, at: &'static str, fx: &mut Fx) {
        let old = self.at;
        let category = self.category();
        self.at = at;
        self.query.clear();
        if old != at {
            pages::leave(&mut self.state, old);
            if at == "home" {
                self.most = overview::most(&self.state);
            }
        }
        pages::enter(&mut self.state, at, fx);
        self.scroll = 0.0;
        fx.task(operation::scroll_to(
            Id::new(BODY),
            scrollable::AbsoluteOffset {
                x: Some(0.0),
                y: Some(0.0),
            },
        ));
        if let Focus::Row(_) = self.focus {
            self.focus = Focus::Side(self.category());
        }
        self.groups = self.build();
        if old != at {
            self.play();
            if category != self.category() {
                self.side_motion.play(Instant::now());
            }
            self.refresh();
        }
    }

    /// Show a page with the keyboard on one of its rows.
    fn jump(&mut self, at: &'static str, id: Option<&str>, fx: &mut Fx) {
        self.show(at, fx);
        used(at);
        let Some(id) = id else { return };
        // A search left on the shortcuts page may hide the row asked for.
        if !self.state.filter.is_empty() && !self.rows().any(|r| r.id == id) {
            pages::shortcuts::show_all(&mut self.state);
            self.groups = self.build();
        }
        if let Some(i) = self.focusable().iter().position(|r| r.id == id) {
            self.focus = Focus::Row(i);
        }
        let id = id.to_owned();
        let task = self.reveal(&id, true);
        fx.task(task);
        // Rows of services come a moment later.
        fx.wanted = Some(id);
    }

    /// Open a page from a row or tile; the keyboard goes along.
    fn open(&mut self, at: &'static str, fx: &mut Fx) {
        let keys = matches!(self.focus, Focus::Row(_));
        self.focus = Focus::None;
        self.show(at, fx);
        used(at);
        if keys && !self.focusable().is_empty() {
            self.focus = Focus::Row(0);
        } else if keys {
            self.focus = Focus::Side(self.category());
        }
    }

    /// One level up: search, page, category, home.
    fn back(&mut self, fx: &mut Fx) {
        if !self.query.is_empty() {
            self.query.clear();
            self.groups = self.build();
            self.focus = Focus::Side(self.category());
            return;
        }
        let from = self.at;
        if !self.is_category() {
            let up = CATEGORIES[self.category()].id;
            let keys = !matches!(self.focus, Focus::None);
            self.focus = Focus::None;
            self.show(up, fx);
            // On the row that led here.
            let id = format!("page:{from}");
            if keys && let Some(i) = self.focusable().iter().position(|r| r.id == id) {
                self.focus = Focus::Row(i);
                let task = self.reveal(&id, false);
                fx.task(task);
            }
        } else if from != "home" {
            self.show("home", fx);
            if matches!(self.focus, Focus::Side(_)) {
                self.focus = Focus::Side(0);
            }
        }
    }

    fn row_value(&mut self, id: String, value: Value, fx: &mut Fx) {
        if let Some(rest) = id.strip_prefix("go:") {
            if let Some((page, row)) = rest.split_once(':')
                && let Some(page) = find(page)
            {
                self.jump(page.id, Some(row), fx);
            }
            return;
        }
        if let Some(to) = id
            .strip_prefix("page:")
            .or_else(|| id.strip_prefix("tile:"))
            .or_else(|| (id == "developer").then_some("developer"))
        {
            if let Some(page) = find(to) {
                self.open(page.id, fx);
            }
            return;
        }
        let Some(r) = self.row(&id) else { return };
        if !r.enabled {
            return;
        }
        if let (Value::List, Control::Choice { options, selected }) = (value, &r.control) {
            fx.list = Some((id, options.clone(), *selected));
            return;
        }
        if matches!(r.control, Control::Field(_)) && matches!(value, Value::Press(_)) {
            fx.task(operation::focus(rows::FILTER));
            return;
        }
        pages::act(&mut self.state, self.at, &id, value, fx);
    }

    fn move_to(&mut self, focus: Focus, fx: &mut Fx) {
        self.focus = focus;
        self.sub = 0;
        match focus {
            Focus::Side(i) if CATEGORIES[i].id != self.at || !self.query.is_empty() => {
                self.show(CATEGORIES[i].id, fx);
            }
            Focus::Row(i) => {
                if let Some(id) = self.focusable().get(i).map(|r| r.id.clone()) {
                    let task = self.reveal(&id, false);
                    fx.task(task);
                }
            }
            _ => {}
        }
    }

    fn press(&mut self, press: &KeyPress, fx: &mut Fx) {
        let ctrl = press.modifiers.control();
        let named = match press.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        if let Key::Character(c) = &press.key
            && ((press.modifiers == Modifiers::CTRL && (c.as_str() == "f" || c.as_str() == "k"))
                || (c.as_str() == "/" && !press.captured))
        {
            fx.task(Task::batch([
                operation::focus(SEARCH),
                operation::select_all(SEARCH),
            ]));
            self.focus = Focus::None;
            return;
        }
        if (named == Some(Named::ArrowLeft) && press.modifiers.alt())
            || (named == Some(Named::Backspace) && !press.captured)
        {
            self.back(fx);
            return;
        }
        // Alt+Up and Alt+Down move a row that can be dragged.
        if press.modifiers.alt()
            && let Some(way @ (Named::ArrowUp | Named::ArrowDown)) = named
            && let Focus::Row(i) = self.focus
            && let Some(id) = self
                .focusable()
                .get(i)
                .filter(|r| r.movable)
                .map(|r| r.id.clone())
        {
            self.row_value(id, Value::Press(usize::from(way == Named::ArrowDown)), fx);
            return;
        }
        let rows = self.focusable().len();
        let count = CATEGORIES.len();
        let here = self.category();
        let step = |from: Focus, by: i32| -> Focus {
            let total = count + rows;
            let at = match from {
                Focus::None => {
                    return if by > 0 && rows > 0 {
                        Focus::Row(0)
                    } else {
                        Focus::Side(0)
                    };
                }
                Focus::Side(i) => i,
                Focus::Row(i) => count + i,
            };
            let next = (at as i64 + i64::from(by)).rem_euclid(total as i64) as usize;
            if next < count {
                Focus::Side(next)
            } else {
                Focus::Row(next - count)
            }
        };
        let current = match self.focus {
            Focus::Row(i) => self.focusable().get(i).map(|r| (*r).clone()),
            _ => None,
        };
        match named {
            Some(Named::Tab) => {
                // Out of the search field, and past the side bar's other places.
                fx.task(operation::focus(""));
                let back = press.modifiers.shift();
                let next = match (self.focus, back) {
                    (Focus::Side(_), false) if rows > 0 => Focus::Row(0),
                    (Focus::Side(_), true) if rows > 0 => Focus::Row(rows - 1),
                    (Focus::Row(0), true) => Focus::Side(here),
                    (Focus::Row(i), false) if i + 1 == rows => Focus::Side(here),
                    (Focus::None, _) => Focus::Side(here),
                    (from, _) => step(from, if back { -1 } else { 1 }),
                };
                self.focus_only(next, fx);
            }
            Some(Named::PageUp | Named::PageDown) if ctrl => {
                let by = if named == Some(Named::PageUp) {
                    count - 1
                } else {
                    1
                };
                let next = (here + by) % count;
                self.focus = Focus::None;
                self.show(CATEGORIES[next].id, fx);
                self.focus = Focus::Side(next);
            }
            Some(Named::Escape) => {
                if !self.query.is_empty() {
                    self.query.clear();
                    self.groups = self.build();
                    self.focus = Focus::Side(here);
                } else if let Focus::Row(_) = self.focus {
                    self.focus = Focus::Side(here);
                }
            }
            _ if press.captured => {}
            // On the picture of the screens the arrows move the chosen one.
            Some(
                Named::ArrowLeft | Named::ArrowRight | Named::ArrowUp | Named::ArrowDown,
            ) if current
                .as_ref()
                .is_some_and(|r| matches!(r.control, Control::Layout { .. })) =>
            {
                let by = if press.modifiers.shift() { 1 } else { 10 };
                let (dx, dy) = match named {
                    Some(Named::ArrowLeft) => (-by, 0),
                    Some(Named::ArrowRight) => (by, 0),
                    Some(Named::ArrowUp) => (0, -by),
                    _ => (0, by),
                };
                if let Some(r) = current {
                    self.row_value(r.id.clone(), Value::Nudge(dx, dy), fx);
                }
            }
            Some(Named::ArrowDown | Named::ArrowUp) => {
                let by = if named == Some(Named::ArrowDown) {
                    1
                } else {
                    -1
                };
                let next = match self.focus {
                    Focus::None => Focus::Side(here),
                    Focus::Side(i) => {
                        Focus::Side((i as i64 + by).clamp(0, count as i64 - 1) as usize)
                    }
                    Focus::Row(i) => {
                        Focus::Row((i as i64 + by).clamp(0, rows.max(1) as i64 - 1) as usize)
                    }
                };
                self.move_to(next, fx);
            }
            Some(Named::Home) if matches!(self.focus, Focus::Row(_)) => {
                self.move_to(Focus::Row(0), fx);
            }
            Some(Named::End) if matches!(self.focus, Focus::Row(_)) && rows > 0 => {
                self.move_to(Focus::Row(rows - 1), fx);
            }
            Some(Named::ArrowLeft | Named::ArrowRight) => {
                let by = if named == Some(Named::ArrowRight) {
                    1
                } else {
                    -1
                };
                match (self.focus, current) {
                    (Focus::Side(_), _) if by > 0 && rows > 0 => {
                        self.move_to(Focus::Row(0), fx);
                    }
                    (Focus::Row(i), Some(r)) => match &r.control {
                        Control::Buttons(labels) if labels.len() > 1 => {
                            let n = self.sub as i64 + i64::from(by);
                            if n < 0 {
                                self.focus = Focus::Side(here);
                            } else {
                                self.sub = (n as usize).min(labels.len() - 1);
                            }
                        }
                        Control::Slider { .. }
                        | Control::Choice { .. }
                        | Control::Swatches { .. }
                        | Control::Walls { .. } => {
                            if let Some(v) = r.step(by) {
                                self.row_value(r.id.clone(), v, fx);
                            }
                        }
                        // Tiles lie beside each other.
                        Control::Tile { .. } if i as i64 + i64::from(by) >= 0 => {
                            let next = (i as i64 + i64::from(by)) as usize;
                            self.move_to(Focus::Row(next.min(rows - 1)), fx);
                        }
                        Control::Open(_) if by > 0 => {
                            self.row_value(r.id.clone(), Value::Press(0), fx);
                        }
                        _ if by < 0 => self.focus = Focus::Side(here),
                        _ => {}
                    },
                    _ => {}
                }
            }
            Some(Named::Enter | Named::Space) => match (self.focus, current) {
                (Focus::Row(_), Some(r)) => {
                    if let Some(v) = r.activate(self.sub) {
                        self.row_value(r.id.clone(), v, fx);
                    }
                }
                (Focus::Side(i), _) => {
                    self.move_to(Focus::Side(i), fx);
                    if !self.focusable().is_empty() {
                        self.move_to(Focus::Row(0), fx);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// Tab moves the ring; the page only changes if it is another category.
    fn focus_only(&mut self, next: Focus, fx: &mut Fx) {
        if let Focus::Side(i) = next
            && i == self.category()
        {
            self.focus = next;
            self.sub = 0;
        } else {
            self.move_to(next, fx);
        }
    }

    /// Do what a page asked for.
    fn settle(&mut self, mut fx: Fx, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.refresh();
        if let Some(id) = fx.wanted.take() {
            self.state.wanted = Some(id);
        }
        if let Some(words) = fx.toast.take() {
            cx.toast(words);
        }
        if let Some((id, options, selected)) = fx.list.take() {
            let items = options
                .into_iter()
                .enumerate()
                .map(|(i, o)| {
                    Item::new(o, Msg::Row(id.clone(), Value::Pick(i))).checked(selected == Some(i))
                })
                .collect::<Vec<_>>();
            if items.len() > 8 {
                cx.picker(items);
            } else {
                cx.menu(items);
            }
        }
        if let Some(sheet) = fx.sheet.take() {
            self.sheet = Some(sheet);
            fx.task(operation::focus(sheet::FIRST));
        }
        if fx.close_sheet {
            self.sheet = None;
        }
        if let Some((page, row)) = fx.go.take()
            && let Some(page) = find(page)
        {
            let mut next = Fx::default();
            self.jump(page.id, Some(row), &mut next);
            fx.tasks.push(self.settle(next, cx));
        }
        Task::batch(fx.tasks)
    }

    fn breadcrumb<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        // A long pair of names still fits a small window.
        let (large, small, gap) = if self.narrow() {
            (20, 18, 8)
        } else {
            (24, 22, 12)
        };
        let title = move |words: &'a str| {
            text(words)
                .size(large)
                .font(bold())
                .color(ui.ink())
                .wrapping(text::Wrapping::None)
        };
        let mut line = row![].spacing(gap).align_y(Alignment::Center);
        if !self.query.trim().is_empty() {
            line = line.push(title("Search"));
        } else if let Some(p) = find(self.at) {
            line = line.push(anim_icon::view(icon(p.id), 34.0, &ui, &self.motion));
            if !self.is_category() {
                let up = &CATEGORIES[self.category()];
                let back = iced::widget::mouse_area(
                    text(up.name)
                        .size(small)
                        .color(ui.mute())
                        .wrapping(text::Wrapping::None),
                )
                .interaction(iced::mouse::Interaction::Pointer)
                .on_press(Msg::Back);
                line = line.push(back).push(nexus_ui::glyph::line(
                    nexus_ui::glyph::CHEVRON_RIGHT,
                    16.0,
                    ui.mute(),
                ));
            }
            line = line.push(title(p.name));
        }
        container(line)
            .width(Length::Fill)
            .height(rows::HEADING)
            .clip(true)
            .into()
    }

    fn sidebar<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let narrow = self.narrow();
        let me = &self.state.me;
        let size: f32 = if narrow { 34.0 } else { 40.0 };
        let picture: Element<'a, Msg> = match &me.picture {
            Some(handle) => image(handle.clone()).width(size).height(size).into(),
            None => {
                let (fill, ink) = (ui.accent(), ui.on_accent());
                let letter: String = me.name().chars().take(1).flat_map(char::to_uppercase).collect();
                container(text(letter).size(18).font(bold()).color(ink))
                    .center_x(size)
                    .center_y(size)
                    .style(move |_| container::Style {
                        background: Some(fill.into()),
                        border: iced::Border {
                            radius: (size / 2.0).into(),
                            ..iced::Border::default()
                        },
                        ..container::Style::default()
                    })
                    .into()
            }
        };
        let mut head = row![picture].spacing(12).align_y(Alignment::Center);
        if !narrow {
            head = head.push(
                container(
                    column![
                        text(me.name())
                            .size(14)
                            .font(bold())
                            .color(ui.ink())
                            .wrapping(text::Wrapping::None),
                        text(me.kind()).size(12).color(ui.mute()),
                    ]
                    .spacing(2),
                )
                .width(Length::Fill)
                .clip(true),
            );
        }
        let account = ui
            .row_button(head, Some(Msg::Go("account")), false, false)
            .height(52);
        let mut list = column![account].spacing(2);
        if !narrow {
            let field = nexus_app::search(ui, SEARCH, "Search settings", &self.query, Msg::Query)
                .on_submit(Msg::Submit)
                .size(13)
                .padding([7, 12]);
            // On the side bar's fill the field needs an edge of its own.
            let (fill, edge) = (ui.surface(), ui.line());
            let boxed = container(field.style(move |_, status| {
                let focused = matches!(status, text_input::Status::Focused { .. });
                text_input::Style {
                    background: fill.into(),
                    border: iced::Border {
                        radius: 10.0.into(),
                        width: if focused { 2.0 } else { 1.0 },
                        color: if focused { ui.accent() } else { edge },
                    },
                    icon: ui.mute(),
                    placeholder: ui.mute(),
                    value: ui.ink(),
                    selection: edge,
                }
            }));
            list = list.push(boxed.padding(Padding::ZERO.top(4).bottom(6)));
        }
        let chosen = self.category();
        let still = Motion::default();
        for (i, c) in CATEGORIES.iter().enumerate() {
            let selected = i == chosen && self.query.is_empty();
            let motion = if selected { &self.side_motion } else { &still };
            // The icons' own yellow and teal are lost on the accent colour, so the
            // chosen one stands on a patch of the side bar's colour.
            let patch = selected.then(|| ui.panel_fill());
            let picture = container(anim_icon::view(icon(c.id), 24.0, &ui, motion)).style(
                move |_| container::Style {
                    background: patch.map(Into::into),
                    border: iced::border::rounded(6),
                    ..container::Style::default()
                },
            );
            let mut line = row![picture]
                .spacing(12)
                .align_y(Alignment::Center);
            if !narrow {
                line = line.push(
                    text(c.name)
                        .size(13)
                        .color(if selected { ui.on_accent() } else { ui.ink() })
                        .wrapping(text::Wrapping::None),
                );
            }
            // Something waits on the Update page.
            if c.id == "update" && self.state.update.waiting {
                let fill = if selected { ui.on_accent() } else { ui.accent() };
                line = line.push(container(Space::new().width(8).height(8)).style(move |_| {
                    container::Style {
                        background: Some(fill.into()),
                        border: iced::border::rounded(4),
                        ..container::Style::default()
                    }
                }));
            }
            let button = ui
                .row_button(
                    line,
                    Some(Msg::Side(i)),
                    selected,
                    self.focus == Focus::Side(i),
                )
                .height(38);
            list = list.push(if narrow {
                ui.tooltip(button, c.name)
            } else {
                button.into()
            });
        }
        let fill = ui.panel_fill();
        container(ui.scroll(list.padding([8, if narrow { 6 } else { 10 }])))
            .width(self.side())
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(fill.into()),
                ..container::Style::default()
            })
            .into()
    }
}

impl App for Settings {
    type Message = Msg;

    fn new(args: &[String], cx: &mut Cx<Msg>) -> Self {
        let (page, row) = asked(args);
        let mut s = Self {
            state: State::new(),
            at: page.unwrap_or("home"),
            query: String::new(),
            groups: Vec::new(),
            focus: Focus::None,
            sub: 0,
            scroll: 0.0,
            size: cx.size,
            sheet: None,
            most: Vec::new(),
            computer: pages::about::identity(),
            reduce: cx.reduce_motion,
            motion: Motion::new(cx.reduce_motion),
            side_motion: Motion::new(cx.reduce_motion),
            changed: HashMap::new(),
            values: HashMap::new(),
            arrive: None,
        };
        s.state.wanted = row;
        // Opened at a page that was asked for: it was used.
        if let Some(page) = page {
            used(page);
        }
        s.most = overview::most(&s.state);
        s.groups = s.build();
        s
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.size = cx.size;
        let mut fx = Fx::default();
        fx.task(self.state.follow());
        let at = self.at;
        pages::enter(&mut self.state, at, &mut fx);
        if let Some(id) = self.state.wanted.clone() {
            // "What's new" from a notice opens the notes.
            self.state.update.open_news = at == "update" && id == "news";
            self.jump(at, Some(&id), &mut fx);
        }
        let now = Instant::now();
        self.motion.play(now);
        self.side_motion.play(now);
        self.settle(fx, cx)
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.size = cx.size;
        let mut fx = Fx::default();
        match message {
            Msg::Frame(now) => {
                self.motion.tick(now);
                self.side_motion.tick(now);
                self.changed.retain(|_, m| m.tick(now));
                if self.arrive.is_some_and(|a| a.done()) {
                    self.arrive = None;
                }
                return Task::none();
            }
            Msg::Side(i) => {
                self.focus = Focus::None;
                self.show(CATEGORIES[i].id, &mut fx);
            }
            Msg::Go(id) => {
                self.focus = Focus::None;
                self.open(id, &mut fx);
            }
            Msg::Back => {
                self.focus = Focus::None;
                self.back(&mut fx);
            }
            Msg::Query(q) => {
                self.query = q;
                self.focus = Focus::None;
                self.scroll = 0.0;
                self.groups = self.build();
            }
            Msg::Submit => {
                if let Some(id) = self.focusable().first().map(|r| r.id.clone())
                    && id.starts_with("go:")
                {
                    fx.task(operation::focus(""));
                    self.row_value(id, Value::Press(0), &mut fx);
                }
            }
            Msg::Row(id, value) => {
                if let Some(i) = self.focusable().iter().position(|r| r.id == id) {
                    // The pointer takes the keyboard's place with it.
                    if matches!(self.focus, Focus::Row(_)) {
                        self.focus = Focus::Row(i);
                    }
                }
                self.row_value(id, value, &mut fx);
            }
            Msg::Key(press) => {
                if let Some(sheet) = &mut self.sheet {
                    let msg = sheet.key(&press);
                    if let Some(m) = msg {
                        return self.update(m, cx);
                    }
                    return Task::none();
                }
                self.press(&press, &mut fx);
            }
            Msg::Scrolled(y) => {
                self.scroll = y;
                return Task::none();
            }
            Msg::Sheet(m) => {
                if let Some(sheet) = self.sheet.take() {
                    self.sheet = sheet.update(m, &mut self.state, &mut fx);
                }
            }
            Msg::Closing => {
                pages::message(&mut self.state, Msg::Closing, &mut fx);
                cx.close();
            }
            other => pages::message(&mut self.state, other, &mut fx),
        }
        // A sheet that belongs to a page's own state follows it.
        match (self.state.keep_left(), &self.sheet) {
            (Some(left), None | Some(sheet::Sheet::Keep(_))) => {
                self.sheet = Some(sheet::Sheet::Keep(left));
            }
            (None, Some(sheet::Sheet::Keep(_))) => self.sheet = None,
            _ => {}
        }
        // The row asked for by `--row` or search, once its service has spoken.
        if let Some(id) = self.state.wanted.clone() {
            self.refresh();
            if let Some(i) = self.focusable().iter().position(|r| r.id == id) {
                self.focus = Focus::Row(i);
                self.state.wanted = None;
                let task = self.reveal(&id, true);
                fx.task(task);
            }
        }
        self.settle(fx, cx)
    }

    fn settings_changed(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.state.reload();
        if self.reduce != cx.reduce_motion {
            self.reduce = cx.reduce_motion;
            self.motion = Motion::new(self.reduce);
            self.side_motion = Motion::new(self.reduce);
            self.changed.clear();
            self.arrive = None;
        }
        self.settle(Fx::default(), cx)
    }

    fn resized(&mut self, size: Size) {
        self.size = size;
    }

    /// Screens nobody said to keep go back before the window goes.
    fn may_close(&self) -> Option<Msg> {
        self.state.keep_left().map(|_| Msg::Closing)
    }

    /// Another start of Settings goes to the window there is.
    fn reuse(&mut self, args: &[String], cx: &mut Cx<Msg>) -> Option<Task<Msg>> {
        self.size = cx.size;
        let (page, row) = asked(args);
        let mut fx = Fx::default();
        if let Some(page) = page {
            self.sheet = None;
            // No sheet, no camera.
            self.state.face = None;
            self.jump(page, row.as_deref(), &mut fx);
            self.state.update.open_news = page == "update" && row.as_deref() == Some("news");
        }
        fx.task(Task::future(async { pages::raise(APP_ID) }).discard());
        Some(self.settle(fx, cx))
    }

    fn back(&self) -> Option<Msg> {
        self.sheet.is_none().then_some(Msg::Back)
    }

    fn animating(&self) -> bool {
        self.motion.moving()
            || self.side_motion.moving()
            || !self.changed.is_empty()
            || self.arrive.is_some()
    }

    fn frame(&self, now: Instant) -> Option<Msg> {
        Some(Msg::Frame(now))
    }

    fn title_content<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<Element<'a, Msg>> {
        // Without the side bar's words the search field moves up here.
        if !self.narrow() {
            return None;
        }
        let field = nexus_app::search(cx.ui, SEARCH, "Search settings", &self.query, Msg::Query)
            .on_submit(Msg::Submit)
            .size(13)
            .padding([5, 14]);
        let room = (cx.size.width - 190.0).clamp(160.0, 420.0);
        Some(
            row![Space::new().width(8), container(field).width(room)]
                .align_y(Alignment::Center)
                .into(),
        )
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let progress = self.arrive.map_or(1.0, |a| a.alpha());
        let rise = self.arrive.map_or(0.0, |a| a.rise());
        let ui = cx.ui.faded(0.35 + 0.65 * progress);
        let width = self.width();
        let mut body = column![self.breadcrumb(ui)];
        let head = self.head();
        if let Some(picture) = header::view(head, ui, &self.state, &self.computer, width) {
            body = body
                .push(picture)
                .push(Space::new().height(rows::GROUP_GAP));
        }
        let focused = match self.focus {
            Focus::Row(i) => self.focusable().get(i).map(|r| r.id.as_str()),
            _ => None,
        };
        let shown: Vec<&Group> = self.groups.iter().filter(|g| !g.rows.is_empty()).collect();
        for (at, g) in shown.iter().enumerate() {
            if !g.title.is_empty() {
                body = body.push(
                    container(text(&g.title).size(13).font(bold()).color(ui.mute()))
                        .height(rows::GROUP_TITLE)
                        .padding(Padding::ZERO.left(4))
                        .align_y(Alignment::Center),
                );
            }
            if g.tiles {
                let columns = rows::tile_columns(width);
                let w = (width - rows::TILE_GAP * (columns - 1) as f32) / columns as f32;
                let mut grid = column![].spacing(rows::TILE_GAP);
                for chunk in g.rows.chunks(columns) {
                    let mut line = row![].spacing(rows::TILE_GAP);
                    for r in chunk {
                        let motion = self.changed.get(&r.id).unwrap_or(&self.motion);
                        line = line.push(rows::tile(
                            ui,
                            r,
                            w,
                            focused == Some(r.id.as_str()),
                            motion,
                            Msg::Row(r.id.clone(), Value::Press(0)),
                        ));
                    }
                    grid = grid.push(line);
                }
                body = body.push(grid);
            } else {
                for (i, r) in g.rows.iter().enumerate() {
                    let focus = (focused == Some(r.id.as_str())).then_some(self.sub);
                    let id = r.id.clone();
                    let motion = self.changed.get(&r.id).unwrap_or(&self.motion);
                    body = body.push(rows::draw(ui, r, width, focus, motion, move |v| {
                        Msg::Row(id.clone(), v)
                    }));
                    if i + 1 < g.rows.len() {
                        body = body.push(Space::new().height(rows::ROW_GAP));
                    }
                }
            }
            if at + 1 < shown.len() {
                body = body.push(Space::new().height(rows::GROUP_GAP));
            }
        }
        if !self.query.trim().is_empty() && shown.is_empty() {
            body =
                body.push(ui.muted("No setting matches. Try a word like \u{201c}volume\u{201d}."));
        }
        let page = container(body.width(width))
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(Padding::ZERO.top(rows::PAGE_TOP + rise).bottom(32));
        let content = ui
            .scroll(page)
            .id(Id::new(BODY))
            .on_scroll(|v| Msg::Scrolled(v.absolute_offset().y))
            .width(Length::Fill)
            .height(Length::Fill);
        row![self.sidebar(cx.ui), content].into()
    }

    fn title(&self) -> Option<String> {
        Some("Settings".into())
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(Element<'a, Msg>, Msg)> {
        let sheet = self.sheet.as_ref()?;
        Some((sheet.view(cx.ui), Msg::Sheet(sheet::Act::Cancel)))
    }

    fn debug(&self) -> serde_json::Value {
        let width = self.width();
        let side = self.side();
        let left = side + ((self.size.width - side - width) / 2.0).max(0.0);
        let focused = match self.focus {
            Focus::Row(i) => self.focusable().get(i).map(|r| r.id.clone()),
            _ => None,
        };
        let rows: Vec<serde_json::Value> = self
            .rows()
            .zip(&self.places())
            .map(|(r, p)| {
                // The right end of a row, the middle of a tile.
                let x = if matches!(r.control, Control::Tile { .. }) {
                    p.x + p.w / 2.0
                } else {
                    p.x + p.w - 40.0
                };
                serde_json::json!({
                    "id": r.id,
                    "name": r.name,
                    "help": r.help,
                    "value": r.shown(),
                    "enabled": r.enabled,
                    "x": (left + x).round(),
                    "w": p.w.round(),
                    "y": (BAR + p.y + p.h / 2.0 - self.scroll).round(),
                })
            })
            .collect();
        serde_json::json!({
            "page": self.at,
            "headline": (self.head() == Head::Backup).then(|| {
                pages::backup::headline(&self.state.backup, nexus_backup::now()).0
            }),
            "category": CATEGORIES[self.category()].id,
            "query": self.query,
            "focus": focused,
            "side": match self.focus { Focus::Side(i) => Some(CATEGORIES[i].id), _ => None },
            "scroll": self.scroll,
            "rows": rows,
            "sheet": self.sheet.as_ref().map(sheet::Sheet::debug),
            "head": format!("{:?}", self.head()),
            "preview": pages::personalize::wall_name(&self.state),
            "dark": self.state.settings().appearance.dark,
            "narrow": self.narrow(),
            "animating": self.animating(),
            // The category in the path, to click.
            "path": [left + 34.0 + 12.0 + 20.0, BAR + rows::PAGE_TOP + rows::HEADING / 2.0],
        })
    }
}

fn main() -> ExitCode {
    let mut info = Info::new(APP_ID, "settings", "Settings");
    info.size = Size::new(1000.0, 680.0);
    info.min_size = Size::new(520.0, 420.0);
    nexus_app::run::<Settings>(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(v: &[&str]) -> (Option<&'static str>, Option<String>) {
        asked(&v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn command_line_names_a_page_and_a_row() {
        assert_eq!(ask(&["--page", "display"]), (Some("display"), None));
        assert_eq!(ask(&["sound"]), (Some("sound"), None));
        assert_eq!(
            ask(&["--row", "dnd"]),
            (Some("notifications"), Some("dnd".into()))
        );
        assert_eq!(ask(&["--page", "nonsense"]).0, None);
    }

    #[test]
    fn page_ids_from_before_the_categories_still_work() {
        assert_eq!(ask(&["--page", "network"]).0, Some("network"));
        assert_eq!(ask(&["--page", "personalize", "--row", "theme"]).0, Some("colours"));
        assert_eq!(ask(&["--page", "devices", "--row", "tap"]).0, Some("mouse"));
        assert_eq!(
            ask(&["--page", "devices", "--row", "printer:Desk_HP"]).0,
            Some("printers")
        );
        assert_eq!(ask(&["--page", "sound", "--row", "app:3"]).0, Some("sound"));
    }

    #[test]
    fn every_page_has_a_name_and_a_module() {
        for p in PAGES {
            assert!(!pages::module(p.id).is_empty(), "{}", p.id);
            assert_eq!(page_name(p.id), Some(p.name));
        }
    }
}

/// Search knows its rows from a list in `nexus-config`, which the desktop's
/// search reads too. This reads the pages themselves, so that a new row cannot
/// be forgotten there.
#[cfg(test)]
mod searched {
    use nexus_config::pages::{ENTRIES, search};

    const PAGES: &[&str] = &[
        include_str!("pages/about.rs"),
        include_str!("pages/backup.rs"),
        include_str!("pages/developer.rs"),
        include_str!("pages/access.rs"),
        include_str!("pages/accounts.rs"),
        include_str!("pages/boot.rs"),
        include_str!("pages/casting.rs"),
        include_str!("pages/devices.rs"),
        include_str!("pages/display.rs"),
        include_str!("pages/network.rs"),
        include_str!("pages/notifications.rs"),
        include_str!("pages/personalize.rs"),
        include_str!("pages/power.rs"),
        include_str!("pages/printers.rs"),
        include_str!("pages/privacy.rs"),
        include_str!("pages/remote.rs"),
        include_str!("pages/shortcuts.rs"),
        include_str!("pages/sound.rs"),
        include_str!("pages/system.rs"),
        include_str!("pages/time.rs"),
        include_str!("pages/update.rs"),
        include_str!("pages/wellbeing.rs"),
        include_str!("pages/windows.rs"),
    ];

    /// Rows that only say how things are: nothing to look for.
    const SAID: &[&str] = &[
        // Says that something is missing, on a page that is found.
        "remote-open",
        "boot-state",
        "boot-busy",
        "boot-apply",
        "boot-found",
        "boot-rebuild",
        "boot-first",
        "cast-devices",
        "today-time",
        "today-unlocks",
        "today-hours",
        "week-time",
        "week-unlocks",
        "week-days",
        "evening-from",
        "evening-to",
        "evening-grey",
        "cast-note",
        "remote-state",
        "remote-name",
        "remote-address",
        "remote-user",
        "remote-print",
        "remote-nonet",
        "remote-who",
        // Choosing a place, looking into a backup, and what is said there.
        "no-disk",
        "look",
        "folder",
        "cancel",
        "close",
        "version",
        "note",
        "all",
        "more",
        "password-give",
        "skipped",
        "missing",
        "left-out",
        "looking",
        "top",
        "others",
        "install",
        "to",
        "none",
        "progress",
        "source",
        "refused",
        "restart",
        "failed",
        "password-note",
        "contributors-retry",
        "contributors-wait",
        "contributors-none",
        // Only leads to another page.
        "page:about",
        "printer-state",
        "ink",
        "printer-do",
        "printers-off",
        "printers-none",
        "point-failed",
        "found-none",
        "scanner-none",
    ];

    /// The id and title of every row written with both as they are.
    fn rows(source: &str) -> Vec<(&str, &str)> {
        fn quoted(s: &str) -> Option<(&str, &str)> {
            s.trim_start().strip_prefix('"')?.split_once('"')
        }
        source
            .split("Row::")
            .skip(1)
            .filter_map(|call| {
                let (_, inside) = call.split_once('(')?;
                let (id, rest) = quoted(inside)?;
                let (title, _) = quoted(rest.strip_prefix(',')?)?;
                Some((id, title))
            })
            .collect()
    }

    #[test]
    fn every_row_is_found_by_its_title() {
        let mut seen = 0;
        let mut missing = Vec::new();
        for (id, title) in PAGES.iter().flat_map(|p| rows(p)) {
            if SAID.contains(&id) {
                continue;
            }
            seen += 1;
            if !ENTRIES.iter().any(|e| e.row == id) {
                missing.push(format!("no search entry for the row {id:?} ({title})"));
            } else if !search(title).iter().any(|e| e.row == id) {
                missing.push(format!("{title:?} does not find the row {id:?}"));
            }
        }
        assert!(missing.is_empty(), "{}", missing.join("\n"));
        let files = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/pages"));
        // All but mod.rs.
        assert_eq!(files.unwrap().count() - 1, PAGES.len(), "a page is not read here");
        assert!(seen > 80, "only {seen} rows read");
    }

    #[test]
    fn found_by_what_people_call_it() {
        for (typed, row) in [
            ("resolution", "resolution"),
            ("refresh rate", "rate"),
            ("bluetooth", "bluetooth"),
            ("pin", "pin"),
            ("fingerprint", "finger"),
            ("face unlock", "face"),
            ("night light", "night-light"),
            ("mouse speed", "mouse-speed"),
            ("hdr", "hdr"),
            ("sleep", "screen-off"),
            ("developer", "developer"),
            ("who made", "developer"),
            ("about this system", "version"),
            ("contributors", "developer"),
        ] {
            assert!(
                search(typed).iter().take(5).any(|e| e.row == row),
                "{typed:?} does not find {row:?}"
            );
        }
    }
}
