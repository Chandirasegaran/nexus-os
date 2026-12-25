//! The configurable shortcut table and the "tap Win alone" rule.

use nexus_config::shortcuts::DEFAULTS;
use smithay::input::keyboard::{Keysym, xkb};
use std::{collections::HashMap, time::Duration};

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
    OutputUp,
    OutputDown,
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
    /// Join the windows of this workspace, or separate them.
    Join,
    /// Move a gap between joined windows, left, right, up or down.
    GapLeft,
    GapRight,
    GapUp,
    GapDown,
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
    ("window-to-upper-output", Action::OutputUp),
    ("window-to-lower-output", Action::OutputDown),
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
    ("join-windows", Action::Join),
    ("join-gap-left", Action::GapLeft),
    ("join-gap-right", Action::GapRight),
    ("join-gap-up", Action::GapUp),
    ("join-gap-down", Action::GapDown),
];

impl Action {
    pub fn parse(name: &str) -> Option<Self> {
        if let Some(id) = name.strip_prefix(nexus_config::shortcuts::APP) {
            // A desktop file's name, never a path: the shell starts it.
            let fine = !id.is_empty()
                && !id.starts_with('.')
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
            return fine.then(|| Action::Shell(name.to_owned()));
        }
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
            || s.starts_with("kbdlight-")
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

/// The keys as the settings file and Settings write them.
pub fn combo_name(mods: Mods, sym: Keysym) -> String {
    let mut out = String::new();
    for (on, name) in [
        (mods.logo, "super+"),
        (mods.ctrl, "ctrl+"),
        (mods.alt, "alt+"),
        (mods.shift, "shift+"),
    ] {
        if on {
            out.push_str(name);
        }
    }
    out + &xkb::keysym_get_name(lower(sym))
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
            // Lock and the secure menu cannot be lost, whatever the file says.
            if nexus_config::shortcuts::FIXED
                .iter()
                .any(|f| f.1 != action && parse_combo(f.0) == Some(key))
            {
                errors.push(format!("{combo:?} stays as it is"));
                continue;
            }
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

/// Ctrl pressed and let go twice, quickly and with nothing else in between.
#[derive(Debug, Default)]
pub struct CtrlTwice {
    /// When the Ctrl now held went down, if nothing happened since.
    down: Option<Duration>,
    /// When the press before it went down.
    first: Option<Duration>,
}

/// From the first press to the second.
const TWICE: Duration = Duration::from_millis(400);

impl CtrlTwice {
    /// Feed every key. True when the second clean press is let go.
    pub fn key(&mut self, is_ctrl: bool, pressed: bool, others: bool, now: Duration) -> bool {
        if !is_ctrl || (pressed && others) {
            self.cancel();
        } else if pressed {
            self.down = Some(now);
        } else if let Some(down) = self.down.take() {
            if self
                .first
                .is_some_and(|first| down.saturating_sub(first) <= TWICE)
            {
                self.first = None;
                return true;
            }
            self.first = Some(down);
        }
        false
    }

    /// A click or scroll: not a clean press.
    pub fn cancel(&mut self) {
        *self = Self::default();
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
    fn programs_lock_and_names() {
        assert_eq!(
            Action::parse("app:org.nexusos.Files"),
            Some(Action::Shell("app:org.nexusos.Files".into()))
        );
        for bad in ["app:", "app:../x", "app:a b", "app:/bin/sh"] {
            assert_eq!(Action::parse(bad), None, "{bad}");
        }
        let mut t = Table::default();
        let errors = t.apply([
            ("super+l".into(), "none".into()),
            ("ctrl+alt+Delete".into(), "files".into()),
        ]);
        assert_eq!(errors.len(), 2);
        assert_eq!(
            t.get(m(true, false, false, false), Keysym::l),
            Some(&Action::Shell("lock".into()))
        );
        let name = combo_name(m(true, false, false, true), Keysym::S);
        assert_eq!(name, "super+shift+s");
        assert_eq!(parse_combo(&name).map(|c| c.1), Some(Keysym::s));
    }

    #[test]
    fn ctrl_twice() {
        let ms = Duration::from_millis;
        let mut c = CtrlTwice::default();
        let mut feed = |ctrl, down, at| c.key(ctrl, down, false, ms(at));
        assert!(!feed(true, true, 0) && !feed(true, false, 80));
        assert!(!feed(true, true, 200) && feed(true, false, 260));
        // Ctrl+C, then Ctrl+V: a letter in between is no clean press.
        assert!(!feed(true, true, 1000) && !feed(false, true, 1050));
        assert!(!feed(false, false, 1060) && !feed(true, false, 1070));
        assert!(!feed(true, true, 1100) && !feed(true, false, 1150));
        // Too slow.
        assert!(!feed(true, true, 2000) && !feed(true, false, 2050));
        assert!(!feed(true, true, 2500) && !feed(true, false, 2550));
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
