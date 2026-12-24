//! Shapes and text on a tiny-skia pixmap. The overlay's buffers are BGRA in
//! memory, so it hands its colours in swapped (`Paintbox::swap`).

use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
    fontdb,
};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, PixmapMut, Rect, Stroke, Transform};

pub type Rgb = [u8; 3];

pub struct Text {
    fonts: FontSystem,
    cache: SwashCache,
}

impl Text {
    /// Only our own font, so that the first frame does not wait for the whole
    /// system's list; all fonts when it is not installed.
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        db.load_fonts_dir("/usr/share/fonts/truetype/nexus/hanken-grotesk");
        if db.is_empty() {
            db.load_system_fonts();
        }
        Self {
            fonts: FontSystem::new_with_locale_and_db("en-US".into(), db),
            cache: SwashCache::new(),
        }
    }

    fn buffer(&mut self, text: &str, size: f32) -> Buffer {
        let mut b = Buffer::new(&mut self.fonts, Metrics::new(size, size * 1.3));
        b.set_size(&mut self.fonts, None, None);
        let attrs = Attrs::new()
            .family(Family::Name("Hanken Grotesk"))
            .weight(Weight::MEDIUM);
        b.set_text(&mut self.fonts, text, &attrs, Shaping::Advanced, None);
        b.shape_until_scroll(&mut self.fonts, false);
        b
    }

    /// Width and height of `text` at `size` pixels.
    pub fn measure(&mut self, text: &str, size: f32) -> (f32, f32) {
        let b = self.buffer(text, size);
        let w = b.layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
        (w.ceil(), (size * 1.3).ceil())
    }

    /// `rgb` in the pixmap's own channel order.
    pub fn draw(&mut self, map: &mut PixmapMut, text: &str, size: f32, x: f32, y: f32, rgb: Rgb) {
        let b = self.buffer(text, size);
        let (w, h) = (map.width() as i32, map.height() as i32);
        let data = map.data_mut();
        let (ox, oy) = (x.round() as i32, y.round() as i32);
        let white = TextColor::rgb(255, 255, 255);
        b.draw(&mut self.fonts, &mut self.cache, white, |px, py, rw, rh, c| {
            // Coverage is the alpha; every glyph is drawn in one colour.
            let a = u32::from(c.a());
            if a == 0 {
                return;
            }
            for y in (oy + py).max(0)..(oy + py + rh as i32).min(h) {
                for x in (ox + px).max(0)..(ox + px + rw as i32).min(w) {
                    let at = (y * w + x) as usize * 4;
                    let px = &mut data[at..at + 4];
                    for i in 0..3 {
                        px[i] = ((u32::from(rgb[i]) * a + u32::from(px[i]) * (255 - a)) / 255) as u8;
                    }
                    px[3] = (a + u32::from(px[3]) * (255 - a) / 255) as u8;
                }
            }
        });
    }
}

#[derive(Clone, Copy)]
pub struct Paintbox {
    /// The pixmap holds blue where tiny-skia thinks red is.
    pub swap: bool,
}

impl Paintbox {
    pub fn order(&self, [r, g, b]: Rgb) -> Rgb {
        if self.swap { [b, g, r] } else { [r, g, b] }
    }

    pub fn paint(&self, c: Rgb, alpha: u8) -> Paint<'static> {
        let [r, g, b] = self.order(c);
        let mut p = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        p.set_color(Color::from_rgba8(r, g, b, alpha));
        p
    }

    /// A filled rectangle with corners of `radius`.
    pub fn fill(&self, map: &mut PixmapMut, r: Rect, radius: f32, c: Rgb, alpha: u8) {
        if let Some(path) = rounded(r, radius) {
            map.fill_path(
                &path,
                &self.paint(c, alpha),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }

    pub fn stroke(&self, map: &mut PixmapMut, path: &tiny_skia::Path, width: f32, c: Rgb, alpha: u8) {
        let stroke = Stroke {
            width,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Stroke::default()
        };
        map.stroke_path(path, &self.paint(c, alpha), &stroke, Transform::identity(), None);
    }

    pub fn outline(&self, map: &mut PixmapMut, r: Rect, radius: f32, width: f32, c: Rgb) {
        if let Some(path) = rounded(r, radius) {
            self.stroke(map, &path, width, c, 255);
        }
    }
}

pub fn rounded(r: Rect, radius: f32) -> Option<tiny_skia::Path> {
    let q = radius.min(r.width() / 2.0).min(r.height() / 2.0);
    let (l, t, rt, b) = (r.left(), r.top(), r.right(), r.bottom());
    if q <= 0.0 {
        return Some(PathBuilder::from_rect(r));
    }
    let mut p = PathBuilder::new();
    p.move_to(l + q, t);
    p.line_to(rt - q, t);
    p.quad_to(rt, t, rt, t + q);
    p.line_to(rt, b - q);
    p.quad_to(rt, b, rt - q, b);
    p.line_to(l + q, b);
    p.quad_to(l, b, l, b - q);
    p.line_to(l, t + q);
    p.quad_to(l, t, l + q, t);
    p.close();
    p.finish()
}
