//! NexusOS Settings. A side bar of pages, each a column of groups of rows;
//! every control changes the real setting at once.
#![forbid(unsafe_code)]

mod pages;
mod rows;
mod sheet;

use iced::{
    Alignment, Element, Length, Padding, Size, Task,
    keyboard::{Key, Modifiers, key::Named},
    widget::{Id, Space, column, container, operation, row, scrollable, text},
};
use nexus_app::{App, BAR, Cx, Info, Item, KeyPress};
use nexus_config::pages::{ENTRIES, PAGES, page_name};
use nexus_ui::{bold, glyph};
use pages::{Fx, Msg, State};
use rows::{Control, Group, Row, Value};
use std::process::ExitCode;

const SEARCH: &str = "settings-search";
const BODY: &str = "settings-body";
const APP_ID: &str = "org.nexusos.Settings";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    None,
    Side(usize),
    /// A place among the rows the keyboard can use.
    Row(usize),
}

struct Settings {
    state: State,
    page: usize,
    query: String,
    groups: Vec<Group>,
    focus: Focus,
    /// Which button of a row with several.
    sub: usize,
    scroll: f32,
    size: Size,
    sheet: Option<sheet::Sheet>,
}

/// What the command line asks for: `--page display --row scale`.
fn asked(args: &[String]) -> (Option<usize>, Option<String>) {
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    // A bare word is a page too.
    let page = value("--page").or_else(|| args.first().filter(|a| !a.starts_with('-')).cloned());
    let row = value("--row");
    let page = page
        .and_then(|p| PAGES.iter().position(|x| x.id == p))
        .or_else(|| {
            let entry = ENTRIES.iter().find(|e| Some(e.row) == row.as_deref())?;
            PAGES.iter().position(|p| p.id == entry.page)
        });
    (page, row)
}

/// For the search's list of what was used last.
fn used(page: &str) {
    nexus_config::used::record(nexus_config::used::Kind::Page, page);
}

/// The icon of each page, as the prototype draws them.
fn icon(id: &str) -> &'static str {
    match id {
        "network" => glyph::WIFI,
        "devices" => glyph::BLUETOOTH,
        "display" => glyph::MONITOR,
        "sound" => glyph::SPEAKER,
        "notifications" => glyph::BELL,
        "power" => "M7 7h10v13H7zM10 4h4v3M10 13h4",
        "personalize" => {
            "M12 3a9 9 0 1 0 0 18c2 0 1-3 2.500-4H18a3 3 0 0 0 3-3c0-6-4-11-9-11zM8 9v.5M13 7v.5M7 14v.5"
        }
        "windows" => "M4 4h7v16H4zM15 4h5v6h-5zM15 14h5v6h-5z",
        "time" => "M12 3a9 9 0 1 0 .01 0zM12 7v5l3 2",
        "privacy" => glyph::SHIELD,
        "accessibility" => "M12 3.500a1.500 1.500 0 1 0 .01 0zM4 8l8 2 8-2M12 10v5l-4 6M12 15l4 6",
        _ => "M12 3a9 9 0 1 0 .01 0zM12 11v6M12 7.500v.5",
    }
}

impl Settings {
    /// Side bar width.
    fn side(&self) -> f32 {
        if self.size.width < 700.0 { 56.0 } else { 228.0 }
    }

    /// Width of the column of rows.
    fn width(&self) -> f32 {
        (self.size.width - self.side() - 48.0).clamp(240.0, 760.0)
    }

    fn view_height(&self) -> f32 {
        (self.size.height - BAR).max(100.0)
    }

