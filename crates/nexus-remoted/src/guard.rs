//! Wrong passwords: a growing delay, and after five in a row 15 minutes in
//! which nobody is let in. A sign-in that was broken off is no wrong password
//! (a client looking at the certificate does that), but somebody hanging up at
//! the right moment could hide a guess in one, so twenty of those lock too. Kept in the runtime folder, so that starting this
//! program again does not forget them.

use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const TRIES: u32 = 5;
pub const HANG_UPS: u32 = 20;
pub const LOCKOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// Wrong, so far this many in a row.
    Wrong(u32),
    /// That was one too many.
    Locked,
}

#[derive(Default)]
pub struct Guard {
    fails: u32,
    /// Sign-ins broken off before an answer.
    broken: u32,
    /// Nobody is let in before this, in seconds since 1970.
    until: u64,
    file: Option<PathBuf>,
}

fn seconds(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Guard {
    pub fn load(file: PathBuf) -> Self {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let mut words = text.split_whitespace();
        Self {
            fails: words.next().and_then(|w| w.parse().ok()).unwrap_or(0),
            until: words.next().and_then(|w| w.parse().ok()).unwrap_or(0),
            broken: words.next().and_then(|w| w.parse().ok()).unwrap_or(0),
            file: Some(file),
        }
    }

    pub fn open(&self, now: SystemTime) -> bool {
        // A clock that was set back does not keep the door shut for longer.
        let left = self.until.saturating_sub(seconds(now));
        left == 0 || left > LOCKOUT.as_secs()
    }

    pub fn wrong(&mut self, now: SystemTime) -> Failure {
        self.fails += 1;
        let out = if self.fails >= TRIES {
            self.fails = 0;
            self.until = seconds(now) + LOCKOUT.as_secs();
            Failure::Locked
        } else {
            // 2, 4, 8 and 16 seconds.
            self.until = seconds(now) + (1 << self.fails);
            Failure::Wrong(self.fails)
        };
        self.save();
        out
    }

    /// True when that was one too many.
    pub fn broken_off(&mut self, now: SystemTime) -> bool {
        self.broken += 1;
        let locked = self.broken >= HANG_UPS;
        if locked {
            self.broken = 0;
            self.until = seconds(now) + LOCKOUT.as_secs();
        }
        self.save();
        locked
    }

    pub fn right(&mut self) {
        (self.fails, self.broken, self.until) = (0, 0, 0);
        self.save();
    }

    fn save(&self) {
        if let Some(file) = &self.file
            && let Err(e) = std::fs::write(file, format!("{} {} {}\n", self.fails, self.until, self.broken))
        {
            eprintln!("nexus-remoted: cannot keep the count of wrong passwords: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hanging_up_is_free_only_so_often() {
        let mut guard = Guard::default();
        let now = SystemTime::now();
        for _ in 1..HANG_UPS {
            assert!(!guard.broken_off(now));
            assert!(guard.open(now));
        }
        assert!(guard.broken_off(now));
        assert!(!guard.open(now));
    }

    #[test]
    fn the_wait_grows_and_the_fifth_locks_for_a_quarter_of_an_hour() {
        let mut guard = Guard::default();
        let start = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut now = start;
        for n in 1..TRIES {
            assert!(guard.open(now));
            assert_eq!(guard.wrong(now), Failure::Wrong(n));
            let wait = Duration::from_secs(1 << n);
            assert!(!guard.open(now + wait - Duration::from_secs(1)), "{n}");
            now += wait;
        }
        assert_eq!(guard.wrong(now), Failure::Locked);
        assert!(!guard.open(now + LOCKOUT - Duration::from_secs(1)));
        assert!(guard.open(now + LOCKOUT));
    }

    #[test]
    fn a_right_one_forgives_and_a_restart_does_not() {
        let file = std::env::temp_dir().join(format!("nexus-remoted-guard-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let now = SystemTime::now();
        let mut guard = Guard::load(file.clone());
        for _ in 0..TRIES {
            guard.wrong(now);
        }
        assert!(!Guard::load(file.clone()).open(now));
        guard.right();
        assert!(Guard::load(file.clone()).open(now));
        let _ = std::fs::remove_file(file);
    }
}
