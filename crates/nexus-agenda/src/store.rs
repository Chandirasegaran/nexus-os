//! The calendars on disk: one folder per calendar, one `.ics` file per event
//! (with its changed repeats), written beside and renamed into place.

use crate::{
    event::{Alarm, Event, Occurrence, When, Zone, expand, same, text_prop},
    ics::{Component, Prop, parse},
    rrule::{Freq, Rule, Until},
};
use chrono::{Datelike, Days, Duration, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use chrono_tz::Tz;
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

/// CSS colour names, which other programs understand too.
pub const COLOURS: [(&str, u32); 7] = [
    ("royalblue", 0x3f6fd8),
    ("seagreen", 0x2e8b57),
    ("tomato", 0xd9533c),
    ("darkorange", 0xc8700a),
    ("orchid", 0xa855b5),
    ("teal", 0x0f8a8a),
    ("goldenrod", 0xa67c00),
];
pub const FIRST_CALENDAR: &str = "Personal";
const MAX_FILES: usize = 5000;

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub name: String,
    pub colour: String,
}

#[derive(Debug, Clone)]
pub struct Series {
    pub path: PathBuf,
    pub calendar: String,
    pub uid: String,
    pub master: Option<Event>,
    pub changed: Vec<Event>,
}

#[derive(Debug, Clone, Default)]
pub struct Agenda {
    pub calendars: Vec<Source>,
    pub series: Vec<Series>,
    /// Files that could not be read.
    pub broken: Vec<PathBuf>,
}

/// An occurrence with where it comes from.
#[derive(Debug, Clone)]
pub struct Item {
    pub series: usize,
    pub at: Occurrence,
    pub colour: String,
}

/// What the editor shows and changes; times are the local wall clock. An all
/// day event's `end` is its last day.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub title: String,
    pub place: String,
    pub notes: String,
    pub colour: Option<String>,
    pub all_day: bool,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub rule: Option<String>,
    /// Seconds from the start, negative before it.
    pub alarms: Vec<i64>,
}

impl Draft {
    /// A new one of an hour.
    pub fn new(start: NaiveDateTime) -> Self {
        Self {
            title: String::new(),
            place: String::new(),
            notes: String::new(),
            colour: None,
            all_day: false,
            start,
            end: start + Duration::hours(1),
            rule: None,
            alarms: Vec::new(),
        }
    }

    pub fn of(event: &Event, start: chrono::DateTime<Utc>, day: NaiveDate, local: Tz) -> Self {
        let (from, to) = match event.start {
            When::Date(_) => {
                let days = event.length.num_days().max(1) as u64;
                let last = day.checked_add_days(Days::new(days - 1)).unwrap_or(day);
                (day.and_time(NaiveTime::MIN), last.and_time(NaiveTime::MIN))
            }
            When::Time(..) => (
                start.with_timezone(&local).naive_local(),
                (start + event.length).with_timezone(&local).naive_local(),
            ),
        };
        Self {
            title: event.title.clone(),
            place: event.place.clone(),
            notes: event.notes.clone(),
            colour: event.colour.clone(),
            all_day: event.start.all_day(),
            start: from,
            end: to,
            rule: event.rule.clone(),
            alarms: event
                .alarms
                .iter()
                .filter_map(|a| match a {
                    Alarm::FromStart(s) => Some(*s),
                    _ => None,
                })
                .collect(),
        }
    }
}

/// Which repeats a change is for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scope {
    All,
    One(When),
}

/// `$XDG_DATA_HOME/nexus/calendars`.
pub fn root() -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join("calendars"))
}

fn new_uid() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let now = Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let n = N.fetch_add(1, Ordering::Relaxed);
    format!("{now:x}-{:x}-{n}@nexusos", std::process::id())
}

/// A file name for a UID, which may hold anything.
fn file_name(uid: &str) -> String {
    let safe: String = uid
        .chars()
        .take(80)
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || "-_@.".contains(c) => c,
            _ => '_',
        })
        .collect();
    if safe == uid && !safe.starts_with('.') && !safe.is_empty() {
        return safe + ".ics";
    }
    let hash = uid.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{}-{hash:016x}.ics", safe.trim_start_matches('.'))
}

