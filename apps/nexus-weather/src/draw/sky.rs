//! The living sky: sun or moon at its height, drifting clouds, rain, snow,
//! fog, stars, soft lightning and two rows of hills.
//!
//! It is painted on the CPU, so it is painted once. The part that never moves
//! is one opaque picture, which the renderer copies row by row; clouds, rain
//! and snow are small pictures moved over it. It moves only while the
//! window has the keyboard (a covered or hidden window has not), at a low rate,
//! and more slowly or not at all on a PC that needs long for a frame.

use super::{color, scatter};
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
    f32::consts::{PI, TAU},
    time::Duration,
};
use tiny_skia::{
    FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, SpreadMode, Stroke,
    Transform,
};

/// The share of one core the sky may take.
const BUDGET: f32 = 0.04;
/// A PC that would need longer than this between frames gets a still sky.
const SLOWEST: f32 = 0.6;
/// A sky that stands still because the PC was busy looks again after this long.
const AGAIN: f32 = 5.0;
/// The side of the repeating picture of rain or snow.
const TILE: u32 = 320;
/// Sprites of rain are drawn over the words, so they are weaker than the sky.
const FALL_ALPHA: f32 = 0.6;

pub struct Sky {
    pub from: Look,
    pub to: Look,
    pub since: Instant,
    pub still: bool,
    pub focused: bool,
    /// The page under the sky; the near hill has its colour.
    pub floor: Color,
    /// Pixels to one point.
    pub scale: f32,
    pub height: f32,
}

