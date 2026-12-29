//! Pointer: what is under it, window drags and resizes, hot corners.

use crate::{
    focus::Focus,
    layout::{self, Edges, Rect, Seam, Snap, Split, Zone},
    render::{decor::Button, overview, switcher},
    state::Nexus,
    window::{Place, RectAnim},
};
use nexus_motion::motion;
use smithay::{
    backend::input::ButtonState,
    desktop::{WindowSurfaceType, layer_map_for_output},
    input::pointer::{ButtonEvent, CursorIcon, MotionEvent, RelativeMotionEvent},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Serial, Size},
    wayland::{
        pointer_constraints::{PointerConstraint, with_pointer_constraint},
        shell::wlr_layer::{KeyboardInteractivity, Layer},
    },
};
use std::{collections::HashMap, time::Duration};

pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// Movement before a press becomes a drag.
const DRAG_SLOP: f64 = 4.0;

/// Something the pointer is holding.
#[derive(Debug, Clone, Copy)]
pub enum Grab {
    Move {
        id: u64,
        start: Point<f64, Logical>,
        /// Window content location minus pointer location.
        grip: Point<f64, Logical>,
        button: u32,
        moved: bool,
    },
    Resize {
        id: u64,
        edges: Edges,
        start: Point<f64, Logical>,
        size: Size<i32, Logical>,
        /// Right and bottom of the contents, which left/top resizes keep.
        anchor: Point<i32, Logical>,
        button: u32,
    },
    Seam {
        screen: usize,
        workspace: u64,
        seam: Seam,
        button: u32,
    },
    /// A title bar button held down.
    Button { id: u64, which: Button, button: u32 },
    /// A window thumbnail in the overview.
    Overview {
        id: u64,
        start: Point<f64, Logical>,
        /// Where in the window it is held, as a fraction of its size.
        grip: Point<f64, Logical>,
        button: u32,
        moved: bool,
    },
    /// A press that was ours alone: no program hears the button go up.
    Spent { button: u32 },
}

impl Grab {
    pub fn window(&self) -> Option<u64> {
        match *self {
            Grab::Move { id, .. }
            | Grab::Resize { id, .. }
            | Grab::Button { id, .. }
            | Grab::Overview { id, .. } => Some(id),
            Grab::Seam { .. } | Grab::Spent { .. } => None,
        }
    }

    fn button(&self) -> u32 {
        match *self {
            Grab::Move { button, .. }
            | Grab::Resize { button, .. }
            | Grab::Seam { button, .. }
            | Grab::Button { button, .. }
            | Grab::Overview { button, .. }
            | Grab::Spent { button } => button,
        }
    }
}

/// The surface and where it begins, or the window button.
pub type Over = (
    Option<(WlSurface, Point<f64, Logical>)>,
    Option<(u64, Button)>,
);

/// What is under the pointer.
pub enum Hit {
    Surface {
        surface: WlSurface,
        at: Point<f64, Logical>,
        window: Option<u64>,
        focusable: bool,
    },
    Titlebar {
        window: u64,
    },
    Button {
        window: u64,
        button: Button,
    },
    Edge {
        window: u64,
        edges: Edges,
    },
    Seam {
        screen: usize,
        workspace: u64,
        seam: Seam,
    },
    OverviewWindow {
        window: u64,
    },
    OverviewWorkspace {
        screen: usize,
        index: usize,
    },
    /// The Alt+Tab list is open: a window in it, its panel, or beside it.
    Switcher {
        index: Option<usize>,
        panel: bool,
    },
    Nothing,
}

fn edges_cursor(e: Edges) -> CursorIcon {
    match (e.left, e.right, e.top, e.bottom) {
        (true, _, true, _) => CursorIcon::NwResize,
        (true, _, _, true) => CursorIcon::SwResize,
        (_, true, true, _) => CursorIcon::NeResize,
        (_, true, _, true) => CursorIcon::SeResize,
        (true, ..) => CursorIcon::WResize,
        (_, true, ..) => CursorIcon::EResize,
        (_, _, true, _) => CursorIcon::NResize,
        _ => CursorIcon::SResize,
    }
}

