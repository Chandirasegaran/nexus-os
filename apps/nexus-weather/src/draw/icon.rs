//! Small moving drawings for the weather codes.

use super::{Clock, sky::crescent};
use iced::{
    Color, Event, Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::canvas::{self, Action, Frame, Geometry, LineCap, Path, Stroke},
};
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

fn sun(frame: &mut Frame, pen: &Pen, t: f32, color: Color) {
    frame.fill(&Path::circle(pen.at, 0.19 * pen.s), color);
    let rays = Path::new(|b| {
        for i in 0..8 {
            let a = i as f32 * TAU / 8.0 + t * 0.35;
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
fn fall(frame: &mut Frame, pen: &Pen, t: f32, kind: Kind, color: Color) {
    let pace = match kind {
        Kind::Snow => 0.45,
        Kind::Drizzle => 0.8,
        _ => 1.3,
    };
    for i in 0..3 {
        let p = (t * pace + i as f32 / 3.0).fract();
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

fn bolt(frame: &mut Frame, pen: &Pen, t: f32, still: bool, color: Color) {
    let glow = if still {
        1.0
    } else {
        0.75 + 0.25 * (t * 2.2).sin()
    };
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
    frame.fill(&shape, color.scale_alpha(glow));
}

fn mist(frame: &mut Frame, pen: &Pen, t: f32, color: Color) {
    for (i, (y, half)) in [(-0.2, 0.3), (0.0, 0.38), (0.2, 0.26)]
        .into_iter()
        .enumerate()
    {
        let x = (t * 0.8 + i as f32 * 2.0).sin() * 0.07;
        let line = Path::line(pen.p(x - half, y), pen.p(x + half, y));
        frame.stroke(&line, pen.line(0.08, color));
    }
}

/// Draw the weather in a square of side `s` around `at`.
pub fn paint(
    frame: &mut Frame,
    (at, s): (Point, f32),
    (kind, day): (Kind, bool),
    (t, still): (f32, bool),
    inks: Inks,
) {
    let pen = Pen { at, s };
    let light = |frame: &mut Frame, pen: &Pen| {
        if day {
            sun(frame, pen, t, inks.sun);
        } else {
            frame.fill(&crescent(pen.at, 0.34 * pen.s, 0.18), inks.moon);
        }
    };
    let bob = (t * 0.9).sin() * 0.025;
    let high = Pen {
        at: pen.p(bob, -0.08),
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
                at: pen.p(-0.06 + bob, 0.1),
                s: s * 0.92,
            };
            cloud(frame, &low, inks.cloud);
        }
        Kind::Cloud => cloud(
            frame,
            &Pen {
                at: pen.p(bob, 0.0),
                s: s * 1.1,
            },
            inks.cloud,
        ),
        Kind::Fog => mist(frame, &pen, t, inks.cloud),
        Kind::Drizzle | Kind::Rain | Kind::Snow => {
            cloud(frame, &high, inks.cloud);
            let water = if kind == Kind::Snow {
                inks.moon
            } else {
                inks.water
            };
            fall(frame, &pen, t, kind, water);
        }
        Kind::Storm => {
            cloud(frame, &high, inks.cloud);
            bolt(frame, &pen, t, still, inks.sun);
        }
    }
}

/// One drawing as a widget.
pub struct Icon {
    pub code: u32,
    pub day: bool,
    pub still: bool,
    pub inks: Inks,
}

impl<M> canvas::Program<M> for Icon {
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
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        super::whole(&mut frame);
        let middle = frame.center();
        paint(
            &mut frame,
            (middle, side),
            (kind(self.code), self.day),
            (clock.seconds(self.still), self.still),
            self.inks,
        );
        vec![frame.into_geometry()]
    }
}