/// A calendar's name as a folder name.
pub fn folder_name(name: &str) -> Option<String> {
    let n: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '/')
        .take(40)
        .collect();
    (!n.is_empty() && !n.starts_with('.')).then_some(n)
}

pub fn create_calendar(root: &Path, name: &str, colour: &str) -> io::Result<String> {
    let name = folder_name(name).ok_or(io::ErrorKind::InvalidInput)?;
    let dir = root.join(&name);
    fs::create_dir_all(&dir)?;
    nexus_config::write_atomic(&dir.join("colour"), colour.as_bytes())?;
    Ok(name)
}

fn read(path: &Path) -> io::Result<Component> {
    if fs::metadata(path)?.len() > crate::ics::MAX_BYTES as u64 {
        return Err(io::Error::other("The file is too large"));
    }
    parse(&fs::read_to_string(path)?).map_err(io::Error::other)
}

fn write(path: &Path, doc: &Component) -> io::Result<()> {
    nexus_config::write_atomic(path, doc.write().as_bytes())
}

/// The events of one file, by UID.
fn series_of(doc: &Component) -> BTreeMap<String, (Option<Event>, Vec<Event>)> {
    let mut by: BTreeMap<String, (Option<Event>, Vec<Event>)> = BTreeMap::new();
    for e in doc
        .children
        .iter()
        .filter(|c| c.name == "VEVENT")
        .filter_map(Event::read)
    {
        let entry = by.entry(e.uid.clone()).or_default();
        match e.replaces {
            Some(_) => entry.1.push(e),
            None => entry.0 = Some(e),
        }
    }
    by
}

impl Agenda {
    pub fn load(root: &Path) -> Self {
        let mut agenda = Agenda::default();
        let mut dirs: Vec<PathBuf> = fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        let mut files = 0;
        for (n, dir) in dirs.iter().enumerate() {
            let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let colour = fs::read_to_string(dir.join("colour"))
                .map(|c| c.trim().to_owned())
                .ok()
                .filter(|c| COLOURS.iter().any(|k| k.0 == c))
                .unwrap_or_else(|| COLOURS[n % COLOURS.len()].0.into());
            agenda.calendars.push(Source {
                name: name.into(),
                colour,
            });
            let mut paths: Vec<PathBuf> = fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "ics"))
                .collect();
            paths.sort();
            for path in paths {
                files += 1;
                if files > MAX_FILES {
                    break;
                }
                match read(&path) {
                    Ok(doc) => {
                        for (uid, (master, changed)) in series_of(&doc) {
                            agenda.series.push(Series {
                                path: path.clone(),
                                calendar: name.into(),
                                uid,
                                master,
                                changed,
                            });
                        }
                    }
                    Err(_) => agenda.broken.push(path),
                }
            }
        }
        agenda
    }

    /// What is on the days `from` to `to`, earliest first, all day first.
    pub fn between(&self, from: NaiveDate, to: NaiveDate, local: Tz) -> Vec<Item> {
        let mut out = Vec::new();
        for (i, s) in self.series.iter().enumerate() {
            let calendar = self.calendars.iter().find(|c| c.name == s.calendar);
            for at in expand(s.master.as_ref(), &s.changed, from, to, local) {
                let colour = at
                    .event
                    .colour
                    .clone()
                    .filter(|c| COLOURS.iter().any(|k| k.0 == c))
                    .or_else(|| calendar.map(|c| c.colour.clone()))
                    .unwrap_or_else(|| COLOURS[0].0.into());
                out.push(Item {
                    series: i,
                    at,
                    colour,
                });
            }
        }
        out.sort_by(|a, b| {
            (a.at.first_day, !a.at.event.start.all_day(), a.at.start, &a.at.event.title).cmp(&(
                b.at.first_day,
                !b.at.event.start.all_day(),
                b.at.start,
                &b.at.event.title,
            ))
        });
        out
    }
}

/// The wall clock `t` of `local` as a value in the zone of `like`.
fn when(t: NaiveDateTime, all_day: bool, like: Option<When>, local: Tz) -> When {
    if all_day {
        return When::Date(t.date());
    }
    match like {
        Some(When::Time(_, Zone::Floating)) => When::Time(t, Zone::Floating),
        Some(When::Time(_, Zone::Named(tz))) => {
            let at = crate::event::instant(local, t).with_timezone(&tz);
            When::Time(at.naive_local(), Zone::Named(tz))
        }
        _ => When::Time(t, Zone::Named(local)),
    }
}

