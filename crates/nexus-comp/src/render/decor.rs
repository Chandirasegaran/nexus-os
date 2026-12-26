//! Title bars, drawn with tiny-skia and cosmic-text into cached textures.

use crate::{layout::Rect, window::TITLEBAR};
use cosmic_text::{
    Attrs, Buffer as TextBuffer, Color as TextColor, Family, FontSystem, Metrics, Shaping,
    SwashCache, Weight, Wrap, fontdb,
};
use shell_core::theme::{Color, Theme};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{element::memory::MemoryRenderBuffer, gles::element::PixelShaderElement},
    },
    utils::{Logical, Point, Transform},
};
use std::sync::Arc;
use tiny_skia::{
    Color as SkColor, FillRule, FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap,
    PixmapPaint, PremultipliedColorU8, Stroke, Transform as SkTransform,
};

pub const BUTTON_W: i32 = 36;
const BUTTON_H: i32 = 28;
const PAD_RIGHT: i32 = 6;
const FONT: &[u8] = include_bytes!("../../../../assets/fonts/hanken-grotesk/HankenGrotesk.ttf");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Minimize,
    Maximize,
    Close,
}

impl Button {
    const ALL: [Button; 3] = [Button::Minimize, Button::Maximize, Button::Close];

    /// Left edge inside a title bar `width` wide.
    fn x(self, width: i32) -> i32 {
        let from_right = match self {
            Button::Close => 1,
            Button::Maximize => 2,
            Button::Minimize => 3,
        };
        width - PAD_RIGHT - from_right * BUTTON_W
    }

