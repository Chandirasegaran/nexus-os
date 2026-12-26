//! The top of the window: the sky's colours over two rows of hills, which stand
//! still, and the animated picture of the weather.
//!
//! The picture plays only while the window has the keyboard (a covered or hidden
//! window has not), and more slowly or not at all on a PC that needs long for a
//! frame.

use super::{color, icon::Kind, play::Film};
use crate::{
    look::{self, Look, Rgb},
    view::FADE,
};
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme,
    advanced::{
        Layout, Renderer as _, Shell, Widget,
        image::{FilterMethod, Handle, Image, Renderer as _},
        layout, renderer,
        widget::{Tree, tree},
    },
    mouse,
    time::Instant,
    window,
};
use std::{
    cell::RefCell,
    time::Duration,
};
use tiny_skia::{
    FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, SpreadMode, Transform,
};

/// The share of one core the picture may take.
const BUDGET: f32 = 0.06;
/// Seconds between two frames.
const PACE: f32 = 1.0 / 20.0;
/// A PC that would need longer than this between frames gets a still picture.
const SLOWEST: f32 = 0.6;
/// A picture that stands still because the PC was busy looks again after this long.
const AGAIN: f32 = 5.0;
pub struct Sky {
    pub to: Look,
    pub since: Instant,
    pub still: bool,
    /// The page under the sky; the near hill has its colour.
    pub floor: Color,
    /// Pixels to one point.
    pub scale: f32,
    pub height: f32,
}

/// The wait between frames when one takes `cost` seconds of processor time.
fn wait(base: f32, cost: f32) -> Option<f32> {
    let needed = cost / BUDGET;
    (needed <= SLOWEST).then(|| base.max(needed))
}

/// Seconds this thread has run.
fn spent() -> Option<f64> {
    let text = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let ns: u64 = text.split_whitespace().next()?.parse().ok()?;
    Some(ns as f64 / 1e9)
}

/// The sky painted for one weather at one size.
struct Painted {
    of: (Look, u32, u32, Color),
    back: Handle,
}

#[derive(Default)]
struct Backs {
    painted: RefCell<Option<Painted>>,
    /// The sky before this one, while the two fade.
    before: RefCell<Option<Handle>>,
}

impl<M> Widget<M, Theme, Renderer> for Sky {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Backs>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Backs::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(self.height))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let size = limits.resolve(Length::Fill, Length::Fixed(self.height), Size::ZERO);
        layout::Node::new(size)
    }

    fn update(
        &mut self,
        _: &mut Tree,
        event: &Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn iced::advanced::Clipboard,
        shell: &mut Shell<'_, M>,
        _: &Rectangle,
    ) {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return;
        };
        if !self.still && self.since.elapsed() < FADE {
            let at = *now + Duration::from_secs_f32(PACE);
            shell.request_redraw_at(window::RedrawRequest::At(at));
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<Backs>();
        let bounds = layout.bounds();
        let scale = self.scale;
        let (w, h) = (
            (bounds.width * scale) as u32,
            (bounds.height * scale) as u32,
        );
        if w == 0 || h == 0 {
            return;
        }
        let of = (self.to, w, h, self.floor);
        let mut painted = state.painted.borrow_mut();
        if painted.as_ref().is_none_or(|p| p.of != of) {
            let old = painted.take().filter(|p| (p.of.1, p.of.2) == (w, h));
            state.before.replace(old.map(|p| p.back));
            *painted = back(&of.0, of.3, w, h, scale).map(|map| Painted {
                of,
                back: handle(map),
            });
        }
        let Some(p) = painted.as_ref() else {
            return;
        };
        let share = if self.still {
            1.0
        } else {
            (self.since.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0)
        };
        let whole = Rectangle::new(
            bounds.position(),
            Size::new(w as f32 / scale, h as f32 / scale),
        );
        let put = |renderer: &mut Renderer, picture: &Handle, o: f32| {
            let image = Image::new(picture.clone())
                .filter_method(FilterMethod::Nearest)
                .opacity(o);
            renderer.draw_image(image, whole, bounds);
        };
        renderer.with_layer(bounds, |renderer| {
            match state.before.borrow().as_ref() {
                Some(before) if share < 1.0 => {
                    put(renderer, before, 1.0);
                    put(renderer, &p.back, share);
                }
                _ => put(renderer, &p.back, 1.0),
            }
        });
    }
}

impl<'a, M: 'a> From<Sky> for Element<'a, M> {
    fn from(sky: Sky) -> Self {
        Element::new(sky)
    }
}

