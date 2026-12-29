//! Window management: focus, placement, workspaces, overview and switching.

use crate::{
    focus::Focus,
    layout::{Rect, Zone, zone_rect},
    state::Nexus,
    window::{Anim, Closing, Place, RectAnim, TITLEBAR, Window},
};
use nexus_motion::motion;
use smithay::{
    desktop,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_protocols::xdg::shell::server::xdg_toplevel::State as TopState,
    },
    utils::{Logical, Rectangle, SERIAL_COUNTER, Size},
};
use std::time::Duration;

/// The Alt+Tab list while Alt is held.
#[derive(Debug, Clone)]
pub struct Switcher {
    pub ids: Vec<u64>,
    pub selected: usize,
    /// The one under the pointer.
    pub hover: Option<usize>,
}

impl Switcher {
    pub fn step(&mut self, forward: bool) {
        let n = self.ids.len();
        if n > 0 {
            self.selected = (self.selected + if forward { 1 } else { n - 1 }) % n;
        }
    }
}

/// Where the `nth` window goes along one axis with `room` to spare: the middle,
/// then a step further each, starting over before it would leave the screen.
fn cascaded(room: i32, nth: i32) -> i32 {
    const STEP: i32 = 32;
    let middle = room.max(0) / 2;
    middle + nth % (middle / STEP + 1).min(8) * STEP
}

