//! One terminal pane: its session, what it shows, scrolling and selection.

use crate::{
    config::{CursorShape, Profile},
    containers::Container,
    palette::{self, Colors, Rgb},
    procs::{Kind, Running},
    render::{Cell, Metric, Raster, style},
    search::Query,
    session::{Session, lock},
    snapshot::{self, Look},
    view::{Cursor, Frame, RowImage},
};
use alacritty_terminal::{
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{TermMode, search::Match},
    vte::ansi::CursorShape as TermCursor,
};
use iced::{Color, Size, advanced::image};
use nexus_motion::Spring;
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    rc::Rc,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

/// Scrolling on its way: a wheel step gliding, or a flick coasting.
#[derive(Debug, Clone, Default)]
pub enum Glide {
    #[default]
    Still,
    To(Spring, Instant),
    /// Lines per second, and when it was last moved on.
    Coast(f32, Instant),
}

#[derive(Debug, Clone, Default)]
pub struct Search {
    pub query: Query,
    pub matches: Vec<Match>,
    pub current: usize,
    pub error: Option<String>,
}

pub struct Pane {
    pub session: Session,
    pub profile: String,
    pub container: Option<Container>,
    pub running: Running,
    /// Runs a given command rather than a shell, so it is busy until it ends.
    pub command_only: bool,
    pub title: Option<String>,
    pub read_only: bool,
    /// Lines scrolled up from the bottom, in parts of a line.
    pub pos: f32,
    offset: usize,
    pub glide: Glide,
    /// Room for text, in logical pixels.
    pub area: Size,
    pub frame: Frame,
    cache: HashMap<u64, (Option<RowImage>, Rc<Vec<f32>>)>,
    /// Cell edges of each visible row, in logical pixels.
    pub edges: Vec<Rc<Vec<f32>>>,
    pub search: Search,
    /// Link under the pointer.
    pub hover: Option<(Point, Point, String)>,
    /// Where the pointer was when `hover` was found.
    pub hover_at: Option<Point>,
    pub selecting: bool,
    /// The button a program that reads the mouse has been told about.
    pub held: Option<u8>,
    pub last_click: Option<(Instant, Point, u8)>,
    pub last_report: Option<(usize, usize)>,
    pub pan: (Instant, f32),
    pub flash: Option<Instant>,
    /// When the bell was last let through.
    pub rang: Option<Instant>,
    pub blinks: bool,
    pub command: Option<(Instant, String)>,
    pub marks_commands: bool,
    pub started: Instant,
    pub last_exit: Option<i32>,
    pub ran: u64,
}

pub struct Draw<'a> {
    pub colors: Colors,
    pub metric: Metric,
    pub scale: f32,
    pub profile: &'a Profile,
    pub cursor: CursorShape,
    pub cursor_on: bool,
    pub blink_shown: bool,
    pub blink_text: bool,
    pub bold_is_bright: bool,
    pub focused: bool,
    pub padding: (f32, f32),
    pub outline: bool,
    pub glide: bool,
}

pub fn color(c: Rgb, a: f32) -> Color {
    Color {
        a,
        ..Color::from_rgb8(c[0], c[1], c[2])
    }
}

impl Pane {
    pub fn new(session: Session, profile: String, container: Option<Container>) -> Self {
        Self {
            session,
            profile,
            container,
            running: Running::default(),
            command_only: false,
            title: None,
            read_only: false,
            pos: 0.0,
            offset: 0,
            glide: Glide::Still,
            area: Size::new(800.0, 500.0),
            frame: Frame::default(),
            cache: HashMap::new(),
            edges: Vec::new(),
            search: Search::default(),
            hover: None,
            hover_at: None,
            selecting: false,
            held: None,
            last_click: None,
            last_report: None,
            pan: (Instant::now(), 0.0),
            flash: None,
            rang: None,
            blinks: false,
            command: None,
            marks_commands: false,
            started: Instant::now(),
            last_exit: None,
            ran: 0,
        }
    }

    pub fn mode(&self) -> TermMode {
        *lock(&self.session.term).mode()
    }

    pub fn history(&self) -> usize {
        lock(&self.session.term).history_size()
    }

