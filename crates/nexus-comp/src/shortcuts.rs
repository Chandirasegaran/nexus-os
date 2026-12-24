//! The configurable shortcut table and the "tap Win alone" rule.

use smithay::input::keyboard::{Keysym, xkb};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Mods {
    pub logo: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// What a shortcut does. Names are what the config file and IPC use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Close,
    SnapLeft,
    SnapRight,
    SnapUp,
    SnapDown,
    OutputLeft,
    OutputRight,
    ShowDesktop,
    MinimizeAll,
    RestoreAll,
    SwitchNext,
    SwitchPrevious,
    Overview,
    WorkspaceNew,
    WorkspaceClose,
    WorkspaceLeft,
    WorkspaceRight,
    NextLayout,
    Fullscreen,
    AlwaysOnTop,
    /// Not the window manager's job: passed to the shell over IPC.
    Shell(String),
}

const OWN: &[(&str, Action)] = &[
    ("close-window", Action::Close),
    ("snap-left", Action::SnapLeft),
    ("snap-right", Action::SnapRight),
    ("snap-up", Action::SnapUp),
    ("snap-down", Action::SnapDown),
    ("window-to-left-output", Action::OutputLeft),
    ("window-to-right-output", Action::OutputRight),
    ("show-desktop", Action::ShowDesktop),
    ("minimize-all", Action::MinimizeAll),
    ("restore-all", Action::RestoreAll),
    ("switch-next", Action::SwitchNext),
    ("switch-previous", Action::SwitchPrevious),
    ("overview", Action::Overview),
    ("workspace-new", Action::WorkspaceNew),
    ("workspace-close", Action::WorkspaceClose),
    ("workspace-left", Action::WorkspaceLeft),
    ("workspace-right", Action::WorkspaceRight),
    ("next-layout", Action::NextLayout),
    ("fullscreen", Action::Fullscreen),
    ("always-on-top", Action::AlwaysOnTop),
];

impl Action {
    pub fn parse(name: &str) -> Option<Self> {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return None;
        }
        Some(
            OWN.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, a)| a.clone())
                .unwrap_or_else(|| Action::Shell(name.to_owned())),
        )
    }

    /// Lock and the secure attention keys work even when an app inhibits shortcuts.
    pub fn beats_inhibit(&self) -> bool {
        matches!(self, Action::Shell(s) if s == "lock" || s == "secure-menu")
    }

    /// Allowed while the screen is locked.
    pub fn works_locked(&self) -> bool {
        // A password may need the other keyboard layout.
        matches!(self, Action::NextLayout)
            || matches!(self, Action::Shell(s)
            if s.starts_with("volume-") || s.starts_with("brightness-") || s.starts_with("media-")
            || s == "lock")
    }

    /// Keys that step a level keep stepping while held.
    pub fn repeats_held(&self) -> bool {
        matches!(self, Action::Shell(s) if matches!(
            s.as_str(),
            "volume-up" | "volume-down" | "brightness-up" | "brightness-down"
        ))
    }

    pub fn repeats_in_switcher(&self) -> bool {
        matches!(self, Action::SwitchNext | Action::SwitchPrevious)
    }
}

const DEFAULTS: &[(&str, &str)] = &[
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

/// Parses `super+shift+s`. Modifier names are not case sensitive.
pub fn parse_combo(text: &str) -> Option<(Mods, Keysym)> {
    let mut mods = Mods::default();
    let mut key = None;
    for part in text.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "super" | "win" | "logo" => mods.logo = true,
            "ctrl" | "control" => mods.ctrl = true,
            "alt" => mods.alt = true,
            "shift" => mods.shift = true,
            _ => {
                if key.is_some() || part.is_empty() {
                    return None;
                }
                let sym = xkb::keysym_from_name(part, xkb::KEYSYM_NO_FLAGS);
                let sym = if sym.raw() == 0 {
                    xkb::keysym_from_name(part, xkb::KEYSYM_CASE_INSENSITIVE)
                } else {
                    sym
                };
                if sym.raw() == 0 {
                    return None;
                }
                key = Some(lower(sym));
            }
        }
    }
    key.map(|k| (mods, k))
}

