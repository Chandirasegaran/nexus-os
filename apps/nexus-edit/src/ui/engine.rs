//! Where letters are on screen. Only the lines in view are shaped, and a very
//! long line is cut into pieces, so that neither a large file nor one line of
//! five million characters costs more than a screen of text.

use iced::advanced::graphics::text::Paragraph;
use iced::advanced::text::{self, Paragraph as _, Span, Text, Wrapping};
use iced::{Color, Pixels, Point, Size, alignment};
use nexus_edit::buffer::{Buffer, line_end};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;

/// A line longer than this is cut up.
const LONG: usize = 4000;
/// The length of a piece when lines do not wrap.
const PIECE: usize = 1000;
const KEPT: usize = 1200;

/// The colours of a source range, as character offsets within the piece.
pub type Paint = Vec<(Range<usize>, Color)>;

#[derive(Debug, Clone, Copy)]
struct Cluster {
    start: usize,
    end: usize,
    x0: f32,
    x1: f32,
    rtl: bool,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub top: f32,
    pub height: f32,
    /// Bytes of the shown text in this row.
    from: usize,
    to: usize,
    clusters: Vec<Cluster>,
    pub width: f32,
}

/// One laid-out piece of a line.
pub struct Piece {
    pub para: Paragraph,
    pub rows: Vec<Row>,
    shown: String,
    /// The byte of `shown` for each source character, and one for the end.
    bytes: Vec<usize>,
    pub height: f32,
    pub width: f32,
}

impl Piece {
    pub fn chars(&self) -> usize {
        self.bytes.len() - 1
    }

    fn graphemes(&self, a: usize, b: usize) -> Vec<usize> {
        self.shown[a..b]
            .grapheme_indices(true)
            .map(|(i, _)| a + i)
            .collect()
    }

    /// The row and x before the source character `at`.
    pub fn spot(&self, at: usize) -> (usize, f32) {
        let byte = self.bytes[at.min(self.chars())];
        for (i, row) in self.rows.iter().enumerate() {
            let last = i + 1 == self.rows.len();
            if byte >= row.to && !last {
                continue;
            }
            if let Some(c) = row
                .clusters
                .iter()
                .find(|c| c.start <= byte && byte < c.end)
            {
                let parts = self.graphemes(c.start, c.end);
                let n = parts.iter().filter(|&&p| p < byte).count() as f32;
                let f = n / parts.len().max(1) as f32;
                let w = c.x1 - c.x0;
                return (i, if c.rtl { c.x1 - w * f } else { c.x0 + w * f });
            }
            // The end of the row.
            return match row.clusters.iter().max_by_key(|c| c.end) {
                Some(c) => (i, if c.rtl { c.x0 } else { c.x1 }),
                None => (i, 0.0),
            };
        }
        (0, 0.0)
    }

    fn char_of(&self, byte: usize) -> usize {
        match self.bytes.binary_search(&byte) {
            Ok(i) => {
                // Hidden characters share a byte: take the first.
                let mut i = i;
                while i > 0 && self.bytes[i - 1] == byte {
                    i -= 1;
                }
                i
            }
            Err(i) => i.saturating_sub(1),
        }
    }

    /// The source character nearest to `x` in row `row`.
    pub fn hit(&self, row: usize, x: f32) -> usize {
        let Some(r) = self.rows.get(row) else {
            return self.chars();
        };
        let last = row + 1 == self.rows.len();
        let inside = r.clusters.iter().find(|c| c.x0 <= x && x < c.x1);
        let byte = match inside {
            Some(c) => {
                let parts = self.graphemes(c.start, c.end);
                let each = (c.x1 - c.x0) / parts.len().max(1) as f32;
                let from_start = if c.rtl { c.x1 - x } else { x - c.x0 };
                let n = (from_start / each.max(0.1) + 0.5).floor() as usize;
                parts.get(n).copied().unwrap_or(c.end)
            }
            None if x <= 0.0 => r
                .clusters
                .iter()
                .min_by(|a, b| a.x0.total_cmp(&b.x0))
                .map_or(r.from, |c| if c.rtl { c.end } else { c.start }),
            None => match r.clusters.iter().max_by(|a, b| a.x1.total_cmp(&b.x1)) {
                // Past the end: in a wrapped row, stay in this row.
                Some(c) if !last => c.start,
                Some(c) => {
                    if c.rtl {
                        c.start
                    } else {
                        c.end
                    }
                }
                None => r.from,
            },
        };
        self.char_of(byte)
    }

