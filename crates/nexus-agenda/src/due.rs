//! What has to be said between two moments, and when the next thing is.

use crate::{
    clock::Data,
    event::{Alarm, instant},
    store::Agenda,
};
use chrono::{DateTime, Days, Duration, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use std::{path::Path, time::SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Alarm,
    Timer,
    Reminder,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Due {
    pub at: DateTime<Utc>,
    pub kind: Kind,
    pub title: String,
    pub body: String,
    /// The alarm's chosen sound.
    pub sound: String,
    /// Minutes a snooze puts it off; 0 offers none.
    pub snooze: u32,
}

const REMINDER_SNOOZE: u32 = 10;
/// How far a reminder may be from its event.
const MAX_AHEAD_DAYS: u64 = 62;

/// Whether the file was changed after `at`: a reminder that was not there when
/// it was due is not a missed one.
fn newer(path: &Path, at: DateTime<Utc>) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|m| m > SystemTime::from(at))
}

fn time(t: DateTime<Utc>, local: Tz, h24: bool) -> String {
    let f = if h24 { "%H:%M" } else { "%-I:%M %p" };
    t.with_timezone(&local).format(f).to_string()
}

/// Everything due after `after` and not after `until`, earliest first. An
/// alarm that rang several times in that span is said once.
pub fn due(
    clock: &Data,
    agenda: &Agenda,
    after: DateTime<Utc>,
    until: DateTime<Utc>,
    local: Tz,
    h24: bool,
) -> Vec<Due> {
    let mut out = Vec::new();
    for a in &clock.alarms {
        let mut last = None;
        let mut from = after;
        for _ in 0..400 {
            match a.next_after(from, local) {
                Some(at) if at <= until => (last, from) = (Some(at), at),
                _ => break,
            }
        }
        if let Some(at) = last {
            out.push(Due {
                at,
                kind: Kind::Alarm,
                title: if a.label.is_empty() {
                    "Alarm".into()
                } else {
                    a.label.clone()
                },
                body: time(at, local, h24),
                sound: a.sound.clone(),
                snooze: a.snooze,
            });
        }
    }
    for t in &clock.timers {
        let Some(at) = t.ends.and_then(DateTime::from_timestamp_millis) else {
            continue;
        };
        if at > after && at <= until {
            out.push(Due {
                at,
                kind: Kind::Timer,
                title: if t.label.is_empty() {
                    "Time is up".into()
                } else {
                    t.label.clone()
                },
                body: "The timer has ended".into(),
                sound: String::new(),
                snooze: 1,
            });
        }
    }
    // The furthest a reminder is set from its event decides how far to look.
    let reach = agenda
        .series
        .iter()
        .flat_map(|s| s.master.iter().chain(&s.changed))
        .flat_map(|e| e.alarms.iter())
        .map(|a| match a {
            Alarm::FromStart(s) | Alarm::FromEnd(s) => s.unsigned_abs() / 86_400,
            Alarm::At(_) => 0,
        })
        .max()
        .unwrap_or(0)
        .min(MAX_AHEAD_DAYS)
        + 2;
    let day = |t: DateTime<Utc>| t.with_timezone(&local).date_naive();
    let from = day(after).checked_sub_days(Days::new(reach));
    let to = day(until).checked_add_days(Days::new(reach));
    let (Some(from), Some(to)) = (from, to) else {
        return out;
    };
    let mut fixed: Vec<(usize, DateTime<Utc>)> = Vec::new();
    for item in agenda.between(from, to, local) {
        let series = &agenda.series[item.series];
        for alarm in &item.at.event.alarms {
            let at = match alarm {
                Alarm::FromStart(s) => item.at.start + Duration::seconds(*s),
                Alarm::FromEnd(s) => item.at.end + Duration::seconds(*s),
                Alarm::At(at) => {
                    // The same instant for every repeat: once.
                    if fixed.contains(&(item.series, *at)) {
                        continue;
                    }
                    fixed.push((item.series, *at));
                    *at
                }
            };
            if at <= after || at > until || newer(&series.path, at) {
                continue;
            }
            let event = &item.at.event;
            let when = if event.start.all_day() {
                item.at.first_day.format("%a %-d %b").to_string()
            } else if item.at.first_day == day(at) {
                time(item.at.start, local, h24)
            } else {
                format!(
                    "{}, {}",
                    item.at.first_day.format("%a %-d %b"),
                    time(item.at.start, local, h24)
                )
            };
            out.push(Due {
                at,
                kind: Kind::Reminder,
                title: if event.title.is_empty() {
                    "Event".into()
                } else {
                    event.title.clone()
                },
                body: if event.place.is_empty() {
                    when
                } else {
                    format!("{when} · {}", event.place)
                },
                sound: String::new(),
                snooze: REMINDER_SNOOZE,
            });
        }
    }
    out.sort_by(|a, b| (a.at, &a.title).cmp(&(b.at, &b.title)));
    out.dedup();
    out
}

