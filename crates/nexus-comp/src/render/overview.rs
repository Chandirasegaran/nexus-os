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

/// The windows of the active workspace, in grid order: opening order,
/// not stacking, so the grid stays put.
fn ordered<'a>(state: &'a Nexus, screen: &Screen) -> Vec<&'a crate::window::Window> {
    let name = screen.name();
    let mut windows: Vec<_> = state
        .windows
        .iter()
        .filter(|w| state.visible(w) && w.screen == name)
        .collect();
    windows.sort_by_key(|w| w.id);
    windows
}

/// Each window of the active workspace with its cell in the grid, at the
/// screen's scroll place.
pub fn grid(state: &Nexus, screen: &Screen) -> Vec<(u64, Cell)> {
    let windows = ordered(state, screen);
    let outers: Vec<Rect> = windows.iter().map(|w| w.outer()).collect();
    let scroll = state
        .overview_scroll
        .get(&screen.name())
        .copied()
        .unwrap_or(0.0);
    let cells = layout::overview_grid(&outers, screen.work_area(), scroll).cells;
    windows.iter().map(|w| w.id).zip(cells).collect()
}

/// The grid's shape on a screen: columns, scroll place, how far it can
/// scroll, and one page.
pub fn shape(state: &Nexus, screen: &Screen) -> layout::OverviewGrid {
    let windows = ordered(state, screen);
    let outers: Vec<Rect> = windows.iter().map(|w| w.outer()).collect();
    let scroll = state
        .overview_scroll
        .get(&screen.name())
        .copied()
        .unwrap_or(0.0);
    layout::overview_grid(&outers, screen.work_area(), scroll)
}

/// Window ids in grid order on a screen.
pub fn ids(state: &Nexus, screen: &Screen) -> Vec<u64> {
    ordered(state, screen).iter().map(|w| w.id).collect()
}

/// The scroll place that brings `id` into view on its screen.
pub fn reveal(state: &Nexus, screen: &Screen, id: u64) -> f64 {
    let windows = ordered(state, screen);
    let Some(index) = windows.iter().position(|w| w.id == id) else {
        return state
            .overview_scroll
            .get(&screen.name())
            .copied()
            .unwrap_or(0.0);
    };
    let outers: Vec<Rect> = windows.iter().map(|w| w.outer()).collect();
    let scroll = state
        .overview_scroll
        .get(&screen.name())
        .copied()
        .unwrap_or(0.0);
    layout::overview_reveal(&outers, screen.work_area(), index, scroll)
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