/// Write what changed from `old` to `new` into the event.
fn apply(c: &mut Component, old: Option<&Draft>, new: &Draft, local: Tz) {
    c.set_text("SUMMARY", &new.title);
    c.set_text("LOCATION", &new.place);
    c.set_text("DESCRIPTION", &new.notes);
    if old.is_none_or(|o| o.colour != new.colour) {
        c.set("COLOR", new.colour.as_ref().map(|v| Prop::new("COLOR", v)));
    }
    let times = |d: &Draft| (d.all_day, d.start, d.end);
    if old.is_none_or(|o| times(o) != times(new)) {
        let like = c
            .prop("DTSTART")
            .and_then(|p| When::parse(p).first().copied());
        let end = if new.all_day {
            let last = new.end.date().max(new.start.date());
            When::Date(last.succ_opt().unwrap_or(last))
        } else {
            when(new.end.max(new.start), false, like, local)
        };
        c.set("DTSTART", Some(when(new.start, new.all_day, like, local).prop("DTSTART")));
        c.set("DURATION", None);
        c.set("DTEND", Some(end.prop("DTEND")));
    }
    if old.is_none_or(|o| o.rule != new.rule) {
        c.set("RRULE", new.rule.as_ref().map(|r| Prop::new("RRULE", r)));
    }
    if old.map_or(&Vec::new(), |o| &o.alarms) != &new.alarms {
        // Ours to change: alarms counted from the start that we would ring.
        c.children.retain(|a| {
            let ours = a.name == "VALARM"
                && a.prop("ACTION").is_none_or(|p| p.value != "EMAIL")
                && a.prop("TRIGGER").is_some_and(|t| {
                    crate::event::duration(&t.value).is_some()
                        && t.param("RELATED").is_none_or(|r| r != "END")
                });
            !ours
        });
        for s in &new.alarms {
            let mut a = Component::named("VALARM");
            let sign = if *s <= 0 { "-" } else { "" };
            a.props = vec![
                Prop::new("ACTION", "DISPLAY"),
                text_prop("DESCRIPTION", &new.title),
                Prop::new("TRIGGER", format!("{sign}PT{}S", s.abs())),
            ];
            c.children.push(a);
        }
    }
    let now = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    c.set("DTSTAMP", Some(Prop::new("DTSTAMP", &now)));
    c.set("LAST-MODIFIED", Some(Prop::new("LAST-MODIFIED", &now)));
    if old.is_some() {
        let n = c
            .prop("SEQUENCE")
            .and_then(|p| p.value.parse::<u32>().ok())
            .unwrap_or(0);
        c.set("SEQUENCE", Some(Prop::new("SEQUENCE", n.saturating_add(1).to_string())));
    }
}

/// A new event in `calendar`; returns its file.
pub fn add(root: &Path, calendar: &str, draft: &Draft, local: Tz) -> io::Result<PathBuf> {
    let uid = new_uid();
    let mut event = Component::named("VEVENT");
    event.props.push(Prop::new("UID", &uid));
    apply(&mut event, None, draft, local);
    let mut doc = Component::calendar();
    doc.children.push(event);
    let path = root.join(calendar).join(file_name(&uid));
    write(&path, &doc)?;
    Ok(path)
}

fn value(c: &Component, name: &str) -> Option<When> {
    c.prop(name).and_then(|p| When::parse(p).first().copied())
}

fn belongs(c: &Component, uid: &str) -> bool {
    c.name == "VEVENT" && c.prop("UID").map(Prop::text).unwrap_or_default() == uid
}

fn master_at(doc: &Component, uid: &str) -> Option<usize> {
    doc.children
        .iter()
        .position(|c| belongs(c, uid) && c.prop("RECURRENCE-ID").is_none())
}

fn changed_at(doc: &Component, uid: &str, key: When) -> Option<usize> {
    doc.children.iter().position(|c| {
        belongs(c, uid) && value(c, "RECURRENCE-ID").is_some_and(|r| same(r, key))
    })
}

