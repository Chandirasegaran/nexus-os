//! One `VEVENT` in words the program uses, and when its repeats happen.

use crate::{
    ics::{Component, Prop, escape},
    rrule::{Rule, Until, date, date_time},
};
use chrono::{DateTime, Days, Duration, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc};
use chrono_tz::Tz;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Zone {
    /// No zone given: the same time of day wherever the computer is.
    Floating,
    Named(Tz),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum When {
    Date(NaiveDate),
    Time(NaiveDateTime, Zone),
}

/// The instant a wall clock in `tz` shows `t`. A time skipped by a spring
/// forward is read with the offset from before (it moves later by the gap);
/// a time that happens twice is the first of the two.
pub fn instant(tz: Tz, t: NaiveDateTime) -> DateTime<Utc> {
    if let Some(found) = tz.from_local_datetime(&t).earliest() {
        return found.with_timezone(&Utc);
    }
    let before = t - Duration::hours(26);
    let offset = tz
        .from_local_datetime(&before)
        .earliest()
        .map_or(0, |d| d.offset().fix().local_minus_utc());
    Utc.from_utc_datetime(&(t - Duration::seconds(i64::from(offset))))
}

impl When {
    pub fn date(&self) -> NaiveDate {
        match self {
            When::Date(d) => *d,
            When::Time(t, _) => t.date(),
        }
    }

    pub fn all_day(&self) -> bool {
        matches!(self, When::Date(_))
    }

    pub fn utc(&self, local: Tz) -> DateTime<Utc> {
        match *self {
            When::Date(d) => instant(local, d.and_time(Default::default())),
            When::Time(t, Zone::Floating) => instant(local, t),
            When::Time(t, Zone::Named(tz)) => instant(tz, t),
        }
    }

    /// The same time of day and zone on another date.
    pub fn on(&self, day: NaiveDate) -> When {
        match *self {
            When::Date(_) => When::Date(day),
            When::Time(t, z) => When::Time(day.and_time(t.time()), z),
        }
    }

    pub fn prop(&self, name: &str) -> Prop {
        let stamp = |t: NaiveDateTime| t.format("%Y%m%dT%H%M%S").to_string();
        match *self {
            When::Date(d) => Prop {
                name: name.into(),
                params: "VALUE=DATE".into(),
                value: d.format("%Y%m%d").to_string(),
            },
            When::Time(t, Zone::Floating) => Prop::new(name, stamp(t)),
            When::Time(t, Zone::Named(Tz::UTC)) => Prop::new(name, stamp(t) + "Z"),
            When::Time(t, Zone::Named(tz)) => Prop {
                name: name.into(),
                params: format!("TZID={}", tz.name()),
                value: stamp(t),
            },
        }
    }

    /// Every value of a property (EXDATE and RDATE hold lists).
    pub fn parse(p: &Prop) -> Vec<When> {
        let tzid = p.param("TZID");
        // Some writers prefix the zone with a path: the last two or three
        // parts are the name.
        let zone = tzid.as_deref().and_then(|id| {
            let parts: Vec<&str> = id.split('/').collect();
            (0..parts.len()).find_map(|i| parts[i..].join("/").parse::<Tz>().ok())
        });
        p.value
            .split(',')
            .filter_map(|v| {
                let v = v.trim();
                if let Some(d) = date(v) {
                    return Some(When::Date(d));
                }
                let (t, utc) = date_time(v.split('/').next()?)?;
                let zone = if utc {
                    Zone::Named(Tz::UTC)
                } else {
                    zone.map_or(Zone::Floating, Zone::Named)
                };
                Some(When::Time(t, zone))
            })
            .collect()
    }
}

/// `P1DT2H30M`, `-PT15M`, `P2W`.
pub fn duration(text: &str) -> Option<Duration> {
    let (sign, rest) = match text.strip_prefix('-') {
        Some(r) => (-1, r),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let rest = rest.strip_prefix('P')?;
    let (mut total, mut number, mut time) = (0i64, None::<i64>, false);
    for c in rest.chars() {
        match c {
            '0'..='9' => {
                let n = number.unwrap_or(0) * 10 + i64::from(c as u8 - b'0');
                if n > 1_000_000 {
                    return None;
                }
                number = Some(n);
            }
            'T' => time = true,
            unit => {
                let seconds = match (unit, time) {
                    ('W', false) => 604_800,
                    ('D', false) => 86_400,
                    ('H', true) => 3600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
                total += number.take()? * seconds;
            }
        }
    }
    Some(Duration::seconds(sign * total))
}

/// A reminder: seconds from the start (before it when negative), or a time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Alarm {
    FromStart(i64),
    FromEnd(i64),
    At(DateTime<Utc>),
}

fn alarms(c: &Component) -> Vec<Alarm> {
    c.children
        .iter()
        .filter(|a| a.name == "VALARM" && shown(a))
        .filter_map(|a| {
            let t = a.prop("TRIGGER")?;
            if let Some(d) = duration(&t.value) {
                let end = t.param("RELATED").is_some_and(|r| r.eq_ignore_ascii_case("END"));
                let s = d.num_seconds();
                return Some(if end { Alarm::FromEnd(s) } else { Alarm::FromStart(s) });
            }
            let (at, utc) = date_time(&t.value)?;
            utc.then(|| Alarm::At(Utc.from_utc_datetime(&at)))
        })
        .take(10)
        .collect()
}

/// An alarm we can give: a message or a sound, not mail.
fn shown(a: &Component) -> bool {
    a.prop("ACTION")
        .is_none_or(|p| matches!(p.value.to_ascii_uppercase().as_str(), "DISPLAY" | "AUDIO"))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub uid: String,
    pub title: String,
    pub place: String,
    pub notes: String,
    pub colour: Option<String>,
    pub start: When,
    /// How long it lasts; whole days for an all day event.
    pub length: Duration,
    /// The rule as written.
    pub rule: Option<String>,
    pub except: Vec<When>,
    pub extra: Vec<When>,
    pub alarms: Vec<Alarm>,
    /// Set on a changed single repeat: which one it replaces.
    pub replaces: Option<When>,
    pub cancelled: bool,
}

const MAX_LENGTH_DAYS: i64 = 3660;

impl Event {
    pub fn read(c: &Component) -> Option<Self> {
        let text = |n: &str| c.prop(n).map(Prop::text).unwrap_or_default();
        let first = |n: &str| c.prop(n).and_then(|p| When::parse(p).first().copied());
        let start = first("DTSTART")?;
        let mut length = match (first("DTEND"), c.prop("DURATION")) {
            (Some(end), _) => match (start, end) {
                (When::Date(a), When::Date(b)) => b - a,
                _ => end.utc(Tz::UTC) - start.utc(Tz::UTC),
            },
            (None, Some(d)) => duration(&d.value).unwrap_or_default(),
            (None, None) => Duration::zero(),
        };
        if start.all_day() {
            length = Duration::days(length.num_days().max(1));
        }
        length = length.clamp(Duration::zero(), Duration::days(MAX_LENGTH_DAYS));
        let many = |n: &str| c.all(n).flat_map(When::parse).take(2000).collect();
        Some(Event {
            uid: text("UID"),
            title: text("SUMMARY"),
            place: text("LOCATION"),
            notes: text("DESCRIPTION"),
            colour: c.prop("COLOR").map(|p| p.value.to_ascii_lowercase()),
            start,
            length,
            rule: c.prop("RRULE").map(|p| p.value.clone()),
            except: many("EXDATE"),
            extra: many("RDATE"),
            alarms: alarms(c),
            replaces: first("RECURRENCE-ID"),
            cancelled: text("STATUS").eq_ignore_ascii_case("CANCELLED"),
        })
    }

    /// The end as written: the day after the last one for an all day event.
    pub fn end(&self) -> When {
        match self.start {
            When::Date(d) => When::Date(
                d.checked_add_days(Days::new(self.length.num_days().max(1) as u64))
                    .unwrap_or(d),
            ),
            When::Time(t, z) => {
                let utc = self.start.utc(Tz::UTC) + self.length;
                let end = match z {
                    Zone::Floating => t + self.length,
                    Zone::Named(tz) => utc.with_timezone(&tz).naive_local(),
                };
                When::Time(end, z)
            }
        }
    }

    pub fn rule(&self) -> Option<Rule> {
        self.rule.as_deref().and_then(Rule::parse)
    }

    /// The starts of the repeats that can touch the dates `from` to `to`,
    /// exceptions left out.
    pub fn starts(&self, from: NaiveDate, to: NaiveDate) -> Vec<When> {
        // Long events begin before the window; zones move a date by one.
        let back = self.length.num_days().max(0) as u64 + 2;
        let from = from.checked_sub_days(Days::new(back)).unwrap_or(from);
        let to = to.checked_add_days(Days::new(2)).unwrap_or(to);
        let mut out = match self.rule() {
            None => vec![self.start],
            Some(rule) => rule
                .dates(self.start.date(), from, to, |d| {
                    within(rule.until, self.start.on(d))
                })
                .into_iter()
                .map(|d| self.start.on(d))
                .collect(),
        };
        for extra in &self.extra {
            if !out.contains(extra) {
                out.push(*extra);
            }
        }
        out.retain(|w| !self.except.iter().any(|e| same(*e, *w)));
        out
    }
}

fn within(until: Option<Until>, start: When) -> bool {
    match (until, start) {
        (None, _) => true,
        (Some(Until::Date(u)), w) => w.date() <= u,
        (Some(Until::Utc(u)), When::Date(d)) => d <= u.date(),
        (Some(Until::Utc(u)), w @ When::Time(..)) => w.utc(Tz::UTC) <= Utc.from_utc_datetime(&u),
        (Some(Until::Local(u)), When::Date(d)) => d <= u.date(),
        (Some(Until::Local(u)), When::Time(t, _)) => t <= u,
    }
}

/// Whether two writings mean the same repeat.
pub fn same(a: When, b: When) -> bool {
    match (a, b) {
        (When::Time(_, Zone::Named(_)), When::Time(_, Zone::Named(_))) => {
            a.utc(Tz::UTC) == b.utc(Tz::UTC)
        }
        (When::Time(x, _), When::Time(y, _)) => x == y,
        (a, b) => a.date() == b.date(),
    }
}

/// One thing on one day or time, ready to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Occurrence {
    /// Which repeat this is (its start by the rule).
    pub key: When,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    /// The first and last day it is on, here.
    pub first_day: NaiveDate,
    pub last_day: NaiveDate,
    pub event: Event,
    /// Whether it is one of several.
    pub repeats: bool,
}

fn occurrence(event: &Event, key: When, start: When, local: Tz, repeats: bool) -> Occurrence {
    let at = start.utc(local);
    let (end, first_day, last_day) = match start {
        When::Date(d) => {
            let days = event.length.num_days().max(1) as u64;
            let last = d.checked_add_days(Days::new(days - 1)).unwrap_or(d);
            let after = last.succ_opt().unwrap_or(last);
            (When::Date(after).utc(local), d, last)
        }
        When::Time(..) => {
            let end = at + event.length;
            let first = at.with_timezone(&local).date_naive();
            let last = (end - Duration::seconds(1)).max(at).with_timezone(&local);
            (end, first, last.date_naive())
        }
    };
    Occurrence {
        key,
        start: at,
        end,
        first_day,
        last_day,
        event: event.clone(),
        repeats,
    }
}

/// What a series (the main event and its changed repeats) has on the days
/// `from` to `to`, both included, seen from the zone `local`.
pub fn expand(
    master: Option<&Event>,
    changed: &[Event],
    from: NaiveDate,
    to: NaiveDate,
    local: Tz,
) -> Vec<Occurrence> {
    let mut out = Vec::new();
    let touches = |o: &Occurrence| o.last_day >= from && o.first_day <= to;
    if let Some(m) = master.filter(|m| !m.cancelled) {
        let repeats = m.rule.is_some() || !m.extra.is_empty();
        for start in m.starts(from, to) {
            let replaced = changed
                .iter()
                .any(|c| c.replaces.is_some_and(|r| same(r, start)));
            if replaced {
                continue;
            }
            let o = occurrence(m, start, start, local, repeats);
            if touches(&o) {
                out.push(o);
            }
        }
    }
    for c in changed.iter().filter(|c| !c.cancelled) {
        let o = occurrence(c, c.replaces.unwrap_or(c.start), c.start, local, true);
        if touches(&o) {
            out.push(o);
        }
    }
    out
}

/// Text for a property, escaped.
pub fn text_prop(name: &str, text: &str) -> Prop {
    Prop::new(name, escape(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ics::parse;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn events(body: &str) -> Vec<Event> {
        let c = parse(&format!("BEGIN:VCALENDAR\n{body}\nEND:VCALENDAR")).unwrap();
        c.children.iter().filter_map(Event::read).collect()
    }

    fn ev(lines: &str) -> Event {
        events(&format!("BEGIN:VEVENT\nUID:x\n{lines}\nEND:VEVENT")).remove(0)
    }

    /// The UTC starts of a series between two days.
    fn starts(e: &Event, from: NaiveDate, to: NaiveDate, local: Tz) -> Vec<String> {
        expand(Some(e), &[], from, to, local)
            .iter()
            .map(|o| o.start.format("%d %H:%M").to_string())
            .collect()
    }

    #[test]
    fn a_nine_o_clock_meeting_stays_at_nine_over_daylight_saving() {
        let e = ev("DTSTART;TZID=Europe/London:20260327T090000\nDTEND;TZID=Europe/London:20260327T100000\nRRULE:FREQ=DAILY;COUNT=4");
        // Clocks went forward on 29 March.
        assert_eq!(
            starts(&e, d(2026, 3, 27), d(2026, 3, 31), Tz::UTC),
            ["27 09:00", "28 09:00", "29 08:00", "30 08:00"]
        );
        // Seen from India, which has no daylight saving.
        let o = expand(Some(&e), &[], d(2026, 3, 30), d(2026, 3, 30), Tz::Asia__Kolkata);
        assert_eq!(o[0].start.with_timezone(&Tz::Asia__Kolkata).format("%H:%M").to_string(), "13:30");
        assert_eq!(o[0].end - o[0].start, Duration::hours(1));
    }

    #[test]
    fn skipped_and_doubled_times() {
        let tz = Tz::America__New_York;
        let at = |m, day, h, min| instant(tz, d(2026, m, day).and_hms_opt(h, min, 0).unwrap()).format("%H:%M").to_string();
        // 02:30 does not exist on 8 March: it is read as 03:30 EDT.
        assert_eq!(at(3, 8, 2, 30), "07:30");
        // 01:30 happens twice on 1 November: the first one.
        assert_eq!(at(11, 1, 1, 30), "05:30");
    }

    #[test]
    fn floating_time_follows_the_computer() {
        let e = ev("DTSTART:20261201T090000");
        assert_eq!(starts(&e, d(2026, 12, 1), d(2026, 12, 1), Tz::Asia__Kolkata), ["01 03:30"]);
        assert_eq!(starts(&e, d(2026, 12, 1), d(2026, 12, 1), Tz::UTC), ["01 09:00"]);
    }

    #[test]
    fn all_day_and_over_midnight() {
        let e = ev("DTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261227");
        let o = &expand(Some(&e), &[], d(2026, 12, 26), d(2026, 12, 31), Tz::Asia__Kolkata)[0];
        assert_eq!((o.first_day, o.last_day), (d(2026, 12, 24), d(2026, 12, 26)));
        let e = ev("DTSTART:20261224T230000\nDURATION:PT2H");
        let o = &expand(Some(&e), &[], d(2026, 12, 25), d(2026, 12, 25), Tz::UTC)[0];
        assert_eq!((o.first_day, o.last_day), (d(2026, 12, 24), d(2026, 12, 25)));
        // Ending on midnight does not spill into the next day.
        let e = ev("DTSTART:20261224T220000\nDTEND:20261225T000000");
        assert!(expand(Some(&e), &[], d(2026, 12, 25), d(2026, 12, 25), Tz::UTC).is_empty());
    }

    #[test]
    fn exceptions_extra_and_changed_repeats() {
        let all = events("BEGIN:VEVENT\nUID:x\nDTSTART;TZID=Asia/Kolkata:20261201T100000\nRRULE:FREQ=DAILY;COUNT=5\nEXDATE;TZID=Asia/Kolkata:20261202T100000\nRDATE:20261220T043000Z\nEND:VEVENT\nBEGIN:VEVENT\nUID:x\nRECURRENCE-ID:20261203T043000Z\nDTSTART;TZID=Asia/Kolkata:20261210T180000\nSUMMARY:moved\nEND:VEVENT\nBEGIN:VEVENT\nUID:x\nRECURRENCE-ID;TZID=Asia/Kolkata:20261204T100000\nDTSTART;TZID=Asia/Kolkata:20261204T100000\nSTATUS:CANCELLED\nEND:VEVENT");
        let mut o = expand(Some(&all[0]), &all[1..], d(2026, 12, 1), d(2026, 12, 31), Tz::Asia__Kolkata);
        o.sort_by_key(|o| o.start);
        let days: Vec<u32> = o.iter().map(|o| chrono::Datelike::day(&o.first_day)).collect();
        assert_eq!(days, [1, 5, 10, 20]);
        assert_eq!(o[2].event.title, "moved");
        // The window of only the new day still finds the moved one.
        assert_eq!(expand(Some(&all[0]), &all[1..], d(2026, 12, 10), d(2026, 12, 10), Tz::Asia__Kolkata).len(), 1);
    }

    #[test]
    fn until_in_utc_is_an_instant() {
        let e = ev("DTSTART;TZID=Asia/Kolkata:20261201T100000\nRRULE:FREQ=DAILY;UNTIL=20261203T043000Z");
        assert_eq!(starts(&e, d(2026, 12, 1), d(2026, 12, 31), Tz::UTC).len(), 3);
        let e = ev("DTSTART;TZID=Asia/Kolkata:20261201T100000\nRRULE:FREQ=DAILY;UNTIL=20261203T042959Z");
        assert_eq!(starts(&e, d(2026, 12, 1), d(2026, 12, 31), Tz::UTC).len(), 2);
    }

    #[test]
    fn a_rule_we_cannot_follow_shows_the_first_only() {
        let e = ev("DTSTART:20261201T100000\nRRULE:FREQ=HOURLY");
        assert_eq!(starts(&e, d(2026, 12, 1), d(2026, 12, 31), Tz::UTC).len(), 1);
    }

    #[test]
    fn durations_and_alarms() {
        assert_eq!(duration("-PT15M"), Some(Duration::minutes(-15)));
        assert_eq!(duration("P1DT2H"), Some(Duration::hours(26)));
        assert_eq!(duration("P2W"), Some(Duration::days(14)));
        assert_eq!(duration("PT"), Some(Duration::zero()));
        assert_eq!(duration("15M"), None);
        let e = ev("DTSTART:20261201T100000\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT10M\nEND:VALARM\nBEGIN:VALARM\nACTION:EMAIL\nTRIGGER:-PT5M\nEND:VALARM\nBEGIN:VALARM\nTRIGGER;RELATED=END:PT0S\nEND:VALARM");
        assert_eq!(e.alarms, [Alarm::FromStart(-600), Alarm::FromEnd(0)]);
    }
}
