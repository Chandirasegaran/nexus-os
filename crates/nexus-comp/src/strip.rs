//! The small maps of the workspaces that come down at the top of the screen
//! while a window is dragged by its title bar; `docs/joined-windows.md`.

use std::time::Duration;

use nexus_motion::motion;
use smithay::{
    backend::renderer::{element::memory::MemoryRenderBuffer, gles::element::PixelShaderElement},
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, Rectangle},
};

use crate::{pointer::Grab, state::Nexus, window::RectAnim, workspaces::MAX_WORKSPACES};

type Rect = Rectangle<i32, Logical>;

const MAP: (i32, i32) = (104, 60);
const SPACE: i32 = 10;
/// Held still over a map this long, the screen goes to that workspace.
const HOLD: Duration = Duration::from_millis(700);

/// The strip and the maps in it, at the top middle of `work`. The maps get
/// smaller when they would not fit side by side.
pub fn places(work: Rect, count: usize) -> (Rect, Vec<Rect>) {
    let n = count.max(1) as i32;
    let w = ((work.size.w - 2 * (8 + SPACE) - SPACE * (n - 1)) / n).clamp(8, MAP.0);
    let h = w * MAP.1 / MAP.0;
    let outer_w = n * w + SPACE * (n - 1) + 2 * SPACE;
    let outer = Rectangle::new(
        (work.loc.x + (work.size.w - outer_w) / 2, work.loc.y + SPACE).into(),
        (outer_w, h + 2 * SPACE).into(),
    );
    let maps = (0..count as i32)
        .map(|i| {
            Rectangle::new(
                (outer.loc.x + SPACE + i * (w + SPACE), outer.loc.y + SPACE).into(),
                (w, h).into(),
            )
        })
        .collect();
    (outer, maps)
}

/// What a label was drawn for: size, scale and colour.
type Drawn = (i32, i32, i32, [u8; 4]);

/// The strip while a window is in hand.
pub struct Strip {
    pub screen: usize,
    /// The map under the pointer.
    pub hover: Option<usize>,
    /// The pointer is on the strip, between maps too.
    pub over: bool,
    since: Duration,
    /// Comes down from the top.
    pub anim: RectAnim,
    /// Drawn shapes, kept so that nothing is redrawn while nothing changes.
    pub slots: Vec<Option<(PixelShaderElement, [i32; 3])>>,
    /// The word "New", for one size, scale and colour.
    pub label: Option<(Drawn, MemoryRenderBuffer)>,
}

impl Nexus {
    /// Where the maps of a screen are: one for each workspace and an empty
    /// one, "New".
    pub fn strip_places(&self, screen: usize) -> Option<(Rect, Vec<Rect>)> {
        let s = self.screens.get(screen)?;
        let count = (s.workspaces.len() + 1).min(MAX_WORKSPACES);
        Some(places(s.work_area(), count))
    }

    /// A window in hand is at `pos`: bring the strip there, and light the map
    /// under it.
    pub fn strip_follow(&mut self, pos: Point<f64, Logical>) {
        let si = self.screen_at(pos);
        let Some((outer, maps)) = self.strip_places(si) else {
            return;
        };
        let now = self.now();
        if self.strip.as_ref().is_none_or(|s| s.screen != si) {
            let mut from = outer.to_f64();
            from.loc.y -= f64::from(outer.size.h);
            let length = self.config.motion(motion::MENU).duration;
            self.strip = Some(Strip {
                screen: si,
                hover: None,
                over: false,
                since: now,
                anim: RectAnim::new(from, outer, now, length),
                slots: Vec::new(),
                label: None,
            });
        }
        let Some(strip) = &mut self.strip else { return };
        strip.over = outer.to_f64().contains(pos);
        let hover = maps.iter().position(|m| m.to_f64().contains(pos));
        if strip.hover == hover {
            return;
        }
        strip.hover = hover;
        strip.since = now;
        let Some(index) = hover else { return };
        let armed = self
            .handle
            .insert_source(Timer::from_duration(HOLD), move |_, _, state| {
                state.strip_hold(si, index, now);
                TimeoutAction::Drop
            });
        if let Err(err) = armed {
            tracing::warn!("cannot time the hold: {err}");
        }
    }

    /// Still over the same map: go there with the window in hand.
    fn strip_hold(&mut self, screen: usize, index: usize, since: Duration) {
        let still = self
            .strip
            .as_ref()
            .is_some_and(|s| s.screen == screen && s.hover == Some(index) && s.since == since);
        let Some(Grab::Move {
            id, moved: true, ..
        }) = self.grab
        else {
            return;
        };
        if !still {
            return;
        }
        let Some(s) = self.screens.get_mut(screen) else {
            return;
        };
        let index = if index >= s.workspaces.len() {
            match s.workspaces.add() {
                Some(i) => i,
                None => return,
            }
        } else {
            index
        };
        if index == s.workspaces.active() {
            return;
        }
        let (name, Some(ws)) = (s.name(), s.workspaces.id(index)) else {
            return;
        };
        if let Some(w) = self.window_mut(id) {
            w.screen = name;
            w.workspace = ws;
        }
        self.switch_workspace(screen, index);
        self.focus(Some(id));
        // The maps may be one more now: what is under the pointer has not
        // changed until it moves.
        if let Some(pos) = self.seat.get_pointer().map(|p| p.current_location()) {
            self.strip_follow(pos);
        }
        self.schedule_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_maps_stand_in_a_row_at_the_top_middle() {
        let work = Rectangle::new((0, 40).into(), (1920, 980).into());
        let (outer, maps) = places(work, 3);
        assert_eq!(outer, Rectangle::new((784, 50).into(), (352, 80).into()));
        assert_eq!(maps[0], Rectangle::new((794, 60).into(), (104, 60).into()));
        assert_eq!(maps[2].loc.x, 1022);
        for (width, count) in [(640, 17), (800, 9), (3840, 16), (1920, 1)] {
            let work = Rectangle::new((100, 0).into(), (width, 600).into());
            let (outer, maps) = places(work, count);
            assert!(work.contains_rect(outer), "{width} {count} {outer:?}");
            assert_eq!(maps.len(), count);
            assert!(maps.iter().all(|m| outer.contains_rect(*m)));
            assert!(maps.windows(2).all(|p| !p[0].overlaps(p[1])));
        }
    }
}
