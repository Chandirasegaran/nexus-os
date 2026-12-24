//! Repeat rules (RFC 5545 RRULE) on calendar dates. The time of day and the
//! zone are the start's and are applied by the caller. Dates that do not
//! exist (31 April, 29 February of a common year) are skipped, as the
//! standard says.

use chrono::{Datelike, Days, Months, NaiveDate, NaiveDateTime, Weekday};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Until {
    Date(NaiveDate),
    Utc(NaiveDateTime),
    Local(NaiveDateTime),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: u32,
    pub count: Option<u32>,
    pub until: Option<Until>,
    /// `(0, Monday)` is every Monday; `(-1, Friday)` the last Friday.
    pub by_day: Vec<(i32, Weekday)>,
    pub by_month_day: Vec<i32>,
    pub by_month: Vec<u32>,
    pub by_set_pos: Vec<i32>,
    pub week_start: Weekday,
}

/// No rule is followed further than this many days, weeks, months or years.
const MAX_PERIODS: u32 = 40_000;
/// No more dates than this are ever returned.
const MAX_DATES: usize = 5_000;
const DAYS: [(&str, Weekday); 7] = [
    ("MO", Weekday::Mon),
    ("TU", Weekday::Tue),
    ("WE", Weekday::Wed),
    ("TH", Weekday::Thu),
    ("FR", Weekday::Fri),
    ("SA", Weekday::Sat),
    ("SU", Weekday::Sun),
];

fn day_name(d: Weekday) -> &'static str {
    DAYS[d.num_days_from_monday() as usize].0
}

fn weekday(s: &str) -> Option<Weekday> {
    DAYS.iter().find(|d| d.0 == s).map(|d| d.1)
}

fn numbers<T: std::str::FromStr + PartialOrd + Copy>(s: &str, low: T, high: T) -> Option<Vec<T>> {
    s.split(',')
        .map(|n| {
            let n: T = n.parse().ok()?;
            (n >= low && n <= high).then_some(n)
        })
        .collect()
}

pub fn date_time(s: &str) -> Option<(NaiveDateTime, bool)> {
    let (s, utc) = match s.strip_suffix('Z') {
        Some(s) => (s, true),
        None => (s, false),
    };
    NaiveDateTime::parse_from_str(s, "%Y%m%dT%H%M%S")
        .ok()
        .map(|t| (t, utc))
}

pub fn date(s: &str) -> Option<NaiveDate> {
    (s.len() == 8)
        .then(|| NaiveDate::parse_from_str(s, "%Y%m%d").ok())
        .flatten()
}

impl Rule {
    pub fn new(freq: Freq) -> Self {
        Self {
            freq,
            interval: 1,
            count: None,
            until: None,
            by_day: Vec::new(),
            by_month_day: Vec::new(),
            by_month: Vec::new(),
            by_set_pos: Vec::new(),
            week_start: Weekday::Mon,
        }
    }

    /// `None` for a rule we cannot follow (hourly, week numbers and the like).
    pub fn parse(text: &str) -> Option<Self> {
        let mut rule = Self::new(Freq::Daily);
        let mut freq = None;
        for part in text.trim().split(';').filter(|p| !p.is_empty()) {
            let (key, v) = part.split_once('=')?;
            let v = v.to_ascii_uppercase();
            match key.to_ascii_uppercase().as_str() {
                "FREQ" => {
                    freq = Some(match v.as_str() {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "YEARLY" => Freq::Yearly,
                        _ => return None,
                    });
                }
                "INTERVAL" => rule.interval = v.parse().ok().filter(|n| (1..=10_000).contains(n))?,
                "COUNT" => rule.count = Some(v.parse().ok().filter(|n| *n > 0)?),
                "UNTIL" => {
                    rule.until = Some(match date(&v) {
                        Some(d) => Until::Date(d),
                        None => match date_time(&v)? {
                            (t, true) => Until::Utc(t),
                            (t, false) => Until::Local(t),
                        },
                    });
                }
                "BYDAY" => {
                    for d in v.split(',') {
                        let at = d.len().checked_sub(2)?;
                        let (n, name) = (d.get(..at)?, d.get(at..)?);
                        let n = match n {
                            "" => 0,
                            n => n.parse().ok().filter(|n: &i32| n.abs() <= 53 && *n != 0)?,
                        };
                        rule.by_day.push((n, weekday(name)?));
                    }
                }
                "BYMONTHDAY" => {
                    rule.by_month_day = numbers(&v, -31, 31)?;
                    if rule.by_month_day.contains(&0) {
                        return None;
                    }
                }
                "BYMONTH" => rule.by_month = numbers(&v, 1, 12)?,
                "BYSETPOS" => rule.by_set_pos = numbers(&v, -366, 366)?,
                "WKST" => rule.week_start = weekday(&v)?,
                _ => return None,
            }
        }
        rule.freq = freq?;
        Some(rule)
    }