impl Nexus {
    pub fn add_window(&mut self, inner: desktop::Window) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.windows.push(Window::new(id, inner));
        id
    }

    /// First buffer arrived: place the window and animate it in.
    pub fn map_window(&mut self, i: usize) {
        let now = self.now();
        if self.screens.is_empty() {
            return;
        }
        let si = self.current_screen();
        let (work, name, ws) = {
            let s = &self.screens[si];
            (s.work_area(), s.name(), s.workspaces.active_id())
        };
        let open = self.config.motion(motion::WINDOW_OPEN);
        let cascade = (self
            .windows
            .iter()
            .filter(|w| w.mapped && w.screen == name && w.workspace == ws)
            .count()) as i32;
        let w = &mut self.windows[i];
        w.mapped = true;
        w.screen = name;
        w.workspace = ws;
        let pid = w.pid(&self.display);
        w.installed = nexus_launcher::data_dirs().first().and_then(|d| {
            nexus_launcher::installed_by_apps(d, std::path::Path::new("/proc"), pid)
        });
        w.refresh_names();
        let size = w.inner.geometry().size;
        let top = w.top();
        let x = work.loc.x + cascaded(work.size.w - size.w, cascade);
        let y = work.loc.y + cascaded(work.size.h - size.h - top, cascade) + top;
        w.loc = (x, y).into();
        w.floating = Rectangle::new(w.loc, size);
        w.anim = Some(Anim::open(open, now));
        let id = w.id;
        tracing::info!(id, ?size, loc = ?w.loc, "window opened");
        let (title, app_id) = (w.title.clone(), w.app_id.clone());
        let handle = self.foreign_list_state.new_toplevel::<Nexus>(title, app_id);
        self.windows[i].foreign = Some(handle);
        let (max, full) = (
            self.windows[i].maximize_wanted,
            self.windows[i].fullscreen_wanted,
        );
        self.leave_show_desktop(false);
        self.overview_set(false);
        if max {
            self.set_place(id, Place::Maximized);
        }
        if full {
            self.set_fullscreen(id, true);
        }
        if let Some(x) = self.window(id).and_then(|w| w.inner.x11_surface()).cloned() {
            let rect = self.window(id).map(|w| w.rect()).unwrap_or_default();
            if let Err(err) = x.configure(rect) {
                tracing::debug!("X11 configure failed: {err}");
            }
        }
        self.focus(Some(id));
    }

    /// The window left the screen: start the close animation.
    pub fn unmap_window(&mut self, i: usize) {
        let now = self.now();
        let close = self.config.motion(motion::WINDOW_CLOSE);
        let w = &mut self.windows[i];
        if !w.mapped {
            return;
        }
        let rect = w.rect();
        let decorated = w.decorated();
        let shown = !w.minimized;
        w.mapped = false;
        let id = w.id;
        let size = if rect.size.w > 0 && rect.size.h > 0 {
            rect.size
        } else {
            w.snapshot.first().map(|p| p.size).unwrap_or_default()
        };
        let visible = self
            .screens
            .iter()
            .any(|s| s.name() == w.screen && s.workspaces.active_id() == w.workspace);
        if shown && visible && !w.snapshot.is_empty() {
            let anim = Anim::close(close, now, w.anim.as_ref());
            self.closing.push(Closing {
                id,
                screen: w.screen.clone(),
                rect: Rectangle::new(rect.loc, size),
                decorated,
                deco: std::mem::take(&mut w.deco),
                parts: std::mem::take(&mut w.snapshot),
                anim,
            });
        }
        w.snapshot.clear();
        w.anim = None;
        w.geometry_anim = None;
        w.minimized = false;
        w.place = Place::Floating;
        w.before = None;
        w.held = None;
        w.fullscreen = false;
        w.hidden.set(0.0);
        if let Some(handle) = w.foreign.take() {
            self.foreign_list_state.remove_toplevel(&handle);
        }
        tracing::info!(id, "window closed");
        if self.grab.as_ref().is_some_and(|g| g.window() == Some(id)) {
            self.grab = None;
            self.snap_hint = None;
            self.strip = None;
        }
        self.mru.retain(|m| *m != id);
        self.desktop_hidden.retain(|m| *m != id);
        if let Some(sw) = &mut self.switcher {
            sw.ids.retain(|m| *m != id);
            sw.selected = sw.selected.min(sw.ids.len().saturating_sub(1));
            if sw.ids.is_empty() {
                self.switcher = None;
            }
        }
        if self.focused == Some(id) {
            self.focused = None;
            self.focus_top();
        }
        self.schedule_redraw();
    }

    pub fn remove_window(&mut self, id: u64) {
        if let Some(i) = self.windows.iter().position(|w| w.id == id) {
            self.unmap_window(i);
            // Unmapping moves focus, which restacks the list: look again.
            self.windows.retain(|w| w.id != id);
        }
    }

    /// Mapped, not minimized and on the workspace its screen is showing.
    pub fn visible(&self, w: &Window) -> bool {
        w.mapped
            && !w.minimized
            && self
                .screens
                .iter()
                .any(|s| s.name() == w.screen && s.workspaces.active_id() == w.workspace)
    }

    /// Focus the most recently used visible window.
    pub fn focus_top(&mut self) {
        let screen = self
            .screens
            .get(self.current_screen())
            .map(|s| s.name())
            .unwrap_or_default();
        let pick = |same_screen: bool| {
            self.mru.iter().copied().find(|id| {
                self.window(*id)
                    .is_some_and(|w| self.visible(w) && (!same_screen || w.screen == screen))
            })
        };
        let id = pick(true).or_else(|| pick(false));
        self.focus(id);
    }

    /// Raise a window and give it the keyboard.
    pub fn focus(&mut self, id: Option<u64>) {
        let id = id.filter(|id| self.window(*id).is_some_and(|w| w.mapped));
        if let Some(id) = id {
            self.raise(id);
            self.mru.retain(|m| *m != id);
            self.mru.insert(0, id);
        }
        self.focused = id;
        for w in &self.windows {
            let active = Some(w.id) == id;
            w.inner.set_activated(active);
            if let Some(t) = w.inner.toplevel()
                && t.is_initial_configure_sent()
            {
                t.send_pending_configure();
            }
        }
        let target = id.and_then(|id| {
            let w = self.window(id)?;
            let surface = w.surface()?;
            Some(match w.inner.x11_surface() {
                Some(x) => Focus::X11(Box::new(x.clone()), surface),
                None => Focus::Wayland(surface),
            })
        });
        self.set_keyboard_focus(target);
        self.schedule_redraw();
    }

    pub fn set_keyboard_focus(&mut self, target: Option<Focus>) {
        if self.locked {
            return;
        }
        // The secure prompt keeps the keyboard.
        if let Some(prompt) = &self.guard.secure
            && target.as_ref() != Some(&Focus::Wayland(prompt.clone()))
        {
            return;
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, target, SERIAL_COUNTER.next_serial());
        }
    }

    /// Put `id` on top of its layer: always-on-top windows stay above others.
    pub fn raise(&mut self, id: u64) {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else {
            return;
        };
        let w = self.windows.remove(i);
        let at = if w.above {
            self.windows.len()
        } else {
            self.windows
                .iter()
                .position(|w| w.above)
                .unwrap_or(self.windows.len())
        };
        if let (Some(x), Some(xwm)) = (w.inner.x11_surface(), self.xwm.as_mut())
            && let Err(err) = xwm.raise_window(x)
        {
            tracing::debug!("X11 raise failed: {err}");
        }
        self.windows.insert(at, w);
    }

    pub fn close_window(&mut self, id: u64) {
        let Some(w) = self.window(id) else { return };
        if let Some(t) = w.inner.toplevel() {
            t.send_close();
        } else if let Some(x) = w.inner.x11_surface()
            && let Err(err) = x.close()
        {
            tracing::debug!("X11 close failed: {err}");
        }
    }

    pub fn close_focused(&mut self) {
        if let Some(id) = self.focused {
            self.close_window(id);
        }
    }

    /// The content rectangle a window's placement asks for. A floating window
    /// keeps its saved size.
    pub fn target_rect(&self, w: &Window) -> Rect {
        let s = &self.screens[self.screen_index(&w.screen)];
        if w.fullscreen {
            return s.rect();
        }
        let top = w.top();
        let outer = match w.place {
            Place::Floating => return w.floating,
            Place::Maximized => s.work_area(),
            Place::Snapped(zone) => zone_rect(zone, s.work_area(), s.split(w.workspace)),
            Place::Joined => w.slot,
        };
        let (min, max) = w.limits();
        Rectangle::new(
            (outer.loc.x, outer.loc.y + top).into(),
            (
                crate::layout::clamp_len(outer.size.w, min.w, max.w),
                crate::layout::clamp_len(outer.size.h - top, min.h, max.h),
            )
                .into(),
        )
    }

    /// Move and size a window to match its placement, animating from wherever
    /// it is shown now.
    pub fn arrange(&mut self, id: u64, animate: bool) {
        let now = self.now();
        let Some(i) = self.windows.iter().position(|w| w.id == id) else {
            return;
        };
        if self.screens.is_empty() {
            return;
        }
        let from = self.windows[i].presented(now);
        let target = self.target_rect(&self.windows[i]);
        let w = &mut self.windows[i];
        w.held = None;
        w.loc = target.loc;
        let (place, fullscreen) = (w.place, w.fullscreen);
        if let Some(t) = w.inner.toplevel() {
            t.with_pending_state(|s| {
                let mut set = |state: TopState, on: bool| {
                    if on {
                        s.states.set(state);
                    } else {
                        s.states.unset(state);
                    }
                };
                set(TopState::Maximized, place == Place::Maximized);
                set(TopState::Fullscreen, fullscreen);
                let zone = match place {
                    Place::Snapped(z) => Some(z),
                    _ => None,
                };
                for state in [
                    TopState::TiledLeft,
                    TopState::TiledRight,
                    TopState::TiledTop,
                    TopState::TiledBottom,
                ] {
                    set(state, zone.is_some() || place == Place::Joined);
                }
                s.size = (target.size.w > 0 && target.size.h > 0).then_some(target.size);
            });
            if t.is_initial_configure_sent() {
                t.send_pending_configure();
            }
        } else if let Some(x) = w.inner.x11_surface() {
            if let Err(err) = x
                .set_maximized(place == Place::Maximized)
                .and_then(|()| x.set_fullscreen(fullscreen))
            {
                tracing::debug!("X11 state change failed: {err}");
            }
            if let Err(err) = x.configure(target) {
                tracing::debug!("X11 configure failed: {err}");
            }
        }
        let to = crate::window::outer(target, w.decorated());
        let length = self.config.motion(motion::MAXIMIZE).duration;
        if animate && w.mapped && !w.minimized {
            match &mut w.geometry_anim {
                Some(a) if !a.is_done(now) && !length.is_zero() => a.retarget(to, now),
                slot => *slot = Some(RectAnim::new(from, to, now, length)),
            }
        } else {
            w.geometry_anim = None;
        }
        self.schedule_redraw();
    }

    /// Remember the floating rectangle before it is replaced.
    pub(crate) fn save_floating(&mut self, id: u64) {
        if let Some(w) = self.window_mut(id)
            && w.place == Place::Floating
            && !w.fullscreen
        {
            let size = w.inner.geometry().size;
            if size.w > 0 && size.h > 0 {
                w.floating = Rectangle::new(w.loc, size);
            }
        }
    }

    pub fn set_place(&mut self, id: u64, place: Place) {
        let Some(w) = self.window(id) else { return };
        if !w.mapped {
            if let Some(w) = self.window_mut(id) {
                w.maximize_wanted = place == Place::Maximized;
            }
            return;
        }
        self.save_floating(id);
        let Some(w) = self.window_mut(id) else { return };
        w.place = place;
        let Some(size) = self.window(id).map(|w| self.target_rect(w).size) else {
            return;
        };
        let (width, height) = (size.w, size.h);
        match place {
            Place::Maximized => tracing::info!(id, width, height, "maximized"),
            Place::Snapped(z) => tracing::info!(id, width, height, zone = z.name(), "snapped"),
            Place::Floating => tracing::info!(id, width, height, "floating"),
            Place::Joined => tracing::info!(id, width, height, "joined"),
        }
        self.arrange(id, true);
    }

    pub fn set_maximized(&mut self, id: u64, on: bool) {
        let Some(w) = self.window(id) else { return };
        if on {
            self.set_place(id, Place::Maximized);
        } else if w.place == Place::Maximized || !w.mapped {
            self.set_place(id, Place::Floating);
        }
    }

    pub fn snap(&mut self, id: u64, zone: Zone) {
        self.set_place(id, Place::Snapped(zone));
    }

    pub fn set_fullscreen(&mut self, id: u64, on: bool) {
        let Some(w) = self.window(id) else { return };
        if !w.mapped {
            if let Some(w) = self.window_mut(id) {
                w.fullscreen_wanted = on;
            }
            return;
        }
        if w.fullscreen == on {
            return;
        }
        self.save_floating(id);
        if let Some(w) = self.window_mut(id) {
            w.fullscreen = on;
        }
        tracing::info!(id, on, "fullscreen");
        self.arrange(id, true);
    }

    pub fn set_above(&mut self, id: u64, above: bool) {
        if let Some(w) = self.window_mut(id) {
            w.above = above;
        }
        self.raise(id);
        self.schedule_redraw();
    }

    pub fn set_minimized(&mut self, id: u64, on: bool) {
        let now = self.now();
        let length = self.config.motion(motion::MINIMIZE).duration;
        let Some(w) = self.window_mut(id) else { return };
        if !w.mapped || w.minimized == on {
            return;
        }
        w.minimized = on;
        w.hidden.go(if on { 1.0 } else { 0.0 }, now, length);
        tracing::info!(id, on, "minimized");
        if on && self.focused == Some(id) {
            self.focused = None;
            self.focus_top();
        }
        self.schedule_redraw();
    }

    /// Bring a window to the user: its workspace, unminimized and focused.
    pub fn activate(&mut self, id: u64) {
        let Some(w) = self.window(id) else { return };
        let (screen, ws) = (self.screen_index(&w.screen), w.workspace);
        self.leave_show_desktop(false);
        if let Some(index) = self
            .screens
            .get(screen)
            .and_then(|s| s.workspaces.index_of(ws))
        {
            self.switch_workspace(screen, index);
        }
        self.set_minimized(id, false);
        self.focus(Some(id));
    }

    pub fn toggle_show_desktop(&mut self) {
        if self.desktop_hidden.is_empty() {
            self.overview_set(false);
            let ids: Vec<u64> = self
                .windows
                .iter()
                .filter(|w| self.visible(w))
                .map(|w| w.id)
                .collect();
            for id in &ids {
                self.set_minimized(*id, true);
            }
            self.desktop_hidden = ids;
            tracing::info!(on = true, "show desktop");
        } else {
            self.leave_show_desktop(true);
        }
    }

    pub fn leave_show_desktop(&mut self, refocus: bool) {
        let ids = std::mem::take(&mut self.desktop_hidden);
        if ids.is_empty() {
            return;
        }
        for id in &ids {
            self.set_minimized(*id, false);
        }
        tracing::info!(on = false, "show desktop");
        if refocus {
            self.focus_top();
        }
    }

    pub fn minimize_all(&mut self) {
        let ids: Vec<u64> = self
            .windows
            .iter()
            .filter(|w| self.visible(w))
            .map(|w| w.id)
            .collect();
        for id in ids {
            self.set_minimized(id, true);
        }
    }

    pub fn restore_all(&mut self) {
        let ids: Vec<u64> = self
            .windows
            .iter()
            .filter(|w| w.mapped && w.minimized)
            .map(|w| w.id)
            .collect();
        for id in ids {
            self.set_minimized(id, false);
        }
        self.desktop_hidden.clear();
        self.focus_top();
    }

    /// Move a window to the screen that lies that way from its own.
    pub fn move_to_screen(&mut self, id: u64, dir: crate::layout::Direction) {
        let Some(w) = self.window(id) else { return };
        let from = self.screen_index(&w.screen);
        let rects: Vec<_> = self.screens.iter().map(|s| s.rect()).collect();
        let Some(to) = crate::layout::screen_toward(&rects, from, dir) else {
            return;
        };
        self.save_floating(id);
        let (old, new) = (
            self.screens[from].work_area(),
            self.screens[to].work_area(),
        );
        let (name, ws) = (
            self.screens[to].name(),
            self.screens[to].workspaces.active_id(),
        );
        if let Some(w) = self.window_mut(id) {
            w.screen = name.clone();
            w.workspace = ws;
            w.floating.loc += new.loc - old.loc;
        }
        tracing::info!(id, output = name, "moved to output");
        self.arrange(id, true);
    }

    // ---- workspaces -----------------------------------------------------

    pub fn switch_workspace(&mut self, screen: usize, index: usize) {
        let now = self.now();
        let length = self.config.motion(motion::WORKSPACE).duration;
        let Some(s) = self.screens.get_mut(screen) else {
            return;
        };
        let before = s.workspaces.active();
        let held = s.workspaces.position.is_held();
        s.workspaces.switch(index, now, length);
        let after = s.workspaces.active();
        if before == after && !held {
            return;
        }
        tracing::info!(index = after, "workspace");
        self.desktop_hidden.clear();
        self.focus_top();
        self.schedule_redraw();
        self.prune_workspaces_later();
    }

    /// Empty workspaces that were left behind go away, once the slide from
    /// one to the other has ended.
    pub fn prune_workspaces_later(&mut self) {
        let length = self.config.motion(motion::WORKSPACE).duration;
        let inserted = self.handle.insert_source(
            Timer::from_duration(length + Duration::from_millis(50)),
            |_, _, state: &mut Nexus| {
                state.prune_workspaces();
                TimeoutAction::Drop
            },
        );
        if let Err(err) = inserted {
            tracing::error!("cannot tidy the workspaces later: {err}");
        }
    }

    /// Remove every workspace without a window that nobody is looking at.
    /// Not while the overview is open or a window is held: the places it
    /// could be dropped on must stay where they are.
    fn prune_workspaces(&mut self) {
        if self.overview.target() > 0.0 || self.overview.is_held() || self.grab.is_some() {
            return;
        }
        let now = self.now();
        let (mut again, mut changed) = (false, false);
        for s in &mut self.screens {
            if s.workspaces.position.is_held() || s.workspaces.position.moving(now) {
                again = true;
                continue;
            }
            let name = s.name();
            let before = s.workspaces.len();
            for index in (0..before).rev() {
                let Some(id) = s.workspaces.id(index) else {
                    continue;
                };
                let used = self
                    .windows
                    .iter()
                    .any(|w| w.screen == name && w.workspace == id);
                if index != s.workspaces.active() && !used && s.workspaces.remove(index).is_some() {
                    s.splits.remove(&id);
                }
            }
            if s.workspaces.len() != before {
                tracing::info!(count = s.workspaces.len(), "empty workspace removed");
                changed = true;
            }
        }
        if changed {
            self.schedule_redraw();
        }
        if again {
            self.prune_workspaces_later();
        }
    }

    pub fn workspace_relative(&mut self, step: i32) {
        let si = self.current_screen();
        let Some(s) = self.screens.get(si) else {
            return;
        };
        let to = (s.workspaces.active() as i32 + step).max(0) as usize;
        self.switch_workspace(si, to);
    }

    pub fn workspace_new(&mut self) {
        let si = self.current_screen();
        if let Some(i) = self.screens.get_mut(si).and_then(|s| s.workspaces.add()) {
            self.switch_workspace(si, i);
        }
        self.schedule_redraw();
    }

    /// Close the active workspace; its windows move to the one before.
    pub fn workspace_close(&mut self) {
        let si = self.current_screen();
        let Some(s) = self.screens.get_mut(si) else {
            return;
        };
        let name = s.name();
        let Some((gone, heir)) = s.workspaces.remove(s.workspaces.active()) else {
            return;
        };
        s.splits.remove(&gone);
        for w in &mut self.windows {
            if w.screen == name && w.workspace == gone {
                w.workspace = heir;
            }
        }
        tracing::info!(
            count = self.screens[si].workspaces.len(),
            "workspace closed"
        );
        self.focus_top();
        self.schedule_redraw();
    }

    pub fn move_to_workspace(&mut self, id: u64, index: usize) {
        let Some(w) = self.window(id) else { return };
        let si = self.screen_index(&w.screen);
        let Some(s) = self.screens.get_mut(si) else {
            return;
        };
        // One past the end means a new workspace.
        let index = if index >= s.workspaces.len() {
            match s.workspaces.add() {
                Some(i) => i,
                None => return,
            }
        } else {
            index
        };
        let Some(ws) = s.workspaces.id(index) else {
            return;
        };
        if let Some(w) = self.window_mut(id) {
            w.workspace = ws;
        }
        tracing::info!(id, index, "moved to workspace");
        if self.focused == Some(id) {
            self.focused = None;
            self.focus_top();
        }
        self.schedule_redraw();
    }

    // ---- overview and switcher -------------------------------------------

    pub fn overview_open(&self) -> bool {
        self.overview.target() > 0.5
    }

    pub fn overview_set(&mut self, open: bool) {
        let now = self.now();
        let target = if open { 1.0 } else { 0.0 };
        if self.overview.target() == target && !self.overview.is_held() {
            return;
        }
        if open {
            self.leave_show_desktop(false);
            self.switcher = None;
            // It opens where the window in front is seen, chosen.
            self.overview_scroll.clear();
            self.overview_selected = self.focused;
            self.overview_ring = false;
            if let Some(id) = self.focused
                && let Some(w) = self.window(id)
                && let Some(screen) = self.screens.get(self.screen_index(&w.screen))
            {
                let at = crate::render::overview::reveal(self, screen, id);
                let name = screen.name();
                self.overview_scroll.insert(name, at);
            }
        } else {
            self.overview_touch = None;
        }
        let length = self.config.motion(motion::WORKSPACE).duration;
        self.overview.go(target, now, length);
        if !open {
            self.prune_workspaces_later();
        }
        tracing::info!(open, "overview");
        self.schedule_redraw();
    }

    /// Scroll one screen's overview grid by `delta`, held at both ends.
    pub fn overview_scroll_by(&mut self, si: usize, delta: f64) {
        let Some(screen) = self.screens.get(si) else {
            return;
        };
        let shape = crate::render::overview::shape(self, screen);
        if shape.max_scroll <= 0.0 || !delta.is_finite() {
            return;
        }
        let at = (shape.scroll + delta).clamp(0.0, shape.max_scroll);
        if at != shape.scroll {
            let name = screen.name();
            self.overview_scroll.insert(name, at);
            self.schedule_redraw();
        }
    }

    /// Move the overview's chosen window by `by` places in grid order,
    /// scrolling it into view. `by` is in windows, columns included by
    /// the caller for up and down.
    pub fn overview_select(&mut self, by: isize) {
        let si = self.current_screen();
        let Some(screen) = self.screens.get(si) else {
            return;
        };
        let ids = crate::render::overview::ids(self, screen);
        if ids.is_empty() {
            return;
        }
        let at = self
            .overview_selected
            .and_then(|id| ids.iter().position(|other| *other == id))
            .map_or(0, |i| {
                (i as isize + by).clamp(0, ids.len() as isize - 1) as usize
            });
        let id = ids[at];
        self.overview_selected = Some(id);
        self.overview_ring = true;
        let scroll = crate::render::overview::reveal(self, screen, id);
        let name = screen.name();
        self.overview_scroll.insert(name, scroll);
        self.schedule_redraw();
    }

    /// Open the overview's chosen window.
    pub fn overview_activate(&mut self) {
        if let Some(id) = self.overview_selected
            && self.window(id).is_some()
        {
            self.overview_set(false);
            self.activate(id);
        }
    }

    /// Ctrl twice: show where the pointer is, until the next thing happens.
    pub fn find_pointer(&mut self) {
        self.spotlight = Some(self.now());
        tracing::info!(on = true, "find the pointer");
        self.schedule_redraw();
    }

    /// A key, a click or a movement: the person has seen it.
    pub fn end_spotlight(&mut self) {
        if self.spotlight.take().is_some() {
            tracing::info!(on = false, "find the pointer");
            self.schedule_redraw();
        }
    }

    pub fn switcher_step(&mut self, forward: bool) {
        if self.switcher.is_none() {
            self.overview_set(false);
            self.leave_show_desktop(false);
            let ids: Vec<u64> = self
                .mru
                .iter()
                .copied()
                .filter(|id| self.window(*id).is_some_and(|w| w.mapped))
                .collect();
            if ids.is_empty() {
                return;
            }
            // With nothing focused the first step lands on the newest window.
            let selected = if self.focused == ids.first().copied() {
                0
            } else if forward {
                ids.len() - 1
            } else {
                0
            };
            self.switcher = Some(Switcher { ids, selected, hover: None });
        }
        if let Some(sw) = &mut self.switcher {
            sw.step(forward);
            tracing::info!(selected = sw.ids.get(sw.selected), "switcher");
        }
        self.schedule_redraw();
    }

    pub fn switcher_commit(&mut self) {
        if let Some(sw) = self.switcher.take()
            && let Some(id) = sw.ids.get(sw.selected)
        {
            self.activate(*id);
        }
        self.schedule_redraw();
    }

    /// A click on the `index`th window of the list, or beside them all.
    pub fn switcher_click(&mut self, index: Option<usize>) {
        if let (Some(sw), Some(index)) = (&mut self.switcher, index) {
            sw.selected = index.min(sw.ids.len().saturating_sub(1));
            self.switcher_commit();
        } else {
            self.switcher = None;
            self.schedule_redraw();
        }
    }

    /// Re-fit placed windows when a panel or an output changes.
    pub fn sync_work_area(&mut self) {
        let areas: Vec<(Rect, Rect)> = self
            .screens
            .iter()
            .map(|s| (s.rect(), s.work_area()))
            .collect();
        if areas == self.last_areas {
            return;
        }
        self.last_areas = areas;
        let ids: Vec<(u64, bool)> = self
            .windows
            .iter()
            .filter(|w| w.mapped)
            .map(|w| (w.id, w.place != Place::Floating || w.fullscreen))
            .collect();
        for (id, placed) in ids {
            if placed {
                self.arrange(id, false);
            } else {
                self.clamp_floating(id);
            }
        }
        self.schedule_redraw();
    }

    /// The smallest a resize may make a window.
    pub fn minimum_size(&self) -> Size<i32, Logical> {
        (120, TITLEBAR).into()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn new_windows_stay_on_the_screen() {
        assert_eq!(super::cascaded(400, 0), 200);
        assert_eq!(super::cascaded(400, 1), 232);
        for room in [-50, 0, 31, 60, 95, 700, 3000] {
            for nth in 0..40 {
                let at = super::cascaded(room, nth);
                assert!((0..=room.max(0)).contains(&at), "{room} {nth}: {at}");
            }
        }
    }
}
