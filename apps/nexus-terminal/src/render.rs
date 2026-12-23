//! Rows of cells to pictures.
//!
//! Latin text sits on the grid, one glyph per cell. Joined scripts (Tamil and
//! the other Indic scripts, Arabic, Thai, …) are shaped a word at a time and
//! drawn as real text, fitted to the width of the cells the word occupies.
//! Each row records where every cell's edge ended up, so that the cursor, the
//! selection and the mouse agree with what is drawn.

use crate::{boxdraw, palette::Rgb};
use iced::advanced::graphics::text::{
    cosmic_text::{Attrs, Buffer, Family, Metrics, Shaping, Style, Weight, fontdb},
    font_system,
};
use std::{collections::HashMap, rc::Rc};
use swash::{
    FontRef,
    scale::{Render, ScaleContext, Source, StrikeWith, image::Content},
    zeno::{Format, Transform, Vector},
};

pub const MONO: &str = "Spline Sans Mono";
pub const TAMIL: &str = "Anek Tamil";
pub const FONT_TAMIL: &[u8] = include_bytes!("../../../assets/fonts/anek-tamil/AnekTamil.ttf");

pub mod style {
    pub const BOLD: u16 = 1;
    pub const ITALIC: u16 = 2;
    pub const UNDERLINE: u16 = 4;
    pub const DOUBLE: u16 = 8;
    pub const CURLY: u16 = 16;
    pub const DOTTED: u16 = 32;
    pub const DASHED: u16 = 64;
    pub const STRIKE: u16 = 128;
    /// First half of a two-cell character.
    pub const WIDE: u16 = 256;
    /// Second half.
    pub const SPACER: u16 = 512;
    pub const ANY_UNDERLINE: u16 = UNDERLINE | DOUBLE | CURLY | DOTTED | DASHED;
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Cell {
    pub c: char,
    /// Combining marks after `c`.
    pub marks: String,
    pub fg: Rgb,
    /// `None` shows the pane's background (which may be see-through).
    pub bg: Option<Rgb>,
    pub ul: Rgb,
    pub style: u16,
}

impl Cell {
    pub fn blank(fg: Rgb) -> Self {
        Self {
            c: ' ',
            marks: String::new(),
            fg,
            bg: None,
            ul: fg,
            style: 0,
        }
    }

    fn is_blank(&self) -> bool {
        self.c == ' '
            && self.marks.is_empty()
            && self.bg.is_none()
            && self.style & (style::ANY_UNDERLINE | style::STRIKE) == 0
    }
}

/// Scripts whose letters join or reorder, and so are shaped as words.
pub fn is_joined(c: char) -> bool {
    matches!(c,
        '\u{0590}'..='\u{08ff}' | '\u{0900}'..='\u{0dff}' | '\u{0e00}'..='\u{0fff}'
        | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{a8e0}'..='\u{a8ff}'
        | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}

fn is_tamil(c: char) -> bool {
    matches!(c, '\u{0b80}'..='\u{0bff}')
}

/// Size of a cell and of the text in it, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metric {
    pub size: f32,
    pub cw: usize,
    pub ch: usize,
    pub baseline: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    font: fontdb::ID,
    glyph: u16,
    size: u32,
    sx: u32,
    /// The width axis; 0 to leave it alone.
    wdth: u16,
    bold: bool,
    italic: bool,
}

struct Bitmap {
    left: i32,
    top: i32,
    w: usize,
    h: usize,
    color: bool,
    data: Vec<u8>,
}

/// One placed glyph of a shaped piece of text.
#[derive(Clone, Copy)]
struct Placed {
    font: fontdb::ID,
    glyph: u16,
    x: f32,
    y: f32,
    size: f32,
    /// Byte offset of its cluster in the text.
    start: usize,
    end: usize,
    w: f32,
}

#[derive(Default)]
struct Shaped {
    glyphs: Vec<Placed>,
    width: f32,
}

pub struct Row {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    /// Where each cell starts, and after the last one, in physical pixels.
    pub edges: Vec<f32>,
}

#[derive(Default)]
pub struct Raster {
    swash: ScaleContext,
    shapes: HashMap<(String, u32, u8, String), Rc<Shaped>>,
    bitmaps: HashMap<GlyphKey, Rc<Option<Bitmap>>>,
    boxes: HashMap<(char, usize, usize), Rc<Vec<u8>>>,
    pub family: String,
    pub ligatures: bool,
    /// Paint rows over this colour, full width and opaque. The renderer then
    /// damages them as one area and copies them without blending.
    pub under: Option<Rgb>,
}

pub fn load_fonts() {
    let mut fs = font_system().write().unwrap_or_else(|e| e.into_inner());
    fs.load_font(std::borrow::Cow::Borrowed(nexus_ui::FONT_MONO));
    fs.load_font(std::borrow::Cow::Borrowed(FONT_TAMIL));
    fs.load_font(std::borrow::Cow::Borrowed(nexus_ui::FONT_UI));
}

impl Raster {
    fn family(&self) -> &str {
        if self.family.is_empty() {
            MONO
        } else {
            &self.family
        }
    }

