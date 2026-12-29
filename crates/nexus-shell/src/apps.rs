//! The installed applications, and which windows are whose.

use nexus_ipc::WindowInfo;
use nexus_launcher::{DesktopEntry, parse_desktop_entry};
use std::{collections::BTreeMap, path::PathBuf, process::Command};

#[derive(Debug, Clone)]
pub struct App {
    /// The desktop file's name without `.desktop`.
    pub id: String,
    pub entry: DesktopEntry,
    /// The desktop file's other actions, in its order.
    pub actions: Vec<Action>,
}

/// A `[Desktop Action …]` of a desktop file.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub id: String,
    pub name: String,
    pub exec: String,
}

/// The actions the `Actions=` key lists, with their names and commands.
pub fn actions_of(src: &str) -> Vec<Action> {
    let mut listed: Vec<&str> = Vec::new();
    let mut found: BTreeMap<&str, (String, String)> = BTreeMap::new();
    let mut section = "";
    for line in src.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if section == "Desktop Entry" && key == "Actions" {
            listed = value.split(';').filter(|a| !a.is_empty()).collect();
        } else if let Some(id) = section.strip_prefix("Desktop Action ") {
            let action = found.entry(id).or_default();
            match key {
                "Name" => value.clone_into(&mut action.0),
                "Exec" => action.1 = nexus_launcher::strip_field_codes(value),
                _ => {}
            }
        }
    }
    listed
        .into_iter()
        .filter_map(|id| {
            let (name, exec) = found.get(id)?;
            (!name.is_empty() && !exec.is_empty()).then(|| Action {
                id: id.to_owned(),
                name: name.clone(),
                exec: exec.clone(),
            })
        })
        .collect()
}

#[derive(Debug, Clone, Default)]
pub struct Catalogue {
    /// Sorted by name.
    pub apps: Vec<App>,
}

const TERMINALS: [&str; 2] = ["org.nexusos.Terminal", "foot"];
/// The same browser under the names Mozilla and Debian give it.
const BROWSERS: [&str; 2] = ["firefox", "firefox-esr"];

/// Programs that are part of another's plumbing, not something to offer.
const HIDDEN: [&str; 4] = [
    "foot-server",
    "footclient",
    "org.freedesktop.Xwayland",
    // Starts with the desktop; its configuration stays in the list.
    "org.fcitx.Fcitx5",
];

impl Catalogue {
    /// `dirs` are XDG data directories, the user's first; a file in an
    /// earlier one hides a later one of the same name.
    pub fn load(dirs: &[PathBuf]) -> Self {
        let mut found: BTreeMap<String, Option<(DesktopEntry, Vec<Action>)>> = BTreeMap::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(dir.join("applications")) else {
                continue;
            };
            for file in entries.flatten() {
                let path = file.path();
                if path.extension().is_none_or(|e| e != "desktop") {
                    continue;
                }
                let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                found.entry(id.to_owned()).or_insert_with(|| {
                    std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|t| Some((parse_desktop_entry(&t)?, actions_of(&t))))
                });
            }
        }
        let mut apps: Vec<App> = found
            .into_iter()
            .filter(|(id, _)| !HIDDEN.contains(&id.as_str()))
            .filter_map(|(id, entry)| entry.map(|(entry, actions)| App { id, entry, actions }))
            .collect();
        for app in &mut apps {
            if TERMINALS.contains(&app.id.as_str()) {
                app.entry.name = "Terminal".into();
            }
        }
        apps.sort_by_key(|a| a.entry.name.to_lowercase());
        Self { apps }
    }

    fn exact(&self, id: &str) -> Option<&App> {
        self.apps.iter().find(|a| a.id == id)
    }

    /// The terminal behind the one Terminal pin: ours, else foot.
    pub fn terminal(&self) -> Option<&App> {
        TERMINALS.iter().find_map(|id| self.exact(id))
    }

    /// The application with this id; either terminal's id means the one in use.
    pub fn get(&self, id: &str) -> Option<&App> {
        if TERMINALS.contains(&id) {
            return self.terminal();
        }
        let browser = BROWSERS.contains(&id);
        self.exact(id).or_else(|| {
            browser
                .then(|| BROWSERS.iter().find_map(|id| self.exact(id)))
                .flatten()
        })
    }

    /// The application a window with this `app_id` belongs to.
    pub fn of_window(&self, app_id: &str) -> Option<&App> {
        if TERMINALS.contains(&app_id) {
            return self.terminal().or_else(|| self.exact(app_id));
        }
        let low = app_id.to_lowercase();
        self.get(app_id)
            .or_else(|| self.apps.iter().find(|a| a.entry.wm_class == app_id))
            .or_else(|| {
                self.apps.iter().find(|a| {
                    let id = a.id.to_lowercase();
                    id == low || id.rsplit('.').next() == Some(&low)
                })
            })
    }

    pub fn name_of(&self, app_id: &str) -> String {
        // The portal's own question window has no menu entry.
        if app_id == "org.nexusos.portal" {
            return "NexusOS".into();
        }
        self.of_window(app_id)
            .map_or_else(|| app_id.to_owned(), |a| a.entry.name.clone())
    }
}