impl Nexus {
    pub fn hit(&self, pos: Point<f64, Logical>) -> Hit {
        let si = self.screen_at(pos);
        let Some(screen) = self.screens.get(si) else {
            return Hit::Nothing;
        };
        let now = self.now();
        if !self.locked
            && let Some(prompt) = &self.guard.secure
        {
            let layers = smithay::desktop::layer_map_for_output(&screen.output);
            let origin = screen.rect().loc;
            return layers
                .layers()
                .find(|l| l.wl_surface() == prompt)
                .and_then(|l| {
                    let geo = layers.layer_geometry(l)?;
                    let at = pos - (origin + geo.loc).to_f64();
                    l.surface_under(at, WindowSurfaceType::ALL)
                        .map(|(surface, p)| Hit::Surface {
                            surface,
                            at: (p + origin + geo.loc).to_f64(),
                            window: None,
                            focusable: true,
                        })
                })
                .unwrap_or(Hit::Nothing);
        }
        if self.locked {
            return screen
                .lock_surface
                .as_ref()
                .and_then(|l| {
                    let origin = screen.rect().loc;
                    smithay::desktop::utils::under_from_surface_tree(
                        l.wl_surface(),
                        pos - origin.to_f64(),
                        (0, 0),
                        WindowSurfaceType::ALL,
                    )
                    .map(|(surface, at)| Hit::Surface {
                        surface,
                        at: (at + origin).to_f64(),
                        window: None,
                        focusable: true,
                    })
                })
                .unwrap_or(Hit::Nothing);
        }
        if self.switcher.is_some() {
            let places = switcher::places(self, screen);
            return Hit::Switcher {
                index: places.as_ref().and_then(|p| p.at(pos)),
                panel: places.is_some_and(|p| p.panel.to_f64().contains(pos)),
            };
        }
        if self.overview_open() {
            if let Some(hit) = self.hit_layer(si, pos, &[Layer::Overlay]) {
                return hit;
            }
            for (index, rect) in overview::strip_rects(screen).into_iter().enumerate() {
                if rect.to_f64().contains(pos) {
                    return Hit::OverviewWorkspace { screen: si, index };
                }
            }
            // What is seen is what is clicked: pictures scrolled out of
            // the grid's window, under the strip or below it, are not hit.
            let view = crate::layout::overview_viewport(screen.work_area());
            if !view.contains(pos) {
                return Hit::Nothing;
            }
            return overview::placements(self, screen)
                .into_iter()
                .rev()
                .find(|(_, rect, _)| overview::with_name(*rect).contains(pos))
                .map_or(Hit::Nothing, |(window, ..)| Hit::OverviewWindow { window });
        }
        let fullscreen = self.has_fullscreen(si);
        let upper: &[Layer] = if fullscreen {
            &[Layer::Overlay]
        } else {
            &[Layer::Overlay, Layer::Top]
        };
        if let Some(hit) = self.hit_layer(si, pos, upper) {
            return hit;
        }
        for x in self.x_popups.iter().rev() {
            let geo = x.geometry();
            if let Some(surface) = x.wl_surface()
                && let Some((surface, at)) = smithay::desktop::utils::under_from_surface_tree(
                    &surface,
                    pos - geo.loc.to_f64(),
                    (0, 0),
                    WindowSurfaceType::ALL,
                )
            {
                return Hit::Surface {
                    surface,
                    at: (at + geo.loc).to_f64(),
                    window: None,
                    focusable: false,
                };
            }
        }
        if let Some((seam, workspace)) = self.seam_under(si, pos) {
            return Hit::Seam {
                screen: si,
                workspace,
                seam,
            };
        }
        for w in self
            .windows
            .iter()
            .rev()
            .filter(|w| self.visible(w) && w.screen == screen.name())
        {
            let outer = w.presented(now);
            let resizable = !matches!(w.place, Place::Maximized | Place::Joined) && !w.fullscreen;
            if resizable
                && w.decorated()
                && let Some(edges) = layout::edges_at(pos, w.outer())
            {
                return Hit::Edge {
                    window: w.id,
                    edges,
                };
            }
            let origin = w.surface_origin();
            if let Some((surface, at)) = w
                .inner
                .surface_under(pos - origin.to_f64(), WindowSurfaceType::ALL)
            {
                if crate::stopped::surface_stopped(&self.display, &surface) {
                    return Hit::Nothing;
                }
                // A client-side shadow hanging outside is not the window.
                let popup = w.surface().as_ref() != Some(&surface);
                if popup || w.rect().to_f64().contains(pos) {
                    return Hit::Surface {
                        surface,
                        at: (at + origin).to_f64(),
                        window: Some(w.id),
                        focusable: true,
                    };
                }
            }
            // A window with its own frame: its popups came first, just above.
            if resizable
                && !w.decorated()
                && let Some(edges) = layout::edges_around(pos, w.rect()).and_then(|edges| {
                    let (min, max) = w.limits();
                    layout::possible(edges, min, max)
                })
            {
                return Hit::Edge {
                    window: w.id,
                    edges,
                };
            }
            if w.decorated() && outer.contains(pos) && pos.y < f64::from(w.loc.y) {
                return match Button::at(pos, w.outer()) {
                    Some(button) => Hit::Button {
                        window: w.id,
                        button,
                    },
                    None => Hit::Titlebar { window: w.id },
                };
            }
            if w.outer().to_f64().contains(pos) && w.is_x11() {
                return Hit::Nothing;
            }
        }
        self.hit_layer(si, pos, &[Layer::Bottom, Layer::Background])
            .unwrap_or(Hit::Nothing)
    }

    pub fn has_fullscreen(&self, screen: usize) -> bool {
        let Some(s) = self.screens.get(screen) else {
            return false;
        };
        self.windows
            .iter()
            .rev()
            .find(|w| self.visible(w) && w.screen == s.name())
            .is_some_and(|w| w.fullscreen)
    }

    fn seam_under(&self, si: usize, pos: Point<f64, Logical>) -> Option<(Seam, u64)> {
        let screen = self.screens.get(si)?;
        let workspace = screen.workspaces.active_id();
        if let Some(join) = screen.joins.get(&workspace) {
            let covered = self.windows.iter().any(|w| {
                self.visible(w)
                    && w.screen == screen.name()
                    && (w.fullscreen || w.place == Place::Maximized)
            });
            return layout::seam_at(pos, &join.zones, screen.work_area(), join.split)
                .filter(|_| !covered)
                .map(|seam| (seam, workspace));
        }
        let zones: Vec<Zone> = self
            .windows
            .iter()
            .filter(|w| self.visible(w) && w.screen == screen.name() && !w.fullscreen)
            .filter_map(|w| match w.place {
                Place::Snapped(z) => Some(z),
                _ => None,
            })
            .collect();
        layout::seam_at(pos, &zones, screen.work_area(), screen.split(workspace))
            .map(|seam| (seam, workspace))
    }

    fn hit_layer(&self, si: usize, pos: Point<f64, Logical>, wanted: &[Layer]) -> Option<Hit> {
        let screen = self.screens.get(si)?;
        let origin = screen.output.current_location();
        let local = pos - origin.to_f64();
        let map = layer_map_for_output(&screen.output);
        for layer in wanted {
            let Some(surface) = map.layer_under(*layer, local) else {
                continue;
            };
            let geo = map.layer_geometry(surface)?;
            if let Some((found, at)) =
                surface.surface_under(local - geo.loc.to_f64(), WindowSurfaceType::ALL)
            {
                let focusable =
                    surface.cached_state().keyboard_interactivity != KeyboardInteractivity::None;
                return Some(Hit::Surface {
                    surface: found,
                    at: (at + geo.loc + origin).to_f64(),
                    window: None,
                    focusable,
                });
            }
        }
        None
    }

