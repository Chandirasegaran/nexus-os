//! The keyboard shortcuts: what the window manager binds unless the person's
//! settings say otherwise, and the same in words for Settings.

use crate::toml::Table;

/// Keys and the name of what they do.
pub const DEFAULTS: &[(&str, &str)] = &[
    ("alt+F4", "close-window"),
    ("super+Left", "snap-left"),
    ("super+Right", "snap-right"),
    ("super+Up", "snap-up"),
    ("super+Down", "snap-down"),
    ("super+shift+Left", "window-to-left-output"),
    ("super+shift+Right", "window-to-right-output"),
    ("super+d", "show-desktop"),
    ("super+m", "minimize-all"),
    ("super+shift+m", "restore-all"),
    ("alt+Tab", "switch-next"),
    ("alt+shift+Tab", "switch-previous"),
    ("super+Tab", "overview"),
    ("super+ctrl+d", "workspace-new"),
    ("super+ctrl+F4", "workspace-close"),
    ("super+ctrl+Left", "workspace-left"),
    ("super+ctrl+Right", "workspace-right"),
    ("super+ctrl+o", "on-screen-keyboard"),
    ("super+space", "next-layout"),
    // Phase 2 and later: recognised now, handled by the shell.
    ("super+s", "search"),
    ("super+q", "search"),
    ("alt+space", "search-centre"),
    ("super+z", "snap-layouts"),
    ("super+t", "focus-taskbar"),
    ("super+b", "focus-status"),
    ("super+shift+i", "in-use"),
    ("super+a", "quick-settings"),
    ("super+n", "notifications"),
    ("super+w", "widgets"),
    ("super+v", "clipboard-history"),
    ("super+period", "emoji"),
    ("super+r", "run"),
    ("super+x", "power-menu"),
    ("super+p", "project-screen"),
    ("super+k", "connect-device"),
    ("super+l", "lock"),
    ("ctrl+alt+Delete", "secure-menu"),
    ("ctrl+shift+Escape", "task-manager"),
    ("super+e", "files"),
    ("super+i", "settings"),
    ("super+shift+s", "snip"),
    ("Print", "snip-screen"),
    ("super+Print", "screenshot-screen"),
    ("super+shift+r", "record-screen"),
    ("super+plus", "magnifier-in"),
    ("super+equal", "magnifier-in"),
    ("super+minus", "magnifier-out"),
    ("super+Escape", "magnifier-off"),
    ("super+1", "taskbar-1"),
    ("super+2", "taskbar-2"),
    ("super+3", "taskbar-3"),
    ("super+4", "taskbar-4"),
    ("super+5", "taskbar-5"),
    ("super+6", "taskbar-6"),
    ("super+7", "taskbar-7"),
    ("super+8", "taskbar-8"),
    ("super+9", "taskbar-9"),
    ("XF86AudioRaiseVolume", "volume-up"),
    ("XF86AudioLowerVolume", "volume-down"),
    ("XF86AudioMute", "volume-mute"),
    ("XF86AudioMicMute", "volume-mic-mute"),
    ("XF86MonBrightnessUp", "brightness-up"),
    ("XF86MonBrightnessDown", "brightness-down"),
    ("XF86AudioPlay", "media-play-pause"),
    ("XF86AudioPause", "media-pause"),
    ("XF86AudioStop", "media-stop"),
    ("XF86AudioNext", "media-next"),
    ("XF86AudioPrev", "media-previous"),
    ("XF86Calculator", "calculator"),
    ("XF86RFKill", "airplane-mode"),
    ("XF86WLAN", "airplane-mode"),
];