    fn shape(&mut self, text: &str, size: f32, bits: u8, family: &str) -> Rc<Shaped> {
        let key = (text.to_string(), size.to_bits(), bits, family.to_string());
        if let Some(s) = self.shapes.get(&key) {
            return s.clone();
        }
        if self.shapes.len() > 8192 {
            self.shapes.clear();
        }
        let mut shaped = Shaped::default();
        {
            let mut fs = font_system().write().unwrap_or_else(|e| e.into_inner());
            let fs = fs.raw();
            let mut buffer = Buffer::new(fs, Metrics::new(size, size * 1.5));
            let attrs = Attrs::new()
                .family(Family::Name(family))
                // Always shaped as regular: the fonts are variable, and asking
                // for a bold face would fall back to another font.
                .weight(Weight::NORMAL)
                .style(Style::Normal);
            buffer.set_size(fs, None, None);
            buffer.set_text(fs, text, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(fs, false);
            for run in buffer.layout_runs() {
                shaped.width = shaped.width.max(run.line_w);
                for g in run.glyphs {
                    shaped.glyphs.push(Placed {
                        font: g.font_id,
                        glyph: g.glyph_id,
                        x: g.x + g.x_offset * g.font_size,
                        y: -g.y_offset * g.font_size,
                        size: g.font_size,
                        start: g.start,
                        end: g.end,
                        w: g.w,
                    });
                }
            }
        }
        let shaped = Rc::new(shaped);
        self.shapes.insert(key, shaped.clone());
        shaped
    }

    fn bitmap(&mut self, key: GlyphKey) -> Rc<Option<Bitmap>> {
        if let Some(b) = self.bitmaps.get(&key) {
            return b.clone();
        }
        if self.bitmaps.len() > 6000 {
            self.bitmaps.clear();
        }
        let size = f32::from_bits(key.size);
        let sx = f32::from_bits(key.sx);
        let mut fs = font_system().write().unwrap_or_else(|e| e.into_inner());
        let context = &mut self.swash;
        let image = fs
            .raw()
            .db_mut()
            .with_face_data(key.font, |data, index| {
                let font = FontRef::from_index(data, index as usize)?;
                let weight = if key.bold { 700.0 } else { 400.0 };
                let mut scaler = context
                    .builder(font)
                    .size(size)
                    .hint(sx == 1.0)
                    .variations(
                        &[("wght", weight)]
                            .into_iter()
                            .chain((key.wdth > 0).then(|| ("wdth", f32::from(key.wdth))))
                            .collect::<Vec<(&str, f32)>>(),
                    )
                    .build();
                let skew = if key.italic { 0.2 } else { 0.0 };
                Render::new(&[
                    Source::ColorOutline(0),
                    Source::ColorBitmap(StrikeWith::BestFit),
                    Source::Outline,
                ])
                .format(Format::Alpha)
                .offset(Vector::new(0.0, 0.0))
                .transform(Some(Transform::new(sx, 0.0, skew, 1.0, 0.0, 0.0)))
                .render(&mut scaler, key.glyph)
            })
            .flatten();
        drop(fs);
        let bitmap = Rc::new(image.map(|i| Bitmap {
            left: i.placement.left,
            top: i.placement.top,
            w: i.placement.width as usize,
            h: i.placement.height as usize,
            color: i.content == Content::Color,
            data: i.data,
        }));
        self.bitmaps.insert(key, bitmap.clone());
        bitmap
    }

    /// Draw a row. `width` is the number of cells.
    pub fn row(&mut self, cells: &[Cell], m: Metric) -> Row {
        let cols = cells.len();
        let edges: Vec<f32> = (0..=cols).map(|i| (i * m.cw) as f32).collect();
        // Blank cells at the end need no pixels.
        let used = cols - cells.iter().rev().take_while(|c| c.is_blank()).count();
        // Room for a glyph that leans past its cell.
        let w = if self.under.is_some() {
            cols * m.cw
        } else if used == 0 {
            0
        } else {
            (used * m.cw + m.cw).min(cols * m.cw)
        };
        let mut row = Row {
            w,
            h: m.ch,
            rgba: vec![0; w * m.ch * 4],
            edges,
        };
        if w == 0 {
            return row;
        }
        if let Some([r, g, b]) = self.under {
            row.rgba.as_chunks_mut::<4>().0.fill([r, g, b, 255]);
        }
        for (i, cell) in cells[..used].iter().enumerate() {
            if let Some(bg) = cell.bg {
                fill(&mut row, i * m.cw, 0, m.cw, m.ch, bg, 255);
            }
        }
        let mut i = 0;
        while i < used {
            let cell = &cells[i];
            if is_joined(cell.c) {
                let mut end = i + 1;
                while end < used
                    && (cells[end].style & style::SPACER != 0 || is_joined(cells[end].c))
                    && cells[end].fg == cell.fg
                    && cells[end].style & (style::BOLD | style::ITALIC)
                        == cell.style & (style::BOLD | style::ITALIC)
                {
                    end += 1;
                }
                self.word(&mut row, &cells[i..end], i, m);
                i = end;
            } else if self.ligatures && cell.c.is_ascii_punctuation() && cell.marks.is_empty() {
                let mut end = i + 1;
                while end < used
                    && cells[end].c.is_ascii_punctuation()
                    && cells[end].marks.is_empty()
                    && cells[end].fg == cell.fg
                    && cells[end].style == cell.style
                {
                    end += 1;
                }
                let text: String = cells[i..end].iter().map(|c| c.c).collect();
                let family = self.family().to_string();
                let bits = (cell.style & 3) as u8;
                let shaped = self.shape(&text, m.size, bits, &family);
                for g in &shaped.glyphs {
                    self.glyph(&mut row, g, (i * m.cw) as f32 + g.x, m, cell, 1.0);
                }
                i = end;
            } else if let Some(end) = emoji_group(cells, i) {
                let mut joined = cell.clone();
                joined.marks.clear();
                let mut text = String::new();
                for c in cells[i..end]
                    .iter()
                    .filter(|c| c.style & style::SPACER == 0)
                {
                    text.push(c.c);
                    text.push_str(&c.marks);
                }
                joined.c = text.remove(0);
                joined.marks = text;
                self.spanned(&mut row, &joined, i, end - i, m);
                i = end;
            } else {
                if cell.c != ' ' || !cell.marks.is_empty() {
                    // "❤️" is one cell wide to programs; use the space after it.
                    let roomy = cell.marks.contains('\u{fe0f}')
                        && cell.style & style::WIDE == 0
                        && cells
                            .get(i + 1)
                            .is_none_or(|c| c.c == ' ' && c.marks.is_empty());
                    let span = if cell.style & style::WIDE != 0 || roomy {
                        2
                    } else {
                        1
                    };
                    self.spanned(&mut row, cell, i, span, m);
                }
                i += 1;
            }
        }
        for (i, cell) in cells[..used].iter().enumerate() {
            decorate(&mut row, cell, i, m);
        }
        row
    }

    /// A character on the grid, `span` cells wide.
    fn spanned(&mut self, row: &mut Row, cell: &Cell, col: usize, span: usize, m: Metric) {
        if boxdraw::handles(cell.c) {
            let mask = self
                .boxes
                .entry((cell.c, m.cw, m.ch))
                .or_insert_with(|| Rc::new(boxdraw::draw(cell.c, m.cw, m.ch)))
                .clone();
            for y in 0..m.ch {
                for x in 0..m.cw {
                    let a = mask[y * m.cw + x];
                    if a > 0 {
                        blend(row, (col * m.cw + x) as i32, y as i32, cell.fg, a);
                    }
                }
            }
            return;
        }
        let room = (span * m.cw) as f32;
        let mut text = String::from(cell.c);
        text.push_str(&cell.marks);
        // Emoji come from the colour font even where a text font has the sign.
        let emoji = cell.marks.contains('\u{fe0f}')
            || cell.c >= '\u{1f000}' && cell.c < '\u{1fb00}'
            || span == 2 && ('\u{2300}'..='\u{2bff}').contains(&cell.c);
        let (family, size) = if emoji {
            ("Noto Color Emoji".to_string(), m.size * 1.15)
        } else {
            (self.family().to_string(), m.size)
        };
        let bits = (cell.style & 3) as u8;
        let mut shaped = self.shape(&text, size, bits, &family);
        let limit = if emoji { room } else { room * 1.1 };
        if shaped.width > limit {
            shaped = self.shape(&text, size * limit / shaped.width, bits, &family);
        }
        let x = (col * m.cw) as f32 + ((room - shaped.width) / 2.0).max(0.0).floor();
        for g in &shaped.glyphs {
            self.glyph(row, g, x + g.x, m, cell, 1.0);
        }
    }

    /// A word of a joined script, fitted to its cells.
    fn word(&mut self, row: &mut Row, cells: &[Cell], col: usize, m: Metric) {
        let mut text = String::new();
        // Byte offset at which each cell's characters start.
        let mut starts = Vec::with_capacity(cells.len());
        for c in cells {
            starts.push(text.len());
            if c.style & style::SPACER == 0 {
                text.push(c.c);
                text.push_str(&c.marks);
            }
        }
        let room = (cells.len() * m.cw) as f32;
        let bits = (cells[0].style & 3) as u8;
        let tamil = text.chars().any(is_tamil);
        let mut size = m.size;
        let mut wdth = 0;
        let shaped = if tamil {
            // Narrow the letters with the font's width axis first, which keeps
            // their strokes right; all words keep one height.
            let Some((shaped, w)) = self.shape_tamil(&text, size, bits, room) else {
                return;
            };
            wdth = w;
            shaped
        } else {
            let family = self.family().to_string();
            self.shape(&text, size, bits, &family)
        };
        if shaped.width <= 0.0 {
            return;
        }
        // Then squeeze the outlines a little; only then make them smaller.
        const NARROWEST: f32 = 0.66;
        let mut shaped = shaped;
        if room / shaped.width < NARROWEST {
            let shrink = (room / shaped.width) / NARROWEST;
            size *= shrink;
            let mut small = Shaped {
                glyphs: shaped.glyphs.clone(),
                width: shaped.width * shrink,
            };
            for g in &mut small.glyphs {
                g.x *= shrink;
                g.y *= shrink;
                g.w *= shrink;
                g.size = size;
            }
            shaped = Rc::new(small);
        }
        let sx = (room / shaped.width).min(1.12);
        // Whole hundredths, so that the glyph cache is reused.
        let sx = (sx * 100.0).floor() / 100.0;
        let pad = ((room - shaped.width * sx) / 2.0).max(0.0);
        let left = (col * m.cw) as f32 + pad;
        for g in &shaped.glyphs {
            let cell = &cells[starts.iter().rposition(|&s| s <= g.start).unwrap_or(0)];
            self.glyph_at(row, g, left + g.x * sx, m, cell, sx, wdth);
        }
        // Where each cell is now: the clusters' positions, shared out evenly
        // between the cells of one cluster.
        let mut spans: Vec<(usize, usize, f32, f32)> = Vec::new();
        for g in &shaped.glyphs {
            let (x0, x1) = (g.x * sx, (g.x + g.w) * sx);
            match spans.iter_mut().find(|s| s.0 == g.start) {
                Some(s) => {
                    s.2 = s.2.min(x0);
                    s.3 = s.3.max(x1);
                }
                None => spans.push((g.start, g.end, x0, x1)),
            }
        }
        for (start, end, x0, _) in &spans {
            let inside: Vec<usize> = (0..cells.len())
                .filter(|&i| starts[i] >= *start && starts[i] < *end)
                .collect();
            let width = spans
                .iter()
                .find(|s| s.0 == *start)
                .map_or(0.0, |s| s.3 - s.2);
            for (k, &i) in inside.iter().enumerate() {
                if col + i > col {
                    row.edges[col + i] = left + x0 + width * k as f32 / inside.len() as f32;
                }
            }
        }
    }

    /// Shape Tamil with the width of the font chosen so that the word comes
    /// near `room`. Returns the width used.
    fn shape_tamil(
        &mut self,
        text: &str,
        size: f32,
        bits: u8,
        room: f32,
    ) -> Option<(Rc<Shaped>, u16)> {
        const WIDEST: f32 = 96.0;
        const NARROW: f32 = 75.0;
        let wide = self.harfbuzz(text, size, bits, WIDEST as u16)?;
        if wide.width <= room {
            return Some((wide, WIDEST as u16));
        }
        let narrow = self.harfbuzz(text, size, bits, NARROW as u16)?;
        let t = ((room - narrow.width) / (wide.width - narrow.width).max(0.01)).clamp(0.0, 1.0);
        let wdth = (NARROW + t * (WIDEST - NARROW)).floor() as u16;
        Some((self.harfbuzz(text, size, bits, wdth)?, wdth))
    }

    fn harfbuzz(&mut self, text: &str, size: f32, bits: u8, wdth: u16) -> Option<Rc<Shaped>> {
        let key = (text.to_string(), size.to_bits(), bits, format!("hb{wdth}"));
        if let Some(s) = self.shapes.get(&key) {
            return Some(s.clone());
        }
        let mut fs = font_system().write().unwrap_or_else(|e| e.into_inner());
        let fs = fs.raw();
        let id = fs.db().query(&fontdb::Query {
            families: &[fontdb::Family::Name(TAMIL)],
            ..fontdb::Query::default()
        })?;
        let shaped = fs.db().with_face_data(id, |data, index| {
            let font = harfrust::FontRef::from_index(data, index).ok()?;
            let data = harfrust::ShaperData::new(&font);
            let weight = if bits & 1 != 0 { 700.0 } else { 400.0 };
            let instance = harfrust::ShaperInstance::from_variations(
                &font,
                [
                    harfrust::Variation {
                        tag: harfrust::Tag::new(b"wght"),
                        value: weight,
                    },
                    harfrust::Variation {
                        tag: harfrust::Tag::new(b"wdth"),
                        value: f32::from(wdth),
                    },
                ],
            );
            let shaper = data.shaper(&font).instance(Some(&instance)).build();
            let mut buffer = harfrust::UnicodeBuffer::new();
            buffer.push_str(text);
            buffer.guess_segment_properties();
            let out = shaper.shape(buffer, &[]);
            let unit = size / shaper.units_per_em() as f32;
            let mut shaped = Shaped::default();
            let mut x = 0.0;
            // Each cluster ends where the next one in the text starts.
            let mut starts: Vec<usize> = out
                .glyph_infos()
                .iter()
                .map(|i| i.cluster as usize)
                .collect();
            starts.sort_unstable();
            starts.dedup();
            for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions()) {
                let start = info.cluster as usize;
                let end = starts
                    .iter()
                    .copied()
                    .find(|&s| s > start)
                    .unwrap_or(text.len());
                let advance = pos.x_advance as f32 * unit;
                shaped.glyphs.push(Placed {
                    font: id,
                    glyph: info.glyph_id as u16,
                    x: x + pos.x_offset as f32 * unit,
                    y: -pos.y_offset as f32 * unit,
                    size,
                    start,
                    end,
                    w: advance,
                });
                x += advance;
            }
            shaped.width = x;
            Some(shaped)
        })??;
        let shaped = Rc::new(shaped);
        self.shapes.insert(key, shaped.clone());
        Some(shaped)
    }

