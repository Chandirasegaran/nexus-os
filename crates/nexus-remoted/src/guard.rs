//! Wrong passwords: after each one an address has to wait, longer every time,
//! and after the fifth it is shut out for a quarter of an hour. Guessing from
//! many addresses is slowed too: from the tenth wrong password in a quarter hour
//! everyone waits, longer every time. All counting is here.

use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, Ipv6Addr},
    time::{Duration, Instant},
};

pub const TRIES: u32 = 5;
pub const LOCKED: Duration = Duration::from_secs(15 * 60);
/// Wrong passwords from all addresses together before everyone waits.
const TOTAL: usize = 10;
const TOTAL_WAIT: u64 = 5 * 60;
/// Addresses remembered at once.
const ROOM: usize = 4096;

#[derive(Clone, Copy)]
struct Seen {
    failed: u32,
    last: Instant,
}

impl Seen {
    fn until(self) -> Instant {
        self.last
            + if self.failed >= TRIES {
                LOCKED
            } else {
                // 1, 2, 4, 8 seconds.
                Duration::from_secs(1 << (self.failed - 1))
            }
    }

    /// Nothing is held against it any more.
    fn forgotten(self, now: Instant) -> bool {
        now >= self.last + LOCKED
    }
}

#[derive(Default)]
pub struct Guard {
    each: HashMap<IpAddr, Seen>,
    /// When the wrong passwords of the last quarter hour came, newest last.
    all: VecDeque<Instant>,
}

/// Whoever has one IPv6 address has the whole `/64` around it.
fn whose(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & (u128::MAX << 64))),
        v4 => v4,
    }
}

impl Guard {
    pub fn may_try(&self, address: IpAddr, now: Instant) -> bool {
        if let Some(&last) = self.all.back()
            && self.all.len() >= TOTAL
        {
            let wait = 1u64 << (self.all.len() - TOTAL).min(9);
            if now < last + Duration::from_secs(wait.min(TOTAL_WAIT)) {
                return false;
            }
        }
        match self.each.get(&whose(address)) {
            Some(seen) => now >= seen.until(),
            // A full memory shuts out strangers rather than forget anyone.
            None => self.each.len() < ROOM || self.each.values().any(|s| s.forgotten(now)),
        }
    }

    /// Returns true when this one shut the address out.
    pub fn failed(&mut self, address: IpAddr, now: Instant) -> bool {
        self.all.retain(|&t| now < t + LOCKED);
        if self.all.len() >= TOTAL + 16 {
            self.all.pop_front();
        }
        self.all.push_back(now);
        self.each.retain(|_, s| !s.forgotten(now));
        if self.each.len() >= ROOM && !self.each.contains_key(&whose(address)) {
            return false;
        }
        let seen = self.each.entry(whose(address)).or_insert(Seen {
            failed: 0,
            last: now,
        });
        // After the quarter hour, counting starts again above.
        seen.failed = (seen.failed + 1).min(TRIES);
        seen.last = now;
        seen.failed == TRIES
    }

    pub fn succeeded(&mut self, address: IpAddr) {
        self.each.remove(&whose(address));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_grow_and_the_fifth_locks_out() {
        let mut guard = Guard::default();
        let a: IpAddr = "10.0.0.2".parse().unwrap();
        let other: IpAddr = "10.0.0.3".parse().unwrap();
        let second = Duration::from_secs(1);
        let mut now = Instant::now();
        for (i, wait) in [1, 2, 4, 8].into_iter().enumerate() {
            assert!(guard.may_try(a, now), "try {i}");
            assert!(!guard.failed(a, now));
            assert!(!guard.may_try(a, now + second * wait - second / 2));
            assert!(guard.may_try(other, now));
            now += second * wait;
        }
        assert!(guard.may_try(a, now));
        assert!(guard.failed(a, now), "the fifth");
        assert!(!guard.may_try(a, now + LOCKED - second));
        now += LOCKED;
        assert!(guard.may_try(a, now));
        // A clean slate after the quarter hour.
        assert!(!guard.failed(a, now));
        guard.succeeded(a);
        assert!(guard.may_try(a, now));
    }

    #[test]
    fn ipv6_neighbours_and_mapped_addresses_count_together() {
        let mut guard = Guard::default();
        let now = Instant::now();
        guard.failed("2001:db8::1".parse().unwrap(), now);
        assert!(!guard.may_try("2001:db8::ffff:2".parse().unwrap(), now));
        assert!(guard.may_try("2001:db9::1".parse().unwrap(), now));
        guard.failed("::ffff:10.0.0.2".parse().unwrap(), now);
        assert!(!guard.may_try("10.0.0.2".parse().unwrap(), now));
    }

    #[test]
    fn many_addresses_are_slowed_together() {
        let mut guard = Guard::default();
        let mut now = Instant::now();
        let new: IpAddr = "10.9.9.9".parse().unwrap();
        for i in 0..TOTAL as u32 - 1 {
            guard.failed(IpAddr::V4(i.into()), now);
        }
        assert!(guard.may_try(new, now));
        guard.failed(IpAddr::V4(100.into()), now);
        assert!(!guard.may_try(new, now));
        assert!(guard.may_try(new, now + Duration::from_secs(1)));
        for i in 0..40u32 {
            now += Duration::from_secs(1);
            guard.failed(IpAddr::V4((200 + i).into()), now);
        }
        // The wait is bounded, and a quarter hour later all is forgotten.
        assert!(!guard.may_try(new, now + Duration::from_secs(299)));
        assert!(guard.may_try(new, now + Duration::from_secs(300)));
        assert!(guard.may_try(new, now + LOCKED));
    }

    #[test]
    fn a_full_memory_refuses_strangers() {
        let mut guard = Guard::default();
        let now = Instant::now();
        for i in 0..ROOM as u32 + 10 {
            guard.failed(IpAddr::V4(i.into()), now);
        }
        assert_eq!(guard.each.len(), ROOM);
        assert!(!guard.may_try("200.0.0.1".parse().unwrap(), now + Duration::from_secs(600)));
        assert!(guard.may_try("200.0.0.1".parse().unwrap(), now + LOCKED));
    }
}