/// What a person can read for each action that does something today. Hardware
/// keys are not listed, and neither are actions nothing answers to yet.
const WORDS: &[(&str, &str)] = &[
    ("search", "Search"),
    ("search-centre", "Search in the middle of the screen"),
    ("settings", "Open Settings"),
    ("files", "Open Files"),
    ("run", "Run a command"),
    ("lock", "Lock the screen"),
    ("secure-menu", "Power and sign-out menu"),
    ("task-manager", "Task manager"),
    ("power-menu", "Quick menu"),
    ("quick-settings", "Quick settings"),
    ("notifications", "Notifications and calendar"),
    ("widgets", "Widgets"),
    ("clipboard-history", "Clipboard history"),
    ("emoji", "Emoji panel"),
    ("on-screen-keyboard", "On-screen keyboard"),
    ("snip", "Snipping tool"),
    ("snip-screen", "Picture of the screen"),
    ("record-screen", "Record the screen"),
    ("close-window", "Close the window"),
    ("snap-left", "Snap the window to the left"),
    ("snap-right", "Snap the window to the right"),
    ("snap-up", "Maximize the window"),
    ("snap-down", "Restore or minimize the window"),
    ("snap-layouts", "Choose a snap layout"),
    ("window-to-left-output", "Move the window to the screen on the left"),
    ("window-to-right-output", "Move the window to the screen on the right"),
    ("fullscreen", "Full screen"),
    ("always-on-top", "Keep the window on top"),
    ("show-desktop", "Show the desktop"),
    ("minimize-all", "Minimize all windows"),
    ("restore-all", "Restore all windows"),
    ("switch-next", "Next window"),
    ("switch-previous", "Previous window"),
    ("overview", "Overview of windows"),
    ("workspace-new", "New workspace"),
    ("workspace-close", "Close the workspace"),
    ("workspace-left", "Workspace on the left"),
    ("workspace-right", "Workspace on the right"),
    ("next-layout", "Next keyboard layout"),
    ("project-screen", "Choose how to use a second screen"),
    ("in-use", "What is using the camera or microphone"),
    ("focus-taskbar", "Keyboard to the task bar"),
    ("focus-status", "Keyboard to the status bar"),
    ("taskbar-1", "Open the first app of the task bar (1 to 9)"),
];

/// `super+shift+s` as people read it: `Win + Shift + S`.
fn shown(combo: &str) -> String {
    combo
        .split('+')
        .map(|part| match part.trim().to_ascii_lowercase().as_str() {
            "super" | "logo" | "win" => "Win".to_owned(),
            "ctrl" | "control" => "Ctrl".to_owned(),
            "alt" => "Alt".to_owned(),
            "shift" => "Shift".to_owned(),
            "period" => ".".to_owned(),
            "space" => "Space".to_owned(),
            "print" => "Print Screen".to_owned(),
            k if k.chars().count() == 1 => k.to_uppercase(),
            _ => part.trim().to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn canonical(combo: &str) -> (bool, bool, bool, bool, String) {
    let (mut logo, mut ctrl, mut alt, mut shift) = (false, false, false, false);
    let mut key = String::new();
    for part in combo.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "super" | "logo" | "win" => logo = true,
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            other => key = other.to_owned(),
        }
    }
    (logo, ctrl, alt, shift, key)
}

/// Active `(combo, action)` bindings: defaults with `[bindings]` overrides applied.
pub fn active(table: &Table) -> Vec<(String, String)> {
    let mut bound: Vec<(String, String)> = DEFAULTS
        .iter()
        .map(|(k, a)| ((*k).to_owned(), (*a).to_owned()))
        .collect();
    let same = |a: &str, b: &str| canonical(a) == canonical(b);
    if let Some(own) = table.get("bindings").and_then(|b| b.as_table()) {
        for (combo, action) in own {
            let Some(action) = action.as_str() else {
                continue;
            };
            bound.retain(|(k, _)| !same(k, combo));
            if action != "none" {
                bound.push((combo.clone(), action.to_owned()));
            }
        }
    }
    bound
}

/// Each shortcut in use: what it does and its keys. `table` is the settings
/// file, whose `[bindings]` go over the defaults.
pub fn list(table: &Table) -> Vec<(String, String)> {
    let bound = active(table);
    let mut out = vec![("Open Start".to_owned(), "Win".to_owned())];
    for (action, words) in WORDS {
        let keys: Vec<String> = bound
            .iter()
            .filter(|(_, a)| a == action)
            .map(|(k, _)| shown(k))
            .collect();
        if !keys.is_empty() {
            out.push(((*words).to_owned(), keys.join(", ")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_in_words_and_the_users_own_lines_win() {
        let all = list(&Table::new());
        let keys = |t: &[(String, String)], w: &str| t.iter().find(|r| r.0 == w).map(|r| r.1.clone());
        assert_eq!(keys(&all, "Snipping tool").as_deref().map(|k| k.starts_with("Win + Shift + S")), Some(true));
        assert_eq!(keys(&all, "Search").as_deref(), Some("Win + S, Win + Q"));
        let own: Table = "[bindings]\n\"super+l\" = \"none\"\n\"super+g\" = \"lock\"\n\"ctrl+super+o\" = \"none\"\n"
            .parse()
            .unwrap_or_default();
        assert_eq!(keys(&list(&own), "Lock the screen").as_deref(), Some("Win + G"));
        assert_eq!(keys(&list(&own), "On-screen keyboard"), None);
    }
}
