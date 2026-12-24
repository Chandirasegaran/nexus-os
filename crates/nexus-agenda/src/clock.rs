//! What the Clock keeps: places, alarms, timers and the stopwatch.

use crate::event::instant;
use chrono::{DateTime, Datelike, Days, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    pub zone: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Alarm {
    pub id: u64,
    pub hour: u8,
    pub minute: u8,
    /// Bit 0 is Monday; none set means once.
    pub days: u8,
    pub label: String,
    /// A sound of the theme; empty for the usual one.
    pub sound: String,
    /// Minutes; 0 offers no snooze.
    pub snooze: u32,
    pub on: bool,
    /// When it was last switched on or changed, seconds since 1970.
    pub since: i64,
}

impl Alarm {
    /// The first ring after `after`. One that rings once has only the first
    /// time after it was switched on.
    pub fn next_after(&self, after: DateTime<Utc>, local: Tz) -> Option<DateTime<Utc>> {
        if !self.on || self.hour > 23 || self.minute > 59 {
            return None;
        }
        let since = DateTime::from_timestamp(self.since, 0)?;
        let from = if self.days == 0 {
            since
        } else {
            after.max(since)
        };
        let day = from.with_timezone(&local).date_naive();
        (0..10).find_map(|n| {
            let day = day.checked_add_days(Days::new(n))?;
            if self.days != 0 && self.days & (1 << day.weekday().num_days_from_monday()) == 0 {
                return None;
            }
            let at = instant(local, day.and_hms_opt(self.hour.into(), self.minute.into(), 0)?);
            (at > from).then_some(at)
        })
        .filter(|at| *at > after)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Timer {
    pub id: u64,
    pub label: String,
    pub seconds: u64,
    /// While running: when it ends, milliseconds since 1970.
    pub ends: Option<i64>,
    /// While paused: what is left, in milliseconds.
    pub left: Option<u64>,
}

impl Timer {
    pub fn left_ms(&self, now: i64) -> u64 {
        match (self.ends, self.left) {
            (Some(end), _) => u64::try_from(end - now).unwrap_or(0),
            (None, Some(left)) => left,
            (None, None) => self.seconds * 1000,
        }
    }

    pub fn running(&self, now: i64) -> bool {
        self.ends.is_some_and(|e| e > now)
    }

    pub fn done(&self, now: i64) -> bool {
        self.ends.is_some_and(|e| e <= now)
    }

    pub fn start(&mut self, now: i64) {
        let left = if self.done(now) {
            self.seconds * 1000
        } else {
            self.left_ms(now)
        };
        self.ends = Some(now.saturating_add(left as i64));
        self.left = None;
    }

    pub fn pause(&mut self, now: i64) {
        self.left = Some(self.left_ms(now));
        self.ends = None;
    }

    pub fn reset(&mut self) {
        self.ends = None;
        self.left = None;
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Stopwatch {
    /// While running: when it was last started, milliseconds since 1970.
    pub started: Option<i64>,
    /// Time counted before that.
    pub before: u64,
    /// The total at each lap.
    pub laps: Vec<u64>,
}

impl Stopwatch {
    pub fn total(&self, now: i64) -> u64 {
        self.before + self.started.map_or(0, |s| u64::try_from(now - s).unwrap_or(0))
    }

    pub fn toggle(&mut self, now: i64) {
        match self.started {
            Some(_) => {
                self.before = self.total(now);
                self.started = None;
            }
            None => self.started = Some(now),
        }
    }

    pub fn lap(&mut self, now: i64) {
        if self.started.is_some() && self.laps.len() < 999 {
            self.laps.push(self.total(now));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Data {
    pub places: Vec<Place>,
    pub alarms: Vec<Alarm>,
    pub timers: Vec<Timer>,
    pub watch: Stopwatch,
}

impl Data {
    pub fn next_id(&self) -> u64 {
        let used = self.alarms.iter().map(|a| a.id);
        used.chain(self.timers.iter().map(|t| t.id))
            .max()
            .unwrap_or(0)
            + 1
    }
}

/// `$XDG_DATA_HOME/nexus/clock`.
pub fn dir() -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join("clock"))
}

/// A missing file is an empty clock; a damaged one is an error, so that it is
/// not written over.
pub fn load() -> io::Result<Data> {
    let path = dir().ok_or(io::ErrorKind::NotFound)?.join("clock.json");
    match std::fs::read(&path) {
        Ok(bytes) if bytes.len() < 1_000_000 => {
            serde_json::from_slice(&bytes).map_err(io::Error::other)
        }
        Ok(_) => Err(io::Error::other("too large")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Data::default()),
        Err(e) => Err(e),
    }
}

pub fn save(data: &Data) -> io::Result<()> {
    let path = dir().ok_or(io::ErrorKind::NotFound)?.join("clock.json");
    let bytes = serde_json::to_vec_pretty(data).map_err(io::Error::other)?;
    nexus_config::write_atomic(&path, &bytes)
}

/// Cities people ask for that the zone list names otherwise.
const ALIASES: &[(&str, &str)] = &[
    ("Mumbai", "Asia/Kolkata"),
    ("New Delhi", "Asia/Kolkata"),
    ("Chennai", "Asia/Kolkata"),
    ("Bengaluru", "Asia/Kolkata"),
    ("Hyderabad", "Asia/Kolkata"),
    ("Pune", "Asia/Kolkata"),
    ("Ahmedabad", "Asia/Kolkata"),
    ("Coimbatore", "Asia/Kolkata"),
    ("Madurai", "Asia/Kolkata"),
    ("Beijing", "Asia/Shanghai"),
    ("Abu Dhabi", "Asia/Dubai"),
    ("Osaka", "Asia/Tokyo"),
    ("San Francisco", "America/Los_Angeles"),
    ("Seattle", "America/Los_Angeles"),
    ("Washington", "America/New_York"),
    ("Boston", "America/New_York"),
    ("Houston", "America/Chicago"),
    ("Montreal", "America/Toronto"),
    ("Munich", "Europe/Berlin"),
    ("Geneva", "Europe/Zurich"),
];

/// Cities whose name holds `query`, those that begin with it first.
pub fn find_city(query: &str) -> Vec<Place> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let zones = chrono_tz::TZ_VARIANTS.iter().filter_map(|z| {
        let (area, city) = z.name().rsplit_once('/')?;
        (!area.starts_with("Etc")).then(|| Place {
            name: city.replace('_', " "),
            zone: z.name().into(),
        })
    });
    let aliases = ALIASES.iter().map(|(name, zone)| Place {
        name: (*name).into(),
        zone: (*zone).into(),
    });
    let mut found: Vec<Place> = aliases
        .chain(zones)
        .filter(|p| p.name.to_lowercase().contains(&q))
        .collect();
    found.sort_by_key(|p| (!p.name.to_lowercase().starts_with(&q), p.name.clone()));
    found.dedup_by(|a, b| a.name == b.name);
    found.truncate(30);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn utc(d: u32, h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, d, h, m, 0).unwrap()
    }

    fn alarm(days: u8, since: DateTime<Utc>) -> Alarm {
        Alarm {
            hour: 7,
            days,
            on: true,
            since: since.timestamp(),
            ..Alarm::default()
        }
    }

    #[test]
    fn once_rings_once() {
        let a = alarm(0, utc(24, 8, 0));
        assert_eq!(a.next_after(utc(24, 8, 0), Tz::UTC), Some(utc(25, 7, 0)));
        assert_eq!(a.next_after(utc(25, 7, 0), Tz::UTC), None);
        assert_eq!(a.next_after(utc(30, 0, 0), Tz::UTC), None);
    }

    #[test]
    fn on_chosen_days_and_across_daylight_saving() {
        // Mondays and Fridays; 24 December 2026 is a Thursday.
        let a = alarm(0b1_0001, utc(24, 8, 0));
        assert_eq!(a.next_after(utc(24, 8, 0), Tz::UTC), Some(utc(25, 7, 0)));
        assert_eq!(a.next_after(utc(25, 7, 0), Tz::UTC), Some(utc(28, 7, 0)));
        // 02:30 on the night the clocks skip it still rings, an hour on.
        let mut night = alarm(127, Utc.with_ymd_and_hms(2026, 3, 1, 0, 0, 0).unwrap());
        (night.hour, night.minute) = (2, 30);
        let before = Utc.with_ymd_and_hms(2026, 3, 8, 0, 0, 0).unwrap();
        assert_eq!(
            night.next_after(before, Tz::America__New_York),
            Some(Utc.with_ymd_and_hms(2026, 3, 8, 7, 30, 0).unwrap())
        );
    }

    #[test]
    fn timers_and_stopwatch_count_by_the_clock() {
        let mut t = Timer {
            seconds: 60,
            ..Timer::default()
        };
        t.start(1000);
        assert_eq!(t.left_ms(11_000), 50_000);
        t.pause(11_000);
        assert_eq!(t.left_ms(99_000), 50_000);
        t.start(100_000);
        assert!(t.done(150_000));
        let mut w = Stopwatch::default();
        w.toggle(0);
        w.lap(500);
        w.toggle(900);
        w.toggle(2000);
        assert_eq!((w.total(2100), w.laps), (1000, vec![500]));
    }

    #[test]
    fn cities_are_found() {
        assert_eq!(find_city("kolk")[0].zone, "Asia/Kolkata");
        assert_eq!(find_city("chennai")[0].zone, "Asia/Kolkata");
        assert_eq!(find_city("new y")[0].name, "New York");
        assert!(find_city(" ").is_empty());
        for (_, zone) in ALIASES {
            assert!(zone.parse::<Tz>().is_ok(), "{zone}");
        }
    }
}
