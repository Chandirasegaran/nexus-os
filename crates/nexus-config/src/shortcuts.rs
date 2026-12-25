//! The keyboard shortcuts: what the window manager binds unless the person's
//! settings say otherwise, the same in words, and how Settings changes them.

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
    ("super+shift+Up", "window-to-upper-output"),
    ("super+shift+Down", "window-to-lower-output"),
    ("super+d", "show-desktop"),
    ("super+m", "minimize-all"),
    ("super+shift+m", "restore-all"),
    ("alt+Tab", "switch-next"),
    ("alt+shift+Tab", "switch-previous"),
    ("super+Tab", "overview"),
    ("super+ctrl+o", "on-screen-keyboard"),
    ("super+ctrl+d", "workspace-new"),
    ("super+ctrl+F4", "workspace-close"),
    ("super+ctrl+Left", "workspace-left"),
    ("super+ctrl+Right", "workspace-right"),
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
    ("super+j", "join-windows"),
    ("super+alt+Left", "join-gap-left"),
    ("super+alt+Right", "join-gap-right"),
    ("super+alt+Up", "join-gap-up"),
    ("super+alt+Down", "join-gap-down"),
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
    ("XF86KbdBrightnessUp", "kbdlight-up"),
    ("XF86KbdBrightnessDown", "kbdlight-down"),
    ("XF86KbdLightOnOff", "kbdlight-toggle"),
    ("XF86AudioPlay", "media-play-pause"),
    ("XF86AudioPause", "media-pause"),
    ("XF86AudioStop", "media-stop"),
    ("XF86AudioNext", "media-next"),
    ("XF86AudioPrev", "media-previous"),
    ("XF86Calculator", "calculator"),
    ("XF86RFKill", "airplane-mode"),
    ("XF86WLAN", "airplane-mode"),
];

/// Keys that cannot be moved, taken or switched off: the way to lock the
/// screen and to the secure menu.
pub const FIXED: &[(&str, &str)] = &[("super+l", "lock"), ("ctrl+alt+Delete", "secure-menu")];

/// An action of its own that starts the program with this desktop id.
pub const APP: &str = "app:";

