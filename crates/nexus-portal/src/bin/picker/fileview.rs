//! Virtualized list and grid widget for the file picker.
//! Draws only visible rows, supports hover/pressed/selected/focus/disabled states,
//! right-aligned size numbers, uniform row heights, and thumbnails.

use crate::draw::{self, Renderer};
use crate::filter;
use crate::model::{Location, PickerModel};
use crate::store::{SortBy, ViewMode};
use crate::thumbs::Thumbs;
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, renderer, text};
use iced::keyboard::Modifiers;
use iced::{Element, Event, Length, Point, Rectangle, Size, mouse, window};
use nexus_ui::Ui;
use std::time::Instant;

const PAD: f32 = 8.0;
const LIST_ROW_H: f32 = 32.0;
const HEADER_H: f32 = 32.0;
const GRID_CELL_W: f32 = 120.0;
const GRID_CELL_H: f32 = 112.0;
const GRID_ICON: f32 = 56.0;
const LIST_ICON: f32 = 18.0;

#[derive(Debug, Clone)]
pub enum ViewEvent {
    Bounds(Rectangle),
    Scroll(f32),
    Press {
        item: Option<usize>,
        ctrl: bool,
        shift: bool,
    },
    Activate(usize),
    SortBy(SortBy),
}

#[derive(Default)]
struct State {
    bounds: Option<Rectangle>,
    modifiers: Modifiers,
    hover: Option<usize>,
    pressed: Option<usize>,
    last_click: Option<(usize, Instant)>,
    scrollbar_grab: Option<f32>,
}

pub struct FileView<'a, M> {
    pub ui: Ui,
    pub model: &'a PickerModel,
    pub view_mode: ViewMode,
    pub scroll: f32,
    pub thumbs: &'a Thumbs,
    /// Show each file's type: the program offers no menu of types.
    pub types: bool,
    pub list_focused: bool,
    pub on: Box<dyn Fn(ViewEvent) -> M + 'a>,
}

#[derive(Clone, Copy)]
struct Geo {
    columns: usize,
    cell: Size,
    height: f32,
}

impl Geo {
    fn of(mode: ViewMode, width: f32, count: usize) -> Self {
        let room = (width - 2.0 * PAD).max(1.0);
        match mode {
            ViewMode::List => Self {
                columns: 1,
                cell: Size::new(room, LIST_ROW_H),
                height: PAD + count as f32 * LIST_ROW_H + PAD,
            },
            ViewMode::Grid => {
                let columns = ((room / GRID_CELL_W) as usize).max(1);
                let cell_w = room / columns as f32;
                let rows = count.div_ceil(columns);
                Self {
                    columns,
                    cell: Size::new(cell_w, GRID_CELL_H),
                    height: PAD + rows as f32 * GRID_CELL_H + PAD,
                }
            }
        }
    }

    fn rect(&self, i: usize) -> Rectangle {
        let col = i % self.columns;
        let row = i / self.columns;
        Rectangle::new(
            Point::new(
                PAD + col as f32 * self.cell.width,
                PAD + row as f32 * self.cell.height,
            ),
            self.cell,
        )
    }

    fn hit(&self, p: Point, count: usize) -> Option<usize> {
        let (x, y) = (p.x - PAD, p.y - PAD);
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let col = (x / self.cell.width) as usize;
        let row = (y / self.cell.height) as usize;
        let i = row * self.columns + col;
        (col < self.columns && i < count).then_some(i)
    }

    fn visible_range(&self, top: f32, bottom: f32, count: usize) -> std::ops::Range<usize> {
        let first_row = ((top - PAD) / self.cell.height).floor().max(0.0) as usize;
        let last_row = ((bottom - PAD) / self.cell.height).ceil().max(0.0) as usize;
        let start = (first_row * self.columns).min(count);
        let end = ((last_row + 1) * self.columns).min(count);
        start..end
    }
}

pub fn columns_count(mode: ViewMode, width: f32) -> usize {
    Geo::of(mode, width, 1).columns
}

pub fn item_rect(mode: ViewMode, width: f32, index: usize) -> Rectangle {
    Geo::of(mode, width, index + 1).rect(index)
}

#[derive(Clone, Copy)]
struct ColSpec {
    label: &'static str,
    sort: Option<SortBy>,
    x: f32,
    w: f32,
    right: bool,
}

