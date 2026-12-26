//! Digital wellbeing: the choices in `[wellbeing]` and what is counted, in
//! `wellbeing.toml` in the person's own data folder (mode 600). Only app
//! names and times are ever kept, never a window title or an address. The
//! window manager counts; Settings reads and deletes.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
};

/// How long history may be kept.
pub const KEEP_WEEKS: [u32; 3] = [1, 4, 12];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wellbeing {
    /// Count time at the screen. Off until the person turns it on.
    pub on: bool,
    pub keep_weeks: u32,
    /// Minutes a day of each app that has a limit.
    pub limits: BTreeMap<String, u32>,
    /// Focus runs until this time, seconds since 1970; 0 when off.
    pub focus_until: i64,
    /// Apps whose messages are held back while focus runs.
    pub focus_hide: Vec<String>,
    /// "Look away" every 20 minutes of use.
    pub break_eyes: bool,
    /// "Stand up" every hour of use.
    pub break_stand: bool,
    /// Night light and do not disturb between two times of the day.
    pub evening: bool,
    /// `HH:MM`.
    pub evening_from: String,
    pub evening_to: String,
    /// The screens turn grey too, at the evening's times.
    pub evening_grey: bool,
}

impl Default for Wellbeing {
    fn default() -> Self {
        Self {
            on: false,
            keep_weeks: 4,
            limits: BTreeMap::new(),
            focus_until: 0,
            focus_hide: Vec::new(),
            break_eyes: false,
            break_stand: false,
            evening: false,
            evening_from: "22:00".into(),
            evening_to: "07:00".into(),
            evening_grey: false,
        }
    }
}

impl Wellbeing {
    /// Seconds of focus left at `now`. None runs longer than a day, so that a
    /// clock set back cannot keep it on.
    pub fn focus_left(&self, now: i64) -> Option<u32> {
        let left = self.focus_until.checked_sub(now)?;
        (1..=86_400).contains(&left).then_some(left as u32)
    }

    /// Whether it is evening at `now`, minutes after midnight.
    pub fn evening_at(&self, now: u32) -> bool {
        let at = crate::minutes_of;
        self.evening
            && at(&self.evening_from)
                .zip(at(&self.evening_to))
                .is_some_and(|(from, to)| crate::between(from, to, now))
    }

    /// Whether the screens are grey at `now`: only ever with the evening.
    pub fn grey_at(&self, now: u32) -> bool {
        self.evening_grey && self.evening_at(now)
    }

    pub fn weeks(&self) -> u32 {
        self.keep_weeks.clamp(1, KEEP_WEEKS[KEEP_WEEKS.len() - 1])
    }
}

/// One day of the computer's local calendar. All times are seconds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    pub unlocks: u32,
    /// Time at the screen in each of the 24 hours.
    pub hours: Vec<u32>,
    /// Time of each app, by the name its windows give.
    pub apps: BTreeMap<String, u32>,
    /// Time given on top of an app's limit on this day.
    pub extra: BTreeMap<String, u32>,
    /// Apps whose limit is off for this day.
    pub unlimited: BTreeSet<String>,
}

impl Day {
    pub fn total(&self) -> u32 {
        self.hours.iter().fold(0, |a, &b| a.saturating_add(b))
    }

    fn hour(&mut self, hour: usize, seconds: u32) {
        self.hours.resize(24, 0);
        let h = &mut self.hours[hour.min(23)];
        *h = h.saturating_add(seconds);
    }

    /// Seconds `app` may still be used on this day under a limit of
    /// `minutes`, `more` being used and not yet noted here. `None` when the
    /// limit is off for the day.
    pub fn left(&self, app: &str, minutes: u32, more: u32) -> Option<i64> {
        if self.unlimited.contains(app) {
            return None;
        }
        let of = |map: &BTreeMap<String, u32>| i64::from(map.get(app).copied().unwrap_or(0));
        Some(i64::from(minutes) * 60 + of(&self.extra) - of(&self.apps) - i64::from(more))
    }

    fn app(&mut self, app: &str, seconds: u32) {
        let a = self.apps.entry(app.to_owned()).or_default();
        *a = a.saturating_add(seconds);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// When everything was last deleted, seconds since 1970. What was counted
    /// before that and not yet written must not come back.
    pub cleared: i64,
    /// By date, `YYYY-MM-DD`.
    pub days: BTreeMap<String, Day>,
}

impl History {
    pub fn add(&mut self, date: &str, hour: usize, app: &str, seconds: u32) {
        let day = self.days.entry(date.to_owned()).or_default();
        day.hour(hour, seconds);
        if !app.is_empty() {
            day.app(app, seconds);
        }
    }

    pub fn unlocked(&mut self, date: &str) {
        let day = self.days.entry(date.to_owned()).or_default();
        day.unlocks = day.unlocks.saturating_add(1);
    }

    pub fn merge(&mut self, more: &History) {
        for (date, add) in &more.days {
            let day = self.days.entry(date.clone()).or_default();
            day.unlocks = day.unlocks.saturating_add(add.unlocks);
            for (hour, &s) in add.hours.iter().enumerate() {
                day.hour(hour, s);
            }
            for (app, &s) in &add.apps {
                day.app(app, s);
            }
            for (app, &s) in &add.extra {
                let e = day.extra.entry(app.clone()).or_default();
                *e = e.saturating_add(s);
            }
            day.unlimited.extend(add.unlimited.iter().cloned());
        }
    }

