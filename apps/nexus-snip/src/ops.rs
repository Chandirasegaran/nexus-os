//! Marking up a picture: the same drawing for the editor and for quick markup.
//! Every mark changes the picture's own pixels, so what is blurred or covered
//! is gone from the saved file.

use crate::draw::{Paintbox, Rgb, Text};
use image::RgbaImage;
use tiny_skia::{BlendMode, FillRule, PathBuilder, PixmapMut, Rect, Transform};

pub type Point = (f32, f32);

pub const RED: Rgb = [0xE5, 0x39, 0x35];
pub const YELLOW: Rgb = [0xFF, 0xE0, 0x40];
pub const COLOURS: [Rgb; 6] = [
    RED,
    YELLOW,
    [0x2E, 0xA0, 0x43],
    [0x2B, 0x73, 0xC7],
    [0x10, 0x10, 0x10],
    [0xFF, 0xFF, 0xFF],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Pen,
    Highlighter,
    Arrow,
    Box,
    Text,
    Number,
    Blur,
    Cover,
    Crop,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    pub tool: Tool,
    /// The stroke for the pen and highlighter; two corners for the rest; one
    /// place for words and numbers.
    pub points: Vec<Point>,
    pub colour: Rgb,
    /// The words, or the number.
    pub words: String,
    /// The line's width; letters are sized from it.
    pub width: f32,
}

impl Op {
    pub fn new(tool: Tool, at: Point, colour: Rgb, width: f32) -> Self {
        Self {
            tool,
            points: vec![at],
            colour: if tool == Tool::Highlighter && colour == RED {
                YELLOW
            } else {
                colour
            },
            words: String::new(),
            width,
        }
    }

    /// The pointer moved while drawing.
    pub fn drag(&mut self, to: Point) {
        match self.tool {
            Tool::Pen | Tool::Highlighter => self.points.push(to),
            Tool::Text | Tool::Number => self.points = vec![to],
            _ => {
                self.points.truncate(1);
                self.points.push(to);
            }
        }
    }

    /// Too small to have been meant.
    pub fn empty(&self) -> bool {
        match self.tool {
            Tool::Text => self.words.is_empty(),
            Tool::Number => false,
            Tool::Pen | Tool::Highlighter => self.points.len() < 2,
            _ => self.corners().is_none_or(|r| r.width() < 3.0 && r.height() < 3.0),
        }
    }