    /// The button under `pos` for a window covering `outer`.
    pub fn at(pos: Point<f64, Logical>, outer: Rect) -> Option<Button> {
        let x = pos.x - f64::from(outer.loc.x);
        let y = pos.y - f64::from(outer.loc.y);
        let top = f64::from((TITLEBAR - BUTTON_H) / 2);
        if y < top || y >= top + f64::from(BUTTON_H) {
            return None;
        }
        Self::ALL.into_iter().find(|b| {
            let left = f64::from(b.x(outer.size.w));
            left >= 0.0 && x >= left && x < left + f64::from(BUTTON_W)
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub width: i32,
    pub active: bool,
    pub title: String,
    pub app_id: String,
    pub theme: Theme,
    pub maximized: bool,
    pub radius: i32,
    pub hover: Option<Button>,
    pub pressed: Option<Button>,
    /// Device pixels per logical pixel, rounded up.
    pub scale: i32,
}

/// What a window keeps between frames to draw its frame.
#[derive(Default)]
pub struct Deco {
    pub hover: Option<Button>,
    pub pressed: Option<Button>,
    pub title: Option<(Look, MemoryRenderBuffer)>,
    pub shadow: Option<(PixelShaderElement, [i32; 3])>,
    pub ring: Option<(PixelShaderElement, [i32; 3])>,
    /// Icon and name for the overview.
    pub label: Option<(Label, MemoryRenderBuffer)>,
}

/// What a window's name in the overview depends on.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub app_id: String,
    pub title: String,
    pub size: (i32, i32),
    pub scale: i32,
    pub theme: Theme,
}

/// Font and glyph caches shared by everything we write.
pub struct Painter {
    fonts: FontSystem,
    swash: SwashCache,
    apps: super::apps::Apps,
}

impl Painter {
    pub fn new() -> Self {
        let bundled = fontdb::Source::Binary(Arc::new(FONT));
        Self {
            fonts: FontSystem::new_with_fonts([bundled]),
            swash: SwashCache::new(),
            apps: super::apps::Apps::default(),
        }
    }

    fn layout(&mut self, text: &str, px: f32, weight: Weight) -> (TextBuffer, f32) {
        let mut buffer = TextBuffer::new(&mut self.fonts, Metrics::new(px, px * 1.4));
        buffer.set_wrap(&mut self.fonts, Wrap::None);
        buffer.set_size(&mut self.fonts, None, None);
        let attrs = Attrs::new()
            .family(Family::Name("Hanken Grotesk"))
            .weight(weight);
        buffer.set_text(&mut self.fonts, text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.fonts, false);
        let width = buffer.layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
        (buffer, width)
    }

    /// One short word in the middle of a transparent picture.
    pub fn centred(
        &mut self,
        word: &str,
        px: f32,
        color: Color,
        w: i32,
        h: i32,
        scale: i32,
    ) -> Option<MemoryRenderBuffer> {
        let mut pm = Pixmap::new((w * scale).max(1) as u32, (h * scale).max(1) as u32)?;
        let px = px * scale as f32;
        let width = self.layout(word, px, Weight::SEMIBOLD).1;
        let (room, mid) = (pm.width() as f32, pm.height() as f32 / 2.0);
        self.text(&mut pm, word, px, color, (room - width) / 2.0, mid, room);
        Some(upload(&pm, scale))
    }

    /// Draw one line at `x`, centred on `mid`, cut with an ellipsis to `max`.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        px: f32,
        color: Color,
        x: f32,
        mid: f32,
        max: f32,
    ) {
        if max < px {
            return;
        }
        // Only the first line, and never more than could fit.
        let line: String = text
            .chars()
            .take_while(|c| *c != '\n')
            .take((max / px * 4.0) as usize + 1)
            .collect();
        let (mut buffer, width) = self.layout(&line, px, Weight::SEMIBOLD);
        if width > max {
            let (mut lo, mut hi) = (0, line.chars().count());
            while lo < hi {
                let half = (lo + hi).div_ceil(2);
                let cut: String = line.chars().take(half).chain(['…']).collect();
                if self.layout(&cut, px, Weight::SEMIBOLD).1 > max {
                    hi = half - 1;
                } else {
                    lo = half;
                }
            }
            let cut: String = line.chars().take(lo).chain(['…']).collect();
            buffer = self.layout(&cut, px, Weight::SEMIBOLD).0;
        }
        let top = (mid - px * 0.7).round() as i32;
        let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
        let pixels = pixmap.pixels_mut();
        buffer.draw(
            &mut self.fonts,
            &mut self.swash,
            TextColor::rgb(color.r, color.g, color.b),
            |gx, gy, gw, gh, c| {
                let alpha = u32::from(c.a());
                if alpha == 0 {
                    return;
                }
                for py in gy + top..gy + top + gh as i32 {
                    for px in gx + x as i32..gx + x as i32 + gw as i32 {
                        if px < 0 || py < 0 || px >= w || py >= h {
                            continue;
                        }
                        let at = (py * w + px) as usize;
                        let under = pixels[at];
                        let mix = |top: u8, low: u8| {
                            ((u32::from(top) * alpha + u32::from(low) * (255 - alpha)) / 255) as u8
                        };
                        let a = (alpha + u32::from(under.alpha()) * (255 - alpha) / 255) as u8;
                        if let Some(p) = PremultipliedColorU8::from_rgba(
                            mix(c.r(), under.red()).min(a),
                            mix(c.g(), under.green()).min(a),
                            mix(c.b(), under.blue()).min(a),
                            a,
                        ) {
                            pixels[at] = p;
                        }
                    }
                }
            },
        );
    }

    /// A program's icon and what its window is called, in the middle of `room`
    /// (left, top, width, height, in pixels).
    pub fn label(
        &mut self,
        pm: &mut Pixmap,
        (app_id, title): (&str, &str),
        room: [f32; 4],
        px: f32,
        color: Color,
        dark: bool,
    ) {
        let [x, y, w, h] = room;
        let app = self.apps.look(app_id, dark);
        let words = app.title(title, app_id);
        let side = (px * 1.45).round();
        let before = if app.icon.is_some() { side + px * 0.5 } else { 0.0 };
        let line: String = words.chars().take(120).collect();
        let wide = self.layout(&line, px, Weight::SEMIBOLD).1.min(w - before);
        let left = x + ((w - before - wide) / 2.0).max(0.0);
        if let Some(icon) = &app.icon {
            let fit = side / icon.width().max(icon.height()) as f32;
            pm.draw_pixmap(
                0,
                0,
                icon.as_ref(),
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                },
                SkTransform::from_row(fit, 0.0, 0.0, fit, left.round(), (y + (h - side) / 2.0).round()),
                None,
            );
        }
        self.text(pm, &words, px, color, left + before, y + h / 2.0, w - before);
    }

    /// The name of a window in the overview, on a pill of its own.
    fn pill(&mut self, look: &Label) -> Option<Pixmap> {
        let k = look.scale as f32;
        let (w, h) = (look.size.0 as f32, look.size.1 as f32);
        let mut pm = Pixmap::new((w * k) as u32, (h * k) as u32)?;
        let whole = [0.0, 0.0, w, h];
        fill_round(&mut pm, whole, [h / 2.0; 4], look.theme.surface, SkTransform::from_scale(k, k));
        let room = [12.0 * k, 0.0, (w - 24.0) * k, h * k];
        let (ink, dark) = (look.theme.ink, look.theme.is_dark());
        self.label(&mut pm, (&look.app_id, &look.title), room, 13.0 * k, ink, dark);
        Some(pm)
    }