    /// Scroll so that `pos` lines of history are above the bottom edge.
    pub fn scroll_to(&mut self, pos: f32) {
        let mut term = lock(&self.session.term);
        self.pos = pos.clamp(0.0, term.history_size() as f32);
        let want = self.pos.floor() as usize;
        let have = term.grid().display_offset();
        if want != have {
            term.scroll_display(Scroll::Delta(want as i32 - have as i32));
        }
        self.offset = want;
    }

    pub fn to_bottom(&mut self) {
        self.glide = Glide::Still;
        self.scroll_to(0.0);
    }

    /// Move the animation on; `true` while there is more to do.
    pub fn animate(&mut self) -> bool {
        match self.glide.clone() {
            Glide::Still => false,
            Glide::To(spring, from) => {
                let now = from.elapsed();
                self.scroll_to(spring.value(now) as f32);
                if spring.is_done(now) {
                    self.glide = Glide::Still;
                }
                true
            }
            Glide::Coast(speed, last) => {
                // Nothing moves while the fingers may still be down.
                let dt = last.elapsed().as_secs_f32().min(0.05);
                if self.pan.0.elapsed() < Duration::from_millis(40) {
                    self.glide = Glide::Coast(speed, Instant::now());
                    return true;
                }
                let next = speed * (-4.0 * dt).exp();
                let before = self.pos;
                self.scroll_to(self.pos + speed * dt);
                self.glide = if next.abs() < 1.0 || (self.pos == before && dt > 0.0) {
                    // Stop on a whole line.
                    let rest = self.pos.round();
                    self.scroll_to(rest);
                    Glide::Still
                } else {
                    Glide::Coast(next, Instant::now())
                };
                true
            }
        }
    }

    /// A wheel step, glided.
    pub fn wheel(&mut self, lines: f32, smooth: bool) {
        let target = match &self.glide {
            Glide::To(s, _) => s.target() as f32 + lines,
            _ => self.pos.round() + lines,
        }
        .clamp(0.0, self.history() as f32);
        if smooth {
            let spring = Spring::new(
                self.pos.into(),
                target.into(),
                Duration::ZERO,
                Duration::from_millis(160),
            );
            self.glide = Glide::To(spring, Instant::now());
        } else {
            self.glide = Glide::Still;
            self.scroll_to(target);
        }
    }

    /// Touchpad movement in lines; the speed is kept for the coasting after.
    pub fn pan(&mut self, lines: f32, coast: bool) {
        let dt = self.pan.0.elapsed().as_secs_f32();
        let speed = if dt < 0.1 {
            0.6 * (lines / dt.max(0.008)) + 0.4 * self.pan.1
        } else {
            0.0
        };
        self.pan = (Instant::now(), speed);
        self.scroll_to(self.pos + lines);
        self.glide = if coast && speed.abs() > 4.0 {
            Glide::Coast(speed.clamp(-300.0, 300.0), Instant::now())
        } else {
            Glide::Still
        };
    }

    /// Grid position and half of the cell under a point in the text area.
    pub fn point_at(&self, p: iced::Point, cell: Size) -> (Point, Side, usize, usize) {
        let term = lock(&self.session.term);
        let (cols, lines) = (term.columns(), term.screen_lines());
        let frac = self.pos - self.pos.floor();
        let row = ((p.y / cell.height) - frac).floor().max(-1.0) as i32;
        let row = row.min(lines as i32 - 1);
        let (col, right) = match self.edges.get((row + 1).max(0) as usize) {
            Some(e) => crate::render::cell_at(e, p.x.max(0.0)),
            None => (0, false),
        };
        let col = col.min(cols.saturating_sub(1));
        let line = (row - term.grid().display_offset() as i32).max(-(term.history_size() as i32));
        (
            Point::new(Line(line), Column(col)),
            if right { Side::Right } else { Side::Left },
            col,
            row.max(0) as usize,
        )
    }

    pub fn select_start(&mut self, kind: SelectionType, p: Point, side: Side) {
        lock(&self.session.term).selection = Some(Selection::new(kind, p, side));
        self.selecting = true;
    }

    pub fn select_to(&mut self, p: Point, side: Side) {
        if let Some(s) = lock(&self.session.term).selection.as_mut() {
            s.update(p, side);
        }
    }