/// Words of an `Exec` line: quotes group, `\` escapes.
pub fn split(exec: &str) -> Vec<String> {
    let mut words = Vec::new();
    let (mut word, mut quoted, mut any) = (String::new(), false, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' => word.extend(chars.next()),
            c if c.is_whitespace() && !quoted => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    words
}

/// Start a program in its own session and reap it when it ends.
pub fn spawn(words: &[String]) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let (program, args) = words.split_first().ok_or(std::io::ErrorKind::NotFound)?;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .process_group(0);
    if let Some(home) = std::env::var_os("HOME") {
        command.current_dir(home);
    }
    nexus_ipc::pass_to(&mut command);
    nexus_ipc::expendable(&mut command);
    let mut child = command.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub fn in_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

impl App {
    pub fn command(&self) -> Vec<String> {
        self.command_of(&self.entry.exec)
    }

    /// Start another one: its own new-window action when it has one.
    pub fn new_window(&self) -> Vec<String> {
        match self.action_new_window() {
            Some(a) => self.command_of(&a.exec),
            None => self.command(),
        }
    }

    fn action_new_window(&self) -> Option<&Action> {
        self.actions.iter().find(|a| is_new_window(a))
    }

    /// The actions to list besides the new window.
    pub fn other_actions(&self) -> impl Iterator<Item = &Action> {
        self.actions.iter().filter(|a| !is_new_window(a))
    }

    /// One of its actions' `Exec` lines, ready to run.
    pub fn command_of(&self, exec: &str) -> Vec<String> {
        let mut words = split(exec);
        if self.entry.terminal {
            let ours = in_path("nexus-terminal");
            let terminal = if ours { "nexus-terminal" } else { "foot" };
            words.splice(0..0, [terminal, "-e"].map(str::to_owned));
        }
        words
    }
}

fn is_new_window(action: &Action) -> bool {
    action.id.eq_ignore_ascii_case("new-window") || action.id.eq_ignore_ascii_case("NewWindow")
}

/// One button of the task bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    /// The desktop file id, or the windows' `app_id` when there is none.
    pub id: String,
    pub name: String,
    pub pinned: bool,
    /// Bottom first, as the compositor lists them.
    pub windows: Vec<WindowInfo>,
}

impl Task {
    pub fn focused(&self) -> bool {
        self.windows.iter().any(|w| w.focused && !w.minimized)
    }
}

/// Pinned apps that are installed, then anything else that has a window.
pub fn tasks(apps: &Catalogue, pins: &[String], windows: &[WindowInfo]) -> Vec<Task> {
    let mut tasks: Vec<Task> = pins
        .iter()
        .filter_map(|id| apps.get(id))
        .map(|a| Task {
            id: a.id.clone(),
            name: a.entry.name.clone(),
            pinned: true,
            windows: Vec::new(),
        })
        .collect();
    let mut by_age: Vec<&WindowInfo> = windows.iter().collect();
    by_age.sort_by_key(|w| w.id);
    for w in by_age {
        let id = apps
            .of_window(&w.app_id)
            .map_or_else(|| w.app_id.clone(), |a| a.id.clone());
        if !tasks.iter().any(|t| t.id == id) {
            tasks.push(Task {
                name: apps.name_of(&w.app_id),
                id,
                pinned: false,
                windows: Vec::new(),
            });
        }
    }
    // Windows keep the compositor's stacking order within their button.
    for w in windows {
        let id = apps
            .of_window(&w.app_id)
            .map_or_else(|| w.app_id.clone(), |a| a.id.clone());
        if let Some(t) = tasks.iter_mut().find(|t| t.id == id) {
            t.windows.push(w.clone());
        }
    }
    tasks
}

#[derive(Debug, Clone, PartialEq)]
pub enum Click {
    Launch(String),
    Ask(nexus_ipc::Request),
}