    fn month_dates(&self, year: i32, month: u32, start: NaiveDate) -> Vec<NaiveDate> {
        let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
            return Vec::new();
        };
        let len = first
            .checked_add_months(Months::new(1))
            .map_or(31, |next| (next - first).num_days() as i32);
        let all = (1..=len).filter_map(|d| NaiveDate::from_ymd_opt(year, month, d as u32));
        if !self.by_month_day.is_empty() {
            return all
                .filter(|d| self.month_day(*d, len) && (self.by_day.is_empty() || self.nth(*d, len)))
                .collect();
        }
        if !self.by_day.is_empty() {
            return all.filter(|d| self.nth(*d, len)).collect();
        }
        NaiveDate::from_ymd_opt(year, month, start.day())
            .into_iter()
            .collect()
    }

    fn month_day(&self, d: NaiveDate, len: i32) -> bool {
        let day = d.day() as i32;
        self.by_month_day
            .iter()
            .any(|n| *n == day || *n == day - len - 1)
    }

    /// Whether `d` is one of BYDAY within its month of `len` days.
    fn nth(&self, d: NaiveDate, len: i32) -> bool {
        let day = d.day() as i32;
        self.by_day.iter().any(|(n, w)| {
            d.weekday() == *w && (*n == 0 || *n == (day - 1) / 7 + 1 || *n == -((len - day) / 7 + 1))
        })
    }

    /// The candidates of period `k`, and the first day of that period.
    fn period(&self, start: NaiveDate, k: u32) -> Option<(NaiveDate, Vec<NaiveDate>)> {
        let step = u64::from(k).checked_mul(u64::from(self.interval))?;
        let month_ok = |d: &NaiveDate| self.by_month.is_empty() || self.by_month.contains(&d.month());
        let (first, mut dates) = match self.freq {
            Freq::Daily => {
                let d = start.checked_add_days(Days::new(step))?;
                let len = days_in_month(d);
                let keep = month_ok(&d)
                    && (self.by_month_day.is_empty() || self.month_day(d, len))
                    && (self.by_day.is_empty() || self.by_day.iter().any(|b| b.1 == d.weekday()));
                (d, if keep { vec![d] } else { Vec::new() })
            }
            Freq::Weekly => {
                let back = (7 + start.weekday().num_days_from_monday()
                    - self.week_start.num_days_from_monday())
                    % 7;
                let week = start
                    .checked_sub_days(Days::new(u64::from(back)))?
                    .checked_add_days(Days::new(step.checked_mul(7)?))?;
                let dates = (0..7)
                    .filter_map(|i| week.checked_add_days(Days::new(i)))
                    .filter(|d| match self.by_day.is_empty() {
                        true => d.weekday() == start.weekday(),
                        false => self.by_day.iter().any(|b| b.1 == d.weekday()),
                    })
                    .filter(month_ok)
                    .collect();
                (week, dates)
            }
            Freq::Monthly => {
                let month = start
                    .with_day(1)?
                    .checked_add_months(Months::new(u32::try_from(step).ok()?))?;
                let dates = if month_ok(&month) {
                    self.month_dates(month.year(), month.month(), start)
                } else {
                    Vec::new()
                };
                (month, dates)
            }
            Freq::Yearly => {
                let year = start.year().checked_add(i32::try_from(step).ok()?)?;
                let first = NaiveDate::from_ymd_opt(year, 1, 1)?;
                let whole_year = self.by_month.is_empty() && self.by_month_day.is_empty();
                let dates = if whole_year && !self.by_day.is_empty() {
                    self.year_days(first)
                } else {
                    let months: Vec<u32> = if !self.by_month.is_empty() {
                        let mut m = self.by_month.clone();
                        m.sort_unstable();
                        m
                    } else if !self.by_month_day.is_empty() {
                        (1..=12).collect()
                    } else {
                        vec![start.month()]
                    };
                    months
                        .iter()
                        .flat_map(|m| self.month_dates(year, *m, start))
                        .collect()
                };
                (first, dates)
            }
        };
        if !self.by_set_pos.is_empty() {
            let n = dates.len() as i32;
            let mut picked: Vec<NaiveDate> = self
                .by_set_pos
                .iter()
                .map(|p| if *p > 0 { p - 1 } else { n + p })
                .filter_map(|i| dates.get(usize::try_from(i).ok()?).copied())
                .collect();
            picked.sort_unstable();
            picked.dedup();
            dates = picked;
        }
        Some((first, dates))
    }

    /// BYDAY of a yearly rule without months counts within the year.
    fn year_days(&self, first: NaiveDate) -> Vec<NaiveDate> {
        let len = if first.leap_year() { 366 } else { 365 };
        first
            .iter_days()
            .take(len)
            .enumerate()
            .filter(|(i, d)| {
                let (i, len) = (*i as i32, len as i32);
                self.by_day.iter().any(|(n, w)| {
                    d.weekday() == *w
                        && (*n == 0 || *n == i / 7 + 1 || *n == -((len - 1 - i) / 7 + 1))
                })
            })
            .map(|(_, d)| d)
            .collect()
    }

    /// The first period worth looking at for dates from `from` on. With a
    /// COUNT every period has to be counted from the start.
    fn skip(&self, start: NaiveDate, from: NaiveDate) -> u32 {
        if self.count.is_some() || from <= start {
            return 0;
        }
        let months = i64::from(from.year() - start.year()) * 12 + i64::from(from.month())
            - i64::from(start.month());
        let periods = match self.freq {
            Freq::Daily => (from - start).num_days(),
            Freq::Weekly => (from - start).num_days() / 7,
            Freq::Monthly => months,
            Freq::Yearly => i64::from(from.year() - start.year()),
        };
        u32::try_from((periods / i64::from(self.interval)).saturating_sub(2)).unwrap_or(0)
    }

    /// The dates from `from` to `to`, both included. The start is always the
    /// first of the series. `allowed` says whether a date is within UNTIL.
    pub fn dates(
        &self,
        start: NaiveDate,
        from: NaiveDate,
        to: NaiveDate,
        allowed: impl Fn(NaiveDate) -> bool,
    ) -> Vec<NaiveDate> {
        let mut out = Vec::new();
        if start > to {
            return out;
        }
        let mut count = 1;
        if start >= from {
            out.push(start);
        }
        let first = self.skip(start, from);
        for k in first..first.saturating_add(MAX_PERIODS) {
            let Some((begin, dates)) = self.period(start, k) else {
                break;
            };
            if begin > to {
                break;
            }
            for d in dates {
                if d <= start {
                    continue;
                }
                count += 1;
                if self.count.is_some_and(|c| count > c) || !allowed(d) || d > to {
                    return out;
                }
                if d >= from {
                    out.push(d);
                    if out.len() >= MAX_DATES {
                        return out;
                    }
                }
            }
        }
        out
    }
}

