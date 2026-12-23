//! Our per-window wrapper: where a window is and how it is moving.

use nexus_motion::{Spec, Tween};
use smithay::{
    backend::renderer::{
        element::{Id, solid::SolidColorBuffer},
        gles::GlesTexture,
    },
    desktop,
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode, shell::server::xdg_toplevel,
        },
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, Size, Transform},
};
use std::time::Duration;

/// Height of the title bar we draw above a window.
pub const TITLEBAR: i32 = 32;
/// Width of the close button at the right end of the title bar.
pub const CLOSE_W: i32 = 44;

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

/// The frame drawn above windows that leave their decoration to us.
#[derive(Default)]
pub struct Frame {
    pub bar: SolidColorBuffer,
    pub close: SolidColorBuffer,
}

pub struct Window {
    pub id: u64,
    pub inner: desktop::Window,
    /// Top left of the window contents (not counting the title bar).
    pub loc: Point<i32, Logical>,
    pub mapped: bool,
    /// Set while maximized: where to return to.
    pub restore: Option<Point<i32, Logical>>,
    pub maximize_wanted: bool,
    pub anim: Option<Anim>,
    pub frame: Frame,
    /// Last drawn contents, kept to animate the close after the client is gone.
    pub snapshot: Vec<SnapshotPart>,
}

/// One surface of a window as it was last drawn.
pub struct SnapshotPart {
    pub id: Id,
    pub texture: GlesTexture,
    /// Relative to the window's `loc`.
    pub offset: Point<i32, Logical>,
    pub src: Rectangle<f64, Logical>,
    pub size: Size<i32, Logical>,
    pub buffer_scale: i32,
    pub transform: Transform,
}

/// A window on its way out. Dropped, textures and all, when the anim ends.
pub struct Closing {
    pub id: u64,
    pub rect: Rectangle<i32, Logical>,
    pub decorated: bool,
    pub frame: Frame,
    pub parts: Vec<SnapshotPart>,
    pub anim: Anim,
}

impl Window {
    pub fn surface(&self) -> Option<&WlSurface> {
        self.inner.toplevel().map(|t| t.wl_surface())
    }

    /// Whether we draw the title bar (the client agreed not to).
    pub fn decorated(&self) -> bool {
        self.inner.toplevel().is_some_and(|t| {
            let state = t.current_state();
            state.decoration_mode == Some(Mode::ServerSide)
                && !state.states.contains(xdg_toplevel::State::Fullscreen)
        })
    }

    /// Contents rectangle.
    pub fn rect(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(self.loc, self.inner.geometry().size)
    }

    /// Contents plus title bar.
    pub fn outer(&self) -> Rectangle<i32, Logical> {
        outer(self.rect(), self.decorated())
    }

    /// Where the root surface's (0,0) is on screen.
    pub fn surface_origin(&self) -> Point<i32, Logical> {
        self.loc - self.inner.geometry().loc
    }
}

pub fn outer(mut rect: Rectangle<i32, Logical>, decorated: bool) -> Rectangle<i32, Logical> {
    if decorated {
        rect.loc.y -= TITLEBAR;
        rect.size.h += TITLEBAR;
    }
    rect
}
