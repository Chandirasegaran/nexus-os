//! Keyboard shortcuts: every one the window manager has, searched by words or
//! by pressing its keys, and changed by pressing new ones. The settings file
//! the window manager reads is the only store.

use super::{Fx, Msg, State, Then, system::later, tell_compositor};
use crate::{
    rows::{Control, Group, Row, Value, group},
    sheet::{Form, Sheet},
};
use nexus_config::shortcuts as keys;
use nexus_ipc::{Client, Reply, Request};

/// What the next combination is for.
#[derive(Debug, Clone, PartialEq)]
pub enum Purpose {
    Search,
    /// New keys for an action; `add` keeps the ones it has.
    Set { action: String, add: bool },
}

#[derive(Default)]
pub struct Keys {
    recording: Option<Purpose>,
    /// Which wait an answer belongs to.
    wait: u32,
    /// Keys searched for by pressing them.
    pressed: Option<String>,
    /// The programs, by desktop id and name, once asked for.
    apps: Vec<(String, String)>,
}

/// A change that takes keys another action has.
#[derive(Debug, Clone)]
pub struct Change {
    action: String,
    combo: String,
    add: bool,
}

/// Every program a shortcut can start.
fn programs() -> Vec<(String, String)> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/share")));
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut found = std::collections::BTreeMap::new();
    for dir in home.into_iter().chain(system.split(':').map(Into::into)) {
        let Ok(files) = std::fs::read_dir(dir.join("applications")) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            let (Some(id), true) = (
                path.file_stem().and_then(|s| s.to_str()),
                path.extension().is_some_and(|e| e == "desktop"),
            ) else {
                continue;
            };
            // The first folder's file hides the later ones, shown or not.
            found.entry(id.to_owned()).or_insert_with(|| {
                std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|t| nexus_launcher::parse_desktop_entry(&t))
                    .map(|e| e.name)
            });
        }
    }
    let mut out: Vec<(String, String)> = found
        .into_iter()
        .filter_map(|(id, name)| Some((id, name?)))
        .collect();
    out.sort_by_key(|a| a.1.to_lowercase());
    out
}

fn name_of(action: &str, apps: &[(String, String)]) -> String {
    match action.strip_prefix(keys::APP) {
        Some(id) => format!(
            "Open {}",
            apps.iter()
                .find(|a| a.0 == id)
                .map_or(id, |a| a.1.as_str())
        ),
        None => keys::words(action).unwrap_or(action).to_owned(),
    }
}

fn spelled(combos: &[String]) -> String {
    combos
        .iter()
        .map(|c| keys::shown(c))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn groups(s: &State) -> Vec<Group> {
    let table = &s.loaded.table;
    let bound = keys::effective(table);
    let pressed = s.shortcuts.pressed.as_deref();
    let wanted = s.filter.trim().to_lowercase();
    let fits = |words: &str, combos: &[String]| match pressed {
        Some(p) => combos.iter().any(|c| keys::norm(c) == p),
        None => format!("{words} {}", spelled(combos))
            .to_lowercase()
            .contains(&wanted),
    };

    let mut top = vec![
        Row::new(
            "shortcut-search",
            "Search the shortcuts",
            Control::Field(s.filter.clone()),
        ),
        Row::button("keys-find", "Find by pressing keys", "Press keys"),
        Row::button("keys-new", "A shortcut that starts a program", "Add"),
    ];
    if table.contains_key("bindings") {
        top.push(Row::button("keys-reset", "Every shortcut as it was", "Reset all"));
    }
    let mut out = vec![group("", top)];

    let row = |action: &str| {
        let combos = keys::keys_of(&bound, action);
        let name = name_of(action, &s.shortcuts.apps);
        fits(&name, &combos).then(|| {
            let shown = if combos.is_empty() {
                "Off".to_owned()
            } else {
                spelled(&combos)
            };
            let row = Row::new(format!("key:{action}"), name, Control::Keys(shown));
            match keys::FIXED.iter().find(|f| f.1 == action) {
                Some(f) => row.help(format!("{} always works.", keys::shown(f.0))),
                None => row,
            }
        })
    };

    let mut own: Vec<&str> = bound
        .iter()
        .map(|b| b.1.as_str())
        .filter(|a| a.starts_with(keys::APP))
        .collect();
    own.sort_unstable();
    own.dedup();
    out.push(group("Your programs", own.into_iter().filter_map(row).collect()));

    for (title, actions) in keys::GROUPS {
        let mut rows: Vec<Row> = actions.iter().filter_map(|a| row(a.0)).collect();
        // Start opens with Win alone, which is not a combination.
        if *title == "Search and panels" && pressed.is_none() && "open start win".contains(&wanted) {
            rows.insert(0, Row::info("start-key", "Open Start", "Win"));
        }
        out.push(group(*title, rows));
    }
    out.retain(|g| !g.rows.is_empty());
    out
}

/// What can be done with the keys of one action.
fn choices(s: &State, action: &str) -> Vec<&'static str> {
    let bound = keys::effective(&s.loaded.table);
    let held = keys::keys_of(&bound, action);
    let fixed = keys::FIXED.iter().any(|f| f.1 == action);
    let mut out = Vec::new();
    if !fixed {
        out.push("Change the keys");
    }
    if !held.is_empty() {
        out.push("Add other keys");
    }
    let off = held
        .iter()
        .any(|k| !keys::FIXED.iter().any(|f| keys::norm(f.0) == keys::norm(k)));
    if off {
        out.push("Switch off");
    }
    let mut now: Vec<String> = held.iter().map(|k| keys::norm(k)).collect();
    let mut was: Vec<String> = keys::DEFAULTS
        .iter()
        .filter(|d| d.1 == action)
        .map(|d| keys::norm(d.0))
        .collect();
    now.sort();
    was.sort();
    if now != was && !action.starts_with(keys::APP) {
        out.push("Back to the usual keys");
    }
    out
}

