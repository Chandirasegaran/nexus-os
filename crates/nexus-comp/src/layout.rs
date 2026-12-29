//! Window geometry: snapping, seams, resizing and the overview grid.
//! Everything here is plain arithmetic on outer rectangles.

use smithay::utils::{Logical, Point, Rectangle, Size};
use std::sync::atomic::{AtomicI32, Ordering};

pub type Rect = Rectangle<i32, Logical>;

/// Space around and between snapped windows.
pub const GAP: i32 = 12;

static GAP_NOW: AtomicI32 = AtomicI32::new(GAP);

/// The space between snapped windows, as the settings have it.
pub fn gap() -> i32 {
    GAP_NOW.load(Ordering::Relaxed)
}

pub fn set_gap(gap: i32) {
    GAP_NOW.store(gap.clamp(0, 48), Ordering::Relaxed);
}

/// How close to a screen edge a dragged pointer must be to snap.
const EDGE: f64 = 14.0;
/// How close to the top or bottom a side snap turns into a quarter.
const CORNER: f64 = 120.0;
/// How far outside and inside a window's border resizing starts.
pub const BORDER_OUT: f64 = 8.0;
pub const BORDER_IN: f64 = 4.0;
const BORDER_CORNER: f64 = 16.0;
/// How far around a window that draws its own frame resizing starts. All of it
/// lies outside, so it is as wide as the two parts of our own border together.
const BORDER_AROUND: f64 = BORDER_OUT + BORDER_IN;

/// Where a snapped window sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Zone {
    pub fn is_left(self) -> bool {
        matches!(self, Zone::Left | Zone::TopLeft | Zone::BottomLeft)
    }
    fn is_top(self) -> bool {
        matches!(self, Zone::TopLeft | Zone::TopRight)
    }
    fn is_bottom(self) -> bool {
        matches!(self, Zone::BottomLeft | Zone::BottomRight)
    }
    pub fn name(self) -> &'static str {
        match self {
            Zone::Left => "left",
            Zone::Right => "right",
            Zone::TopLeft => "top-left",
            Zone::TopRight => "top-right",
            Zone::BottomLeft => "bottom-left",
            Zone::BottomRight => "bottom-right",
        }
    }
}

/// What a window can be dragged into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snap {
    Zone(Zone),
    Maximize,
}

/// Where the shared edges of snapped windows are, as fractions of the work area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Split {
    pub x: f64,
    pub y: f64,
}

impl Default for Split {
    fn default() -> Self {
        Self { x: 0.5, y: 0.5 }
    }
}

impl Split {
    pub fn clamped(self) -> Self {
        let c = |v: f64| {
            if v.is_finite() {
                v.clamp(0.22, 0.78)
            } else {
                0.5
            }
        };
        Self {
            x: c(self.x),
            y: c(self.y),
        }
    }
}

/// The x of the middle of the vertical gap, and the y of the horizontal one.
fn middle(work: Rect, split: Split) -> (i32, i32) {
    let inner = |len: i32, f: f64| gap() + (f64::from(len - 2 * gap()) * f).round() as i32;
    (
        work.loc.x + inner(work.size.w, split.x),
        work.loc.y + inner(work.size.h, split.y),
    )
}

pub fn zone_rect(zone: Zone, work: Rect, split: Split) -> Rect {
    let (cx, cy) = middle(work, split);
    let h = gap() / 2;
    let (x0, x1) = if zone.is_left() {
        (work.loc.x + gap(), cx - h)
    } else {
        (cx + h, work.loc.x + work.size.w - gap())
    };
    let (y0, y1) = if zone.is_top() {
        (work.loc.y + gap(), cy - h)
    } else if zone.is_bottom() {
        (cy + h, work.loc.y + work.size.h - gap())
    } else {
        (work.loc.y + gap(), work.loc.y + work.size.h - gap())
    };
    Rectangle::new((x0, y0).into(), ((x1 - x0).max(1), (y1 - y0).max(1)).into())
}

/// What dragging to `pos` on a screen would snap to.
pub fn snap_at(pos: Point<f64, Logical>, output: Rect) -> Option<Snap> {
    let x = pos.x - f64::from(output.loc.x);
    let y = pos.y - f64::from(output.loc.y);
    let (w, h) = (f64::from(output.size.w), f64::from(output.size.h));
    if x < -1.0 || y < -1.0 || x > w + 1.0 || y > h + 1.0 {
        return None;
    }
    let left = x < EDGE;
    if left || x > w - EDGE {
        let zone = match (left, y < CORNER, y > h - CORNER) {
            (true, true, _) => Zone::TopLeft,
            (true, _, true) => Zone::BottomLeft,
            (true, ..) => Zone::Left,
            (false, true, _) => Zone::TopRight,
            (false, _, true) => Zone::BottomRight,
            (false, ..) => Zone::Right,
        };
        return Some(Snap::Zone(zone));
    }
    (y < EDGE).then_some(Snap::Maximize)
}

