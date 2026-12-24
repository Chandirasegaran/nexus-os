//! Pure on-screen keyboard state, XKB layout loading, and repeat logic.

use std::time::{Duration, Instant};
use xkbcommon::xkb;

pub const GAP: f32 = 4.0;
pub const PAD: f32 = 8.0;
pub const MIN_KEY_HEIGHT: f32 = 44.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Row and place in [`Osk::rows`].
    Char(usize, usize),
    Shift,
    Ctrl,
    Alt,
    Super,
    Symbols,
    Esc,
    Tab,
    Back,
    Enter,
    Space,
    Left,
    Up,
    Down,
    Right,
    Hide,
}

impl Key {
    pub fn is_modifier(self) -> bool {
        matches!(self, Self::Shift | Self::Ctrl | Self::Alt | Self::Super)
    }

    pub fn is_control(self) -> bool {
        !matches!(self, Self::Char(..) | Self::Space)
    }

    pub fn is_repeatable(self) -> bool {
        matches!(
            self,
            Self::Back | Self::Left | Self::Up | Self::Down | Self::Right
        )
    }

    /// Linux evdev keycode for fixed non-character keys.
    pub fn evdev(self) -> Option<u32> {
        match self {
            Self::Esc => Some(1),
            Self::Back => Some(14),
            Self::Tab => Some(15),
            Self::Enter => Some(28),
            Self::Space => Some(57),
            Self::Up => Some(103),
            Self::Left => Some(105),
            Self::Right => Some(106),
            Self::Down => Some(108),
            _ => None,
        }
    }
}

