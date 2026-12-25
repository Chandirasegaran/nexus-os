//! Small drawings for the weather codes.

use iced::{
    Color, Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::canvas::{self, Frame, Geometry, LineCap, Path, Stroke},
};
use std::cell::Cell;
use std::f32::consts::{PI, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Clear,
    Partly,
    Cloud,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Storm,
}

pub fn kind(code: u32) -> Kind {
    match code {
        0 => Kind::Clear,
        1 | 2 => Kind::Partly,
        45 | 48 => Kind::Fog,
        51..=57 => Kind::Drizzle,
        61..=67 | 80..=82 => Kind::Rain,
        71..=77 | 85 | 86 => Kind::Snow,
        95..=99 => Kind::Storm,
        _ => Kind::Cloud,
    }
}

/// The colours of a drawing, from the theme or for the sky.
#[derive(Debug, Clone, Copy)]
pub struct Inks {
    pub sun: Color,
    pub moon: Color,
    pub cloud: Color,
    pub water: Color,
}

/// Where and how large: points are shares of the size, from the middle.
struct Pen {
    at: Point,
    s: f32,
}

impl Pen {
    fn p(&self, x: f32, y: f32) -> Point {
        Point::new(self.at.x + x * self.s, self.at.y + y * self.s)
    }

    fn line(&self, width: f32, color: Color) -> Stroke<'static> {
        Stroke::default()
            .with_color(color)
            .with_width(width * self.s)
            .with_line_cap(LineCap::Round)
    }
}

/// The lit part of a disc: `phase` 0 is new, 0.5 full.
fn crescent(at: Point, r: f32, phase: f32) -> Path {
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

fn sun(frame: &mut Frame, pen: &Pen, color: Color) {
    frame.fill(&Path::circle(pen.at, 0.19 * pen.s), color);
    let rays = Path::new(|b| {
        for i in 0..8 {
            let a = i as f32 * TAU / 8.0;
            b.move_to(pen.p(0.28 * a.cos(), 0.28 * a.sin()));
            b.line_to(pen.p(0.40 * a.cos(), 0.40 * a.sin()));
        }
    });
    frame.stroke(&rays, pen.line(0.075, color));
}

fn cloud(frame: &mut Frame, pen: &Pen, color: Color) {
    let shape = Path::new(|b| {
        b.circle(pen.p(-0.19, 0.05), 0.17 * pen.s);
        b.circle(pen.p(0.02, -0.07), 0.24 * pen.s);
        b.circle(pen.p(0.23, 0.07), 0.15 * pen.s);
        b.rectangle(pen.p(-0.19, 0.04), Size::new(0.42 * pen.s, 0.18 * pen.s));
    });
    frame.fill(&shape, color);
}

/// Three drops or flakes falling under a cloud, each a third apart.
fn fall(frame: &mut Frame, pen: &Pen, kind: Kind, color: Color) {
    for i in 0..3 {
        let p = (0.3 + i as f32 / 3.0).fract();
        let x = -0.18 + 0.19 * i as f32;
        let y = 0.22 + 0.20 * p;
        let shade = color.scale_alpha((p * PI).sin().max(0.25));
        if kind == Kind::Snow {
            let sway = (p * TAU).sin() * 0.04;
            frame.fill(&Path::circle(pen.p(x + sway, y), 0.045 * pen.s), shade);
        } else {
            let long = if kind == Kind::Rain { 0.11 } else { 0.05 };
            let drop = Path::line(pen.p(x, y), pen.p(x - long * 0.4, y + long));
            frame.stroke(&drop, pen.line(0.065, shade));
        }
    }
}

fn bolt(frame: &mut Frame, pen: &Pen, color: Color) {
    let shape = Path::new(|b| {
        b.move_to(pen.p(0.04, 0.10));
        b.line_to(pen.p(-0.12, 0.31));
        b.line_to(pen.p(0.0, 0.31));
        b.line_to(pen.p(-0.05, 0.48));
        b.line_to(pen.p(0.14, 0.24));
        b.line_to(pen.p(0.02, 0.24));
        b.line_to(pen.p(0.09, 0.10));
        b.close();
    });
    frame.fill(&shape, color);
}

fn mist(frame: &mut Frame, pen: &Pen, color: Color) {
    for (y, half) in [(-0.2, 0.3), (0.0, 0.38), (0.2, 0.26)] {
        let line = Path::line(pen.p(-half, y), pen.p(half, y));
        frame.stroke(&line, pen.line(0.08, color));
    }
}

/// Draw the weather in a square of side `s` around `at`.
pub fn paint(
    frame: &mut Frame,
    (at, s): (Point, f32),
    (kind, day): (Kind, bool),
    inks: Inks,
) {
    let pen = Pen { at, s };
    let light = |frame: &mut Frame, pen: &Pen| {
        if day {
            sun(frame, pen, inks.sun);
        } else {
            frame.fill(&crescent(pen.at, 0.34 * pen.s, 0.18), inks.moon);
        }
    };
    let high = Pen {
        at: pen.p(0.0, -0.08),
        s,
    };
    match kind {
        Kind::Clear => light(frame, &pen),
        Kind::Partly => {
            light(
                frame,
                &Pen {
                    at: pen.p(0.14, -0.14),
                    s: s * 0.72,
                },
            );
            let low = Pen {
                at: pen.p(-0.06, 0.1),
                s: s * 0.92,
            };
            cloud(frame, &low, inks.cloud);
        }
        Kind::Cloud => cloud(
            frame,
            &Pen {
                at: pen.p(0.0, 0.0),
                s: s * 1.1,
            },
            inks.cloud,
        ),
        Kind::Fog => mist(frame, &pen, inks.cloud),
        Kind::Drizzle | Kind::Rain | Kind::Snow => {
            cloud(frame, &high, inks.cloud);
            let water = if kind == Kind::Snow {
                inks.moon
            } else {
                inks.water
            };
            fall(frame, &pen, kind, water);
        }
        Kind::Storm => {
            cloud(frame, &high, inks.cloud);
            bolt(frame, &pen, inks.sun);
        }
    }
}

/// One drawing as a widget. It is still, and painted once: a moving one would
/// have the whole page drawn again for every frame.
pub struct Icon {
    pub code: u32,
    pub day: bool,
    pub inks: Inks,
}

#[derive(Default)]
pub struct Kept {
    cache: canvas::Cache,
    of: Cell<Option<(u32, bool, [u32; 4])>>,
}

impl<M> canvas::Program<M> for Icon {
    type State = Kept;

    fn draw(
        &self,
        kept: &Kept,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let inks = [self.inks.sun, self.inks.moon, self.inks.cloud, self.inks.water]
            .map(|c| u32::from_be_bytes(c.into_rgba8()));
        let now = Some((self.code, self.day, inks));
        if kept.of.replace(now) != now {
            kept.cache.clear();
        }
        vec![kept.cache.draw(renderer, bounds.size(), |frame| {
            super::whole(frame);
            let side = bounds.width.min(bounds.height);
            paint(
                frame,
                (frame.center(), side),
                (kind(self.code), self.day),
                self.inks,
            );
        })]
    }
}
