//! Which processes make up one app: those below the process that owns a
//! window, or in the systemd unit made for the app. The rest stand alone.

use crate::proc::Process;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Window {
    pub id: u64,
    pub pid: i32,
    pub app_id: String,
}

#[derive(Debug, Clone, Default)]
pub struct Group {
    /// The app id, or empty for a process on its own.
    pub app: String,
    /// Indices into the processes, the leading one first.
    pub members: Vec<usize>,
    pub windows: Vec<u64>,
}

/// What holds the desktop up; ending one of these closes much more.
pub fn needed(name: &str, pid: i32) -> bool {
    pid == 1
        || matches!(
            name,
            "nexus-comp"
                | "nexus-shell"
                | "nexus-session"
                | "systemd"
                | "dbus-daemon"
                | "dbus-broker"
                | "greetd"
                | "Xwayland"
        )
}

/// `app-nexus-firefox-123.scope` and the like.
fn app_unit(unit: &str) -> Option<String> {
    let body = unit
        .strip_prefix("app-")?
        .strip_suffix(".scope")
        .or_else(|| unit.strip_prefix("app-")?.strip_suffix(".service"))?;
    let body = body.split('@').next()?;
    // The starter's name before, a number behind.
    let body = match body.rsplit_once('-') {
        Some((a, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => a,
        _ => body,
    };
    let body = body.split_once('-').map_or(body, |(_, rest)| rest);
    (!body.is_empty()).then(|| body.to_owned())
}

pub fn groups(procs: &[Process], windows: &[Window]) -> Vec<Group> {
    let index: HashMap<i32, usize> = procs
        .iter()
        .enumerate()
        .map(|(i, p)| (p.pid(), i))
        .collect();
    let mut owner: HashMap<i32, &str> = HashMap::new();
    for w in windows {
        if let Some(&i) = index.get(&w.pid)
            && !needed(&procs[i].fixed.name, w.pid)
        {
            owner.insert(w.pid, &w.app_id);
        }
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut by_app: HashMap<String, usize> = HashMap::new();
    let mut put = |groups: &mut Vec<Group>, app: String, i: usize, leads: bool| {
        let g = *by_app.entry(app.clone()).or_insert_with(|| {
            groups.push(Group {
                app,
                ..Group::default()
            });
            groups.len() - 1
        });
        if leads {
            groups[g].members.insert(0, i);
        } else {
            groups[g].members.push(i);
        }
    };
    for (i, p) in procs.iter().enumerate() {
        let mut at = p.pid();
        let mut app = None;
        // Up the parents to a window's owner; the desktop itself ends the way.
        for _ in 0..64 {
            let Some(&j) = index.get(&at) else { break };
            if needed(&procs[j].fixed.name, at) {
                break;
            }
            if let Some(&a) = owner.get(&at) {
                app = Some((a.to_owned(), at == p.pid()));
                break;
            }
            at = procs[j].fixed.ppid;
        }
        match app.or_else(|| {
            (!needed(&p.fixed.name, p.pid()))
                .then(|| app_unit(&p.fixed.unit))
                .flatten()
                .map(|a| (a, false))
        }) {
            Some((a, leads)) => put(&mut groups, a, i, leads),
            None => groups.push(Group {
                members: vec![i],
                ..Group::default()
            }),
        }
    }
    for w in windows {
        if let Some(g) = groups.iter_mut().find(|g| g.app == w.app_id) {
            g.windows.push(w.id);
        }
    }
    groups
}
