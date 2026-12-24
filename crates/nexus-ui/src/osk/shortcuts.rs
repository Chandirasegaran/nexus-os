//! Chord lookup against the window manager's active shortcut bindings.

use super::layout::{Key, Osk};
use nexus_config::{shortcuts::effective, toml::Table};
use std::collections::HashMap;
use xkbcommon::xkb;

/// Modifier flags normalized to match `nexus-comp` shortcut bindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ChordMods {
    pub super_key: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// Actions that hold a modal switcher open until a physical modifier key is
/// released, which cannot work as a one-shot action from the on-screen keyboard.
pub fn is_held_only_action(action: &str) -> bool {
    matches!(action, "switch-next" | "switch-previous")
}

fn lower_sym(raw: u32) -> u32 {
    match raw {
        0x41..=0x5a => raw + 0x20,
        _ => raw,
    }
}

/// Parse a binding such as `"super+shift+s"` into `(ChordMods, keysym)`.
pub fn parse_combo(text: &str) -> Option<(ChordMods, u32)> {
    let mut mods = ChordMods::default();
    let mut key = None;
    for part in text.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "super" | "win" | "logo" => mods.super_key = true,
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
                key = Some(lower_sym(sym.raw()));
            }
        }
    }
    key.map(|k| (mods, k))
}

fn fixed_keysym(key: Key) -> Option<u32> {
    let name = match key {
        Key::Esc => "Escape",
        Key::Tab => "Tab",
        Key::Back => "BackSpace",
        Key::Enter => "Return",
        Key::Space => "space",
        Key::Left => "Left",
        Key::Up => "Up",
        Key::Down => "Down",
        Key::Right => "Right",
        _ => return None,
    };
    let sym = xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS);
    (sym.raw() != 0).then_some(sym.raw())
}

fn ascii_keysym(ch: char) -> Option<u32> {
    (' '..='~').contains(&ch).then(|| lower_sym(ch as u32))
}

fn chord_sym(osk: &Osk, key: Key) -> Option<u32> {
    if let Some(sym) = fixed_keysym(key) {
        return Some(sym);
    }
    let Key::Char(row, col) = key else {
        return None;
    };
    if !osk.symbols
        && let Some(sym) = osk
            .compiled()
            .and_then(|m| m.sym_for(row, col))
            .filter(|&s| s != 0)
    {
        return Some(lower_sym(sym));
    }
    let (low, _) = osk.rows().get(row)?.get(col)?.clone();
    ascii_keysym(low.chars().next()?)
}

/// Active shortcut table for the desktop on-screen keyboard.
#[derive(Debug, Clone)]
pub struct ShortcutTable {
    bindings: HashMap<(ChordMods, u32), String>,
}

impl Default for ShortcutTable {
    fn default() -> Self {
        Self::from_config(&Table::new())
    }
}

impl ShortcutTable {
    /// Build from defaults plus `[bindings]` overrides in `table`.
    pub fn from_config(table: &Table) -> Self {
        let mut bindings = HashMap::new();
        for (combo, action) in effective(table) {
            if is_held_only_action(&action) {
                continue;
            }
            if let Some(key) = parse_combo(&combo) {
                bindings.insert(key, action);
            }
        }
        Self { bindings }
    }

