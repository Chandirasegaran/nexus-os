//! Digital wellbeing: how long the focused app is used. Everything here is
//! driven by what happens anyway (focus, input, lock, films); a timer runs
//! only while there is something to write, once a minute at most.

use crate::{focus::Focus, state::Nexus};
use nexus_config::wellbeing::{self as kept, Day, History};
use smithay::desktop::layer_map_for_output;
use smithay::reexports::calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use smithay::wayland::seat::WaylandFocus;
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};

/// Without input and without a film, time stops counting after this.
const IDLE: Duration = Duration::from_secs(120);
const WRITE: Duration = Duration::from_secs(60);
/// The notice comes this long before a limit.
const SOON: i64 = 300;
/// How long the page stays away after "Close", for a question about saving.
const CLOSING: Duration = Duration::from_secs(60);
const EYES: u64 = 20 * 60;
const STAND: u64 = 60 * 60;
/// A shorter stop than this is no rest at all.
const REST: Duration = Duration::from_secs(5);
/// The shell's page over an app that has reached its limit.
const PAGE: &str = "nexus-limit";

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

    /// Seconds of `app` since it was last counted.
    pub fn uncounted(&self, app: &str, now: Duration) -> u32 {
        if self.app != app || !self.counting(now) {
            return 0;
        }
        now.saturating_sub(self.since).as_secs() as u32
    }

    /// Seconds since the last count.
    pub fn unadded(&self, now: Duration) -> u32 {
        if !self.counting(now) {
            return 0;
        }
        now.saturating_sub(self.since).as_secs() as u32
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

/// Use since the last rest, for the reminders to take one.
#[derive(Debug, Default)]
pub struct Breaks {
    /// Seconds; below zero while time already seen is still to be counted.
    eyes: i64,
    stand: i64,
    last_end: Duration,
}

impl Breaks {
    /// Count a span. A stop before it rested the eyes; one of `long` or more
    /// also counts as having stood up.
    pub fn add(&mut self, span: &Span, long: Duration) {
        let start = span.end.saturating_sub(Duration::from_secs(span.seconds));
        let stopped = start.saturating_sub(self.last_end);
        if stopped >= REST {
            self.eyes = 0;
        }
        if stopped >= long {
            self.stand = 0;
        }
        self.eyes += span.seconds as i64;
        self.stand += span.seconds as i64;
        self.last_end = span.end;
    }

    /// Seconds until the next reminder, `more` being used and not yet added,
    /// and whether it is the one to stand up.
    pub fn next(&self, more: u32, eyes: Option<u64>, stand: Option<u64>) -> Option<(u64, bool)> {
        let wait = |used: i64, every: u64| (every as i64 - used - i64::from(more)).max(0) as u64;
        let eyes = eyes.map(|e| (wait(self.eyes, e), false));
        let stand = stand.map(|e| (wait(self.stand, e), true));
        // Both at once: standing up rests the eyes too.
        stand
            .into_iter()
            .chain(eyes)
            .min_by_key(|(wait, _)| *wait)
    }

    pub fn reminded(&mut self, stand: bool, more: u32) {
        self.eyes = -i64::from(more);
        if stand {
            self.stand = -i64::from(more);
        }
    }
}

#[derive(Debug, Default)]
pub struct Wellbeing {
    on: bool,
    /// How often to remind, when asked for.
    eyes: Option<u64>,
    stand: Option<u64>,
    breaks: Breaks,
    weeks: u32,
    tracker: Tracker,
    /// Counted and not yet written.
    pending: History,
    /// When the first of it began, seconds since 1970.
    pending_since: i64,
    written: Duration,
    timer: Option<RegistrationToken>,
    /// Minutes a day for each app with a limit.
    limits: BTreeMap<String, u32>,
    /// Today as it is in the file.
    base: (String, Day),
    /// `date app` of the notices already given.
    warned: HashSet<String>,
    /// Apps asked to close, and until when their page stays away.
    closing: BTreeMap<String, Duration>,
    /// When a limit or a break is next due.
    look_timer: Option<(Duration, RegistrationToken)>,
    /// The window the shell was last told to cover.
    told: Option<u64>,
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
        self.breaks.add(&span, self.tracker.idle + self.tracker.idle / 2);
        if !self.on {
            return;
        }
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

    /// Read today again, and drop what was counted before a "delete all".
    fn read(&mut self) -> History {
        let mut all = kept::load();
        if all.cleared >= self.pending_since && all.cleared > 0 {
            self.pending = History::default();
        }
        let today = local(wall()).0;
        let day = all.days.entry(today.clone()).or_default().clone();
        if day == Day::default() {
            all.days.remove(&today);
        }
        self.base = (today, day);
        all
    }

    /// Today in what is not yet written.
    fn today(&mut self) -> &mut Day {
        if self.pending.days.is_empty() {
            self.pending_since = wall();
        }
        self.pending.days.entry(local(wall()).0).or_default()
    }

    /// Seconds `app` may still be used today. `None` without a limit.
    fn left(&self, app: &str, now: Duration) -> Option<i64> {
        let minutes = *self.limits.get(app)?;
        let today = local(wall()).0;
        let mut day = History::default();
        if self.base.0 == today {
            day.days.insert(today.clone(), self.base.1.clone());
        }
        if let Some(more) = self.pending.days.get(&today) {
            day.merge(&History {
                days: BTreeMap::from([(today.clone(), more.clone())]),
                ..History::default()
            });
        }
        let uncounted = self.tracker.uncounted(app, now);
        day.days
            .entry(today)
            .or_default()
            .left(app, minutes, uncounted)
    }

    /// Whether anything here needs to know what is on screen.
    fn watching(&self) -> bool {
        self.on || self.eyes.is_some() || self.stand.is_some()
    }

    fn write(&mut self, now: Duration) {
        if self.pending.days.is_empty() {
            return;
        }
        let mut all = self.read();
        // Deleted since: nothing is left to add.
        let pending = std::mem::take(&mut self.pending);
        if pending.days.is_empty() {
            return;
        }
        all.merge(&pending);
        all.prune(&local(wall()).0, self.weeks);
        self.written = now;
        let today = local(wall()).0;
        self.base = (today.clone(), all.days.get(&today).cloned().unwrap_or_default());
        if let Err(err) = kept::save(&all) {
            tracing::warn!("cannot keep the time at the screen: {err}");
        }
    }
}

/// Short times for the tests, only where test input is allowed.
fn times(test: bool) -> (Duration, Duration, u64, u64) {
    // Idle, write, eyes and standing, in seconds.
    let set: Vec<u64> = std::env::var("NEXUS_TEST_WELLBEING")
        .ok()
        .filter(|_| test)
        .map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_default();
    let or = |i: usize, usual: u64| set.get(i).copied().unwrap_or(usual);
    (
        Duration::from_secs(or(0, IDLE.as_secs())),
        Duration::from_secs(or(1, WRITE.as_secs())),
        or(2, EYES),
        or(3, STAND),
    )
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
        let watched = self.wellbeing.watching();
        let (idle, _, eyes, stand) = times(self.config.test_input);
        if choice.on != self.wellbeing.on {
            if choice.on {
                self.wellbeing.written = now;
            } else {
                let span = self.wellbeing.tracker.take(now);
                self.wellbeing.keep(span, now);
                self.wellbeing.write(now);
                if let Some(timer) = self.wellbeing.timer.take() {
                    self.handle.remove(timer);
                }
                self.wellbeing_tell(None, "");
            }
            // What was seen before counting began is not kept.
            let span = self.wellbeing.tracker.take(now);
            self.wellbeing.keep(span, now);
            self.wellbeing.on = choice.on;
        }
        self.wellbeing.eyes = choice.break_eyes.then_some(eyes);
        self.wellbeing.stand = choice.break_stand.then_some(stand);
        if !watched && self.wellbeing.watching() {
            self.wellbeing.tracker = Tracker::new(idle, now);
            self.wellbeing.breaks = Breaks {
                last_end: now,
                ..Breaks::default()
            };
        }
        if !self.wellbeing.watching() {
            self.wellbeing_look_at(None);
        }
        self.wellbeing.limits = choice.limits;
        let mut all = self.wellbeing.read();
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
        if !self.wellbeing.watching() {
            return;
        }
        let now = self.now();
        let span = self.wellbeing.tracker.input(now);
        self.wellbeing.keep(span, now);
    }

    /// Take note of what has the focus. Cheap: called after every event.
    pub fn wellbeing_sync(&mut self) {
        if !self.wellbeing.watching() {
            return;
        }
        let now = self.now();
        let window = self
            .focused
            .and_then(|id| self.windows.iter().find(|w| w.id == id))
            .filter(|w| !w.minimized);
        let app = kept::app_key(window.map_or("", |w| w.app_id.as_str()));
        let window = window.map(|w| (w.id, w.surface()));
        let page = self.limit_page();
        if let (Some(page), Some((_, Some(surface)))) = (&page, &window) {
            // The keyboard must not reach the app behind the page.
            let typing = self.keyboard_focus().and_then(|f| f.wl_surface().map(|s| s.into_owned()));
            if typing.as_ref() == Some(surface) {
                self.set_keyboard_focus(Some(Focus::Wayland(page.clone())));
            }
        }
        // Behind the page the app is not being used.
        let counted = if page.is_some() { "" } else { app.as_str() };
        let locked = self.locked;
        let inhibited = self
            .idle_inhibitors
            .iter()
            .any(smithay::utils::IsAlive::alive);
        let unlocked = self.wellbeing.tracker.unlocks(locked);
        let span = self.wellbeing.tracker.set(counted, locked, inhibited, now);
        self.wellbeing.keep(span, now);
        if unlocked && self.wellbeing.on {
            if self.wellbeing.pending.days.is_empty() {
                self.wellbeing.pending_since = wall();
            }
            self.wellbeing.pending.unlocked(&local(wall()).0);
        }
        self.wellbeing_limits(window.map(|w| w.0), &app, now);
        if self.wellbeing.timer.is_none()
            && self.wellbeing.on
            && (self.wellbeing.tracker.counting(now) || !self.wellbeing.pending.days.is_empty())
        {
            let (_, every, ..) = times(self.config.test_input);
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

    /// The surface of the shell's limit page, when it is up.
    fn limit_page(
        &self,
    ) -> Option<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface> {
        self.wellbeing.told?;
        self.screens.iter().find_map(|s| {
            layer_map_for_output(&s.output)
                .layers()
                .find(|l| crate::shell::layer::role(l.namespace()) == PAGE)
                .map(|l| l.wl_surface().clone())
        })
    }

    /// Say when the focused app is near or past its limit.
    fn wellbeing_limits(&mut self, window: Option<u64>, app: &str, now: Duration) {
        let guarded = self.guarded();
        let left = window
            .filter(|_| !guarded && !app.is_empty())
            .and_then(|_| self.wellbeing.left(app, now));
        let closing = self.wellbeing.closing.get(app).copied().filter(|&t| t > now);
        let over = left.is_some_and(|l| l <= 0) && closing.is_none();
        self.wellbeing_tell(window.filter(|_| over), app);
        let mut next = None;
        if let Some(left) = left {
            let counting = self.wellbeing.tracker.counting(now);
            if left <= 0 {
                next = closing;
            } else {
                if left <= SOON
                    && counting
                    && self
                        .wellbeing
                        .warned
                        .insert(format!("{} {app}", local(wall()).0))
                {
                    self.limit_notice(app, left);
                }
                if counting {
                    let wait = if left > SOON { left - SOON } else { left };
                    next = Some(now + Duration::from_secs(wait as u64));
                }
            }
        }
        let rest = self.wellbeing_breaks(now);
        self.wellbeing_look_at(next.into_iter().chain(rest).min());
    }

    /// Remind of a break that is due, and say when the next one is.
    fn wellbeing_breaks(&mut self, now: Duration) -> Option<Duration> {
        if self.guarded() || !self.wellbeing.tracker.counting(now) {
            return None;
        }
        let more = self.wellbeing.tracker.unadded(now);
        let w = &self.wellbeing;
        let (mut wait, stand) = w.breaks.next(more, w.eyes, w.stand)?;
        if wait == 0 {
            self.wellbeing.breaks.reminded(stand, more);
            // Not into a film or a presentation; the next one comes as usual.
            let watching = self.wellbeing.tracker.inhibited
                || self
                    .focused
                    .and_then(|id| self.window(id))
                    .is_some_and(|w| w.fullscreen);
            if !watching {
                self.ipc.broadcast(&nexus_ipc::Event::Break { stand });
            }
            let w = &self.wellbeing;
            wait = w.breaks.next(more, w.eyes, w.stand)?.0;
        }
        Some(now + Duration::from_secs(wait.max(1)))
    }

    fn limit_notice(&mut self, app: &str, left: i64) {
        let name = nexus_launcher::app_of(&nexus_launcher::data_dirs(), app)
            .map_or_else(|| app.to_owned(), |(_, entry)| entry.name);
        let minutes = (left + 59) / 60;
        let unit = if minutes == 1 { "minute" } else { "minutes" };
        self.ipc.broadcast(&nexus_ipc::Event::Notice {
            title: format!("{name}: {minutes} {unit} left"),
            body: "This is the limit you set for today.".into(),
            brief: false,
        });
    }

    fn wellbeing_tell(&mut self, window: Option<u64>, app: &str) {
        if self.wellbeing.told != window {
            self.wellbeing.told = window;
            self.ipc.broadcast(&nexus_ipc::Event::Limit {
                window,
                app: app.to_owned(),
            });
        }
    }

    /// A new listener has to hear of a page that is due.
    pub fn wellbeing_tell_again(&mut self) {
        self.wellbeing.told = None;
    }

    /// Have one timer for the next moment a limit or a break is due.
    fn wellbeing_look_at(&mut self, at: Option<Duration>) {
        if let (Some((set, _)), Some(at)) = (&self.wellbeing.look_timer, at)
            && set.abs_diff(at) < Duration::from_millis(1500)
        {
            return;
        }
        if let Some((_, timer)) = self.wellbeing.look_timer.take() {
            self.handle.remove(timer);
        }
        let Some(at) = at else { return };
        let wait = at.saturating_sub(self.now()).max(Duration::from_millis(200));
        let timer = self.handle.insert_source(
            Timer::from_duration(wait),
            |_, _, state: &mut Nexus| {
                // Looked at again after this dispatch.
                state.wellbeing.look_timer = None;
                TimeoutAction::Drop
            },
        );
        match timer {
            Ok(timer) => self.wellbeing.look_timer = Some((at, timer)),
            Err(err) => tracing::warn!("cannot time a limit or break: {err}"),
        }
    }

    /// "5 more minutes".
    pub fn wellbeing_more(&mut self, app: &str) {
        let now = self.now();
        let Some(left) = self.wellbeing.left(app, now) else {
            return;
        };
        // Five from now, however far past the limit it is.
        let more = (SOON + (-left).max(0)) as u32;
        let date = local(wall()).0;
        self.wellbeing.warned.insert(format!("{date} {app}"));
        let extra = self.wellbeing.today().extra.entry(app.to_owned()).or_default();
        *extra = extra.saturating_add(more);
    }

    /// "Not today".
    pub fn wellbeing_off_today(&mut self, app: &str) {
        if self.wellbeing.limits.contains_key(app) {
            self.wellbeing.today().unlimited.insert(app.to_owned());
        }
    }

    /// "Close": only asked for, as with the window's own button.
    pub fn wellbeing_close(&mut self, id: u64) {
        let Some(app) = self.window(id).map(|w| kept::app_key(&w.app_id)) else {
            return;
        };
        let until = self.now() + CLOSING;
        self.wellbeing.closing.insert(app, until);
        self.close_window(id);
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
    fn reminders_start_again_after_a_rest() {
        let mut b = Breaks::default();
        let long = s(180);
        let next = |b: &Breaks, more| b.next(more, Some(1200), Some(3600));
        b.add(&span(600, 600, "a").unwrap(), long);
        b.add(&span(1100, 500, "b").unwrap(), long);
        assert_eq!(next(&b, 40), Some((60, false)));
        // A short stop rests the eyes, not the legs.
        b.add(&span(1200, 40, "a").unwrap(), long);
        assert_eq!(next(&b, 0), Some((1160, false)));
        assert_eq!(b.next(0, None, Some(3600)), Some((2460, true)));
        // A long one does both.
        b.add(&span(2000, 10, "a").unwrap(), long);
        assert_eq!(b.next(0, None, Some(3600)), Some((3590, true)));
        // Both due together: stand up. And nothing asked, nothing said.
        assert_eq!(b.next(5000, Some(1200), Some(3600)), Some((0, true)));
        assert_eq!(b.next(0, None, None), None);
        b.reminded(true, 30);
        assert_eq!(next(&b, 30), Some((1200, false)));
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