/// Lower and upper letters of one key.
pub type Cap = (String, String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShiftState {
    #[default]
    Off,
    /// Applies to the next key, then returns to `Off`.
    Once,
    /// Stays active until Shift is tapped again.
    Locked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModMasks {
    pub shift: u32,
    pub ctrl: u32,
    pub alt: u32,
    pub super_key: u32,
}

/// Keymap data extracted from libxkbcommon without holding non-Send pointers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledMap {
    pub keymap_text: String,
    pub layout_names: Vec<String>,
    pub masks: ModMasks,
    pub row_evdev: Vec<Vec<u32>>,
    /// First-layout level-0 keysyms for each key in `ROWS`.
    pub row_syms: Vec<Vec<u32>>,
    /// `(group, level, evdev, char)` for every printable key in `ROWS`.
    pub lookup: Vec<(u32, u32, u32, char)>,
}

impl CompiledMap {
    pub fn group_for(&self, name: &str) -> u32 {
        self.layout_names
            .iter()
            .position(|n| n == name)
            .unwrap_or(0) as u32
    }

    pub fn evdev_for(&self, row: usize, col: usize) -> Option<u32> {
        self.row_evdev.get(row)?.get(col).copied()
    }

    pub fn sym_for(&self, row: usize, col: usize) -> Option<u32> {
        self.row_syms.get(row)?.get(col).copied()
    }

    /// Find `(evdev, needs_shift, group)` to type `ch`, preferring `preferred_group`.
    pub fn find_char(&self, ch: char, preferred_group: u32) -> Option<(u32, bool, u32)> {
        for level in [0u32, 1] {
            if let Some(&(_, _, evdev, _)) = self
                .lookup
                .iter()
                .find(|&&(g, l, _, c)| g == preferred_group && l == level && c == ch)
            {
                return Some((evdev, level == 1, preferred_group));
            }
        }
        for level in [0u32, 1] {
            if let Some(&(g, _, evdev, _)) = self
                .lookup
                .iter()
                .find(|&&(_, l, _, c)| l == level && c == ch)
            {
                return Some((evdev, level == 1, g));
            }
        }
        None
    }
}

/// The physical rows, by the names every keymap has.
pub const ROWS: [&[&str]; 4] = [
    &[
        "AE01", "AE02", "AE03", "AE04", "AE05", "AE06", "AE07", "AE08", "AE09", "AE10", "AE11",
        "AE12",
    ],
    &[
        "AD01", "AD02", "AD03", "AD04", "AD05", "AD06", "AD07", "AD08", "AD09", "AD10", "AD11",
        "AD12",
    ],
    &[
        "AC01", "AC02", "AC03", "AC04", "AC05", "AC06", "AC07", "AC08", "AC09", "AC10", "AC11",
        "BKSL",
    ],
    &[
        "TLDE", "AB01", "AB02", "AB03", "AB04", "AB05", "AB06", "AB07", "AB08", "AB09", "AB10",
    ],
];

pub const SIGNS: [[&str; 2]; 4] = [
    ["1234567890-=", "!@#$%^&*()_+"],
    ["[]{}<>/\\|`~", "[]{}<>/\\|`~"],
    [";:'\",.?!@#&", ";:'\",.?!@#&"],
    ["+-*/=_$%^()", "+-*/=_$%^()"],
];

pub fn symbol_rows() -> Vec<Vec<Cap>> {
    SIGNS
        .iter()
        .map(|[low, high]| {
            low.chars()
                .zip(high.chars())
                .map(|(l, h)| (l.to_string(), h.to_string()))
                .collect()
        })
        .collect()
}

fn mod_mask(idx: xkb::ModIndex) -> u32 {
    if idx == xkb::MOD_INVALID || idx >= 32 {
        0
    } else {
        1u32 << idx
    }
}

fn compile_map_data(map: &xkb::Keymap) -> CompiledMap {
    let num_layouts = map.num_layouts();
    let layout_names = (0..num_layouts)
        .map(|i| map.layout_get_name(i).to_owned())
        .collect();
    let masks = ModMasks {
        shift: mod_mask(map.mod_get_index(&xkb::MOD_NAME_SHIFT)),
        ctrl: mod_mask(map.mod_get_index(&xkb::MOD_NAME_CTRL)),
        alt: mod_mask(map.mod_get_index(&xkb::MOD_NAME_ALT)),
        super_key: mod_mask(map.mod_get_index(&xkb::MOD_NAME_LOGO)),
    };
    let mut row_evdev = Vec::with_capacity(ROWS.len());
    let mut row_syms = Vec::with_capacity(ROWS.len());
    let mut lookup = Vec::new();
    for row in ROWS {
        let mut codes = Vec::with_capacity(row.len());
        let mut syms = Vec::with_capacity(row.len());
        for code_name in row {
            let Some(key) = map.key_by_name(*code_name) else {
                continue;
            };
            let evdev = key.raw().saturating_sub(8);
            codes.push(evdev);
            syms.push(map.key_get_syms_by_level(key, 0, 0).first().map_or(0, |s| s.raw()));
            for g in 0..num_layouts {
                for level in [0u32, 1] {
                    if let Some(ch) = map
                        .key_get_syms_by_level(key, g, level)
                        .first()
                        .and_then(|s| char::from_u32(xkb::keysym_to_utf32(*s)))
                        .filter(|c| !c.is_control())
                    {
                        lookup.push((g, level, evdev, ch));
                    }
                }
            }
        }
        row_evdev.push(codes);
        row_syms.push(syms);
    }
    CompiledMap {
        keymap_text: map.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1),
        layout_names,
        masks,
        row_evdev,
        row_syms,
        lookup,
    }
}

fn extract_letters(map: &xkb::Keymap, layout: u32) -> Vec<Vec<Cap>> {
    ROWS.iter()
        .map(|row| {
            row.iter()
                .filter_map(|code| {
                    let key = map.key_by_name(*code)?;
                    let cap = |level| {
                        map.key_get_syms_by_level(key, layout, level)
                            .first()
                            .and_then(|s| char::from_u32(xkb::keysym_to_utf32(*s)))
                            .filter(|c| !c.is_control())
                            .map(String::from)
                    };
                    let low = cap(0)?;
                    let high = cap(1).unwrap_or_else(|| low.clone());
                    Some((low, high))
                })
                .collect()
        })
        .collect()
}

/// Compile the keymap from the same rules and settings the compositor reads,
/// and extract the letters for the layout named `name`.
pub fn read_keymap(name: &str) -> (Vec<Vec<Cap>>, Option<CompiledMap>) {
    let table = nexus_config::load().table;
    let own = |key: &str, var: &str| {
        table
            .get("keyboard")
            .and_then(|k| k.get(key))
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .or_else(|| std::env::var(var).ok())
            .unwrap_or_default()
    };
    let options = own("options", "XKB_DEFAULT_OPTIONS");
    let options = (!options.is_empty()).then_some(options);
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let Some(map) = xkb::Keymap::new_from_names(
        &context,
        "",
        "",
        &own("layout", "XKB_DEFAULT_LAYOUT"),
        &own("variant", "XKB_DEFAULT_VARIANT"),
        options,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    ) else {
        return (Vec::new(), None);
    };
    let layout = (0..map.num_layouts())
        .find(|i| map.layout_get_name(*i) == name)
        .unwrap_or(0);
    let letters = extract_letters(&map, layout);
    let compiled = compile_map_data(&map);
    (letters, Some(compiled))
}