fn moved(w: When, by: Duration) -> When {
    match w {
        When::Date(d) => When::Date(d + Duration::days(by.num_days())),
        When::Time(t, z) => When::Time(t + by, z),
    }
}

/// A weekly rule on chosen days follows its event to another weekday, and an
/// end date is never left before the new start.
fn follow(rule: &str, days: i64) -> Option<String> {
    let mut r = Rule::parse(rule)?;
    if days == 0 {
        return None;
    }
    if r.freq == Freq::Weekly {
        for d in &mut r.by_day {
            let n = (i64::from(d.1.num_days_from_monday()) + days).rem_euclid(7) as u8;
            d.1 = chrono::Weekday::try_from(n).ok()?;
        }
    }
    r.by_month_day.clear();
    if r.freq == Freq::Yearly {
        r.by_month.clear();
    }
    if matches!(r.freq, Freq::Monthly | Freq::Yearly) {
        r.by_day.clear();
        r.by_set_pos.clear();
    }
    if let Some(Until::Date(u)) = &mut r.until {
        *u += Duration::days(days.max(0));
    }
    Some(r.to_string())
}

/// Save an edit of the event `uid` in `path`. `old` is the draft the editor
/// began with.
pub fn change(
    path: &Path,
    uid: &str,
    scope: Scope,
    old: &Draft,
    new: &Draft,
    local: Tz,
) -> io::Result<()> {
    let mut doc = read(path)?;
    let gone = || io::Error::other("The event is no longer there");
    match scope {
        Scope::One(key) => {
            let at = match changed_at(&doc, uid, key) {
                Some(at) => at,
                None => {
                    let mut c = doc.children[master_at(&doc, uid).ok_or_else(gone)?].clone();
                    for name in ["RRULE", "RDATE", "EXDATE"] {
                        c.set(name, None);
                    }
                    let like = value(&c, "DTSTART").unwrap_or(key);
                    // Its own times, so that only what changed is rewritten.
                    let start = when(old.start, old.all_day, Some(like), local);
                    let end = if old.all_day {
                        When::Date(old.end.date().succ_opt().ok_or_else(gone)?)
                    } else {
                        when(old.end, false, Some(like), local)
                    };
                    c.set("DTSTART", Some(start.prop("DTSTART")));
                    c.set("DURATION", None);
                    c.set("DTEND", Some(end.prop("DTEND")));
                    c.set("RECURRENCE-ID", Some(key.prop("RECURRENCE-ID")));
                    doc.children.push(c);
                    doc.children.len() - 1
                }
            };
            let new = Draft {
                rule: old.rule.clone(),
                ..new.clone()
            };
            apply(&mut doc.children[at], Some(old), &new, local);
        }
        Scope::All => {
            let at = master_at(&doc, uid).ok_or_else(gone)?;
            let by = new.start - old.start;
            let mut new = new.clone();
            // The master moves as far as the repeat shown was moved.
            let first = value(&doc.children[at], "DTSTART").ok_or_else(gone)?;
            let begins = match first {
                When::Date(d) => d.and_time(NaiveTime::MIN),
                When::Time(t, Zone::Floating) => t,
                When::Time(..) => first.utc(local).with_timezone(&local).naive_local(),
            };
            let mut old = old.clone();
            let shift = begins - old.start;
            old.start += shift;
            old.end += shift;
            new.start += shift;
            new.end += shift;
            let days = i64::from(new.start.date().num_days_from_ce())
                - i64::from(old.start.date().num_days_from_ce());
            if new.rule == old.rule
                && let Some(rule) = new.rule.as_deref().and_then(|r| follow(r, days))
            {
                new.rule = Some(rule);
            }
            apply(&mut doc.children[at], Some(&old), &new, local);
            // Removed and changed repeats keep their places in the series.
            if !by.is_zero() && old.all_day == new.all_day {
                for c in doc.children.iter_mut().filter(|c| belongs(c, uid)) {
                    let except: Vec<Prop> = c
                        .all("EXDATE")
                        .flat_map(When::parse)
                        .map(|w| moved(w, by).prop("EXDATE"))
                        .collect();
                    c.set("EXDATE", None);
                    c.props.extend(except);
                    if let Some(r) = value(c, "RECURRENCE-ID") {
                        c.set("RECURRENCE-ID", Some(moved(r, by).prop("RECURRENCE-ID")));
                    }
                }
            }
        }
    }
    write(path, &doc)
}

