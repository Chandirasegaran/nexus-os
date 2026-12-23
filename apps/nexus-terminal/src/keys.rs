//! Key presses and mouse actions as the bytes programs expect: xterm's
//! encoding, and the kitty keyboard protocol when a program asks for it.

use crate::config::EraseKey;
use alacritty_terminal::term::TermMode;
use iced::keyboard::{Key, Modifiers, key::Named};

pub struct Press<'a> {
    /// Without any modifier applied.
    pub key: &'a Key,
    /// What the keyboard layout would type.
    pub text: Option<&'a str>,
    pub modifiers: Modifiers,
    pub repeat: bool,
}

fn modifier_value(m: Modifiers) -> u8 {
    1 + u8::from(m.shift())
        + 2 * u8::from(m.alt())
        + 4 * u8::from(m.control())
        + 8 * u8::from(m.logo())
}

/// `CSI number [;modifiers] final`, the form of arrows and function keys.
fn csi(number: u32, m: u8, event: u8, last: char, app: bool) -> Vec<u8> {
    let extra = if event > 0 {
        format!(":{event}")
    } else {
        String::new()
    };
    if m > 1 || event > 0 {
        format!("\x1b[{number};{m}{extra}{last}").into_bytes()
    } else if last == '~' || last == 'u' {
        format!("\x1b[{number}{last}").into_bytes()
    } else if app {
        format!("\x1bO{last}").into_bytes()
    } else {
        format!("\x1b[{last}").into_bytes()
    }
}

fn functional(n: Named) -> Option<(u32, char)> {
    use Named::*;
    Some(match n {
        ArrowUp => (1, 'A'),
        ArrowDown => (1, 'B'),
        ArrowRight => (1, 'C'),
        ArrowLeft => (1, 'D'),
        Home => (1, 'H'),
        End => (1, 'F'),
        Insert => (2, '~'),
        Delete => (3, '~'),
        PageUp => (5, '~'),
        PageDown => (6, '~'),
        F1 => (1, 'P'),
        F2 => (1, 'Q'),
        F3 => (13, '~'),
        F4 => (1, 'S'),
        F5 => (15, '~'),
        F6 => (17, '~'),
        F7 => (18, '~'),
        F8 => (19, '~'),
        F9 => (20, '~'),
        F10 => (21, '~'),
        F11 => (23, '~'),
        F12 => (24, '~'),
        _ => return None,
    })
}

