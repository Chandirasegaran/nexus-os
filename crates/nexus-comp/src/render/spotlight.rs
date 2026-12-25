//! "Where is the pointer?": everything dims but a circle that shrinks onto it.

use super::{Element, Part, Pass, decor};
use crate::state::Nexus;
use smithay::{
    backend::renderer::{
        element::{Kind, memory::MemoryRenderBuffer, memory::MemoryRenderBufferRenderElement},
        gles::GlesRenderer,
    },
    utils::{Logical, Physical, Point, Rectangle, Size},
};
use std::time::Duration;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

/// How long the circle takes to close in.
pub const LENGTH: Duration = Duration::from_millis(450);
/// The hole's radius at the start and at rest.
const FROM: f64 = 420.0;
const TO: f64 = 40.0;
const DIM: f32 = 0.6;
/// The texture's side; its hole has a quarter of that as radius.
const SIDE: u32 = 256;

/// The hole `since` the start. Still when motion is reduced.
fn radius(since: Duration, still: bool) -> f64 {
    let t = if still {
        1.0
    } else {
        (since.as_secs_f64() / LENGTH.as_secs_f64()).min(1.0)
    };
    TO + (FROM - TO) * (1.0 - t).powi(3)
}

/// A dim square with a clear circle, edged so that it shows on a dark screen.
fn hole() -> Option<MemoryRenderBuffer> {
    let mut picture = Pixmap::new(SIDE, SIDE)?;
    let (mid, r) = (SIDE as f32 / 2.0, SIDE as f32 / 4.0);
    let mut path = PathBuilder::new();
    path.push_rect(Rect::from_xywh(0.0, 0.0, SIDE as f32, SIDE as f32)?);
    path.push_circle(mid, mid, r);
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color(Color::from_rgba(0.0, 0.0, 0.0, DIM)?);
    let at = Transform::identity();
    picture.fill_path(&path.finish()?, &paint, FillRule::EvenOdd, at, None);
    paint.set_color(Color::from_rgba(1.0, 1.0, 1.0, 0.8)?);
    let ring = Stroke {
        width: 2.0,
        ..Stroke::default()
    };
    let circle = PathBuilder::from_circle(mid, mid, r)?;
    picture.stroke_path(&circle, &paint, &ring, at, None);
    Some(decor::upload(&picture, 1))
}

pub(super) fn elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    screens: &[usize],
    out: &mut Vec<Element>,
) {
    let Some(started) = state.spotlight else {
        return;
    };
    let pointer = state.pointer_location();
    let still = state.config.motion != nexus_motion::Policy::Full;
    let r = radius(pass.now.saturating_sub(started), still);
    // A multiple of four, so that the edges fall on whole pixels at 125 %.
    let side = (r.round() as i32) * 4;
    let under = state.screen_at(pointer);
    state.gfx.commit += 1;
    for &i in screens {
        let Some(screen) = state.screens.get(i) else {
            continue;
        };
        let (name, rect) = (screen.name(), screen.rect());
        let whole = Rectangle::new(
            pass.phys(rect.loc),
            rect.size.to_f64().to_physical(pass.s).to_i32_round(),
        );
        let mut parts = vec![whole];
        if i == under {
            let corner: Point<i32, Logical> = (
                pointer.x.round() as i32 - side / 2,
                pointer.y.round() as i32 - side / 2,
            )
                .into();
            let at = pass.phys(corner);
            let size: Size<i32, Physical> = Size::<i32, Logical>::from((side, side))
                .to_f64()
                .to_physical(pass.s)
                .to_i32_round();
            parts = around(whole, Rectangle::new(at, size));
            let buffer = state.spotlight_hole.take().or_else(hole);
            if let Some(buffer) = &buffer
                && let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    at.to_f64(),
                    buffer,
                    None,
                    // All of the texture, squeezed or stretched to `side`.
                    Some(Rectangle::from_size(
                        (f64::from(SIDE), f64::from(SIDE)).into(),
                    )),
                    Some((side, side).into()),
                    Kind::Unspecified,
                )
            {
                out.push(Element::Flat(Part::Memory(e)));
            }
            state.spotlight_hole = buffer;
        }
        for (n, part) in parts.into_iter().enumerate() {
            if part.size.w > 0 && part.size.h > 0 {
                let part = state.gfx.solid(
                    format!("spotlight-{name}-{n}"),
                    part,
                    [0.0, 0.0, 0.0, DIM],
                );
                out.push(Element::Flat(part));
            }
        }
    }
}

/// What of `whole` lies above, below, left and right of `square`.
fn around(
    whole: Rectangle<i32, Physical>,
    square: Rectangle<i32, Physical>,
) -> Vec<Rectangle<i32, Physical>> {
    let (x0, y0) = (whole.loc.x, whole.loc.y);
    let (x1, y1) = (x0 + whole.size.w, y0 + whole.size.h);
    let left = square.loc.x.clamp(x0, x1);
    let right = (square.loc.x + square.size.w).clamp(x0, x1);
    let top = square.loc.y.clamp(y0, y1);
    let bottom = (square.loc.y + square.size.h).clamp(y0, y1);
    let part = |a: i32, b: i32, c: i32, d: i32| {
        Rectangle::new((a, b).into(), (c - a, d - b).into())
    };
    vec![
        part(x0, y0, x1, top),
        part(x0, bottom, x1, y1),
        part(x0, top, left, bottom),
        part(right, top, x1, bottom),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_circle_closes_in_and_the_rest_is_covered() {
        let ms = Duration::from_millis;
        assert_eq!(radius(ms(0), false), FROM);
        assert!(radius(ms(200), false) < FROM / 2.0);
        assert_eq!(radius(ms(900), false), TO);
        assert_eq!(radius(ms(0), true), TO);
        let screen = Rectangle::new((0, 0).into(), (800, 600).into());
        let square = Rectangle::new((-50, 500).into(), (200, 200).into());
        let covered: i32 = around(screen, square)
            .iter()
            .map(|r| r.size.w * r.size.h)
            .sum();
        assert_eq!(covered, 800 * 600 - 150 * 100);
    }
}
