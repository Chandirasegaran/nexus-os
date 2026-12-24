//! "Lunch 1 pm tomorrow" into a new event. Words that are not a date, a time,
//! a length or a repeat are the title; "@ place" is the place.

use crate::store::Draft;
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Weekday};

fn weekday(w: &str) -> Option<Weekday> {
    let days = [
        ("mon", "monday"),
        ("tue", "tuesday"),
        ("wed", "wednesday"),
        ("thu", "thursday"),
        ("fri", "friday"),
        ("sat", "saturday"),
        ("sun", "sunday"),
    ];
    let at = days.iter().position(|d| w == d.1 || (w == d.0 && w != "sun" && w != "sat"))?;
    Weekday::try_from(at as u8).ok()
}

fn month(w: &str) -> Option<u32> {
    let all = [
        "january", "february", "march", "april", "may", "june", "july", "august", "september",
        "october", "november", "december",
    ];
    let at = all
        .iter()
        .position(|m| w == *m || (w.len() >= 3 && w.len() <= 4 && m.starts_with(w)))?;
    Some(at as u32 + 1)
}

fn day_number(w: &str) -> Option<u32> {
    let w = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|s| w.strip_suffix(s))
        .unwrap_or(w);
    w.parse().ok().filter(|d| (1..=31).contains(d))
}

/// `13:30`, `1pm`, `1:30pm`; a bare hour only when `bare`. The second value
/// says whether am or pm was written.
fn time(w: &str, bare: bool) -> Option<(NaiveTime, Option<bool>)> {
    let (w, half) = match (w.strip_suffix("am"), w.strip_suffix("pm")) {
        (Some(w), _) => (w, Some(false)),
        (_, Some(w)) => (w, Some(true)),
        _ => (w, None),
    };
    let (h, m) = match w.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h, m.parse().ok()?),
        Some(_) => return None,
        None if half.is_some() || bare => (w, 0),
        None => return None,
    };
    if h.is_empty() || h.len() > 2 {
        return None;
    }
    let mut h: u32 = h.parse().ok()?;
    if let Some(pm) = half {
        if h == 0 || h > 12 {
            return None;
        }
        h = h % 12 + if pm { 12 } else { 0 };
    }
    Some((NaiveTime::from_hms_opt(h, m, 0)?, half))
}

/// A day of a month, this year or, when that is long gone, the next.
fn coming(today: NaiveDate, m: u32, d: u32) -> Option<NaiveDate> {
    (0..9).find_map(|n| {
        NaiveDate::from_ymd_opt(today.year() + n, m, d).filter(|x| *x >= today)
    })
}

fn unit(w: &str) -> Option<i64> {
    match w {
        "m" | "min" | "mins" | "minute" | "minutes" => Some(1),
        "h" | "hr" | "hrs" | "hour" | "hours" => Some(60),
        _ => None,
    }
}

/// A time as typed into a field: `14:00`, `2 pm`, `14`.
pub fn clock_time(text: &str) -> Option<NaiveTime> {
    let w: String = text.split_whitespace().collect::<String>().to_ascii_lowercase();
    time(&w, true).map(|t| t.0)
}

/// A date as typed into a field: `2026-12-24`, `24/12/2026`, `24 Dec 2026`,
/// `tomorrow`, `friday`.
pub fn field_date(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    let text = text.trim();
    for format in ["%Y-%m-%d", "%d/%m/%Y", "%d %b %Y", "%a %d %b %Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(text, format) {
            return Some(d);
        }
    }
    let found = parse(text, today.and_time(NaiveTime::MIN), NaiveDate::MIN);
    (found.title.is_empty() && found.start.date() != NaiveDate::MIN).then(|| found.start.date())
}

