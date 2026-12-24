//! The text on screen. It draws and reports what the hand does; the app
//! decides what that means.

use super::engine::{Anchor, Seen};
use super::look::Look;
use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::text::Renderer as _;
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, renderer};
use iced::keyboard::Modifiers;
use iced::{
    Background, Border, Color, Element, Event, Length, Point, Rectangle, Size, keyboard, mouse,
    window,
};
use std::time::{Duration, Instant};

pub const PAD: f32 = 8.0;
const BAR: f32 = 10.0;

#[derive(Debug, Clone)]
pub enum Event2 {
    /// The room the widget has, in the window.
    Bounds(Rectangle),
    /// A press in the text, at a point from its top left.
    Press {
        at: Point,
        clicks: u8,
        keys: Modifiers,
    },
    Drag(Point),
    Release,
    /// The number column was pressed.
    Line(Point),
    Scroll(f32, f32),
    Zoom(i32),
    /// The scroll bar was put at this part of the text.
    Seek(f32),
    Menu(Point),
    Middle(Point),
    /// Finished text from an input method.
    Commit(String),
}

pub struct Surface<'a, M> {
    pub seen: Seen<'a>,
    pub top: Anchor,
    pub left: f32,
    pub gutter: f32,
    pub look: Look,
    /// The text has the keyboard.
    pub typing: bool,
    /// Places the search found, ascending.
    pub found: &'a [(usize, usize)],
    pub on: Box<dyn Fn(Event2) -> M + 'a>,
}

#[derive(Default)]
struct State {
    keys: Modifiers,
    bounds: Option<Rectangle>,
    dragging: bool,
    seeking: bool,
    last: Option<(Instant, Point, u8)>,
    /// What an input method is composing, shown at the cursor until it is
    /// committed.
    preedit: Option<input_method::Preedit>,
}