/// Letters match whether or not Shift or Caps Lock is on.
pub fn lower(sym: Keysym) -> Keysym {
    match sym.raw() {
        r @ 0x41..=0x5a => Keysym::new(r + 0x20),
        _ => sym,
    }
}

#[derive(Debug, Clone)]
pub struct Table {
    bindings: HashMap<(Mods, Keysym), Action>,
}

impl Default for Table {
    fn default() -> Self {
        let mut t = Table {
            bindings: HashMap::new(),
        };
        for (combo, action) in DEFAULTS {
            if let (Some(c), Some(a)) = (parse_combo(combo), Action::parse(action)) {
                t.bindings.insert(c, a);
            }
        }
        t
    }
}

impl Table {
    pub fn get(&self, mods: Mods, sym: Keysym) -> Option<&Action> {
        self.bindings.get(&(mods, lower(sym)))
    }

    /// Apply the user's lines over the defaults. `"none"` removes a binding.
    /// Bad lines are reported and skipped.
    pub fn apply(&mut self, lines: impl IntoIterator<Item = (String, String)>) -> Vec<String> {
        let mut errors = Vec::new();
        for (combo, action) in lines {
            let Some(key) = parse_combo(&combo) else {
                errors.push(format!("unknown keys {combo:?}"));
                continue;
            };
            if action == "none" {
                self.bindings.remove(&key);
            } else if let Some(a) = Action::parse(&action) {
                self.bindings.insert(key, a);
            } else {
                errors.push(format!("bad action name {action:?} for {combo:?}"));
            }
        }
        errors
    }
}

/// Decides whether releasing Win should open Start.
#[derive(Debug, Default)]
pub struct WinTap {
    armed: bool,
}

impl WinTap {
    /// Feed every key. Returns true when Win was tapped alone.
    pub fn key(&mut self, is_super: bool, pressed: bool, other_keys_held: bool) -> bool {
        if is_super {
            if pressed {
                self.armed = !other_keys_held;
                false
            } else {
                std::mem::take(&mut self.armed)
            }
        } else {
            self.armed = false;
            false
        }
    }

    /// A click or scroll while Win is held also cancels the tap.
    pub fn cancel(&mut self) {
        self.armed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(logo: bool, ctrl: bool, alt: bool, shift: bool) -> Mods {
        Mods {
            logo,
            ctrl,
            alt,
            shift,
        }
    }

    #[test]
    fn every_default_parses_and_none_collide() {
        for (combo, action) in DEFAULTS {
            assert!(parse_combo(combo).is_some(), "{combo}");
            assert!(Action::parse(action).is_some(), "{action}");
        }
        assert_eq!(Table::default().bindings.len(), DEFAULTS.len());
    }

    #[test]
    fn shifted_letters_and_user_overrides() {
        let mut t = Table::default();
        let s = xkb::keysym_from_name("S", xkb::KEYSYM_NO_FLAGS);
        assert_eq!(
            t.get(m(true, false, false, true), s),
            Some(&Action::Shell("snip".into()))
        );
        let errors = t.apply([
            ("super+d".into(), "none".into()),
            ("ctrl+super+T".into(), "fullscreen".into()),
            ("super+bogus".into(), "lock".into()),
            ("super+g".into(), "Not Valid".into()),
        ]);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert_eq!(t.get(m(true, false, false, false), Keysym::d), None);
        assert_eq!(
            t.get(m(true, true, false, false), Keysym::t),
            Some(&Action::Fullscreen)
        );
        assert!(Action::Shell("lock".into()).beats_inhibit());
        assert!(!Action::Close.beats_inhibit());
    }

    #[test]
    fn win_tap() {
        let mut t = WinTap::default();
        assert!(!t.key(true, true, false));
        assert!(t.key(true, false, false), "tap");
        t.key(true, true, false);
        t.key(false, true, true);
        t.key(false, false, true);
        assert!(!t.key(true, false, false), "used with another key");
        t.key(true, true, false);
        t.cancel();
        assert!(!t.key(true, false, false));
        t.key(true, true, true);
        assert!(!t.key(true, false, false), "pressed while others held");
    }
}