/// The screen that lies `dir` of screen `from`: of those beyond its edge the
/// nearest, else the nearest whose middle is further that way.
pub fn screen_toward(
    screens: &[smithay::utils::Rectangle<i32, smithay::utils::Logical>],
    from: usize,
    dir: Direction,
) -> Option<usize> {
    let me = *screens.get(from)?;
    // Along the way, and across it; doubled, to keep halves whole.
    let seen = |r: smithay::utils::Rectangle<i32, smithay::utils::Logical>| {
        let x = (2 * r.loc.x + r.size.w) - (2 * me.loc.x + me.size.w);
        let y = (2 * r.loc.y + r.size.h) - (2 * me.loc.y + me.size.h);
        match dir {
            Direction::Left => (-x, y),
            Direction::Right => (x, y),
            Direction::Up => (-y, x),
            Direction::Down => (y, x),
        }
    };
    let beyond = |r: smithay::utils::Rectangle<i32, smithay::utils::Logical>| match dir {
        Direction::Left => r.loc.x + r.size.w <= me.loc.x,
        Direction::Right => r.loc.x >= me.loc.x + me.size.w,
        Direction::Up => r.loc.y + r.size.h <= me.loc.y,
        Direction::Down => r.loc.y >= me.loc.y + me.size.h,
    };
    screens
        .iter()
        .enumerate()
        .filter(|(i, r)| *i != from && seen(**r).0 > 0)
        .min_by_key(|(_, r)| {
            let (along, across) = seen(**r);
            (!beyond(**r), along + across.abs())
        })
        .map(|(i, _)| i)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowResult {
    Snap(Zone),
    Maximize,
    /// Back to the floating size.
    Restore,
    Minimize,
    Nothing,
}

/// Win+arrow, as Windows does it. `current` is `None` for a floating window.
pub fn arrow(current: Option<Snap>, dir: Direction) -> ArrowResult {
    use ArrowResult as R;
    use Direction as D;
    use Zone as Z;
    match current {
        None => match dir {
            D::Left => R::Snap(Z::Left),
            D::Right => R::Snap(Z::Right),
            D::Up => R::Maximize,
            D::Down => R::Minimize,
        },
        Some(Snap::Maximize) => match dir {
            D::Left => R::Snap(Z::Left),
            D::Right => R::Snap(Z::Right),
            D::Up => R::Nothing,
            D::Down => R::Restore,
        },
        Some(Snap::Zone(zone)) => match (zone, dir) {
            (Z::Left, D::Right) | (Z::Right, D::Left) => R::Restore,
            (Z::Left, D::Up) => R::Snap(Z::TopLeft),
            (Z::Left, D::Down) => R::Snap(Z::BottomLeft),
            (Z::Right, D::Up) => R::Snap(Z::TopRight),
            (Z::Right, D::Down) => R::Snap(Z::BottomRight),
            (Z::TopLeft, D::Down) | (Z::BottomLeft, D::Up) => R::Snap(Z::Left),
            (Z::TopRight, D::Down) | (Z::BottomRight, D::Up) => R::Snap(Z::Right),
            (Z::TopLeft | Z::TopRight, D::Up) => R::Maximize,
            (Z::BottomLeft | Z::BottomRight, D::Down) => R::Minimize,
            (Z::TopLeft | Z::BottomLeft, D::Right) => R::Snap(if zone == Z::TopLeft {
                Z::TopRight
            } else {
                Z::BottomRight
            }),
            (Z::TopRight | Z::BottomRight, D::Left) => R::Snap(if zone == Z::TopRight {
                Z::TopLeft
            } else {
                Z::BottomLeft
            }),
            _ => R::Nothing,
        },
    }
}

/// A shared edge of snapped windows that can be dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seam {
    pub x: bool,
    pub y: bool,
}

/// The seam under the pointer, given the zones occupied on this workspace.
pub fn seam_at(pos: Point<f64, Logical>, zones: &[Zone], work: Rect, split: Split) -> Option<Seam> {
    if !work.to_f64().contains(pos) {
        return None;
    }
    let (cx, cy) = middle(work, split);
    let reach = f64::from(gap()) / 2.0 + 1.0;
    let near_x = (pos.x - f64::from(cx)).abs() <= reach;
    let near_y = (pos.y - f64::from(cy)).abs() <= reach;
    let left = zones.iter().any(|z| z.is_left());
    let right = zones.iter().any(|z| !z.is_left());
    let x = near_x && left && right;
    // The horizontal seam exists on a side holding an upper and a lower window.
    let pair = |side: bool| {
        zones.iter().any(|z| z.is_left() == side && z.is_top())
            && zones.iter().any(|z| z.is_left() == side && z.is_bottom())
    };
    let on_left = pos.x < f64::from(cx);
    let y = near_y && (pair(on_left) || (near_x && (pair(true) || pair(false))));
    (x || y).then_some(Seam { x, y })
}

