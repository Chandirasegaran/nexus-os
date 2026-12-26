//! Where things go in the overview: the window grid and the workspace strip.

use crate::{
    layout::{self, Cell, Rect},
    state::{Nexus, Screen},
};
use smithay::utils::{Logical, Rectangle};
use std::collections::HashMap;

/// The workspace thumbnails of a screen; the last is "new workspace".
pub fn strip_rects(screen: &Screen) -> Vec<Rect> {
    layout::strip(screen.workspaces.len(), screen.work_area())
}

/// A window the user has moved in the overview.
#[derive(Debug, Clone, Copy)]
pub struct Moved {
    pub x: f64,
    pub y: f64,
    /// While it is held; afterwards the grid's scale applies.
    pub scale: Option<f64>,
}

/// Where the name of a window shown at `rect` goes, under it.
pub fn name_rect(rect: Rectangle<f64, Logical>) -> Rect {
    let w = rect.size.w.clamp(120.0, 340.0);
    Rectangle::new(
        (
            (rect.loc.x + (rect.size.w - w) / 2.0).round() as i32,
            (rect.loc.y + rect.size.h).round() as i32 + 6,
        )
            .into(),
        (w.round() as i32, layout::OVERVIEW_NAME - 8).into(),
    )
}

/// The window and its name: a click on either picks it.
pub fn with_name(rect: Rectangle<f64, Logical>) -> Rectangle<f64, Logical> {
    let (mut size, name) = (rect.size, name_rect(rect));
    size.h = f64::from(name.loc.y + name.size.h) - rect.loc.y;
    Rectangle::new(rect.loc, size)
}

/// Each window of the active workspace with its cell in the grid.
pub fn grid(state: &Nexus, screen: &Screen) -> Vec<(u64, Cell)> {
    let name = screen.name();
    let mut windows: Vec<_> = state
        .windows
        .iter()
        .filter(|w| state.visible(w) && w.screen == name)
        .collect();
    // Grid order follows opening order, not stacking, so it stays put.
    windows.sort_by_key(|w| w.id);
    let outers: Vec<Rect> = windows.iter().map(|w| w.outer()).collect();
    let cells = layout::overview(&outers, screen.work_area());
    windows.iter().map(|w| w.id).zip(cells).collect()
}

/// Where each window of the active workspace is shown now, bottom first.
pub fn placements(state: &Nexus, screen: &Screen) -> Vec<(u64, Rectangle<f64, Logical>, Cell)> {
    let now = state.now();
    let mut cells: HashMap<u64, Cell> = grid(state, screen).into_iter().collect();
    state
        .windows
        .iter()
        .filter_map(|w| {
            let mut cell = cells.remove(&w.id)?;
            if let Some(m) = state.overview_moved.get(&w.id) {
                (cell.x, cell.y) = (m.x, m.y);
                cell.scale = m.scale.unwrap_or(cell.scale);
            }
            let outer = w.outer().size.to_f64();
            let mut rect = Rectangle::new(
                (cell.x, cell.y).into(),
                (outer.w * cell.scale, outer.h * cell.scale).into(),
            );
            if let Some(slide) = state.overview_slides.get(&w.id)
                && !slide.is_done(now)
            {
                rect = slide.value(now);
            }
            Some((w.id, rect, cell))
        })
        .collect()
}
