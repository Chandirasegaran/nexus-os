//! What the app paints itself. Only the picture of the weather moves; everything
//! else is painted once and kept.

pub mod chart;
pub mod icon;
pub mod play;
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