    fn glyph(&mut self, row: &mut Row, g: &Placed, x: f32, m: Metric, cell: &Cell, sx: f32) {
        self.glyph_at(row, g, x, m, cell, sx, 0);
    }

    #[allow(clippy::too_many_arguments)]
    fn glyph_at(
        &mut self,
        row: &mut Row,
        g: &Placed,
        x: f32,
        m: Metric,
        cell: &Cell,
        sx: f32,
        wdth: u16,
    ) {
        let bitmap = self.bitmap(GlyphKey {
            font: g.font,
            glyph: g.glyph,
            size: g.size.to_bits(),
            sx: sx.to_bits(),
            wdth,
            bold: cell.style & style::BOLD != 0,
            italic: cell.style & style::ITALIC != 0,
        });
        let Some(b) = bitmap.as_ref() else {
            return;
        };
        let x0 = x.round() as i32 + b.left;
        let y0 = (m.baseline + g.y).round() as i32 - b.top;
        for y in 0..b.h {
            for x in 0..b.w {
                let (px, py) = (x0 + x as i32, y0 + y as i32);
                if b.color {
                    let p = &b.data[(y * b.w + x) * 4..][..4];
                    blend(row, px, py, [p[0], p[1], p[2]], p[3]);
                } else {
                    let a = b.data[y * b.w + x];
                    if a > 0 {
                        blend(row, px, py, cell.fg, a);
                    }
                }
            }
        }
    }

