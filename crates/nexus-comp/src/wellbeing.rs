//! Digital wellbeing: how long the focused app is used. Everything here is
//! driven by what happens anyway (focus, input, lock, films); a timer runs
//! only while there is something to write, once a minute at most.

use crate::state::Nexus;
use nexus_config::wellbeing::{self as kept, History};
use smithay::reexports::calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use std::time::Duration;

/// Without input and without a film, time stops counting after this.
const IDLE: Duration = Duration::from_secs(120);
const WRITE: Duration = Duration::from_secs(60);

/// Time on a clock that only goes forward, turned into counted spans.
#[derive(Debug, Default)]
pub struct Tracker {
    idle: Duration,
    locked: bool,
    /// Something asks the screen to stay on, such as a film.
    inhibited: bool,
    /// Empty when no window has the focus.
    app: String,
    /// The last input, or the end of the last film.
    input: Duration,
    /// Counted up to here.
    since: Duration,
}

/// `seconds` of `app`, ending at `end`.
#[derive(Debug, PartialEq)]
pub struct Span {
    pub end: Duration,
    pub seconds: u64,
    pub app: String,
}

impl Tracker {
    pub fn new(idle: Duration, now: Duration) -> Self {
        Self {
            idle,
            input: now,
            since: now,
            ..Self::default()
        }
    }

    /// Whether time counts at `now`.
    pub fn counting(&self, now: Duration) -> bool {
        !self.locked && (self.inhibited || now < self.input + self.idle)
    }

    /// Whether going to `locked` now would be an unlock.
    pub fn unlocks(&self, locked: bool) -> bool {
        self.locked && !locked
    }

    /// Count up to `now`. Whole seconds only; the rest is carried on.
    pub fn take(&mut self, now: Duration) -> Option<Span> {
        let end = if self.inhibited {
            now
        } else {
            now.min(self.input + self.idle)
        };
        let seconds = end.saturating_sub(self.since).as_secs();
        if self.locked || end < now {
            self.since = now;
        } else {
            self.since += Duration::from_secs(seconds);
        }
        (!self.locked && seconds > 0).then(|| Span {
            end,
            seconds,
            app: self.app.clone(),
        })
    }

    pub fn input(&mut self, now: Duration) -> Option<Span> {
        // Only coming back from idle needs counting first.
        let span = (now >= self.input + self.idle).then(|| self.take(now));
        self.input = now;
        span.flatten()
    }

    /// What is on screen now. Returns what was counted before the change.
    pub fn set(&mut self, app: &str, locked: bool, inhibited: bool, now: Duration) -> Option<Span> {
        if self.app == app && self.locked == locked && self.inhibited == inhibited {
            return None;
        }
        let span = self.take(now);
        // Taking leaves a part of a second for the same app only.
        if self.inhibited && !inhibited {
            self.input = now;
        }
        if self.locked != locked {
            self.since = now;
        }
        self.app.clear();
        self.app.push_str(app);
        self.locked = locked;
        self.inhibited = inhibited;
        span
    }
}

#[derive(Debug, Default)]
pub struct Wellbeing {
    on: bool,
    weeks: u32,
    tracker: Tracker,
    /// Counted and not yet written.
    pending: History,
    /// When the first of it began, seconds since 1970.
    pending_since: i64,
    written: Duration,
    timer: Option<RegistrationToken>,
}

fn wall() -> i64 {
    nexus_config::used::now()
}

/// The local date, hour and seconds into that hour at `when`.
fn local(when: i64) -> (String, usize, u64) {
    let time = when as libc::time_t;
    // SAFETY: `localtime_r` writes into `tm` alone, which is zeroed and ours.
    #[allow(unsafe_code)]
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&time, &mut tm);
        tm
    };
    let date = format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    );
    (date, tm.tm_hour as usize, (tm.tm_min * 60 + tm.tm_sec) as u64)
}

impl Wellbeing {
    /// Put a counted span into the days and hours it fell in.
    fn keep(&mut self, span: Option<Span>, now: Duration) {
        let Some(span) = span else { return };
        let mut end = wall() - now.saturating_sub(span.end).as_secs() as i64;
        let mut left = span.seconds;
        if self.pending.days.is_empty() {
            self.pending_since = end - left as i64;
        }
        while left > 0 {
            let (date, hour, into) = local(end - 1);
            let part = left.min(into + 1);
            self.pending.add(&date, hour, &span.app, part as u32);
            end -= part as i64;
            left -= part;
        }
    }

    fn write(&mut self, now: Duration) {
        if self.pending.days.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending);
        let mut all = kept::load();
        // Deleted since: what was counted before must not come back.
        if all.cleared >= self.pending_since && all.cleared > 0 {
            return;
        }
        all.merge(&pending);
        all.prune(&local(wall()).0, self.weeks);
        self.written = now;
        if let Err(err) = kept::save(&all) {
            tracing::warn!("cannot keep the time at the screen: {err}");
        }
    }
}

/// Short times for the tests, only where test input is allowed.
fn times(test: bool) -> (Duration, Duration) {
    let set = std::env::var("NEXUS_TEST_WELLBEING")
        .ok()
        .filter(|_| test)
        .and_then(|v| {
            let (idle, write) = v.split_once(',')?;
            Some((idle.parse().ok()?, write.parse().ok()?))
        });
    match set {
        Some((idle, write)) => (Duration::from_secs(idle), Duration::from_secs(write)),
        None => (IDLE, WRITE),
    }
}