    /// The boxes that cover the source characters `range` in row `row`.
    pub fn covers(&self, row: usize, range: Range<usize>) -> Vec<(f32, f32)> {
        let Some(r) = self.rows.get(row) else {
            return Vec::new();
        };
        let (a, b) = (
            self.bytes[range.start.min(self.chars())],
            self.bytes[range.end.min(self.chars())],
        );
        let mut boxes: Vec<(f32, f32)> = r
            .clusters
            .iter()
            .filter(|c| c.start < b && c.end > a)
            .map(|c| (c.x0, c.x1))
            .collect();
        boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out: Vec<(f32, f32)> = Vec::new();
        for (x0, x1) in boxes {
            match out.last_mut() {
                Some(last) if x0 <= last.1 + 0.5 => last.1 = last.1.max(x1),
                _ => out.push((x0, x1)),
            }
        }
        out
    }
}

/// The text as drawn: tabs filled out and control characters shown as marks.
fn shown(source: &str, tab: usize, column: usize) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(source.len());
    let mut bytes = Vec::with_capacity(source.len() + 1);
    let mut column = column;
    for c in source.chars() {
        bytes.push(out.len());
        match c {
            '\t' => {
                let n = tab - column % tab;
                out.extend(std::iter::repeat_n(' ', n));
                column += n;
                continue;
            }
            '\0'..='\x1f' => out.push(char::from_u32(0x2400 + u32::from(c)).unwrap_or('?')),
            '\x7f' => out.push('\u{2421}'),
            '\u{80}'..='\u{9f}' | '\u{2028}' | '\u{2029}' => out.push('\u{FFFD}'),
            c => out.push(c),
        }
        column += 1;
    }
    bytes.push(out.len());
    (out, bytes)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub size: f32,
    pub line: f32,
    pub advance: f32,
}

impl Metrics {
    pub fn new(size: f32) -> Self {
        let probe =
            Paragraph::with_text(text_of("0000000000", size, f32::INFINITY, Wrapping::None));
        Self {
            size,
            line: (size * 1.55).round(),
            advance: probe.min_bounds().width / 10.0,
        }
    }
}

fn text_of<C>(content: C, size: f32, width: f32, wrapping: Wrapping) -> Text<C> {
    Text {
        content,
        bounds: Size::new(width, f32::INFINITY),
        size: Pixels(size),
        line_height: text::LineHeight::Absolute(Pixels((size * 1.55).round())),
        font: nexus_ui::mono(),
        align_x: text::Alignment::Left,
        align_y: alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping,
    }
}

fn lay(source: &str, paint: &Paint, tab: usize, metrics: Metrics, width: Option<f32>) -> Piece {
    let (shown, bytes) = shown(source, tab, 0);
    let mut spans: Vec<Span<'_, ()>> = Vec::with_capacity(paint.len() * 2 + 1);
    let mut at = 0;
    for (range, color) in paint {
        let a = bytes[range.start.min(bytes.len() - 1)];
        let b = bytes[range.end.min(bytes.len() - 1)];
        if a < at || b <= a {
            continue;
        }
        if a > at {
            spans.push(Span::new(&shown[at..a]));
        }
        spans.push(Span::new(&shown[a..b]).color(*color));
        at = b;
    }
    if at < shown.len() {
        spans.push(Span::new(&shown[at..]));
    }
    let wrapping = if width.is_some() {
        Wrapping::WordOrGlyph
    } else {
        Wrapping::None
    };
    let para = Paragraph::with_spans(text_of(
        &spans[..],
        metrics.size,
        width.unwrap_or(1.0e7),
        wrapping,
    ));
    let mut rows = Vec::new();
    let mut widest = 0.0f32;
    for run in para.buffer().layout_runs() {
        let mut clusters: Vec<Cluster> = Vec::with_capacity(run.glyphs.len());
        for g in run.glyphs {
            match clusters.last_mut() {
                Some(c) if c.start == g.start && c.end == g.end => {
                    c.x0 = c.x0.min(g.x);
                    c.x1 = c.x1.max(g.x + g.w);
                }
                _ => clusters.push(Cluster {
                    start: g.start,
                    end: g.end,
                    x0: g.x,
                    x1: g.x + g.w,
                    rtl: g.level.is_rtl(),
                }),
            }
        }
        let from = clusters.iter().map(|c| c.start).min().unwrap_or(0);
        let to = clusters.iter().map(|c| c.end).max().unwrap_or(shown.len());
        widest = widest.max(run.line_w);
        rows.push(Row {
            top: run.line_top,
            height: metrics.line,
            from,
            to,
            clusters,
            width: run.line_w,
        });
    }
    if rows.is_empty() {
        rows.push(Row {
            top: 0.0,
            height: metrics.line,
            from: 0,
            to: 0,
            clusters: Vec::new(),
            width: 0.0,
        });
    }
    let height = rows.len() as f32 * metrics.line;
    Piece {
        para,
        rows,
        shown,
        bytes,
        height,
        width: widest,
    }
}