    /// Distance between baselines and the advance of one cell, for a font size
    /// in physical pixels.
    pub fn measure(&mut self, size: f32, line_height: f32, letter_width: f32) -> Metric {
        let family = self.family().to_string();
        let shaped = self.shape("M", size, 0, &family);
        let advance = if shaped.width > 0.0 {
            shaped.width
        } else {
            size * 0.6
        };
        let ch = (size * line_height).round().max(1.0);
        Metric {
            size,
            cw: (advance * letter_width).round().max(1.0) as usize,
            ch: ch as usize,
            // Centre capital letters and descenders in the line.
            baseline: ((ch - size) / 2.0 + size * 0.8).round(),
        }
    }
}

fn is_flag_half(c: char) -> bool {
    matches!(c, '\u{1f1e6}'..='\u{1f1ff}')
}

/// Where a flag pair or a joined emoji ("👨‍👩‍👧") that starts at `i` ends.
fn emoji_group(cells: &[Cell], i: usize) -> Option<usize> {
    let next = |i: usize| {
        i + if cells[i].style & style::WIDE != 0 {
            2
        } else {
            1
        }
    };
    let first = &cells[i];
    if is_flag_half(first.c) {
        let j = next(i);
        return (j < cells.len() && is_flag_half(cells[j].c)).then(|| next(j).min(cells.len()));
    }
    let mut j = i;
    while cells[j].marks.ends_with('\u{200d}')
        && next(j) < cells.len()
        && cells[next(j)].c as u32 >= 0x2000
    {
        j = next(j);
    }
    (j != i).then(|| next(j).min(cells.len()))
}

/// Put a colour over a pixel; both kept with straight alpha.
fn blend(row: &mut Row, x: i32, y: i32, c: Rgb, a: u8) {
    if x < 0 || y < 0 || x as usize >= row.w || y as usize >= row.h || a == 0 {
        return;
    }
    let p = &mut row.rgba[(y as usize * row.w + x as usize) * 4..][..4];
    if a == 255 || p[3] == 0 {
        p.copy_from_slice(&[c[0], c[1], c[2], a]);
        return;
    }
    let (sa, da) = (u32::from(a), u32::from(p[3]));
    let keep = da * (255 - sa) / 255;
    let out = sa + keep;
    for i in 0..3 {
        p[i] = ((u32::from(c[i]) * sa + u32::from(p[i]) * keep) / out) as u8;
    }
    p[3] = out as u8;
}

fn fill(row: &mut Row, x: usize, y: usize, w: usize, h: usize, c: Rgb, a: u8) {
    for y in y..(y + h).min(row.h) {
        for x in x..(x + w).min(row.w) {
            row.rgba[(y * row.w + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], a]);
        }
    }
}

