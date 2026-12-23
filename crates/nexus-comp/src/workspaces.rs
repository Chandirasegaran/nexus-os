//! Dynamic workspaces of one output, and values that fingers can drive.

use nexus_motion::Spring;
use std::time::Duration;

pub const MAX_WORKSPACES: usize = 16;

/// A number that either follows the fingers or springs to where it was let go.
#[derive(Debug, Clone, Copy)]
pub struct Driven {
    spring: Spring,
    held: Option<f64>,
}

impl Driven {
    pub fn new(value: f64) -> Self {
        Self {
            spring: Spring::new(value, value, Duration::ZERO, Duration::ZERO),
            held: None,
        }
    }

    pub fn value(&self, now: Duration) -> f64 {
        self.held.unwrap_or_else(|| self.spring.value(now))
    }

    /// Where it is heading.
    pub fn target(&self) -> f64 {
        self.held.unwrap_or_else(|| self.spring.target())
    }

    /// Follow the fingers.
    pub fn hold(&mut self, value: f64) {
        self.held = Some(value);
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Head for `target`, taking `length` from rest. Keeps speed if already moving.
    pub fn go(&mut self, target: f64, now: Duration, length: Duration) {
        match self.held.take() {
            Some(v) => self.spring = Spring::new(v, target, now, length),
            None if self.spring.is_done(now) || length.is_zero() => {
                self.spring = Spring::new(self.spring.value(now), target, now, length);
            }
            None => self.spring.retarget(target, now),
        }
    }

    pub fn set(&mut self, value: f64) {
        *self = Self::new(value);
    }

    pub fn moving(&self, now: Duration) -> bool {
        self.held.is_none() && !self.spring.is_done(now)
    }
}

/// Ids are never reused, so a window can remember which workspace it is on.
#[derive(Debug, Clone)]
pub struct Workspaces {
    ids: Vec<u64>,
    next: u64,
    active: usize,
    /// Which workspace is on screen, as a fraction between indexes.
    pub position: Driven,
}

impl Default for Workspaces {
    fn default() -> Self {
        Self {
            ids: vec![1],
            next: 2,
            active: 0,
            position: Driven::new(0.0),
        }
    }
}

impl Workspaces {
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn active(&self) -> usize {
        self.active
    }
    pub fn active_id(&self) -> u64 {
        self.ids[self.active]
    }
    pub fn id(&self, index: usize) -> Option<u64> {
        self.ids.get(index).copied()
    }
    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.ids.iter().position(|i| *i == id)
    }

    /// Append an empty workspace and return its index.
    pub fn add(&mut self) -> Option<usize> {
        if self.ids.len() >= MAX_WORKSPACES {
            return None;
        }
        self.ids.push(self.next);
        self.next += 1;
        Some(self.ids.len() - 1)
    }

    /// Remove one; returns the removed id and the id its windows move to.
    pub fn remove(&mut self, index: usize) -> Option<(u64, u64)> {
        if self.ids.len() == 1 || index >= self.ids.len() {
            return None;
        }
        let gone = self.ids.remove(index);
        let heir = self.ids[index.saturating_sub(1)];
        if self.active >= index && self.active > 0 {
            self.active -= 1;
        }
        self.position.set(self.active as f64);
        Some((gone, heir))
    }

    pub fn switch(&mut self, index: usize, now: Duration, length: Duration) {
        self.active = index.min(self.ids.len() - 1);
        self.position.go(self.active as f64, now, length);
    }

    /// Fingers have travelled `offset` workspaces from the active one. Past the
    /// ends the movement is resisted.
    pub fn drag(&mut self, offset: f64) {
        let at = self.active as f64 + offset.clamp(-1.0, 1.0);
        let last = (self.ids.len() - 1) as f64;
        let resisted = if at < 0.0 {
            at * 0.25
        } else if at > last {
            last + (at - last) * 0.25
        } else {
            at
        };
        self.position.hold(resisted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: Duration = Duration::from_millis(300);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn add_switch_remove() {
        let mut w = Workspaces::default();
        assert_eq!(w.add(), Some(1));
        assert_eq!(w.add(), Some(2));
        w.switch(2, ms(0), LEN);
        assert!(w.position.value(ms(100)) > 0.0 && w.position.value(ms(100)) < 2.0);
        assert_eq!(w.position.value(ms(2000)), 2.0);
        let (gone, heir) = w.remove(2).unwrap();
        assert_eq!((gone, heir), (3, 2));
        assert_eq!(w.active(), 1);
        assert_eq!(w.add(), Some(2));
        assert_eq!(w.id(2), Some(4), "ids are not reused");
        w.remove(0);
        assert_eq!(w.len(), 2);
        w.remove(0);
        assert_eq!(w.remove(0), None, "one always stays");
        for _ in 0..40 {
            w.add();
        }
        assert_eq!(w.len(), MAX_WORKSPACES);
    }

    #[test]
    fn follows_fingers_then_settles() {
        let mut w = Workspaces::default();
        w.add();
        w.drag(0.4);
        assert_eq!(w.position.value(ms(10)), 0.4);
        assert!(!w.position.moving(ms(10)));
        w.switch(1, ms(10), LEN);
        let mid = w.position.value(ms(60));
        assert!(mid > 0.4 && mid < 1.0, "{mid}");
        // Reversing midway carries on from where it is.
        w.switch(0, ms(60), LEN);
        assert!((w.position.value(ms(60)) - mid).abs() < 1e-9);
        w.drag(-0.8);
        assert_eq!(w.position.value(ms(70)), -0.2);
    }
}
