//! When to warn. Numbers and their reasons: docs/low-memory.md.

use crate::reading::Reading;
use std::collections::VecDeque;

const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;

/// `percent` of the memory, but no more than `most`: on a large computer a share
/// would be gigabytes that are of use.
fn share(total: u64, percent: u64, most: u64) -> u64 {
    (total / 100 * percent).min(most)
}

/// How long one part of the look back is, in seconds, and how many there are.
/// Filling must go on through all of them: a program that opens takes much at
/// once and then stops.
const PART: f64 = 2.0;
const PARTS: usize = 3;
/// While filling, warn when at the present rate memory alone would be full
/// within this: data that does not compress stops the computer then, however
/// much swap is free.
const RAM_SOON: f64 = 20.0;
/// And when memory and swap together would be.
const ALL_SOON: f64 = 90.0;
/// How long all must be well before a new warning can be given.
const CALM: f64 = 30.0;

#[derive(Debug, Default)]
pub struct Limits {
    /// Time and room of the last looks, oldest first.
    past: VecDeque<(f64, u64)>,
    /// Time and the kernel's count of stalls, over the last few seconds.
    stalls: VecDeque<(f64, u64)>,
    warned: bool,
    calm_since: Option<f64>,
}

/// What one look led to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// Say now that memory is almost full.
    Warn,
    /// All is well again after a warning.
    Fine,
}

impl Limits {
    /// The room `ago` seconds before `now`, between the looks around it.
    fn room_at(&self, at: f64) -> Option<f64> {
        let mut older = None;
        for &(t, room) in &self.past {
            if t >= at {
                let (t0, r0) = older?;
                let part = if t > t0 { (at - t0) / (t - t0) } else { 1.0 };
                return Some(r0 + (room as f64 - r0) * part);
            }
            older = Some((t, room as f64));
        }
        None
    }

    /// Seconds until memory and swap are full, if they have been filling all
    /// along; at the slowest rate seen in any part.
    pub fn full_in(&self) -> Option<f64> {
        let &(now, room) = self.past.back()?;
        let mut slowest = f64::INFINITY;
        let mut after = room as f64;
        for i in 1..=PARTS {
            let before = self.room_at(now - PART * i as f64)?;
            slowest = slowest.min((before - after) / PART);
            after = before;
        }
        (slowest >= MB as f64).then(|| room as f64 / slowest)
    }

    /// The part of the last seconds in which every task waited for memory.
    fn stalled(&self) -> f64 {
        let Some(&(now, total)) = self.stalls.back() else {
            return 0.0;
        };
        self.stalls
            .iter()
            .rev()
            .find(|(t, _)| now - t >= 1.5)
            .map_or(0.0, |&(t, before)| {
                total.saturating_sub(before) as f64 / ((now - t) * 1e6)
            })
    }

    /// Whether the computer is about to stop answering, by the look last given
    /// to `step`.
    pub fn critical(&self, r: &Reading) -> bool {
        r.available <= share(r.total, 8, 800 * MB)
            && (r.swap_total == 0
                || r.swap_free <= r.swap_total / 5
                || self.stalled() >= 0.2
                || self.full_in().is_some_and(|s| s <= 8.0))
    }

    /// Whether enough is free again for a paused program to go on.
    pub fn free_again(r: &Reading) -> bool {
        r.available >= share(r.total, 30, 2 * GB)
    }

    pub fn step(&mut self, now: f64, r: &Reading) -> Step {
        self.stalls.push_back((now, r.stalled_us));
        while self.stalls.len() > 2 && now - self.stalls[1].0 >= 1.5 {
            self.stalls.pop_front();
        }
        let keep = now - PART * PARTS as f64;
        self.past.push_back((now, r.room()));
        // One look older than the look back stays, to measure from.
        while self.past.len() > 2 && self.past[1].0 <= keep {
            self.past.pop_front();
        }
        let low_at = share(r.total, 20, 3 * GB / 2);
        let low = r.available <= low_at;
        // Low memory is no trouble while there is much swap to move it to.
        let swap_low = if r.swap_total == 0 {
            r.available <= share(r.total, 10, 800 * MB)
        } else {
            r.swap_free <= r.swap_total / 3
        };
        let filling = r.available <= share(r.total, 30, 2 * GB)
            && self.full_in().is_some_and(|s| {
                let ram = s * r.available as f64 / r.room().max(1) as f64;
                s <= ALL_SOON || ram <= RAM_SOON
            });
        // Never a pause without a warning first, or with it.
        if (low && swap_low) || filling || self.critical(r) {
            self.calm_since = None;
            if !std::mem::replace(&mut self.warned, true) {
                return Step::Warn;
            }
            return Step::Nothing;
        }
        // Clearly better than where it warned, not one page better.
        // Free swap alone does not count while the memory itself is full.
        let well = r.available > low_at + low_at / 2
            || (r.swap_total > 0
                && r.swap_free > r.swap_total / 2
                && r.available > share(r.total, 8, 800 * MB));
        if !self.warned || !well {
            self.calm_since = None;
            return Step::Nothing;
        }
        if now - *self.calm_since.get_or_insert(now) < CALM {
            return Step::Nothing;
        }
        self.warned = false;
        self.calm_since = None;
        Step::Fine
    }