pub fn delete(path: &Path, uid: &str, scope: Scope) -> io::Result<()> {
    let mut doc = read(path)?;
    match scope {
        Scope::All => doc.children.retain(|c| !belongs(c, uid)),
        Scope::One(key) => {
            if let Some(at) = changed_at(&doc, uid, key) {
                doc.children.remove(at);
            }
            if let Some(at) = master_at(&doc, uid) {
                doc.children[at].props.push(key.prop("EXDATE"));
            }
        }
    }
    if doc.children.iter().any(|c| c.name == "VEVENT") {
        write(path, &doc)
    } else {
        fs::remove_file(path)
    }
}

/// Put a file into another calendar.
pub fn move_to(root: &Path, path: &Path, calendar: &str) -> io::Result<PathBuf> {
    let to = root
        .join(calendar)
        .join(path.file_name().ok_or(io::ErrorKind::InvalidInput)?);
    fs::rename(path, &to)?;
    Ok(to)
}

/// How many events a file holds, to ask before adding them.
pub fn count(text: &str) -> Result<usize, &'static str> {
    Ok(series_of(&parse(text)?).len())
}

/// Add every event of an `.ics` text to `calendar`. An event already there
/// (same UID) is replaced.
pub fn import(root: &Path, calendar: &str, text: &str) -> io::Result<usize> {
    let doc = parse(text).map_err(io::Error::other)?;
    let zones: Vec<&Component> = doc.children.iter().filter(|c| c.name == "VTIMEZONE").collect();
    let mut by: BTreeMap<String, Vec<Component>> = BTreeMap::new();
    for c in doc.children.iter().filter(|c| c.name == "VEVENT") {
        if Event::read(c).is_none() {
            continue;
        }
        let mut c = c.clone();
        let mut uid = c.prop("UID").map(Prop::text).unwrap_or_default();
        if uid.is_empty() {
            uid = new_uid();
            c.set_text("UID", &uid);
        }
        by.entry(uid).or_default().push(c);
    }
    let count = by.len().min(MAX_FILES);
    for (uid, events) in by.into_iter().take(MAX_FILES) {
        let mut out = Component::calendar();
        out.children = zones.iter().map(|z| (*z).clone()).collect();
        out.children.extend(events);
        write(&root.join(calendar).join(file_name(&uid)), &out)?;
    }
    Ok(count)
}