/// As on Windows: start it, bring it forward, or put it away.
pub fn click(task: &Task) -> Click {
    use nexus_ipc::Request;
    if let Some(w) = task.windows.iter().find(|w| w.focused && !w.minimized) {
        return Click::Ask(Request::Minimize { id: w.id });
    }
    let shown = task.windows.iter().rev().find(|w| !w.minimized);
    match shown.or(task.windows.last()) {
        Some(w) => Click::Ask(Request::Focus { id: w.id }),
        None => Click::Launch(task.id.clone()),
    }
}

/// Move `id` before `before` in the pinned list.
pub fn reorder(pins: &mut Vec<String>, id: &str, before: &str) {
    let (Some(from), Some(to)) = (
        pins.iter().position(|p| p == id),
        pins.iter().position(|p| p == before),
    ) else {
        return;
    };
    let item = pins.remove(from);
    pins.insert(to, item);
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn catalogue(ids: &[&str]) -> Catalogue {
        Catalogue {
            apps: ids
                .iter()
                .map(|id| App {
                    id: (*id).into(),
                    entry: parse_desktop_entry(&format!(
                        "[Desktop Entry]\nType=Application\nName={id}\nExec={id} --x %U\n"
                    ))
                    .unwrap(),
                    actions: Vec::new(),
                })
                .collect(),
        }
    }

    pub fn window(id: u64, app_id: &str, focused: bool, minimized: bool) -> WindowInfo {
        WindowInfo {
            id,
            title: format!("window {id}"),
            app_id: app_id.into(),
            output: String::new(),
            workspace: 0,
            rect: Default::default(),
            state: "floating".into(),
            focused,
            minimized,
            above: false,
            x11: false,
            decorated: true,
            pid: 0,
        }
    }

    #[test]
    fn pins_that_are_not_installed_are_left_out() {
        let apps = catalogue(&["foot", "org.example.Editor"]);
        let pins = ["nexus-files".to_string(), "foot".to_string()];
        let open = [
            window(3, "editor", false, false),
            window(4, "xterm", false, false),
        ];
        let t = tasks(&apps, &pins, &open);
        let ids: Vec<&str> = t.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["foot", "org.example.Editor", "xterm"]);
        assert_eq!(click(&t[0]), Click::Launch("foot".into()));
    }

    #[test]
    fn click_focuses_or_minimizes_and_pins_reorder() {
        let apps = catalogue(&["foot"]);
        let pins = ["foot".to_string()];
        let open = [
            window(1, "foot", false, false),
            window(2, "foot", true, false),
        ];
        let t = tasks(&apps, &pins, &open);
        assert_eq!(
            click(&t[0]),
            Click::Ask(nexus_ipc::Request::Minimize { id: 2 })
        );
        let t = tasks(&apps, &pins, &[window(1, "foot", false, true)]);
        assert_eq!(
            click(&t[0]),
            Click::Ask(nexus_ipc::Request::Focus { id: 1 })
        );
        let mut pins: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        reorder(&mut pins, "c", "a");
        assert_eq!(pins, ["c", "a", "b"]);
        reorder(&mut pins, "x", "a");
        assert_eq!(pins, ["c", "a", "b"]);
    }

    #[test]
    fn either_terminal_is_the_one_terminal_button() {
        let apps = catalogue(&["foot", "org.nexusos.Terminal"]);
        let pins = ["foot".to_string()];
        let open = [
            window(1, "foot", false, false),
            window(2, "org.nexusos.Terminal", false, false),
        ];
        let t = tasks(&apps, &pins, &open);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].id, "org.nexusos.Terminal");
        assert_eq!(t[0].windows.len(), 2);
        assert_eq!(
            catalogue(&["foot"]).get("org.nexusos.Terminal").unwrap().id,
            "foot"
        );
    }

    #[test]
    fn desktop_actions_and_the_new_window() {
        let file = "[Desktop Entry]\nType=Application\nName=Term\nExec=term\n\
            Actions=new-window;new-tab;gone;\n\
            [Desktop Action new-window]\nName=New Window\nExec=term --new-window %U\n\
            [Desktop Action new-tab]\nName=New Tab\nExec=term --new-tab\n";
        let app = App {
            id: "term".into(),
            entry: parse_desktop_entry(file).unwrap(),
            actions: actions_of(file),
        };
        assert_eq!(app.new_window(), ["term", "--new-window"]);
        let others: Vec<&str> = app.other_actions().map(|a| a.name.as_str()).collect();
        assert_eq!(others, ["New Tab"]);
        assert_eq!(catalogue(&["x"]).apps[0].new_window(), ["x", "--x"]);
    }

    #[test]
    fn exec_lines_split() {
        assert_eq!(split(r#"a "b c" d\ e"#), ["a", "b c", "d e"]);
        assert_eq!(catalogue(&["x"]).apps[0].command(), ["x", "--x"]);
    }
}
