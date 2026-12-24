//! The growing wait after wrong passwords. There is never a permanent lockout:
//! others could use it to shut the owner out.

use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub struct Wait {
    failures: u32,
    until: Option<Instant>,
}

/// Wait after the `failures`th wrong try in a row.
pub fn after(failures: u32) -> Duration {
    Duration::from_secs(match failures {
        0..=2 => 0,
        3 => 1,
        4 => 2,
        5 => 5,
        6 => 10,
        _ => 30,
    })
}

impl Wait {
    pub fn wrong(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        let wait = after(self.failures);
        self.until = (!wait.is_zero()).then(|| now + wait);
    }

    /// Wrong tries in a row.
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Carry on after a restart: the whole wait for `failures` again.
    pub fn restore(&mut self, failures: u32, now: Instant) {
        self.failures = failures;
        let wait = after(failures);
        self.until = (!wait.is_zero()).then(|| now + wait);
    }

    pub fn right(&mut self) {
        *self = Self::default();
    }

    /// Seconds still to wait, counted up; 0 when a try is allowed.
    pub fn left(&self, now: Instant) -> u64 {
        self.until.map_or(0, |u| {
            u.saturating_duration_since(now).as_millis().div_ceil(1000) as u64
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_grows_to_30_s_and_a_right_password_ends_it() {
        let waits: Vec<u64> = (1..=8).map(|n| after(n).as_secs()).collect();
        assert_eq!(waits, [0, 0, 1, 2, 5, 10, 30, 30]);
        let now = Instant::now();
        let mut w = Wait::default();
        for _ in 0..40 {
            w.wrong(now);
        }
        assert_eq!(w.left(now), 30);
        assert_eq!(w.left(now + Duration::from_millis(29_100)), 1);
        assert_eq!(w.left(now + Duration::from_secs(30)), 0);
        let mut again = Wait::default();
        again.restore(w.failures(), now);
        assert_eq!(again.left(now), 30);
        w.right();
        assert_eq!(w.left(now), 0);
    }
}
