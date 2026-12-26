//! Our per-window wrapper: where a window is and how it is moving.

use crate::{
    layout::{Rect, Zone},
    render::{decor::Deco, snapshot::SnapshotPart},
    workspaces::Driven,
};
use nexus_motion::{Spec, Spring, Tween};
use smithay::{
    desktop,
    reexports::{
        wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, Size},
    wayland::{
        compositor::with_states,
        foreign_toplevel_list::ForeignToplevelHandle,
        seat::WaylandFocus,
        shell::xdg::{SurfaceCachedState, XdgToplevelSurfaceData},
    },
};
use std::time::Duration;

/// Height of the title bar we draw above a window.
pub const TITLEBAR: i32 = 40;
/// Corner radius of floating and snapped windows.
pub const RADIUS: f64 = 12.0;

/// Open (0 -> 1) or close (1 -> 0) progress, mapped to scale and opacity.
#[derive(Debug, Clone, Copy)]
pub struct Anim {
    progress: Tween,
    scale_from: f64,
    fade: bool,
}

impl Anim {
    /// `m` is `motion::WINDOW_OPEN` with the session's policy applied.
    pub fn open(m: Spec, now: Duration) -> Self {
        Self {
            progress: Tween::new(0.0, 1.0, now, m.duration),
            scale_from: m.scale,
            fade: m.fade,
        }
    }

    /// Closes from wherever `from` has got to, so closing mid-open is smooth.
    pub fn close(m: Spec, now: Duration, from: Option<&Anim>) -> Self {
        let at = from.map_or(1.0, |a| a.progress.value(now));
        Self {
            progress: Tween::new(at, 0.0, now, m.duration),
            scale_from: m.scale,
            fade: m.fade,
        }
    }

    pub fn scale(&self, now: Duration) -> f64 {
        self.scale_from + (1.0 - self.scale_from) * self.progress.value(now)
    }

    pub fn alpha(&self, now: Duration) -> f32 {
        if self.fade {
            self.progress.value(now) as f32
        } else {
            1.0
        }
    }

    pub fn is_done(&self, now: Duration) -> bool {
        self.progress.is_done(now)
    }
}

/// A rectangle whose edges spring to their targets; retargetable midway.
#[derive(Debug, Clone, Copy)]
pub struct RectAnim {
    edges: [Spring; 4],
}

impl RectAnim {
    pub fn new(from: Rectangle<f64, Logical>, to: Rect, now: Duration, length: Duration) -> Self {
        let to = to.to_f64();
        let s = |a, b| Spring::new(a, b, now, length);
        Self {
            edges: [
                s(from.loc.x, to.loc.x),
                s(from.loc.y, to.loc.y),
                s(from.size.w, to.size.w),
                s(from.size.h, to.size.h),
            ],
        }
    }

    pub fn retarget(&mut self, to: Rect, now: Duration) {
        let to = to.to_f64();
        for (e, t) in self
            .edges
            .iter_mut()
            .zip([to.loc.x, to.loc.y, to.size.w, to.size.h])
        {
            e.retarget(t, now);
        }
    }

    pub fn value(&self, now: Duration) -> Rectangle<f64, Logical> {
        let [x, y, w, h] = self.edges.map(|e| e.value(now));
        Rectangle::new((x, y).into(), (w.max(1.0), h.max(1.0)).into())
    }

    pub fn is_done(&self, now: Duration) -> bool {
        self.edges.iter().all(|e| e.is_done(now))
    }
}

/// Where a window has been put.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    #[default]
    Floating,
    Snapped(Zone),
    Maximized,
    /// Sharing the space with the other windows of a joined workspace.
    Joined,
}

pub struct Window {
    pub id: u64,
    pub inner: desktop::Window,
    /// Name of its output, and the id of its workspace there.
    pub screen: String,
    pub workspace: u64,
    /// Top left of the window contents (not counting the title bar).
    pub loc: Point<i32, Logical>,
    pub mapped: bool,
    pub place: Place,
    /// Its place among joined windows, title bar and all.
    pub slot: Rect,
    /// Where it was before joining took it.
    pub before: Option<Place>,
    /// Shown here, its picture stretched, while a gap is dragged.
    pub held: Option<Rect>,
    pub fullscreen: bool,
    pub minimized: bool,
    pub above: bool,
    /// Contents rectangle to return to when floating again.
    pub floating: Rect,
    pub maximize_wanted: bool,
    pub fullscreen_wanted: bool,
    pub anim: Option<Anim>,
    pub geometry_anim: Option<RectAnim>,
    /// 0 shown, 1 gone into the task bar.
    pub hidden: Driven,
    pub deco: Deco,
    /// Last drawn contents, kept to animate the close after the client is gone.
    pub snapshot: Vec<SnapshotPart>,
    pub title: String,
    pub app_id: String,
    /// The menu entry of a program that Apps installed, told by its process:
    /// it stands for whatever its windows call themselves.
    pub installed: Option<String>,
    pub foreign: Option<ForeignToplevelHandle>,
}

