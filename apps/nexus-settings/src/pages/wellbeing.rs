//! Digital wellbeing: the switch, what the window manager has counted today
//! and in the last seven days, and deleting it.

use super::{Fx, State, tell_compositor, time_row, times};
use crate::rows::{Control, Group, Row, Value, group};
use nexus_config::wellbeing::{self as kept, Day, History, KEEP_WEEKS, words};
use nexus_ipc::Request;
use nexus_launcher::{app_of, data_dirs};
use std::collections::{BTreeMap, HashMap};

/// Apps named one by one; the rest are summed up.
const APPS: usize = 8;

/// The limits to choose from, in minutes a day; 0 is none.
const LIMITS: [u32; 10] = [0, 10, 15, 30, 45, 60, 90, 120, 180, 240];

#[derive(Debug, Default)]
pub struct Seen {
    history: History,
    today: i64,
    /// The apps a limit can be set for, in the order shown.
    limitable: Vec<String>,
    /// Display names of the apps in the history.
    names: HashMap<String, String>,
}

pub fn enter(s: &mut State) {
    s.reload();
    let mut history = kept::load();
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    history.prune(&today, s.settings().wellbeing.weeks());
    let dirs = data_dirs();
    let mut names = HashMap::new();
    let limits = &s.settings().wellbeing.limits;
    // Those with a limit, then those used most.
    let mut used: Vec<(&str, u32)> = sum(history.days.values()).into_iter().collect();
    used.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut limitable: Vec<String> = limits.keys().cloned().collect();
    for (app, _) in used {
        if limitable.len() < APPS && !limits.contains_key(app) {
            limitable.push(app.to_owned());
        }
    }
    for app in history.days.values().flat_map(|d| d.apps.keys()).chain(limits.keys()) {
        names.entry(app.clone()).or_insert_with(|| {
            app_of(&dirs, app).map_or_else(|| app.clone(), |(_, entry)| entry.name)
        });
    }
    s.wellbeing = Some(Seen {
        history,
        today: kept::day_number(&today).unwrap_or_default(),
        limitable,
        names,
    });
}

/// The apps with the most time, each with a bar against the first.
fn apps(seen: &Seen, id: &str, times: &BTreeMap<&str, u32>) -> Vec<Row> {
    let mut all: Vec<(&str, u32)> = times.iter().map(|(a, t)| (*a, *t)).collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let most = all.first().map_or(1, |a| a.1.max(1));
    let row = |i: usize, name: &str, time: u32| {
        let level = (u64::from(time) * 100 / u64::from(most)) as u32;
        Row::new(format!("{id}:{i}"), name, Control::Meter(level)).help(words(time))
    };
    let mut rows: Vec<Row> = all
        .iter()
        .take(APPS)
        .enumerate()
        .map(|(i, (app, time))| row(i, seen.names.get(*app).map_or(app, |n| n), *time))
        .collect();
    let rest: u32 = all.iter().skip(APPS).map(|a| a.1).sum();
    if rest > 0 {
        rows.push(row(APPS, "Other apps", rest));
    }
    rows
}

fn sum<'a>(days: impl Iterator<Item = &'a Day>) -> BTreeMap<&'a str, u32> {
    let mut out = BTreeMap::new();
    for (app, time) in days.flat_map(|d| &d.apps) {
        *out.entry(app.as_str()).or_insert(0) += *time;
    }
    out
}

fn counted(seen: &Seen) -> Vec<Group> {
    let empty = Day::default();
    let day = seen
        .history
        .days
        .get(&kept::date_of(seen.today))
        .unwrap_or(&empty);
    let mut today = vec![
        Row::info("today-time", "Time at the screen", words(day.total())),
        Row::info(
            "today-unlocks",
            "Unlocked",
            match day.unlocks {
                1 => "Once".into(),
                n => format!("{n} times"),
            },
        ),
    ];
    if day.total() > 0 {
        let mut hours = day.hours.clone();
        hours.resize(24, 0);
        today.push(Row::new(
            "today-hours",
            "By hour",
            Control::Bars {
                values: hours,
                // One label under every sixth bar.
                labels: ["0:00", "6:00", "12:00", "18:00"].map(String::from).to_vec(),
                // A whole hour fills a bar.
                top: 3600,
            },
        ));
    }
    today.extend(apps(seen, "today-app", &sum(std::iter::once(day))));

    let week: Vec<i64> = (seen.today - 6..=seen.today).collect();
    let days: Vec<&Day> = week
        .iter()
        .map(|d| seen.history.days.get(&kept::date_of(*d)).unwrap_or(&empty))
        .collect();
    let totals: Vec<u32> = days.iter().map(|d| d.total()).collect();
    let all: u32 = totals.iter().sum();
    let unlocks: u32 = days.iter().map(|d| d.unlocks).sum();
    let mut rows = vec![
        Row::info("week-time", "Time at the screen", words(all)),
        Row::info("week-unlocks", "Unlocked", format!("{unlocks} times")),
    ];
    if all > 0 {
        rows.push(Row::new(
            "week-days",
            "By day",
            Control::Bars {
                top: totals.iter().copied().max().unwrap_or(1),
                labels: week.iter().map(|d| kept::weekday(*d).to_owned()).collect(),
                values: totals,
            },
        ));
    }
    rows.extend(apps(seen, "week-app", &sum(days.into_iter())));
    vec![group("Today", today), group("Last 7 days", rows)]
}

