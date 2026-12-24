//! The picture itself: draws it where the app says, moves there smoothly,
//! plays animations, and turns the pointer into gestures. It asks for frames
//! only while something moves.

use iced::advanced::image::{self, Handle, Renderer as _};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout};
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Size, Vector, keyboard, mouse, window,
};
use std::time::{Duration, Instant};

pub const MOVE: Duration = Duration::from_millis(150);
/// The pointer is "there" for this long after it last moved.
const NEAR: Duration = Duration::from_millis(2500);

/// Placed from the middle of the view, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Place {
    pub fn centred(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            x: x - w / 2.0,
            y: y - h / 2.0,
            w,
            h,
        }
    }

    fn mix(self, to: Self, t: f32) -> Self {
        let m = |a: f32, b: f32| a + (b - a) * t;
        Self {
            x: m(self.x, to.x),
            y: m(self.y, to.y),
            w: m(self.w, to.w),
            h: m(self.h, to.h),
        }
    }

    fn on(self, c: Point) -> Rectangle {
        Rectangle {
            // Whole pixels, so that a picture of the right size is copied.
            x: (c.x + self.x).round(),
            y: (c.y + self.y).round(),
            width: self.w.round(),
            height: self.h.round(),
        }
    }
}

/// A movement from `from` to where the picture now belongs.
#[derive(Debug, Clone, Copy)]
pub struct Glide {
    pub began: Instant,
    pub from: Place,
    /// Appearing as well.
    pub fade: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    /// Notches, down is positive; `at` from the middle of the view.
    Wheel {
        lines: f32,
        at: Vector,
        ctrl: bool,
    },
    Scroll {
        by: Vector,
        at: Vector,
        ctrl: bool,
    },
    Pan(Vector),
    Double(Vector),
    Menu,
    /// The pointer moved over the view, or has rested long.
    Near(bool),
    Size(Size),
    Crop([f32; 4]),
}

pub struct Scene<'a> {
    /// Frames of the picture; one when it is still.
    pub frames: &'a [(u32, Handle)],
    pub place: Place,
    pub glide: Option<Glide>,
    /// A sharp part of the picture over it, when zoomed in.
    pub tile: Option<(&'a Handle, Place)>,
    /// The crop rectangle, as parts of the picture, when editing.
    pub crop: Option<[f32; 4]>,
    pub can_drag: bool,
    pub near: bool,
}

#[derive(Default)]
struct State {
    size: Size,
    ctrl: bool,
    drag: Option<Point>,
    /// The edges of the crop being dragged: left, top, right, bottom.
    grip: Option<([bool; 4], Point, [f32; 4])>,
    click: Option<(Instant, Point)>,
    moved: Option<Instant>,
    frame: usize,
    next: Option<Instant>,
    first: Option<image::Id>,
}