/// The animated picture of the weather, a square.
pub struct Picture {
    pub kind: Kind,
    pub day: bool,
    pub still: bool,
    pub focused: bool,
    /// Pixels to one point.
    pub scale: f32,
    pub side: f32,
}

#[derive(Default)]
struct Reel {
    film: RefCell<Option<((Kind, bool), Film)>>,
    /// The last frame, and the moment and size it is of.
    shown: RefCell<Option<(f32, u32, Handle)>>,
    /// Seconds played so far.
    time: f32,
    last: Option<Instant>,
    spent: Option<f64>,
    /// Seconds of processor time a frame takes, smoothed.
    cost: f32,
    /// What `cost` was measured with.
    of: Option<(Kind, bool, u32)>,
}

impl Reel {
    /// Take note of a frame and say how long to wait for the next.
    fn frame(&mut self, picture: &Picture, now: Instant) -> Option<f32> {
        let dt = self
            .last
            .map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        self.last = Some(now);
        let before = self.spent;
        self.spent = spent();
        let of = Some((picture.kind, picture.day, picture.pixels()));
        if self.of != of {
            // Another picture is read in this frame: not what a frame costs.
            self.of = of;
            self.cost = 0.0;
            self.spent = None;
        }
        if picture.still || !picture.focused {
            self.spent = None;
            return None;
        }
        self.time += dt.min(0.25);
        if let (Some(a), Some(b)) = (before, self.spent) {
            let sample = ((b - a) as f32).clamp(0.0, 0.1);
            // After a long rest only the new measure counts: the PC may be idle now.
            let weight = if dt >= AGAIN * 0.9 { 1.0 } else { 0.15 };
            self.cost += (sample - self.cost) * weight;
        }
        Some(wait(PACE, self.cost).unwrap_or(AGAIN))
    }
}

impl Picture {
    fn pixels(&self) -> u32 {
        (self.side * self.scale).round().max(1.0) as u32
    }
}

impl<M> Widget<M, Theme, Renderer> for Picture {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Reel>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Reel::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.side), Length::Fixed(self.side))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.resolve(self.side, self.side, Size::ZERO))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn iced::advanced::Clipboard,
        shell: &mut Shell<'_, M>,
        _: &Rectangle,
    ) {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return;
        };
        let reel = tree.state.downcast_mut::<Reel>();
        if let Some(after) = reel.frame(self, *now) {
            let at = *now + Duration::from_secs_f32(after);
            shell.request_redraw_at(window::RedrawRequest::At(at));
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let reel = tree.state.downcast_ref::<Reel>();
        let bounds = layout.bounds();
        let side = self.pixels();
        // The moment a still picture shows: everything can be seen then.
        let t = if self.still { 2.2 } else { reel.time };
        let mut film = reel.film.borrow_mut();
        let of = (self.kind, self.day);
        let new = film.as_ref().is_none_or(|f| f.0 != of);
        if new {
            *film = Some((of, Film::new(self.kind, self.day)));
        }
        let mut shown = reel.shown.borrow_mut();
        if new || shown.as_ref().is_none_or(|s| (s.0, s.1) != (t, side)) {
            let frame = film.as_ref().and_then(|f| f.1.frame(t, side));
            *shown = frame.map(|f| (t, side, f));
        }
        if let Some((.., frame)) = shown.as_ref() {
            let at = Point::new(bounds.x.round(), bounds.y.round());
            let size = Size::new(side as f32 / self.scale, side as f32 / self.scale);
            let image = Image::new(frame.clone()).filter_method(FilterMethod::Nearest);
            renderer.draw_image(image, Rectangle::new(at, size), bounds);
        }
    }
}

impl<'a, M: 'a> From<Picture> for Element<'a, M> {
    fn from(picture: Picture) -> Self {
        Element::new(picture)
    }
}

fn ink(c: impl Into<Rgb>, alpha: f32) -> tiny_skia::Color {
    let c = color(c, alpha);
    tiny_skia::Color::from_rgba(c.r, c.g, c.b, c.a).unwrap_or(tiny_skia::Color::TRANSPARENT)
}

fn flat(c: impl Into<Rgb>, alpha: f32) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(ink(c, alpha));
    paint.anti_alias = true;
    paint
}

fn fill(map: &mut Pixmap, scale: f32, path: Option<Path>, paint: &Paint) {
    if let Some(path) = path {
        let by = Transform::from_scale(scale, scale);
        map.fill_path(&path, paint, FillRule::Winding, by, None);
    }
}

