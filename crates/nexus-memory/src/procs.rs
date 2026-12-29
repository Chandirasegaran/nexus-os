//! The programs of this computer and what the apps among them take.

use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct Proc {
    pub pid: i32,
    pub parent: i32,
    pub uid: u32,
    /// When it started, in ticks since boot: a number is used again, this is
    /// not.
    pub start: u64,
    /// What the kernel calls it, at most 15 characters.
    pub name: String,
    pub state: char,
    /// Its place in the kernel's out-of-memory order.
    pub adj: i32,
    /// Memory of its own, in RAM and in swap.
    pub bytes: u64,
}

/// A window the compositor told of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub pid: i32,
    pub app_id: String,
}

/// What one app takes, its helpers with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    pub app_id: String,
    pub bytes: u64,
}

/// State, parent and start time from the line of `/proc/<pid>/stat`.
pub fn parse_stat(stat: &str) -> Option<(String, char, i32, u64)> {
    let (head, rest) = stat.rsplit_once(") ")?;
    let name = head.split_once(" (")?.1.to_owned();
    let mut words = rest.split_whitespace();
    let state = words.next()?.chars().next()?;
    let parent = words.next()?.parse().ok()?;
    // The start time is the 22nd field of the line; the parent was the 4th.
    let start = words.nth(17)?.parse().ok()?;
    Some((name, state, parent, start))
}

pub fn read(pid: i32) -> Option<Proc> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (name, state, parent, start) = parse_stat(&stat)?;
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let value = |name: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse::<u64>().ok())
    };
    let adj = std::fs::read_to_string(format!("/proc/{pid}/oom_score_adj"))
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    Some(Proc {
        pid,
        parent,
        uid: u32::try_from(value("Uid:")?).ok()?,
        start,
        name,
        state,
        adj,
        bytes: (value("RssAnon:").unwrap_or(0) + value("VmSwap:").unwrap_or(0)) * 1024,
    })
}

pub fn all() -> HashMap<i32, Proc> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return HashMap::new();
    };
    dir.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .filter_map(|pid| Some((pid, read(pid)?)))
        .collect()
}

/// `pid` and its parents, nearest first. Ends even if the list is odd.
pub fn line(procs: &HashMap<i32, Proc>, pid: i32) -> impl Iterator<Item = &Proc> {
    std::iter::successors(procs.get(&pid), |p| procs.get(&p.parent)).take(64)
}

/// What each app with a window takes, most first. A program belongs to the
/// nearest of itself and its parents that has a window.
pub fn usage(procs: &HashMap<i32, Proc>, windows: &[Window]) -> Vec<Usage> {
    let owners: HashMap<i32, &str> = windows
        .iter()
        .filter(|w| w.pid > 1)
        .map(|w| (w.pid, w.app_id.as_str()))
        .collect();
    let mut by_app: HashMap<&str, u64> = HashMap::new();
    for p in procs.values() {
        if let Some(app) = line(procs, p.pid).find_map(|a| owners.get(&a.pid)) {
            *by_app.entry(app).or_default() += p.bytes;
        }
    }
    let mut usage: Vec<Usage> = by_app
        .into_iter()
        .map(|(app_id, bytes)| Usage {
            app_id: app_id.to_owned(),
            bytes,
        })
        .collect();
    usage.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.app_id.cmp(&b.app_id)));
    usage
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn list(of: &[(i32, i32, &str, u64)]) -> HashMap<i32, Proc> {
        of.iter()
            .map(|&(pid, parent, name, mb)| {
                let p = Proc {
                    pid,
                    parent,
                    uid: 1000,
                    start: pid as u64,
                    name: name.into(),
                    state: 'S',
                    adj: 200,
                    bytes: mb << 20,
                };
                (pid, p)
            })
            .collect()
    }

    pub(crate) fn window(pid: i32, app_id: &str) -> Window {
        Window {
            pid,
            app_id: app_id.into(),
        }
    }

    #[test]
    fn reads_a_line_of_stat() {
        let line = "42 (a) b) S 7 42 42 0 -1 4194560 1 0 0 0 1 2 0 0 20 0 1 0 12345 100 5";
        assert_eq!(parse_stat(line), Some(("a) b".into(), 'S', 7, 12345)));
        let own = read(std::process::id() as i32).unwrap();
        assert!(own.bytes > 0 && own.start > 0);
    }

    #[test]
    fn helpers_count_for_the_app_that_started_them() {
        let procs = list(&[
            (10, 1, "firefox", 500),
            (11, 10, "Web Content", 900),
            (12, 10, "Web Content", 800),
            (20, 1, "nexus-terminal", 40),
            (21, 20, "zsh", 5),
            (22, 21, "gimp", 300),
            (30, 1, "nexus-photos", 100),
            (31, 1, "nexus-photos", 60),
            (40, 1, "no-window", 4000),
        ]);
        let windows = [
            window(10, "firefox"),
            window(10, "firefox"),
            window(20, "org.nexusos.Terminal"),
            window(22, "gimp"),
            window(30, "photos"),
            window(31, "photos"),
        ];
        let got: Vec<_> = usage(&procs, &windows)
            .into_iter()
            .map(|u| (u.app_id, u.bytes >> 20))
            .collect();
        let want = [
            ("firefox", 2200),
            ("gimp", 300),
            ("photos", 160),
            ("org.nexusos.Terminal", 45),
        ];
        assert_eq!(got, want.map(|(a, b)| (a.to_owned(), b)));
    }
}