    /// Keep the pointer on a screen.
    pub fn clamp_to_screens(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        if self.screens.iter().any(|s| s.rect().to_f64().contains(pos)) {
            return pos;
        }
        let old = self.pointer_location();
        let Some(r) = self.screens.get(self.screen_at(old)).map(|s| s.rect()) else {
            return pos;
        };
        let r = r.to_f64();
        (
            pos.x.clamp(r.loc.x, r.loc.x + r.size.w - 1.0),
            pos.y.clamp(r.loc.y, r.loc.y + r.size.h - 1.0),
        )
            .into()
    }

    /// Motion from a device that reports movement rather than position.
    pub fn pointer_relative(
        &mut self,
        delta: Point<f64, Logical>,
        unaccel: Point<f64, Logical>,
        utime: u64,
    ) {
        if delta.x != 0.0 || delta.y != 0.0 {
            self.end_spotlight();
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let pos = pointer.current_location();
        let focus = match self.hit(pos) {
            Hit::Surface { surface, at, .. } => Some((surface, at)),
            _ => None,
        };
        pointer.relative_motion(
            self,
            focus.clone(),
            &RelativeMotionEvent {
                delta,
                delta_unaccel: unaccel,
                utime,
            },
        );
        let mut next = self.clamp_to_screens(pos + delta);
        if let Some((surface, at)) = &focus {
            let (mut locked, mut confined) = (false, false);
            with_pointer_constraint(surface, &pointer, |c| match c {
                Some(c) if c.is_active() => match &*c {
                    PointerConstraint::Locked(_) => locked = true,
                    PointerConstraint::Confined(_) => confined = true,
                },
                _ => {}
            });
            if locked {
                pointer.frame(self);
                return;
            }
            if confined {
                let still_inside = matches!(
                    self.hit(next),
                    Hit::Surface { surface: ref s, .. } if s == surface
                );
                if !still_inside {
                    next = pos;
                }
                let _ = at;
            }
        }
        self.pointer_moved(next, (utime / 1000) as u32);
    }

    pub fn pointer_moved(&mut self, pos: Point<f64, Logical>, time: u32) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        self.drag_to(pos);
        let hit = if self.grab.is_some() {
            Hit::Nothing
        } else {
            self.hit(pos)
        };
        if let Hit::OverviewWindow { window } = hit
            && (self.overview_ring || self.overview_selected != Some(window))
        {
            self.overview_selected = Some(window);
            if std::mem::take(&mut self.overview_ring) {
                self.schedule_redraw();
            }
        }
        let seam = match (&hit, self.grab) {
            (
                &Hit::Seam {
                    screen,
                    workspace,
                    seam,
                },
                _,
            )
            | (
                _,
                Some(Grab::Seam {
                    screen,
                    workspace,
                    seam,
                    ..
                }),
            ) => Some((screen, workspace, seam)),
            _ => None,
        };
        if let Some(sw) = &mut self.switcher {
            let over = match hit {
                Hit::Switcher { index, .. } => index,
                _ => None,
            };
            if std::mem::replace(&mut sw.hover, over) != over {
                self.schedule_redraw();
            }
        }
        if seam != self.seam_hover {
            self.seam_hover = seam;
            self.schedule_redraw();
        }
        // Cursor shape: ours over our own parts, the client's over its own.
        let ours = match &hit {
            Hit::Edge { edges, .. } => Some(edges_cursor(*edges)),
            Hit::Seam { seam, .. } => Some(match (seam.x, seam.y) {
                (true, false) => CursorIcon::ColResize,
                (false, true) => CursorIcon::RowResize,
                _ => CursorIcon::AllResize,
            }),
            Hit::Surface { .. } => None,
            _ => Some(CursorIcon::Default),
        };
        let ours = match self.grab {
            Some(Grab::Resize { edges, .. }) => Some(edges_cursor(edges)),
            Some(Grab::Move { .. } | Grab::Overview { .. }) => Some(CursorIcon::Grabbing),
            Some(Grab::Seam { seam, .. }) => Some(match (seam.x, seam.y) {
                (true, false) => CursorIcon::ColResize,
                (false, true) => CursorIcon::RowResize,
                _ => CursorIcon::AllResize,
            }),
            _ => ours,
        };
        self.cursor.set_override(ours);
        let hover = match &hit {
            Hit::Button { window, button } => Some((*window, *button)),
            _ => None,
        };
        self.set_hover(hover);
        let focus = match hit {
            Hit::Surface { surface, at, .. } => Some((surface, at)),
            _ => None,
        };
        self.pointer_over = (focus.clone(), hover);
        pointer.motion(
            self,
            focus.clone(),
            &MotionEvent {
                location: pos,
                serial,
                time,
            },
        );
        pointer.frame(self);
        if let Some((surface, _)) = focus {
            with_pointer_constraint(&surface, &pointer, |c| {
                if let Some(c) = c
                    && !c.is_active()
                {
                    c.activate();
                }
            });
        }
        self.hot_corner(pos);
        self.schedule_redraw();
    }

    /// Windows also open, close and move under a mouse that lies still: tell
    /// the one that is under it now, or its first click would be lost.
    pub fn refresh_pointer(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if self.grab.is_some() || pointer.is_grabbed() {
            return;
        }
        let pos = pointer.current_location();
        let over: Over = match self.hit(pos) {
            Hit::Surface { surface, at, .. } => (Some((surface, at)), None),
            Hit::Button { window, button } => (None, Some((window, button))),
            _ => (None, None),
        };
        let told = pointer.current_focus();
        if over == self.pointer_over && told.as_ref() == over.0.as_ref().map(|(s, _)| s) {
            return;
        }
        self.pointer_moved(pos, self.now().as_millis() as u32);
    }