/// Lines to show in the gaps of a held or hovered seam: 4 wide, down the
/// gap between the columns and across those that have an upper and a lower
/// window.
pub fn seam_lines(seam: Seam, zones: &[Zone], work: Rect, split: Split) -> Vec<Rect> {
    let (cx, cy) = middle(work, split);
    let (x0, x1) = (work.loc.x + gap(), work.loc.x + work.size.w - gap());
    let mut lines = Vec::new();
    if seam.x {
        lines.push(Rectangle::new(
            (cx - 2, work.loc.y + gap()).into(),
            (4, (work.size.h - 2 * gap()).max(1)).into(),
        ));
    }
    if seam.y {
        let pair = |side: bool| {
            zones.iter().any(|z| z.is_left() == side && z.is_top())
                && zones.iter().any(|z| z.is_left() == side && z.is_bottom())
        };
        let from = if pair(true) { x0 } else { cx + gap() / 2 };
        let to = if pair(false) { x1 } else { cx - gap() / 2 };
        lines.push(Rectangle::new(
            (from, cy - 2).into(),
            ((to - from).max(1), 4).into(),
        ));
    }
    lines
}

/// The split that puts the seam at `pos`.
pub fn split_at(pos: Point<f64, Logical>, seam: Seam, work: Rect, old: Split) -> Split {
    let frac = |p: f64, start: i32, len: i32| {
        (p - f64::from(start + gap())) / f64::from((len - 2 * gap()).max(1))
    };
    Split {
        x: if seam.x {
            frac(pos.x, work.loc.x, work.size.w)
        } else {
            old.x
        },
        y: if seam.y {
            frac(pos.y, work.loc.y, work.size.h)
        } else {
            old.y
        },
    }
    .clamped()
}

/// Which borders a resize drags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

/// The resize border under the pointer for a window covering `rect`.
pub fn edges_at(pos: Point<f64, Logical>, rect: Rect) -> Option<Edges> {
    edges_within(pos, rect, BORDER_OUT)
}

/// The same for a window that draws its own frame, `rect` being its contents:
/// only outside them, where its shadow hangs, so that nothing the program put
/// inside is taken from it.
pub fn edges_around(pos: Point<f64, Logical>, rect: Rect) -> Option<Edges> {
    edges_within(pos, rect, BORDER_AROUND).filter(|_| !rect.to_f64().contains(pos))
}

/// What is left of `edges` for a window with these limits (0 = no limit).
pub fn possible(edges: Edges, min: Size<i32, Logical>, max: Size<i32, Logical>) -> Option<Edges> {
    let wide = max.w <= 0 || max.w > min.w;
    let high = max.h <= 0 || max.h > min.h;
    let e = Edges {
        left: edges.left && wide,
        right: edges.right && wide,
        top: edges.top && high,
        bottom: edges.bottom && high,
    };
    (e != Edges::default()).then_some(e)
}

fn edges_within(pos: Point<f64, Logical>, rect: Rect, out: f64) -> Option<Edges> {
    let r = rect.to_f64();
    let (x0, y0, x1, y1) = (r.loc.x, r.loc.y, r.loc.x + r.size.w, r.loc.y + r.size.h);
    if pos.x < x0 - out || pos.y < y0 - out || pos.x >= x1 + out || pos.y >= y1 + out {
        return None;
    }
    let mut e = Edges {
        left: pos.x < x0 + BORDER_IN,
        right: pos.x >= x1 - BORDER_IN,
        top: pos.y < y0 + BORDER_IN,
        bottom: pos.y >= y1 - BORDER_IN,
    };
    if e == Edges::default() {
        return None;
    }
    // Near the end of a border, take the corner.
    if e.left || e.right {
        e.top |= pos.y < y0 + BORDER_CORNER;
        e.bottom |= !e.top && pos.y >= y1 - BORDER_CORNER;
    }
    if e.top || e.bottom {
        e.left |= pos.x < x0 + BORDER_CORNER;
        e.right |= !e.left && pos.x >= x1 - BORDER_CORNER;
    }
    Some(e)
}

/// Clamp one client dimension to the window's limits; zero means no limit.
pub fn clamp_len(len: i32, min: i32, max: i32) -> i32 {
    let min = min.clamp(1, 16_000);
    let max = if max <= 0 { 16_000 } else { max.max(min) };
    len.clamp(min, max)
}

/// The new content size while dragging `edges` by `delta`.
pub fn resize(
    start: Size<i32, Logical>,
    edges: Edges,
    delta: (i32, i32),
    min: Size<i32, Logical>,
    max: Size<i32, Logical>,
) -> Size<i32, Logical> {
    let d = |on_low: bool, on_high: bool, v: i32| {
        if on_low {
            -v
        } else if on_high {
            v
        } else {
            0
        }
    };
    (
        clamp_len(
            start.w.saturating_add(d(edges.left, edges.right, delta.0)),
            min.w,
            max.w,
        ),
        clamp_len(
            start.h.saturating_add(d(edges.top, edges.bottom, delta.1)),
            min.h,
            max.h,
        ),
    )
        .into()
}

