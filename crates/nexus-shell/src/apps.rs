//! The task bar's applications: what is pinned, what is running, what a click
//! does, and where each button is.

use nexus_ipc::{Rect, Request, WindowInfo};
use shell_core::{icons::IconId, theme};

/// Square task bar buttons.
pub const BUTTON: f32 = 46.0;
pub const SEARCH_WIDTH: f32 = 150.0;
pub const SPACING: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Icon {
    Shell(IconId),
    Browser,
}

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    /// The Wayland app id of its windows.
    pub app_id: String,
    pub icon: Icon,
    /// What to run when it has no window; empty until the program exists.
    pub command: &'static [&'static str],
}

fn pinned() -> impl Iterator<Item = App> {
    let app = |app_id: &str, icon, command| App {
        app_id: app_id.to_owned(),
        icon,
        command,
    };
    [
        app("nexus-files", Icon::Shell(IconId::Files), &[][..]),
        app("nexus-notes", Icon::Shell(IconId::Notes), &[]),
        app("foot", Icon::Shell(IconId::Terminal), &["foot"]),
        app("firefox-esr", Icon::Browser, &["firefox-esr"]),
        app("nexus-photos", Icon::Shell(IconId::Photos), &[]),
        app("nexus-music", Icon::Shell(IconId::Music), &[]),
        app("nexus-calendar", Icon::Shell(IconId::Calendar), &[]),
        app("nexus-settings", Icon::Shell(IconId::Settings), &[]),
    ]
    .into_iter()
}

/// Pinned apps, then anything else that has a window.
pub fn entries(windows: &[WindowInfo]) -> Vec<App> {
    let mut apps: Vec<App> = pinned().collect();
    let mut others: Vec<&WindowInfo> = windows.iter().collect();
    // Keep their order steady while the stacking order changes.
    others.sort_by_key(|w| w.id);
    for w in others {
        if !apps.iter().any(|a| a.app_id == w.app_id) {
            apps.push(App {
                app_id: w.app_id.clone(),
                icon: Icon::Shell(IconId::Doc),
                command: &[],
            });
        }
    }
    apps
}

/// How a button looks: no pip, a dot, or a bar for the focused app.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pip {
    None,
    Open,
    Focused,
}

pub fn pip(app: &App, windows: &[WindowInfo]) -> Pip {
    let mine = || windows.iter().filter(|w| w.app_id == app.app_id);
    if mine().any(|w| w.focused && !w.minimized) {
        Pip::Focused
    } else if mine().next().is_some() {
        Pip::Open
    } else {
        Pip::None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Click {
    Run(&'static [&'static str]),
    Ask(Request),
    Nothing,
}

/// As on Windows: start it, bring it forward, or put it away.
pub fn click(app: &App, windows: &[WindowInfo]) -> Click {
    // The compositor lists windows bottom first, so the last one is on top.
    let mine: Vec<&WindowInfo> = windows.iter().filter(|w| w.app_id == app.app_id).collect();
    if let Some(w) = mine.iter().find(|w| w.focused && !w.minimized) {
        return Click::Ask(Request::Minimize { id: w.id });
    }
    let shown = mine.iter().rev().find(|w| !w.minimized);
    match shown.or(mine.last()) {
        Some(w) => Click::Ask(Request::Focus { id: w.id }),
        None if app.command.is_empty() => Click::Nothing,
        None => Click::Run(app.command),
    }
}

/// Where the Start button and each app button are, on a bar along the bottom
/// of `output`. The middle group is centred: Start, search, then the apps.
pub fn button_rects(output: Rect, apps: usize) -> (Rect, Vec<Rect>) {
    let width = BUTTON + SEARCH_WIDTH + apps as f32 * BUTTON + (apps as f32 + 1.0) * SPACING;
    let left = output.x as f32 + (output.w as f32 - width) / 2.0;
    let top = output.y as f32 + output.h as f32 - (theme::TASK_BAR_HEIGHT as f32 + BUTTON) / 2.0;
    let rect = |x: f32| Rect {
        x: x.round() as i32,
        y: top.round() as i32,
        w: BUTTON as i32,
        h: BUTTON as i32,
    };
    let first = left + BUTTON + SEARCH_WIDTH + 2.0 * SPACING;
    let buttons = (0..apps)
        .map(|i| rect(first + i as f32 * (BUTTON + SPACING)))
        .collect();
    (rect(left), buttons)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, app_id: &str, focused: bool, minimized: bool) -> WindowInfo {
        WindowInfo {
            id,
            title: String::new(),
            app_id: app_id.into(),
            output: String::new(),
            workspace: 0,
            rect: Rect::default(),
            state: "floating".into(),
            focused,
            minimized,
            above: false,
            x11: false,
            decorated: true,
        }
    }

    #[test]
    fn click_runs_focuses_or_minimizes() {
        let apps = entries(&[]);
        let terminal = apps.iter().find(|a| a.app_id == "foot").unwrap();
        assert_eq!(click(terminal, &[]), Click::Run(&["foot"]));
        assert_eq!(pip(terminal, &[]), Pip::None);
        let open = [
            window(1, "foot", false, false),
            window(2, "foot", true, false),
        ];
        assert_eq!(
            click(terminal, &open),
            Click::Ask(Request::Minimize { id: 2 })
        );
        assert_eq!(pip(terminal, &open), Pip::Focused);
        let away = [window(1, "foot", false, true)];
        assert_eq!(click(terminal, &away), Click::Ask(Request::Focus { id: 1 }));
        assert_eq!(pip(terminal, &away), Pip::Open);
    }

    #[test]
    fn unknown_apps_get_a_button_and_rects_are_centred() {
        let apps = entries(&[window(7, "xterm", false, false)]);
        assert_eq!(apps.last().unwrap().app_id, "xterm");
        let output = Rect {
            x: 100,
            y: 0,
            w: 1280,
            h: 800,
        };
        let (start, buttons) = button_rects(output, apps.len());
        let last = buttons.last().unwrap();
        let centre = (start.x + last.x + last.w) / 2;
        assert!((centre - (100 + 640)).abs() <= 1, "{centre}");
        assert_eq!(start.y, 800 - 53);
    }
}