    fn set_hover(&mut self, hover: Option<(u64, Button)>) {
        for w in &mut self.windows {
            let h = hover.filter(|(id, _)| *id == w.id).map(|(_, b)| b);
            if w.deco.hover != h {
                w.deco.hover = h;
            }
        }
    }

    fn drag_to(&mut self, pos: Point<f64, Logical>) {
        let Some(grab) = self.grab else { return };
        match grab {
            Grab::Move {
                id,
                start,
                mut grip,
                button,
                moved,
            } => {
                if !moved {
                    if (pos.x - start.x).hypot(pos.y - start.y) < DRAG_SLOP {
                        return;
                    }
                    grip = self.unplace_for_drag(id, start);
                    self.grab = Some(Grab::Move {
                        id,
                        start,
                        grip,
                        button,
                        moved: true,
                    });
                }
                let loc = (pos + grip).to_i32_round();
                let si = self.screen_at(pos);
                if let Some(screen) = self.screens.get(si) {
                    let (name, ws) = (screen.name(), screen.workspaces.active_id());
                    if let Some(w) = self.window_mut(id) {
                        w.loc = loc;
                        w.floating.loc = loc;
                        w.screen = name;
                        w.workspace = ws;
                        // While restoring, the springs chase the pointer.
                        let to = w.outer();
                        let now = self.now();
                        if let Some(w) = self.window_mut(id)
                            && let Some(a) = &mut w.geometry_anim
                        {
                            a.retarget(to, now);
                        }
                    }
                }
                self.configure_x11(id);
                self.strip_follow(pos);
                self.update_snap_hint(pos);
            }
            Grab::Resize {
                id,
                edges,
                start,
                size,
                anchor,
                ..
            } => {
                let delta = (
                    (pos.x - start.x).round() as i32,
                    (pos.y - start.y).round() as i32,
                );
                let floor = self.minimum_size();
                let Some(w) = self.window_mut(id) else { return };
                let (mut min, max) = w.limits();
                // Never so small that the buttons are gone.
                min.w = min.w.max(floor.w);
                min.h = min.h.max(floor.h);
                let new = layout::resize(size, edges, delta, min, max);
                if let Some(t) = w.inner.toplevel() {
                    t.with_pending_state(|s| {
                        s.states.set(
                            smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Resizing,
                        );
                        s.size = Some(new);
                    });
                    t.send_pending_configure();
                } else if let Some(x) = w.inner.x11_surface() {
                    let loc: Point<i32, Logical> = (
                        if edges.left {
                            anchor.x - new.w
                        } else {
                            w.loc.x
                        },
                        if edges.top { anchor.y - new.h } else { w.loc.y },
                    )
                        .into();
                    if x.configure(Rectangle::new(loc, new)).is_ok() {
                        w.loc = loc;
                    }
                }
            }
            Grab::Seam {
                screen,
                workspace,
                seam,
                ..
            } => {
                let Some(s) = self.screens.get_mut(screen) else {
                    return;
                };
                let split = layout::split_at(pos, seam, s.work_area(), s.split(workspace));
                if s.split(workspace) == split {
                    return;
                }
                s.splits.insert(workspace, split);
                self.seam_moved = true;
            }
            Grab::Overview {
                id,
                start,
                grip,
                button,
                moved,
            } => {
                if !moved && (pos.x - start.x).hypot(pos.y - start.y) >= DRAG_SLOP {
                    self.grab = Some(Grab::Overview {
                        id,
                        start,
                        grip,
                        button,
                        moved: true,
                    });
                    self.raise(id);
                }
                if matches!(self.grab, Some(Grab::Overview { moved: true, .. })) {
                    self.overview_drag(id, start, grip, pos);
                }
            }
            Grab::Button { .. } | Grab::Spent { .. } => {}
        }
        self.schedule_redraw();
    }

    fn configure_x11(&self, id: u64) {
        if let Some(w) = self.window(id)
            && let Some(x) = w.inner.x11_surface()
            && let Err(err) = x.configure(w.rect())
        {
            tracing::debug!("X11 configure failed: {err}");
        }
    }

    /// A snapped or maximized window being dragged gets its old size back under
    /// the pointer. Returns the new grip.
    fn unplace_for_drag(&mut self, id: u64, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        let now = self.now();
        let Some(w) = self.window(id) else {
            return Point::default();
        };
        if matches!(w.place, Place::Floating | Place::Joined) && !w.fullscreen {
            return w.loc.to_f64() - pos;
        }
        let shown = w.presented(now);
        let size = w.floating.size;
        let top = w.top();
        let fx = ((pos.x - shown.loc.x) / shown.size.w.max(1.0)).clamp(0.0, 1.0);
        let grip = Point::<f64, Logical>::from((
            -(fx * f64::from(size.w)),
            (shown.loc.y + f64::from(top) - pos.y).min(f64::from(top)),
        ));
        if let Some(w) = self.window_mut(id) {
            w.floating.loc = (pos + grip).to_i32_round();
            w.place = Place::Floating;
            w.fullscreen = false;
        }
        tracing::info!(id, width = size.w, height = size.h, "restored by drag");
        self.arrange(id, true);
        grip
    }

    /// The workspace whose map in the top bar is at `pos`. The shell tells
    /// where its maps are, as it does for task bar buttons.
    fn workspace_map_at(&self, pos: Point<f64, Logical>) -> Option<usize> {
        let screen = self.screens.get(self.screen_at(pos))?;
        let prefix = format!("nexus.workspace.{}.", screen.name());
        self.icon_rects
            .iter()
            .find_map(|(name, rect)| {
                let index = name.strip_prefix(&prefix)?.parse::<usize>().ok()?;
                rect.to_f64().contains(pos).then_some(index)
            })
            .filter(|i| *i < screen.workspaces.len())
    }