/// The next moment something is due, looking a month ahead.
pub fn next(clock: &Data, agenda: &Agenda, now: DateTime<Utc>, local: Tz) -> DateTime<Utc> {
    let month = instant(local, now.with_timezone(&local).naive_local() + Duration::days(30));
    due(clock, agenda, now, month, local, true)
        .first()
        .map_or(month, |d| d.at)
}

/// The next alarm or running timer to ring, a snoozed one included. Event
/// reminders wake nothing.
pub fn next_ring(
    clock: &Data,
    snoozed: &[Due],
    now: DateTime<Utc>,
    local: Tz,
) -> Option<DateTime<Utc>> {
    let alarms = clock.alarms.iter().filter_map(|a| a.next_after(now, local));
    let timers = clock
        .timers
        .iter()
        .filter_map(|t| DateTime::from_timestamp_millis(t.ends?));
    let again = snoozed
        .iter()
        .filter(|d| d.kind != Kind::Reminder)
        .map(|d| d.at);
    alarms
        .chain(timers)
        .chain(again)
        .filter(|at| *at > now)
        .min()
}

/// How long before an alarm the computer is woken.
pub const LEAD: Duration = Duration::seconds(30);
/// The system takes no wake further off than this (`nexus-system`).
const FURTHEST: Duration = Duration::days(8);

