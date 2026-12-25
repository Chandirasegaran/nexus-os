//! Joined windows: the windows of a workspace share its whole space without
//! overlapping. The places come from a pure function; `docs/joined-windows.md`
//! says what they are.

use std::{collections::BTreeMap, path::PathBuf};

use serde::{Deserialize, Serialize};
use smithay::utils::{IsAlive, Logical, Point, Rectangle, Size};

use crate::{
    layout::{self, Split, Zone},
    pointer::Grab,
    state::Nexus,
    window::{Place, Window},
};

type Rect = Rectangle<i32, Logical>;

/// A workspace whose windows are joined.
#[derive(Debug, Clone, Default)]
pub struct Joined {
    /// Which window has which place; minimized ones keep theirs.
    pub order: Vec<u64>,
    /// Where the gaps are now, and what lies around them.
    pub split: Split,
    pub zones: Vec<Zone>,
}

/// What stays from one session to the next: which workspaces of which screens
/// are joined, with their split.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    /// The first use has been explained.
    pub noticed: bool,
    /// By "screen/number of the workspace".
    pub joined: BTreeMap<String, (f64, f64)>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl Store {
    pub fn load() -> Self {
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")));
        let path = state.map(|s| s.join("nexusos/joined.json"));
        let mut store: Self = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        store.path = path;
        store
    }

    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                let fresh = path.with_extension("new");
                std::fs::write(&fresh, serde_json::to_vec(self)?)?;
                std::fs::rename(&fresh, path)
            });
        if let Err(err) = written {
            tracing::warn!("cannot remember the joined windows: {err}");
        }
    }
}

/// Dialogs, windows of one size and picture in picture float above.
fn joinable(w: &Window) -> bool {
    let dialog = w.inner.toplevel().is_some_and(|t| t.parent().is_some())
        || w.inner
            .x11_surface()
            .is_some_and(|x| x.is_transient_for().is_some());
    let (min, max) = w.limits();
    let fixed = min.w > 0 && min.h > 0 && min.w == max.w && min.h == max.h;
    let picture = ["picture-in-picture", "picture in picture"]
        .iter()
        .any(|t| w.title.eq_ignore_ascii_case(t));
    !dialog && !fixed && !picture && w.inner.alive()
}

impl Nexus {
    /// The joined workspace a screen is showing.
    pub fn joined(&self, screen: usize) -> Option<&Joined> {
        let s = self.screens.get(screen)?;
        s.joins.get(&s.workspaces.active_id())
    }

    /// Join the windows of the workspace a screen is showing, or separate
    /// them again.
    pub fn join_toggle(&mut self, screen: usize) {
        let on = self.joined(screen).is_none();
        let Some(s) = self.screens.get_mut(screen) else {
            return;
        };
        let (name, ws, index) = (s.name(), s.workspaces.active_id(), s.workspaces.active());
        let key = format!("{name}/{index}");
        if !on {
            s.joins.remove(&ws);
            self.join_store.joined.remove(&key);
            tracing::info!(output = name, "windows separated");
            self.join_store.save();
            self.rejoin();
            return;
        }
        s.joins.insert(ws, Joined::default());
        let split = s.split(ws);
        self.join_store.joined.insert(key, (split.x, split.y));
        // Maximized ones take their places too.
        let max: Vec<u64> = self
            .windows
            .iter()
            .filter(|w| w.mapped && !w.minimized && w.screen == name && w.workspace == ws)
            .filter(|w| w.place == Place::Maximized && joinable(w))
            .map(|w| w.id)
            .collect();
        for id in max {
            if let Some(w) = self.window_mut(id) {
                w.before = Some(Place::Maximized);
                w.place = Place::Joined;
            }
        }
        tracing::info!(output = name, "windows joined");
        self.rejoin();
        for id in self.windows.iter().map(|w| w.id).collect::<Vec<_>>() {
            if self.window(id).is_some_and(|w| w.place == Place::Joined) {
                self.arrange(id, true);
            }
        }
        if !self.join_store.noticed {
            self.join_store.noticed = true;
            let count = self.joined(screen).map_or(0, |j| j.order.len());
            self.announce(
                "Windows joined",
                match count {
                    0 | 1 => "Open another app and it takes its share of the space.",
                    2 => "Drag the gap between them to resize both.",
                    _ => "Drag a gap to resize, or a title bar onto a window to swap places.",
                },
                false,
            );
        }
        self.join_store.save();
    }

