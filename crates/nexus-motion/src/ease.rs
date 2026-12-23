//! Fixed-length easing, for motion that nobody can grab halfway.

use std::time::Duration;

/// A CSS-style `cubic-bezier(x1, y1, x2, y2)` curve from (0,0) to (1,1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CubicBezier {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

/// The curve used all over the desktop: quick start, soft landing.
pub const EASE: CubicBezier = CubicBezier {
    x1: 0.2,
    y1: 0.8,
    x2: 0.2,
    y2: 1.0,
};

fn bezier(a: f64, b: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
}

impl CubicBezier {
    /// Progress (y) at time fraction `x`.
    pub fn solve(self, x: f64) -> f64 {
        if x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        // x(t) rises monotonically for x1, x2 in 0..=1, so bisection is safe.
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if bezier(self.x1, self.x2, mid) < x {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        bezier(self.y1, self.y2, 0.5 * (lo + hi))
    }
}

/// Moves a value from `from` to `to` over a fixed time.
#[derive(Debug, Clone, Copy)]
pub struct Tween {
    from: f64,
    to: f64,
    start: Duration,
    duration: Duration,
    curve: CubicBezier,
}

impl Tween {
    pub fn new(from: f64, to: f64, start: Duration, duration: Duration) -> Self {
        Self {
            from,
            to,
            start,
            duration,
            curve: EASE,
        }
    }

    pub fn value(&self, now: Duration) -> f64 {
        if self.is_done(now) {
            return self.to;
        }
        let x = now.saturating_sub(self.start).as_secs_f64() / self.duration.as_secs_f64();
        self.from + (self.to - self.from) * self.curve.solve(x)
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    pub fn is_done(&self, now: Duration) -> bool {
        now.saturating_sub(self.start) >= self.duration
    }
}
