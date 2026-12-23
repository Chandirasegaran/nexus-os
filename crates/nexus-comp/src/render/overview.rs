//! Where things go in the overview: the window grid and the workspace strip.

use crate::{
    layout::{self, Cell, Rect},
    state::{Nexus, Screen},
};
use smithay::utils::{Logical, Rectangle};

/// The workspace thumbnails of a screen; the last is "new workspace".
pub fn strip_rects(screen: &Screen) -> Vec<Rect> {
    layout::strip(screen.workspaces.len(), screen.work_area())
}

/// Each window of the active workspace with its place in the grid, bottom first.
pub fn placements(state: &Nexus, screen: &Screen) -> Vec<(u64, Rectangle<f64, Logical>, Cell)> {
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
    windows
        .iter()
        .zip(outers)
        .zip(cells)
        .map(|((w, outer), cell)| {
            let rect = Rectangle::new(
                (cell.x, cell.y).into(),
                (
                    f64::from(outer.size.w) * cell.scale,
                    f64::from(outer.size.h) * cell.scale,
                )
                    .into(),
            );
            (w.id, rect, cell)
        })
        .collect()
}