    /// Say something, on screen.
    pub fn announce(&mut self, title: &str, body: &str, brief: bool) {
        self.ipc.broadcast(&nexus_ipc::Event::Notice {
            title: title.into(),
            body: body.into(),
            brief,
        });
    }

    /// Workspaces seen for the first time are joined when they were before,
    /// or when the settings say so of new ones.
    fn join_new_workspaces(&mut self) {
        for s in &mut self.screens {
            let name = s.name();
            for index in 0..s.workspaces.len() {
                let Some(ws) = s.workspaces.id(index) else {
                    continue;
                };
                if !s.seen.insert(ws) {
                    continue;
                }
                let saved = self.join_store.joined.get(&format!("{name}/{index}"));
                if let Some(&(x, y)) = saved {
                    s.splits.insert(ws, Split { x, y }.clamped());
                    s.joins.insert(ws, Joined::default());
                } else if self.config.windows.join {
                    s.joins.insert(ws, Joined::default());
                }
            }
        }
    }

    /// Put every window where joining says it belongs now. Does nothing when
    /// all are there already.
    pub fn rejoin(&mut self) {
        self.join_new_workspaces();
        let dragged = match self.grab {
            Some(Grab::Move {
                id, moved: true, ..
            }) => Some(id),
            _ => None,
        };
        let held = matches!(self.grab, Some(Grab::Seam { .. }));
        let gap = layout::gap();
        let mut member = Vec::new();
        let mut moves: Vec<(u64, Option<Rectangle<i32, Logical>>)> = Vec::new();
        for si in 0..self.screens.len() {
            let name = self.screens[si].name();
            let work = self.screens[si].work_area();
            let spaces: Vec<u64> = self.screens[si].joins.keys().copied().collect();
            for ws in spaces {
                let here: Vec<&Window> = self
                    .windows
                    .iter()
                    .filter(|w| w.mapped && w.screen == name && w.workspace == ws)
                    .filter(|w| joinable(w))
                    .collect();
                let split = self.screens[si].split(ws);
                let Some(join_) = self.screens[si].joins.get(&ws) else {
                    continue;
                };
                let mut order: Vec<u64> = join_
                    .order
                    .iter()
                    .copied()
                    .filter(|id| here.iter().any(|w| w.id == *id))
                    .collect();
                let mut fresh: Vec<u64> = here
                    .iter()
                    .filter(|w| !w.minimized && !order.contains(&w.id))
                    .map(|w| w.id)
                    .collect();
                fresh.sort_unstable();
                order.extend(fresh);
                let shown: Vec<&Window> = order
                    .iter()
                    .filter_map(|id| here.iter().find(|w| w.id == *id).copied())
                    .filter(|w| !w.minimized)
                    .collect();
                let mins: Vec<Size<i32, Logical>> = shown
                    .iter()
                    .map(|w| {
                        let min = w.limits().0;
                        let top = w.top();
                        (min.w, if min.h > 0 { min.h + top } else { top + 1 }).into()
                    })
                    .collect();
                let places = join(work, split, gap, &mins);
                moves.extend(shown.iter().map(|w| w.id).zip(places.rects));
                member.extend(order.iter().copied());
                if let Some(j) = self.screens[si].joins.get_mut(&ws) {
                    j.order = order;
                    j.split = places.split;
                    j.zones = places.zones;
                }
            }
        }
        // Those no longer joined go back to where they were.
        let gone: Vec<u64> = self
            .windows
            .iter()
            .filter(|w| !member.contains(&w.id) && Some(w.id) != dragged)
            .filter(|w| w.before.is_some() || w.place == Place::Joined)
            .map(|w| w.id)
            .collect();
        for id in gone {
            self.restore_unjoined(id);
        }
        for (id, rect) in moves {
            if Some(id) == dragged {
                continue;
            }
            let Some(rect) = rect else {
                self.restore_unjoined(id);
                continue;
            };
            let Some(w) = self.window(id) else { continue };
            let taken = !matches!(w.place, Place::Joined | Place::Maximized);
            let moved = w.slot != rect;
            if taken {
                self.save_floating(id);
            }
            let Some(w) = self.window_mut(id) else {
                continue;
            };
            w.slot = rect;
            if taken {
                w.before.get_or_insert(w.place);
                w.place = Place::Joined;
            }
            if w.place != Place::Joined || !(taken || moved) {
                continue;
            }
            self.arrange(id, !held);
            if held {
                let Some(w) = self.window(id) else { continue };
                let shown = crate::window::outer(self.target_rect(w), w.decorated());
                if let Some(w) = self.window_mut(id) {
                    w.held = Some(shown);
                }
            }
        }
    }