    /// Look up `key` pressed while `Ctrl`, `Alt`, or `Super` is active.
    pub fn lookup(&self, osk: &Osk, key: Key) -> Option<&str> {
        if !(osk.ctrl || osk.alt || osk.super_key) {
            return None;
        }
        let sym = chord_sym(osk, key)?;
        let mods = ChordMods {
            super_key: osk.super_key,
            ctrl: osk.ctrl,
            alt: osk.alt,
            shift: osk.shifted(),
        };
        self.bindings.get(&(mods, lower_sym(sym))).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osk::layout::{CompiledMap, ModMasks};

    fn map_with_tamil() -> CompiledMap {
        let rows = ["1234567890-=", "qwertyuiop[]", "asdfghjkl;'\\", "`zxcvbnm,./"];
        CompiledMap {
            keymap_text: String::new(),
            layout_names: vec!["English (US)".into(), "Tamil".into()],
            masks: ModMasks {
                shift: 1,
                ctrl: 4,
                alt: 8,
                super_key: 64,
            },
            row_evdev: Vec::new(),
            row_syms: rows
                .iter()
                .map(|r| r.chars().map(|c| c as u32).collect())
                .collect(),
            lookup: Vec::new(),
        }
    }

    fn tamil_osk() -> Osk {
        let mut o = Osk::default();
        let tamil_rows: Vec<Vec<(String, String)>> = [
            "1234567890-=",
            "ஆஈஊஐஏளறனடண[]",
            "அஇஉ்எகபமதந'",
            "`ஔஓஒஙவயல,./",
        ]
        .iter()
        .map(|r| r.chars().map(|c| (c.into(), c.into())).collect())
        .collect();
        o.set_letters_for_test("Tamil", tamil_rows, Some(map_with_tamil()));
        o
    }

    #[test]
    fn a_shortcut_that_starts_a_program() {
        let own: Table = "[bindings]\n\"super+j\" = \"app:org.nexusos.Clock\"\n\"super+e\" = \"none\"\n"
            .parse()
            .unwrap();
        let table = ShortcutTable::from_config(&own);
        let mut o = tamil_osk();
        o.super_key = true;
        assert_eq!(table.lookup(&o, Key::Char(2, 6)), Some("app:org.nexusos.Clock"));
        assert_eq!(table.lookup(&o, Key::Char(1, 2)), None);
    }

    #[test]
    fn default_chords_and_unbound_ctrl_c() {
        let table = ShortcutTable::default();
        let mut o = tamil_osk();
        o.super_key = true;
        // Row 1, col 2 is `e` on first layout (even while Tamil is shown).
        assert_eq!(table.lookup(&o, Key::Char(1, 2)), Some("files"));

        // Super+Shift+S -> snip
        o.tap_shift();
        assert_eq!(table.lookup(&o, Key::Char(2, 1)), Some("snip"));

        // Shift alone (no Ctrl/Alt/Super) is never a chord.
        o.super_key = false;
        assert_eq!(table.lookup(&o, Key::Char(2, 1)), None);

        // Ctrl+C is unbound so it reaches the program.
        o.shift = Default::default();
        o.ctrl = true;
        assert_eq!(table.lookup(&o, Key::Char(3, 3)), None);
    }

    #[test]
    fn user_overrides_and_held_only_exclusions() {
        let own: Table = "[bindings]\n\"super+e\" = \"none\"\n\"super+g\" = \"files\"\n\"alt+q\" = \"switch-next\"\n"
            .parse()
            .unwrap_or_default();
        let table = ShortcutTable::from_config(&own);
        let mut o = tamil_osk();
        o.super_key = true;
        assert_eq!(table.lookup(&o, Key::Char(1, 2)), None);
        assert_eq!(table.lookup(&o, Key::Char(2, 4)), Some("files"));

        // Switcher actions are left out so Alt+Tab never leaves a switcher open.
        o.super_key = false;
        o.alt = true;
        assert_eq!(table.lookup(&o, Key::Tab), None);
        assert_eq!(table.lookup(&o, Key::Char(1, 0)), None);

        // Super+Tab (overview) is a single toggle and stays bound.
        o.alt = false;
        o.super_key = true;
        assert_eq!(table.lookup(&o, Key::Tab), Some("overview"));
    }

    #[test]
    fn symbols_mode_chords_use_sign_keysyms() {
        let table = ShortcutTable::default();
        let mut o = tamil_osk();
        o.symbols = true;
        o.super_key = true;
        // Row 0 col 0 in signs is '1' -> taskbar-1
        assert_eq!(table.lookup(&o, Key::Char(0, 0)), Some("taskbar-1"));
        // Row 2 col 5 in signs is '.' -> emoji
        assert_eq!(table.lookup(&o, Key::Char(2, 5)), Some("emoji"));
    }
}