/// How long to the next frame of this sky; `None` when nothing in it moves.
fn pace(sky: &Look) -> Option<f32> {
    if sky.rain >= 0.02 || sky.snow >= 0.02 || sky.storm > 0.0 {
        Some(1.0 / 15.0)
    } else if sky.cloud >= 0.02 {
        Some(1.0 / 8.0)
    } else {
        None
    }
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

struct Cloud {
    picture: Handle,
    size: Size,
    start: f32,
    y: f32,
    near: f32,
}

/// Everything painted for one sky at one size.
struct Painted {
    of: (Look, u32, u32, Color),
    back: Handle,
    clouds: Vec<Cloud>,
    rain: Option<Handle>,
    snow: Option<Handle>,
    flash: Option<Handle>,
}

#[derive(Default)]
struct State {
    painted: RefCell<Option<Painted>>,
    /// The sky before this one, while the two fade.
    before: RefCell<Option<Handle>>,
    /// Seconds of movement so far.
    time: f32,
    last: Option<Instant>,
    spent: Option<f64>,
    /// Seconds of processor time a frame takes, smoothed.
    cost: f32,
    /// What `cost` was measured with.
    for_sky: Option<(Look, u32)>,
}

impl State {
    /// Take note of a frame and say how long to wait for the next.
    fn frame(&mut self, sky: &Sky, width: u32, now: Instant) -> Option<f32> {
        let dt = self
            .last
            .map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        self.last = Some(now);
        let before = self.spent;
        self.spent = spent();
        if self.for_sky != Some((sky.to, width)) {
            // A new sky is painted in this frame: not what a frame costs.
            self.for_sky = Some((sky.to, width));
            self.cost = 0.0;
            self.spent = None;
        }
        if sky.still || !sky.focused {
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
        if sky.since.elapsed() < FADE {
            return Some(1.0 / 20.0);
        }
        Some(wait(pace(&sky.to)?, self.cost).unwrap_or(AGAIN))
    }
}

impl<M> Widget<M, Theme, Renderer> for Sky {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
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
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn iced::advanced::Clipboard,
        shell: &mut Shell<'_, M>,
        _: &Rectangle,
    ) {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return;
        };
        let state = tree.state.downcast_mut::<State>();
        let width = (layout.bounds().width * self.scale) as u32;
        if let Some(after) = state.frame(self, width, *now) {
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
        let state = tree.state.downcast_ref::<State>();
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
            *painted = paint(of, scale);
        }
        let Some(p) = painted.as_ref() else {
            return;
        };
        let sky = &self.to;
        let share = if self.still {
            1.0
        } else {
            (self.since.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0)
        };
        // The moment a still picture shows.
        let t = if self.still { 3.0 } else { state.time };
        let (width, height) = (w as f32 / scale, h as f32 / scale);
        let origin = bounds.position();
        let put = |renderer: &mut Renderer, picture: &Handle, at: (f32, f32), size: Size, o: f32| {
            let image = Image::new(picture.clone())
                .filter_method(FilterMethod::Nearest)
                .opacity(o);
            let to = Rectangle::new(
                Point::new(origin.x + at.0.round(), origin.y + at.1.round()),
                size,
            );
            renderer.draw_image(image, to, bounds);
        };
        let whole = Size::new(width, height);
        renderer.with_layer(bounds, |renderer| {
            match state.before.borrow().as_ref() {
                Some(before) if share < 1.0 => {
                    put(renderer, before, (0.0, 0.0), whole, 1.0);
                    put(renderer, &p.back, (0.0, 0.0), whole, share);
                }
                _ => put(renderer, &p.back, (0.0, 0.0), whole, 1.0),
            }
            let lane = width + 260.0;
            for cloud in &p.clouds {
                let x = (cloud.start * lane + sky.drift * t * (0.5 + cloud.near)).rem_euclid(lane)
                    - 130.0;
                let at = (x - cloud.size.width * 0.47, cloud.y - cloud.size.height * 0.56);
                let shade = 1.0 - look::CLOUD_HIDDEN * scrim_at(x, width);
                put(renderer, &cloud.picture, at, cloud.size, shade);
            }
            if let Some(flash) = &p.flash {
                // A slow glow now and then, up and down in two thirds of a second.
                let rise = (t % 7.0) / 0.66;
                if !self.still && rise < 1.0 {
                    put(renderer, flash, (0.0, 0.0), whole, (rise * PI).sin());
                }
            }
        });
        // Rain and snow end at the near hill.
        let above = Rectangle::new(
            origin,
            Size::new(bounds.width, (height * 0.9).floor()),
        );
        let slant = (sky.drift / 160.0).clamp(-0.45, 0.45);
        for (picture, speed, lean) in [
            (&p.rain, 480.0, slant * 480.0),
            (&p.snow, 40.0, sky.drift * 0.6),
        ] {
            let Some(picture) = picture else { continue };
            let side = TILE as f32 / scale;
            let (dx, dy) = ((lean * t).rem_euclid(side), (speed * t).rem_euclid(side));
            renderer.with_layer(above, |renderer| {
                let mut y = dy - side;
                while y < above.height {
                    let mut x = dx - side;
                    while x < width {
                        put(renderer, picture, (x, y), Size::new(side, side), 1.0);
                        x += side;
                    }
                    y += side;
                }
            });
        }
    }
}

