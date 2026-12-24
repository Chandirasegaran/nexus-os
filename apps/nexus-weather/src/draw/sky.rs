//! The living sky: sun or moon at its height, drifting clouds, rain, snow,
//! fog, stars, soft lightning and two rows of hills.

use super::{Clock, color, scatter};
use crate::{
    look::{self, Look},
    view::FADE,
};
use iced::{
    Color, Event, Point, Rectangle, Renderer, Size, Theme, mouse,
    time::Instant,
    widget::canvas::{self, Action, Frame, Geometry, Path, Stroke, gradient},
};
use std::f32::consts::{PI, TAU};

pub struct Sky {
    pub from: Look,
    pub to: Look,
    pub since: Instant,
    pub still: bool,
    /// The page under the sky; the near hill has its colour.
    pub floor: Color,
}

impl Sky {
    fn share(&self) -> f32 {
        if self.still {
            return 1.0;
        }
        (self.since.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0)
    }
}

impl<M> canvas::Program<M> for Sky {
    type State = Clock;

    fn update(
        &self,
        clock: &mut Clock,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<Action<M>> {
        clock.tick(event, !self.still)
    }

    fn draw(
        &self,
        clock: &Clock,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let sky = look::mix(&self.from, &self.to, self.share());
        let t = clock.seconds(self.still);
        let mut frame = Frame::new(renderer, bounds.size());
        backdrop(&mut frame, &sky);
        stars(&mut frame, &sky, t);
        sun(&mut frame, &sky);
        moon(&mut frame, &sky);
        clouds(&mut frame, &sky, t);
        if !self.still {
            lightning(&mut frame, &sky, t);
        }
        fog(&mut frame, &sky, t);
        rain(&mut frame, &sky, t);
        snow(&mut frame, &sky, t);
        scrim(&mut frame);
        hills(&mut frame, &sky, self.floor);
        vec![frame.into_geometry()]
    }
}

fn all(frame: &Frame) -> Path {
    Path::rectangle(Point::ORIGIN, frame.size())
}

fn backdrop(frame: &mut Frame, sky: &Look) {
    let h = frame.height();
    let fill = gradient::Linear::new(Point::ORIGIN, Point::new(0.0, h))
        .add_stop(0.0, color(sky.top, 1.0))
        .add_stop(0.85, color(sky.bottom, 1.0));
    let area = all(frame);
    frame.fill(&area, fill);
}

fn stars(frame: &mut Frame, sky: &Look, t: f32) {
    if sky.stars < 0.02 {
        return;
    }
    let (w, h) = (frame.width(), frame.height());
    for i in 0..70 {
        let at = Point::new(scatter(i, 1) * w, scatter(i, 2) * h * 0.66);
        let twinkle = 0.7 + 0.3 * (t * (0.6 + scatter(i, 3)) + scatter(i, 4) * TAU).sin();
        let size = 0.6 + scatter(i, 5);
        frame.fill(
            &Path::circle(at, size),
            color(look::STAR, sky.stars * twinkle * 0.9),
        );
    }
}

fn sun(frame: &mut Frame, sky: &Look) {
    let [x, y, seen] = sky.sun;
    if seen < 0.02 {
        return;
    }
    let at = Point::new(x * frame.width(), y * frame.height());
    let tint = look::SUN.mix(look::SUN_LOW, sky.low_sun);
    for i in 0..14 {
        let radius = 25.0 + 5.0 * i as f32;
        let alpha = 0.075 * (1.0 - i as f32 / 14.0);
        frame.fill(&Path::circle(at, radius), color(tint, seen * alpha));
    }
    frame.fill(&Path::circle(at, 23.0), color(tint, seen));
}

/// The lit part of a disc: `phase` 0 is new, 0.5 full.
pub fn crescent(at: Point, r: f32, phase: f32) -> Path {
    let edge = (phase * TAU).cos();
    let side = if phase < 0.5 { 1.0 } else { -1.0 };
    let point = |step: u32, x: f32| {
        let a = -PI / 2.0 + PI * step as f32 / 20.0;
        Point::new(at.x + side * r * a.cos() * x, at.y + r * a.sin())
    };
    Path::new(|b| {
        b.move_to(point(0, 1.0));
        for i in 1..=20 {
            b.line_to(point(i, 1.0));
        }
        for i in (0..=20).rev() {
            b.line_to(point(i, edge));
        }
        b.close();
    })
}

fn moon(frame: &mut Frame, sky: &Look) {
    let [x, y, seen] = sky.moon;
    if seen < 0.02 {
        return;
    }
    let at = Point::new(x * frame.width(), y * frame.height());
    frame.fill(&Path::circle(at, 34.0), color(look::MOON, seen * 0.06));
    frame.fill(&Path::circle(at, 17.0), color(look::MOON, seen * 0.14));
    frame.fill(&crescent(at, 17.0, sky.phase), color(look::MOON, seen));
}

/// One cloud: puffs on a flat base, filled as one shape.
fn puffs(at: Point, s: f32) -> Path {
    Path::new(|b| {
        b.circle(Point::new(at.x - 34.0 * s, at.y + 4.0 * s), 20.0 * s);
        b.circle(Point::new(at.x - 6.0 * s, at.y - 10.0 * s), 30.0 * s);
        b.circle(Point::new(at.x + 26.0 * s, at.y - 2.0 * s), 24.0 * s);
        b.circle(Point::new(at.x + 50.0 * s, at.y + 8.0 * s), 16.0 * s);
        b.rectangle(
            Point::new(at.x - 34.0 * s, at.y + 4.0 * s),
            Size::new(84.0 * s, 20.0 * s),
        );
    })
}

fn clouds(frame: &mut Frame, sky: &Look, t: f32) {
    let (w, h) = (frame.width(), frame.height());
    let count = (sky.cloud * 11.0 * (w / 800.0).clamp(0.7, 1.6)).round() as u32;
    let lane = w + 260.0;
    for i in 0..count {
        let near = scatter(i, 13);
        let start = (i as f32 * 0.618 + scatter(i, 11) * 0.2).fract() * lane;
        let x = (start + sky.drift * t * (0.5 + near)).rem_euclid(lane) - 130.0;
        let y = 24.0 + scatter(i, 12) * h * (0.16 + 0.26 * sky.cloud);
        let s = 0.6 + near * 0.8;
        let strength = 0.6 + 0.4 * sky.cloud;
        let strength = strength * (1.0 - 0.6 * sky.fog);
        for (scale, alpha) in [
            (1.24, 0.04),
            (1.16, 0.05),
            (1.08, 0.07),
            (1.0, 0.11),
            (0.9, 0.11),
            (0.76, 0.07),
        ] {
            frame.fill(
                &puffs(Point::new(x, y), s * scale),
                color(sky.cloud_ink, alpha * strength),
            );
        }
    }
}

/// A slow glow now and then: it rises and falls over two thirds of a second.
fn lightning(frame: &mut Frame, sky: &Look, t: f32) {
    let p = (t % 7.0) / 0.66;
    if sky.storm > 0.0 && p < 1.0 {
        let alpha = (p * PI).sin() * look::FLASH_ALPHA * sky.storm;
        let area = all(frame);
        frame.fill(&area, color(look::FLASH, alpha));
    }
}

fn fog(frame: &mut Frame, sky: &Look, t: f32) {
    if sky.fog < 0.02 {
        return;
    }
    let (w, h) = (frame.width(), frame.height());
    for i in 0..5 {
        let y = h * (0.20 + 0.14 * i as f32);
        let sway = (t * (0.08 + 0.03 * i as f32) + i as f32 * 1.7).sin() * w * 0.12;
        for (grow, alpha) in [(16.0, 0.12), (10.0, 0.14), (5.0, 0.16), (0.0, 0.2)] {
            let band = Path::rounded_rectangle(
                Point::new(-w * 0.2 + sway - grow, y - grow),
                Size::new(w * 1.3 + 2.0 * grow, h * 0.09 + 2.0 * grow),
                (h * 0.045 + grow).into(),
            );
            frame.fill(&band, color(look::FOG, alpha * look::FOG_ALPHA * sky.fog));
        }
    }
}

fn rain(frame: &mut Frame, sky: &Look, t: f32) {
    if sky.rain < 0.02 {
        return;
    }
    let (w, h) = (frame.width(), frame.height());
    let count = (sky.rain * 170.0 * w / 800.0) as u32;
    let slant = (sky.drift / 160.0).clamp(-0.45, 0.45);
    let long = 9.0 + 9.0 * sky.rain;
    let drops = Path::new(|b| {
        for i in 0..count {
            let speed = 380.0 + 220.0 * scatter(i, 23);
            let y = (scatter(i, 22) * h + speed * t).rem_euclid(h + long);
            let x = (scatter(i, 21) * w + slant * speed * t).rem_euclid(w);
            b.move_to(Point::new(x, y));
            b.line_to(Point::new(x - slant * long, y - long));
        }
    });
    let stroke = Stroke::default()
        .with_color(color(look::RAIN, 0.55))
        .with_width(1.3);
    frame.stroke(&drops, stroke);
}

fn snow(frame: &mut Frame, sky: &Look, t: f32) {
    if sky.snow < 0.02 {
        return;
    }
    let (w, h) = (frame.width(), frame.height());
    let count = (sky.snow * 150.0 * w / 800.0) as u32;
    let flakes = Path::new(|b| {
        for i in 0..count {
            let speed = 22.0 + 40.0 * scatter(i, 33);
            let y = (scatter(i, 32) * h + speed * t).rem_euclid(h);
            let sway = (t * 0.9 + scatter(i, 34) * TAU).sin() * 9.0;
            let x = (scatter(i, 31) * w + sky.drift * 0.6 * t + sway).rem_euclid(w);
            b.circle(Point::new(x, y), 1.0 + 1.8 * scatter(i, 35));
        }
    });
    frame.fill(&flakes, color(look::SNOW, 0.85));
}

/// Shade behind the words, on the left.
fn scrim(frame: &mut Frame) {
    let end = (frame.width() * 0.82).max(600.0);
    // Full behind the words, then away in small steps so that no edge shows.
    let mut fill = gradient::Linear::new(Point::ORIGIN, Point::new(end, 0.0));
    for (at, share) in [
        (0.0, 1.0),
        (0.45, 1.0),
        (0.56, 0.85),
        (0.67, 0.6),
        (0.78, 0.33),
        (0.89, 0.11),
        (1.0, 0.0),
    ] {
        fill = fill.add_stop(at, color(look::SCRIM, look::SCRIM_ALPHA * share));
    }
    let area = all(frame);
    frame.fill(&area, fill);
}

fn ridge(w: f32, h: f32, ys: [f32; 4]) -> Path {
    Path::new(|b| {
        b.move_to(Point::new(0.0, h * ys[0]));
        b.bezier_curve_to(
            Point::new(w * 0.22, h * ys[1]),
            Point::new(w * 0.38, h * ys[2]),
            Point::new(w * 0.56, h * ys[2]),
        );
        b.bezier_curve_to(
            Point::new(w * 0.74, h * ys[2]),
            Point::new(w * 0.84, h * ys[1]),
            Point::new(w, h * ys[3]),
        );
        b.line_to(Point::new(w, h));
        b.line_to(Point::new(0.0, h));
        b.close();
    })
}

fn hills(frame: &mut Frame, sky: &Look, floor: Color) {
    let (w, h) = (frame.width(), frame.height());
    frame.fill(&ridge(w, h, [0.86, 0.76, 0.87, 0.81]), color(sky.hill, 1.0));
    frame.fill(&ridge(w, h, [0.91, 0.98, 0.91, 0.95]), floor);
}
