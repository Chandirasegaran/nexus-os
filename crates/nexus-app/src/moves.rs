//! What is on its way in, per window. Nothing here when at rest, so that no
//! frame is asked for; nothing starts with "reduce motion".

use nexus_motion::{Policy, Spec, motion};
use nexus_ui::motion::{Appear, policy};
use std::time::{Duration, Instant};

const fn rising(ms: u64) -> Spec {
    Spec {
        duration: Duration::from_millis(ms),
        scale: 1.0,
        rise: 8.0,
        fade: true,
    }
}

/// A page, tab or list that takes another's place.
pub const PAGE: Spec = rising(170);
/// A dialog or an app's own sheet.
pub const SHEET: Spec = rising(180);
pub const MENU: Spec = motion::MENU;
pub const TOAST: Spec = rising(160);

/// One thing that moves, or nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct Move(Option<Appear>);

impl Move {
    pub fn start(&mut self, spec: Spec, reduce: bool) {
        self.start_at(Instant::now(), spec, policy(reduce));
    }

    fn start_at(&mut self, now: Instant, spec: Spec, policy: Policy) {
        self.0 = (policy == Policy::Full).then(|| Appear::at(now, spec, policy));
    }

    /// 1 when at rest.
    pub fn progress(&self) -> f32 {
        self.0.map_or(1.0, |a| a.progress())
    }

    pub fn moving(&self) -> bool {
        self.0.is_some()
    }

    /// Forget a motion that is over.
    pub fn tick(&mut self, now: Instant) {
        if self.0.is_some_and(|a| a.done_at(now)) {
            self.0 = None;
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Moves {
    pub page: Move,
    pub sheet: Move,
    pub menu: Move,
    pub toast: Move,
}

impl Moves {
    fn all(&mut self) -> [&mut Move; 4] {
        [
            &mut self.page,
            &mut self.sheet,
            &mut self.menu,
            &mut self.toast,
        ]
    }

    /// Whether frames are wanted.
    pub fn moving(&self) -> bool {
        [self.page, self.sheet, self.menu, self.toast]
            .iter()
            .any(Move::moving)
    }

    pub fn tick(&mut self, now: Instant) {
        self.all().into_iter().for_each(|m| m.tick(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_motion_is_short_and_ends_with_no_frames_left() {
        let now = Instant::now();
        for spec in [PAGE, SHEET, MENU, TOAST] {
            let ms = spec.duration.as_millis();
            assert!((120..=200).contains(&ms), "{ms}");
        }
        let mut m = Moves::default();
        assert!(!m.moving(), "a window at rest asks for frames");
        m.page.start_at(now, PAGE, Policy::Full);
        m.menu.start_at(now, MENU, Policy::Full);
        m.tick(now + Duration::from_millis(100));
        assert!(m.moving());
        m.tick(now + Duration::from_millis(200));
        assert!(!m.moving(), "frames are still asked for after the end");
        assert_eq!(m.page.progress(), 1.0);
    }

    #[test]
    fn nothing_moves_with_reduce_motion() {
        for policy in [Policy::FadesOnly, Policy::Off] {
            let mut m = Move::default();
            m.start_at(Instant::now(), PAGE, policy);
            assert!(!m.moving());
            assert_eq!(m.progress(), 1.0);
        }
    }
}