    fn titlebar(&mut self, look: &Look) -> Option<Pixmap> {
        let k = look.scale as f32;
        let width = look.width.clamp(1, 8192);
        let mut pm = Pixmap::new((width * look.scale) as u32, (TITLEBAR * look.scale) as u32)?;
        let t = SkTransform::from_scale(k, k);
        let theme = look.theme;
        let (bg, ink) = if look.active {
            (theme.surface, theme.ink)
        } else {
            (theme.panel, theme.mute)
        };
        fill_round(
            &mut pm,
            [0.0, 0.0, width as f32, TITLEBAR as f32],
            [look.radius as f32, look.radius as f32, 0.0, 0.0],
            bg,
            t,
        );
        // The app's own icon; a tile with its initial only when it has none.
        let app = self.apps.look(&look.app_id, look.theme.is_dark());
        if let Some(icon) = &app.icon {
            let fit = 20.0 * k / icon.width().max(icon.height()) as f32;
            pm.draw_pixmap(
                0,
                0,
                icon.as_ref(),
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                },
                SkTransform::from_row(fit, 0.0, 0.0, fit, 14.0 * k, 10.0 * k),
                None,
            );
        } else {
            const TILES: [u32; 5] = [0x153A30, 0x417A68, 0xB8860B, 0x2E6F8E, 0x8A4B3A];
            let hash = look
                .app_id
                .bytes()
                .fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
            fill_round(
                &mut pm,
                [14.0, 10.0, 20.0, 20.0],
                [5.0; 4],
                Color::rgb(TILES[hash % TILES.len()]),
                t,
            );
            let initial: String = app
                .name
                .chars()
                .next()
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_default();
            self.text(
                &mut pm,
                &initial,
                12.0 * k,
                Color::rgb(0xFBFCFA),
                20.0 * k,
                20.0 * k,
                16.0 * k,
            );
        }
        // A title that only repeats the program's name says less than the name.
        let title = app.title(&look.title, &look.app_id);
        let buttons_at = Button::Minimize.x(width);
        self.text(
            &mut pm,
            &title,
            14.0 * k,
            ink,
            44.0 * k,
            20.0 * k,
            (buttons_at - 8 - 44) as f32 * k,
        );
        for button in Button::ALL {
            let x = button.x(width) as f32;
            if x < 0.0 {
                continue;
            }
            let y = ((TITLEBAR - BUTTON_H) / 2) as f32;
            let lit = if look.pressed == Some(button) {
                Some(theme.line)
            } else if look.hover == Some(button) {
                Some(theme.hover)
            } else {
                None
            };
            if let Some(c) = lit {
                fill_round(
                    &mut pm,
                    [x, y, BUTTON_W as f32, BUTTON_H as f32],
                    [8.0; 4],
                    c,
                    t,
                );
            }
            // Glyphs from the prototype, on its 24 px grid drawn at 20 px.
            let mut pb = PathBuilder::new();
            match button {
                Button::Minimize => {
                    pb.move_to(6.0, 17.0);
                    pb.line_to(18.0, 17.0);
                }
                Button::Maximize if look.maximized => {
                    for (i, p) in [
                        (9.0, 9.0),
                        (9.0, 5.0),
                        (19.0, 5.0),
                        (19.0, 15.0),
                        (15.0, 15.0),
                    ]
                    .iter()
                    .enumerate()
                    {
                        if i == 0 {
                            pb.move_to(p.0, p.1);
                        } else {
                            pb.line_to(p.0, p.1);
                        }
                    }
                    pb.move_to(5.0, 9.0);
                    pb.line_to(15.0, 9.0);
                    pb.line_to(15.0, 19.0);
                    pb.line_to(5.0, 19.0);
                    pb.close();
                }
                Button::Maximize => {
                    pb.move_to(6.0, 6.0);
                    pb.line_to(18.0, 6.0);
                    pb.line_to(18.0, 18.0);
                    pb.line_to(6.0, 18.0);
                    pb.close();
                }
                Button::Close => {
                    pb.move_to(7.0, 7.0);
                    pb.line_to(17.0, 17.0);
                    pb.move_to(17.0, 7.0);
                    pb.line_to(7.0, 17.0);
                }
            }
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(sk(ink));
                let stroke = Stroke {
                    width: 1.7,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                };
                let place = SkTransform::from_translate(
                    x + (BUTTON_W as f32 - 20.0) / 2.0,
                    y + (BUTTON_H as f32 - 20.0) / 2.0,
                )
                .pre_scale(20.0 / 24.0, 20.0 / 24.0)
                .post_scale(k, k);
                pm.stroke_path(&path, &paint, &stroke, place, None);
            }
        }
        Some(pm)
    }
}