/// A scaled placement: `scale` about nothing, then moved to `x`, `y`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}

/// Height kept clear above the overview grid for the workspace strip.
pub const OVERVIEW_TOP: i32 = 140;
/// Room under each window of the overview for its name.
pub const OVERVIEW_NAME: i32 = 36;

/// The narrowest a window picture in the overview may be, unless the
/// window itself is narrower: smaller than this and nothing is recognised.
pub const OVERVIEW_MIN_W: f64 = 200.0;

/// The overview grid at one scroll place.
#[derive(Debug, Clone, PartialEq)]
pub struct OverviewGrid {
    pub cells: Vec<Cell>,
    pub cols: usize,
    /// The scroll place used, held inside `0..=max_scroll`.
    pub scroll: f64,
    pub max_scroll: f64,
    /// One page of scrolling: the height of the grid's window.
    pub page: f64,
}

/// Where the grid's window is inside `area`: under the strip, above the
/// bottom of the work area. What is drawn and what is clicked are both
/// cut to this, at every scroll place and scale.
pub fn overview_viewport(area: Rect) -> Rectangle<f64, Logical> {
    Rectangle::new(
        (
            f64::from(area.loc.x),
            f64::from(area.loc.y + OVERVIEW_TOP),
        )
            .into(),
        (
            f64::from(area.size.w.max(1)),
            f64::from((area.size.h - OVERVIEW_TOP - 8).max(1)),
        )
            .into(),
    )
}

/// What the grid is cut to while the overview opens and closes: the whole
/// `screen` at 0, the grid's window at 1, and between them on the way.
pub fn overview_clip(screen: Rect, area: Rect, open: f64) -> Rectangle<f64, Logical> {
    let (from, to) = (screen.to_f64(), overview_viewport(area));
    let mix = |a: f64, b: f64| a + (b - a) * open.clamp(0.0, 1.0);
    let (x, y) = (mix(from.loc.x, to.loc.x), mix(from.loc.y, to.loc.y));
    let right = mix(from.loc.x + from.size.w, to.loc.x + to.size.w);
    let bottom = mix(from.loc.y + from.size.h, to.loc.y + to.size.h);
    Rectangle::new((x, y).into(), (right - x, bottom - y).into())
}

/// Lay `windows` out as the overview grid inside `area` (the work area),
/// scrolled by `scroll`. With few windows it is the old fitted grid; with
/// many, pictures stay recognisable and the grid scrolls up and down
/// under the workspace strip instead of shrinking them.
pub fn overview_grid(windows: &[Rect], area: Rect, scroll: f64) -> OverviewGrid {
    let n = windows.len();
    let page = overview_viewport(area).size.h;
    if n == 0 {
        return OverviewGrid {
            cells: Vec::new(),
            cols: 1,
            scroll: 0.0,
            max_scroll: 0.0,
            page,
        };
    }
    let fitted_cols = match n {
        1 => 1,
        2 | 4 => 2,
        3 | 5 | 6 => 3,
        _ => (n as f64).sqrt().ceil() as usize,
    };
    let fitted = fitted_cells(windows, area, fitted_cols);
    let recognisable = windows.iter().zip(&fitted).all(|(w, c)| {
        f64::from(w.size.w.max(1)) * c.scale >= OVERVIEW_MIN_W - 1.0
            || w.size.w as f64 <= OVERVIEW_MIN_W
    });
    if recognisable {
        return OverviewGrid {
            cells: fitted,
            cols: fitted_cols,
            scroll: 0.0,
            max_scroll: 0.0,
            page,
        };
    }
    // Columns of at least the narrowest recognisable picture, plus room
    // around it; rows as tall as their tallest picture and its name.
    let cols = (((area.size.w - 48).max(1) as f64) / (OVERVIEW_MIN_W + 28.0))
        .floor()
        .clamp(1.0, n as f64) as usize;
    let cw = f64::from((area.size.w - 48).max(1)) / cols as f64;
    let scales: Vec<f64> = windows
        .iter()
        .map(|w| {
            let (ww, wh) = (f64::from(w.size.w.max(1)), f64::from(w.size.h.max(1)));
            // A tall window does not make a row taller than most of the
            // screen; its picture is then narrower, as its shape asks.
            0.9f64
                .min((cw - 28.0) / ww)
                .min(page * 0.62 / wh)
                .max(0.02)
        })
        .collect();
    let rows = n.div_ceil(cols);
    let mut row_y = Vec::with_capacity(rows);
    let mut row_h = Vec::with_capacity(rows);
    let mut y = 0.0;
    for row in 0..rows {
        let h = (row * cols..((row + 1) * cols).min(n))
            .map(|i| f64::from(windows[i].size.h.max(1)) * scales[i])
            .fold(0.0, f64::max)
            + f64::from(OVERVIEW_NAME)
            + 28.0;
        row_y.push(y);
        row_h.push(h);
        y += h;
    }
    let max_scroll = (y - page).max(0.0);
    let scroll = if scroll.is_nan() {
        0.0
    } else {
        scroll.clamp(0.0, max_scroll)
    };
    let cells = windows
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let (ww, wh) = (f64::from(w.size.w.max(1)), f64::from(w.size.h.max(1)));
            let scale = scales[i];
            let row = i / cols;
            let in_row = if row == rows - 1 {
                n - row * cols
            } else {
                cols
            };
            let x0 = f64::from(area.loc.x) + (f64::from(area.size.w) - in_row as f64 * cw) / 2.0;
            Cell {
                x: x0 + (i % cols) as f64 * cw + (cw - ww * scale) / 2.0,
                y: f64::from(area.loc.y + OVERVIEW_TOP) + row_y[row] - scroll
                    + (row_h[row] - f64::from(OVERVIEW_NAME) - wh * scale) / 2.0,
                scale,
            }
        })
        .collect();
    OverviewGrid {
        cells,
        cols,
        scroll,
        max_scroll,
        page,
    }
}