    pub fn warned(&self) -> bool {
        self.warned
    }

    /// Seconds until the next look. Looking costs one small read; it is seldom
    /// while much is free.
    pub fn wait(&self, r: &Reading) -> f64 {
        let before = self.past.iter().rev().nth(1).map(|p| p.1);
        let falling = before.is_some_and(|b| b > r.room() + 64 * MB);
        if self.warned || falling || r.available <= r.total / 100 * 35 {
            1.0
        } else if r.available <= r.total / 100 * 60 {
            3.0
        } else {
            5.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(total: u64, available: u64, swap_total: u64, swap_free: u64) -> Reading {
        Reading {
            total,
            available,
            swap_total,
            swap_free,
            ..Reading::default()
        }
    }

    /// Look as often as `wait` asks, at what `at` says then; the times of the
    /// steps that said something.
    fn run(
        limits: &mut Limits,
        from: f64,
        to: f64,
        at: impl Fn(f64) -> Reading,
    ) -> Vec<(f64, Step)> {
        let mut said = Vec::new();
        let mut now = from;
        while now <= to {
            let reading = at(now);
            let step = limits.step(now, &reading);
            if step != Step::Nothing {
                said.push((now, step));
            }
            now += limits.wait(&reading);
        }
        said
    }

    #[test]
    fn heavy_but_fine_use_brings_no_warning() {
        let mut l = Limits::default();
        // 8 GB, little available, swap mostly free.
        assert!(run(&mut l, 0.0, 600.0, |_| r(8 * GB, GB, 4 * GB, 3 * GB)).is_empty());
        // Much in swap, but memory to spare.
        assert!(run(&mut l, 600.0, 900.0, |_| r(8 * GB, 3 * GB, 4 * GB, GB)).is_empty());
        // No swap at all, a fifth left.
        assert!(run(&mut l, 900.0, 1200.0, |_| r(8 * GB, 3 * GB / 2, 0, 0)).is_empty());
    }

    #[test]
    fn opening_a_big_program_brings_no_warning() {
        let mut l = Limits::default();
        // Memory already well used; 1.5 GB goes in three seconds, then no more.
        let said = run(&mut l, 0.0, 120.0, |t| {
            let taken = ((t - 30.0).clamp(0.0, 3.0) / 3.0 * 1.5 * GB as f64) as u64;
            r(8 * GB, 3 * GB - taken, 4 * GB, 4 * GB)
        });
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn a_slow_filling_is_warned_of_while_there_is_room() {
        let mut l = Limits::default();
        // 4 MB a second, out of memory first and then out of swap.
        let at = |t: f64| {
            let used = (t * 4.0 * MB as f64) as u64;
            let from_ram = used.min(3 * GB);
            r(
                4 * GB,
                3 * GB + 100 * MB - from_ram,
                2 * GB,
                (2 * GB).saturating_sub(used - from_ram),
            )
        };
        let said = run(&mut l, 0.0, 1270.0, at);
        assert_eq!(said.len(), 1, "once: {said:?}");
        let (when, step) = said[0];
        assert_eq!(step, Step::Warn);
        // Swap two thirds full, and minutes before nothing is left.
        assert!(at(when).swap_free >= 2 * GB / 3 - 40 * MB, "{when}");
        assert!(at(when).room() / (4 * MB) >= 150, "{when}");
    }

    #[test]
    fn a_fast_filling_is_warned_of_well_before() {
        let mut l = Limits::default();
        // The virtual machine of the document: 2 GB, 3 GB swap, 140 MB a second.
        let at = |t: f64| {
            let used = ((t - 20.0).max(0.0) * 140.0 * MB as f64) as u64;
            let from_ram = used.min(1600 * MB);
            r(
                2 * GB,
                1650 * MB - from_ram,
                4 * GB,
                (4 * GB).saturating_sub(used - from_ram),
            )
        };
        let said = run(&mut l, 0.0, 40.0, at);
        let (when, step) = said[0];
        assert_eq!(step, Step::Warn);
        let full = 20.0 + (1650 * MB + 4 * GB) as f64 / (140 * MB) as f64;
        assert!(full - when >= 25.0, "warned at {when}, full at {full}");
    }

    #[test]
    fn a_full_memory_is_not_fine_because_swap_is_free() {
        let mut l = Limits::default();
        let full = r(2 * GB, 30 * MB, 4 * GB, 4 * GB);
        l.step(0.0, &r(2 * GB, GB, 4 * GB, 4 * GB));
        // Without swap to spare it warns; then a paused program holds it all.
        assert_eq!(l.step(1.0, &r(2 * GB, 30 * MB, 4 * GB, GB)), Step::Warn);
        assert!(run(&mut l, 2.0, 120.0, |_| full).is_empty());
    }

    #[test]
    fn filling_the_memory_is_enough_however_much_swap_is_free() {
        let mut l = Limits::default();
        // 50 MB a second, 2 GB of memory, 8 GB of swap: everything is full only
        // after three minutes, the memory much sooner.
        let at = |t: f64| {
            let used = (t * 50.0 * MB as f64) as u64;
            r(2 * GB, (1700 * MB).saturating_sub(used), 8 * GB, 8 * GB)
        };
        let (when, step) = run(&mut l, 0.0, 34.0, at)[0];
        assert_eq!(step, Step::Warn);
        assert!(at(when).available >= 250 * MB, "{when}");
    }

    #[test]
    fn the_warning_is_not_repeated_until_all_was_well() {
        let mut l = Limits::default();
        let bad = r(8 * GB, GB, 4 * GB, GB);
        assert_eq!(run(&mut l, 0.0, 100.0, |_| bad).len(), 1);
        // Back and forth around the limit: nothing more.
        let edge = |t: f64| {
            let available = if (t as u64 / 10).is_multiple_of(2) {
                GB
            } else {
                17 * GB / 10
            };
            r(8 * GB, available, 4 * GB, GB)
        };
        assert!(run(&mut l, 101.0, 300.0, edge).is_empty());
        // Well for a short while only.
        assert!(run(&mut l, 301.0, 320.0, |_| r(8 * GB, 4 * GB, 4 * GB, GB)).is_empty());
        assert!(run(&mut l, 321.0, 330.0, |_| bad).is_empty());
        // The memory itself full, however much swap is free, is not well.
        assert!(run(&mut l, 330.0, 330.0, |_| bad).is_empty());
        assert!(run(&mut l, 330.5, 330.9, |_| bad).is_empty());
        // Well for long.
        let said = run(&mut l, 331.0, 400.0, |_| r(8 * GB, 4 * GB, 4 * GB, 4 * GB));
        assert!(matches!(said[..], [(_, Step::Fine)]), "{said:?}");
        assert!(matches!(
            run(&mut l, 401.0, 410.0, |_| bad)[..],
            [(_, Step::Warn)]
        ));
    }

    #[test]
    fn critical_only_just_before_it_stops_answering() {
        let at = |l: &mut Limits, t, reading: Reading| {
            l.step(t, &reading);
            l.critical(&reading)
        };
        // Little available but swap to spare and nobody waiting: normal.
        let mut l = Limits::default();
        assert!(!at(&mut l, 0.0, r(8 * GB, 300 * MB, 4 * GB, 3 * GB)));
        // Swap nearly full as well.
        assert!(at(&mut l, 1.0, r(8 * GB, 300 * MB, 4 * GB, GB / 2)));
        // Swap free, but everything waits: data that does not compress.
        let stalled = |us| Reading {
            stalled_us: us,
            ..r(8 * GB, 300 * MB, 4 * GB, 3 * GB)
        };
        let mut l = Limits::default();
        assert!(!at(&mut l, 0.0, stalled(0)));
        assert!(!at(&mut l, 2.0, stalled(100_000)));
        assert!(at(&mut l, 4.0, stalled(900_000)));
        // Waiting with memory to spare is something else.
        let busy = Reading {
            stalled_us: 3_000_000,
            ..r(8 * GB, 4 * GB, 4 * GB, 0)
        };
        assert!(!at(&mut l, 6.0, busy));
        // Without swap, little memory is enough.
        assert!(at(&mut Limits::default(), 0.0, r(8 * GB, 300 * MB, 0, 0)));
        assert!(!at(&mut Limits::default(), 0.0, r(8 * GB, GB, 0, 0)));
        assert!(Limits::free_again(&r(8 * GB, 3 * GB, 0, 0)));
        assert!(!Limits::free_again(&r(8 * GB, GB, 0, 0)));
    }

    #[test]
    fn looks_seldom_while_much_is_free() {
        let l = Limits::default();
        assert_eq!(l.wait(&r(8 * GB, 6 * GB, 0, 0)), 5.0);
        assert_eq!(l.wait(&r(8 * GB, 4 * GB, 0, 0)), 3.0);
        assert_eq!(l.wait(&r(8 * GB, 2 * GB, 0, 0)), 1.0);
    }
}