impl<M> Surface<'_, M> {
    fn text_area(&self, b: Rectangle) -> Rectangle {
        Rectangle::new(
            Point::new(b.x + self.gutter + PAD, b.y),
            Size::new((b.width - self.gutter - PAD - BAR).max(1.0), b.height),
        )
    }

    fn thumb(&self, b: Rectangle) -> Option<Rectangle> {
        let lines = self.seen.buf.rope.len_lines();
        let shown = (b.height / self.seen.frame.metrics.line).max(1.0);
        if (lines as f32) <= shown {
            return None;
        }
        let h = (b.height * shown / (lines as f32 + shown)).max(32.0);
        let part = self.top.line as f32 / (lines - 1).max(1) as f32;
        Some(Rectangle::new(
            Point::new(b.x + b.width - BAR + 2.0, b.y + (b.height - h) * part),
            Size::new(BAR - 4.0, h),
        ))
    }

    /// Where the cursor is, for the input method's window.
    fn caret(&self, b: Rectangle) -> Option<Rectangle> {
        let area = self.text_area(b);
        let head = self.seen.buf.primary().head;
        let (line, piece, inside) = self.seen.locate(head);
        let mut y = -self.top.off;
        let mut walk = Some((self.top.line, self.top.piece));
        while let Some((l, p)) = walk {
            let laid = self.seen.piece(l, p).1;
            if (l, p) == (line, if self.seen.frame.wrap { piece } else { 0 }) {
                let shown = self.seen.piece(line, piece).1;
                let (row, x) = shown.spot(inside);
                return Some(Rectangle::new(
                    Point::new(
                        area.x + x + self.seen.left_of(line, piece) - self.left,
                        area.y + y + row as f32 * self.seen.frame.metrics.line,
                    ),
                    Size::new(2.0, self.seen.frame.metrics.line),
                ));
            }
            y += if self.seen.frame.wrap {
                laid.height
            } else {
                self.seen.frame.metrics.line
            };
            if y > b.height {
                break;
            }
            walk = self.seen.next(l, p);
        }
        None
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Surface<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _: &mut Tree,
        _: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &iced::Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let b = layout.bounds();
        let area = self.text_area(b);
        let inside = |p: Point| Point::new(p.x - area.x, p.y - area.y);
        match event {
            Event::Window(window::Event::RedrawRequested(_)) => {
                if state.bounds != Some(b) {
                    state.bounds = Some(b);
                    shell.publish((self.on)(Event2::Bounds(b)));
                }
                if self.typing {
                    let at = self
                        .caret(b)
                        .unwrap_or(Rectangle::new(area.position(), Size::new(2.0, 16.0)));
                    shell.request_input_method(&InputMethod::<String>::Enabled {
                        cursor: at,
                        purpose: input_method::Purpose::Normal,
                        preedit: state.preedit.clone(),
                    });
                }
            }
            Event::InputMethod(input_method::Event::Preedit(content, selection)) if self.typing => {
                state.preedit = (!content.is_empty()).then(|| input_method::Preedit {
                    content: content.clone(),
                    selection: selection.clone(),
                    text_size: None,
                });
                shell.request_redraw();
                shell.capture_event();
            }
            Event::InputMethod(input_method::Event::Closed) => {
                state.preedit = None;
                shell.request_redraw();
            }
            Event::InputMethod(input_method::Event::Commit(text)) if self.typing => {
                state.preedit = None;
                shell.publish((self.on)(Event2::Commit(text.clone())));
                shell.capture_event();
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => state.keys = *m,
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let Some(p) = cursor.position_over(b) else {
                    return;
                };
                match button {
                    mouse::Button::Left if p.x >= b.x + b.width - BAR => {
                        state.seeking = true;
                        shell.publish((self.on)(Event2::Seek((p.y - b.y) / b.height)));
                    }
                    mouse::Button::Left if p.x < b.x + self.gutter => {
                        state.dragging = true;
                        shell.publish((self.on)(Event2::Line(inside(p))));
                    }
                    mouse::Button::Left => {
                        let clicks = match state.last {
                            Some((when, was, n))
                                if when.elapsed() < Duration::from_millis(400)
                                    && was.distance(p) < 4.0 =>
                            {
                                n % 3 + 1
                            }
                            _ => 1,
                        };
                        state.last = Some((Instant::now(), p, clicks));
                        state.dragging = true;
                        shell.publish((self.on)(Event2::Press {
                            at: inside(p),
                            clicks,
                            keys: state.keys,
                        }));
                    }
                    mouse::Button::Right => shell.publish((self.on)(Event2::Menu(inside(p)))),
                    mouse::Button::Middle => shell.publish((self.on)(Event2::Middle(inside(p)))),
                    _ => return,
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if state.seeking {
                    shell.publish((self.on)(Event2::Seek((position.y - b.y) / b.height)));
                } else if state.dragging {
                    shell.publish((self.on)(Event2::Drag(inside(*position))));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.dragging {
                    shell.publish((self.on)(Event2::Release));
                }
                state.dragging = false;
                state.seeking = false;
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(b) => {
                let line = self.seen.frame.metrics.line;
                let (mut dx, mut dy) = match *delta {
                    mouse::ScrollDelta::Lines { x, y } => (x * line * 3.0, y * line * 3.0),
                    mouse::ScrollDelta::Pixels { x, y } => (x, y),
                };
                if state.keys.control() {
                    if dy != 0.0 {
                        shell.publish((self.on)(Event2::Zoom(dy.signum() as i32)));
                    }
                } else {
                    if state.keys.shift() && dx == 0.0 {
                        (dx, dy) = (dy, 0.0);
                    }
                    shell.publish((self.on)(Event2::Scroll(-dx, -dy)));
                }
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &iced::Renderer,
    ) -> mouse::Interaction {
        let b = layout.bounds();
        match cursor.position_over(b) {
            Some(p) if p.x >= b.x + self.gutter && p.x < b.x + b.width - BAR => {
                mouse::Interaction::Text
            }
            _ => mouse::Interaction::default(),
        }
    }

    fn draw(
        &self,
        _: &Tree,
        r: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let b = layout.bounds();
        let area = self.text_area(b);
        let look = &self.look;
        let metrics = self.seen.frame.metrics;
        let buf = self.seen.buf;
        let head = buf.primary().head;
        let head_line = buf.rope.char_to_line(head);
        let pair = buf.matching();
        let fill = |r: &mut iced::Renderer, at: Rectangle, color: Color| {
            if let Some(bounds) = at.intersection(&b) {
                r.fill_quad(
                    renderer::Quad {
                        bounds,
                        ..renderer::Quad::default()
                    },
                    Background::Color(color),
                );
            }
        };
        let clip = Rectangle::new(
            Point::new(area.x - 2.0, b.y),
            Size::new(area.width + 2.0, b.height),
        );
        let mut y = b.y - self.top.off;
        let mut walk = Some((self.top.line, self.top.piece));
        while let Some((line, piece)) = walk {
            if y >= b.y + b.height {
                break;
            }
            // Without wrapping, the pieces of a long line stand side by side.
            let pieces: Vec<usize> = if self.seen.frame.wrap {
                vec![piece]
            } else {
                let chars = super::engine::Frame::line_chars(buf, line);
                let each = self.seen.frame.step(chars) as f32 * metrics.advance;
                let count = self.seen.frame.pieces(buf, line);
                if count == 1 {
                    vec![0]
                } else {
                    let first = ((self.left / each) as usize).min(count - 1);
                    let last = (((self.left + area.width) / each) as usize + 1).min(count - 1);
                    (first..=last).collect()
                }
            };
            let mut height = metrics.line;
            for &k in &pieces {
                let (start, laid) = self.seen.piece(line, k);
                if self.seen.frame.wrap {
                    height = laid.height;
                }
                let x0 = area.x + self.seen.left_of(line, k) - self.left;
                let end = start + laid.chars();
                if line == head_line && buf.primary().is_empty() && k == pieces[0] {
                    let tall = Size::new(b.width - self.gutter - BAR, height);
                    fill(
                        r,
                        Rectangle::new(Point::new(b.x + self.gutter, y), tall),
                        look.current,
                    );
                }
                // The line break is selected when the selection passes it.
                let line_break = end == buf.line_end(line) && line + 1 < buf.rope.len_lines();
                for (i, row) in laid.rows.iter().enumerate() {
                    let top = y + row.top;
                    if top > b.y + b.height || top + row.height < b.y {
                        continue;
                    }
                    let mark = |r: &mut iced::Renderer, from: usize, to: usize, color| {
                        for (a, z) in laid.covers(i, from..to) {
                            let at = Rectangle::new(
                                Point::new(x0 + a, top),
                                Size::new(z - a, row.height),
                            );
                            if let Some(c) = at.intersection(&clip) {
                                fill(r, c, color);
                            }
                        }
                    };
                    let first = self.found.partition_point(|f| f.1 <= start);
                    for &(a, z) in self.found[first..].iter().take_while(|f| f.0 < end) {
                        mark(r, a.saturating_sub(start), z - start, look.found);
                    }
                    for s in &buf.sels {
                        if s.start() < end && s.end() > start {
                            mark(
                                r,
                                s.start().saturating_sub(start),
                                s.end() - start,
                                look.selected,
                            );
                        }
                        if line_break
                            && i + 1 == laid.rows.len()
                            && s.start() <= end
                            && s.end() > end
                        {
                            let at = Rectangle::new(
                                Point::new(x0 + row.width, top),
                                Size::new(metrics.advance * 0.6, row.height),
                            );
                            if let Some(c) = at.intersection(&clip) {
                                fill(r, c, look.selected);
                            }
                        }
                    }
                    if let Some((p, q)) = pair {
                        for at in [p, q] {
                            if at >= start && at < end {
                                mark(r, at - start, at - start + 1, look.bracket);
                            }
                        }
                    }
                }
                r.fill_paragraph(&laid.para, Point::new(x0, y), look.ink, clip);
                for s in &buf.sels {
                    let at = s.head;
                    let here =
                        at >= start && (at < end || (at == end && end == buf.line_end(line)));
                    if !here {
                        continue;
                    }
                    let (row, x) = laid.spot(at - start);
                    let at = Rectangle::new(
                        Point::new((x0 + x - 1.0).round(), y + row as f32 * metrics.line + 1.0),
                        Size::new(2.0, metrics.line - 2.0),
                    );
                    if let Some(c) = at.intersection(&clip) {
                        let color = if self.typing { look.caret } else { look.mute };
                        r.with_layer(b, |r| fill(r, c, color));
                    }
                }
            }
            // The number stands beside the first row of its line.
            if self.gutter > 0.0 && (!self.seen.frame.wrap || piece == 0) {
                let number = (line + 1).to_string();
                let wide = number.len() as f32 * metrics.advance;
                r.fill_text(
                    iced::advanced::text::Text {
                        content: number,
                        bounds: Size::new(wide + 4.0, metrics.line),
                        size: iced::Pixels(metrics.size),
                        line_height: iced::advanced::text::LineHeight::Absolute(iced::Pixels(
                            metrics.line,
                        )),
                        font: nexus_ui::mono(),
                        align_x: iced::advanced::text::Alignment::Left,
                        align_y: iced::alignment::Vertical::Top,
                        shaping: iced::advanced::text::Shaping::Basic,
                        wrapping: iced::advanced::text::Wrapping::None,
                    },
                    Point::new(b.x + self.gutter - wide, y),
                    if line == head_line {
                        look.ink
                    } else {
                        look.mute
                    },
                    b,
                );
            }
            y += height;
            walk = if self.seen.frame.wrap {
                self.seen.next(line, piece)
            } else {
                (line + 1 < buf.rope.len_lines()).then_some((line + 1, 0))
            };
        }
        if let Some(thumb) = self.thumb(b) {
            r.fill_quad(
                renderer::Quad {
                    bounds: thumb,
                    border: Border {
                        radius: 3.0.into(),
                        ..Border::default()
                    },
                    ..renderer::Quad::default()
                },
                Background::Color(look.thumb),
            );
        }
    }
}

impl<'a, M: 'a> From<Surface<'a, M>> for Element<'a, M> {
    fn from(s: Surface<'a, M>) -> Self {
        Element::new(s)
    }
}
