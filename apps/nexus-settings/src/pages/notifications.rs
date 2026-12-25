use super::{Fx, State, time_row, times};
use crate::rows::{Group, Row, Value, group};

const SECONDS: [u32; 5] = [3, 6, 10, 20, 30];

/// The programs that have sent a message, as the desktop remembers them.
fn senders(s: &State) -> Vec<String> {
    let mut all: Vec<String> = nexus_config::data_dir()
        .and_then(|d| std::fs::read_to_string(d.join("notification-apps.json")).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    all.extend(s.settings().notifications.muted.iter().cloned());
    all.sort();
    all.dedup();
    all
}

pub fn enter(s: &mut State) {
    s.reload();
}

pub fn groups(s: &State) -> Vec<Group> {
    let n = &s.settings().notifications;
    let mut general = vec![
        Row::toggle("update-notices", "Say when an update is there", n.update_notices)
            .help("Security fixes are always said."),
        Row::toggle("toasts", "Pop-up messages", n.toasts)
            .help("New messages show at the corner of the screen."),
        Row::list(
            "toast-seconds",
            "How long messages stay",
            SECONDS.iter().map(|s| format!("{s} seconds")).collect(),
            SECONDS.iter().position(|v| *v == n.seconds),
        )
        .help("Unless the program says how long."),
    ];
    let mut quiet = vec![
        Row::toggle("dnd", "Do not disturb", n.do_not_disturb)
            .help("Messages wait in the list without popping up."),
        Row::toggle("dnd-schedule", "Do not disturb on a schedule", n.scheduled),
    ];
    if n.scheduled {
        quiet.push(time_row("dnd-from", "From", &n.from));
        quiet.push(time_row("dnd-to", "To", &n.to));
    }
    let apps = senders(s);
    let apps = if apps.is_empty() {
        vec![Row::info(
            "apps",
            "Notifications of each app",
            "No app has sent one yet",
        )]
    } else {
        apps.iter()
            .enumerate()
            .map(|(i, app)| {
                let id = if i == 0 {
                    "apps".to_owned()
                } else {
                    format!("app:{app}")
                };
                Row::new(
                    id,
                    app.clone(),
                    crate::rows::Control::Toggle(!n.muted.contains(app)),
                )
            })
            .collect()
    };
    general.shrink_to_fit();
    vec![
        group("Messages", general),
        group("Do not disturb", quiet),
        group("Apps that may pop up", apps),
    ]
}

pub fn act(s: &mut State, id: &str, value: Value, fx: &mut Fx) {
    match (id, value) {
        ("update-notices", _) => s.save(fx, |set| set.notifications.update_notices ^= true),
        ("toasts", _) => s.save(fx, |set| set.notifications.toasts ^= true),
        ("dnd", _) => s.save(fx, |set| set.notifications.do_not_disturb ^= true),
        ("dnd-schedule", _) => s.save(fx, |set| set.notifications.scheduled ^= true),
        ("toast-seconds", Value::Pick(i)) => {
            if let Some(v) = SECONDS.get(i) {
                s.save(fx, |set| set.notifications.seconds = *v);
            }
        }
        ("dnd-from" | "dnd-to", Value::Pick(i)) => {
            if let Some(t) = times().get(i).cloned() {
                s.save(fx, |set| {
                    if id == "dnd-from" {
                        set.notifications.from = t;
                    } else {
                        set.notifications.to = t;
                    }
                });
            }
        }
        (_, Value::Flip) => {
            let app = match id.strip_prefix("app:") {
                Some(a) => Some(a.to_owned()),
                None if id == "apps" => senders(s).into_iter().next(),
                None => None,
            };
            if let Some(app) = app {
                s.save(fx, |set| {
                    let muted = &mut set.notifications.muted;
                    match muted.iter().position(|m| *m == app) {
                        Some(i) => {
                            muted.remove(i);
                        }
                        None => muted.push(app),
                    }
                });
            }
        }
        _ => {}
    }
}
