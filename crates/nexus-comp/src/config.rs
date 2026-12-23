//! Settings read at start. Phase 0 takes them from the environment.

use nexus_motion::{Policy, Spec};

#[derive(Debug, Clone)]
pub struct Config {
    /// `NEXUS_MOTION` = full | fades | off.
    pub motion: Policy,
    /// `NEXUS_DEBUG_FRAMES=1` logs rendered frames once a second.
    pub debug_frames: bool,
    /// `NEXUS_MOTION_SLOW=10` makes window motion ten times longer, to look at it.
    pub slow: u32,
}

impl Config {
    /// The motion for one row of the table, as this session wants it.
    pub fn motion(&self, spec: Spec) -> Spec {
        let mut spec = self.motion.apply(spec);
        spec.duration *= self.slow;
        spec
    }

    pub fn from_env() -> Self {
        Self {
            motion: std::env::var("NEXUS_MOTION")
                .ok()
                .and_then(|v| Policy::parse(&v))
                .unwrap_or_default(),
            debug_frames: std::env::var("NEXUS_DEBUG_FRAMES").is_ok_and(|v| v == "1"),
            slow: std::env::var("NEXUS_MOTION_SLOW")
                .ok()
                .and_then(|v| v.parse().ok())
                .map_or(1, |v: u32| v.clamp(1, 100)),
        }
    }
}
