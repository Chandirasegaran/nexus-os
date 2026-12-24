//! The motion table from `docs/PLAN.md`, one constant per row.

use std::time::Duration;

/// How one kind of moment moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spec {
    pub duration: Duration,
    /// Size at the hidden end of the motion; 1.0 means no scaling.
    pub scale: f64,
    /// Distance travelled upwards while appearing, in logical pixels.
    pub rise: f64,
    /// Whether the motion also fades.
    pub fade: bool,
}

const fn spec(ms: u64, scale: f64, rise: f64, fade: bool) -> Spec {
    Spec {
        duration: Duration::from_millis(ms),
        scale,
        rise,
        fade,
    }
}

pub mod motion {
    use super::{spec, Spec};

    /// Hover, press, switches.
    pub const HOVER: Spec = spec(120, 1.0, 0.0, true);
    /// Start, menus, quick settings.
    pub const MENU: Spec = spec(160, 1.0, 8.0, true);
    /// The search panel growing out of the task bar; it draws itself.
    pub const PANEL: Spec = spec(170, 1.0, 0.0, false);
    pub const SEARCH: Spec = spec(160, 0.98, 0.0, true);
    pub const WINDOW_OPEN: Spec = spec(200, 0.96, 0.0, true);
    pub const WINDOW_CLOSE: Spec = spec(140, 0.96, 0.0, true);
    /// Window travels to its task bar icon.
    pub const MINIMIZE: Spec = spec(240, 1.0, 0.0, true);
    /// Maximize and snap: edges move.
    pub const MAXIMIZE: Spec = spec(240, 1.0, 0.0, false);
    /// Follows the fingers, then settles with a spring of at most this long.
    pub const WORKSPACE: Spec = spec(300, 1.0, 0.0, false);
    /// Lock and unlock.
    pub const LOCK: Spec = spec(300, 1.0, 0.0, true);
}