/// Bytes for a key press; `None` if the key sends nothing.
pub fn encode(
    p: &Press<'_>,
    mode: TermMode,
    backspace: EraseKey,
    delete: EraseKey,
) -> Option<Vec<u8>> {
    let kitty = mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL);
    let all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let m = modifier_value(p.modifiers);
    let event = if mode.contains(TermMode::REPORT_EVENT_TYPES) && p.repeat {
        2
    } else {
        0
    };
    let erase = |choice: EraseKey, auto: &[u8]| match choice {
        EraseKey::Auto => auto.to_vec(),
        EraseKey::Backspace => b"\x08".to_vec(),
        EraseKey::Delete => b"\x7f".to_vec(),
        EraseKey::Sequence => b"\x1b[3~".to_vec(),
    };
    let alt = |mut bytes: Vec<u8>| {
        if p.modifiers.alt() {
            bytes.insert(0, 0x1b);
        }
        bytes
    };
    match p.key {
        Key::Named(named) => {
            let named = *named;
            if named == Named::F3 && kitty {
                return Some(csi(13, m, event, '~', false));
            }
            if named == Named::Delete && delete != EraseKey::Auto && m == 1 {
                return Some(erase(delete, b""));
            }
            if let Some((mut n, mut last)) = functional(named) {
                if named == Named::F3 && !kitty {
                    (n, last) = (1, 'R');
                }
                let app = if matches!(named, Named::F1 | Named::F2 | Named::F3 | Named::F4) {
                    !kitty
                } else {
                    mode.contains(TermMode::APP_CURSOR) && !kitty && last != '~'
                };
                return Some(csi(n, m, event, last, app));
            }
            let code = match named {
                Named::Enter => 13,
                Named::Tab => 9,
                Named::Backspace => 127,
                Named::Escape => 27,
                Named::Space => 32,
                _ => return None,
            };
            // With the protocol on, the keys that were ambiguous become `u`.
            let as_u = all
                || (kitty
                    && (named == Named::Escape
                        || (p.modifiers.alt() || p.modifiers.control())
                        || (m > 1 && named != Named::Space)));
            if as_u {
                return Some(csi(code, m, event, 'u', false));
            }
            Some(match named {
                Named::Enter => alt(b"\r".to_vec()),
                Named::Tab if p.modifiers.shift() => b"\x1b[Z".to_vec(),
                Named::Tab => alt(b"\t".to_vec()),
                Named::Escape => alt(b"\x1b".to_vec()),
                // Ctrl+Backspace erases a word in the Nexus zsh.
                Named::Backspace if p.modifiers.control() => alt(b"\x08".to_vec()),
                Named::Backspace => alt(erase(backspace, b"\x7f")),
                Named::Space if p.modifiers.control() => alt(vec![0]),
                _ => alt(b" ".to_vec()),
            })
        }
        Key::Character(c) => {
            let base = c.chars().next()?;
            let text = p
                .text
                .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
            if all || (kitty && (p.modifiers.control() || p.modifiers.alt() || p.modifiers.logo()))
            {
                let code = u32::from(base.to_lowercase().next()?);
                if mode.contains(TermMode::REPORT_ASSOCIATED_TEXT)
                    && all
                    && let Some(t) = text
                {
                    let t: Vec<String> = t.chars().map(|c| u32::from(c).to_string()).collect();
                    return Some(format!("\x1b[{code};{m};{}u", t.join(":")).into_bytes());
                }
                return Some(csi(code, m, event, 'u', false));
            }
            if p.modifiers.control() {
                let b = match base.to_ascii_lowercase() {
                    a @ 'a'..='z' => a as u8 - b'a' + 1,
                    '@' | '2' => 0,
                    '[' | '3' => 27,
                    '\\' | '4' => 28,
                    ']' | '5' => 29,
                    '^' | '6' => 30,
                    '_' | '7' | '/' => 31,
                    '8' | '?' => 127,
                    _ => return text.map(|t| alt(t.as_bytes().to_vec())),
                };
                return Some(alt(vec![b]));
            }
            text.map(|t| alt(t.as_bytes().to_vec()))
        }
        Key::Unidentified => p.text.map(|t| t.as_bytes().to_vec()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseKind {
    Press,
    Release,
    /// Movement, with or without a button held.
    Move,
}

/// Mouse report for a program that asked for one. `button`: 0 left, 1 middle,
/// 2 right, 3 none, 64 wheel up, 65 wheel down.
pub fn mouse(
    kind: MouseKind,
    button: u8,
    col: usize,
    row: usize,
    m: Modifiers,
    mode: TermMode,
) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    if kind == MouseKind::Move {
        let drag = mode.contains(TermMode::MOUSE_DRAG) && button != 3;
        if !(mode.contains(TermMode::MOUSE_MOTION) || drag) {
            return None;
        }
    }
    let mut code =
        button + 4 * u8::from(m.shift()) + 8 * u8::from(m.alt()) + 16 * u8::from(m.control());
    if kind == MouseKind::Move {
        code += 32;
    }
    if mode.contains(TermMode::SGR_MOUSE) {
        let last = if kind == MouseKind::Release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{};{}{last}", col + 1, row + 1).into_bytes());
    }
    if kind == MouseKind::Release {
        code = code - button + 3;
    }
    let at = |v: usize| (32 + 1 + v.min(222)) as u8;
    Some(vec![0x1b, b'[', b'M', 32 + code, at(col), at(row)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(key: Key, text: Option<&str>, m: Modifiers, mode: TermMode) -> Vec<u8> {
        let p = Press {
            key: &key,
            text,
            modifiers: m,
            repeat: false,
        };
        encode(&p, mode, EraseKey::Auto, EraseKey::Auto).unwrap_or_default()
    }
    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn xterm_keys() {
        let none = Modifiers::empty();
        let t = TermMode::empty();
        assert_eq!(enc(ch("a"), Some("a"), none, t), b"a");
        assert_eq!(enc(ch("c"), Some("\u{3}"), Modifiers::CTRL, t), [3]);
        assert_eq!(enc(ch("b"), Some("b"), Modifiers::ALT, t), b"\x1bb");
        let up = Key::Named(Named::ArrowUp);
        assert_eq!(enc(up.clone(), None, none, t), b"\x1b[A");
        assert_eq!(enc(up.clone(), None, none, TermMode::APP_CURSOR), b"\x1bOA");
        assert_eq!(enc(up, None, Modifiers::CTRL, t), b"\x1b[1;5A");
        assert_eq!(enc(Key::Named(Named::F5), None, none, t), b"\x1b[15~");
        assert_eq!(enc(Key::Named(Named::F1), None, none, t), b"\x1bOP");
        assert_eq!(
            enc(Key::Named(Named::Backspace), None, Modifiers::CTRL, t),
            b"\x08"
        );
        assert_eq!(enc(Key::Named(Named::Backspace), None, none, t), b"\x7f");
        assert_eq!(
            enc(Key::Named(Named::Tab), None, Modifiers::SHIFT, t),
            b"\x1b[Z"
        );
    }

    #[test]
    fn erase_keys_follow_the_profile() {
        let key = Key::Named(Named::Backspace);
        let p = Press {
            key: &key,
            text: None,
            modifiers: Modifiers::empty(),
            repeat: false,
        };
        let out = encode(&p, TermMode::empty(), EraseKey::Backspace, EraseKey::Auto);
        assert_eq!(out.unwrap(), b"\x08");
        let key = Key::Named(Named::Delete);
        let p = Press { key: &key, ..p };
        let out = encode(&p, TermMode::empty(), EraseKey::Auto, EraseKey::Delete);
        assert_eq!(out.unwrap(), b"\x7f");
    }

    #[test]
    fn kitty_protocol() {
        let k = TermMode::DISAMBIGUATE_ESC_CODES;
        let none = Modifiers::empty();
        assert_eq!(enc(Key::Named(Named::Escape), None, none, k), b"\x1b[27u");
        assert_eq!(enc(ch("c"), None, Modifiers::CTRL, k), b"\x1b[99;5u");
        assert_eq!(enc(ch("a"), Some("a"), none, k), b"a");
        assert_eq!(enc(Key::Named(Named::Enter), None, none, k), b"\r");
        assert_eq!(
            enc(Key::Named(Named::Enter), None, Modifiers::SHIFT, k),
            b"\x1b[13;2u"
        );
        let all = k | TermMode::REPORT_ALL_KEYS_AS_ESC;
        assert_eq!(enc(ch("a"), Some("a"), none, all), b"\x1b[97u");
    }

    #[test]
    fn mouse_reports() {
        let none = Modifiers::empty();
        let sgr = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(
            mouse(MouseKind::Press, 0, 2, 3, none, sgr).unwrap(),
            b"\x1b[<0;3;4M"
        );
        assert_eq!(
            mouse(MouseKind::Release, 2, 0, 0, none, sgr).unwrap(),
            b"\x1b[<2;1;1m"
        );
        assert!(mouse(MouseKind::Move, 0, 1, 1, none, sgr).is_none());
        let x10 = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(
            mouse(MouseKind::Press, 0, 0, 0, none, x10).unwrap(),
            b"\x1b[M !!"
        );
        assert!(mouse(MouseKind::Press, 0, 0, 0, none, TermMode::empty()).is_none());
    }
}