    /// Forget days older than `weeks` weeks, `today` counting as one of them.
    pub fn prune(&mut self, today: &str, weeks: u32) {
        let Some(today) = day_number(today) else {
            return;
        };
        let oldest = today - i64::from(weeks) * 7 + 1;
        self.days
            .retain(|date, _| day_number(date).is_some_and(|d| d >= oldest));
    }
}

/// The name an app is counted under. A browser's "web app" windows name the
/// site in their id, so those count as the browser alone.
pub fn app_key(app_id: &str) -> String {
    let id: String = app_id.chars().filter(|c| !c.is_control()).take(100).collect();
    let low = id.to_lowercase();
    if low.starts_with("firefox") || low.starts_with("org.mozilla.firefox") {
        return "firefox".into();
    }
    for browser in [
        "google-chrome",
        "chromium",
        "chrome",
        "brave",
        "msedge",
        "microsoft-edge",
        "vivaldi",
    ] {
        if low
            .strip_prefix(browser)
            .is_some_and(|rest| rest.starts_with('-'))
        {
            return browser.into();
        }
    }
    // Anything that still looks like an address is not kept.
    if id.contains("://") || id.contains('/') {
        return String::new();
    }
    id
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` date.
pub fn day_number(date: &str) -> Option<i64> {
    let mut parts = date.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

/// The date of a day number.
pub fn date_of(day: i64) -> String {
    let z = day + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `Mon`, `Tue`, and so on.
pub fn weekday(day: i64) -> &'static str {
    // 1970-01-01 was a Thursday.
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}

/// A time as people say it.
pub fn words(seconds: u32) -> String {
    match (seconds / 3600, seconds % 3600 / 60) {
        (0, 0) if seconds > 0 => "Under a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

pub fn path() -> Option<PathBuf> {
    Some(crate::data_dir()?.join("wellbeing.toml"))
}

/// What is kept. A missing or damaged file is an empty history.
pub fn load() -> History {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save(history: &History) -> io::Result<()> {
    let path = path().ok_or(io::ErrorKind::NotFound)?;
    let text = toml::to_string(history).map_err(io::Error::other)?;
    crate::write_atomic(&path, text.as_bytes())
}

/// Delete everything that was counted.
pub fn forget() -> io::Result<()> {
    save(&History {
        cleared: crate::used::now(),
        ..History::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counted_merged_and_forgotten_when_old() {
        let mut a = History::default();
        a.add("2026-12-25", 9, "firefox", 60);
        a.add("2026-12-25", 10, "", 30);
        a.unlocked("2026-12-25");
        a.add("2026-11-27", 1, "old", 5);
        a.add("2026-11-28", 1, "kept", 5);
        let mut b = History::default();
        b.add("2026-12-25", 9, "firefox", 40);
        b.unlocked("2026-12-25");
        a.merge(&b);
        let day = &a.days["2026-12-25"];
        assert_eq!((day.total(), day.hours[9], day.unlocks), (130, 100, 2));
        assert_eq!(day.apps["firefox"], 100);
        assert_eq!(day.apps.len(), 1);
        a.prune("2026-12-25", 4);
        assert!(!a.days.contains_key("2026-11-27"));
        assert!(a.days.contains_key("2026-11-28"));
        let back: History = toml::from_str(&toml::to_string(&a).unwrap()).unwrap();
        assert_eq!(back, a);
    }

    #[test]
    fn focus_ends_and_never_outlasts_a_day() {
        let w = Wellbeing {
            focus_until: 1000,
            ..Wellbeing::default()
        };
        assert_eq!(w.focus_left(900), Some(100));
        assert_eq!(w.focus_left(1000), None);
        assert_eq!(w.focus_left(-100_000), None);
    }

    #[test]
    fn the_evening_crosses_midnight_only_when_on() {
        let mut w = Wellbeing::default();
        assert!(!w.evening_at(23 * 60));
        w.evening = true;
        assert!(w.evening_at(22 * 60) && w.evening_at(3 * 60));
        assert!(!w.evening_at(7 * 60) && !w.evening_at(12 * 60));
    }

    #[test]
    fn what_is_left_of_a_limit() {
        let mut h = History::default();
        h.add("2026-12-25", 9, "a", 500);
        assert_eq!(h.days["2026-12-25"].left("a", 10, 40), Some(60));
        let mut more = History::default();
        more.days.entry("2026-12-25".into()).or_default().extra.insert("a".into(), 300);
        h.merge(&more);
        assert_eq!(h.days["2026-12-25"].left("a", 10, 400), Some(0));
        more.days.get_mut("2026-12-25").unwrap().unlimited.insert("a".into());
        h.merge(&more);
        assert_eq!(h.days["2026-12-25"].left("a", 10, 0), None);
        assert_eq!(h.days["2026-12-25"].left("b", 1, 0), Some(60));
        let back: History = toml::from_str(&toml::to_string(&h).unwrap()).unwrap();
        assert_eq!(back, h);
    }

    #[test]
    fn no_address_is_ever_a_name() {
        assert_eq!(app_key("firefox"), "firefox");
        assert_eq!(app_key("firefox_firefox"), "firefox");
        assert_eq!(app_key("chrome-mail.example.com__-Default"), "chrome");
        assert_eq!(app_key("chromium-example.com__a-Profile_1"), "chromium");
        assert_eq!(app_key("https://example.com/x"), "");
        assert_eq!(app_key("org.nexusos.Files"), "org.nexusos.Files");
    }

    #[test]
    fn dates_and_words() {
        assert_eq!(day_number("1970-01-01"), Some(0));
        for date in ["2026-12-31", "2027-01-01", "2028-02-29", "2028-03-01"] {
            assert_eq!(date_of(day_number(date).unwrap()), date);
        }
        assert_eq!(weekday(day_number("2026-12-25").unwrap()), "Fri");
        assert_eq!(words(3900), "1 h 5 min");
        assert_eq!(words(20), "Under a minute");
        assert_eq!(words(0), "0 min");
        assert_eq!(day_number("nonsense"), None);
    }
}
