//! What the app paints itself. Only the sky moves, and only its moving parts
//! are drawn again; everything else is painted once and kept.

pub mod chart;
pub mod icon;
pub mod sky;

use crate::look::Rgb;
use iced::{
    Color, Point,
    widget::canvas::{Frame, Path},
};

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