/// The picture as iced wants it.
fn handle(map: Pixmap) -> Handle {
    let (w, h) = (map.width(), map.height());
    let mut data = Vec::with_capacity(map.data().len());
    for p in map.pixels() {
        let c = p.demultiply();
        data.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Handle::from_rgba(w, h, data)
}

/// Full behind the words, then away in small steps so that no edge shows.
const SCRIM_STOPS: [(f32, f32); 7] = [
    (0.0, 1.0),
    (0.45, 1.0),
    (0.56, 0.85),
    (0.67, 0.6),
    (0.78, 0.33),
    (0.89, 0.11),
    (1.0, 0.0),
];

fn gradient(to: (f32, f32), stops: Vec<GradientStop>) -> Option<Paint<'static>> {
    let shader = LinearGradient::new(
        tiny_skia::Point::from_xy(0.0, 0.0),
        tiny_skia::Point::from_xy(to.0, to.1),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    Some(Paint {
        shader,
        ..Paint::default()
    })
}

/// The colours, the shade behind the words, and the hills.
fn back(sky: &Look, floor: Color, w: u32, h: u32, scale: f32) -> Option<Pixmap> {
    let mut map = Pixmap::new(w, h)?;
    let (w, h) = (w as f32 / scale, h as f32 / scale);
    let all = || tiny_skia::Rect::from_xywh(0.0, 0.0, w, h).map(PathBuilder::from_rect);
    let colours = vec![
        GradientStop::new(0.0, ink(sky.top, 1.0)),
        GradientStop::new(0.85, ink(sky.bottom, 1.0)),
    ];
    fill(&mut map, scale, all(), &gradient((0.0, h), colours)?);
    let stops = SCRIM_STOPS
        .iter()
        .map(|(at, share)| GradientStop::new(*at, ink(look::SCRIM, look::SCRIM_ALPHA * share)))
        .collect();
    fill(&mut map, scale, all(), &gradient(((w * 0.82).max(600.0), 0.0), stops)?);
    let floor = Rgb(floor.r, floor.g, floor.b);
    fill(&mut map, scale, ridge(w, h, [0.86, 0.76, 0.87, 0.81]), &flat(sky.hill, 1.0));
    fill(&mut map, scale, ridge(w, h, [0.91, 0.98, 0.91, 0.95]), &flat(floor, 1.0));
    Some(map)
}

fn ridge(w: f32, h: f32, ys: [f32; 4]) -> Option<Path> {
    let mut b = PathBuilder::new();
    b.move_to(0.0, h * ys[0]);
    b.cubic_to(w * 0.22, h * ys[1], w * 0.38, h * ys[2], w * 0.56, h * ys[2]);
    b.cubic_to(w * 0.74, h * ys[2], w * 0.84, h * ys[1], w, h * ys[3]);
    b.line_to(w, h);
    b.line_to(0.0, h);
    b.close();
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rain() -> Picture {
        Picture {
            kind: Kind::Rain,
            day: true,
            still: false,
            focused: true,
            scale: 1.0,
            side: 100.0,
        }
    }

    #[test]
    fn a_slow_pc_gets_fewer_frames_and_then_none() {
        assert_eq!(wait(PACE, 0.001), Some(PACE));
        // 12 ms a frame: 6 % of a core is five frames a second.
        assert!(wait(PACE, 0.012).is_some_and(|s| (s - 0.2).abs() < 0.001));
        assert_eq!(wait(PACE, 0.05), None);
    }

    #[test]
    fn a_picture_stopped_by_a_busy_pc_moves_again_by_itself() {
        let start = Instant::now();
        let mut reel = Reel::default();
        reel.frame(&rain(), start);
        reel.frame(&rain(), start);
        reel.cost = 0.09;
        assert_eq!(reel.frame(&rain(), start), Some(AGAIN));
        let later = start + Duration::from_secs_f32(AGAIN);
        assert!(reel.frame(&rain(), later).is_some_and(|s| s < SLOWEST));
    }

    #[test]
    fn it_moves_only_with_the_keyboard() {
        let mut picture = rain();
        picture.focused = false;
        let mut reel = Reel::default();
        assert_eq!(reel.frame(&picture, Instant::now()), None);
        picture.focused = true;
        assert!(reel.frame(&picture, Instant::now()).is_some());
        picture.still = true;
        assert_eq!(reel.frame(&picture, Instant::now()), None);
    }
}