impl Nexus {
    /// Read the choice again. Old days are dropped even while off.
    pub fn wellbeing_reload(&mut self) {
        if self.greeter {
            return;
        }
        let choice = nexus_config::load().settings.wellbeing;
        let now = self.now();
        self.wellbeing.weeks = choice.weeks();
        if choice.on != self.wellbeing.on {
            if choice.on {
                let (idle, _) = times(self.config.test_input);
                self.wellbeing.tracker = Tracker::new(idle, now);
                self.wellbeing.written = now;
            } else {
                let span = self.wellbeing.tracker.take(now);
                self.wellbeing.keep(span, now);
                self.wellbeing.write(now);
                if let Some(timer) = self.wellbeing.timer.take() {
                    self.handle.remove(timer);
                }
            }
            self.wellbeing.on = choice.on;
        }
        let mut all = kept::load();
        let before = all.days.len();
        all.prune(&local(wall()).0, self.wellbeing.weeks);
        if all.days.len() != before
            && let Err(err) = kept::save(&all)
        {
            tracing::warn!("cannot drop old days: {err}");
        }
    }

    /// Input arrived.
    pub fn wellbeing_input(&mut self) {
        if !self.wellbeing.on {
            return;
        }
        let now = self.now();
        let span = self.wellbeing.tracker.input(now);
        self.wellbeing.keep(span, now);
    }

    /// Take note of what has the focus. Cheap: called after every event.
    pub fn wellbeing_sync(&mut self) {
        if !self.wellbeing.on {
            return;
        }
        let now = self.now();
        let app = self
            .focused
            .and_then(|id| self.windows.iter().find(|w| w.id == id))
            .filter(|w| !w.minimized)
            .map_or("", |w| w.app_id.as_str());
        let app = kept::app_key(app);
        let locked = self.locked;
        let inhibited = self
            .idle_inhibitors
            .iter()
            .any(smithay::utils::IsAlive::alive);
        let unlocked = self.wellbeing.tracker.unlocks(locked);
        let span = self.wellbeing.tracker.set(&app, locked, inhibited, now);
        self.wellbeing.keep(span, now);
        if unlocked {
            if self.wellbeing.pending.days.is_empty() {
                self.wellbeing.pending_since = wall();
            }
            self.wellbeing.pending.unlocked(&local(wall()).0);
        }
        if self.wellbeing.timer.is_none()
            && (self.wellbeing.tracker.counting(now) || !self.wellbeing.pending.days.is_empty())
        {
            let (_, every) = times(self.config.test_input);
            let wait = (self.wellbeing.written + every).saturating_sub(now);
            // After a pause the last write is long ago: gather for a full turn.
            let wait = if wait.is_zero() { every } else { wait };
            let timer = self.handle.insert_source(
                Timer::from_duration(wait),
                |_, _, state: &mut Nexus| {
                    state.wellbeing.timer = None;
                    state.wellbeing_flush();
                    TimeoutAction::Drop
                },
            );
            match timer {
                Ok(timer) => self.wellbeing.timer = Some(timer),
                Err(err) => tracing::warn!("cannot time the writing of screen time: {err}"),
            }
        }
    }

    /// Write what was counted.
    pub fn wellbeing_flush(&mut self) {
        if !self.wellbeing.on {
            return;
        }
        let now = self.now();
        let span = self.wellbeing.tracker.take(now);
        self.wellbeing.keep(span, now);
        self.wellbeing.write(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn span(end: u64, seconds: u64, app: &str) -> Option<Span> {
        Some(Span {
            end: s(end),
            seconds,
            app: app.into(),
        })
    }

    #[test]
    fn the_focused_app_until_idle_locked_or_left() {
        let mut t = Tracker::new(s(120), s(0));
        assert_eq!(t.set("a", false, false, s(0)), None);
        assert_eq!(t.input(s(100)), None);
        assert_eq!(t.set("b", false, false, s(110)), span(110, 110, "a"));
        // Nobody there: it stops two minutes after the last input.
        assert!(t.counting(s(219)) && !t.counting(s(220)));
        assert_eq!(t.take(s(1000)), span(220, 110, "b"));
        assert_eq!(t.take(s(2000)), None);
        // Back again, without what passed in between.
        assert_eq!(t.input(s(2000)), None);
        assert_eq!(t.take(s(2010)), span(2010, 10, "b"));
        // Locked time never counts.
        assert!(!t.unlocks(false));
        assert_eq!(t.set("b", true, false, s(2020)), span(2020, 10, "b"));
        assert!(t.unlocks(false) && !t.unlocks(true));
        assert_eq!(t.input(s(2500)), None);
        assert_eq!(t.set("b", false, false, s(2600)), None);
        t.input(s(2600));
        assert_eq!(t.take(s(2605)), span(2605, 5, "b"));
    }

    #[test]
    fn a_film_counts_without_input() {
        let mut t = Tracker::new(s(120), s(0));
        t.set("player", false, true, s(0));
        assert!(t.counting(s(5000)));
        assert_eq!(t.set("player", false, false, s(600)), span(600, 600, "player"));
        // Then the two minutes run from the end of the film.
        assert_eq!(t.take(s(900)), span(720, 120, "player"));
    }

    #[test]
    fn parts_of_a_second_are_not_lost() {
        let mut t = Tracker::new(s(120), s(0));
        t.set("a", false, false, s(0));
        let total: u64 = (1..=20)
            .filter_map(|i| t.take(Duration::from_millis(i * 700)))
            .map(|p| p.seconds)
            .sum();
        assert_eq!(total, 14);
    }
}