    fn page_id(&self) -> &'static str {
        PAGES[self.page].id
    }

    /// The rows of what is shown: the page, or what the search found.
    fn build(&self) -> Vec<Group> {
        if self.query.trim().is_empty() {
            return pages::groups(&self.state, self.page_id());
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
    /// same row.
    fn refresh(&mut self) {
        let held = match self.focus {
            Focus::Row(i) => self.focusable().get(i).map(|r| r.id.clone()),
            _ => None,
        };
        self.groups = self.build();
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
        let width = self.width();
        let offsets = rows::offsets(&self.groups, width);
        let Some(at) = self.rows().position(|r| r.id == id) else {
            return Task::none();
        };
        let (top, height) = offsets[at];
        let view = self.view_height();
        let mut to = self.scroll;
        if middle {
            to = top - (view - height) / 3.0;
        } else if top < self.scroll + 8.0 {
            to = top - 40.0;
        } else if top + height > self.scroll + view - 8.0 {
            to = top + height - view + 16.0;
        }
        let total = offsets.last().map_or(0.0, |l| l.0 + l.1 + 32.0);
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

    fn show(&mut self, page: usize, fx: &mut Fx) {
        let old = self.page_id();
        self.page = page;
        self.query.clear();
        if old != self.page_id() {
            pages::leave(&mut self.state, old);
        }
        let id = self.page_id();
        pages::enter(&mut self.state, id, fx);
        self.scroll = 0.0;
        fx.task(operation::scroll_to(
            Id::new(BODY),
            scrollable::AbsoluteOffset {
                x: Some(0.0),
                y: Some(0.0),
            },
        ));
        if let Focus::Row(_) = self.focus {
            self.focus = Focus::Side(page);
        }
        self.groups = self.build();
    }

    /// Show a page with the keyboard on one of its rows.
    fn jump(&mut self, page: usize, id: Option<&str>, fx: &mut Fx) {
        self.show(page, fx);
        used(self.page_id());
        let Some(id) = id else { return };
        if let Some(i) = self.focusable().iter().position(|r| r.id == id) {
            self.focus = Focus::Row(i);
        }
        let id = id.to_owned();
        let task = self.reveal(&id, true);
        fx.task(task);
        // Rows of services come a moment later.
        fx.wanted = Some(id);
    }

    fn row_value(&mut self, id: String, value: Value, fx: &mut Fx) {
        if let Some(rest) = id.strip_prefix("go:") {
            if let Some((page, row)) = rest.split_once(':')
                && let Some(page) = PAGES.iter().position(|p| p.id == page)
            {
                self.jump(page, Some(row), fx);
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
        let page = self.page_id();
        used(page);
        pages::act(&mut self.state, page, &id, value, fx);
    }

    fn move_to(&mut self, focus: Focus, fx: &mut Fx) {
        self.focus = focus;
        self.sub = 0;
        match focus {
            Focus::Side(i) if i != self.page || !self.query.is_empty() => self.show(i, fx),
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
        let rows = self.focusable().len();
        let pages = PAGES.len();
        let step = |from: Focus, by: i32| -> Focus {
            let total = pages + rows;
            let at = match from {
                Focus::None => {
                    return if by > 0 && rows > 0 {
                        Focus::Row(0)
                    } else {
                        Focus::Side(0)
                    };
                }
                Focus::Side(i) => i,
                Focus::Row(i) => pages + i,
            };
            let next = (at as i64 + i64::from(by)).rem_euclid(total as i64) as usize;
            if next < pages {
                Focus::Side(next)
            } else {
                Focus::Row(next - pages)
            }
        };
        let current = match self.focus {
            Focus::Row(i) => self.focusable().get(i).map(|r| (*r).clone()),
            _ => None,
        };
        match named {
            Some(Named::Tab) => {
                // Out of the search field, and past the side bar's other pages.
                fx.task(operation::focus(""));
                let back = press.modifiers.shift();
                let next = match (self.focus, back) {
                    (Focus::Side(_), false) if rows > 0 => Focus::Row(0),
                    (Focus::Side(_), true) if rows > 0 => Focus::Row(rows - 1),
                    (Focus::Row(0), true) => Focus::Side(self.page),
                    (Focus::Row(i), false) if i + 1 == rows => Focus::Side(self.page),
                    (Focus::None, _) => Focus::Side(self.page),
                    (from, _) => step(from, if back { -1 } else { 1 }),
                };
                self.move_to(next, fx);
            }
            Some(Named::PageUp | Named::PageDown) if ctrl => {
                let by = if named == Some(Named::PageUp) {
                    pages - 1
                } else {
                    1
                };
                let next = (self.page + by) % pages;
                self.show(next, fx);
                self.focus = Focus::Side(next);
            }
            Some(Named::Escape) => {
                if !self.query.is_empty() {
                    self.query.clear();
                    self.groups = self.build();
                    self.focus = Focus::Side(self.page);
                } else if let Focus::Row(_) = self.focus {
                    self.focus = Focus::Side(self.page);
                }
            }
            _ if press.captured => {}
            Some(Named::ArrowDown | Named::ArrowUp) => {
                let by = if named == Some(Named::ArrowDown) {
                    1
                } else {
                    -1
                };
                let next = match self.focus {
                    Focus::None => Focus::Side(self.page),
                    Focus::Side(i) => {
                        Focus::Side((i as i64 + by).clamp(0, pages as i64 - 1) as usize)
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
                    (Focus::Row(_), Some(r)) => match &r.control {
                        Control::Buttons(labels) if labels.len() > 1 => {
                            let n = self.sub as i64 + i64::from(by);
                            if n < 0 {
                                self.focus = Focus::Side(self.page);
                            } else {
                                self.sub = (n as usize).min(labels.len() - 1);
                            }
                        }
                        Control::Slider { .. }
                        | Control::Choice { .. }
                        | Control::Swatches { .. }
                        | Control::Walls { .. }
                        | Control::Layout { .. } => {
                            if let Some(v) = r.step(by) {
                                self.row_value(r.id.clone(), v, fx);
                            }
                        }
                        _ if by < 0 => self.focus = Focus::Side(self.page),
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
                (Focus::Side(_), _) if rows > 0 => self.move_to(Focus::Row(0), fx),
                _ => {}
            },
            _ => {}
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
            && let Some(page) = PAGES.iter().position(|p| p.id == page)
        {
            let mut next = Fx::default();
            self.jump(page, Some(row), &mut next);
            fx.tasks.push(self.settle(next, cx));
        }
        Task::batch(fx.tasks)
    }
}

impl App for Settings {
    type Message = Msg;

    fn new(args: &[String], cx: &mut Cx<Msg>) -> Self {
        let (page, row) = asked(args);
        let mut s = Self {
            state: State::new(),
            page: page.unwrap_or_else(|| {
                PAGES
                    .iter()
                    .position(|p| p.id == "personalize")
                    .unwrap_or(0)
            }),
            query: String::new(),
            groups: Vec::new(),
            focus: Focus::None,
            sub: 0,
            scroll: 0.0,
            size: cx.size,
            sheet: None,
        };
        s.state.wanted = row;
        // Opened at a page that was asked for: it was used.
        if let Some(page) = page {
            used(PAGES[page].id);
        }
        s.groups = s.build();
        s
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.size = cx.size;
        let mut fx = Fx::default();
        fx.task(self.state.follow());
        let id = self.page_id();
        pages::enter(&mut self.state, id, &mut fx);
        if let Some(id) = self.state.wanted.clone() {
            let page = self.page;
            self.jump(page, Some(&id), &mut fx);
        }
        self.settle(fx, cx)
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.size = cx.size;
        let mut fx = Fx::default();
        match message {
            Msg::Side(i) => {
                self.focus = Focus::None;
                self.show(i, &mut fx);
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
        self.settle(Fx::default(), cx)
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
            self.jump(page, row.as_deref(), &mut fx);
        }
        fx.task(Task::future(async { pages::raise(APP_ID) }).discard());
        Some(self.settle(fx, cx))
    }

    fn title_content<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<Element<'a, Msg>> {
        let ui = cx.ui;
        let field = nexus_app::search(ui, SEARCH, "Find a setting", &self.query, Msg::Query)
            .on_submit(Msg::Submit)
            .size(13)
            .padding([5, 14]);
        let name_width = (self.side() - 12.0).max(0.0);
        let mut line = row![].spacing(8).align_y(Alignment::Center);
        if name_width > 100.0 {
            line = line.push(
                container(text("Settings").size(13).font(bold()).color(ui.ink()))
                    .width(name_width)
                    .padding(Padding::ZERO.left(12)),
            );
        }
        let room = (cx.size.width - name_width - 180.0).clamp(160.0, 420.0);
        Some(line.push(container(field).width(room)).into())
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let narrow = cx.size.width < 700.0;
        let side = if narrow { 56.0 } else { 228.0 };
        let mut list = column![].spacing(2);
        for (i, page) in PAGES.iter().enumerate() {
            let selected = i == self.page && self.query.is_empty();
            let ink = if selected { ui.on_accent() } else { ui.ink() };
            let mut line = row![glyph::line(icon(page.id), 18.0, ink)]
                .spacing(12)
                .align_y(Alignment::Center);
            if !narrow {
                line = line.push(text(page.name).size(13).wrapping(text::Wrapping::None));
            }
            let button = ui
                .row_button(
                    line,
                    Some(Msg::Side(i)),
                    selected,
                    self.focus == Focus::Side(i),
                )
                .height(36);
            list = list.push(if narrow {
                ui.tooltip(button, page.name)
            } else {
                button.into()
            });
        }
        let fill = ui.panel_fill();
        let sidebar = container(ui.scroll(list.padding([8, if narrow { 6 } else { 10 }])))
            .width(side)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(fill.into()),
                ..container::Style::default()
            });

        let width = (cx.size.width - side - 48.0).clamp(240.0, 760.0);
        let title = if self.query.trim().is_empty() {
            page_name(PAGES[self.page].id).unwrap_or_default()
        } else {
            "Search"
        };
        let mut body = column![
            container(text(title).size(24).font(bold()).color(ui.ink())).height(rows::HEADING)
        ];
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
            for (i, r) in g.rows.iter().enumerate() {
                let focus = (focused == Some(r.id.as_str())).then_some(self.sub);
                let id = r.id.clone();
                body = body.push(rows::draw(ui, r, width, focus, move |v| {
                    Msg::Row(id.clone(), v)
                }));
                if i + 1 < g.rows.len() {
                    body = body.push(Space::new().height(rows::ROW_GAP));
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
            .padding(Padding::ZERO.top(rows::PAGE_TOP).bottom(32));
        let content = ui
            .scroll(page)
            .id(Id::new(BODY))
            .on_scroll(|v| Msg::Scrolled(v.absolute_offset().y))
            .width(Length::Fill)
            .height(Length::Fill);
        row![sidebar, content].into()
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
        let offsets = rows::offsets(&self.groups, width);
        let side = self.side();
        let left = side + ((self.size.width - side - width) / 2.0).max(0.0);
        let focused = match self.focus {
            Focus::Row(i) => self.focusable().get(i).map(|r| r.id.clone()),
            _ => None,
        };
        let rows: Vec<serde_json::Value> = self
            .rows()
            .zip(&offsets)
            .map(|(r, (top, height))| {
                serde_json::json!({
                    "id": r.id,
                    "name": r.name,
                    "help": r.help,
                    "value": r.shown(),
                    "enabled": r.enabled,
                    // The middle of the row and its right end, in the window.
                    "x": (left + width - 40.0).round(),
                    "y": (BAR + top + height / 2.0 - self.scroll).round(),
                })
            })
            .collect();
        serde_json::json!({
            "page": self.page_id(),
            "query": self.query,
            "focus": focused,
            "side": match self.focus { Focus::Side(i) => Some(PAGES[i].id), _ => None },
            "scroll": self.scroll,
            "rows": rows,
            "sheet": self.sheet.as_ref().map(sheet::Sheet::debug),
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

    #[test]
    fn command_line_names_a_page_and_a_row() {
        let a = |v: &[&str]| asked(&v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        let page = |id: &str| PAGES.iter().position(|p| p.id == id);
        assert_eq!(a(&["--page", "display"]), (page("display"), None));
        assert_eq!(a(&["sound"]), (page("sound"), None));
        assert_eq!(
            a(&["--row", "dnd"]),
            (page("notifications"), Some("dnd".into()))
        );
        assert_eq!(a(&["--page", "nonsense"]).0, None);
    }

    #[test]
    fn every_page_has_an_icon_and_a_known_name() {
        for p in PAGES {
            assert!(!icon(p.id).is_empty());
            assert!(page_name(p.id).is_some());
        }
    }
}