/// Everything that does something today, in groups and in words.
pub const GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "Windows",
        &[
            ("close-window", "Close the window"),
            ("snap-left", "Snap the window to the left"),
            ("snap-right", "Snap the window to the right"),
            ("snap-up", "Maximize the window"),
            ("snap-down", "Restore or minimize the window"),
            ("snap-layouts", "Choose a snap layout"),
            ("fullscreen", "Full screen"),
            ("always-on-top", "Keep the window on top"),
            ("window-to-left-output", "Move the window to the screen on the left"),
            ("window-to-right-output", "Move the window to the screen on the right"),
            ("window-to-upper-output", "Move the window to the screen above"),
            ("window-to-lower-output", "Move the window to the screen below"),
            ("show-desktop", "Show the desktop"),
            ("minimize-all", "Minimize all windows"),
            ("restore-all", "Restore all windows"),
        ],
    ),
    (
        "Switching and workspaces",
        &[
            ("switch-next", "Next window"),
            ("switch-previous", "Previous window"),
            ("overview", "Overview of windows"),
            ("join-windows", "Join or separate windows"),
            ("join-gap-left", "Move the gap between joined windows left"),
            ("join-gap-right", "Move the gap between joined windows right"),
            ("join-gap-up", "Move the gap between joined windows up"),
            ("join-gap-down", "Move the gap between joined windows down"),
            ("workspace-new", "New workspace"),
            ("workspace-close", "Close the workspace"),
            ("workspace-left", "Workspace on the left"),
            ("workspace-right", "Workspace on the right"),
        ],
    ),
    (
        "Search and panels",
        &[
            ("search", "Search"),
            ("search-centre", "Search in the middle of the screen"),
            ("run", "Run a command"),
            ("quick-settings", "Quick settings"),
            ("notifications", "Notifications and calendar"),
            ("widgets", "Widgets"),
            ("clipboard-history", "Clipboard history"),
            ("emoji", "Emoji panel"),
            ("on-screen-keyboard", "On-screen keyboard"),
            ("power-menu", "Quick menu"),
            ("in-use", "What is using the camera or microphone"),
            ("focus-taskbar", "Keyboard to the task bar"),
            ("focus-status", "Keyboard to the status bar"),
            ("project-screen", "Choose how to use a second screen"),
            ("connect-device", "Cast to a screen or speaker"),
        ],
    ),
    (
        "Programs and system",
        &[
            ("settings", "Open Settings"),
            ("files", "Open Files"),
            ("task-manager", "Task manager"),
            ("calculator", "Calculator"),
            ("lock", "Lock the screen"),
            ("secure-menu", "Power and sign-out menu"),
            ("next-layout", "Next keyboard layout"),
        ],
    ),
    (
        "Screen pictures",
        &[
            ("snip", "Snipping tool"),
            ("snip-screen", "Picture of the screen"),
            ("screenshot-screen", "Save a picture of the screen at once"),
            ("record-screen", "Record the screen"),
        ],
    ),
    (
        "Task bar",
        &[
            ("taskbar-1", "First app of the task bar"),
            ("taskbar-2", "Second app of the task bar"),
            ("taskbar-3", "Third app of the task bar"),
            ("taskbar-4", "Fourth app of the task bar"),
            ("taskbar-5", "Fifth app of the task bar"),
            ("taskbar-6", "Sixth app of the task bar"),
            ("taskbar-7", "Seventh app of the task bar"),
            ("taskbar-8", "Eighth app of the task bar"),
            ("taskbar-9", "Ninth app of the task bar"),
        ],
    ),
    (
        "Special keys",
        &[
            ("volume-up", "Volume up"),
            ("volume-down", "Volume down"),
            ("volume-mute", "Mute the sound"),
            ("volume-mic-mute", "Mute the microphone"),
            ("brightness-up", "Brighter screen"),
            ("brightness-down", "Darker screen"),
            ("kbdlight-up", "Brighter keyboard"),
            ("kbdlight-down", "Darker keyboard"),
            ("kbdlight-toggle", "Keyboard light"),
            ("media-play-pause", "Play or pause"),
            ("media-pause", "Pause"),
            ("media-stop", "Stop"),
            ("media-next", "Next track"),
            ("media-previous", "Previous track"),
            ("airplane-mode", "Airplane mode"),
        ],
    ),
];

/// The words of an action, or `None` for one that is not listed.
pub fn words(action: &str) -> Option<&'static str> {
    GROUPS
        .iter()
        .flat_map(|g| g.1)
        .find(|a| a.0 == action)
        .map(|a| a.1)
}