/// The old grid: everything fitted into the area at once.
fn fitted_cells(windows: &[Rect], area: Rect, cols: usize) -> Vec<Cell> {
    let n = windows.len();
    let rows = n.div_ceil(cols).max(1);
    let cw = f64::from((area.size.w - 48).max(1)) / cols as f64;
    let ch = f64::from((area.size.h - OVERVIEW_TOP - 8).max(1)) / rows as f64;
    windows
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let (ww, wh) = (f64::from(w.size.w.max(1)), f64::from(w.size.h.max(1)));
            let scale = 0.9f64.min((cw - 28.0) / ww).min((ch - 28.0 - f64::from(OVERVIEW_NAME)) / wh).max(0.02);
            let row = i / cols;
            let in_row = if row == rows - 1 {
                n - row * cols
            } else {
                cols
            };
            let x0 = f64::from(area.loc.x) + (f64::from(area.size.w) - in_row as f64 * cw) / 2.0;
            Cell {
                x: x0 + (i % cols) as f64 * cw + (cw - ww * scale) / 2.0,
                y: f64::from(area.loc.y + OVERVIEW_TOP) + row as f64 * ch
                    + (ch - f64::from(OVERVIEW_NAME) - wh * scale) / 2.0,
                scale,
            }
        })
        .collect()
}

/// The scroll place that brings window `index`, with its name, into the
/// grid's window, moving as little as it can from `scroll`.
pub fn overview_reveal(windows: &[Rect], area: Rect, index: usize, scroll: f64) -> f64 {
    let grid = overview_grid(windows, area, 0.0);
    let (Some(cell), Some(w)) = (grid.cells.get(index), windows.get(index)) else {
        return grid.scroll;
    };
    let view = overview_viewport(area);
    let top = cell.y - view.loc.y;
    let bottom = top + f64::from(w.size.h.max(1)) * cell.scale + f64::from(OVERVIEW_NAME);
    let scroll = if scroll.is_nan() {
        0.0
    } else {
        scroll.clamp(0.0, grid.max_scroll)
    };
    let wanted = if top < scroll {
        top
    } else if bottom > scroll + view.size.h {
        bottom - view.size.h
    } else {
        scroll
    };
    wanted.clamp(0.0, grid.max_scroll)
}

/// Where a window of size `thumb` dropped at `wanted` stays in the overview, and
/// how far along the free room that is, from 0 to 1 each way.
pub fn overview_put(
    wanted: Point<f64, Logical>,
    thumb: Size<f64, Logical>,
    area: Rect,
) -> (Point<f64, Logical>, Point<f64, Logical>) {
    let along = |wanted: f64, start: i32, length: i32, size: f64| {
        let room = (f64::from(length) - size).max(0.0);
        let at = (wanted - f64::from(start)).clamp(0.0, room);
        (
            f64::from(start) + at,
            if room > 0.0 { at / room } else { 0.0 },
        )
    };
    let (x, fx) = along(wanted.x, area.loc.x, area.size.w, thumb.w);
    let (y, fy) = along(
        wanted.y,
        area.loc.y + OVERVIEW_TOP,
        area.size.h - OVERVIEW_TOP - OVERVIEW_NAME,
        thumb.h,
    );
    ((x, y).into(), (fx, fy).into())
}

