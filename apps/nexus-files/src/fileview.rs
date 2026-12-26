//! The files of one tab. Only what is on screen is drawn, so a folder with
//! 100,000 files scrolls like a small one. The widget only reports what the
//! hand does; the app decides what it means.

use crate::draw::{self, Renderer};
use crate::geometry::{HEADER, Mode, PAD};
use crate::tab::{Sort, Tab};
use crate::thumbs::Thumbs;
use shell_core::icons::IconId;
use crate::types;
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, renderer};
use iced::keyboard::Modifiers;
use iced::{Color, Element, Event, Length, Point, Rectangle, Size, mouse, window};
use nexus_ui::Ui;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

/// The heading row of the details view.
pub const COLUMNS_HEIGHT: f32 = 30.0;
const DRAG_AFTER: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Column {
    Name,
    Modified,
    Type,
    Size,
    Rights,
    Note,
}

impl Column {
    pub fn title(self, trash: bool) -> &'static str {
        match self {
            Column::Name => "Name",
            Column::Modified => "Date modified",
            Column::Type => "Type",
            Column::Size => "Size",
            Column::Rights => "Rights",
            Column::Note if trash => "Original place",
            Column::Note => "Folder",
        }
    }

    fn sort(self) -> Option<Sort> {
        match self {
            Column::Name => Some(Sort::Name),
            Column::Modified => Some(Sort::Modified),
            Column::Type => Some(Sort::Type),
            Column::Size => Some(Sort::Size),
            _ => None,
        }
    }
}

/// The columns shown, with their widths. The first takes what is left.
pub fn layout_columns(columns: &[(Column, f32)], width: f32) -> Vec<(Column, f32, f32)> {
    let rest: f32 = columns.iter().skip(1).map(|c| c.1).sum();
    let first = (width - 2.0 * PAD - rest).max(160.0);
    let mut x = PAD;
    columns
        .iter()
        .enumerate()
        .map(|(i, &(c, w))| {
            let w = if i == 0 { first } else { w };
            let at = (c, x, w);
            x += w;
            at
        })
        .collect()
}

#[derive(Debug, Clone)]
pub enum ViewEvent {
    /// Where the widget is, after it moved or grew.
    Bounds(Rectangle),
    Scroll(f32),
    /// Bigger or smaller icons.
    Zoom(i32),
    Press {
        item: Option<usize>,
        ctrl: bool,
        shift: bool,
    },
    /// A click that did not become a drag, on an already selected thing.
    Only(usize),
    Activate(usize),
    Middle(usize),
    Context(Option<usize>),
    Band(Vec<usize>),
    DragOut,
    SortBy(Sort),
    ColumnWidth(usize, f32),
    ColumnMenu,
}

#[derive(Default)]
struct State {
    bounds: Option<Rectangle>,
    modifiers: Modifiers,
    /// Where the button went down, on what, and whether a release selects.
    press: Option<(Point, Option<usize>, bool)>,
    band: Option<(Point, Point, Vec<usize>)>,
    last: Option<(usize, Instant)>,
    scrollbar: Option<f32>,
    column: Option<(usize, f32, f32)>,
}

pub struct FileView<'a, M> {
    pub ui: Ui,
    pub tab: &'a Tab,
    pub zoom: f32,
    pub columns: &'a [(Column, f32)],
    pub cut: &'a HashSet<PathBuf>,
    pub thumbs: &'a Thumbs,
    /// Being renamed: its name is under the text field.
    pub renaming: Option<usize>,
    /// The folder a drag is over.
    pub drop: Option<usize>,
    /// Words for a view with nothing in it.
    pub empty: &'a str,
    pub on: Box<dyn Fn(ViewEvent) -> M + 'a>,
}