impl Deco {
    /// The title bar texture, redrawn only when its look changes.
    pub fn title(&mut self, painter: &mut Painter, look: Look) -> Option<&MemoryRenderBuffer> {
        if self.title.as_ref().is_none_or(|(old, _)| *old != look) {
            let pm = painter.titlebar(&look)?;
            self.title = Some((look.clone(), upload(&pm, look.scale)));
        }
        self.title.as_ref().map(|(_, b)| b)
    }

    /// The name for the overview, redrawn only when it changes.
    pub fn label(&mut self, painter: &mut Painter, look: Label) -> Option<&MemoryRenderBuffer> {
        if self.label.as_ref().is_none_or(|(old, _)| *old != look) {
            let pm = painter.pill(&look)?;
            let buffer = upload(&pm, look.scale);
            self.label = Some((look, buffer));
        }
        self.label.as_ref().map(|(_, b)| b)
    }
}

/// A premultiplied pixmap as a renderer buffer.
pub fn upload(pm: &Pixmap, scale: i32) -> MemoryRenderBuffer {
    MemoryRenderBuffer::from_slice(
        pm.data(),
        Fourcc::Abgr8888,
        (pm.width() as i32, pm.height() as i32),
        scale,
        Transform::Normal,
        None,
    )
}

fn sk(c: Color) -> SkColor {
    SkColor::from_rgba8(c.r, c.g, c.b, c.a)
}

/// Fill a rectangle whose corners (tl, tr, br, bl) are rounded.
pub fn fill_round(pm: &mut Pixmap, r: [f32; 4], c: [f32; 4], color: Color, t: SkTransform) {
    let [x, y, w, h] = r;
    let [tl, tr, br, bl] = c.map(|r| r.min(w / 2.0).min(h / 2.0).max(0.0));
    // Cubic approximation of a quarter circle.
    const K: f32 = 0.447_715;
    let mut pb = PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    pb.cubic_to(x + w - tr * K, y, x + w, y + tr * K, x + w, y + tr);
    pb.line_to(x + w, y + h - br);
    pb.cubic_to(
        x + w,
        y + h - br * K,
        x + w - br * K,
        y + h,
        x + w - br,
        y + h,
    );
    pb.line_to(x + bl, y + h);
    pb.cubic_to(x + bl * K, y + h, x, y + h - bl * K, x, y + h - bl);
    pb.line_to(x, y + tl);
    pb.cubic_to(x, y + tl * K, x + tl * K, y, x + tl, y);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(sk(color));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, t, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_sit_at_the_right_end() {
        let outer = Rect::new((100, 100).into(), (400, 300).into());
        let at = |x: f64, y: f64| Button::at((x, y).into(), outer);
        assert_eq!(at(480.0, 120.0), Some(Button::Close));
        assert_eq!(at(440.0, 120.0), Some(Button::Maximize));
        assert_eq!(at(400.0, 120.0), Some(Button::Minimize));
        assert_eq!(at(300.0, 120.0), None);
        assert_eq!(at(480.0, 102.0), None);
        let narrow = Rect::new((0, 0).into(), (50, 300).into());
        assert_eq!(Button::at((2.0, 20.0).into(), narrow), None);
    }

    #[test]
    fn hostile_titles_draw_without_panicking() {
        let mut painter = Painter::new();
        for (width, title) in [
            (1, "x"),
            (60, "a very long title that cannot fit"),
            (20_000, "\u{202e}\u{0}\n\t👩‍👩‍👧 مرحبا"),
            (400, &"é".repeat(5000)),
        ] {
            let look = Look {
                width,
                active: true,
                title: title.into(),
                app_id: String::new(),
                theme: Theme::LIGHT,
                maximized: false,
                radius: 12,
                hover: Some(Button::Close),
                pressed: None,
                scale: 2,
            };
            assert!(painter.titlebar(&look).is_some(), "{width}");
        }
    }
}