/// Pieces already laid out, by what went into them.
#[derive(Default)]
pub struct Cache {
    kept: RefCell<HashMap<u64, Rc<Piece>>>,
}

impl Cache {
    pub fn clear(&self) {
        self.kept.borrow_mut().clear();
    }

    pub fn get(
        &self,
        source: &str,
        paint: &Paint,
        tab: usize,
        metrics: Metrics,
        width: Option<f32>,
    ) -> Rc<Piece> {
        let mut h = DefaultHasher::new();
        source.hash(&mut h);
        tab.hash(&mut h);
        metrics.size.to_bits().hash(&mut h);
        width.map(f32::to_bits).hash(&mut h);
        for (r, c) in paint {
            r.hash(&mut h);
            c.into_rgba8().hash(&mut h);
        }
        let key = h.finish();
        if let Some(p) = self.kept.borrow().get(&key) {
            return p.clone();
        }
        let piece = Rc::new(lay(source, paint, tab, metrics, width));
        let mut kept = self.kept.borrow_mut();
        if kept.len() >= KEPT {
            kept.clear();
        }
        kept.insert(key, piece.clone());
        piece
    }
}

/// How the lines are cut into pieces.
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub metrics: Metrics,
    /// The room for text.
    pub width: f32,
    pub height: f32,
    pub wrap: bool,
}

/// The top of the view: a line, a piece of it, and pixels into that piece.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Anchor {
    pub line: usize,
    pub piece: usize,
    pub off: f32,
}

impl Frame {
    pub fn line_chars(buf: &Buffer, line: usize) -> usize {
        line_end(&buf.rope, line) - buf.rope.line_to_char(line)
    }

    /// The length of the pieces of a line of `chars` characters.
    pub fn step(&self, chars: usize) -> usize {
        if chars <= LONG {
            chars.max(1)
        } else if self.wrap {
            let columns = (self.width / self.metrics.advance).floor().max(1.0) as usize;
            columns * (PIECE / columns).max(1)
        } else {
            PIECE
        }
    }

    pub fn pieces(&self, buf: &Buffer, line: usize) -> usize {
        let chars = Self::line_chars(buf, line);
        chars.div_ceil(self.step(chars)).max(1)
    }

    /// The source text of a piece and the place of its first character.
    pub fn source(&self, buf: &Buffer, line: usize, piece: usize) -> (usize, String) {
        let start = buf.rope.line_to_char(line);
        let chars = Self::line_chars(buf, line);
        let step = self.step(chars);
        let a = (piece * step).min(chars);
        let b = (a + step).min(chars);
        (start + a, buf.rope.slice(start + a..start + b).to_string())
    }

    pub fn wrap_width(&self) -> Option<f32> {
        self.wrap
            .then_some(self.width.max(self.metrics.advance * 4.0))
    }
}

/// The colours of a line, given its number, the column the piece starts at and
/// its text.
pub type Painter<'a> = Box<dyn Fn(usize, usize, &str) -> Paint + 'a>;

/// What the text draws and hits: a buffer, seen through a frame.
pub struct Seen<'a> {
    pub buf: &'a Buffer,
    pub frame: Frame,
    pub cache: &'a Cache,
    pub paint: Painter<'a>,
}