impl<M> FileView<'_, M> {
    fn body(&self, b: Rectangle) -> Rectangle {
        let top = if self.tab.looks.mode == Mode::Details {
            COLUMNS_HEIGHT
        } else {
            0.0
        };
        Rectangle::new(
            Point::new(b.x, b.y + top),
            Size::new(b.width, (b.height - top).max(0.0)),
        )
    }

    fn scrollbar(&self, body: Rectangle, height: f32) -> Option<Rectangle> {
        if height <= body.height || body.height < 40.0 {
            return None;
        }
        let h = (body.height * body.height / height).max(32.0);
        let y = body.y + (body.height - h) * (self.tab.scroll / (height - body.height));
        Some(Rectangle::new(
            Point::new(body.x + body.width - 10.0, y.max(body.y)),
            Size::new(8.0, h),
        ))
    }

    fn column_edge(&self, b: Rectangle, p: Point) -> Option<usize> {
        if self.tab.looks.mode != Mode::Details || p.y > b.y + COLUMNS_HEIGHT || p.y < b.y {
            return None;
        }
        layout_columns(self.columns, b.width)
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, c)| (p.x - (b.x + c.1)).abs() < 5.0)
            .map(|c| c.0)
    }

    fn draw_item(&self, r: &mut Renderer, i: usize, at: Rectangle, clip: Rectangle) {
        let ui = self.ui;
        let Some(item) = self.tab.item(i) else { return };
        let e = &item.entry;
        let mode = self.tab.looks.mode;
        let selected = self.tab.selected.contains(&i);
        let focus = self.tab.focus == Some(i);
        let target = self.drop == Some(i);
        let faded = self.cut.contains(&item.path) || e.hidden();
        let alpha = if faded { 0.5 } else { 1.0 };
        let back = Rectangle::new(
            Point::new(at.x + 2.0, at.y + 1.0),
            Size::new(at.width - 4.0, at.height - 2.0),
        );
        let accent = ui.accent();
        if selected || target {
            let fill = Color {
                a: if ui.dark { 0.24 } else { 0.18 },
                ..accent
            };
            let line = target.then_some((2.0, accent));
            draw::quad(r, back, 8.0, fill, line);
        }
        if focus && !target {
            let line = Some((1.0, Color { a: 0.9, ..accent }));
            draw::quad(r, back, 8.0, Color::TRANSPARENT, line);
        }
        let ink = Color {
            a: alpha,
            ..ui.ink()
        };
        let mute = Color {
            a: alpha,
            ..ui.mute()
        };
        let (icon_size, _) = mode.cell(self.zoom);
        let (mut words, mut icon) = types::of(e);
        if e.is_dir() {
            icon = types::folder(&item.path);
        } else if let Some(k) = self.thumbs.kind(&item.path, e.mtime) {
            (words, icon) = (k.words.clone(), k.icon);
        }
        if e.link && e.kind == nexus_fs::Kind::Other {
            (words, icon) = ("Broken link".into(), IconId::Link);
        }
        let name = item.shown();
        let pictured = |r: &mut Renderer, box_: Rectangle| {
            match self.thumbs.get(&item.path, e.mtime) {
                Some((handle, size)) => {
                    draw::picture(r, handle, size, box_, alpha, clip);
                    draw::mark(r, icon, ui.dark, box_, alpha, clip);
                }
                None => draw::icon(r, icon, ui.dark, box_, alpha, clip),
            }
            if e.link {
                let s = (box_.width / 3.0).clamp(10.0, 26.0);
                let badge = Rectangle::new(
                    Point::new(box_.x, box_.y + box_.height - s),
                    Size::new(s, s),
                );
                draw::quad(r, badge, 4.0, Color::WHITE, Some((1.0, Color::BLACK)));
                draw::symbol(r, "M8 16l8-8M10 8h6v6", badge, Color::BLACK, clip);
            }
        };
        let renaming = self.renaming == Some(i);
        match mode {
            Mode::Large | Mode::Medium => {
                let b = Rectangle::new(
                    Point::new(at.center_x() - icon_size / 2.0, at.y + 6.0),
                    Size::new(icon_size, icon_size),
                );
                pictured(r, b);
                if !renaming {
                    let width = at.width - 12.0;
                    let text = draw::fitted(&name, 13.0, width, 2);
                    let place = Rectangle::new(
                        Point::new(at.x + 6.0, b.y + icon_size + 4.0),
                        Size::new(width, 38.0),
                    );
                    draw::words(r, text, place, 13.0, ink, true, clip);
                }
            }
            Mode::Small | Mode::List | Mode::Tiles => {
                let b = Rectangle::new(
                    Point::new(at.x + 8.0, at.center_y() - icon_size / 2.0),
                    Size::new(icon_size, icon_size),
                );
                pictured(r, b);
                let x = b.x + icon_size + 8.0;
                let width = (at.x + at.width - x - 8.0).max(10.0);
                if mode == Mode::Tiles {
                    let size = if e.is_dir() {
                        String::new()
                    } else {
                        types::size(e.size)
                    };
                    for (n, (text, color)) in [(name, ink), (words, mute), (size, mute)]
                        .into_iter()
                        .enumerate()
                    {
                        if n == 0 && renaming {
                            continue;
                        }
                        let row = Rectangle::new(
                            Point::new(x, at.y + 5.0 + n as f32 * 19.0),
                            Size::new(width, 19.0),
                        );
                        draw::line(r, &text, row, if n == 0 { 13.0 } else { 12.0 }, color, clip);
                    }
                } else if !renaming {
                    let row = Rectangle::new(Point::new(x, at.y), Size::new(width, at.height));
                    draw::line(r, &name, row, 13.0, ink, clip);
                }
            }
            Mode::Details => {
                for (c, x, w) in layout_columns(self.columns, clip.width) {
                    let mut cell = Rectangle::new(
                        Point::new(clip.x + x + 6.0, at.y),
                        Size::new(w - 12.0, at.height),
                    );
                    let text = match c {
                        Column::Name => {
                            let b = Rectangle::new(
                                Point::new(cell.x, at.center_y() - icon_size / 2.0),
                                Size::new(icon_size, icon_size),
                            );
                            pictured(r, b);
                            cell.x += icon_size + 8.0;
                            cell.width -= icon_size + 8.0;
                            if renaming {
                                continue;
                            }
                            draw::line(r, &name, cell, 13.0, ink, clip);
                            continue;
                        }
                        Column::Modified => types::date(e.mtime),
                        Column::Type => words.clone(),
                        Column::Size if e.is_dir() => String::new(),
                        Column::Size => types::size(e.size),
                        Column::Rights => format!("{:o}", e.mode),
                        Column::Note => item.note.clone(),
                    };
                    draw::line(r, &text, cell, 12.5, mute, clip);
                }
            }
        }
    }
}