    /// Give a window that was taken into a join its old place back.
    fn restore_unjoined(&mut self, id: u64) {
        let Some(w) = self.window_mut(id) else { return };
        let before = w.before.take();
        if w.place != Place::Joined {
            return;
        }
        w.place = before.unwrap_or_default();
        let floating = w.place == Place::Floating && !w.fullscreen;
        self.arrange(id, true);
        if floating {
            self.clamp_floating(id);
        }
    }

    /// A dragged gap has moved: resize the clients, at most once per frame,
    /// with their last pictures stretched into the new places meanwhile.
    pub fn follow_seam(&mut self) {
        let Some(Grab::Seam {
            screen, workspace, ..
        }) = self.grab
        else {
            return;
        };
        if !std::mem::take(&mut self.seam_moved) {
            return;
        }
        if self
            .screens
            .get(screen)
            .is_some_and(|s| s.joins.contains_key(&workspace))
        {
            self.rejoin();
            return;
        }
        let Some(name) = self.screens.get(screen).map(|s| s.name()) else {
            return;
        };
        let ids: Vec<u64> = self
            .windows
            .iter()
            .filter(|w| {
                w.screen == name && w.workspace == workspace && matches!(w.place, Place::Snapped(_))
            })
            .map(|w| w.id)
            .collect();
        for id in ids {
            self.arrange(id, false);
            let Some(w) = self.window(id) else { continue };
            let shown = crate::window::outer(self.target_rect(w), w.decorated());
            if let Some(w) = self.window_mut(id) {
                w.held = Some(shown);
            }
        }
    }

    /// The gap was let go: show the windows as they are, gliding the rest of
    /// the way, and remember the split.
    pub fn seam_released(&mut self, screen: usize, workspace: u64) {
        self.follow_seam();
        let ids: Vec<u64> = self
            .windows
            .iter()
            .filter(|w| w.held.is_some())
            .map(|w| w.id)
            .collect();
        for id in ids {
            self.arrange(id, true);
        }
        self.remember_split(screen, workspace);
    }

    pub fn remember_split(&mut self, screen: usize, workspace: u64) {
        let Some(s) = self.screens.get(screen) else {
            return;
        };
        let index = (0..s.workspaces.len()).find(|&i| s.workspaces.id(i) == Some(workspace));
        let (Some(index), true) = (index, s.joins.contains_key(&workspace)) else {
            return;
        };
        let split = s.split(workspace);
        let key = format!("{}/{index}", s.name());
        self.join_store.joined.insert(key, (split.x, split.y));
        self.join_store.save();
    }

    /// The other joined window under `pos`, which a title bar dropped there
    /// would swap with.
    pub fn join_target(
        &self,
        id: u64,
        pos: Point<f64, Logical>,
    ) -> Option<(u64, Rectangle<i32, Logical>)> {
        let si = self.screen_at(pos);
        let order = &self.joined(si)?.order;
        order.iter().filter(|o| **o != id).find_map(|&other| {
            let w = self.window(other)?;
            (self.visible(w) && w.place == Place::Joined && w.slot.to_f64().contains(pos))
                .then_some((other, w.slot))
        })
    }

    pub fn join_swap(&mut self, a: u64, b: u64) {
        for s in &mut self.screens {
            for j in s.joins.values_mut() {
                let at = |id| j.order.iter().position(|o| *o == id);
                if let (Some(i), Some(k)) = (at(a), at(b)) {
                    j.order.swap(i, k);
                    tracing::info!(a, b, "windows swapped");
                }
            }
        }
    }

    /// Win with the left or right arrow on a joined window: change places
    /// with the one before or after it.
    pub fn join_step(&mut self, id: u64, step: i32) {
        let found = self.screens.iter().find_map(|s| {
            s.joins.values().find_map(|j| {
                let shown: Vec<u64> = j
                    .order
                    .iter()
                    .copied()
                    .filter(|o| self.window(*o).is_some_and(|w| !w.minimized))
                    .collect();
                let at = shown.iter().position(|o| *o == id)?;
                shown.get(at.checked_add_signed(step as isize)?).copied()
            })
        });
        if let Some(other) = found {
            self.join_swap(id, other);
            self.rejoin();
        }
    }