    pub fn select_all(&mut self) {
        let mut term = lock(&self.session.term);
        let start = Point::new(term.topmost_line(), Column(0));
        let end = Point::new(Line(term.screen_lines() as i32 - 1), term.last_column());
        let mut s = Selection::new(SelectionType::Simple, start, Side::Left);
        s.update(end, Side::Right);
        term.selection = Some(s);
    }

    pub fn select_none(&mut self) {
        lock(&self.session.term).selection = None;
    }

    pub fn selection(&self) -> Option<String> {
        lock(&self.session.term)
            .selection_to_string()
            .filter(|s| !s.is_empty())
    }

    pub fn run_search(&mut self) {
        let term = lock(&self.session.term);
        match crate::search::find_all(&term, &self.search.query) {
            Ok(m) => {
                self.search.current = m.len().saturating_sub(1);
                self.search.matches = m;
                self.search.error = None;
            }
            Err(e) => {
                self.search.matches.clear();
                self.search.error = Some(e);
            }
        }
    }

    /// Step to another match and bring it into view. `back` goes to older text.
    pub fn step_search(&mut self, back: bool) {
        let n = self.search.matches.len();
        if n > 0 {
            self.search.current = (self.search.current + if back { n - 1 } else { 1 }) % n;
        }
        self.show_match();
    }

    pub fn show_match(&mut self) {
        let Some(m) = self.search.matches.get(self.search.current) else {
            return;
        };
        let line = m.start().line.0;
        let lines = lock(&self.session.term).screen_lines() as i32;
        let top = -(self.pos.floor() as i32);
        if line < top || line >= top + lines {
            self.glide = Glide::Still;
            self.scroll_to((lines / 2 - line).max(0) as f32);
        }
    }

    pub fn flashing(&self) -> bool {
        self.flash
            .is_some_and(|t| t.elapsed() < Duration::from_millis(120))
    }

