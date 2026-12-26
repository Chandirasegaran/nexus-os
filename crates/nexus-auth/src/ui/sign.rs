//! Finger and face unlock, shown: our own sign made from the Power ring for
//! a face, and a fingerprint whose ridges fill one after the other for a finger. It
//! tells the state in shape, movement and words, never by colour alone. PAM
//! alone decides; the sign only follows.

use super::print;
use iced::{
    Color, Element, Point, Rectangle, Renderer, Theme, Vector,
    mouse::Cursor,
    widget::canvas::{self, Canvas, Frame, Path, Stroke, path::Arc},
};
use std::{
    f32::consts::{PI, TAU},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sensor {
    Finger,
    Face,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Waiting: for a finger on the reader, or looking for a face.
    Looking,
    Checking,
    Yes,
    No,
    /// The camera cannot see, with the reason.
    Blind(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct Sign {
    pub sensor: Sensor,
    pub state: State,
    since: Instant,
    /// Nothing moves any more, so no frame is drawn.
    pub resting: bool,
}

pub const SIZE: f32 = 96.0;
/// How long the screen waits on a "Yes", so that it can be seen.
pub const WELCOME: Duration = Duration::from_millis(500);
const BLINK: Duration = Duration::from_millis(1200);

impl Sign {
    pub fn new(sensor: Sensor, state: State, now: Instant) -> Self {
        Self {
            sensor,
            state,
            since: now,
            resting: false,
        }
    }

    /// How long this state moves.
    fn length(&self) -> Duration {
        match (self.state, self.sensor) {
            // Searching stops after ten seconds.
            (State::Looking, Sensor::Face) => Duration::from_secs(10),
            // Two breaths, then it rests.
            (State::Looking, Sensor::Finger) => Duration::from_secs(4),
            (State::Checking, Sensor::Finger) => Duration::from_millis(1300),
            (State::Checking, Sensor::Face) => Duration::from_millis(600),
            (State::Yes, _) => WELCOME,
            (State::No, _) => Duration::from_millis(450),
            (State::Blind(_), _) => Duration::ZERO,
        }
    }

    /// Call once a frame while it moves.
    pub fn advance(&mut self, now: Instant) {
        self.resting |= now.duration_since(self.since) >= self.length();
    }

    /// The words under the ring. `name` is the person, for the greeting.
    pub fn words(&self, name: &str) -> String {
        match (self.state, self.sensor) {
            (State::Looking, Sensor::Face) => "Looking for you".into(),
            (State::Looking, Sensor::Finger) => "Touch the reader".into(),
            (State::Checking, _) => "Checking".into(),
            (State::Yes, _) => format!("Hello, {name}"),
            (State::No, Sensor::Face) => "Not recognised".into(),
            (State::No, _) => "Not recognised, try again".into(),
            (State::Blind(why), _) => why.into(),
        }
    }

    /// The ring at `now`; with `still` it changes without moving.
    pub fn view<'a, M: 'a>(&self, now: Instant, still: bool, ink: Color, accent: Color) -> Element<'a, M> {
        let t = if still || self.resting {
            1.0
        } else {
            (now.duration_since(self.since).as_secs_f32() / self.length().as_secs_f32().max(0.001)).min(1.0)
        };
        let round = if still || self.resting {
            0.0
        } else {
            (now.duration_since(self.since).as_secs_f32() / BLINK.as_secs_f32()).fract()
        };
        Canvas::new(Draw {
            sign: *self,
            t,
            round,
            ink,
            accent,
        })
        .width(SIZE)
        .height(SIZE)
        .into()
    }
}

struct Draw {
    sign: Sign,
    /// Progress of the state, 0 to 1.
    t: f32,
    /// Progress of one glance of the eye.
    round: f32,
    ink: Color,
    accent: Color,
}

fn arc(centre: Point, radius: f32, from: f32, to: f32) -> Path {
    Path::new(|p| {
        p.arc(Arc {
            center: centre,
            radius,
            start_angle: iced::Radians(from),
            end_angle: iced::Radians(to),
        });
    })
}

fn line(width: f32, color: Color) -> Stroke<'static> {
    Stroke::default()
        .with_width(width)
        .with_color(color)
        .with_line_cap(canvas::LineCap::Round)
}

fn round(width: f32, color: Color) -> Stroke<'static> {
    line(width, color).with_line_join(canvas::LineJoin::Round)
}

impl Draw {
    /// The ring with its gap at the top, as on the power button.
    fn ring(&self, frame: &mut Frame, c: Point) {
        let gap = match self.sign.state {
            State::Yes => 0.5 * (1.0 - self.t),
            _ => 0.5,
        };
        // While checking the gap runs round once.
        let turn = if self.sign.state == State::Checking { self.t * TAU } else { 0.0 };
        let top = -PI / 2.0 + turn;
        let ring = if gap <= 0.001 {
            Path::circle(c, 42.0)
        } else {
            arc(c, 42.0, top + gap, top + TAU - gap)
        };
        frame.stroke(&ring, line(6.0, self.accent));
    }