pub struct View<'a, M> {
    pub scene: Scene<'a>,
    pub on: fn(Gesture) -> M,
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn progress(g: Option<Glide>, now: Instant) -> f32 {
    g.map_or(1.0, |g| {
        ((now - g.began).as_secs_f32() / MOVE.as_secs_f32()).clamp(0.0, 1.0)
    })
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for View<'_, M> {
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
        let s = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let c = bounds.center();
        let send = |shell: &mut Shell<'_, M>, g| shell.publish((self.on)(g));
        if s.size != bounds.size() {
            s.size = bounds.size();
            send(shell, Gesture::Size(s.size));
        }
        let over = cursor.position_over(bounds);
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                let now = *now;
                if progress(self.scene.glide, now) < 1.0 {
                    shell.request_redraw();
                }
                let first = self.scene.frames.first().map(|f| f.1.id());
                if s.first != first {
                    s.first = first;
                    s.frame = 0;
                    s.next = None;
                }
                let n = self.scene.frames.len();
                if n > 1 {
                    let wait = |i: usize| Duration::from_millis(self.scene.frames[i % n].0.into());
                    let due = *s.next.get_or_insert(now + wait(s.frame));
                    let due = if now >= due {
                        s.frame = (s.frame + 1) % n;
                        let due = now + wait(s.frame);
                        s.next = Some(due);
                        shell.request_redraw();
                        due
                    } else {
                        due
                    };
                    shell.request_redraw_at(window::RedrawRequest::At(due));
                }
                if self.scene.near
                    && let Some(at) = s.moved
                {
                    if now >= at + NEAR {
                        s.moved = None;
                        send(shell, Gesture::Near(false));
                    } else {
                        shell.request_redraw_at(window::RedrawRequest::At(at + NEAR));
                    }
                }
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => s.ctrl = m.control(),
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if bounds.contains(*position) {
                    s.moved = Some(Instant::now());
                    if !self.scene.near {
                        send(shell, Gesture::Near(true));
                    }
                }
                if let Some(from) = s.drag {
                    s.drag = Some(*position);
                    send(shell, Gesture::Pan(*position - from));
                }
                if let Some((edges, from, crop)) = s.grip {
                    let p = self.scene.place.on(c);
                    let d = *position - from;
                    let moved =
                        dragged(crop, edges, d.x / p.width.max(1.0), d.y / p.height.max(1.0));
                    send(shell, Gesture::Crop(moved));
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(at) = over else { return };
                if let Some(crop) = self.scene.crop {
                    if let Some(edges) = grip(crop, self.scene.place.on(c), at) {
                        s.grip = Some((edges, at, crop));
                        shell.capture_event();
                    }
                    return;
                }
                let now = Instant::now();
                if s.click.is_some_and(|(t, p)| {
                    now - t < Duration::from_millis(400) && p.distance(at) < 6.0
                }) {
                    s.click = None;
                    send(shell, Gesture::Double(at - c));
                } else {
                    s.click = Some((now, at));
                    if self.scene.can_drag {
                        s.drag = Some(at);
                    }
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if over.is_some() {
                    send(shell, Gesture::Menu);
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                s.drag = None;
                s.grip = None;
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let Some(at) = over else { return };
                if self.scene.crop.is_some() {
                    return;
                }
                let at = at - c;
                send(
                    shell,
                    match *delta {
                        mouse::ScrollDelta::Lines { y, .. } => Gesture::Wheel {
                            lines: -y,
                            at,
                            ctrl: s.ctrl,
                        },
                        mouse::ScrollDelta::Pixels { x, y } => Gesture::Scroll {
                            by: Vector::new(x, y),
                            at,
                            ctrl: s.ctrl,
                        },
                    },
                );
                shell.capture_event();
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
        _: &iced::Renderer,
    ) -> mouse::Interaction {
        let s = tree.state.downcast_ref::<State>();
        let Some(at) = cursor.position_over(layout.bounds()) else {
            return mouse::Interaction::None;
        };
        if let Some(crop) = self.scene.crop {
            let p = self.scene.place.on(layout.bounds().center());
            let edges = s.grip.map(|g| g.0).or_else(|| grip(crop, p, at));
            return match edges {
                Some([true, true, true, true]) => mouse::Interaction::Grab,
                Some([l, _, r, _]) if !l && !r => mouse::Interaction::ResizingVertically,
                Some([_, t, _, b]) if !t && !b => mouse::Interaction::ResizingHorizontally,
                Some(_) => mouse::Interaction::Crosshair,
                None => mouse::Interaction::None,
            };
        }
        match (s.drag, self.scene.can_drag) {
            (Some(_), _) => mouse::Interaction::Grabbing,
            (None, true) => mouse::Interaction::Grab,
            _ => mouse::Interaction::None,
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let s = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let c = bounds.center();
        let at = if s.first == self.scene.frames.first().map(|f| f.1.id()) {
            s.frame
        } else {
            0
        };
        let Some((_, handle)) = self.scene.frames.get(at).or(self.scene.frames.first()) else {
            return;
        };
        let t = progress(self.scene.glide, Instant::now());
        let (place, opacity) = match self.scene.glide {
            Some(g) if t < 1.0 => (
                g.from.mix(self.scene.place, ease(t)),
                if g.fade { ease(t) } else { 1.0 },
            ),
            _ => (self.scene.place, 1.0),
        };
        renderer.with_layer(bounds, |renderer| {
            let mut picture = image::Image::new(handle.clone());
            picture.opacity = opacity;
            renderer.draw_image(picture, place.on(c), bounds);
            if t >= 1.0
                && let Some((h, p)) = self.scene.tile
            {
                renderer.draw_image(image::Image::new(h.clone()), p.on(c), bounds);
            }
        });
        if let Some([x, y, w, h]) = self.scene.crop {
            let p = place.on(c);
            let r = Rectangle {
                x: p.x + x * p.width,
                y: p.y + y * p.height,
                width: w * p.width,
                height: h * p.height,
            };
            renderer.with_layer(bounds, |renderer| {
                let mut fill = |x: f32, y: f32, w: f32, h: f32, color: Color| {
                    if w > 0.0 && h > 0.0 {
                        renderer.fill_quad(
                            Quad {
                                bounds: Rectangle {
                                    x,
                                    y,
                                    width: w,
                                    height: h,
                                },
                                ..Quad::default()
                            },
                            color,
                        );
                    }
                };
                let dim = Color {
                    a: 0.55,
                    ..Color::BLACK
                };
                let (right, low) = (r.x + r.width, r.y + r.height);
                fill(p.x, p.y, p.width, r.y - p.y, dim);
                fill(p.x, low, p.width, p.y + p.height - low, dim);
                fill(p.x, r.y, r.x - p.x, r.height, dim);
                fill(right, r.y, p.x + p.width - right, r.height, dim);
                let line = Color::WHITE;
                fill(r.x, r.y, r.width, 1.0, line);
                fill(r.x, low - 1.0, r.width, 1.0, line);
                fill(r.x, r.y, 1.0, r.height, line);
                fill(right - 1.0, r.y, 1.0, r.height, line);
                for hx in [r.x, r.x + r.width / 2.0, right] {
                    for hy in [r.y, r.y + r.height / 2.0, low] {
                        if hx != r.x + r.width / 2.0 || hy != r.y + r.height / 2.0 {
                            // Inside the frame: seen on a light window too.
                            let x = (hx - 5.0).clamp(r.x, (right - 10.0).max(r.x));
                            let y = (hy - 5.0).clamp(r.y, (low - 10.0).max(r.y));
                            fill(x, y, 10.0, 10.0, line);
                        }
                    }
                }
            });
        }
    }
}

/// What a press at `at` takes hold of.
fn grip(crop: [f32; 4], p: Rectangle, at: Point) -> Option<[bool; 4]> {
    let [x, y, w, h] = crop;
    let (l, t) = (p.x + x * p.width, p.y + y * p.height);
    let (r, b) = (l + w * p.width, t + h * p.height);
    let near = 14.0;
    if at.x < l - near || at.x > r + near || at.y < t - near || at.y > b + near {
        return None;
    }
    let edges = [
        (at.x - l).abs() <= near,
        (at.y - t).abs() <= near,
        (at.x - r).abs() <= near,
        (at.y - b).abs() <= near,
    ];
    Some(if edges == [false; 4] {
        [true; 4]
    } else {
        edges
    })
}

/// The crop after its `edges` moved by `dx`, `dy`; all four move it whole.
pub fn dragged([x, y, w, h]: [f32; 4], edges: [bool; 4], dx: f32, dy: f32) -> [f32; 4] {
    if edges == [true; 4] {
        return [
            (x + dx).clamp(0.0, 1.0 - w),
            (y + dy).clamp(0.0, 1.0 - h),
            w,
            h,
        ];
    }
    let least = 0.05;
    let (mut l, mut t, mut r, mut b) = (x, y, x + w, y + h);
    if edges[0] {
        l = (l + dx).clamp(0.0, r - least);
    }
    if edges[1] {
        t = (t + dy).clamp(0.0, b - least);
    }
    if edges[2] {
        r = (r + dx).clamp(l + least, 1.0);
    }
    if edges[3] {
        b = (b + dy).clamp(t + least, 1.0);
    }
    [l, t, r - l, b - t]
}

impl<'a, M: 'a> From<View<'a, M>> for Element<'a, M> {
    fn from(v: View<'a, M>) -> Self {
        Element::new(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_stays_inside() {
        let c = [0.0, 0.0, 1.0, 1.0];
        let out = dragged(c, [true, true, false, false], 0.25, 0.5);
        assert_eq!(out, [0.25, 0.5, 0.75, 0.5]);
        assert_eq!(dragged(out, [true; 4], 1.0, -1.0), [0.25, 0.0, 0.75, 0.5]);
    }
}
