//! Where things go in the Alt+Tab list.

use crate::{
    layout::Rect,
    state::{Nexus, Screen},
};
use smithay::utils::{Logical, Point, Rectangle};

pub const CELL_W: i32 = 200;
/// The window's picture, with its name under it.
pub const PICTURE_H: i32 = 140;
pub const NAME_H: i32 = 32;
pub const CELL_H: i32 = PICTURE_H + NAME_H;
pub const PAD: i32 = 16;

/// The list as it is on the screen now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// The place of the first shown window in the whole list.
    pub first: usize,
    pub panel: Rect,
    pub cells: Vec<Rect>,
}

impl Places {
    /// `n` windows of which `selected` is chosen. With very many only the page
    /// around that one is shown.
    pub fn new(n: usize, selected: usize, work: Rect) -> Self {
        let cols = ((work.size.w - 4 * PAD) / (CELL_W + PAD)).clamp(1, 8) as usize;
        let rows = ((work.size.h - 80) / (CELL_H + PAD)).clamp(1, 4) as usize;
        let page = cols * rows;
        let first = selected / page * page;
        let shown = n.saturating_sub(first).min(page);
        let across = shown.min(cols) as i32;
        let down = shown.div_ceil(cols) as i32;
        let size = (
            across * (CELL_W + PAD) + PAD,
            down * (CELL_H + PAD) + PAD,
        );
        let at = Point::<i32, Logical>::from((
            work.loc.x + (work.size.w - size.0) / 2,
            work.loc.y + (work.size.h - size.1) / 2,
        ));
        let cells = (0..shown)
            .map(|i| {
                let cell = (
                    PAD + (i % cols) as i32 * (CELL_W + PAD),
                    PAD + (i / cols) as i32 * (CELL_H + PAD),
                );
                Rectangle::new(at + Point::from(cell), (CELL_W, CELL_H).into())
            })
            .collect();
        Self {
            first,
            panel: Rectangle::new(at, size.into()),
            cells,
        }
    }

    /// The place in the whole list of the window under `pos`.
    pub fn at(&self, pos: Point<f64, Logical>) -> Option<usize> {
        let cell = self.cells.iter().position(|c| c.to_f64().contains(pos))?;
        Some(self.first + cell)
    }
}

/// The list on `screen`, if it is open there.
pub fn places(state: &Nexus, screen: &Screen) -> Option<Places> {
    let sw = state.switcher.as_ref().filter(|s| !s.ids.is_empty())?;
    let here = state.screens.get(state.current_screen())?;
    (here.name() == screen.name())
        .then(|| Places::new(sw.ids.len(), sw.selected, screen.work_area()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_window_can_be_clicked_and_all_fit() {
        for work in [(1280, 740), (1920, 1040), (800, 560)] {
            let work = Rectangle::new((0, 40).into(), work.into());
            for n in 1..40 {
                let mut seen = 0;
                let mut selected = 0;
                while selected < n {
                    let p = Places::new(n, selected, work);
                    assert_eq!(p.first, selected);
                    assert!(work.contains_rect(p.panel), "{n} {work:?} {p:?}");
                    for (i, c) in p.cells.iter().enumerate() {
                        assert!(p.panel.contains_rect(*c));
                        let middle = c.loc.to_f64() + Point::from((100.0, 160.0));
                        assert_eq!(p.at(middle), Some(selected + i));
                    }
                    assert_eq!(p.at(p.panel.loc.to_f64() + Point::from((3.0, 3.0))), None);
                    seen += p.cells.len();
                    selected += p.cells.len();
                }
                assert_eq!(seen, n);
            }
        }
    }
}