/// Underlines and strike-through.
fn decorate(row: &mut Row, cell: &Cell, col: usize, m: Metric) {
    if cell.style & (style::ANY_UNDERLINE | style::STRIKE) == 0 {
        return;
    }
    let (x0, t) = (col * m.cw, (m.ch / 16).max(1));
    let under = ((m.baseline as usize) + 2).min(m.ch.saturating_sub(t * 3));
    let s = cell.style;
    if s & style::UNDERLINE != 0 {
        fill(row, x0, under, m.cw, t, cell.ul, 255);
    }
    if s & style::DOUBLE != 0 {
        fill(row, x0, under, m.cw, t, cell.ul, 255);
        fill(row, x0, under + 2 * t, m.cw, t, cell.ul, 255);
    }
    for x in 0..m.cw {
        let at = x0 + x;
        if s & style::CURLY != 0 {
            let wave =
                ((at as f32 / m.cw as f32 * std::f32::consts::TAU).sin() * 1.5 * t as f32).round();
            fill(
                row,
                at,
                (under as f32 + 1.5 * t as f32 + wave) as usize,
                1,
                t,
                cell.ul,
                255,
            );
        }
        if s & style::DOTTED != 0 && (at / (2 * t)) % 2 == 0 {
            fill(row, at, under, 1, t, cell.ul, 255);
        }
        if s & style::DASHED != 0 && x < m.cw * 2 / 3 {
            fill(row, at, under, 1, t, cell.ul, 255);
        }
    }
    if s & style::STRIKE != 0 {
        fill(
            row,
            x0,
            (m.baseline - m.size * 0.28) as usize,
            m.cw,
            t,
            cell.fg,
            255,
        );
    }
}