/// Write the new set of keys and have the window manager read it.
fn write(s: &mut State, fx: &mut Fx, change: impl FnOnce(&mut Vec<(String, String)>)) {
    let done = nexus_config::edit(|table| {
        let mut bound = keys::effective(table);
        change(&mut bound);
        keys::store(table, &bound);
    });
    if let Err(e) = done {
        fx.say(format!("Not saved: {e}"));
    }
    s.reload();
    tell_compositor(&Request::ReloadConfig);
}

fn apply(s: &mut State, fx: &mut Fx, change: &Change) {
    write(s, fx, |bound| {
        if change.add {
            let n = keys::norm(&change.combo);
            bound.retain(|b| keys::norm(&b.0) != n);
            bound.push((change.combo.clone(), change.action.clone()));
        } else {
            keys::assign(bound, &change.action, &change.combo, true);
        }
    });
}

/// Wait for the next combination, which the window manager hands over.
fn record(s: &mut State, fx: &mut Fx, purpose: Purpose) {
    let what = match &purpose {
        Purpose::Search => "To find what they do.".to_owned(),
        Purpose::Set { action, .. } => format!("For \u{201c}{}\u{201d}.", name_of(action, &s.shortcuts.apps)),
    };
    s.shortcuts.recording = Some(purpose);
    s.shortcuts.wait += 1;
    let wait = s.shortcuts.wait;
    fx.sheet = Some(Sheet::Record(what));
    fx.task(later(move || Msg::Captured(wait, capture())));
}

fn capture() -> Result<Option<String>, String> {
    let reply = Client::connect()
        .and_then(|mut c| c.request(&Request::CaptureKeys { on: true }))
        .map_err(|e| e.to_string())?;
    match reply {
        Reply::Keys { combo } => Ok(combo),
        Reply::Error { message } => Err(message),
        _ => Err("no answer".into()),
    }
}

/// Stop waiting, if it is waiting.
pub fn stop(s: &mut State) {
    if s.shortcuts.recording.take().is_some() {
        s.shortcuts.wait += 1;
        std::thread::spawn(|| tell_compositor(&Request::CaptureKeys { on: false }));
    }
}