    fn update_snap_hint(&mut self, pos: Point<f64, Logical>) {
        let si = self.screen_at(pos);
        // A workspace map is a target of its own.
        if self.strip.as_ref().is_some_and(|s| s.over) || self.workspace_map_at(pos).is_some() {
            self.snap_hint = None;
            return;
        }
        let snapping = self.config.windows.snap;
        // Among joined windows a drop swaps, and only the top edge snaps.
        let joined = self.joined(si).is_some();
        let swap = match self.grab {
            Some(Grab::Move { id, .. }) if joined => self.join_target(id, pos).map(|t| t.1),
            _ => None,
        };
        let target = self.screens.get(si).filter(|_| snapping).and_then(|s| {
            layout::snap_at(pos, s.rect()).map(|snap| match snap {
                Snap::Maximize => {
                    let mut r = s.work_area();
                    let gap = layout::gap();
                    r.loc += (gap / 2, gap / 2).into();
                    r.size -= (gap, gap).into();
                    r
                }
                Snap::Zone(_) if joined => Rect::default(),
                Snap::Zone(z) => {
                    layout::zone_rect(z, s.work_area(), s.split(s.workspaces.active_id()))
                }
            })
        });
        let target = target.filter(|r| !r.size.is_empty()).or(swap);
        let now = self.now();
        let length = self.config.motion(motion::MAXIMIZE).duration;
        match (target, &mut self.snap_hint) {
            (Some(to), Some(a)) => a.retarget(to, now),
            (Some(to), slot @ None) => {
                // Grows out of the pointer.
                let from = Rectangle::new(pos, (1.0, 1.0).into());
                *slot = Some(RectAnim::new(from, to, now, length));
            }
            (None, slot) => *slot = None,
        }
    }

    fn finish_grab(&mut self, grab: Grab, pos: Point<f64, Logical>) {
        self.snap_hint = None;
        let strip = self.strip.take();
        match grab {
            Grab::Move { id, moved, .. } => {
                if !moved {
                    return;
                }
                let on_map = strip.as_ref().and_then(|s| s.hover);
                if let Some(index) = on_map.or_else(|| self.workspace_map_at(pos)) {
                    self.clamp_floating(id);
                    self.move_to_workspace(id, index);
                    // Back to its place if that was the workspace shown.
                    self.rejoin();
                    if self.window(id).is_some_and(|w| w.place == Place::Joined) {
                        self.arrange(id, true);
                    }
                    return;
                }
                // Between the maps: it stays where it is, not at an edge.
                if strip.is_some_and(|s| s.over) {
                    self.clamp_floating(id);
                    return;
                }
                let si = self.screen_at(pos);
                let snap = self
                    .screens
                    .get(si)
                    .filter(|_| self.config.windows.snap)
                    .and_then(|s| layout::snap_at(pos, s.rect()));
                tracing::info!(id, "move finished");
                if self.joined(si).is_some() {
                    if snap == Some(Snap::Maximize) {
                        self.set_place(id, Place::Maximized);
                    } else if let Some((other, _)) = self.join_target(id, pos) {
                        self.join_swap(id, other);
                    }
                    // Back to its place, or into one.
                    if self.window(id).is_some_and(|w| w.place == Place::Joined) {
                        self.arrange(id, true);
                    }
                    return;
                }
                // Dragged out of a joined screen or workspace: it floats here.
                if let Some(w) = self.window_mut(id)
                    && w.place == Place::Joined
                {
                    w.before = None;
                    w.place = Place::Floating;
                    w.floating.loc = w.loc;
                    self.arrange(id, true);
                }
                match snap {
                    Some(Snap::Maximize) => {
                        self.clamp_floating(id);
                        self.set_place(id, Place::Maximized);
                    }
                    Some(Snap::Zone(z)) => {
                        self.clamp_floating(id);
                        self.snap(id, z);
                    }
                    None => self.clamp_floating(id),
                }
            }
            Grab::Resize { id, .. } => {
                if let Some(w) = self.window_mut(id) {
                    w.floating = w.rect();
                    if let Some(t) = w.inner.toplevel() {
                        t.with_pending_state(|s| {
                            s.states.unset(
                                smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Resizing,
                            );
                        });
                        t.send_pending_configure();
                    }
                    tracing::info!(id, size = ?w.floating.size, loc = ?w.loc, "resize finished");
                }
            }
            Grab::Spent { .. } => {}
            Grab::Button { id, which, .. } => {
                if let Some(w) = self.window_mut(id) {
                    w.deco.pressed = None;
                }
                let still = matches!(
                    self.hit(pos),
                    Hit::Button { window, button } if window == id && button == which
                );
                if still {
                    match which {
                        Button::Close => self.close_window(id),
                        Button::Minimize => self.set_minimized(id, true),
                        Button::Maximize => {
                            let max = self.window(id).is_some_and(|w| w.place == Place::Maximized);
                            self.set_maximized(id, !max);
                        }
                    }
                }
            }
            Grab::Overview {
                id, moved, grip, ..
            } => {
                if moved {
                    self.overview_drop(id, grip, pos);
                } else {
                    self.overview_set(false);
                    self.activate(id);
                }
            }
            Grab::Seam {
                screen, workspace, ..
            } => self.seam_released(screen, workspace),
        }
        self.schedule_redraw();
    }

