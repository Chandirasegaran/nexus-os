//! The Power ring at any fraction, the same geometry as assets/logo: in a 32
//! unit square, a ring of radius 11.09 and width 4.16 around the centre that
//! grows clockwise from the right until it is open at the top right, where the
//! dot sits.

use crate::colours::{Colours, Rgb};
use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// Size of the mark's square on a screen of scale 1, in pixels.
pub const SIZE: u32 = 192;
const CENTRE: f32 = 16.0;
const RADIUS: f32 = 11.09;
const WIDTH: f32 = 4.16;
const DOT: (f32, f32) = (24.32, 7.68);
const DOT_RADIUS: f32 = 3.8;

/// The pixel scale of the splash on a screen this high.
pub fn scale_for(height: u32) -> u32 {
    if height >= 1800 { 2 } else { 1 }
}

pub fn paint(colour: Rgb, alpha: f32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(
        colour.0,
        colour.1,
        colour.2,
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    );
    p.anti_alias = true;
    p
}

/// Draws the mark into the square of `size` pixels whose top left corner is
/// `at`. `fraction` is how much of the ring there is: 0 is the dot alone, 1
/// the whole logo.
pub fn draw(
    target: &mut Pixmap,
    at: (f32, f32),
    size: f32,
    fraction: f32,
    colours: &Colours,
    alpha: f32,
) {
    let k = size / 32.0;
    let transform = Transform::from_row(k, 0.0, 0.0, k, at.0, at.1);
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction > 0.003 {
        let sweep = fraction * 1.5 * std::f32::consts::PI;
        let parts = (sweep / (std::f32::consts::FRAC_PI_2)).ceil().max(1.0);
        let step = sweep / parts;
        // Control point distance of a cubic that follows a circle arc.
        let h = 4.0 / 3.0 * (step / 4.0).tan() * RADIUS;
        let point = |a: f32| (CENTRE + RADIUS * a.cos(), CENTRE + RADIUS * a.sin());
        let mut pb = PathBuilder::new();
        pb.move_to(CENTRE + RADIUS, CENTRE);
        for i in 0..parts as u32 {
            let (a, b) = (step * i as f32, step * (i + 1) as f32);
            let (from, to) = (point(a), point(b));
            pb.cubic_to(
                from.0 - h * a.sin(),
                from.1 + h * a.cos(),
                to.0 + h * b.sin(),
                to.1 - h * b.cos(),
                to.0,
                to.1,
            );
        }
        if let Some(path) = pb.finish() {
            let stroke = Stroke {
                width: WIDTH,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            target.stroke_path(&path, &paint(colours.ring, alpha), &stroke, transform, None);
        }
    }
    if let Some(dot) = PathBuilder::from_circle(DOT.0, DOT.1, DOT_RADIUS) {
        target.fill_path(
            &dot,
            &paint(colours.accent, alpha),
            FillRule::Winding,
            transform,
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(fraction: f32) -> Pixmap {
        let mut p = Pixmap::new(SIZE, SIZE).unwrap();
        draw(
            &mut p,
            (0.0, 0.0),
            SIZE as f32,
            fraction,
            &Colours::default(),
            1.0,
        );
        p
    }

    fn drawn(p: &Pixmap, x: u32, y: u32) -> bool {
        p.pixel(x, y).unwrap().alpha() > 128
    }

    #[test]
    fn the_ring_grows_clockwise_and_stays_open_at_the_top_right() {
        // 6 pixels per unit: right, bottom, left, top and the opening.
        let (right, bottom, left, top) = ((162, 96), (96, 162), (30, 96), (96, 30));
        let dot = (146, 46);
        for (fraction, want) in [
            (0.0, [false, false, false, false]),
            (0.34, [true, true, false, false]),
            (0.67, [true, true, true, false]),
            (1.0, [true, true, true, true]),
        ] {
            let p = render(fraction);
            let got = [right, bottom, left, top].map(|(x, y)| drawn(&p, x, y));
            assert_eq!(got, want, "{fraction}");
            assert!(drawn(&p, dot.0, dot.1));
        }
    }
}