/// The workspace thumbnails along the top of the overview. The last entry is
/// the "new workspace" button.
pub fn strip(count: usize, area: Rect) -> Vec<Rect> {
    let n = count as i32 + 1;
    let gap = 12;
    let w = ((area.size.w - 48 - gap * (n - 1)) / n).clamp(8, 168);
    let h = (w * area.size.h / area.size.w.max(1)).clamp(8, 104);
    let total = n * w + (n - 1) * gap;
    (0..n)
        .map(|i| {
            Rectangle::new(
                (
                    area.loc.x + (area.size.w - total) / 2 + i * (w + gap),
                    area.loc.y + 16,
                )
                    .into(),
                (w, h).into(),
            )
        })
        .collect()
}

/// A window's little picture inside a workspace thumbnail, cut at the
/// thumbnail's edge: a window hanging over the screen's edge is not drawn
/// onto the next thumbnail or the "new workspace" button.
pub fn strip_window(
    slot: Rect,
    area: Rect,
    window: Rect,
) -> Option<Rectangle<f64, Logical>> {
    let k = f64::from(slot.size.w) / f64::from(area.size.w.max(1));
    let small = Rectangle::new(
        (
            f64::from(slot.loc.x) + f64::from(window.loc.x - area.loc.x) * k,
            f64::from(slot.loc.y) + f64::from(window.loc.y - area.loc.y) * k,
        )
            .into(),
        (
            f64::from(window.size.w) * k,
            f64::from(window.size.h) * k,
        )
            .into(),
    );
    small.intersection(slot.to_f64())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rectangle::new((x, y).into(), (w, h).into())
    }
    const fn p(x: f64, y: f64) -> Point<f64, Logical> {
        Point::new(x, y)
    }

    #[test]
    fn a_window_dropped_in_the_overview_stays_on_screen() {
        let area = r(0, 32, 1000, 740);
        let thumb = Size::from((200.0, 100.0));
        let (at, share) = overview_put(p(400.0, 404.0), thumb, area);
        assert_eq!((at, share), (p(400.0, 404.0), p(0.5, 0.5)));
        // Under the strip, and off the edges.
        let (at, share) = overview_put(p(-50.0, 40.0), thumb, area);
        assert_eq!((at, share), (p(0.0, 172.0), p(0.0, 0.0)));
        let (at, share) = overview_put(p(2000.0, 2000.0), thumb, area);
        assert_eq!((at, share), (p(800.0, 636.0), p(1.0, 1.0)));
        // Larger than the room.
        let (at, share) = overview_put(p(5.0, 5.0), (1200.0, 900.0).into(), area);
        assert_eq!((at, share), (p(0.0, 172.0), p(0.0, 0.0)));
    }

    #[test]
    fn halves_and_quarters_share_one_gap() {
        let work = r(0, 0, 1280, 740);
        let s = Split::default();
        let left = zone_rect(Zone::Left, work, s);
        let right = zone_rect(Zone::Right, work, s);
        assert_eq!(left, r(12, 12, 622, 716));
        assert_eq!(right.loc.x, left.loc.x + left.size.w + GAP);
        assert_eq!(right.loc.x + right.size.w, 1268);
        let tl = zone_rect(Zone::TopLeft, work, s);
        let bl = zone_rect(Zone::BottomLeft, work, s);
        assert_eq!(bl.loc.y, tl.loc.y + tl.size.h + GAP);
        assert_eq!(bl.loc.y + bl.size.h, 728);
        assert_eq!(tl.size.w, left.size.w);
    }

    #[test]
    fn zones_respect_the_output_origin() {
        let out = r(1280, 0, 1280, 800);
        assert_eq!(snap_at(p(1281.0, 400.0), out), Some(Snap::Zone(Zone::Left)));
        assert_eq!(
            snap_at(p(2559.0, 20.0), out),
            Some(Snap::Zone(Zone::TopRight))
        );
        assert_eq!(
            snap_at(p(1285.0, 790.0), out),
            Some(Snap::Zone(Zone::BottomLeft))
        );
        assert_eq!(snap_at(p(1900.0, 2.0), out), Some(Snap::Maximize));
        assert_eq!(snap_at(p(1900.0, 799.0), out), None);
        assert_eq!(snap_at(p(100.0, 400.0), out), None);
    }

    #[test]
    fn seam_moves_both_neighbours() {
        let work = r(0, 0, 1280, 740);
        let zones = [Zone::Left, Zone::TopRight, Zone::BottomRight];
        let s = Split::default();
        assert_eq!(
            seam_at(p(640.0, 100.0), &zones, work, s),
            Some(Seam { x: true, y: false })
        );
        assert_eq!(
            seam_at(p(900.0, 370.0), &zones, work, s),
            Some(Seam { x: false, y: true })
        );
        assert_eq!(seam_at(p(300.0, 370.0), &zones, work, s), None);
        assert_eq!(seam_at(p(640.0, 370.0), &[Zone::Left], work, s), None);
        let moved = split_at(p(800.0, 100.0), Seam { x: true, y: false }, work, s);
        let l = zone_rect(Zone::Left, work, moved);
        let rr = zone_rect(Zone::TopRight, work, moved);
        assert!((l.loc.x + l.size.w - 794).abs() <= 1, "{l:?}");
        assert_eq!(rr.loc.x - (l.loc.x + l.size.w), GAP);
        let far = split_at(p(5000.0, f64::NAN), Seam { x: true, y: true }, work, s);
        assert_eq!(far, Split { x: 0.78, y: 0.5 });
    }

    #[test]
    fn borders_and_corners() {
        let w = r(100, 100, 400, 300);
        let e = edges_at(p(98.0, 250.0), w).unwrap();
        assert!(e.left && !e.right && !e.top && !e.bottom);
        let e = edges_at(p(501.0, 401.0), w).unwrap();
        assert!(e.right && e.bottom);
        let e = edges_at(p(99.0, 108.0), w).unwrap();
        assert!(e.left && e.top);
        assert_eq!(edges_at(p(300.0, 250.0), w), None);
        assert_eq!(edges_at(p(50.0, 250.0), w), None);
    }

    #[test]
    fn a_window_with_its_own_frame_is_resized_from_outside_it() {
        let w = r(100, 100, 400, 300);
        let e = edges_around(p(505.0, 250.0), w).unwrap();
        assert!(e.right && !e.left && !e.top && !e.bottom);
        let e = edges_around(p(90.0, 250.0), w).unwrap();
        assert!(e.left && !e.right);
        let e = edges_around(p(95.0, 95.0), w).unwrap();
        assert!(e.left && e.top);
        let e = edges_around(p(503.0, 403.0), w).unwrap();
        assert!(e.right && e.bottom);
        // Inside, everything is the program's own, up to the last pixel.
        for inside in [p(100.0, 100.0), p(101.0, 250.0), p(499.0, 399.0)] {
            assert_eq!(edges_around(inside, w), None, "{inside:?}");
        }
        assert_eq!(edges_around(p(520.0, 250.0), w), None);
    }

    #[test]
    fn a_window_of_one_size_offers_no_resize() {
        let size = Size::from((400, 300));
        let none = Size::from((0, 0));
        let corner = Edges {
            right: true,
            bottom: true,
            ..Default::default()
        };
        assert_eq!(possible(corner, none, none), Some(corner));
        assert_eq!(possible(corner, size, (800, 0).into()), Some(corner));
        assert_eq!(possible(corner, size, size), None);
        // Only one way is fixed: the other still works.
        let tall = possible(corner, size, (400, 0).into()).unwrap();
        assert!(tall.bottom && !tall.right);
    }

    #[test]
    fn resize_respects_limits() {
        let left = Edges {
            left: true,
            ..Default::default()
        };
        let got = resize(
            (400, 300).into(),
            left,
            (1000, 0),
            (200, 100).into(),
            (0, 0).into(),
        );
        assert_eq!((got.w, got.h), (200, 300));
        let got = resize(
            (400, 300).into(),
            Edges {
                right: true,
                bottom: true,
                ..Default::default()
            },
            (i32::MAX, 500),
            (0, 0).into(),
            (500, 400).into(),
        );
        assert_eq!((got.w, got.h), (500, 400));
        // Nonsense limits from a client must not panic.
        assert_eq!(clamp_len(5, i32::MAX, 1), 16_000);
        assert_eq!(clamp_len(-5, -3, -3), 1);
    }

    #[test]
    fn arrows_walk_between_zones() {
        use Direction as D;
        assert_eq!(arrow(None, D::Down), ArrowResult::Minimize);
        assert_eq!(arrow(Some(Snap::Maximize), D::Down), ArrowResult::Restore);
        assert_eq!(
            arrow(Some(Snap::Zone(Zone::Left)), D::Up),
            ArrowResult::Snap(Zone::TopLeft)
        );
        assert_eq!(
            arrow(Some(Snap::Zone(Zone::Left)), D::Right),
            ArrowResult::Restore
        );
    }

    #[test]
    fn overview_grid_fits_without_overlap() {
        let area = r(0, 0, 1280, 740);
        for n in 1..=12 {
            let windows = vec![r(10, 10, 900, 600); n];
            let cells = overview_grid(&windows, area, 0.0).cells;
            let boxes: Vec<_> = cells
                .iter()
                .map(|c| (c.x, c.y, c.x + 900.0 * c.scale, c.y + 600.0 * c.scale + f64::from(OVERVIEW_NAME)))
                .collect();
            for (i, a) in boxes.iter().enumerate() {
                assert!(a.0 >= 0.0 && a.2 <= 1280.0 && a.1 >= 130.0 && a.3 <= 740.0);
                for b in &boxes[i + 1..] {
                    assert!(a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1);
                }
            }
        }
        assert_eq!(strip(3, area).len(), 4);
    }

    #[test]
    fn many_windows_scroll_instead_of_shrinking() {
        // A laptop at 100 % and at 200 %: the logical area halves.
        for area in [r(0, 0, 1536, 864), r(0, 0, 768, 432), r(0, 32, 1280, 740)] {
            for n in 1..=60 {
                let windows = vec![r(10, 10, 900, 600); n];
                let grid = overview_grid(&windows, area, 0.0);
                for c in &grid.cells {
                    assert!(
                        900.0 * c.scale >= OVERVIEW_MIN_W - 1.0,
                        "{n} windows in {area:?}: {} px wide",
                        900.0 * c.scale
                    );
                }
                if n > 23 {
                    assert!(grid.max_scroll > 0.0, "{n} windows must scroll");
                }
                // Scrolling moves every picture up by the same amount and
                // is held at both ends.
                let end = overview_grid(&windows, area, f64::INFINITY);
                assert_eq!(end.scroll, end.max_scroll);
                let back = overview_grid(&windows, area, -50.0);
                assert_eq!(back.scroll, 0.0);
                for (a, b) in grid.cells.iter().zip(&end.cells) {
                    assert!((a.y - b.y - end.max_scroll).abs() < 0.01);
                    assert_eq!((a.x, a.scale), (b.x, b.scale));
                }
                // The last window can be brought into view, name and all.
                let at = overview_reveal(&windows, area, n - 1, 0.0);
                let shown = overview_grid(&windows, area, at);
                let view = overview_viewport(area);
                let cell = shown.cells[n - 1];
                assert!(cell.y >= view.loc.y - 0.01, "{n}: {cell:?} above {view:?}");
                assert!(
                    cell.y + 600.0 * cell.scale + f64::from(OVERVIEW_NAME)
                        <= view.loc.y + view.size.h + 0.01,
                    "{n}: {cell:?} below {view:?}"
                );
            }
        }
        // Few windows look as before: fitted, no scrolling.
        let area = r(0, 0, 1280, 740);
        let windows = vec![r(10, 10, 900, 600); 6];
        let grid = overview_grid(&windows, area, 100.0);
        assert_eq!((grid.scroll, grid.max_scroll), (0.0, 0.0));
        assert_eq!(grid.cells, fitted_cells(&windows, area, 3));
    }

    #[test]
    fn windows_are_whole_while_the_overview_opens() {
        let (screen, area) = (r(0, 0, 1280, 800), r(0, 40, 1280, 700));
        // On the desktop, at its very top, and its place in the grid.
        let window = r(200, 40, 900, 600);
        let cell = overview_grid(&[window], area, 0.0).cells[0];
        for step in 0..=20 {
            let open = f64::from(step) / 20.0;
            let mix = |a: f64, b: f64| a + (b - a) * open;
            let top = mix(40.0, cell.y);
            let bottom = mix(640.0, cell.y + 600.0 * cell.scale);
            let clip = overview_clip(screen, area, open);
            assert!(clip.loc.y <= top + 0.01, "{open}: cut at the top");
            assert!(clip.loc.y + clip.size.h >= bottom - 0.01, "{open}: cut below");
        }
        assert_eq!(overview_clip(screen, area, 1.0), overview_viewport(area));
    }

    #[test]
    fn strip_pictures_are_cut_at_their_edge() {
        let area = r(0, 0, 1280, 740);
        let slots = strip(2, area);
        // Hanging over the right and bottom edges of the screen.
        let hanging = r(1100, 600, 600, 400);
        let small = strip_window(slots[0], area, hanging).unwrap();
        let slot = slots[0].to_f64();
        assert!(small.loc.x >= slot.loc.x && small.loc.y >= slot.loc.y);
        assert!(small.loc.x + small.size.w <= slot.loc.x + slot.size.w + 0.01);
        assert!(small.loc.y + small.size.h <= slot.loc.y + slot.size.h + 0.01);
        // Wholly off the screen: nothing is drawn.
        assert_eq!(strip_window(slots[0], area, r(2000, 0, 300, 200)), None);
    }

    #[test]
    fn a_window_goes_to_the_screen_that_lies_that_way() {
        use Direction as D;
        let at = |x, y, w, h| {
            smithay::utils::Rectangle::<i32, smithay::utils::Logical>::new(
                (x, y).into(),
                (w, h).into(),
            )
        };
        // A laptop, a television above and to the right, a third to the right.
        let s = [at(0, 1080, 1536, 864), at(700, 0, 1920, 1080), at(1536, 1080, 800, 600)];
        assert_eq!(screen_toward(&s, 0, D::Up), Some(1));
        assert_eq!(screen_toward(&s, 1, D::Down), Some(2));
        assert_eq!(screen_toward(&s, 0, D::Right), Some(2));
        assert_eq!(screen_toward(&s, 2, D::Left), Some(0));
        assert_eq!(screen_toward(&s, 0, D::Left), None);
        assert_eq!(screen_toward(&s, 0, D::Down), None);
    }

}