impl Seen<'_> {
    pub fn piece(&self, line: usize, piece: usize) -> (usize, Rc<Piece>) {
        let (at, source) = self.frame.source(self.buf, line, piece);
        let column = at - self.buf.rope.line_to_char(line);
        let paint = (self.paint)(line, column, &source);
        let laid = self.cache.get(
            &source,
            &paint,
            self.buf.tab,
            self.frame.metrics,
            self.frame.wrap_width(),
        );
        (at, laid)
    }

    fn lines(&self) -> usize {
        self.buf.rope.len_lines()
    }

    /// The height of a line, or of one piece of it when wrapping.
    fn height(&self, line: usize, piece: usize) -> f32 {
        if self.frame.wrap {
            self.piece(line, piece).1.height
        } else {
            self.frame.metrics.line
        }
    }

    fn pieces(&self, line: usize) -> usize {
        if self.frame.wrap {
            self.frame.pieces(self.buf, line)
        } else {
            1
        }
    }

    pub fn next(&self, line: usize, piece: usize) -> Option<(usize, usize)> {
        if piece + 1 < self.pieces(line) {
            Some((line, piece + 1))
        } else {
            (line + 1 < self.lines()).then_some((line + 1, 0))
        }
    }

    pub fn prev(&self, line: usize, piece: usize) -> Option<(usize, usize)> {
        if piece > 0 {
            Some((line, piece - 1))
        } else {
            let line = line.checked_sub(1)?;
            Some((line, self.pieces(line) - 1))
        }
    }

    /// Bring an anchor back inside the text after a move or an edit.
    pub fn settle(&self, a: Anchor) -> Anchor {
        let line = a.line.min(self.lines() - 1);
        let mut at = Anchor {
            line,
            piece: a.piece.min(self.pieces(line) - 1),
            off: if a.line >= self.lines() { 0.0 } else { a.off },
        };
        while at.off < 0.0 {
            let Some((l, p)) = self.prev(at.line, at.piece) else {
                at.off = 0.0;
                break;
            };
            at = Anchor {
                line: l,
                piece: p,
                off: at.off + self.height(l, p),
            };
        }
        loop {
            let h = self.height(at.line, at.piece);
            if at.off < h {
                break;
            }
            let Some((l, p)) = self.next(at.line, at.piece) else {
                break;
            };
            at = Anchor {
                line: l,
                piece: p,
                off: at.off - h,
            };
        }
        // The last line stays at the bottom, not above it.
        let mut below = -at.off;
        let mut walk = Some((at.line, at.piece));
        while let Some((l, p)) = walk {
            below += self.height(l, p);
            if below >= self.frame.height {
                return at;
            }
            walk = self.next(l, p);
        }
        let short = self.frame.height - below;
        if at.line == 0 && at.piece == 0 && at.off <= 0.0 {
            return Anchor::default();
        }
        let mut at = Anchor {
            off: at.off - short,
            ..at
        };
        while at.off < 0.0 {
            let Some((l, p)) = self.prev(at.line, at.piece) else {
                return Anchor::default();
            };
            at = Anchor {
                line: l,
                piece: p,
                off: at.off + self.height(l, p),
            };
        }
        at
    }

    /// The line, piece and offset in it of a place in the text.
    pub fn locate(&self, at: usize) -> (usize, usize, usize) {
        let line = self.buf.rope.char_to_line(at);
        let chars = Frame::line_chars(self.buf, line);
        let column = (at - self.buf.rope.line_to_char(line)).min(chars);
        let step = self.frame.step(chars);
        let mut piece = column / step;
        if piece > 0 && column == chars && column.is_multiple_of(step) {
            piece -= 1;
        }
        (line, piece, column - piece * step)
    }

    /// Where a place is from the left of the text, without scrolling.
    pub fn x_of(&self, at: usize) -> f32 {
        let (line, piece, inside) = self.locate(at);
        let laid = self.piece(line, piece).1;
        let (_, x) = laid.spot(inside);
        x + self.left_of(line, piece)
    }

    pub fn left_of(&self, line: usize, piece: usize) -> f32 {
        if self.frame.wrap {
            0.0
        } else {
            let chars = Frame::line_chars(self.buf, line);
            (piece * self.frame.step(chars)) as f32 * self.frame.metrics.advance
        }
    }

    /// The place one row up or down, as close to `x` as the row allows.
    pub fn vertical(&self, at: usize, down: bool, x: f32) -> usize {
        let (mut line, mut piece, inside) = self.locate(at);
        let laid = self.piece(line, piece).1;
        let (row, _) = laid.spot(inside);
        let row = if down {
            if row + 1 < laid.rows.len() {
                Some(row + 1)
            } else {
                None
            }
        } else {
            row.checked_sub(1)
        };
        let row = match row {
            Some(r) => r,
            None => {
                let to = if self.frame.wrap {
                    if down {
                        self.next(line, piece)
                    } else {
                        self.prev(line, piece)
                    }
                } else if down {
                    (line + 1 < self.lines()).then_some((line + 1, 0))
                } else {
                    line.checked_sub(1).map(|l| (l, 0))
                };
                let Some((l, p)) = to else {
                    return if down { self.buf.rope.len_chars() } else { 0 };
                };
                (line, piece) = (l, p);
                if down {
                    0
                } else {
                    self.piece(line, piece).1.rows.len() - 1
                }
            }
        };
        if !self.frame.wrap {
            return self.at_x(line, x);
        }
        let (start, laid) = self.piece(line, piece);
        start + laid.hit(row, x)
    }

    /// Without wrapping: the place in `line` at `x` from the start of text.
    fn at_x(&self, line: usize, x: f32) -> usize {
        let chars = Frame::line_chars(self.buf, line);
        let step = self.frame.step(chars);
        let pieces = chars.div_ceil(step).max(1);
        let piece = if pieces == 1 {
            0
        } else {
            ((x / self.frame.metrics.advance / step as f32) as usize).min(pieces - 1)
        };
        let (start, laid) = self.piece(line, piece);
        start + laid.hit(0, x - self.left_of(line, piece))
    }

    /// The place under a point of the text area.
    pub fn hit(&self, top: Anchor, left: f32, point: Point) -> usize {
        let mut y = -top.off;
        let (mut line, mut piece) = (top.line, top.piece);
        if point.y < y {
            return self.vertical(self.first_at(line, piece), false, point.x + left);
        }
        loop {
            let h = self.height(line, piece);
            if point.y < y + h {
                if !self.frame.wrap {
                    return self.at_x(line, point.x + left);
                }
                let (start, laid) = self.piece(line, piece);
                let row = ((point.y - y) / self.frame.metrics.line).floor().max(0.0) as usize;
                return start + laid.hit(row, point.x);
            }
            y += h;
            match self.next(line, piece) {
                Some(n) => (line, piece) = n,
                None => return self.buf.rope.len_chars(),
            }
        }
    }

    fn first_at(&self, line: usize, piece: usize) -> usize {
        self.frame.source(self.buf, line, piece).0
    }

    /// The top that shows the place `at`, moving as little as it can.
    pub fn reveal(&self, top: Anchor, at: usize) -> Anchor {
        let top = self.settle(top);
        let (line, piece, inside) = self.locate(at);
        let piece_key = if self.frame.wrap { piece } else { 0 };
        let (row, _) = self.piece(line, piece).1.spot(inside);
        let row_top = if self.frame.wrap {
            row as f32 * self.frame.metrics.line
        } else {
            0.0
        };
        let row_bottom = row_top + self.frame.metrics.line;
        let above = Anchor {
            line,
            piece: piece_key,
            off: row_top,
        };
        if (line, piece_key) < (top.line, top.piece)
            || ((line, piece_key) == (top.line, top.piece) && row_top < top.off)
        {
            return self.settle(above);
        }
        // Walk down from the top: is it on screen?
        let mut y = -top.off;
        let mut walk = Some((top.line, top.piece));
        while let Some((l, p)) = walk {
            if (l, p) == (line, piece_key) {
                if y + row_bottom <= self.frame.height {
                    return top;
                }
                break;
            }
            y += self.height(l, p);
            if y > self.frame.height {
                break;
            }
            walk = self.next(l, p);
        }
        self.settle(Anchor {
            line,
            piece: piece_key,
            off: row_bottom - self.frame.height,
        })
    }
}
