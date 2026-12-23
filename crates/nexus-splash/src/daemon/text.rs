//! Shaped text: rustybuzz places the glyphs (Tamil needs that), tiny-skia
//! fills their outlines.

use crate::colours::Rgb;
use rustybuzz::{Face, UnicodeBuffer, ttf_parser, ttf_parser::Tag};
use tiny_skia::{FillRule, Path, PathBuilder, Pixmap, Transform};

struct Outline(PathBuilder, f32);

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x + self.1, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x + self.1, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1 + self.1, y1, x + self.1, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0
            .cubic_to(x1 + self.1, y1, x2 + self.1, y2, x + self.1, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

pub struct Fonts {
    latin: Vec<u8>,
    tamil: Vec<u8>,
}

const DIRECTORY: &str = "/usr/share/fonts/truetype/nexusos";

fn tamil_char(c: char) -> bool {
    ('\u{0B80}'..='\u{0BFF}').contains(&c)
}

/// Splits `text` into runs of one script; spaces and signs stay with the run
/// before them.
fn runs(text: &str) -> Vec<(bool, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut tamil = None;
    for (i, c) in text.char_indices() {
        let now = if tamil_char(c) {
            true
        } else if c.is_alphabetic() {
            false
        } else {
            continue;
        };
        match tamil {
            Some(t) if t != now => {
                out.push((t, &text[start..i]));
                start = i;
            }
            _ => {}
        }
        tamil = Some(now);
    }
    out.push((tamil.unwrap_or(false), &text[start..]));
    out
}

impl Fonts {
    pub fn load() -> Self {
        let dir = std::env::var("NEXUS_SPLASH_FONTS").unwrap_or_else(|_| DIRECTORY.into());
        let read = |name: &str| std::fs::read(format!("{dir}/{name}")).unwrap_or_default();
        Self {
            latin: read("HankenGrotesk.ttf"),
            tamil: read("AnekTamil.ttf"),
        }
    }

    /// The outline of `text` in font units scaled to `px`, baseline at 0, and
    /// its width.
    fn shape(&self, text: &str, px: f32, weight: f32) -> (Vec<(Path, Transform)>, f32) {
        let mut paths = Vec::new();
        let mut x = 0.0;
        for (tamil, run) in runs(text) {
            let data = if tamil { &self.tamil } else { &self.latin };
            let Some(mut face) = Face::from_slice(data, 0) else {
                continue;
            };
            face.set_variations(&[rustybuzz::Variation {
                tag: Tag::from_bytes(b"wght"),
                value: weight,
            }]);
            let k = px / face.units_per_em() as f32;
            let mut buffer = UnicodeBuffer::new();
            buffer.push_str(run);
            let glyphs = rustybuzz::shape(&face, &[], buffer);
            let mut pen = 0.0;
            for (info, at) in glyphs.glyph_infos().iter().zip(glyphs.glyph_positions()) {
                let mut outline = Outline(PathBuilder::new(), pen + at.x_offset as f32);
                face.outline_glyph(ttf_parser::GlyphId(info.glyph_id as u16), &mut outline);
                if let Some(path) = outline.0.finish() {
                    // Font units point up, pixels down.
                    paths.push((
                        path,
                        Transform::from_row(k, 0.0, 0.0, -k, x, -(at.y_offset as f32) * k),
                    ));
                }
                pen += at.x_advance as f32;
            }
            x += pen * k;
        }
        (paths, x)
    }

    pub fn width(&self, text: &str, px: f32, weight: f32) -> f32 {
        self.shape(text, px, weight).1
    }

    /// Draws `text` centred on `centre` (or starting there if `left`), its
    /// baseline at `baseline`. Text wider than the target is made smaller.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        target: &mut Pixmap,
        text: &str,
        px: f32,
        weight: f32,
        colour: Rgb,
        alpha: f32,
        centre: f32,
        baseline: f32,
        left: bool,
    ) {
        let (mut paths, mut width) = self.shape(text, px, weight);
        let room = target.width() as f32 * 0.94;
        if width > room {
            (paths, width) = self.shape(text, px * room / width, weight);
        }
        let x = if left { centre } else { centre - width / 2.0 };
        let paint = crate::mark::paint(colour, alpha);
        for (path, t) in paths {
            target.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                t.post_translate(x, baseline),
                None,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_are_split() {
        assert_eq!(
            runs("Caps Lock இயக்கம் 3"),
            [(false, "Caps Lock "), (true, "இயக்கம் 3")]
        );
        assert_eq!(runs("12 of 90"), [(false, "12 of 90")]);
    }
}
