//! Which program to pause: the one that is filling the memory, if it is one of
//! the person's own apps. Nothing of the desktop, no sound, no installing of
//! software, no call. `docs/low-memory.md`.

use crate::procs::{self, Proc, Window};
use std::collections::{HashMap, HashSet};

/// Never paused, nor an app that has one of these among its processes: by the
/// kernel's name, cut at 15 characters.
const NEVER: [&str; 16] = [
    "nexus-comp",
    "nexus-shell",
    "nexus-session",
    "nexus-lock",
    "nexus-greeter",
    "nexus-ask",
    "nexus-tasks",
    "nexus-setup",
    "nexus-installer",
    "nexus-update",
    "nexus-appd",
    "nexus-admin",
    "nexus-remoted",
    "Xwayland",
    "wireplumber",
    "unattended-upgr",
];
/// The same, for families of names.
const NEVER_LIKE: [&str; 6] = ["pipewire", "dbus", "systemd", "xdg-", "apt", "dpkg"];
const TERMINALS: [&str; 8] = [
    "nexus-terminal",
    "foot",
    "xterm",
    "gnome-terminal-",
    "konsole",
    "alacritty",
    "kitty",
    "wezterm-gui",
];
const SHELLS: [&str; 5] = ["sh", "bash", "zsh", "fish", "dash"];

/// Where a program the person starts stands in the kernel's order
/// (`nexus_ipc::EXPENDABLE`).
const STARTED_BY_THE_PERSON: i32 = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Of the window it runs in.
    pub app_id: String,
    /// The process of that window.
    pub window: i32,
    /// The program's name, when it is a command in a terminal and not the app
    /// of the window.
    pub command: Option<String>,
    /// The program itself: what is left alone afterwards.
    pub root: i32,
    /// What to stop, as (process, start time), parents first.
    pub stop: Vec<(i32, u64)>,
    pub bytes: u64,
}

/// Who may not be paused now.
#[derive(Debug, Default)]
pub struct Spare {
    /// Programs the person just let go on.
    pub roots: HashSet<i32>,
    /// Using the camera or the microphone, or sharing the screen.
    pub busy_pids: HashSet<i32>,
    pub busy_apps: HashSet<String>,
}

fn never(name: &str) -> bool {
    NEVER.contains(&name) || NEVER_LIKE.iter().any(|n| name.starts_with(n))
}

fn is_shell(p: &Proc) -> bool {
    SHELLS.contains(&p.name.as_str())
}

/// `root` and everything under it, parents first; `members` bounds it.
fn under<'a>(
    root: &'a Proc,
    children: &HashMap<i32, Vec<&'a Proc>>,
    members: &HashSet<i32>,
) -> Vec<&'a Proc> {
    let mut all = vec![root];
    let mut i = 0;
    while i < all.len() && all.len() < 4096 {
        if let Some(c) = children.get(&all[i].pid) {
            all.extend(c.iter().filter(|p| members.contains(&p.pid)));
        }
        i += 1;
    }
    all
}

/// The shells between `p` and the terminal it was started from, top first. A
/// shell that sees its job stop takes the terminal back from it, so they are
/// stopped with it. Empty without a terminal above.
fn shells_above<'a>(procs: &'a HashMap<i32, Proc>, p: &Proc) -> Vec<&'a Proc> {
    let mut shells = Vec::new();
    for above in procs::line(procs, p.parent) {
        if is_shell(above) {
            shells.push(above);
            continue;
        }
        if TERMINALS.contains(&above.name.as_str()) {
            shells.reverse();
            return shells;
        }
        break;
    }
    Vec::new()
}