    /// Move the gap of the focused screen by the keyboard, and say where it is.
    pub fn join_gap(&mut self, dx: f64, dy: f64) {
        let si = self.current_screen();
        if self.joined(si).is_none_or(|j| j.zones.is_empty()) {
            return;
        }
        let real = self.joined(si).map(|j| j.split).unwrap_or_default();
        let Some(s) = self.screens.get_mut(si) else {
            return;
        };
        let ws = s.workspaces.active_id();
        let old = s.split(ws);
        // From where the gap is, which smallest sizes may have moved.
        let split = Split {
            x: if dx == 0.0 { old.x } else { real.x + dx },
            y: if dy == 0.0 { old.y } else { real.y + dy },
        }
        .clamped();
        s.splits.insert(ws, split);
        self.rejoin();
        let real = self.joined(si).map(|j| j.split).unwrap_or_default();
        let (name, first, value) = if dx != 0.0 {
            ("Left", "right", real.x)
        } else {
            ("Top", "bottom", real.y)
        };
        let part = (value * 100.0).round() as i32;
        let text = format!("{name} {part}%, {first} {}%", 100 - part);
        self.announce("Gap moved", &text, true);
        self.remember_split(si, ws);
    }
}

/// Where joined windows go.
#[derive(Debug, Clone, PartialEq)]
pub struct Places {
    /// One for each window, in the order given. `None`: it floats, because
    /// even with the others giving way it cannot fit.
    pub rects: Vec<Option<Rect>>,
    /// Where the gaps really are, which smallest sizes may have pushed away
    /// from what was asked.
    pub split: Split,
    /// Which part of the screen each placed window takes, for finding the
    /// gaps under the pointer.
    pub zones: Vec<Zone>,
}

/// Places for windows whose smallest outer sizes are `mins` (0 = no limit).
/// One fills, two stand side by side, three are one left and two right, four
/// are a grid, and from five on two are left and the others stacked right.
pub fn join(work: Rect, split: Split, gap: i32, mins: &[Size<i32, Logical>]) -> Places {
    let mins: Vec<(i32, i32)> = mins.iter().map(|m| (m.w.max(1), m.h.max(1))).collect();
    let mut live: Vec<usize> = (0..mins.len()).collect();
    loop {
        let wanted: Vec<(i32, i32)> = live.iter().map(|&i| mins[i]).collect();
        if let Some((found, split, zones)) = fit(work, split, gap, &wanted) {
            let mut rects = vec![None; mins.len()];
            for (&i, r) in live.iter().zip(found) {
                rects[i] = Some(r);
            }
            return Places {
                rects,
                split,
                zones,
            };
        }
        // The most demanding one floats, the newest of equals.
        let demand = |i: usize| {
            let w = f64::from(mins[i].0) / f64::from(work.size.w.max(1));
            let h = f64::from(mins[i].1) / f64::from(work.size.h.max(1));
            w.max(h)
        };
        let Some(at) = (0..live.len()).max_by(|&a, &b| demand(live[a]).total_cmp(&demand(live[b])))
        else {
            return Places {
                rects: vec![None; mins.len()],
                split,
                zones: Vec::new(),
            };
        };
        live.remove(at);
    }
}

type Fit = (Vec<Rect>, Split, Vec<Zone>);