    /// An overview window follows the pointer, onto other screens too, and gets
    /// small on its way up to the workspace strip.
    fn overview_drag(
        &mut self,
        id: u64,
        start: Point<f64, Logical>,
        grip: Point<f64, Logical>,
        pos: Point<f64, Logical>,
    ) {
        let si = self.screen_at(pos);
        let Some(screen) = self.screens.get(si) else {
            return;
        };
        let (name, workspace) = (screen.name(), screen.workspaces.active_id());
        let slot = overview::strip_rects(screen).first().copied();
        self.overview_slides.remove(&id);
        if let Some(w) = self.window_mut(id)
            && w.screen != name
        {
            w.screen = name;
            w.workspace = workspace;
        }
        let Some((outer, full)) = self.overview_scale(id) else {
            return;
        };
        let scale = slot.map_or(full, |slot| {
            let small = (f64::from(slot.size.w) * 0.9 / outer.w).min(full);
            let bottom = f64::from(slot.loc.y + slot.size.h);
            let from = start.y.min(bottom + 100.0);
            if from <= bottom {
                return full;
            }
            let t = ((pos.y - bottom) / (from - bottom)).clamp(0.0, 1.0);
            small + (full - small) * t
        });
        self.overview_moved.insert(
            id,
            overview::Moved {
                x: pos.x - grip.x * outer.w * scale,
                y: pos.y - grip.y * outer.h * scale,
                scale: Some(scale),
            },
        );
    }

    /// Size of a window and how much the overview shrinks it.
    fn overview_scale(&self, id: u64) -> Option<(Size<f64, Logical>, f64)> {
        let w = self.window(id)?;
        let screen = self.screens.get(self.screen_index(&w.screen))?;
        let (_, cell) = overview::grid(self, screen)
            .into_iter()
            .find(|(other, _)| *other == id)?;
        Some((w.outer().size.to_f64(), cell.scale))
    }

    /// Let go of an overview window: on a workspace of the strip it goes there,
    /// anywhere else it stays, and the window itself moves to match.
    fn overview_drop(&mut self, id: u64, grip: Point<f64, Logical>, pos: Point<f64, Logical>) {
        let before = self.overview_places();
        let current = self
            .window(id)
            .map(|w| (self.screen_index(&w.screen), w.workspace));
        let target = match self.hit(pos) {
            Hit::OverviewWorkspace { screen, index } => Some((screen, index)),
            _ => None,
        };
        if let Some((screen, index)) = target
            && let Some(s) = self.screens.get(screen)
            && current != s.workspaces.id(index).map(|ws| (screen, ws))
        {
            let name = s.name();
            if let Some(w) = self.window_mut(id) {
                w.screen = name;
            }
            self.overview_moved.remove(&id);
            self.move_to_workspace(id, index);
            self.clamp_floating(id);
            self.arrange(id, false);
        } else {
            self.overview_put(id, grip, pos);
        }
        // Everything that now belongs elsewhere slides there.
        let now = self.now();
        let length = self.config.motion(motion::MAXIMIZE).duration;
        self.overview_slides.clear();
        for (id, to) in self.overview_places() {
            if let Some(from) = before.get(&id)
                && *from != to
            {
                let anim = RectAnim::new(*from, to.to_i32_round(), now, length);
                self.overview_slides.insert(id, anim);
            }
        }
    }

    fn overview_places(&self) -> HashMap<u64, Rectangle<f64, Logical>> {
        self.screens
            .iter()
            .flat_map(|s| overview::placements(self, s))
            .map(|(id, rect, _)| (id, rect))
            .collect()
    }

    fn overview_put(&mut self, id: u64, grip: Point<f64, Logical>, pos: Point<f64, Logical>) {
        let Some((outer, scale)) = self.overview_scale(id) else {
            self.overview_moved.remove(&id);
            return;
        };
        let Some(w) = self.window(id) else { return };
        let work = self.screens[self.screen_index(&w.screen)].work_area();
        let (place, fullscreen, top) = (w.place, w.fullscreen, w.top());
        let size = match place {
            Place::Floating => w.inner.geometry().size,
            _ => w.floating.size,
        };
        let thumb = Size::from((outer.w * scale, outer.h * scale));
        let wanted = (pos.x - grip.x * thumb.w, pos.y - grip.y * thumb.h).into();
        let (at, share) = layout::overview_put(wanted, thumb, work);
        self.overview_moved.insert(
            id,
            overview::Moved {
                x: at.x,
                y: at.y,
                scale: None,
            },
        );
        // Maximized and full screen windows keep filling the screen.
        if fullscreen || matches!(place, Place::Maximized | Place::Joined) {
            self.arrange(id, false);
            return;
        }
        let room = |work: i32, window: i32| f64::from((work - window).max(0));
        let loc = Point::from((
            work.loc.x + (share.x * room(work.size.w, size.w)) as i32,
            work.loc.y + top + (share.y * room(work.size.h, size.h + top)) as i32,
        ));
        if let Some(w) = self.window_mut(id) {
            w.place = Place::Floating;
            w.floating.loc = loc;
            if place == Place::Floating {
                w.loc = loc;
            }
        }
        if place == Place::Floating {
            self.clamp_floating(id);
        } else {
            self.arrange(id, false);
        }
        tracing::info!(id, x = loc.x, y = loc.y, "placed in the overview");
    }

    /// Never let a title bar end up out of reach.
    pub fn clamp_floating(&mut self, id: u64) {
        let Some(w) = self.window(id) else { return };
        let Some(s) = self.screens.get(self.screen_index(&w.screen)) else {
            return;
        };
        let work = s.work_area();
        let top = w.top();
        let size = w.inner.geometry().size;
        let x = w
            .loc
            .x
            .min(work.loc.x + work.size.w - 80)
            .max(work.loc.x - (size.w - 80).max(0));
        let y = w.loc.y.clamp(
            work.loc.y + top,
            (work.loc.y + work.size.h - 8).max(work.loc.y + top),
        );
        if let Some(w) = self.window_mut(id) {
            w.loc = (x, y).into();
            w.floating.loc = w.loc;
        }
        self.configure_x11(id);
    }