fn columns(width: f32, recent_or_search: bool, types: bool) -> Vec<ColSpec> {
    let size_w = if width >= 540.0 { 88.0 } else { 72.0 };
    let date_w = if width >= 620.0 { 136.0 } else { 0.0 };
    let note_w = if recent_or_search && width >= 720.0 {
        160.0
    } else {
        0.0
    };
    let type_w = if types && width >= 560.0 { 136.0 } else { 0.0 };
    let name_w = (width - 2.0 * PAD - type_w - size_w - date_w - note_w).max(140.0);
    let mut x = PAD;
    let mut out = vec![ColSpec {
        label: "Name",
        sort: Some(SortBy::Name),
        x,
        w: name_w,
        right: false,
    }];
    x += name_w;
    if note_w > 0.0 {
        out.push(ColSpec {
            label: "Folder",
            sort: None,
            x,
            w: note_w,
            right: false,
        });
        x += note_w;
    }
    if type_w > 0.0 {
        out.push(ColSpec {
            label: "Type",
            sort: Some(SortBy::Type),
            x,
            w: type_w,
            right: false,
        });
        x += type_w;
    }
    out.push(ColSpec {
        label: "Size",
        sort: Some(SortBy::Size),
        x,
        w: size_w,
        right: true,
    });
    x += size_w;
    if date_w > 0.0 {
        out.push(ColSpec {
            label: "Modified",
            sort: Some(SortBy::Modified),
            x,
            w: date_w,
            right: true,
        });
    }
    out
}