fn fit(work: Rect, split: Split, gap: i32, mins: &[(i32, i32)]) -> Option<Fit> {
    let n = mins.len();
    if n == 0 {
        return Some((Vec::new(), split, Vec::new()));
    }
    let (inner_w, inner_h) = (work.size.w - 2 * gap, work.size.h - 2 * gap);
    if inner_w < 1 || inner_h < 1 {
        return None;
    }
    let at = |x: i32, y: i32, w: i32, h: i32| {
        Rectangle::new((work.loc.x + x, work.loc.y + y).into(), (w, h).into())
    };
    if n == 1 {
        let (w, h) = mins[0];
        return (w <= inner_w && h <= inner_h)
            .then(|| (vec![at(gap, gap, inner_w, inner_h)], split, Vec::new()));
    }
    let (left, right): (Vec<usize>, Vec<usize>) = match n {
        2 | 3 => (vec![0], (1..n).collect()),
        4 => (vec![0, 2], vec![1, 3]),
        _ => (vec![0, 1], (2..n).collect()),
    };
    let h = gap / 2;
    let widest = |side: &[usize]| side.iter().map(|&i| mins[i].0).max().unwrap_or(1);
    let cut = |len: i32, f: f64, before: i32, after: i32| {
        let lo = gap + h + before;
        let hi = len - gap - h - after;
        let asked = gap + (f64::from(len - 2 * gap) * f).round() as i32;
        (lo <= hi).then(|| asked.clamp(lo, hi))
    };
    let cx = cut(work.size.w, split.x, widest(&left), widest(&right))?;
    let (lx, lw) = (gap, cx - h - gap);
    let rx = cx + h;
    let rw = work.size.w - gap - rx;

    // The upper and lower window of a column, or of both in a grid.
    let tallest = |ids: &[usize]| ids.iter().map(|&i| mins[i].1).max().unwrap_or(1);
    let (upper, lower): (Vec<usize>, Vec<usize>) = match n {
        2 => (Vec::new(), Vec::new()),
        3 => (vec![1], vec![2]),
        4 => (vec![0, 1], vec![2, 3]),
        _ => (vec![0], vec![1]),
    };
    let cy = if upper.is_empty() {
        gap + (f64::from(inner_h) * split.y).round() as i32
    } else {
        cut(work.size.h, split.y, tallest(&upper), tallest(&lower))?
    };
    let (uy, uh) = (gap, cy - h - gap);
    let dy = cy + h;
    let dh = work.size.h - gap - dy;

    let full = |i: usize| (mins[i].1 <= inner_h).then_some(());
    let mut zones = Vec::with_capacity(n);
    let rects = match n {
        2 => {
            full(0)?;
            full(1)?;
            zones = vec![Zone::Left, Zone::Right];
            vec![at(lx, gap, lw, inner_h), at(rx, gap, rw, inner_h)]
        }
        3 => {
            full(0)?;
            zones = vec![Zone::Left, Zone::TopRight, Zone::BottomRight];
            vec![
                at(lx, gap, lw, inner_h),
                at(rx, uy, rw, uh),
                at(rx, dy, rw, dh),
            ]
        }
        4 => {
            zones = vec![
                Zone::TopLeft,
                Zone::TopRight,
                Zone::BottomLeft,
                Zone::BottomRight,
            ];
            vec![
                at(lx, uy, lw, uh),
                at(rx, uy, rw, uh),
                at(lx, dy, lw, dh),
                at(rx, dy, rw, dh),
            ]
        }
        _ => {
            zones.extend([Zone::TopLeft, Zone::BottomLeft]);
            let mut rects = vec![at(lx, uy, lw, uh), at(lx, dy, lw, dh)];
            let mut y = gap;
            for height in stack(inner_h, gap, &mins[2..])? {
                zones.push(Zone::Right);
                rects.push(at(rx, y, rw, height));
                y += height + gap;
            }
            rects
        }
    };
    let frac = |c: i32, len: i32| f64::from(c - gap) / f64::from((len - 2 * gap).max(1));
    let real = Split {
        x: frac(cx, work.size.w),
        y: frac(cy, work.size.h),
    };
    Some((rects, real, zones))
}