fn fallback_letters() -> Vec<Vec<Cap>> {
    ["1234567890-=", "qwertyuiop[]", "asdfghjkl;'\\", "`zxcvbnm,./"]
        .iter()
        .map(|r| {
            r.chars()
                .map(|c| (c.to_string(), c.to_uppercase().to_string()))
                .collect()
        })
        .collect()
}

#[derive(Default)]
pub struct Osk {
    pub shift: ShiftState,
    pub ctrl: bool,
    pub alt: bool,
    pub super_key: bool,
    pub symbols: bool,
    /// The layout the letters were read for.
    named: Option<String>,
    letters: Vec<Vec<Cap>>,
    map: Option<CompiledMap>,
}

impl Osk {
    /// Read the letters again if the layout changed.
    pub fn follow(&mut self, layout: &str) {
        if self.named.as_deref() != Some(layout) {
            self.reload(layout);
        }
    }

    /// Force reading the keymap and letters again (for example after config reload).
    pub fn reload(&mut self, layout: &str) {
        let (letters, compiled) = read_keymap(layout);
        self.letters = letters;
        self.map = compiled;
        // Without a keymap the signs page still types.
        if self.letters.iter().all(Vec::is_empty) {
            self.letters = fallback_letters();
        }
        self.named = Some(layout.to_owned());
    }

    pub fn set_letters_for_test(&mut self, name: &str, letters: Vec<Vec<Cap>>, map: Option<CompiledMap>) {
        self.named = Some(name.to_owned());
        self.letters = letters;
        self.map = map;
    }

    pub fn rows(&self) -> Vec<Vec<Cap>> {
        if self.symbols {
            symbol_rows()
        } else {
            self.letters.clone()
        }
    }

    pub fn shifted(&self) -> bool {
        self.shift != ShiftState::Off
    }

    pub fn shift_locked(&self) -> bool {
        self.shift == ShiftState::Locked
    }

    /// Cycle Shift: Off -> Once -> Locked -> Off.
    pub fn tap_shift(&mut self) {
        self.shift = match self.shift {
            ShiftState::Off => ShiftState::Once,
            ShiftState::Once => ShiftState::Locked,
            ShiftState::Locked => ShiftState::Off,
        };
    }

    pub fn tap_ctrl(&mut self) {
        self.ctrl = !self.ctrl;
    }

    pub fn tap_alt(&mut self) {
        self.alt = !self.alt;
    }

    pub fn tap_super(&mut self) {
        self.super_key = !self.super_key;
    }

    /// Clear one-shot modifiers after a key press; Shift lock stays.
    pub fn consume_oneshot(&mut self) {
        if self.shift == ShiftState::Once {
            self.shift = ShiftState::Off;
        }
        self.ctrl = false;
        self.alt = false;
        self.super_key = false;
    }

    pub fn compiled(&self) -> Option<&CompiledMap> {
        self.map.as_ref()
    }

    pub fn active_group(&self) -> u32 {
        let Some(map) = &self.map else {
            return 0;
        };
        self.named
            .as_deref()
            .map_or(0, |name| map.group_for(name))
    }

    pub fn mods_mask(&self) -> u32 {
        let masks = self.map.as_ref().map(|m| m.masks).unwrap_or_default();
        let mut mask = 0;
        if self.shifted() {
            mask |= masks.shift;
        }
        if self.ctrl {
            mask |= masks.ctrl;
        }
        if self.alt {
            mask |= masks.alt;
        }
        if self.super_key {
            mask |= masks.super_key;
        }
        mask
    }

    /// What the key at this place types now.
    pub fn typed(&self, row: usize, at: usize) -> Option<String> {
        let (low, high) = self.rows().get(row)?.get(at)?.clone();
        Some(if self.shifted() { high } else { low })
    }

