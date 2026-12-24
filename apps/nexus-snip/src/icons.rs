//! Our own line icons for the bar, in a 24 by 24 box. Only absolute `M`, `L`,
//! `Q`, `C` and `Z`, and `O cx cy r` for a ring.

use tiny_skia::{Path, PathBuilder};

pub const SNIP: &str = "O 6 7 3 O 6 17 3 M 8.5 9 L 20 18 M 8.5 15 L 20 6";
pub const RECORD: &str = "M 3 7 L 15 7 L 15 17 L 3 17 Z M 15 11 L 21 7 L 21 17 L 15 13";
pub const RECT: &str = "M 4 9 L 4 5 L 8 5 M 16 5 L 20 5 L 20 9 M 20 15 L 20 19 L 16 19 M 8 19 L 4 19 L 4 15";
pub const WINDOW: &str = "M 3 5 L 21 5 L 21 19 L 3 19 Z M 3 9 L 21 9 O 6 7 0.4";
pub const FULL: &str = "M 3 4 L 21 4 L 21 17 L 3 17 Z M 8 21 L 16 21 M 12 17 L 12 21";
pub const FREE: &str = "M 5 16 C 1 9 9 3 14 5 C 22 8 22 15 16 16 C 11 17 13 11 9 12 C 6 13 9 19 14 20";
pub const DELAY: &str = "O 12 13 8 M 12 9 L 12 13 L 15 15 M 10 2 L 14 2";
pub const MARKUP: &str = "M 4 20 L 5 15 L 16 4 L 20 8 L 9 19 Z M 14 6 L 18 10";
pub const COLOUR: &str = "M 14 6 L 18 10 M 16 4 Q 19 1 21 3 Q 23 5 20 8 L 17 11 L 13 7 Z M 13 7 L 4 16 L 3 21 L 8 20 L 17 11";
pub const CLOSE: &str = "M 6 6 L 18 18 M 18 6 L 6 18";
pub const SPEAKER: &str = "M 4 9 L 8 9 L 13 5 L 13 19 L 8 15 L 4 15 Z M 16 9 Q 18 12 16 15 M 19 7 Q 22 12 19 17";
pub const MIC: &str = "M 9 6 Q 9 3 12 3 Q 15 3 15 6 L 15 11 Q 15 14 12 14 Q 9 14 9 11 Z M 6 11 Q 6 17 12 17 Q 18 17 18 11 M 12 17 L 12 21 M 9 21 L 15 21";
pub const POINTER: &str = "M 6 3 L 6 19 L 10 15 L 13 21 L 16 20 L 13 14 L 18 14 Z";
pub const PEN: &str = MARKUP;
pub const HIGHLIGHT: &str = "M 9 15 L 6 12 L 15 3 L 20 8 L 11 17 Z M 6 12 L 5 16 L 7 18 L 11 17 M 4 21 L 20 21";
pub const BOX: &str = "M 4 6 L 20 6 L 20 18 L 4 18 Z";
pub const ARROW: &str = "M 5 19 L 19 5 M 10 5 L 19 5 L 19 14";
pub const BLUR: &str = "M 4 4 L 9 4 L 9 9 L 4 9 Z M 15 4 L 20 4 L 20 9 L 15 9 Z M 9.5 9.5 L 14.5 9.5 L 14.5 14.5 L 9.5 14.5 Z M 4 15 L 9 15 L 9 20 L 4 20 Z M 15 15 L 20 15 L 20 20 L 15 20 Z";
pub const UNDO: &str = "M 9 5 L 4 10 L 9 15 M 4 10 L 14 10 C 22 10 22 20 14 20 L 11 20";
pub const COPY: &str = "M 9 9 L 20 9 L 20 20 L 9 20 Z M 15 5 L 4 5 L 4 16 L 6 16";
pub const SAVE: &str = "M 4 4 L 16 4 L 20 8 L 20 20 L 4 20 Z M 8 4 L 8 9 L 15 9 L 15 4 M 8 20 L 8 14 L 16 14 L 16 20";
pub const EDIT: &str = "M 10 5 L 4 5 L 4 20 L 19 20 L 19 14 M 14 4 L 20 4 L 20 10 M 20 4 L 11 13";

/// The icon scaled to `size` pixels with its corner at `x`, `y`.
pub fn path(spec: &str, x: f32, y: f32, size: f32) -> Option<Path> {
    let k = size / 24.0;
    let mut p = PathBuilder::new();
    let mut words = spec.split_ascii_whitespace();
    while let Some(op) = words.next() {
        let mut n = || words.next().and_then(|w| w.parse::<f32>().ok()).unwrap_or(0.0) * k;
        match op {
            "M" => p.move_to(x + n(), y + n()),
            "L" => p.line_to(x + n(), y + n()),
            "Q" => p.quad_to(x + n(), y + n(), x + n(), y + n()),
            "C" => p.cubic_to(x + n(), y + n(), x + n(), y + n(), x + n(), y + n()),
            "Z" => p.close(),
            "O" => {
                let (cx, cy, r) = (x + n(), y + n(), n());
                p.push_circle(cx, cy, r);
            }
            _ => {}
        }
    }
    p.finish()
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_icon_is_a_path() {
        use super::*;
        for icon in [
            SNIP, RECORD, RECT, WINDOW, FULL, FREE, DELAY, MARKUP, COLOUR, CLOSE, SPEAKER, MIC,
            POINTER, HIGHLIGHT, BOX, ARROW, BLUR, UNDO, COPY, SAVE, EDIT,
        ] {
            assert!(path(icon, 0.0, 0.0, 24.0).is_some(), "{icon}");
        }
    }
}