/// `super+shift+s` as people read it: `Win + Shift + S`.
pub fn shown(combo: &str) -> String {
    combo
        .split('+')
        .map(|part| {
            let part = part.trim();
            match part.to_ascii_lowercase().as_str() {
                "super" | "logo" | "win" => "Win".to_owned(),
                "ctrl" | "control" => "Ctrl".to_owned(),
                "alt" => "Alt".to_owned(),
                "shift" => "Shift".to_owned(),
                "period" => ".".to_owned(),
                "comma" => ",".to_owned(),
                "slash" => "/".to_owned(),
                "minus" => "-".to_owned(),
                "equal" => "=".to_owned(),
                "plus" => "Plus".to_owned(),
                "space" => "Space".to_owned(),
                "print" => "Print Screen".to_owned(),
                k if k.chars().count() == 1 => k.to_uppercase(),
                k if k.starts_with("xf86") => part
                    .get(4..)
                    .unwrap_or_default()
                    .replace("Audio", "Audio ")
                    .replace("MonBrightness", "Brightness ")
                    + " key",
                _ => part.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// Two spellings of the same keys give the same text.
pub fn norm(combo: &str) -> String {
    let (mut mods, mut key) = ([false; 4], String::new());
    for part in combo.split('+').map(|p| p.trim().to_ascii_lowercase()) {
        match part.as_str() {
            "super" | "logo" | "win" => mods[0] = true,
            "ctrl" | "control" => mods[1] = true,
            "alt" => mods[2] = true,
            "shift" => mods[3] = true,
            _ => key = part,
        }
    }
    let mut out = String::new();
    for (on, name) in mods.iter().zip(["super+", "ctrl+", "alt+", "shift+"]) {
        if *on {
            out.push_str(name);
        }
    }
    out + &key
}

fn fixed(combo: &str) -> Option<&'static str> {
    FIXED
        .iter()
        .find(|f| norm(f.0) == norm(combo))
        .map(|f| f.1)
}

/// Why these keys cannot be a shortcut, in words, or `None` when they can.
pub fn refused(combo: &str) -> Option<String> {
    let n = norm(combo);
    let parts: Vec<&str> = n.split('+').collect();
    let (key, mods) = parts.split_last().map_or(("", &[][..]), |(k, m)| (*k, m));
    let function = key
        .strip_prefix('f')
        .is_some_and(|d| d.parse::<u8>().is_ok());
    if let Some(action) = fixed(combo) {
        return Some(format!(
            "{} stays with \u{201c}{}\u{201d}.",
            shown(combo),
            words(action).unwrap_or(action)
        ));
    }
    if function && mods.contains(&"ctrl") && mods.contains(&"alt") {
        return Some(format!("{} switches text consoles.", shown(combo)));
    }
    let alone = function
        || key.starts_with("xf86")
        || matches!(key, "print" | "pause" | "menu" | "scroll_lock");
    let held = mods.iter().any(|m| *m != "shift");
    (!held && !alone).then(|| {
        format!(
            "{} alone would stop you typing. Hold Win, Ctrl or Alt.",
            shown(combo)
        )
    })
}

/// The keys in use and what they do: the defaults with the person's
/// `[bindings]` over them.
pub fn effective(table: &Table) -> Vec<(String, String)> {
    let mut bound: Vec<(String, String)> = DEFAULTS
        .iter()
        .map(|(k, a)| ((*k).to_owned(), (*a).to_owned()))
        .collect();
    if let Some(own) = table.get("bindings").and_then(|b| b.as_table()) {
        for (combo, action) in own {
            let Some(action) = action.as_str() else {
                continue;
            };
            // The window manager refuses these lines too.
            if fixed(combo).is_some_and(|f| f != action) {
                continue;
            }
            let n = norm(combo);
            bound.retain(|(k, _)| norm(k) != n);
            if action != "none" {
                bound.push((combo.clone(), action.to_owned()));
            }
        }
    }
    bound
}

/// The keys of one action.
pub fn keys_of(bound: &[(String, String)], action: &str) -> Vec<String> {
    bound
        .iter()
        .filter(|(_, a)| a == action)
        .map(|(k, _)| k.clone())
        .collect()
}

/// What the keys do now.
pub fn taken<'a>(bound: &'a [(String, String)], combo: &str) -> Option<&'a str> {
    let n = norm(combo);
    bound
        .iter()
        .find(|(k, _)| norm(k) == n)
        .map(|(_, a)| a.as_str())
}

/// Give `action` the keys `combo` in place of its own. With `swap`, whatever
/// had them gets the old keys of `action`. Fixed keys are never touched.
pub fn assign(bound: &mut Vec<(String, String)>, action: &str, combo: &str, swap: bool) {
    if fixed(combo).is_some() {
        return;
    }
    let victim = taken(bound, combo)
        .filter(|a| *a != action)
        .map(str::to_owned);
    let old: Vec<String> = keys_of(bound, action)
        .into_iter()
        .filter(|k| fixed(k).is_none())
        .collect();
    let n = norm(combo);
    bound.retain(|(k, a)| norm(k) != n && (a != action || fixed(k).is_some()));
    bound.push((combo.to_owned(), action.to_owned()));
    if swap
        && let Some(victim) = victim
        && let Some(back) = old.iter().find(|k| norm(k) != n)
    {
        bound.push((back.clone(), victim));
    }
}

/// Take all keys from `action`, the fixed ones excepted.
pub fn off(bound: &mut Vec<(String, String)>, action: &str) {
    bound.retain(|(k, a)| a != action || fixed(k).is_some());
}

/// Back to the keys `action` has out of the box, from whatever holds them now.
pub fn reset(bound: &mut Vec<(String, String)>, action: &str) {
    off(bound, action);
    for (combo, a) in DEFAULTS.iter().filter(|d| d.1 == action) {
        if fixed(combo).is_some() {
            continue;
        }
        let n = norm(combo);
        bound.retain(|(k, _)| norm(k) != n);
        bound.push(((*combo).to_owned(), (*a).to_owned()));
    }
}

/// Write `bound` to the settings file's `[bindings]`: only what differs from
/// the defaults, and no section at all when nothing does.
pub fn store(table: &mut Table, bound: &[(String, String)]) {
    let mut own = Table::new();
    for (combo, _) in DEFAULTS {
        if taken(bound, combo).is_none() {
            own.insert((*combo).to_owned(), "none".into());
        }
    }
    for (combo, action) in bound {
        let default = DEFAULTS
            .iter()
            .any(|d| d.1 == action && norm(d.0) == norm(combo));
        if !default {
            own.insert(combo.clone(), action.clone().into());
        }
    }
    if own.is_empty() {
        table.remove("bindings");
    } else {
        table.insert("bindings".to_owned(), own.into());
    }
}

/// How many actions have keys.
pub fn count(table: &Table) -> usize {
    let mut actions: Vec<String> = effective(table).into_iter().map(|b| b.1).collect();
    actions.sort();
    actions.dedup();
    actions.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(text: &str) -> Table {
        text.parse().unwrap_or_default()
    }

    #[test]
    fn every_listed_action_has_words_once_and_defaults_read() {
        let mut seen: Vec<&str> = GROUPS.iter().flat_map(|g| g.1).map(|a| a.0).collect();
        let n = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), n);
        assert_eq!(shown("super+shift+s"), "Win + Shift + S");
        assert_eq!(shown("XF86AudioMute"), "Audio Mute key");
        assert_eq!(norm("Shift+CTRL+super+T"), "super+ctrl+shift+t");
    }

    #[test]
    fn the_users_own_lines_win_but_lock_stays() {
        let t = own("[bindings]\n\"super+l\" = \"none\"\n\"super+g\" = \"lock\"\n\
                     \"ctrl+alt+Delete\" = \"files\"\n\"super+d\" = \"none\"\n");
        let b = effective(&t);
        assert_eq!(keys_of(&b, "lock"), ["super+l", "super+g"]);
        assert_eq!(taken(&b, "ctrl+alt+Delete"), Some("secure-menu"));
        assert_eq!(taken(&b, "super+d"), None);
        let mut b = b;
        off(&mut b, "lock");
        assert_eq!(keys_of(&b, "lock"), ["super+l"]);
        assign(&mut b, "files", "super+l", true);
        assert_eq!(taken(&b, "super+l"), Some("lock"));
    }

    #[test]
    fn change_swap_off_reset_and_only_the_difference_is_stored() {
        let mut table = Table::new();
        let mut b = effective(&table);
        store(&mut table, &b);
        assert!(table.is_empty());
        // Files takes Settings' keys, Settings gets Files' in return.
        assign(&mut b, "files", "super+i", true);
        assert_eq!(keys_of(&b, "files"), ["super+i"]);
        assert_eq!(keys_of(&b, "settings"), ["super+e"]);
        off(&mut b, "overview");
        assign(&mut b, "app:firefox-esr", "super+g", false);
        store(&mut table, &b);
        let read = effective(&table);
        assert_eq!(keys_of(&read, "files"), ["super+i"]);
        assert_eq!(keys_of(&read, "settings"), ["super+e"]);
        assert!(keys_of(&read, "overview").is_empty());
        assert_eq!(taken(&read, "super+g"), Some("app:firefox-esr"));
        assert_eq!(table["bindings"].as_table().map(|t| t.len()), Some(4));
        let mut b = read;
        for a in ["files", "settings", "overview", "app:firefox-esr"] {
            reset(&mut b, a);
        }
        store(&mut table, &b);
        assert!(table.is_empty(), "{table:?}");
    }

    #[test]
    fn keys_that_would_stop_typing_are_refused() {
        for bad in ["a", "shift+a", "Return", "super+l", "ctrl+alt+Delete", "ctrl+alt+F2"] {
            assert!(refused(bad).is_some(), "{bad}");
        }
        for good in ["super+a", "ctrl+alt+t", "F9", "Print", "XF86Mail", "alt+F4"] {
            assert!(refused(good).is_none(), "{good}");
        }
    }
}