impl<M> Widget<M, iced::Theme, Renderer> for FileView<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    #[allow(clippy::too_many_lines)]
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let b = layout.bounds();
        let body = self.body(b);
        let geo = self.tab.geometry(self.zoom, b.width);
        let most = (geo.height - body.height).max(0.0);
        // A point of the window as a point of the list.
        let listed = |p: Point, scroll: f32| Point::new(p.x - body.x, p.y - body.y + scroll);
        if state.bounds != Some(b) {
            state.bounds = Some(b);
            shell.publish((self.on)(ViewEvent::Bounds(b)));
        }
        match event {
            Event::Keyboard(iced::keyboard::Event::ModifiersChanged(m)) => state.modifiers = *m,
            Event::Window(window::Event::RedrawRequested(_)) => {
                if self.tab.scroll > most + 0.5 {
                    shell.publish((self.on)(ViewEvent::Scroll(most)));
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(b) => {
                let (lines, pixels) = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => (*y, *y * 60.0),
                    mouse::ScrollDelta::Pixels { y, .. } => (y / 30.0, *y),
                };
                if state.modifiers.control() {
                    if lines != 0.0 {
                        shell.publish((self.on)(ViewEvent::Zoom(lines.signum() as i32)));
                    }
                } else {
                    let to = (self.tab.scroll - pixels).clamp(0.0, most);
                    if (to - self.tab.scroll).abs() > 0.1 {
                        shell.publish((self.on)(ViewEvent::Scroll(to)));
                    }
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let Some(p) = cursor.position_over(b) else {
                    return;
                };
                state.press = None;
                if p.y < body.y {
                    if *button == mouse::Button::Right {
                        shell.publish((self.on)(ViewEvent::ColumnMenu));
                    } else if let Some(n) = self.column_edge(b, p) {
                        let w = layout_columns(self.columns, b.width)[n].2;
                        state.column = Some((n, p.x, w));
                    } else if *button == mouse::Button::Left
                        && let Some(sort) = layout_columns(self.columns, b.width)
                            .iter()
                            .find(|c| p.x >= b.x + c.1 && p.x < b.x + c.1 + c.2)
                            .and_then(|c| c.0.sort())
                    {
                        shell.publish((self.on)(ViewEvent::SortBy(sort)));
                    }
                    shell.capture_event();
                    return;
                }
                if let Some(bar) = self.scrollbar(body, geo.height)
                    && p.x >= bar.x - 2.0
                    && *button == mouse::Button::Left
                {
                    let grab = if bar.contains(p) {
                        p.y - bar.y
                    } else {
                        bar.height / 2.0
                    };
                    state.scrollbar = Some(grab);
                    shell.capture_event();
                    return;
                }
                let at = listed(p, self.tab.scroll);
                let item = geo.hit(at);
                let (ctrl, shift) = (state.modifiers.control(), state.modifiers.shift());
                match button {
                    mouse::Button::Left => {
                        if let Some(i) = item {
                            let twice = state.last.is_some_and(|(last, when)| {
                                last == i && when.elapsed().as_millis() < 400
                            });
                            if twice && !ctrl && !shift {
                                state.last = None;
                                shell.publish((self.on)(ViewEvent::Activate(i)));
                            } else {
                                state.last = Some((i, Instant::now()));
                                let had = self.tab.selected.contains(&i) && !ctrl && !shift;
                                if !had {
                                    shell.publish((self.on)(ViewEvent::Press {
                                        item,
                                        ctrl,
                                        shift,
                                    }));
                                }
                                state.press = Some((at, item, had));
                            }
                        } else {
                            let base: Vec<usize> = if ctrl || shift {
                                self.tab.selected.iter().copied().collect()
                            } else {
                                Vec::new()
                            };
                            shell.publish((self.on)(ViewEvent::Press { item, ctrl, shift }));
                            state.band = Some((at, at, base));
                        }
                    }
                    mouse::Button::Right => {
                        shell.publish((self.on)(ViewEvent::Context(item)));
                    }
                    mouse::Button::Middle => {
                        if let Some(i) = item {
                            shell.publish((self.on)(ViewEvent::Middle(i)));
                        }
                    }
                    _ => return,
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some((n, from, width)) = state.column {
                    // Dragging a column's left edge.
                    let w = (width - (position.x - from)).clamp(60.0, 500.0);
                    shell.publish((self.on)(ViewEvent::ColumnWidth(n, w)));
                } else if let Some(grab) = state.scrollbar {
                    if let Some(bar) = self.scrollbar(body, geo.height) {
                        let part = (position.y - grab - body.y) / (body.height - bar.height);
                        let to = (part * most).clamp(0.0, most);
                        shell.publish((self.on)(ViewEvent::Scroll(to)));
                    }
                } else if let Some((start, _, base)) = &state.band {
                    let (start, base) = (*start, base.clone());
                    // Past an edge the list scrolls along.
                    let over = if position.y < body.y {
                        position.y - body.y
                    } else {
                        (position.y - body.y - body.height).max(0.0)
                    };
                    let scroll = (self.tab.scroll + over).clamp(0.0, most);
                    if over != 0.0 {
                        shell.publish((self.on)(ViewEvent::Scroll(scroll)));
                    }
                    let now = listed(*position, scroll);
                    let rect = Rectangle::new(
                        Point::new(start.x.min(now.x), start.y.min(now.y)),
                        Size::new((now.x - start.x).abs(), (now.y - start.y).abs()),
                    );
                    let mut chosen = base.clone();
                    for i in geo.touched(rect) {
                        match base.iter().position(|&x| x == i) {
                            // Ctrl takes back what was selected before.
                            Some(_) if state.modifiers.control() => chosen.retain(|&x| x != i),
                            Some(_) => {}
                            None => chosen.push(i),
                        }
                    }
                    state.band = Some((start, now, base));
                    shell.publish((self.on)(ViewEvent::Band(chosen)));
                    shell.request_redraw();
                } else if let Some((from, Some(_), _)) = state.press
                    && listed(*position, self.tab.scroll).distance(from) > DRAG_AFTER
                {
                    state.press = None;
                    state.last = None;
                    shell.publish((self.on)(ViewEvent::DragOut));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some((_, Some(i), true)) = state.press.take() {
                    shell.publish((self.on)(ViewEvent::Only(i)));
                }
                if state.band.take().is_some() {
                    shell.request_redraw();
                }
                state.scrollbar = None;
                state.column = None;
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        let resizing = tree.state.downcast_ref::<State>().column.is_some()
            || cursor
                .position_over(layout.bounds())
                .is_some_and(|p| self.column_edge(layout.bounds(), p).is_some());
        if resizing {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::default()
        }
    }

    fn operate(
        &mut self,
        _: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        // Where the item with the keyboard lies, for its menu.
        let b = layout.bounds();
        let body = self.body(b);
        let geo = self.tab.geometry(self.zoom, b.width);
        if let Some(i) = self.tab.focus.filter(|i| *i < geo.count) {
            let r = geo.rect(i);
            let y = (body.y + r.y - self.tab.scroll).clamp(body.y, body.y + body.height);
            let at = Rectangle::new(Point::new(body.x + r.x, y), r.size());
            operation.custom(None, at, &mut nexus_ui::marks::Mark::Focus);
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        r: &mut Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let ui = self.ui;
        let state = tree.state.downcast_ref::<State>();
        let b = layout.bounds();
        let body = self.body(b);
        let geo = self.tab.geometry(self.zoom, b.width);
        let scroll = self
            .tab
            .scroll
            .min((geo.height - body.height).max(0.0))
            .max(0.0);
        if self.tab.looks.mode == Mode::Details {
            r.with_layer(b, |r| {
                let trash = self.tab.place == crate::tab::Place::Trash;
                for (c, x, w) in layout_columns(self.columns, b.width) {
                    let cell = Rectangle::new(
                        Point::new(b.x + x + 6.0, b.y),
                        Size::new(w - 12.0, COLUMNS_HEIGHT),
                    );
                    let sorted = c.sort() == Some(self.tab.looks.sort);
                    let mut title = c.title(trash).to_owned();
                    if sorted {
                        title.push_str(if self.tab.looks.descending {
                            "  \u{2193}"
                        } else {
                            "  \u{2191}"
                        });
                    }
                    draw::line(r, &title, cell, 12.5, ui.mute(), b);
                    if c != Column::Name {
                        let edge = Rectangle::new(
                            Point::new(b.x + x, b.y + 6.0),
                            Size::new(1.0, COLUMNS_HEIGHT - 12.0),
                        );
                        draw::quad(r, edge, 0.0, ui.line(), None);
                    }
                }
                let rule = Rectangle::new(
                    Point::new(b.x, b.y + COLUMNS_HEIGHT - 1.0),
                    Size::new(b.width, 1.0),
                );
                draw::quad(r, rule, 0.0, ui.line(), None);
            });
        }
        r.with_layer(body, |r| {
            let moved = |rect: Rectangle| {
                Rectangle::new(
                    Point::new(
                        (body.x + rect.x).round(),
                        (body.y + rect.y - scroll).round(),
                    ),
                    rect.size(),
                )
            };
            for (n, (top, g)) in geo.groups.iter().enumerate() {
                let y = body.y + top - scroll;
                let next = geo.groups.get(n + 1).map_or(geo.height, |g| g.0);
                if !g.label.is_empty() && y < body.y + body.height && next - scroll > 0.0 {
                    let at = Rectangle::new(
                        Point::new(body.x + PAD + 4.0, y),
                        Size::new(body.width - 2.0 * PAD, HEADER - 4.0),
                    );
                    let title = format!("{}  ({})", g.label, g.count);
                    draw::line(r, &title, at, 13.0, ui.accent(), body);
                }
            }
            for i in geo.within(scroll, scroll + body.height) {
                self.draw_item(r, i, moved(geo.rect(i)), body);
            }
            if geo.count == 0 {
                let at = Rectangle::new(
                    Point::new(body.x + 16.0, body.y + 24.0),
                    Size::new(body.width - 32.0, 40.0),
                );
                draw::words(r, self.empty.to_owned(), at, 13.0, ui.mute(), true, body);
            }
        });
        // Over the items, in a layer of their own.
        r.with_layer(body, |r| {
            if let Some((a, z, _)) = &state.band {
                let rect = Rectangle::new(
                    Point::new(body.x + a.x.min(z.x), body.y + a.y.min(z.y) - scroll),
                    Size::new((z.x - a.x).abs(), (z.y - a.y).abs()),
                );
                let fill = Color {
                    a: 0.16,
                    ..ui.accent()
                };
                draw::quad(r, rect, 2.0, fill, Some((1.0, ui.accent())));
            }
            if let Some(bar) = self.scrollbar(body, geo.height) {
                let color = Color {
                    a: 0.6,
                    ..ui.mute()
                };
                draw::quad(r, bar, 4.0, color, None);
            }
        });
    }
}

impl<'a, M: 'a> From<FileView<'a, M>> for Element<'a, M> {
    fn from(v: FileView<'a, M>) -> Self {
        Element::new(v)
    }
}