/// The program to pause, if there is one: large, growing, the person's own.
/// `before` is what each process took a few seconds ago.
pub fn choose(
    procs: &HashMap<i32, Proc>,
    windows: &[Window],
    uid: u32,
    before: &HashMap<i32, u64>,
    total: u64,
    spare: &Spare,
) -> Option<Target> {
    let large = (total / 10).max(200 << 20);
    let growing = 30 << 20;
    let owners: HashMap<i32, &str> = windows
        .iter()
        .filter(|w| w.pid > 1)
        .map(|w| (w.pid, w.app_id.as_str()))
        .collect();
    let mut children: HashMap<i32, Vec<&Proc>> = HashMap::new();
    let mut groups: HashMap<i32, HashSet<i32>> = HashMap::new();
    for p in procs.values() {
        children.entry(p.parent).or_default().push(p);
        if let Some(owner) = procs::line(procs, p.pid).find(|a| owners.contains_key(&a.pid)) {
            groups.entry(owner.pid).or_default().insert(p.pid);
        }
    }
    let mut best: Option<Target> = None;
    for (&window, members) in &groups {
        let Some(owner) = procs.get(&window) else {
            continue;
        };
        let app_id = owners[&window];
        let all = || members.iter().filter_map(|pid| procs.get(pid));
        if owner.uid != uid
            || never(&owner.name)
            || spare.busy_apps.contains(app_id)
            || members.iter().any(|pid| spare.busy_pids.contains(pid))
            || !all().any(|p| p.adj >= STARTED_BY_THE_PERSON)
        {
            continue;
        }
        // In a terminal the program is what runs in it, never the terminal.
        let mut roots = Vec::new();
        let terminal = TERMINALS.contains(&owner.name.as_str());
        if terminal {
            let mut look: Vec<&Proc> = children.get(&window).cloned().unwrap_or_default();
            while let Some(p) = look.pop() {
                if !members.contains(&p.pid) {
                    continue;
                }
                if is_shell(p) {
                    look.extend(children.get(&p.pid).into_iter().flatten());
                } else {
                    roots.push(p);
                }
            }
        } else {
            roots.push(owner);
        }
        for root in roots {
            let tree = under(root, &children, members);
            let stop: Vec<&Proc> = shells_above(procs, root)
                .into_iter()
                .chain(tree.iter().copied())
                .collect();
            // Root's and others' (a `sudo apt` in a terminal): leave it all.
            if spare.roots.contains(&root.pid)
                || stop.iter().any(|p| p.uid != uid || never(&p.name))
            {
                continue;
            }
            let bytes: u64 = tree.iter().map(|p| p.bytes).sum();
            let earlier: u64 = tree.iter().filter_map(|p| before.get(&p.pid)).sum();
            if before.is_empty() || bytes < large || bytes < earlier.saturating_add(growing) {
                continue;
            }
            if best.as_ref().is_none_or(|b| bytes > b.bytes) {
                best = Some(Target {
                    app_id: app_id.to_owned(),
                    window,
                    command: terminal.then(|| root.name.clone()),
                    root: root.pid,
                    stop: stop.iter().map(|p| (p.pid, p.start)).collect(),
                    bytes,
                });
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::tests::{list, window};

    const TOTAL: u64 = 8 << 30;

    /// Everybody took 100 MB less a few seconds ago.
    fn earlier(procs: &HashMap<i32, Proc>) -> HashMap<i32, u64> {
        procs
            .values()
            .map(|p| (p.pid, p.bytes.saturating_sub(100 << 20)))
            .collect()
    }

    fn pick(procs: &HashMap<i32, Proc>, windows: &[Window]) -> Option<Target> {
        choose(
            procs,
            windows,
            1000,
            &earlier(procs),
            TOTAL,
            &Spare::default(),
        )
    }

    fn stopped(t: &Target) -> Vec<i32> {
        t.stop.iter().map(|s| s.0).collect()
    }

    #[test]
    fn the_large_and_growing_app_with_its_helpers() {
        let procs = list(&[
            (10, 1, "firefox", 500),
            (11, 10, "Web Content", 900),
            (20, 1, "photos", 1200),
        ]);
        let windows = [window(10, "firefox"), window(20, "photos")];
        let t = pick(&procs, &windows).unwrap();
        assert_eq!((t.window, t.command.as_deref()), (10, None));
        assert_eq!(stopped(&t), [10, 11]);
        // The larger one is not growing: then the one that is.
        let mut before = earlier(&procs);
        before.insert(10, 500 << 20);
        before.insert(11, 900 << 20);
        let t = choose(&procs, &windows, 1000, &before, TOTAL, &Spare::default()).unwrap();
        assert_eq!(t.window, 20);
        // Nothing known of before: nobody is guessed at.
        assert!(
            choose(
                &procs,
                &windows,
                1000,
                &HashMap::new(),
                TOTAL,
                &Spare::default()
            )
            .is_none()
        );
        // Small ones are not the cause.
        assert!(pick(&list(&[(10, 1, "notes", 150)]), &windows).is_none());
    }

    #[test]
    fn never_the_desktop_sound_installing_or_a_call() {
        for name in [
            "nexus-comp",
            "nexus-shell",
            "nexus-lock",
            "nexus-tasks",
            "nexus-setup",
            "Xwayland",
            "pipewire-pulse",
            "wireplumber",
            "xdg-desktop-por",
            "apt-get",
            "dpkg",
            "dbus-daemon",
        ] {
            let procs = list(&[(10, 1, name, 2000)]);
            assert!(pick(&procs, &[window(10, "x")]).is_none(), "{name}");
        }
        let windows = [window(10, "x")];
        // A program that is installing software.
        let procs = list(&[(10, 1, "store", 2000), (11, 10, "apt-get", 10)]);
        assert!(pick(&procs, &windows).is_none());
        // Somebody else's, or with somebody else's in it.
        let mut procs = list(&[(10, 1, "editor", 2000), (11, 10, "helper", 10)]);
        procs.get_mut(&11).unwrap().uid = 0;
        assert!(pick(&procs, &windows).is_none());
        // Not started by the person.
        let mut procs = list(&[(10, 1, "editor", 2000)]);
        procs.get_mut(&10).unwrap().adj = 0;
        assert!(pick(&procs, &windows).is_none());
        // No window: not an app.
        assert!(pick(&list(&[(10, 1, "job", 2000)]), &[]).is_none());
        // In a call, sharing the screen, or just let go on.
        let procs = list(&[(10, 1, "meet", 2000), (11, 10, "audio", 10)]);
        for spare in [
            Spare {
                busy_pids: [11].into(),
                ..Spare::default()
            },
            Spare {
                busy_apps: ["x".into()].into(),
                ..Spare::default()
            },
            Spare {
                roots: [10].into(),
                ..Spare::default()
            },
        ] {
            assert!(
                choose(&procs, &windows, 1000, &earlier(&procs), TOTAL, &spare).is_none(),
                "{spare:?}"
            );
        }
    }

    #[test]
    fn in_a_terminal_the_command_and_its_shell_never_the_terminal() {
        let procs = list(&[
            (10, 1, "nexus-terminal", 900),
            (11, 10, "zsh", 5),
            (12, 11, "bash", 3),
            (13, 12, "python3", 1500),
            (14, 13, "worker", 100),
            (15, 10, "zsh", 5),
            (16, 15, "make", 30),
        ]);
        let windows = [window(10, "org.nexusos.Terminal")];
        let t = pick(&procs, &windows).unwrap();
        assert_eq!(t.command.as_deref(), Some("python3"));
        assert_eq!((t.root, stopped(&t)), (13, vec![11, 12, 13, 14]));
        // Only the terminal and its shell: nothing to pause.
        let procs = list(&[(10, 1, "foot", 3000), (11, 10, "bash", 900)]);
        assert!(pick(&procs, &windows).is_none());
        // `sudo apt` in a terminal is left alone.
        let mut procs = list(&[
            (10, 1, "foot", 30),
            (11, 10, "bash", 3),
            (12, 11, "sudo", 900),
        ]);
        procs.get_mut(&12).unwrap().uid = 0;
        assert!(pick(&procs, &windows).is_none());
    }

    #[test]
    fn an_app_started_from_a_terminal_takes_its_shell_with_it() {
        let procs = list(&[
            (10, 1, "foot", 30),
            (11, 10, "bash", 3),
            (12, 11, "gimp", 2000),
        ]);
        let t = pick(&procs, &[window(10, "foot"), window(12, "gimp")]).unwrap();
        assert_eq!((t.window, t.command.clone()), (12, None));
        assert_eq!(stopped(&t), [11, 12]);
    }
}