/// Which cell is at `x`, and whether in its right half.
pub fn cell_at(edges: &[f32], x: f32) -> (usize, bool) {
    let cols = edges.len().saturating_sub(1);
    let col = edges[1..]
        .iter()
        .position(|&e| x < e)
        .unwrap_or(cols.saturating_sub(1));
    let right = cols > 0 && x > (edges[col] + edges[col + 1]) / 2.0;
    (col, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(text: &str) -> Vec<Cell> {
        use unicode_width::UnicodeWidthChar;
        let mut out: Vec<Cell> = Vec::new();
        for c in text.chars() {
            let w = c.width().unwrap_or(0);
            if w == 0 {
                out.last_mut().unwrap().marks.push(c);
                continue;
            }
            let mut cell = Cell::blank([255; 3]);
            cell.c = c;
            if w == 2 {
                cell.style |= style::WIDE;
            }
            out.push(cell.clone());
            if w == 2 {
                cell.c = ' ';
                cell.style = style::SPACER;
                out.push(cell);
            }
        }
        out.resize(40, Cell::blank([255; 3]));
        out
    }

    fn inked(row: &Row, x0: usize, x1: usize) -> usize {
        (0..row.h)
            .flat_map(|y| (x0..x1.min(row.w)).map(move |x| (y, x)))
            .filter(|&(y, x)| row.rgba[(y * row.w + x) * 4 + 3] > 60)
            .count()
    }

    #[test]
    fn tamil_words_stay_inside_their_cells() {
        load_fonts();
        let mut r = Raster::default();
        let m = r.measure(16.0, 1.45, 1.0);
        for text in ["தமிழ் ab", "வணக்கம் ab", "பொறியியல் ab", "ஸ்ரீ ab", "கௌ ab"]
        {
            let c = cells(text);
            let word = c.iter().position(|c| c.c == ' ').unwrap();
            let row = r.row(&c, m);
            assert!(inked(&row, 0, word * m.cw) > 20, "{text}: nothing drawn");
            // The space after the word stays clear.
            assert_eq!(
                inked(&row, word * m.cw + 1, (word + 1) * m.cw - 1),
                0,
                "{text}: overlaps"
            );
            assert!(
                row.edges.windows(2).all(|w| w[0] <= w[1]),
                "{text}: {:?}",
                &row.edges[..=word]
            );
            assert_eq!(row.edges[word], (word * m.cw) as f32);
        }
    }

    #[test]
    fn latin_is_on_the_grid_and_blank_rows_cost_nothing() {
        load_fonts();
        let mut r = Raster::default();
        let m = r.measure(16.0, 1.45, 1.0);
        let row = r.row(&cells("hello"), m);
        assert_eq!(row.edges[3], (3 * m.cw) as f32);
        assert!(row.w <= 6 * m.cw);
        assert_eq!(r.row(&cells(""), m).rgba.len(), 0);
        assert_eq!(cell_at(&row.edges, (m.cw * 2 + 1) as f32), (2, false));
        assert_eq!(cell_at(&row.edges, 1e9), (39, true));
    }
}