/// `now` is the local wall clock; `day` the day looked at, used when the
/// words name none.
pub fn parse(text: &str, now: NaiveDateTime, day: NaiveDate) -> Draft {
    let today = now.date();
    let (text, place) = match text.split_once(" @ ") {
        Some((t, p)) => (t, p.trim()),
        None => (text, ""),
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    let low: Vec<String> = words
        .iter()
        .map(|w| w.trim_matches([',', ';']).to_ascii_lowercase())
        .collect();
    let at = |i: usize| low.get(i).map_or("", String::as_str);
    let mut used = vec![false; words.len()];
    let (mut date, mut from, mut to, mut length, mut rule) = (None, None, None, None, None);
    let mut i = 0;
    while i < words.len() {
        let w = at(i);
        let mut took = 0;
        let lead = matches!(w, "at" | "on" | "from" | "next" | "this");
        let j = if lead { i + 1 } else { i };
        let x = at(j);
        if date.is_none() && (x == "today" || x == "tonight") {
            date = Some(today);
            took = j - i + 1;
        } else if date.is_none() && matches!(x, "tomorrow" | "tmrw") {
            date = today.succ_opt();
            took = j - i + 1;
        } else if let Some(d) = weekday(x).filter(|_| date.is_none()) {
            let ahead = (7 + d.num_days_from_monday() - today.weekday().num_days_from_monday()) % 7;
            let ahead = if ahead == 0 && w == "next" { 7 } else { ahead };
            date = Some(today + Duration::days(i64::from(ahead)));
            took = j - i + 1;
        } else if let Some((m, d)) = month(x)
            .zip(day_number(at(j + 1)))
            .or_else(|| day_number(x).and_then(|d| Some((month(at(j + 1))?, d))))
            .filter(|_| date.is_none())
        {
            date = coming(today, m, d);
            if date.is_some() {
                took = j - i + 2;
            }
        } else if let Some((d, m)) = x.split_once('/').filter(|_| date.is_none()) {
            // Day first, as written in India.
            if let (Ok(d), Ok(m)) = (d.parse(), m.parse()) {
                date = coming(today, m, d);
                if date.is_some() {
                    took = j - i + 1;
                }
            }
        } else if w == "every" && rule.is_none() {
            let n = at(i + 1);
            let r = match n {
                "day" => Some("FREQ=DAILY".to_owned()),
                "week" => Some("FREQ=WEEKLY".to_owned()),
                "month" => Some("FREQ=MONTHLY".to_owned()),
                "year" => Some("FREQ=YEARLY".to_owned()),
                n => weekday(n).map(|d| {
                    let ahead =
                        (7 + d.num_days_from_monday() - today.weekday().num_days_from_monday()) % 7;
                    date = Some(today + Duration::days(i64::from(ahead)));
                    let name = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
                    format!(
                        "FREQ=WEEKLY;BYDAY={}",
                        name[d.num_days_from_monday() as usize]
                    )
                }),
            };
            if r.is_some() {
                rule = r;
                took = 2;
            }
        } else if w == "for" && length.is_none() {
            if let (Ok(n), Some(u)) = (at(i + 1).parse::<i64>(), unit(at(i + 2))) {
                length = Some(Duration::minutes(n.clamp(1, 100_000) * u));
                took = 3;
            }
        } else if from.is_none() {
            let bare = lead && w != "on";
            let half = matches!(at(j + 1), "am" | "pm");
            let one = if half {
                format!("{x}{}", at(j + 1))
            } else {
                x.to_owned()
            };
            let extra = usize::from(half);
            if x == "noon" {
                from = NaiveTime::from_hms_opt(12, 0, 0);
                took = j - i + 1;
            } else if let Some((a, b)) = one.split_once(['-', '–']) {
                // 2-3pm: the first takes the half of the second.
                if let Some((end, half)) = time(b, false) {
                    let start = time(a, false).map(|t| t.0).or_else(|| {
                        let suffix = half.map(|pm| if pm { "pm" } else { "am" }).unwrap_or("");
                        time(&format!("{a}{suffix}"), false).map(|t| t.0)
                    });
                    if let Some(start) = start {
                        (from, to) = (Some(start), Some(end));
                        took = j - i + 1 + extra;
                    }
                }
            } else if let Some((t, written)) = time(&one, bare) {
                // "at 5" is the afternoon.
                let t = match (written, t.hour()) {
                    (None, 1..=7) if !one.contains([':', '.']) => {
                        t.with_hour(t.hour() + 12).unwrap_or(t)
                    }
                    _ => t,
                };
                from = Some(t);
                took = j - i + 1 + extra;
                if matches!(at(i + took), "to" | "until" | "-") {
                    let next = at(i + took + 1);
                    let half = matches!(at(i + took + 2), "am" | "pm");
                    let next = if half {
                        format!("{next}{}", at(i + took + 2))
                    } else {
                        next.to_owned()
                    };
                    if let Some((end, written)) = time(&next, true) {
                        // "1 to 2" ends at 14:00, not in the night.
                        let end = match end.hour() {
                            h if written.is_none() && end <= t && h < 12 => {
                                end.with_hour(h + 12).filter(|e| *e > t).unwrap_or(end)
                            }
                            _ => end,
                        };
                        to = Some(end);
                        took += 2 + usize::from(half);
                    }
                }
            }
        }
        if took > 0 {
            used[i..i + took].fill(true);
            i += took;
        } else {
            i += 1;
        }
    }
    let title = words
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|(w, _)| *w)
        .collect::<Vec<_>>()
        .join(" ");
    let date = date.unwrap_or(day);
    let mut draft = match from {
        Some(t) => Draft::new(date.and_time(t)),
        None => {
            let mut d = Draft::new(date.and_time(NaiveTime::MIN));
            d.all_day = true;
            d.end = d.start;
            d
        }
    };
    if let Some(t) = to.filter(|_| from.is_some()) {
        draft.end = date.and_time(t);
        if draft.end <= draft.start {
            draft.end += Duration::days(1);
        }
    } else if let Some(l) = length {
        if draft.all_day {
            draft.all_day = false;
            draft.start = date.and_hms_opt(9, 0, 0).unwrap_or(draft.start);
        }
        draft.end = draft.start + l;
    }
    draft.title = title;
    draft.place = place.to_owned();
    draft.rule = rule;
    draft
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thursday 24 December 2026, 10:00.
    fn read(text: &str) -> (String, String) {
        let now = NaiveDate::from_ymd_opt(2026, 12, 24)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let d = parse(text, now, now.date());
        let f = "%-d/%-m %H:%M";
        let when = match d.all_day {
            true => d.start.format("%-d/%-m").to_string(),
            false => format!("{}-{}", d.start.format(f), d.end.format("%H:%M")),
        };
        (d.title, when)
    }

    fn is(text: &str, title: &str, when: &str) {
        assert_eq!(read(text), (title.to_owned(), when.to_owned()), "{text}");
    }

    #[test]
    fn the_usual_ways() {
        is("Lunch 1 pm tomorrow", "Lunch", "25/12 13:00-14:00");
        is("Lunch at 1 tomorrow", "Lunch", "25/12 13:00-14:00");
        is("Dentist 3:30pm friday", "Dentist", "25/12 15:30-16:30");
        is("Standup next thursday 9:15", "Standup", "31/12 09:15-10:15");
        is("Party 31 dec 8pm for 3 hours", "Party", "31/12 20:00-23:00");
        is("Review jan 5 2-3pm", "Review", "5/1 14:00-15:00");
        is("Call Ravi from 10 to 11", "Call Ravi", "24/12 10:00-11:00");
        is("Pay rent 1/1", "Pay rent", "1/1");
        is("Night shift 10pm to 6am", "Night shift", "24/12 22:00-06:00");
        is("Buy 2 chairs", "Buy 2 chairs", "24/12");
        is("Sat exam", "Sat exam", "24/12");
    }

    #[test]
    fn fields() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        for text in ["2026-12-25", "25/12/2026", "25 Dec 2026", "tomorrow", "25 dec"] {
            assert_eq!(field_date(text, today), today.succ_opt(), "{text}");
        }
        assert_eq!(field_date("soon", today), None);
        assert_eq!(clock_time(" 2 PM"), NaiveTime::from_hms_opt(14, 0, 0));
        assert_eq!(clock_time("25"), None);
    }

    #[test]
    fn repeats_and_place() {
        let now = NaiveDate::from_ymd_opt(2026, 12, 24)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let d = parse("Yoga every monday 7am @ Park Hall", now, now.date());
        assert_eq!(d.rule.as_deref(), Some("FREQ=WEEKLY;BYDAY=MO"));
        assert_eq!((d.title.as_str(), d.place.as_str()), ("Yoga", "Park Hall"));
        assert_eq!(d.start.to_string(), "2026-12-28 07:00:00");
    }
}