impl<M> FileView<'_, M> {
    fn body(&self, b: Rectangle) -> Rectangle {
        let top = if self.view_mode == ViewMode::List {
            HEADER_H
        } else {
            0.0
        };
        Rectangle::new(
            Point::new(b.x, b.y + top),
            Size::new(b.width, (b.height - top).max(0.0)),
        )
    }

    fn scrollbar(&self, body: Rectangle, total_h: f32) -> Option<Rectangle> {
        if total_h <= body.height || body.height < 40.0 {
            return None;
        }
        let h = (body.height * body.height / total_h).max(32.0);
        let max_scroll = (total_h - body.height).max(1.0);
        let y = body.y + (body.height - h) * (self.scroll / max_scroll).clamp(0.0, 1.0);
        Some(Rectangle::new(
            Point::new(body.x + body.width - 10.0, y),
            Size::new(6.0, h),
        ))
    }

    fn handle_press(&self, state: &mut State, p: Point, b: Rectangle, shell: &mut Shell<'_, M>) {
        let body = self.body(b);
        let geo = Geo::of(self.view_mode, b.width, self.model.len());
        if self.view_mode == ViewMode::List && p.y < body.y {
            let recent_or_search = !matches!(self.model.location, Location::Folder(_));
            if let Some(sort) = columns(b.width, recent_or_search, self.types)
                .into_iter()
                .find(|c| p.x >= b.x + c.x && p.x < b.x + c.x + c.w)
                .and_then(|c| c.sort)
            {
                shell.publish((self.on)(ViewEvent::SortBy(sort)));
            }
            return;
        }
        if let Some(bar) = self.scrollbar(body, geo.height)
            && p.x >= bar.x - 4.0
        {
            state.scrollbar_grab = Some(if bar.contains(p) {
                p.y - bar.y
            } else {
                bar.height / 2.0
            });
            return;
        }
        let list_pt = Point::new(p.x - body.x, p.y - body.y + self.scroll);
        let item = geo.hit(list_pt, self.model.len());
        let (ctrl, shift) = (state.modifiers.control(), state.modifiers.shift());
        if let Some(i) = item {
            let twice = state
                .last_click
                .is_some_and(|(last, when)| last == i && when.elapsed().as_millis() < 400);
            if twice && !ctrl && !shift {
                state.last_click = None;
                state.pressed = None;
                shell.publish((self.on)(ViewEvent::Activate(i)));
                return;
            }
            state.last_click = Some((i, Instant::now()));
            state.pressed = Some(i);
        }
        shell.publish((self.on)(ViewEvent::Press { item, ctrl, shift }));
    }

    fn draw_header(&self, r: &mut Renderer, b: Rectangle) {
        let ui = self.ui;
        let recent_or_search = !matches!(self.model.location, Location::Folder(_));
        r.with_layer(b, |r| {
            for col in columns(b.width, recent_or_search, self.types) {
                let mut title = col.label.to_owned();
                if col.sort == Some(self.model.sort) {
                    title.push_str(if self.model.descending {
                        " \u{2193}"
                    } else {
                        " \u{2191}"
                    });
                }
                let align = if col.right {
                    text::Alignment::Right
                } else {
                    text::Alignment::Left
                };
                let cell = Rectangle::new(
                    Point::new(b.x + col.x + 8.0, b.y),
                    Size::new((col.w - 16.0).max(8.0), HEADER_H),
                );
                draw::line(r, &title, cell, 12.0, ui.mute(), align, b);
            }
            let rule = Rectangle::new(
                Point::new(b.x, b.y + HEADER_H - 1.0),
                Size::new(b.width, 1.0),
            );
            draw::quad(r, rule, 0.0, ui.line(), None);
        });
    }

    fn draw_item(&self, r: &mut Renderer, state: &State, i: usize, at: Rectangle, clip: Rectangle) {
        let Some(item) = self.model.item(i) else {
            return;
        };
        let ui = self.ui;
        let selected = self.model.selected.contains(&i);
        let focused = self.list_focused && self.model.focus == Some(i);
        let hovered = state.hover == Some(i);
        let pressed = state.pressed == Some(i);
        let back = Rectangle::new(
            Point::new(at.x + 2.0, at.y + 1.0),
            Size::new((at.width - 4.0).max(4.0), (at.height - 2.0).max(4.0)),
        );
        let fill = if selected {
            Some(ui.accent().scale_alpha(if ui.dark { 0.24 } else { 0.18 }))
        } else if pressed {
            Some(ui.line())
        } else if hovered {
            Some(ui.hover())
        } else {
            None
        };
        let border = focused.then_some((2.0, ui.accent()));
        if fill.is_some() || border.is_some() {
            draw::quad(
                r,
                back,
                8.0,
                fill.unwrap_or(iced::Color::TRANSPARENT),
                border,
            );
        }
        let alpha = if !item.selectable || item.entry.hidden() {
            0.45
        } else {
            1.0
        };
        let ink = ui.ink().scale_alpha(alpha);
        let mute = ui.mute().scale_alpha(alpha);
        let icon_id = self
                .thumbs
                .kind(&item.path, item.entry.mtime)
                .map_or_else(|| filter::type_of(&item.entry).1, |k| k.icon);
        match self.view_mode {
            ViewMode::Grid => self.draw_grid_item(r, item, icon_id, at, ink, alpha, clip),
            ViewMode::List => self.draw_list_item(r, item, icon_id, at, ink, mute, alpha, clip),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_grid_item(
        &self,
        r: &mut Renderer,
        item: &crate::model::PickerItem,
        icon_id: shell_core::icons::IconId,
        at: Rectangle,
        ink: iced::Color,
        alpha: f32,
        clip: Rectangle,
    ) {
        let icon_box = Rectangle::new(
            Point::new((at.center_x() - GRID_ICON / 2.0).round(), at.y + 8.0),
            Size::new(GRID_ICON, GRID_ICON),
        );
        self.draw_pic(r, item, icon_id, icon_box, alpha, clip);
        let label_box = Rectangle::new(
            Point::new(at.x + 8.0, icon_box.y + GRID_ICON + 4.0),
            Size::new((at.width - 16.0).max(8.0), 38.0),
        );
        draw::wrapped_centered(r, &item.display_name, label_box, 12.0, ink, clip);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_list_item(
        &self,
        r: &mut Renderer,
        item: &crate::model::PickerItem,
        icon_id: shell_core::icons::IconId,
        at: Rectangle,
        ink: iced::Color,
        mute: iced::Color,
        alpha: f32,
        clip: Rectangle,
    ) {
        let recent_or_search = !matches!(self.model.location, Location::Folder(_));
        for col in columns(clip.width, recent_or_search, self.types) {
            let mut cell = Rectangle::new(
                Point::new(clip.x + col.x + 8.0, at.y),
                Size::new((col.w - 16.0).max(8.0), at.height),
            );
            match col.label {
                "Name" => {
                    let icon_box = Rectangle::new(
                        Point::new(cell.x, (at.center_y() - LIST_ICON / 2.0).round()),
                        Size::new(LIST_ICON, LIST_ICON),
                    );
                    self.draw_pic(r, item, icon_id, icon_box, alpha, clip);
                    cell.x += LIST_ICON + 8.0;
                    cell.width = (cell.width - LIST_ICON - 8.0).max(8.0);
                    draw::line(
                        r,
                        &item.display_name,
                        cell,
                        13.0,
                        ink,
                        text::Alignment::Left,
                        clip,
                    );
                }
                "Type" => {
                    let kind = self
                        .thumbs
                        .kind(&item.path, item.entry.mtime)
                        .map_or_else(|| filter::type_of(&item.entry).0, |k| k.words.clone());
                    draw::line(r, &kind, cell, 12.0, mute, text::Alignment::Left, clip);
                }
                "Folder" => {
                    draw::line(r, &item.note, cell, 12.0, mute, text::Alignment::Left, clip);
                }
                "Size" => {
                    let s = if item.entry.is_dir() {
                        String::new()
                    } else {
                        filter::format_size(item.entry.size)
                    };
                    draw::line(r, &s, cell, 12.0, mute, text::Alignment::Right, clip);
                }
                "Modified" => {
                    let d = filter::format_date(item.entry.mtime);
                    draw::line(r, &d, cell, 12.0, mute, text::Alignment::Right, clip);
                }
                _ => {}
            }
        }
    }

    fn draw_pic(
        &self,
        r: &mut Renderer,
        item: &crate::model::PickerItem,
        icon_id: shell_core::icons::IconId,
        box_: Rectangle,
        alpha: f32,
        clip: Rectangle,
    ) {
        match self.thumbs.get(&item.path, item.entry.mtime) {
            Some((handle, size)) => {
                draw::picture(r, handle, size, box_, alpha, clip);
                draw::mark(r, icon_id, self.ui.dark, box_, alpha, clip);
            }
            None => draw::icon(r, icon_id, self.ui.dark, box_, alpha, clip),
        }
        if item.entry.link {
            let s = (box_.width / 3.0).clamp(10.0, 18.0);
            let badge = Rectangle::new(
                Point::new(box_.x, box_.y + box_.height - s),
                Size::new(s, s),
            );
            draw::quad(
                r,
                badge,
                4.0,
                self.ui.surface(),
                Some((1.0, self.ui.line())),
            );
            draw::symbol(r, "M8 16l8-8M10 8h6v6", badge, self.ui.ink(), clip);
        }
    }
    fn handle_cursor_moved(
        &self,
        state: &mut State,
        position: Point,
        body: Rectangle,
        geo: Geo,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, M>,
    ) {
        if let Some(grab) = state.scrollbar_grab {
            let most = (geo.height - body.height).max(0.0);
            if let Some(bar) = self.scrollbar(body, geo.height) {
                let part = (position.y - grab - body.y) / (body.height - bar.height).max(1.0);
                shell.publish((self.on)(ViewEvent::Scroll((part * most).clamp(0.0, most))));
            }
            return;
        }
        let next_hover = cursor.position_over(body).and_then(|p| {
            geo.hit(
                Point::new(p.x - body.x, p.y - body.y + self.scroll),
                self.model.len(),
            )
        });
        if next_hover != state.hover {
            state.hover = next_hover;
            shell.request_redraw();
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

    fn operate(
        &mut self,
        _: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        // A notch of the wheel is another way here than in a list.
        let mut notch = nexus_ui::glide::Notch(Some(48.0));
        operation.custom(None, layout.bounds(), &mut notch);
    }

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
        let geo = Geo::of(self.view_mode, b.width, self.model.len());
        let most = (geo.height - body.height).max(0.0);
        if state.bounds != Some(b) {
            state.bounds = Some(b);
            shell.publish((self.on)(ViewEvent::Bounds(b)));
        }
        match event {
            Event::Keyboard(iced::keyboard::Event::ModifiersChanged(m)) => state.modifiers = *m,
            Event::Window(window::Event::RedrawRequested(_)) if self.scroll > most + 0.5 => {
                shell.publish((self.on)(ViewEvent::Scroll(most)));
            }
            Event::Window(window::Event::Unfocused) => {
                state.hover = None;
                state.pressed = None;
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(b) => {
                let pixels = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y * 48.0,
                    mouse::ScrollDelta::Pixels { y, .. } => *y,
                };
                let to = (self.scroll - pixels).clamp(0.0, most);
                if (to - self.scroll).abs() > 0.1 {
                    shell.publish((self.on)(ViewEvent::Scroll(to)));
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(p) = cursor.position_over(b) else {
                    return;
                };
                self.handle_press(state, p, b, shell);
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                self.handle_cursor_moved(state, *position, body, geo, cursor, shell);
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.pressed.take().is_some() {
                    shell.request_redraw();
                }
                state.scrollbar_grab = None;
            }
            _ => {}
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
        let state = tree.state.downcast_ref::<State>();
        let b = layout.bounds();
        let body = self.body(b);
        let geo = Geo::of(self.view_mode, b.width, self.model.len());
        let scroll = self.scroll.clamp(0.0, (geo.height - body.height).max(0.0));
        if self.view_mode == ViewMode::List {
            self.draw_header(r, b);
        }
        r.with_layer(body, |r| {
            for i in geo.visible_range(scroll, scroll + body.height, self.model.len()) {
                let rect = geo.rect(i);
                let moved = Rectangle::new(
                    Point::new(
                        (body.x + rect.x).round(),
                        (body.y + rect.y - scroll).round(),
                    ),
                    rect.size(),
                );
                self.draw_item(r, state, i, moved, body);
            }
            if let Some(bar) = self.scrollbar(body, geo.height) {
                draw::quad(r, bar, 3.0, self.ui.line(), None);
            }
        });
    }
}

impl<'a, M: 'a> From<FileView<'a, M>> for Element<'a, M> {
    fn from(v: FileView<'a, M>) -> Self {
        Element::new(v)
    }
}