    pub fn button(&mut self, button: u32, state: ButtonState, time: u32) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let pos = pointer.current_location();
        self.win_tap.cancel();
        self.ctrl_twice.cancel();
        self.end_spotlight();
        // Asked for when let go: the shell sends keys to whichever of its
        // surfaces last saw a button.
        if button == BTN_RIGHT && state == ButtonState::Released && self.desktop_press {
            self.desktop_press = false;
            self.desktop_menu(pos);
            return;
        }
        if let Some(grab) = self.grab {
            if state == ButtonState::Released && grab.button() == button {
                self.grab = None;
                self.finish_grab(grab, pos);
                // It may have been carried away from an empty workspace.
                self.prune_workspaces_later();
                self.pointer_moved(pos, time);
            }
            return;
        }
        if state == ButtonState::Pressed
            && !pointer.is_grabbed()
            && self.press(button, pos, serial, time)
        {
            self.schedule_redraw();
            return;
        }
        pointer.button(
            self,
            &ButtonEvent {
                button,
                state,
                serial,
                time,
            },
        );
        pointer.frame(self);
    }

    /// Returns true if the press was ours and no client should see it.
    fn press(&mut self, button: u32, pos: Point<f64, Logical>, serial: Serial, time: u32) -> bool {
        let logo = self
            .seat
            .get_keyboard()
            .is_some_and(|k| k.modifier_state().logo);
        match self.hit(pos) {
            Hit::Titlebar { window } => {
                self.focus(Some(window));
                if button != BTN_LEFT {
                    return true;
                }
                let now = self.now();
                let double = self.last_click.is_some_and(|(at, p, id)| {
                    id == window
                        && now - at < DOUBLE_CLICK
                        && (p.x - pos.x).hypot(p.y - pos.y) < 6.0
                });
                if double {
                    self.last_click = None;
                    let max = self
                        .window(window)
                        .is_some_and(|w| w.place == Place::Maximized);
                    self.set_maximized(window, !max);
                } else {
                    self.last_click = Some((now, pos, window));
                    self.start_move(window, pos, button);
                }
                true
            }
            Hit::Button {
                window,
                button: which,
            } => {
                self.focus(Some(window));
                if button == BTN_LEFT {
                    if let Some(w) = self.window_mut(window) {
                        w.deco.pressed = Some(which);
                    }
                    self.grab = Some(Grab::Button {
                        id: window,
                        which,
                        button,
                    });
                }
                true
            }
            Hit::Edge { window, edges } => {
                self.focus(Some(window));
                if button == BTN_LEFT {
                    self.start_resize(window, edges, pos, button);
                }
                true
            }
            Hit::Seam {
                screen,
                workspace,
                seam,
            } => {
                let now = self.now();
                let again = self.seam_pressed.replace(now);
                let joined = self
                    .screens
                    .get(screen)
                    .is_some_and(|s| s.joins.contains_key(&workspace));
                // A double click puts the middle back.
                if button == BTN_LEFT
                    && joined
                    && again.is_some_and(|t| now.saturating_sub(t) < DOUBLE_CLICK)
                {
                    self.seam_pressed = None;
                    if let Some(s) = self.screens.get_mut(screen) {
                        s.splits.insert(workspace, Split::default());
                    }
                    self.rejoin();
                    self.remember_split(screen, workspace);
                } else if button == BTN_LEFT {
                    self.grab = Some(Grab::Seam {
                        screen,
                        workspace,
                        seam,
                        button,
                    });
                }
                true
            }
            Hit::OverviewWindow { window } => {
                self.overview_selected = Some(window);
                let si = self.screen_at(pos);
                let grip = overview::placements(self, &self.screens[si])
                    .into_iter()
                    .find(|(id, ..)| *id == window)
                    .map_or(Point::default(), |(_, r, _)| {
                        Point::from((
                            (pos.x - r.loc.x) / r.size.w.max(1.0),
                            (pos.y - r.loc.y) / r.size.h.max(1.0),
                        ))
                    });
                self.grab = Some(Grab::Overview {
                    id: window,
                    start: pos,
                    grip,
                    button,
                    moved: false,
                });
                true
            }
            Hit::Switcher { index, panel } => {
                if button == BTN_LEFT && (index.is_some() || !panel) {
                    self.switcher_click(index);
                }
                self.grab = Some(Grab::Spent { button });
                true
            }
            Hit::OverviewWorkspace { screen, index } => {
                if self
                    .screens
                    .get(screen)
                    .is_some_and(|s| index >= s.workspaces.len())
                {
                    self.workspace_new();
                } else {
                    self.switch_workspace(screen, index);
                }
                true
            }
            Hit::Surface {
                window: Some(id), ..
            } => {
                self.focus(Some(id));
                if logo && button == BTN_LEFT {
                    self.start_move(id, pos, button);
                    self.pointer_moved(pos, time);
                    return true;
                }
                if logo && button == BTN_RIGHT {
                    let edges = self.window(id).map(|w| {
                        let c = w.outer().to_f64();
                        let left = pos.x < c.loc.x + c.size.w / 2.0;
                        let top = pos.y < c.loc.y + c.size.h / 2.0;
                        Edges {
                            left,
                            right: !left,
                            top,
                            bottom: !top,
                        }
                    });
                    if let Some(edges) = edges {
                        self.start_resize(id, edges, pos, button);
                    }
                    return true;
                }
                false
            }
            Hit::Surface {
                surface,
                focusable: true,
                ..
            } => {
                if !self.locked {
                    self.set_keyboard_focus(Some(Focus::Wayland(surface)));
                } else if let Some(keyboard) = self.seat.get_keyboard() {
                    keyboard.set_focus(self, Some(Focus::Wayland(surface)), serial);
                }
                false
            }
            Hit::Nothing if self.overview_open() => {
                self.overview_set(false);
                true
            }
            Hit::Nothing if button == BTN_RIGHT && self.empty_desktop(pos) => {
                self.desktop_press = true;
                true
            }
            _ => false,
        }
    }

    /// Nothing but the wallpaper is at `pos`.
    fn empty_desktop(&self, pos: Point<f64, Logical>) -> bool {
        !self.guarded()
            && !self.greeter
            && !self
                .windows
                .iter()
                .any(|w| self.visible(w) && w.outer().to_f64().contains(pos))
    }

    /// Ask the shell for the desktop's menu at `pos`.
    pub fn desktop_menu(&mut self, pos: Point<f64, Logical>) {
        if self.guarded() || self.greeter {
            return;
        }
        let output = self.screens.get(self.screen_at(pos)).map(|s| s.name());
        let name = format!("desktop-menu {:.0} {:.0}", pos.x, pos.y);
        tracing::info!(name, "action");
        self.ipc.action_on(&name, output);
    }

    pub fn start_move(&mut self, id: u64, pos: Point<f64, Logical>, button: u32) {
        let Some(w) = self.window(id) else { return };
        if w.fullscreen {
            return;
        }
        self.grab = Some(Grab::Move {
            id,
            start: pos,
            grip: w.loc.to_f64() - pos,
            button,
            moved: false,
        });
    }

    pub fn start_resize(&mut self, id: u64, edges: Edges, pos: Point<f64, Logical>, button: u32) {
        let Some(w) = self.window_mut(id) else { return };
        if w.fullscreen || matches!(w.place, Place::Maximized | Place::Joined) {
            return;
        }
        // A snapped window becomes a floating one of the size it has now.
        let rect = w.rect();
        w.place = Place::Floating;
        w.floating = rect;
        w.geometry_anim = None;
        self.grab = Some(Grab::Resize {
            id,
            edges,
            start: pos,
            size: rect.size,
            anchor: (rect.loc.x + rect.size.w, rect.loc.y + rect.size.h).into(),
            button,
        });
    }

    /// After a commit during a left or top resize, keep the far edge still.
    pub fn resize_commit(&mut self, id: u64) {
        let Some(Grab::Resize {
            id: held,
            edges,
            anchor,
            ..
        }) = self.grab
        else {
            return;
        };
        if held != id {
            return;
        }
        if let Some(w) = self.window_mut(id) {
            let size = w.inner.geometry().size;
            if edges.left {
                w.loc.x = anchor.x - size.w;
            }
            if edges.top {
                w.loc.y = anchor.y - size.h;
            }
        }
    }

    /// A client with its own frame asks to be moved or resized.
    pub fn client_grab(&mut self, surface: &WlSurface, serial: Serial, edges: Option<ResizeEdge>) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if !pointer.has_grab(serial) {
            return;
        }
        let Some(i) = self.index_of_surface(surface) else {
            return;
        };
        let (id, pos) = (self.windows[i].id, pointer.current_location());
        pointer.unset_grab(self, serial, 0);
        match edges {
            None => self.start_move(id, pos, BTN_LEFT),
            Some(e) => {
                use ResizeEdge as E;
                let edges = Edges {
                    left: matches!(e, E::Left | E::TopLeft | E::BottomLeft),
                    right: matches!(e, E::Right | E::TopRight | E::BottomRight),
                    top: matches!(e, E::Top | E::TopLeft | E::TopRight),
                    bottom: matches!(e, E::Bottom | E::BottomLeft | E::BottomRight),
                };
                self.start_resize(id, edges, pos, BTN_LEFT);
            }
        }
        self.pointer_moved(pos, 0);
    }

    /// Fire a corner's action after the pointer rests in it.
    fn hot_corner(&mut self, pos: Point<f64, Logical>) {
        let corner = self.corner_of(pos);
        if corner == self.corner_at {
            return;
        }
        self.corner_at = corner;
        if let Some(token) = self.corner_timer.take() {
            self.handle.remove(token);
        }
        let Some(c) = corner else { return };
        let Some(action) = self.config.hot_corners.actions[c].clone() else {
            return;
        };
        let timer = Timer::from_duration(self.config.hot_corners.dwell);
        self.corner_timer = self
            .handle
            .insert_source(timer, move |_, _, state| {
                state.corner_timer = None;
                let pos = state.pointer_location();
                let busy = state.grab.is_some()
                    || state.guarded()
                    || state.has_fullscreen(state.screen_at(pos))
                    || state.seat.get_pointer().is_some_and(|p| p.is_grabbed());
                if !busy && state.corner_of(pos) == Some(c) {
                    tracing::info!(corner = c, "hot corner");
                    state.run_action(&action);
                }
                TimeoutAction::Drop
            })
            .ok();
    }

    fn corner_of(&self, pos: Point<f64, Logical>) -> Option<usize> {
        let r: Rect = self.screens.get(self.screen_at(pos))?.rect();
        let r = r.to_f64();
        let left = pos.x < r.loc.x + 2.0;
        let right = pos.x >= r.loc.x + r.size.w - 2.0;
        let top = pos.y < r.loc.y + 2.0;
        let bottom = pos.y >= r.loc.y + r.size.h - 2.0;
        match (top, bottom, left, right) {
            (true, _, true, _) => Some(0),
            (true, _, _, true) => Some(1),
            (_, true, true, _) => Some(2),
            (_, true, _, true) => Some(3),
            _ => None,
        }
    }
}

impl Nexus {
    /// Take the pointer back from a client that asked us to drag for it.
    pub fn release_client_grab(&mut self) {
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), 0);
        }
    }
}
