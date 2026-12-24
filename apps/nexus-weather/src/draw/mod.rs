//! What the app paints itself. A canvas that moves asks for its next frame
//! when one is drawn: a hidden window gets no frames, so the chain stops there
//! and starts again when the window shows.

pub mod chart;
pub mod icon;
pub mod sky;

use crate::look::Rgb;
use iced::{
    Color, Event, Point,
    time::Instant,
    widget::canvas::{Action, Frame, Path},
    window,
};
use std::{sync::OnceLock, time::Duration};

/// At most thirty frames a second.
const FRAME: Duration = Duration::from_millis(33);
/// The moment a still picture shows.
const STILL: f32 = 3.0;

#[derive(Debug, Default)]
pub struct Clock {
    now: Option<Instant>,
}

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

impl Clock {
    /// Note a drawn frame and ask for the next one while something moves.
    pub fn tick<M>(&mut self, event: &Event, moving: bool) -> Option<Action<M>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        epoch();
        self.now = Some(*now);
        moving.then(|| Action::request_redraw_at(*now + FRAME))
    }

    /// Seconds of animation to draw.
    pub fn seconds(&self, still: bool) -> f32 {
        match self.now {
            Some(now) if !still => now.saturating_duration_since(epoch()).as_secs_f32(),
            _ => STILL,
        }
    }
}

/// Cover the whole frame with nothing. The software renderer redraws only the
/// bounds of what is painted, without stroke widths; this makes them the frame.
pub fn whole(frame: &mut Frame) {
    let all = Path::rectangle(Point::ORIGIN, frame.size());
    frame.fill(&all, Color::TRANSPARENT);
}

pub fn color(c: impl Into<Rgb>, alpha: f32) -> Color {
    let Rgb(r, g, b) = c.into();
    Color::from_rgba(r, g, b, alpha.clamp(0.0, 1.0))
}

/// A number from 0 to 1 that is always the same for the same two seeds.
pub fn scatter(index: u32, salt: u32) -> f32 {
    let mut v = index
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(salt.wrapping_mul(0x85EB_CA77));
    v ^= v >> 15;
    v = v.wrapping_mul(0x2C1B_3C6D);
    v ^= v >> 13;
    (v % 10_000) as f32 / 10_000.0
}