/// Each app and how long a day it may be used.
fn limits(seen: &Seen, set: &BTreeMap<String, u32>) -> Group {
    let mut rows: Vec<Row> = seen
        .limitable
        .iter()
        .enumerate()
        .map(|(i, app)| {
            let id = if i == 0 {
                "limits".to_owned()
            } else {
                format!("limit:{app}")
            };
            let now = set.get(app).copied().unwrap_or(0);
            let options = LIMITS
                .iter()
                .map(|m| match m {
                    0 => "No limit".to_owned(),
                    m => format!("{} a day", words(m * 60)),
                })
                .collect();
            Row::list(
                id,
                seen.names.get(app).unwrap_or(app).clone(),
                options,
                LIMITS.iter().position(|m| *m == now),
            )
        })
        .collect();
    if rows.is_empty() {
        rows.push(Row::info("limits", "App limits", "Use an app first"));
    }
    group("App limits", rows)
}

pub fn groups(s: &State) -> Vec<Group> {
    let choice = &s.settings().wellbeing;
    let mut out = vec![group(
        "",
        vec![
            Row::toggle("wellbeing-on", "Count my time at the screen", choice.on)
                .help("Only app names and times, kept on this computer."),
        ],
    )];
    let breaks = group(
        "Breaks",
        vec![
            Row::toggle("break-eyes", "Look away every 20 minutes", choice.break_eyes)
                .help("A quiet reminder. Not during calls, films or screen sharing."),
            Row::toggle("break-stand", "Stand up every hour", choice.break_stand),
        ],
    );
    let mut evening = vec![
        Row::toggle("evening", "Quiet and warm in the evening", choice.evening)
            .help("Night light and do not disturb between two times."),
    ];
    if choice.evening {
        evening.push(time_row("evening-from", "From", &choice.evening_from));
        evening.push(time_row("evening-to", "To", &choice.evening_to));
        evening.push(
            Row::toggle("evening-grey", "Grey picture too", choice.evening_grey)
                .help("The screens turn grey. Screenshots and recordings stay in colour."),
        );
    }
    let evening = group("Evening", evening);
    let Some(seen) = &s.wellbeing else {
        out.push(breaks);
        out.push(evening);
        return out;
    };
    let any = !seen.history.days.is_empty();
    if choice.on {
        out.push(limits(seen, &choice.limits));
    }
    out.push(breaks);
    out.push(evening);
    if choice.on || any {
        out.extend(counted(seen));
        let mut rows = vec![Row::choice(
            "wellbeing-keep",
            "Keep for",
            &["1 week", "4 weeks", "12 weeks"],
            KEEP_WEEKS
                .iter()
                .position(|w| *w == choice.weeks())
                .unwrap_or(1),
        )];
        if any {
            rows.push(Row::button("wellbeing-delete", "Delete all that was counted", "Delete all"));
        }
        out.push(group("History", rows));
    }
    out
}

fn reread_compositor() {
    tell_compositor(&Request::ReloadConfig);
}

pub fn act(s: &mut State, id: &str, value: Value, fx: &mut Fx) {
    match (id, value) {
        ("wellbeing-on", _) => {
            s.save(fx, |set| set.wellbeing.on ^= true);
            reread_compositor();
        }
        ("break-eyes", _) => {
            s.save(fx, |set| set.wellbeing.break_eyes ^= true);
            reread_compositor();
        }
        ("break-stand", _) => {
            s.save(fx, |set| set.wellbeing.break_stand ^= true);
            reread_compositor();
        }
        // The shell sees the file change and does the rest.
        ("evening", _) => s.save(fx, |set| set.wellbeing.evening ^= true),
        ("evening-grey", _) => s.save(fx, |set| set.wellbeing.evening_grey ^= true),
        ("evening-from" | "evening-to", Value::Pick(i)) => {
            if let Some(t) = times().get(i).cloned() {
                s.save(fx, |set| {
                    if id == "evening-from" {
                        set.wellbeing.evening_from = t;
                    } else {
                        set.wellbeing.evening_to = t;
                    }
                });
            }
        }
        ("wellbeing-keep", Value::Pick(i)) => {
            if let Some(weeks) = KEEP_WEEKS.get(i) {
                s.save(fx, |set| set.wellbeing.keep_weeks = *weeks);
                reread_compositor();
            }
        }
        ("wellbeing-delete", _) => match kept::forget() {
            Ok(()) => {
                // It counts on from nothing.
                reread_compositor();
                fx.say("Everything counted was deleted");
            }
            Err(e) => fx.say(format!("Not deleted: {e}")),
        },
        (_, Value::Pick(i)) => {
            let app = match id.strip_prefix("limit:") {
                Some(app) => Some(app.to_owned()),
                None if id == "limits" => {
                    s.wellbeing.as_ref().and_then(|w| w.limitable.first().cloned())
                }
                None => None,
            };
            let (Some(app), Some(&minutes)) = (app, LIMITS.get(i)) else {
                return;
            };
            s.save(fx, |set| {
                if minutes == 0 {
                    set.wellbeing.limits.remove(&app);
                } else {
                    set.wellbeing.limits.insert(app, minutes);
                }
            });
            reread_compositor();
        }
        _ => return,
    }
    enter(s);
}