fn days_in_month(d: NaiveDate) -> i32 {
    let first = d.with_day(1).unwrap_or(d);
    first
        .checked_add_months(Months::new(1))
        .map_or(31, |next| (next - first).num_days() as i32)
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let freq = match self.freq {
            Freq::Daily => "DAILY",
            Freq::Weekly => "WEEKLY",
            Freq::Monthly => "MONTHLY",
            Freq::Yearly => "YEARLY",
        };
        write!(f, "FREQ={freq}")?;
        if self.interval > 1 {
            write!(f, ";INTERVAL={}", self.interval)?;
        }
        if let Some(c) = self.count {
            write!(f, ";COUNT={c}")?;
        }
        match self.until {
            Some(Until::Date(d)) => write!(f, ";UNTIL={}", d.format("%Y%m%d"))?,
            Some(Until::Utc(t)) => write!(f, ";UNTIL={}Z", t.format("%Y%m%dT%H%M%S"))?,
            Some(Until::Local(t)) => write!(f, ";UNTIL={}", t.format("%Y%m%dT%H%M%S"))?,
            None => {}
        }
        let list = |v: Vec<String>| v.join(",");
        if !self.by_month.is_empty() {
            write!(f, ";BYMONTH={}", list(self.by_month.iter().map(u32::to_string).collect()))?;
        }
        if !self.by_month_day.is_empty() {
            let v = self.by_month_day.iter().map(i32::to_string).collect();
            write!(f, ";BYMONTHDAY={}", list(v))?;
        }
        if !self.by_day.is_empty() {
            let v = self
                .by_day
                .iter()
                .map(|(n, d)| match n {
                    0 => day_name(*d).to_owned(),
                    n => format!("{n}{}", day_name(*d)),
                })
                .collect();
            write!(f, ";BYDAY={}", list(v))?;
        }
        if !self.by_set_pos.is_empty() {
            let v = self.by_set_pos.iter().map(i32::to_string).collect();
            write!(f, ";BYSETPOS={}", list(v))?;
        }
        if self.week_start != Weekday::Mon {
            write!(f, ";WKST={}", day_name(self.week_start))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn run(rule: &str, start: NaiveDate, from: NaiveDate, to: NaiveDate) -> Vec<String> {
        let r = Rule::parse(rule).unwrap();
        let until = r.until;
        r.dates(start, from, to, |x| match until {
            Some(Until::Date(u)) => x <= u,
            _ => true,
        })
        .iter()
        .map(|d| d.to_string())
        .collect()
    }

    fn all(rule: &str, start: NaiveDate) -> Vec<String> {
        run(rule, start, start, d(2040, 1, 1))
    }

    #[test]
    fn daily_weekly() {
        let s = d(2026, 1, 1);
        assert_eq!(all("FREQ=DAILY;COUNT=3", s), ["2026-01-01", "2026-01-02", "2026-01-03"]);
        assert_eq!(all("FREQ=DAILY;INTERVAL=10;UNTIL=20260121", s), ["2026-01-01", "2026-01-11", "2026-01-21"]);
        // 1 January 2026 is a Thursday.
        assert_eq!(
            all("FREQ=WEEKLY;BYDAY=TU,TH;COUNT=4", s),
            ["2026-01-01", "2026-01-06", "2026-01-08", "2026-01-13"]
        );
        assert_eq!(all("FREQ=WEEKLY;INTERVAL=2;COUNT=3", s), ["2026-01-01", "2026-01-15", "2026-01-29"]);
    }

    #[test]
    fn week_start_changes_every_other_week() {
        // The example of RFC 5545.
        let s = d(1997, 8, 5);
        assert_eq!(
            all("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO", s),
            ["1997-08-05", "1997-08-10", "1997-08-19", "1997-08-24"]
        );
        assert_eq!(
            all("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU", s),
            ["1997-08-05", "1997-08-17", "1997-08-19", "1997-08-31"]
        );
    }

    #[test]
    fn the_31st_and_29_february_are_skipped_when_absent() {
        assert_eq!(
            all("FREQ=MONTHLY;COUNT=4", d(2026, 1, 31)),
            ["2026-01-31", "2026-03-31", "2026-05-31", "2026-07-31"]
        );
        assert_eq!(
            all("FREQ=YEARLY;COUNT=3", d(2024, 2, 29)),
            ["2024-02-29", "2028-02-29", "2032-02-29"]
        );
        assert_eq!(
            all("FREQ=MONTHLY;BYMONTHDAY=-1;COUNT=3", d(2028, 1, 31)),
            ["2028-01-31", "2028-02-29", "2028-03-31"]
        );
    }

    #[test]
    fn nth_weekdays() {
        assert_eq!(
            all("FREQ=MONTHLY;BYDAY=-1FR;COUNT=3", d(2026, 1, 30)),
            ["2026-01-30", "2026-02-27", "2026-03-27"]
        );
        assert_eq!(
            all("FREQ=MONTHLY;BYDAY=2TU;COUNT=3", d(2026, 1, 13)),
            ["2026-01-13", "2026-02-10", "2026-03-10"]
        );
        // The last working day.
        assert_eq!(
            all("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3", d(2026, 1, 30)),
            ["2026-01-30", "2026-02-27", "2026-03-31"]
        );
        // Friday the 13th.
        assert_eq!(
            all("FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13;COUNT=3", d(2026, 2, 13)),
            ["2026-02-13", "2026-03-13", "2026-11-13"]
        );
        assert_eq!(
            all("FREQ=YEARLY;BYMONTH=11;BYDAY=4TH;COUNT=3", d(2026, 11, 26)),
            ["2026-11-26", "2027-11-25", "2028-11-23"]
        );
        assert_eq!(
            all("FREQ=YEARLY;BYDAY=20MO;COUNT=3", d(1997, 5, 19)),
            ["1997-05-19", "1998-05-18", "1999-05-17"]
        );
    }

    #[test]
    fn a_window_far_from_the_start() {
        let s = d(1900, 1, 1);
        assert_eq!(run("FREQ=DAILY", s, d(2026, 6, 1), d(2026, 6, 2)), ["2026-06-01", "2026-06-02"]);
        assert_eq!(
            run("FREQ=WEEKLY;INTERVAL=3", d(2000, 1, 3), d(2026, 1, 1), d(2026, 1, 31)),
            ["2026-01-19"]
        );
        assert_eq!(run("FREQ=MONTHLY;INTERVAL=5", d(2000, 1, 7), d(2026, 1, 1), d(2026, 12, 31)).len(), 3);
        // A count is counted from the start.
        assert!(run("FREQ=DAILY;COUNT=10", s, d(2026, 6, 1), d(2026, 6, 2)).is_empty());
    }

    #[test]
    fn endless_and_impossible_rules_end() {
        let s = d(2026, 1, 1);
        assert_eq!(run("FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30", s, s, d(9999, 1, 1)), ["2026-01-01"]);
        assert_eq!(run("FREQ=DAILY", s, s, NaiveDate::MAX).len(), MAX_DATES);
        assert_eq!(run("FREQ=DAILY;COUNT=4000000000", s, d(9000, 1, 1), d(9000, 2, 1)).len(), 0);
        assert!(run("FREQ=DAILY", s, d(2025, 1, 1), d(2025, 2, 1)).is_empty());
    }

    #[test]
    fn what_is_not_followed_is_said() {
        for bad in ["FREQ=HOURLY", "FREQ=YEARLY;BYWEEKNO=3", "INTERVAL=2", "FREQ=DAILY;INTERVAL=0", "FREQ=WEEKLY;BYDAY=é", "junk"] {
            assert_eq!(Rule::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn written_as_read() {
        for text in [
            "FREQ=WEEKLY;INTERVAL=2;COUNT=5;BYDAY=MO,FR;WKST=SU",
            "FREQ=MONTHLY;UNTIL=20270101T000000Z;BYDAY=-1SU",
            "FREQ=YEARLY;UNTIL=20300101;BYMONTH=3;BYMONTHDAY=-1;BYSETPOS=1",
        ] {
            assert_eq!(Rule::parse(text).unwrap().to_string(), text);
        }
    }
}