/// Even heights for a stack with `gap` between, except that those which
/// cannot be so low get their smallest and the others share what is left.
fn stack(room: i32, gap: i32, mins: &[(i32, i32)]) -> Option<Vec<i32>> {
    let mut free = room - gap * (mins.len() as i32 - 1);
    if mins.iter().map(|m| i64::from(m.1)).sum::<i64>() > i64::from(free) {
        return None;
    }
    let mut order: Vec<usize> = (0..mins.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(mins[i].1));
    let mut heights = vec![0; mins.len()];
    for (done, &i) in order.iter().enumerate() {
        let left = (mins.len() - done) as i32;
        heights[i] = mins[i].1.max(free / left);
        free -= heights[i];
    }
    Some(heights)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(w: i32, h: i32) -> Rect {
        Rectangle::new((0, 0).into(), (w, h).into())
    }

    fn xywh(x: i32, y: i32, w: i32, h: i32) -> Option<Rect> {
        Some(Rectangle::new((x, y).into(), (w, h).into()))
    }

    fn none(n: usize) -> Vec<Size<i32, Logical>> {
        vec![Size::default(); n]
    }

    #[test]
    fn the_places_of_the_prototype() {
        let half = Split::default();
        let go = |n| join(work(1012, 812), half, 12, &none(n)).rects;
        assert_eq!(go(1), [xywh(12, 12, 988, 788)]);
        assert_eq!(go(2), [xywh(12, 12, 488, 788), xywh(512, 12, 488, 788)]);
        assert_eq!(
            go(3),
            [
                xywh(12, 12, 488, 788),
                xywh(512, 12, 488, 388),
                xywh(512, 412, 488, 388)
            ]
        );
        assert_eq!(
            go(4),
            [
                xywh(12, 12, 488, 388),
                xywh(512, 12, 488, 388),
                xywh(12, 412, 488, 388),
                xywh(512, 412, 488, 388)
            ]
        );
        assert_eq!(
            go(5),
            [
                xywh(12, 12, 488, 388),
                xywh(12, 412, 488, 388),
                xywh(512, 12, 488, 254),
                xywh(512, 278, 488, 255),
                xywh(512, 545, 488, 255)
            ]
        );
    }

    #[test]
    fn a_large_window_gets_its_size_and_the_others_give_way() {
        let mins = [(700, 0).into(), (0, 0).into()];
        let got = join(work(1012, 812), Split::default(), 12, &mins);
        assert_eq!(got.rects, [xywh(12, 12, 700, 788), xywh(724, 12, 276, 788)]);
        assert!(got.split.x > 0.69);
    }

    #[test]
    fn a_window_that_can_never_fit_floats() {
        let mins = [(0, 0).into(), (2000, 100).into(), (0, 0).into()];
        let got = join(work(1012, 812), Split::default(), 12, &mins);
        assert_eq!(got.rects[1], None);
        assert_eq!(got.rects[0], xywh(12, 12, 488, 788));
        assert_eq!(got.rects[2], xywh(512, 12, 488, 788));
    }

    /// Any windows on any screen: nothing overlaps or leaves the screen, every
    /// placed window has at least its smallest size, and they keep their order.
    #[test]
    fn random_windows() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut roll = move |lo: i32, hi: i32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            lo + (seed % (hi - lo + 1) as u64) as i32
        };
        for case in 0..30_000 {
            let area = Rectangle::new(
                (roll(-3000, 3000), roll(-100, 100)).into(),
                (roll(320, 3840), roll(240, 2160)).into(),
            );
            let split = Split {
                x: f64::from(roll(0, 100)) / 100.0,
                y: f64::from(roll(0, 100)) / 100.0,
            }
            .clamped();
            let gap = roll(0, 40);
            let mins: Vec<Size<i32, Logical>> = (0..roll(0, 9))
                .map(|_| match roll(0, 2) {
                    0 => Size::default(),
                    1 => (roll(0, 500), roll(0, 400)).into(),
                    _ => (roll(0, 3000), roll(0, 1600)).into(),
                })
                .collect();
            let got = join(area, split, gap, &mins);
            let placed: Vec<(usize, Rect)> = got
                .rects
                .iter()
                .enumerate()
                .filter_map(|(i, r)| r.map(|r| (i, r)))
                .collect();
            let say = format!("case {case}: {area:?} gap {gap} {mins:?} -> {got:?}");
            assert_eq!(got.rects.len(), mins.len(), "{say}");
            for &(i, r) in &placed {
                assert!(area.contains_rect(r), "{say}");
                assert!(r.size.w >= mins[i].w.max(1), "{say}");
                assert!(r.size.h >= mins[i].h.max(1), "{say}");
            }
            for (n, &(_, a)) in placed.iter().enumerate() {
                for &(_, b) in &placed[n + 1..] {
                    assert!(!a.overlaps(b), "{say}");
                }
            }
            // The same places as for the placed ones alone, in their order.
            let alone: Vec<_> = placed.iter().map(|&(i, _)| mins[i]).collect();
            let again = join(area, split, gap, &alone);
            assert_eq!(
                again.rects.iter().flatten().collect::<Vec<_>>(),
                placed.iter().map(|(_, r)| r).collect::<Vec<_>>(),
                "{say}"
            );
        }
    }
}