    fn corners(&self) -> Option<Rect> {
        let (a, b) = (*self.points.first()?, *self.points.last()?);
        Rect::from_ltrb(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
    }

    /// The same mark on a picture that starts at `origin` and is `k` times
    /// the size.
    pub fn mapped(&self, origin: Point, k: f32) -> Op {
        let mut op = self.clone();
        for p in &mut op.points {
            *p = ((p.0 - origin.0) * k, (p.1 - origin.1) * k);
        }
        op.width *= k;
        op
    }
}

/// Mosaic: every block becomes its own average.
fn blur(picture: &mut RgbaImage, r: Rect, least: f32) {
    let (w, h) = picture.dimensions();
    let x0 = r.left().floor().max(0.0) as u32;
    let y0 = r.top().floor().max(0.0) as u32;
    let x1 = (r.right().ceil().max(0.0) as u32).min(w);
    let y1 = (r.bottom().ceil().max(0.0) as u32).min(h);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let block = ((x1 - x0).min(y1 - y0) / 5).max(least.round() as u32).max(4);
    let mut y = y0;
    while y < y1 {
        // A thin rest joins the last block, so that none is only a few pixels.
        let bh = if y1 - y < 2 * block { y1 - y } else { block };
        let mut x = x0;
        while x < x1 {
            let bw = if x1 - x < 2 * block { x1 - x } else { block };
            let mut sum = [0u64; 4];
            for py in y..y + bh {
                for px in x..x + bw {
                    for (s, v) in sum.iter_mut().zip(picture.get_pixel(px, py).0) {
                        *s += u64::from(v);
                    }
                }
            }
            let mean = sum.map(|s| (s / u64::from(bw * bh)) as u8);
            for py in y..y + bh {
                for px in x..x + bw {
                    picture.put_pixel(px, py, image::Rgba(mean));
                }
            }
            x += bw;
        }
        y += bh;
    }
}

fn draw(picture: &mut RgbaImage, op: &Op, text: &mut Text, scale: f32) {
    if op.tool == Tool::Blur {
        if let Some(r) = op.corners() {
            blur(picture, r, 16.0 * scale);
        }
        return;
    }
    let (w, h) = picture.dimensions();
    let Some(mut map) = PixmapMut::from_bytes(picture, w, h) else {
        return;
    };
    let ink = Paintbox { swap: false };
    let line = |points: &[Point]| {
        let mut p = PathBuilder::new();
        for (i, q) in points.iter().enumerate() {
            if i == 0 {
                p.move_to(q.0, q.1);
            } else {
                p.line_to(q.0, q.1);
            }
        }
        p.finish()
    };
    match op.tool {
        Tool::Pen => {
            if let Some(path) = line(&op.points) {
                ink.stroke(&mut map, &path, op.width, op.colour, 255);
            }
        }
        Tool::Highlighter => {
            if let Some(path) = line(&op.points) {
                let mut paint = ink.paint(op.colour, 255);
                // What is dark stays dark, so that words can still be read.
                paint.blend_mode = BlendMode::Multiply;
                let stroke = tiny_skia::Stroke {
                    width: op.width * 5.0,
                    line_join: tiny_skia::LineJoin::Round,
                    ..Default::default()
                };
                map.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
        Tool::Arrow => {
            let (Some(&a), Some(&b)) = (op.points.first(), op.points.last()) else {
                return;
            };
            let angle = (b.1 - a.1).atan2(b.0 - a.0);
            let head = op.width * 4.5;
            let wing = |turn: f32| {
                (
                    b.0 - head * (angle + turn).cos(),
                    b.1 - head * (angle + turn).sin(),
                )
            };
            let neck = (
                b.0 - head * 0.7 * angle.cos(),
                b.1 - head * 0.7 * angle.sin(),
            );
            if let Some(path) = line(&[a, neck]) {
                ink.stroke(&mut map, &path, op.width, op.colour, 255);
            }
            let mut tip = PathBuilder::new();
            tip.move_to(b.0, b.1);
            let (l, r) = (wing(0.45), wing(-0.45));
            tip.line_to(l.0, l.1);
            tip.line_to(r.0, r.1);
            tip.close();
            if let Some(tip) = tip.finish() {
                let paint = ink.paint(op.colour, 255);
                map.fill_path(&tip, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        Tool::Box => {
            if let Some(r) = op.corners() {
                ink.outline(&mut map, r, op.width, op.width, op.colour);
            }
        }
        Tool::Cover => {
            // Whole pixels, with no soft edge that lets something through.
            if let Some(r) = op.corners().and_then(|r| r.round_out()).map(|r| r.to_rect()) {
                let mut paint = ink.paint([0x10, 0x10, 0x10], 255);
                paint.anti_alias = false;
                paint.blend_mode = BlendMode::Source;
                map.fill_rect(r, &paint, Transform::identity(), None);
            }
        }
        Tool::Text => {
            let size = op.width * 6.0;
            let at = op.points[0];
            text.draw(&mut map, &op.words, size, at.0, at.1 - size * 0.65, op.colour);
        }
        Tool::Number => {
            let at = op.points[0];
            let radius = op.width * 4.0;
            if let Some(r) = Rect::from_xywh(at.0 - radius, at.1 - radius, 2.0 * radius, 2.0 * radius)
            {
                ink.fill(&mut map, r, radius, op.colour, 255);
            }
            let size = radius * 1.2;
            let (tw, th) = text.measure(&op.words, size);
            let dark = u32::from(op.colour[0]) * 2 + u32::from(op.colour[1]) * 7 < 1100;
            let colour = if dark { [255; 3] } else { [16; 3] };
            text.draw(&mut map, &op.words, size, at.0 - tw / 2.0, at.1 - th / 2.0, colour);
        }
        Tool::Blur | Tool::Crop => {}
    }
}

/// The part left after every crop, in whole pixels of a `w` by `h` picture.
pub fn cropped(ops: &[Op], w: u32, h: u32) -> (u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (0, 0, w, h);
    for r in ops
        .iter()
        .filter(|o| o.tool == Tool::Crop)
        .filter_map(Op::corners)
    {
        let nx0 = (r.left().max(0.0).round() as u32).max(x0);
        let ny0 = (r.top().max(0.0).round() as u32).max(y0);
        let nx1 = (r.right().max(0.0).round() as u32).min(x1);
        let ny1 = (r.bottom().max(0.0).round() as u32).min(y1);
        if nx1 > nx0 && ny1 > ny0 {
            (x0, y0, x1, y1) = (nx0, ny0, nx1, ny1);
        }
    }
    (x0, y0, x1 - x0, y1 - y0)
}

/// Draw the marks, in order, into `picture`. `scale` is the picture's size
/// against what the user sees at full size. Crops are left to [`cropped`].
pub fn apply(picture: &mut RgbaImage, ops: &[Op], text: &mut Text, scale: f32) {
    let clear = picture.pixels().any(|p| p.0[3] != 255);
    if clear {
        for p in picture.pixels_mut() {
            let a = u32::from(p.0[3]);
            for c in &mut p.0[..3] {
                *c = (u32::from(*c) * a / 255) as u8;
            }
        }
    }
    for op in ops {
        draw(picture, op, text, scale);
    }
    if clear {
        for p in picture.pixels_mut() {
            let a = u32::from(p.0[3]);
            for c in &mut p.0[..3] {
                *c = (u32::from(*c) * 255)
                    .checked_div(a)
                    .map_or(0, |v| v.min(255) as u8);
            }
        }
    }
}

/// The finished picture.
pub fn finish(mut picture: RgbaImage, ops: &[Op], text: &mut Text) -> RgbaImage {
    apply(&mut picture, ops, text, 1.0);
    let (x, y, w, h) = cropped(ops, picture.width(), picture.height());
    if (w, h) == picture.dimensions() {
        picture
    } else {
        image::imageops::crop_imm(&picture, x, y, w, h).to_image()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stripes() -> RgbaImage {
        RgbaImage::from_fn(120, 80, |x, y| {
            let v = if (x + y) % 2 == 0 { 255 } else { 0 };
            image::Rgba([v, v, v, 255])
        })
    }

    fn mark(tool: Tool, a: Point, b: Point) -> Op {
        let mut op = Op::new(tool, a, RED, 4.0);
        op.drag(b);
        op
    }

    #[test]
    fn blur_and_cover_leave_nothing_of_what_was_there() {
        for tool in [Tool::Blur, Tool::Cover] {
            let out = finish(stripes(), &[mark(tool, (10.0, 10.0), (90.0, 60.0))], &mut Text::new());
            let mut inside = std::collections::HashSet::new();
            for y in 11..59 {
                for x in 11..89 {
                    inside.insert(out.get_pixel(x, y).0);
                }
            }
            // Neighbours differed in every pixel; now none does.
            assert!(inside.iter().all(|p| p[0] < 200 && p[0] != 255), "{tool:?}");
            for y in 10..59 {
                assert_eq!(out.get_pixel(20, y), out.get_pixel(21, y), "{tool:?}");
            }
            assert_eq!(out.get_pixel(5, 5).0, stripes().get_pixel(5, 5).0);
        }
    }

    #[test]
    fn crops_add_up() {
        let ops = [
            mark(Tool::Crop, (10.0, 10.0), (100.0, 70.0)),
            mark(Tool::Crop, (50.0, 0.0), (200.0, 50.0)),
        ];
        assert_eq!(cropped(&ops, 120, 80), (50, 10, 50, 40));
        assert_eq!(finish(stripes(), &ops, &mut Text::new()).dimensions(), (50, 40));
    }
}