impl<'a, M: 'a> From<Sky> for Element<'a, M> {
    fn from(sky: Sky) -> Self {
        Element::new(sky)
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

fn circle(x: f32, y: f32, r: f32) -> Option<Path> {
    PathBuilder::from_circle(x, y, r)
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

/// A picture of `w` by `h` points.
fn map(w: f32, h: f32, scale: f32) -> Option<Pixmap> {
    Pixmap::new(
        (w * scale).round().max(1.0) as u32,
        (h * scale).round().max(1.0) as u32,
    )
}

/// How much of the shade behind the words lies at `x`, 0 to 1.
fn scrim_at(x: f32, width: f32) -> f32 {
    let share = x / (width * 0.82).max(600.0);
    let stops = SCRIM_STOPS;
    let next = stops.iter().position(|s| s.0 >= share);
    match next {
        Some(0) => 1.0,
        Some(i) => {
            let (a, b) = (stops[i - 1], stops[i]);
            a.1 + (b.1 - a.1) * (share - a.0) / (b.0 - a.0)
        }
        None => 0.0,
    }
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

/// What stands still: the colours, stars, sun, moon, shade and hills.
fn back(sky: &Look, floor: Color, w: u32, h: u32, scale: f32) -> Option<Pixmap> {
    let mut map = Pixmap::new(w, h)?;
    let (w, h) = (w as f32 / scale, h as f32 / scale);
    let all = || tiny_skia::Rect::from_xywh(0.0, 0.0, w, h).map(PathBuilder::from_rect);
    let colours = vec![
        GradientStop::new(0.0, ink(sky.top, 1.0)),
        GradientStop::new(0.85, ink(sky.bottom, 1.0)),
    ];
    fill(&mut map, scale, all(), &gradient((0.0, h), colours)?);
    if sky.stars >= 0.02 {
        for i in 0..70 {
            let at = (scatter(i, 1) * w, scatter(i, 2) * h * 0.66);
            let bright = 0.5 + 0.5 * scatter(i, 3);
            let paint = flat(look::STAR, sky.stars * bright * 0.9);
            fill(&mut map, scale, circle(at.0, at.1, 0.6 + scatter(i, 5)), &paint);
        }
    }
    let [x, y, seen] = sky.sun;
    if seen >= 0.02 {
        let (x, y) = (x * w, y * h);
        let tint = look::SUN.mix(look::SUN_LOW, sky.low_sun);
        for i in 0..14 {
            let alpha = 0.075 * (1.0 - i as f32 / 14.0);
            let paint = flat(tint, seen * alpha);
            fill(&mut map, scale, circle(x, y, 25.0 + 5.0 * i as f32), &paint);
        }
        fill(&mut map, scale, circle(x, y, 23.0), &flat(tint, seen));
    }
    let [x, y, seen] = sky.moon;
    if seen >= 0.02 {
        let (x, y) = (x * w, y * h);
        for (r, alpha) in [(34.0, 0.06), (17.0, 0.14)] {
            fill(&mut map, scale, circle(x, y, r), &flat(look::MOON, seen * alpha));
        }
        fill(&mut map, scale, crescent(x, y, 17.0, sky.phase), &flat(look::MOON, seen));
    }
    if sky.fog >= 0.02 {
        fog(&mut map, (w, h), sky.fog, scale);
    }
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

/// The lit part of the moon's disc: `phase` 0 is new, 0.5 full.
fn crescent(x: f32, y: f32, r: f32, phase: f32) -> Option<Path> {
    let edge = (phase * TAU).cos();
    let side = if phase < 0.5 { 1.0 } else { -1.0 };
    let point = |step: u32, wide: f32| {
        let a = -PI / 2.0 + PI * step as f32 / 20.0;
        (x + side * r * a.cos() * wide, y + r * a.sin())
    };
    let mut b = PathBuilder::new();
    let (px, py) = point(0, 1.0);
    b.move_to(px, py);
    for i in 1..=20 {
        let (px, py) = point(i, 1.0);
        b.line_to(px, py);
    }
    for i in (0..=20).rev() {
        let (px, py) = point(i, edge);
        b.line_to(px, py);
    }
    b.close();
    b.finish()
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

/// One cloud: puffs on a flat base, filled as one shape, softened by drawing it
/// at several sizes.
fn cloud(tint: impl Into<Rgb> + Copy, s: f32, strength: f32, scale: f32) -> Option<(Handle, Size)> {
    let size = Size::new((156.0 * s).ceil(), (92.0 * s).ceil());
    let mut map = map(size.width, size.height, scale)?;
    let at = (size.width * 0.47, size.height * 0.56);
    for (grow, alpha) in [
        (1.24, 0.04),
        (1.16, 0.05),
        (1.08, 0.07),
        (1.0, 0.11),
        (0.9, 0.11),
        (0.76, 0.07),
    ] {
        let s = s * grow;
        let mut b = PathBuilder::new();
        b.push_circle(at.0 - 34.0 * s, at.1 + 4.0 * s, 20.0 * s);
        b.push_circle(at.0 - 6.0 * s, at.1 - 10.0 * s, 30.0 * s);
        b.push_circle(at.0 + 26.0 * s, at.1 - 2.0 * s, 24.0 * s);
        b.push_circle(at.0 + 50.0 * s, at.1 + 8.0 * s, 16.0 * s);
        if let Some(base) =
            tiny_skia::Rect::from_xywh(at.0 - 34.0 * s, at.1 + 4.0 * s, 84.0 * s, 20.0 * s)
        {
            b.push_rect(base);
        }
        fill(&mut map, scale, b.finish(), &flat(tint, alpha * strength));
    }
    let size = Size::new(map.width() as f32 / scale, map.height() as f32 / scale);
    Some((handle(map), size))
}

/// Bands of fog, painted under the shade: they stand still.
fn fog(map: &mut Pixmap, (w, h): (f32, f32), strength: f32, scale: f32) {
    for i in 0..5 {
        let y = h * (0.20 + 0.14 * i as f32);
        let sway = (i as f32 * 1.7).sin() * w * 0.12;
        for (grow, alpha) in [(16.0, 0.12), (10.0, 0.14), (5.0, 0.16), (0.0, 0.2)] {
            let band = tiny_skia::Rect::from_xywh(
                -w * 0.2 + sway - grow,
                y - grow,
                w * 1.3 + 2.0 * grow,
                h * 0.09 + 2.0 * grow,
            )
            .and_then(|r| rounded(r, h * 0.045 + grow));
            let paint = flat(look::FOG, alpha * look::FOG_ALPHA * strength);
            fill(map, scale, band, &paint);
        }
    }
}

fn rounded(r: tiny_skia::Rect, by: f32) -> Option<Path> {
    let by = by.min(r.width() / 2.0).min(r.height() / 2.0);
    let (l, t, right, bottom) = (r.left(), r.top(), r.right(), r.bottom());
    let mut b = PathBuilder::new();
    b.move_to(l + by, t);
    b.line_to(right - by, t);
    b.quad_to(right, t, right, t + by);
    b.line_to(right, bottom - by);
    b.quad_to(right, bottom, right - by, bottom);
    b.line_to(l + by, bottom);
    b.quad_to(l, bottom, l, bottom - by);
    b.line_to(l, t + by);
    b.quad_to(l, t, l + by, t);
    b.close();
    b.finish()
}

/// Rain or snow that repeats in both directions: what runs over one edge is
/// painted again at the other.
fn rain_tile(amount: f32, slant: f32, scale: f32) -> Option<Handle> {
    let mut map = Pixmap::new(TILE, TILE)?;
    let side = TILE as f32 / scale;
    let long = 9.0 + 9.0 * amount;
    let mut b = PathBuilder::new();
    for i in 0..(amount * side * side * 170.0 / (800.0 * 320.0)) as u32 {
        let (x, y) = (scatter(i, 21) * side, scatter(i, 22) * side);
        for (dx, dy) in [(0.0, 0.0), (side, 0.0), (-side, 0.0), (0.0, side), (side, side), (-side, side)] {
            b.move_to(x + dx, y + dy);
            b.line_to(x + dx - slant * long, y + dy - long);
        }
    }
    let stroke = Stroke {
        width: 1.3,
        ..Stroke::default()
    };
    let paint = flat(look::RAIN, 0.55 * FALL_ALPHA);
    let by = Transform::from_scale(scale, scale);
    map.stroke_path(&b.finish()?, &paint, &stroke, by, None);
    Some(handle(map))
}

fn snow_tile(amount: f32, scale: f32) -> Option<Handle> {
    let mut map = Pixmap::new(TILE, TILE)?;
    let side = TILE as f32 / scale;
    let mut b = PathBuilder::new();
    for i in 0..(amount * side * side * 150.0 / (800.0 * 320.0)) as u32 {
        let (x, y) = (scatter(i, 31) * side, scatter(i, 32) * side);
        let r = 1.0 + 1.8 * scatter(i, 35);
        for dx in [0.0, side, -side] {
            for dy in [0.0, side, -side] {
                b.push_circle(x + dx, y + dy, r);
            }
        }
    }
    fill(&mut map, scale, b.finish(), &flat(look::SNOW, 0.85 * FALL_ALPHA));
    Some(handle(map))
}

fn paint(of: (Look, u32, u32, Color), scale: f32) -> Option<Painted> {
    let (sky, w, h, floor) = of;
    let back = handle(back(&sky, floor, w, h, scale)?);
    let (w, h) = (w as f32 / scale, h as f32 / scale);
    let count = (sky.cloud * 11.0 * (w / 800.0).clamp(0.7, 1.6)).round() as u32;
    let strength = (0.6 + 0.4 * sky.cloud) * (1.0 - 0.6 * sky.fog);
    let clouds = (0..count)
        .filter_map(|i| {
            let near = scatter(i, 13);
            let (picture, size) = cloud(sky.cloud_ink, 0.6 + near * 0.8, strength, scale)?;
            Some(Cloud {
                picture,
                size,
                start: (i as f32 * 0.618 + scatter(i, 11) * 0.2).fract(),
                y: 24.0 + scatter(i, 12) * h * (0.16 + 0.26 * sky.cloud),
                near,
            })
        })
        .collect();
    let slant = (sky.drift / 160.0).clamp(-0.45, 0.45);
    let flash = (sky.storm > 0.0)
        .then(|| {
            let mut map = map(w, h, scale)?;
            // Over the shade too, so weaker.
            map.fill(ink(look::FLASH, look::FLASH_ALPHA * 0.5 * sky.storm));
            Some(handle(map))
        })
        .flatten();
    Some(Painted {
        of,
        back,
        clouds,
        rain: (sky.rain >= 0.02)
            .then(|| rain_tile(sky.rain, slant, scale))
            .flatten(),
        snow: (sky.snow >= 0.02)
            .then(|| snow_tile(sky.snow, scale))
            .flatten(),
        flash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_pc_gets_fewer_frames_and_then_none() {
        let rain = 1.0 / 15.0;
        assert_eq!(wait(rain, 0.001), Some(rain));
        // 8 ms a frame: 4 % of a core is five frames a second.
        assert!(wait(rain, 0.008).is_some_and(|s| (s - 0.2).abs() < 0.001));
        assert_eq!(wait(rain, 0.05), None);
    }

    #[test]
    fn a_sky_stopped_by_a_busy_pc_moves_again_by_itself() {
        let rain = Look {
            rain: 1.0,
            ..Look::default()
        };
        let sky = Sky {
            from: rain,
            to: rain,
            since: Instant::now() - Duration::from_secs(60),
            still: false,
            focused: true,
            floor: Color::BLACK,
            scale: 1.0,
            height: 100.0,
        };
        let start = Instant::now();
        let mut state = State::default();
        state.frame(&sky, 10, start);
        state.frame(&sky, 10, start);
        state.cost = 0.09;
        let after = state.frame(&sky, 10, start).expect("it looks again");
        assert_eq!(after, AGAIN);
        let later = start + Duration::from_secs_f32(AGAIN);
        assert!(state.frame(&sky, 10, later).is_some_and(|s| s < SLOWEST));
    }

    #[test]
    fn a_clear_sky_asks_for_no_frames() {
        assert_eq!(pace(&Look::default()), None);
        let cloudy = Look {
            cloud: 0.5,
            ..Look::default()
        };
        assert_eq!(pace(&cloudy), Some(0.125));
    }

    #[test]
    fn it_moves_only_with_the_keyboard() {
        let mut sky = Sky {
            from: Look::default(),
            to: Look {
                rain: 1.0,
                ..Look::default()
            },
            since: Instant::now() - FADE - FADE,
            still: false,
            focused: false,
            floor: Color::BLACK,
            scale: 1.0,
            height: 300.0,
        };
        let mut state = State::default();
        assert_eq!(state.frame(&sky, 800, Instant::now()), None);
        sky.focused = true;
        assert!(state.frame(&sky, 800, Instant::now()).is_some());
        sky.still = true;
        assert_eq!(state.frame(&sky, 800, Instant::now()), None);
    }

    #[test]
    fn the_shade_is_full_on_the_left_and_gone_on_the_right() {
        assert_eq!(scrim_at(0.0, 1000.0), 1.0);
        assert_eq!(scrim_at(2000.0, 1000.0), 0.0);
    }
}