/// One calendar as one `.ics` text.
pub fn export(root: &Path, calendar: &str) -> String {
    let mut out = Component::calendar();
    let mut zones: BTreeMap<String, Component> = BTreeMap::new();
    let mut events = Vec::new();
    for s in Agenda::load(root)
        .series
        .iter()
        .filter(|s| s.calendar == calendar)
    {
        let Ok(doc) = read(&s.path) else { continue };
        for c in doc.children {
            if c.name == "VTIMEZONE" {
                zones.insert(c.prop("TZID").map(Prop::text).unwrap_or_default(), c);
            } else if belongs(&c, &s.uid) {
                events.push(c);
            }
        }
    }
    out.children = zones.into_values().chain(events).collect();
    out.write()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir;

    const TZ: Tz = Tz::Asia__Kolkata;

    fn at(m: u32, d: u32, h: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, m, d)
            .unwrap()
            .and_hms_opt(h, 0, 0)
            .unwrap()
    }

    fn days(root: &Path) -> Vec<(u32, u32, String)> {
        Agenda::load(root)
            .between(at(12, 1, 0).date(), at(12, 31, 0).date(), TZ)
            .iter()
            .map(|i| {
                let t = i.at.start.with_timezone(&TZ);
                (
                    i.at.first_day.day(),
                    chrono::Timelike::hour(&t),
                    i.at.event.title.clone(),
                )
            })
            .collect()
    }

    fn first(root: &Path, day: u32) -> (PathBuf, String, When, Draft) {
        let agenda = Agenda::load(root);
        let item = agenda
            .between(at(12, day, 0).date(), at(12, day, 0).date(), TZ)
            .remove(0);
        let s = &agenda.series[item.series];
        let draft = Draft::of(&item.at.event, item.at.start, item.at.first_day, TZ);
        (s.path.clone(), s.uid.clone(), item.at.key, draft)
    }

    fn weekly(root: &Path) {
        create_calendar(root, "Work", "teal").unwrap();
        let mut d = Draft::new(at(12, 7, 10)); // a Monday
        d.title = "Meet".into();
        d.rule = Some("FREQ=WEEKLY;BYDAY=MO;COUNT=4".into());
        d.alarms = vec![-600];
        add(root, "Work", &d, TZ).unwrap();
    }

    #[test]
    fn one_repeat_changed_and_one_deleted() {
        let dir = test_dir("one");
        weekly(&dir);
        let (path, uid, key, old) = first(&dir, 14);
        let mut new = old.clone();
        new.title = "Late".into();
        new.start = at(12, 15, 16);
        new.end = at(12, 15, 17);
        change(&path, &uid, Scope::One(key), &old, &new, TZ).unwrap();
        let (_, _, key, _) = first(&dir, 21);
        delete(&path, &uid, Scope::One(key)).unwrap();
        let meet = |d, h| (d, h, "Meet".to_owned());
        assert_eq!(days(&dir), [meet(7, 10), (15, 16, "Late".into()), meet(28, 10)]);
        // Changing it again changes the same one.
        let (_, _, key, old) = first(&dir, 15);
        let mut new = old.clone();
        new.title = "Later".into();
        change(&path, &uid, Scope::One(key), &old, &new, TZ).unwrap();
        assert_eq!(days(&dir)[1], (15, 16, "Later".into()));
        delete(&path, &uid, Scope::All).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn moving_all_repeats_keeps_the_exceptions() {
        let dir = test_dir("all");
        weekly(&dir);
        let (path, uid, key, _) = first(&dir, 14);
        delete(&path, &uid, Scope::One(key)).unwrap();
        // Moved from Monday 10 to Tuesday 11, from the third week.
        let (_, _, _, old) = first(&dir, 21);
        let mut new = old.clone();
        new.start = at(12, 22, 11);
        new.end = at(12, 22, 12);
        change(&path, &uid, Scope::All, &old, &new, TZ).unwrap();
        let meet = |d, h| (d, h, "Meet".to_owned());
        assert_eq!(days(&dir), [meet(8, 11), meet(22, 11), meet(29, 11)]);
    }

    #[test]
    fn an_edit_keeps_the_zone_and_unknown_lines() {
        let dir = test_dir("keep");
        create_calendar(&dir, "Work", "teal").unwrap();
        let text = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:a/b\nDTSTART;TZID=Europe/London:20261210T090000\nDTEND;TZID=Europe/London:20261210T100000\nSUMMARY:Call\nX-MY:keep\nBEGIN:VALARM\nACTION:EMAIL\nTRIGGER:-PT1H\nEND:VALARM\nEND:VEVENT\nEND:VCALENDAR";
        assert_eq!(import(&dir, "Work", text).unwrap(), 1);
        assert_eq!(import(&dir, "Work", text).unwrap(), 1);
        let (path, uid, _, old) = first(&dir, 10);
        assert!(path.starts_with(dir.join("Work")));
        let mut new = old.clone();
        new.start = at(12, 10, 15);
        new.end = at(12, 10, 16);
        new.alarms = vec![-300];
        change(&path, &uid, Scope::All, &old, &new, TZ).unwrap();
        let written = fs::read_to_string(&path).unwrap();
        for line in ["DTSTART;TZID=Europe/London:20261210T093000", "X-MY:keep", "ACTION:EMAIL", "TRIGGER:-PT300S"] {
            assert!(written.contains(line), "{line} in {written}");
        }
        let out = export(&dir, "Work");
        assert_eq!(count(&out), Ok(1));
        assert!(out.contains("X-MY:keep"));
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        let dir = test_dir("broken");
        create_calendar(&dir, "Work", "teal").unwrap();
        fs::write(dir.join("Work/x.ics"), "junk").unwrap();
        let a = Agenda::load(&dir);
        assert_eq!((a.broken.len(), a.series.len()), (1, 0));
        assert_eq!(folder_name("../x"), None);
        assert!(!file_name("../../etc").contains('/'));
    }
}