    /// The ridges, quiet; over them, in the accent, as much as is filled.
    fn finger(&self, frame: &mut Frame, c: Point) {
        let t = self.t;
        let quiet = match self.sign.state {
            State::Looking => 0.775 + 0.225 * (t * 2.0 * TAU).cos(),
            State::No | State::Blind(_) => 0.45,
            State::Checking | State::Yes => 0.3,
        };
        let filled = |turn: f32| match self.sign.state {
            State::Checking => (t * 7.5 - turn) / 1.6,
            // All ridges are full when three quarters of the time are gone.
            State::Yes => (t * 7.2 - turn) / 1.0,
            _ => 0.0,
        };
        let ridge = |points: Vec<(f32, f32)>| {
            Path::new(|p| {
                let mut at = points
                    .into_iter()
                    .map(|(x, y)| Point::new(c.x + x - SIZE / 2.0, c.y + y - SIZE / 2.0));
                if let Some(first) = at.next() {
                    p.move_to(first);
                }
                at.for_each(|point| p.line_to(point));
            })
        };
        let ink = Color { a: self.ink.a * quiet, ..self.ink };
        for (points, turn) in print::RIDGES.into_iter().zip(print::TURNS) {
            frame.stroke(&ridge(points.to_vec()), round(3.2, ink));
            let part = filled(turn).clamp(0.0, 1.0);
            if part > 0.0 {
                let eased = 1.0 - (1.0 - part).powi(2);
                frame.stroke(&ridge(print::some(points, eased)), round(3.4, self.accent));
            }
        }
    }

    /// An eye that glances left and right, and winks when it knows you.
    fn eye(&self, frame: &mut Frame, c: Point) {
        let looking = self.sign.state == State::Looking;
        let open = match self.sign.state {
            State::Yes => (1.0 - self.t * 2.0).max(0.0),
            State::Blind(_) => 0.25,
            _ => 1.0,
        };
        let (w, h) = (24.0, 15.0 * open);
        let lid = Path::new(|p| {
            p.move_to(Point::new(c.x - w, c.y));
            p.quadratic_curve_to(Point::new(c.x, c.y - h * 1.6), Point::new(c.x + w, c.y));
            p.quadratic_curve_to(Point::new(c.x, c.y + h * 1.6), Point::new(c.x - w, c.y));
        });
        frame.stroke(&lid, line(2.5, self.ink));
        if open > 0.5 {
            let x = if looking { (self.round * TAU).sin() * 8.0 } else { 0.0 };
            frame.fill(&Path::circle(Point::new(c.x + x, c.y), 6.0), self.ink);
        }
    }

    fn tick(&self, frame: &mut Frame, c: Point) {
        // On a small disc at the lower right, so it reads over the drawing.
        let at = Point::new(c.x + 28.0, c.y + 28.0);
        // For a finger only once its ridges are full.
        let shown = match self.sign.sensor {
            Sensor::Finger => (self.t * 4.0 - 3.0).clamp(0.0, 1.0),
            Sensor::Face => self.t.max(0.3),
        };
        if shown < 0.3 {
            return;
        }
        frame.fill(&Path::circle(at, 13.0 * shown), self.accent);
        let tick = Path::new(|p| {
            p.move_to(Point::new(at.x - 6.0, at.y));
            p.line_to(Point::new(at.x - 1.5, at.y + 4.5));
            p.line_to(Point::new(at.x + 6.0, at.y - 4.5));
        });
        let ground = if nexus_ui::status::luminance(self.accent) > 0.35 {
            Color::BLACK
        } else {
            Color::WHITE
        };
        frame.stroke(&tick, line(3.0, ground));
    }

    fn cross(&self, frame: &mut Frame, c: Point) {
        let at = Point::new(c.x + 28.0, c.y + 28.0);
        frame.fill(&Path::circle(at, 13.0), self.ink);
        let ground = if nexus_ui::status::luminance(self.ink) > 0.35 {
            Color::BLACK
        } else {
            Color::WHITE
        };
        for (a, b) in [((-4.5, -4.5), (4.5, 4.5)), ((4.5, -4.5), (-4.5, 4.5))] {
            let path = Path::line(at + Vector::new(a.0, a.1), at + Vector::new(b.0, b.1));
            frame.stroke(&path, line(3.0, ground));
        }
    }
}

impl<M> canvas::Program<M> for Draw {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: Cursor) -> Vec<canvas::Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let mut c = frame.center();
        if self.sign.state == State::No {
            c.x += (self.t * PI * 6.0).sin() * 6.0 * (1.0 - self.t);
        }
        // The software renderer repaints only the bounds of what is drawn, without
        // the width of lines: this makes that the whole field.
        frame.fill_rectangle(Point::ORIGIN, frame.size(), Color::TRANSPARENT);
        match self.sign.sensor {
            Sensor::Finger => self.finger(&mut frame, c),
            Sensor::Face => {
                self.ring(&mut frame, c);
                self.eye(&mut frame, c);
            }
        }
        match self.sign.state {
            State::Yes => self.tick(&mut frame, c),
            State::No => self.cross(&mut frame, c),
            _ => {}
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_words_and_comes_to_rest() {
        let now = Instant::now();
        for sensor in [Sensor::Finger, Sensor::Face] {
            for state in [State::Looking, State::Checking, State::Yes, State::No, State::Blind("Too dark")] {
                let mut s = Sign::new(sensor, state, now);
                assert!(!s.words("Asha").is_empty());
                s.advance(now + Duration::from_secs(11));
                assert!(s.resting);
            }
        }
        assert_eq!(Sign::new(Sensor::Face, State::Yes, now).words("Asha"), "Hello, Asha");
    }
}