impl Window {
    pub fn new(id: u64, inner: desktop::Window) -> Self {
        Self {
            id,
            inner,
            screen: String::new(),
            workspace: 1,
            loc: (0, 0).into(),
            mapped: false,
            place: Place::Floating,
            slot: Rect::default(),
            before: None,
            held: None,
            fullscreen: false,
            minimized: false,
            above: false,
            floating: Rectangle::default(),
            maximize_wanted: false,
            fullscreen_wanted: false,
            anim: None,
            geometry_anim: None,
            hidden: Driven::new(0.0),
            deco: Deco::default(),
            snapshot: Vec::new(),
            title: String::new(),
            app_id: String::new(),
            installed: None,
            foreign: None,
        }
    }

    pub fn surface(&self) -> Option<WlSurface> {
        self.inner.wl_surface().map(|s| s.into_owned())
    }

    /// The process behind the window, 0 when it cannot be told.
    pub fn pid(&self, dh: &smithay::reexports::wayland_server::DisplayHandle) -> i32 {
        use smithay::reexports::wayland_server::Resource;
        if let Some(x) = self.inner.x11_surface() {
            return x.pid().and_then(|p| i32::try_from(p).ok()).unwrap_or(0);
        }
        self.surface()
            .and_then(|s| s.client())
            .and_then(|c| c.get_credentials(dh).ok())
            .map_or(0, |c| c.pid)
    }

    pub fn is_x11(&self) -> bool {
        self.inner.x11_surface().is_some()
    }

    /// Whether we draw the title bar.
    pub fn decorated(&self) -> bool {
        if self.fullscreen {
            return false;
        }
        if let Some(t) = self.inner.toplevel() {
            t.current_state().decoration_mode == Some(Mode::ServerSide)
        } else {
            self.inner.x11_surface().is_some_and(|x| !x.is_decorated())
        }
    }

    pub fn top(&self) -> i32 {
        if self.decorated() { TITLEBAR } else { 0 }
    }

    /// Contents rectangle.
    pub fn rect(&self) -> Rect {
        Rectangle::new(self.loc, self.inner.geometry().size)
    }

    /// Contents plus title bar.
    pub fn outer(&self) -> Rect {
        outer(self.rect(), self.decorated())
    }

    /// The rectangle to draw: `outer`, or wherever its motion has got to.
    pub fn presented(&self, now: Duration) -> Rectangle<f64, Logical> {
        if let Some(held) = self.held {
            return held.to_f64();
        }
        match &self.geometry_anim {
            Some(a) if !a.is_done(now) => a.value(now),
            _ => self.outer().to_f64(),
        }
    }

    /// Where the root surface's (0,0) is on screen.
    pub fn surface_origin(&self) -> Point<i32, Logical> {
        self.loc - self.inner.geometry().loc
    }

    /// Smallest and largest content sizes the client accepts (0 = no limit).
    pub fn limits(&self) -> (Size<i32, Logical>, Size<i32, Logical>) {
        if let Some(x) = self.inner.x11_surface() {
            return (
                x.min_size().unwrap_or_default(),
                x.max_size().unwrap_or_default(),
            );
        }
        let Some(surface) = self.surface() else {
            return Default::default();
        };
        with_states(&surface, |states| {
            let mut cached = states.cached_state.get::<SurfaceCachedState>();
            let c = cached.current();
            (c.min_size, c.max_size)
        })
    }

    /// Read the title and app id from the client. True if either changed.
    pub fn refresh_names(&mut self) -> bool {
        let (title, app_id) = if let Some(x) = self.inner.x11_surface() {
            (x.title(), x.class())
        } else {
            let Some(surface) = self.surface() else {
                return false;
            };
            with_states(&surface, |states| {
                states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .and_then(|d| d.lock().ok())
                    .map(|d| {
                        (
                            d.title.clone().unwrap_or_default(),
                            d.app_id.clone().unwrap_or_default(),
                        )
                    })
                    .unwrap_or_default()
            })
        };
        let clip = |s: String| -> String { s.chars().take(256).collect() };
        let app_id = self.installed.clone().unwrap_or(app_id);
        let (title, app_id) = (clip(title), clip(app_id));
        let changed = title != self.title || app_id != self.app_id;
        self.title = title;
        self.app_id = app_id;
        changed
    }
}

/// A window on its way out. Dropped, textures and all, when the anim ends.
pub struct Closing {
    pub id: u64,
    pub screen: String,
    pub rect: Rect,
    pub decorated: bool,
    pub deco: Deco,
    pub parts: Vec<SnapshotPart>,
    pub anim: Anim,
}

pub fn outer(mut rect: Rect, decorated: bool) -> Rect {
    if decorated {
        rect.loc.y -= TITLEBAR;
        rect.size.h += TITLEBAR;
    }
    rect
}