    /// Bring the frame up to date with the emulator.
    pub fn refresh(&mut self, raster: &mut Raster, d: &Draw<'_>) {
        // Cleared first: output arriving during the copy asks again.
        self.session.dirty.store(false, Ordering::Release);
        let scale = d.scale;
        let m = d.metric;
        let cell = Size::new(m.cw as f32 / scale, m.ch as f32 / scale);
        let mut rows: Vec<Vec<Cell>> = Vec::new();
        let cursor;
        let history;
        let lines;
        let mut blinks = false;
        {
            let term = lock(&self.session.term);
            history = term.history_size();
            lines = term.screen_lines();
            let have = term.grid().display_offset();
            // Output moved the view; keep the same text in front.
            if have != self.offset {
                self.pos = if have == 0 {
                    0.0
                } else {
                    have as f32 + self.pos.fract()
                };
                self.offset = have;
            }
            let look = Look {
                colors: &d.colors,
                bold_is_bright: d.bold_is_bright,
                blink_shown: d.blink_shown,
                blink_text: d.blink_text,
                matches: &self.search.matches,
                current: self.search.matches.get(self.search.current),
                hover: self.hover.as_ref().map(|h| (h.0, h.1)),
            };
            // One line more above, for the part of it smooth scrolling shows.
            for r in -1..lines as i32 {
                let mut cells = Vec::new();
                blinks |= snapshot::line(&term, &look, r - have as i32, &mut cells);
                rows.push(cells);
            }
            let p = term.grid().cursor.point;
            let shown = term.mode().contains(TermMode::SHOW_CURSOR);
            let row = p.line.0 + have as i32;
            cursor = (shown && row < lines as i32).then(|| {
                (
                    row as usize,
                    p.column.0.min(term.columns() - 1),
                    term.cursor_style().shape,
                )
            });
        }
        self.blinks = blinks;
        let frac = self.pos - self.pos.floor();
        let mut used = HashMap::with_capacity(rows.len());
        let mut pictures = Vec::with_capacity(rows.len());
        self.edges.clear();
        for (i, cells) in rows.iter().enumerate() {
            let mut h = DefaultHasher::new();
            cells.hash(&mut h);
            (
                m.cw,
                m.ch,
                m.size.to_bits(),
                scale.to_bits(),
                raster.ligatures,
            )
                .hash(&mut h);
            raster.family.hash(&mut h);
            raster.under = (d.profile.opacity >= 1.0).then_some(d.colors.bg);
            raster.under.hash(&mut h);
            let key = h.finish();
            let entry = self
                .cache
                .remove(&key)
                .or_else(|| used.get(&key).cloned())
                .unwrap_or_else(|| {
                    let row = raster.row(cells, m);
                    let edges = Rc::new(row.edges.iter().map(|e| e / scale).collect::<Vec<_>>());
                    let image = (row.w > 0).then(|| RowImage {
                        width: row.w as u32,
                        handle: image::Handle::from_rgba(row.w as u32, row.h as u32, row.rgba),
                    });
                    (image, edges)
                });
            used.insert(key, entry.clone());
            let y = (i as f32 - 1.0 + frac) * cell.height;
            pictures.push((y, entry.0.clone()));
            self.edges.push(entry.1);
        }
        self.cache = used;
        // The line above the top is only drawn while part of it shows.
        if frac == 0.0 {
            pictures[0].1 = None;
        }

        let cursor = cursor.and_then(|(row, col, shape)| {
            let edges = self.edges.get(row + 1)?;
            let shape = match (shape, d.cursor) {
                (TermCursor::Block, CursorShape::Beam) => d.cursor,
                (TermCursor::Underline, _) => CursorShape::Underline,
                (TermCursor::Beam, _) => CursorShape::Beam,
                (TermCursor::HollowBlock, _) => CursorShape::Block,
                _ => d.cursor,
            };
            let cells = &rows[row + 1];
            let (x, mut w) = (edges[col], edges[col + 1] - edges[col]);
            if cells[col].style & style::WIDE != 0 && col + 2 < edges.len() {
                w = edges[col + 2] - edges[col];
            }
            let under =
                (shape == CursorShape::Block && d.focused && cells[col].c != ' ').then(|| {
                    let mut one = cells[col].clone();
                    one.fg = d.colors.bg;
                    one.bg = None;
                    let mut line = vec![one];
                    if line[0].style & style::WIDE != 0 {
                        line.push(Cell {
                            style: style::SPACER,
                            c: ' ',
                            ..line[0].clone()
                        });
                    }
                    raster.under = None;
                    let r = raster.row(&line, m);
                    RowImage {
                        width: r.w as u32,
                        handle: image::Handle::from_rgba(r.w as u32, r.h as u32, r.rgba),
                    }
                });
            Some(Cursor {
                x,
                y: (row as f32 + frac) * cell.height,
                w,
                shape,
                color: color(d.colors.cursor, 1.0),
                under,
                visible: d.cursor_on,
            })
        });
        let total = (history + lines) as f32;
        let scrollbar = (self.pos > 0.0 && history > 0)
            .then(|| ((history as f32 - self.pos) / total, lines as f32 / total));
        self.frame = Frame {
            rows: pictures,
            background: color(d.colors.bg, d.profile.opacity),
            covered: (d.profile.opacity >= 1.0).then(|| {
                let width = self.edges.first().and_then(|e| e.last()).copied();
                Size::new(width.unwrap_or(0.0), lines as f32 * cell.height)
            }),
            cursor,
            cell,
            scale,
            padding: d.padding,
            scrollbar,
            flash: self.flashing().then(|| color(d.colors.fg, 0.12)),
            focused: d.focused,
            outline: d.outline.then(|| color(palette::index(&d.colors, 3), 1.0)),
            glide: d.glide,
        };
    }

    /// How the tab is marked: a container tab stays one while its shell waits.
    pub fn kind(&self) -> Kind {
        match self.running.kind {
            Kind::Shell | Kind::Command if self.container.is_some() => Kind::Container,
            k => k,
        }
    }

    pub fn busy(&self) -> bool {
        !self.session.exited() && (self.running.kind != Kind::Shell || self.command_only)
    }

    /// What is on screen, for the debug socket.
    pub fn text(&self) -> Vec<String> {
        let term = lock(&self.session.term);
        let off = term.grid().display_offset() as i32;
        (0..term.screen_lines() as i32)
            .map(|r| {
                let line = Line(r - off);
                term.bounds_to_string(
                    Point::new(line, Column(0)),
                    Point::new(line, term.last_column()),
                )
                .trim_end()
                .to_string()
            })
            .collect()
    }
}
