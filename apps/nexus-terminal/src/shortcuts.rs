//! Every shortcut, its default (the same as Ptyxis) and the user's changes.

use iced::keyboard::{Key, Modifiers, key::Named};
use std::collections::BTreeMap;

macro_rules! actions {
    ($($variant:ident $name:literal $title:literal $keys:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Action { $($variant),* }

        /// Name, title and default key of every action.
        pub const ACTIONS: &[(Action, &str, &str, &str)] =
            &[$((Action::$variant, $name, $title, $keys)),*];
    };
}

actions! {
    NewTab "new-tab" "New tab" "ctrl+shift+t";
    NewWindow "new-window" "New window" "ctrl+shift+n";
    CloseTab "close-tab" "Close tab or pane" "ctrl+shift+w";
    CloseWindow "close-window" "Close window" "ctrl+shift+q";
    CloseOtherTabs "close-other-tabs" "Close other tabs" "";
    UndoClose "undo-close-tab" "Reopen closed tab" "ctrl+shift+alt+t";
    Copy "copy-clipboard" "Copy" "ctrl+shift+c";
    Paste "paste-clipboard" "Paste" "ctrl+shift+v";
    SelectAll "select-all" "Select all" "ctrl+shift+a";
    SelectNone "select-none" "Select none" "";
    Search "search" "Find" "ctrl+shift+f";
    SearchNext "search-next" "Find next" "ctrl+shift+g";
    SearchPrevious "search-previous" "Find previous" "ctrl+shift+h";
    ZoomIn "zoom-in" "Larger text" "ctrl+plus";
    ZoomOut "zoom-out" "Smaller text" "ctrl+minus";
    ZoomReset "zoom-one" "Normal text size" "ctrl+0";
    Fullscreen "toggle-fullscreen" "Full screen" "f11";
    Overview "tab-overview" "All tabs" "ctrl+shift+o";
    PreviousTab "move-previous-tab" "Previous tab" "ctrl+pageup";
    NextTab "move-next-tab" "Next tab" "ctrl+pagedown";
    MoveLeft "move-tab-left" "Move tab left" "ctrl+shift+pageup";
    MoveRight "move-tab-right" "Move tab right" "ctrl+shift+pagedown";
    Detach "detach-tab" "Move tab to a new window" "";
    Pin "pin-tab" "Pin tab" "";
    Rename "set-title" "Rename tab" "";
    Tab1 "focus-tab-1" "Tab 1" "alt+1";
    Tab2 "focus-tab-2" "Tab 2" "alt+2";
    Tab3 "focus-tab-3" "Tab 3" "alt+3";
    Tab4 "focus-tab-4" "Tab 4" "alt+4";
    Tab5 "focus-tab-5" "Tab 5" "alt+5";
    Tab6 "focus-tab-6" "Tab 6" "alt+6";
    Tab7 "focus-tab-7" "Tab 7" "alt+7";
    Tab8 "focus-tab-8" "Tab 8" "alt+8";
    Tab9 "focus-tab-9" "Tab 9" "alt+9";
    Tab10 "focus-tab-10" "Tab 10" "alt+0";
    LastTab "focus-tab-last" "Last tab" "";
    SplitRight "split-right" "Split side by side" "ctrl+shift+r";
    SplitDown "split-down" "Split top and bottom" "ctrl+shift+d";
    NextPane "next-pane" "Next pane" "ctrl+shift+e";
    Preferences "preferences" "Preferences" "ctrl+comma";
    Shortcuts "show-keyboard-shortcuts" "Keyboard shortcuts" "ctrl+question";
    Menu "primary-menu" "Menu" "f10";
    PopupMenu "popup-menu" "Context menu" "shift+f10";
    TabMenu "tab-menu" "Tab menu" "alt+comma";
    ReadOnly "read-only" "Read only" "";
    Reset "reset" "Reset" "";
    ResetClear "reset-and-clear" "Reset and clear" "";
    Details "tab-details" "Tab details" "";
    Containers "containers" "Open in container" "";
}

pub const DIGIT_TABS: [Action; 10] = {
    use Action::*;
    [Tab1, Tab2, Tab3, Tab4, Tab5, Tab6, Tab7, Tab8, Tab9, Tab10]
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combo {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub logo: bool,
    /// Lower case: "t", "pageup", "plus".
    pub key: String,
}

impl Combo {
    pub fn parse(s: &str) -> Option<Self> {
        let mut c = Combo {
            ctrl: false,
            shift: false,
            alt: false,
            logo: false,
            key: String::new(),
        };
        for part in s.to_ascii_lowercase().split('+') {
            match part.trim() {
                "ctrl" => c.ctrl = true,
                "shift" => c.shift = true,
                "alt" => c.alt = true,
                "super" => c.logo = true,
                "" => return None,
                k if c.key.is_empty() => c.key = k.into(),
                _ => return None,
            }
        }
        (!c.key.is_empty()).then_some(c)
    }

    pub fn label(&self) -> String {
        let mut s = String::new();
        for (on, name) in [
            (self.logo, "Super+"),
            (self.ctrl, "Ctrl+"),
            (self.shift, "Shift+"),
            (self.alt, "Alt+"),
        ] {
            if on {
                s.push_str(name);
            }
        }
        let mut k = self.key.chars();
        if let Some(first) = k.next() {
            s.extend(first.to_uppercase());
            s.push_str(k.as_str());
        }
        s
    }

    /// Whether a key press is this combination. `key` is the key without
    /// modifiers applied, `modified` with Shift applied.
    pub fn matches(&self, key: &Key, modified: &Key, m: Modifiers) -> bool {
        if self.ctrl != m.control() || self.alt != m.alt() || self.logo != m.logo() {
            return false;
        }
        // "+" and "?" are typed with Shift on many keyboards.
        let symbol = matches!(self.key.as_str(), "plus" | "minus" | "question" | "comma");
        if !symbol && self.shift != m.shift() {
            return false;
        }
        let is = |k: &Key| key_name(k).is_some_and(|n| n == self.key);
        if symbol {
            is(modified) || is(key) || (self.key == "plus" && key_name(key).as_deref() == Some("="))
        } else {
            is(key)
        }
    }
}

pub fn key_name(key: &Key) -> Option<String> {
    Some(match key {
        Key::Character(c) => match c.as_str() {
            "+" => "plus".into(),
            "-" => "minus".into(),
            "?" => "question".into(),
            "," => "comma".into(),
            c => c.to_lowercase(),
        },
        Key::Named(n) => match n {
            Named::F1 => "f1".into(),
            Named::F2 => "f2".into(),
            Named::F10 => "f10".into(),
            Named::F11 => "f11".into(),
            Named::F12 => "f12".into(),
            other => format!("{other:?}").to_ascii_lowercase(),
        },
        Key::Unidentified => return None,
    })
}

#[derive(Debug, Clone, Default)]
pub struct Bindings(Vec<(Action, Combo)>);

impl Bindings {
    pub fn new(user: &BTreeMap<String, String>) -> Self {
        Self(
            ACTIONS
                .iter()
                .filter_map(|&(action, name, _, default)| {
                    let text = user.get(name).map_or(default, String::as_str);
                    Some((action, Combo::parse(text)?))
                })
                .collect(),
        )
    }

    pub fn find(&self, key: &Key, modified: &Key, m: Modifiers) -> Option<Action> {
        self.0
            .iter()
            .find(|(_, c)| c.matches(key, modified, m))
            .map(|(a, _)| *a)
    }

    pub fn label(&self, action: Action) -> String {
        self.0
            .iter()
            .find(|(a, _)| *a == action)
            .map_or_else(String::new, |(_, c)| c.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn defaults_match_and_can_be_changed() {
        let b = Bindings::new(&BTreeMap::new());
        let cs = Modifiers::CTRL | Modifiers::SHIFT;
        assert_eq!(b.find(&ch("t"), &ch("T"), cs), Some(Action::NewTab));
        assert_eq!(b.find(&ch("t"), &ch("t"), Modifiers::CTRL), None);
        assert_eq!(b.find(&ch("="), &ch("+"), cs), Some(Action::ZoomIn));
        assert_eq!(b.find(&ch("/"), &ch("?"), cs), Some(Action::Shortcuts));
        assert_eq!(
            b.find(&ch("1"), &ch("1"), Modifiers::ALT),
            Some(Action::Tab1)
        );
        assert_eq!(
            b.find(
                &Key::Named(Named::F11),
                &Key::Named(Named::F11),
                Modifiers::empty()
            ),
            Some(Action::Fullscreen)
        );
        let user = BTreeMap::from([
            ("new-tab".into(), "ctrl+t".into()),
            ("search".into(), "".into()),
        ]);
        let b = Bindings::new(&user);
        assert_eq!(
            b.find(&ch("t"), &ch("t"), Modifiers::CTRL),
            Some(Action::NewTab)
        );
        assert_eq!(b.find(&ch("f"), &ch("F"), cs), None);
        assert_eq!(b.label(Action::NewTab), "Ctrl+T");
    }

    #[test]
    fn no_two_defaults_are_the_same() {
        for (i, a) in ACTIONS.iter().enumerate() {
            for b in &ACTIONS[i + 1..] {
                assert!(a.3.is_empty() || a.3 != b.3, "{} and {}", a.1, b.1);
                assert_ne!(a.1, b.1);
            }
        }
    }
}