    /// The height it takes with keys `key` high.
    pub fn height(key: f32) -> f32 {
        5.0 * key + 4.0 * GAP + 2.0 * PAD
    }

    /// Key height for the desktop keyboard, always at least 44 px.
    pub fn desktop_key_height(text_scale: f64, output_height: u32) -> f32 {
        let scale = if text_scale.is_finite() {
            (text_scale as f32).clamp(1.0, 1.2)
        } else {
            1.0
        };
        let wanted = (46.0 * scale).round();
        let cap = (output_height as f32 * 0.42).max(MIN_KEY_HEIGHT);
        wanted.min(cap).max(MIN_KEY_HEIGHT)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedKey {
    Evdev {
        evdev: u32,
        mods: u32,
        group: u32,
    },
    Unicode {
        codepoint: u32,
        mods: u32,
        restore_group: u32,
    },
}

/// Resolve a pressed key into an XKB/virtual-keyboard action.
pub fn resolve_key(osk: &Osk, key: Key) -> Option<ResolvedKey> {
    let group = osk.active_group();
    let mods = osk.mods_mask();
    if let Some(evdev) = key.evdev() {
        return Some(ResolvedKey::Evdev { evdev, mods, group });
    }
    let Key::Char(row, col) = key else {
        return None;
    };
    if !osk.symbols
        && let Some(map) = osk.compiled()
        && let Some(evdev) = map.evdev_for(row, col)
    {
        return Some(ResolvedKey::Evdev { evdev, mods, group });
    }
    let text = osk.typed(row, col)?;
    let ch = text.chars().next()?;
    if let Some(map) = osk.compiled() {
        let non_shift = mods & !map.masks.shift;
        if let Some((evdev, needs_shift, target_group)) = map.find_char(ch, group) {
            let final_mods = non_shift | if needs_shift { map.masks.shift } else { 0 };
            return Some(ResolvedKey::Evdev {
                evdev,
                mods: final_mods,
                group: target_group,
            });
        }
        return Some(ResolvedKey::Unicode {
            codepoint: ch as u32,
            mods: non_shift,
            restore_group: group,
        });
    }
    Some(ResolvedKey::Unicode {
        codepoint: ch as u32,
        mods,
        restore_group: group,
    })
}

/// Tracks a single held repeatable key (`Back` or an arrow).
#[derive(Debug, Clone)]
pub struct RepeatState {
    key: Key,
    resolved: ResolvedKey,
    interval: Duration,
    next_at: Instant,
}

impl RepeatState {
    pub fn new(
        key: Key,
        resolved: ResolvedKey,
        delay: Duration,
        interval: Duration,
        now: Instant,
    ) -> Option<Self> {
        key.is_repeatable().then_some(Self {
            key,
            resolved,
            interval: interval.max(Duration::from_millis(16)),
            next_at: now + delay,
        })
    }

    pub fn key(&self) -> Key {
        self.key
    }

    /// Return the action if the next repeat is due at `now`.
    pub fn poll(&mut self, now: Instant) -> Option<ResolvedKey> {
        if now < self.next_at {
            return None;
        }
        // Advance by one interval so a stall never replays a burst.
        self.next_at = now + self.interval;
        Some(self.resolved.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_map() -> CompiledMap {
        // Group 0: English, Group 1: Tamil
        let lookup = vec![
            (0, 0, 16, 'q'),
            (0, 1, 16, 'Q'),
            (0, 0, 32, 'd'),
            (0, 1, 32, 'D'),
            (0, 1, 26, '{'),
            (1, 0, 37, 'க'),
        ];
        CompiledMap {
            keymap_text: String::new(),
            layout_names: vec!["English (US)".into(), "Tamil".into()],
            masks: ModMasks {
                shift: 1,
                ctrl: 4,
                alt: 8,
                super_key: 64,
            },
            row_evdev: vec![
                (2..=13).collect(),
                (16..=27).collect(),
                vec![30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 43],
                vec![41, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53],
            ],
            row_syms: ["1234567890-=", "qwertyuiop[]", "asdfghjkl;'\\", "`zxcvbnm,./"]
                .iter().map(|r| r.chars().map(u32::from).collect()).collect(),
            lookup,
        }
    }

    #[test]
    fn shift_once_then_locked_then_off() {
        let mut o = Osk::default();
        o.set_letters_for_test("English (US)", fallback_letters(), Some(test_map()));
        assert_eq!(o.shift, ShiftState::Off);
        assert_eq!(o.typed(1, 0).as_deref(), Some("q"));

        // Tap once: applies to one key then clears.
        o.tap_shift();
        assert_eq!(o.shift, ShiftState::Once);
        assert_eq!(o.typed(1, 0).as_deref(), Some("Q"));
        o.consume_oneshot();
        assert_eq!(o.shift, ShiftState::Off);
        assert_eq!(o.typed(1, 0).as_deref(), Some("q"));

        // Tap twice: locked across multiple keys, third tap clears.
        o.tap_shift();
        o.tap_shift();
        assert_eq!(o.shift, ShiftState::Locked);
        assert!(o.shift_locked());
        o.consume_oneshot();
        assert_eq!(o.shift, ShiftState::Locked);
        assert_eq!(o.typed(1, 0).as_deref(), Some("Q"));
        o.tap_shift();
        assert_eq!(o.shift, ShiftState::Off);
    }

    #[test]
    fn ctrl_alt_super_hold_for_one_key() {
        let mut o = Osk::default();
        o.set_letters_for_test("English (US)", fallback_letters(), Some(test_map()));

        o.tap_ctrl();
        assert!(o.ctrl);
        assert_eq!(
            resolve_key(&o, Key::Char(2, 2)),
            Some(ResolvedKey::Evdev {
                evdev: 32,
                mods: 4,
                group: 0
            })
        );
        o.consume_oneshot();
        assert!(!o.ctrl);
        assert_eq!(o.mods_mask(), 0);

        o.tap_alt();
        o.tap_super();
        assert_eq!(o.mods_mask(), 8 | 64);
        o.consume_oneshot();
        assert!(!o.alt && !o.super_key);
        assert_eq!(o.mods_mask(), 0);
    }

    #[test]
    fn repeat_waits_for_delay_and_steps_by_interval() {
        let start = Instant::now();
        let resolved = ResolvedKey::Evdev {
            evdev: 14,
            mods: 0,
            group: 0,
        };
        assert!(
            RepeatState::new(Key::Char(0, 0), resolved.clone(), Duration::from_millis(400), Duration::from_millis(50), start).is_none()
        );
        let mut rep = RepeatState::new(Key::Back, resolved.clone(), Duration::from_millis(400), Duration::from_millis(50), start).unwrap();
        assert_eq!(rep.key(), Key::Back);
        assert_eq!(rep.poll(start + Duration::from_millis(399)), None);
        assert_eq!(
            rep.poll(start + Duration::from_millis(400)),
            Some(resolved.clone())
        );
        assert_eq!(rep.poll(start + Duration::from_millis(449)), None);
        assert_eq!(rep.poll(start + Duration::from_millis(450)), Some(resolved));
    }

    #[test]
    fn layouts_switch_between_english_tamil_and_symbols() {
        let mut o = Osk::default();
        let mut tamil_letters = fallback_letters();
        tamil_letters[2][7] = ("க".into(), "க".into());
        o.set_letters_for_test("Tamil", tamil_letters, Some(test_map()));
        assert_eq!(o.active_group(), 1);
        assert_eq!(o.typed(2, 7).as_deref(), Some("க"));
        assert_eq!(
            resolve_key(&o, Key::Char(2, 7)),
            Some(ResolvedKey::Evdev {
                evdev: 37,
                mods: 0,
                group: 1
            })
        );

        // Symbol `{` on row 1, col 2 falls back to group 0 with shift.
        o.symbols = true;
        assert_eq!(o.typed(1, 2).as_deref(), Some("{"));
        assert_eq!(
            resolve_key(&o, Key::Char(1, 2)),
            Some(ResolvedKey::Evdev {
                evdev: 26,
                mods: 1,
                group: 0
            })
        );
    }

    #[test]
    fn key_heights_stay_at_least_44() {
        assert!(Osk::desktop_key_height(1.0, 800) >= MIN_KEY_HEIGHT);
        assert!(Osk::desktop_key_height(2.0, 800) >= MIN_KEY_HEIGHT);
        assert!(Osk::desktop_key_height(1.0, 1280) >= MIN_KEY_HEIGHT);
        assert!(Osk::height(46.0) < 300.0);
    }
}
