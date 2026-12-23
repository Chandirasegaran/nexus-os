//! A damped spring solved in closed form.

use std::time::Duration;

/// Remaining distance, as a fraction of the initial swing, at which a spring
/// counts as settled.
const REST: f64 = 0.001;

/// A spring pulling a value towards a target.
///
/// Retargeting keeps the current position and velocity, so motion that is
/// reversed halfway carries on from where it is.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    target: f64,
    start: Duration,
    /// Displacement from the target at `start`.
    x0: f64,
    v0: f64,
    omega: f64,
    /// Damping ratio: 1 is critical (no overshoot), below 1 bounces.
    zeta: f64,
    settle: Duration,
}

impl Spring {
    /// A critically damped spring that settles from rest in about `length`.
    pub fn new(from: f64, to: f64, start: Duration, length: Duration) -> Self {
        Self::with_damping(from, to, start, length, 1.0)
    }

    /// `zeta` is clamped to 0.1..=1.
    pub fn with_damping(from: f64, to: f64, start: Duration, length: Duration, zeta: f64) -> Self {
        let zeta = zeta.clamp(0.1, 1.0);
        // (1 + wt)e^(-wt) reaches REST at wt = 9.23; slower envelopes for zeta < 1.
        let secs = length.as_secs_f64();
        let omega = if secs > 0.0 {
            9.23 / (zeta * secs)
        } else {
            0.0
        };
        let mut s = Self {
            target: to,
            start,
            x0: from - to,
            v0: 0.0,
            omega,
            zeta,
            settle: Duration::ZERO,
        };
        s.settle = s.settle_time();
        s
    }

    /// From its natural frequency (radians a second) and damping ratio.
    pub fn tuned(from: f64, to: f64, start: Duration, omega: f64, zeta: f64) -> Self {
        let length = Duration::from_secs_f64(9.23 / (zeta.clamp(0.1, 1.0) * omega.max(0.1)));
        Self::with_damping(from, to, start, length, zeta)
    }

    /// Push it, `velocity` in units per second.
    pub fn kick(&mut self, velocity: f64, now: Duration) {
        let (position, v) = (self.value(now), self.velocity(now));
        self.start = now;
        self.x0 = position - self.target;
        self.v0 = v + velocity;
        self.settle = self.settle_time();
    }

    /// Displacement and velocity `t` seconds after `start`.
    fn solve(&self, t: f64) -> (f64, f64) {
        let (w, z, x0, v0) = (self.omega, self.zeta, self.x0, self.v0);
        if z >= 1.0 {
            let c = v0 + w * x0;
            let e = (-w * t).exp();
            ((x0 + c * t) * e, (c - w * (x0 + c * t)) * e)
        } else {
            let wd = w * (1.0 - z * z).sqrt();
            let b = (v0 + z * w * x0) / wd;
            let e = (-z * w * t).exp();
            let (sin, cos) = (wd * t).sin_cos();
            let x = e * (x0 * cos + b * sin);
            let v = e * (cos * (b * wd - z * w * x0) - sin * (x0 * wd + z * w * b));
            (x, v)
        }
    }

    fn settle_time(&self) -> Duration {
        if self.omega <= 0.0 {
            return Duration::ZERO;
        }
        let w = self.omega;
        let scale = self.x0.abs().max(self.v0.abs() / w);
        if scale == 0.0 {
            return Duration::ZERO;
        }
        // Upper bound on the distance left, falling once past its peak.
        let bound = |t: f64| {
            if self.zeta >= 1.0 {
                (self.x0.abs() + (self.v0 + w * self.x0).abs() * t) * (-w * t).exp()
            } else {
                let wd = w * (1.0 - self.zeta * self.zeta).sqrt();
                let b = (self.v0 + self.zeta * w * self.x0) / wd;
                self.x0.hypot(b) * (-self.zeta * w * t).exp()
            }
        };
        let limit = REST * scale;
        let mut hi = 1.0 / (self.zeta * w);
        while bound(hi) > limit {
            hi *= 2.0;
        }
        let mut lo = 0.0;
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            // The critically damped bound rises before t = 1/w.
            if bound(mid) > limit || mid < 1.0 / w {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Duration::from_secs_f64(hi)
    }

    fn elapsed(&self, now: Duration) -> Duration {
        now.saturating_sub(self.start)
    }

    pub fn value(&self, now: Duration) -> f64 {
        if self.is_done(now) {
            self.target
        } else {
            self.target + self.solve(self.elapsed(now).as_secs_f64()).0
        }
    }

    /// Units per second.
    pub fn velocity(&self, now: Duration) -> f64 {
        if self.is_done(now) {
            0.0
        } else {
            self.solve(self.elapsed(now).as_secs_f64()).1
        }
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    pub fn retarget(&mut self, target: f64, now: Duration) {
        let (position, velocity) = (self.value(now), self.velocity(now));
        self.target = target;
        self.start = now;
        self.x0 = position - target;
        self.v0 = velocity;
        self.settle = self.settle_time();
    }

    pub fn is_done(&self, now: Duration) -> bool {
        self.elapsed(now) >= self.settle
    }
}