pub fn captured(s: &mut State, wait: u32, got: Result<Option<String>, String>, fx: &mut Fx) {
    // An answer to a wait already given up.
    if wait != s.shortcuts.wait {
        return;
    }
    let Some(purpose) = s.shortcuts.recording.take() else {
        return;
    };
    // Set again below when a question follows.
    fx.close_sheet = true;
    let combo = match got {
        Ok(Some(combo)) => combo,
        Ok(None) => return,
        Err(why) => {
            fx.say(format!("Cannot read the keys: {why}"));
            return;
        }
    };
    let (action, add) = match purpose {
        Purpose::Search => {
            s.filter = keys::shown(&combo);
            s.shortcuts.pressed = Some(keys::norm(&combo));
            return;
        }
        Purpose::Set { action, add } => (action, add),
    };
    if let Some(why) = keys::refused(&combo) {
        fx.say(why);
        return;
    }
    let bound = keys::effective(&s.loaded.table);
    let change = Change { action, combo, add };
    match keys::taken(&bound, &change.combo) {
        Some(other) if other == change.action => fx.say("It has these keys already"),
        Some(other) => {
            let shown = keys::shown(&change.combo);
            let was = name_of(other, &s.shortcuts.apps);
            let now = name_of(&change.action, &s.shortcuts.apps);
            let old = keys::keys_of(&bound, &change.action);
            let (ok, then) = match old.first().filter(|_| !add) {
                Some(old) => (
                    "Swap",
                    format!("\u{201c}{was}\u{201d} gets {} instead.", keys::shown(old)),
                ),
                None => (
                    "Use here",
                    format!("\u{201c}{was}\u{201d} loses these keys."),
                ),
            };
            fx.close_sheet = false;
            fx.sheet = Some(Sheet::Form(Form::new(
                format!("{shown} is taken"),
                format!("It is used by \u{201c}{was}\u{201d}. Use it for \u{201c}{now}\u{201d}? {then}"),
                ok,
                Then::Shortcut(Box::new(change)),
            )));
        }
        None => apply(s, fx, &change),
    }
}

/// The answer to a question of this page.
pub fn submit(s: &mut State, then: &Then, fx: &mut Fx) -> Result<(), String> {
    match then {
        Then::Shortcut(change) => apply(s, fx, change),
        Then::ShortcutReset => write(s, fx, |bound| {
            *bound = keys::effective(&nexus_config::toml::Table::new());
        }),
        _ => {}
    }
    Ok(())
}

pub fn act(s: &mut State, id: &str, value: Value, fx: &mut Fx) {
    match (id, value) {
        ("shortcut-search", Value::Typed(words)) => {
            s.filter = words.as_str().to_owned();
            s.shortcuts.pressed = None;
        }
        ("keys-find", _) => record(s, fx, Purpose::Search),
        ("keys-reset", _) => {
            fx.sheet = Some(Sheet::Form(Form::new(
                "Reset every shortcut?",
                "Your own keys and program shortcuts are removed.",
                "Reset all",
                Then::ShortcutReset,
            )));
        }
        ("keys-new", Value::Pick(i)) => {
            if let Some((app, _)) = s.shortcuts.apps.get(i) {
                let action = format!("{}{app}", keys::APP);
                record(s, fx, Purpose::Set { action, add: true });
            }
        }
        ("keys-new", _) => {
            s.shortcuts.apps = programs();
            let names: Vec<String> = s.shortcuts.apps.iter().map(|a| a.1.clone()).collect();
            if names.is_empty() {
                fx.say("No programs found");
            } else {
                fx.list = Some((id.to_owned(), names, None));
            }
        }
        (_, value) => {
            let Some(action) = id.strip_prefix("key:") else {
                return;
            };
            let choices = choices(s, action);
            let Value::Pick(i) = value else {
                let words = choices.iter().map(|c| (*c).to_owned()).collect();
                fx.list = Some((id.to_owned(), words, None));
                return;
            };
            let action = action.to_owned();
            match choices.get(i).copied() {
                Some("Change the keys") => record(s, fx, Purpose::Set { action, add: false }),
                Some("Add other keys") => record(s, fx, Purpose::Set { action, add: true }),
                Some("Switch off") => write(s, fx, |b| keys::off(b, &action)),
                Some(_) => write(s, fx, |b| keys::reset(b, &action)),
                None => {}
            }
        }
    }
}

/// Names for the program shortcuts there are.
pub fn enter(s: &mut State) {
    let own = keys::effective(&s.loaded.table)
        .iter()
        .any(|b| b.1.starts_with(keys::APP));
    if own {
        s.shortcuts.apps = programs();
    }
}

pub fn leave(s: &mut State) {
    stop(s);
    show_all(s);
}

/// Forget the search.
pub fn show_all(s: &mut State) {
    s.filter.clear();
    s.shortcuts.pressed = None;
}
