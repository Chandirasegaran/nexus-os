//! Playing one row of the motion table on a real clock.

use nexus_motion::{EASE, Policy, Spec};
use std::time::Instant;

/// The policy a user's settings ask for. `NEXUS_MOTION` wins, as in the
/// window manager.
pub fn policy(reduce: bool) -> Policy {
    std::env::var("NEXUS_MOTION")
        .ok()
        .and_then(|v| Policy::parse(&v))
        .unwrap_or(if reduce {
            Policy::FadesOnly
        } else {
            Policy::Full
        })
}

#[derive(Debug, Clone, Copy)]
pub struct Appear {
    from: Instant,
    spec: Spec,
}

impl Appear {
    pub fn new(spec: Spec, policy: Policy) -> Self {
        Self {
            from: Instant::now(),
            spec: policy.apply(spec),
        }
    }

    /// 0 at the start, 1 once there.
    pub fn progress(&self) -> f32 {
        if self.spec.duration.is_zero() {
            return 1.0;
        }
        let t = self.from.elapsed().as_secs_f64() / self.spec.duration.as_secs_f64();
        if t >= 1.0 { 1.0 } else { EASE.solve(t) as f32 }
    }

    pub fn done(&self) -> bool {
        self.from.elapsed() >= self.spec.duration
    }

    /// How far below its place the thing still is.
    pub fn rise(&self) -> f32 {
        self.spec.rise as f32 * (1.0 - self.progress())
    }

    pub fn alpha(&self) -> f32 {
        if self.spec.fade { self.progress() } else { 1.0 }
    }
}