/// When to wake a sleeping computer for what rings at `ring`, in seconds since
/// 1970; 0 for no wake. Close to the ring a last one just before it remains, in
/// case the computer goes to sleep again.
pub fn wake_for(ring: Option<DateTime<Utc>>, now: DateTime<Utc>) -> u64 {
    let Some(ring) = ring else { return 0 };
    let mut wake = ring - LEAD;
    if wake <= now {
        wake = ring - Duration::seconds(3);
    }
    if wake <= now || wake - now > FURTHEST {
        return 0;
    }
    u64::try_from(wake.timestamp()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        clock::{self, Timer},
        store::{self, Draft},
        test_dir,
    };

    #[test]
    fn alarms_timers_and_reminders_in_order() {
        let dir = test_dir("due");
        store::create_calendar(&dir, "Work", "teal").unwrap();
        let local = Tz::Asia__Kolkata;
        // Far ahead, so that the file is older than what it reminds of.
        let day = chrono::NaiveDate::from_ymd_opt(2090, 1, 2).unwrap();
        let mut draft = Draft::new(day.and_hms_opt(10, 0, 0).unwrap());
        draft.title = "Review".into();
        draft.alarms = vec![-600, -86_400];
        draft.rule = Some("FREQ=DAILY;COUNT=3".into());
        store::add(&dir, "Work", &draft, local).unwrap();
        let at = |h, m| instant(local, day.and_hms_opt(h, m, 0).unwrap());
        let data = Data {
            alarms: vec![clock::Alarm {
                hour: 9,
                days: 127,
                on: true,
                since: at(0, 0).timestamp(),
                ..Default::default()
            }],
            timers: vec![Timer {
                ends: Some(at(9, 30).timestamp_millis()),
                ..Default::default()
            }],
            ..Data::default()
        };
        let agenda = Agenda::load(&dir);
        let got: Vec<(Kind, DateTime<Utc>)> = due(&data, &agenda, at(8, 0), at(9, 50), local, true)
            .iter()
            .map(|d| (d.kind, d.at))
            .collect();
        assert_eq!(
            got,
            [(Kind::Alarm, at(9, 0)), (Kind::Timer, at(9, 30)), (Kind::Reminder, at(9, 50))]
        );
        // Nothing twice: the span begins after its first moment.
        assert!(due(&data, &agenda, at(9, 50), at(9, 55), local, true).is_empty());
        assert_eq!(next(&data, &agenda, at(9, 0), local), at(9, 30));
        // A day's notice for tomorrow's repeat.
        assert_eq!(next(&data, &agenda, at(9, 50), local), at(10, 0));
        // Three days off: the daily alarm is said once.
        let late = due(&data, &agenda, at(8, 0), at(8, 0) + Duration::days(3), local, true);
        assert_eq!(late.iter().filter(|d| d.kind == Kind::Alarm).count(), 1);
    }

    #[test]
    fn only_alarms_and_timers_wake_the_computer() {
        let local = Tz::Europe__Berlin;
        let day = |d| chrono::NaiveDate::from_ymd_opt(2027, 3, d).unwrap();
        let at = |d, h, m| instant(local, day(d).and_hms_opt(h, m, 0).unwrap());
        let mut data = Data {
            alarms: vec![clock::Alarm {
                hour: 7,
                days: 127,
                on: true,
                since: at(26, 0, 0).timestamp(),
                ..Default::default()
            }],
            ..Data::default()
        };
        // 28 March 2027 has 23 hours there: the alarm stays at 7 on the wall.
        let night = at(27, 23, 0);
        let ring = next_ring(&data, &[], night, local);
        assert_eq!(ring, Some(at(28, 7, 0)));
        assert_eq!(at(28, 7, 0) - at(27, 7, 0), Duration::hours(23));
        assert_eq!(wake_for(ring, night), at(28, 6, 59).timestamp() as u64 + 30);
        // Snoozed alarms count, snoozed reminders do not.
        let snoozed = |kind| Due {
            at: night + Duration::minutes(5),
            kind,
            title: String::new(),
            body: String::new(),
            sound: String::new(),
            snooze: 5,
        };
        assert_eq!(next_ring(&data, &[snoozed(Kind::Reminder)], night, local), ring);
        assert_eq!(
            next_ring(&data, &[snoozed(Kind::Alarm)], night, local),
            Some(night + Duration::minutes(5))
        );
        data.timers = vec![Timer {
            ends: Some((night + Duration::minutes(1)).timestamp_millis()),
            ..Default::default()
        }];
        assert_eq!(
            next_ring(&data, &[], night, local),
            Some(night + Duration::minutes(1))
        );
        // Off: no wake.
        data.timers.clear();
        data.alarms[0].on = false;
        assert_eq!(wake_for(next_ring(&data, &[], night, local), night), 0);
    }

    #[test]
    fn the_wake_is_a_little_before_the_ring() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let in_s = |s| Some(now + Duration::seconds(s));
        let at = |s: u64| 1_800_000_000 + s;
        assert_eq!(wake_for(in_s(3600), now), at(3570));
        // Too close for the lead: just before.
        assert_eq!(wake_for(in_s(20), now), at(17));
        for none in [None, in_s(2), in_s(-60), in_s(9 * 86_400)] {
            assert_eq!(wake_for(none, now), 0, "{none:?}");
        }
    }
}
