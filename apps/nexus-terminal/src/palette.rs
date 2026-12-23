//! Colour palettes. "Nexus" and the four from the prototype are ours; the
//! others are the published colours of MIT or public-domain schemes (see
//! THIRD_PARTY notes).

pub type Rgb = [u8; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    pub bg: Rgb,
    pub fg: Rgb,
    pub cursor: Rgb,
    pub selection: Rgb,
    pub ansi: [Rgb; 16],
}

pub struct Palette {
    pub name: &'static str,
    pub light: Colors,
    pub dark: Colors,
}

const fn c(x: u32) -> Rgb {
    [(x >> 16) as u8, (x >> 8) as u8, x as u8]
}

const fn colors(bg: u32, fg: u32, cursor: u32, selection: u32, a: [u32; 16]) -> Colors {
    let mut ansi = [[0; 3]; 16];
    let mut i = 0;
    while i < 16 {
        ansi[i] = c(a[i]);
        i += 1;
    }
    Colors {
        bg: c(bg),
        fg: c(fg),
        cursor: c(cursor),
        selection: c(selection),
        ansi,
    }
}

const PINE_ANSI: [u32; 16] = [
    0x2A3F37, 0xF08A73, 0x8FCB8F, 0xF4C430, 0x7FB4D8, 0xD9A0C8, 0x7ECFC0, 0xDCE9E2, 0x6F8C80,
    0xFFB39E, 0xB1E3A8, 0xFFD966, 0xA5CFF0, 0xF0BDE0, 0xA2E8DA, 0xF6FBF8,
];
// Mid tones: readable as text on a light ground, and with black text on them.
const PAPER_ANSI: [u32; 16] = [
    0x14261F, 0xC0392B, 0x2E8B57, 0x9A6D00, 0x2C6FB8, 0xA0458A, 0x148A87, 0x6E7F77, 0x4F6259,
    0xD9533F, 0x37A166, 0xB57F00, 0x3D84D6, 0xB955A2, 0x17A19D, 0x25342E,
];

pub const PALETTES: &[Palette] = &[
    Palette {
        name: "Nexus",
        light: colors(0xFBFCFA, 0x14261F, 0xD9A400, 0xF8E3A0, PAPER_ANSI),
        dark: colors(0x14211C, 0xDCE9E2, 0xF4C430, 0x35584A, PINE_ANSI),
    },
    Palette {
        name: "Pine",
        light: colors(0xF4F8F4, 0x10261F, 0x1F6B55, 0xC9E0D3, PAPER_ANSI),
        dark: colors(0x10261F, 0xDCE9E2, 0xF4C430, 0x2F5446, PINE_ANSI),
    },
    Palette {
        name: "Ink",
        light: colors(0xF3F5FB, 0x141B2D, 0x2C5FA8, 0xCBD7F0, PAPER_ANSI),
        dark: colors(0x141B2D, 0xE2E8F5, 0x7CC4E8, 0x32416A, PINE_ANSI),
    },
    Palette {
        name: "Paper",
        light: colors(0xF7F9F5, 0x14261F, 0x1F6B55, 0xD3E3D5, PAPER_ANSI),
        dark: colors(0x22262A, 0xEDEFEA, 0xF4C430, 0x41484F, PINE_ANSI),
    },
    Palette {
        name: "Plum",
        light: colors(0xFAF4FB, 0x291B30, 0xA8438A, 0xE8D3EC, PAPER_ANSI),
        dark: colors(0x291B30, 0xF1E6F4, 0xF5A3C0, 0x503760, PINE_ANSI),
    },
    Palette {
        name: "Solarized",
        light: colors(0xFDF6E3, 0x657B83, 0x586E75, 0xEEE8D5, SOLARIZED),
        dark: colors(0x002B36, 0x839496, 0x93A1A1, 0x0F4552, SOLARIZED),
    },
    Palette {
        name: "Gruvbox",
        light: colors(
            0xFBF1C7,
            0x3C3836,
            0x3C3836,
            0xEBDBB2,
            [
                0xFBF1C7, 0xCC241D, 0x98971A, 0xD79921, 0x458588, 0xB16286, 0x689D6A, 0x7C6F64,
                0x928374, 0x9D0006, 0x79740E, 0xB57614, 0x076678, 0x8F3F71, 0x427B58, 0x3C3836,
            ],
        ),
        dark: colors(
            0x282828,
            0xEBDBB2,
            0xEBDBB2,
            0x504945,
            [
                0x282828, 0xCC241D, 0x98971A, 0xD79921, 0x458588, 0xB16286, 0x689D6A, 0xA89984,
                0x928374, 0xFB4934, 0xB8BB26, 0xFABD2F, 0x83A598, 0xD3869B, 0x8EC07C, 0xEBDBB2,
            ],
        ),
    },
    Palette {
        name: "Nord",
        light: colors(0xECEFF4, 0x2E3440, 0x2E3440, 0xD8DEE9, NORD),
        dark: colors(0x2E3440, 0xD8DEE9, 0xD8DEE9, 0x434C5E, NORD),
    },
    Palette {
        name: "Dracula",
        light: colors(
            0xFFFBEB,
            0x1F1F1F,
            0x1F1F1F,
            0xCFCFDE,
            [
                0x1F1F1F, 0xCB3A2A, 0x14710A, 0x846E15, 0x644AC9, 0xA3144D, 0x036A96, 0x6C664B,
                0x6C664B, 0xD74C3D, 0x198D0C, 0x9E841A, 0x7862D0, 0xBF185A, 0x047FB4, 0x2C2B31,
            ],
        ),
        dark: colors(
            0x282A36,
            0xF8F8F2,
            0xF8F8F2,
            0x44475A,
            [
                0x21222C, 0xFF5555, 0x50FA7B, 0xF1FA8C, 0xBD93F9, 0xFF79C6, 0x8BE9FD, 0xF8F8F2,
                0x6272A4, 0xFF6E6E, 0x69FF94, 0xFFFFA5, 0xD6ACFF, 0xFF92DF, 0xA4FFFF, 0xFFFFFF,
            ],
        ),
    },
    Palette {
        name: "Tango",
        light: colors(0xFFFFFF, 0x2E3436, 0x2E3436, 0xB4D5FE, TANGO),
        dark: colors(0x300A24, 0xEEEEEC, 0xEEEEEC, 0x6B3A5C, TANGO),
    },
    Palette {
        name: "Catppuccin",
        light: colors(
            0xEFF1F5,
            0x4C4F69,
            0xDC8A78,
            0xCCD0DA,
            [
                0x5C5F77, 0xD20F39, 0x40A02B, 0xDF8E1D, 0x1E66F5, 0xEA76CB, 0x179299, 0xACB0BE,
                0x6C6F85, 0xD20F39, 0x40A02B, 0xDF8E1D, 0x1E66F5, 0xEA76CB, 0x179299, 0xBCC0CC,
            ],
        ),
        dark: colors(
            0x1E1E2E,
            0xCDD6F4,
            0xF5E0DC,
            0x45475A,
            [
                0x45475A, 0xF38BA8, 0xA6E3A1, 0xF9E2AF, 0x89B4FA, 0xF5C2E7, 0x94E2D5, 0xBAC2DE,
                0x585B70, 0xF38BA8, 0xA6E3A1, 0xF9E2AF, 0x89B4FA, 0xF5C2E7, 0x94E2D5, 0xA6ADC8,
            ],
        ),
    },
];

const SOLARIZED: [u32; 16] = [
    0x073642, 0xDC322F, 0x859900, 0xB58900, 0x268BD2, 0xD33682, 0x2AA198, 0xEEE8D5, 0x002B36,
    0xCB4B16, 0x586E75, 0x657B83, 0x839496, 0x6C71C4, 0x93A1A1, 0xFDF6E3,
];
const NORD: [u32; 16] = [
    0x3B4252, 0xBF616A, 0xA3BE8C, 0xEBCB8B, 0x81A1C1, 0xB48EAD, 0x88C0D0, 0xE5E9F0, 0x4C566A,
    0xBF616A, 0xA3BE8C, 0xEBCB8B, 0x81A1C1, 0xB48EAD, 0x8FBCBB, 0xECEFF4,
];
const TANGO: [u32; 16] = [
    0x2E3436, 0xCC0000, 0x4E9A06, 0xC4A000, 0x3465A4, 0x75507B, 0x06989A, 0xD3D7CF, 0x555753,
    0xEF2929, 0x8AE234, 0xFCE94F, 0x729FCF, 0xAD7FA8, 0x34E2E2, 0xEEEEEC,
];

pub fn get(name: &str, dark: bool) -> Colors {
    let p = PALETTES
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
        .unwrap_or(&PALETTES[0]);
    if dark { p.dark } else { p.light }
}

/// Colour `i` of the 256-colour table (also 256 foreground, 257 background,
/// 258 cursor, as the emulator numbers them).
pub fn index(colors: &Colors, i: usize) -> Rgb {
    match i {
        0..=15 => colors.ansi[i],
        16..=231 => {
            let n = i - 16;
            let step = |v: usize| if v == 0 { 0 } else { (55 + 40 * v) as u8 };
            [step(n / 36), step(n / 6 % 6), step(n % 6)]
        }
        232..=255 => [(8 + 10 * (i - 232)) as u8; 3],
        257 => colors.bg,
        258 => colors.cursor,
        259..=266 => dim(colors.ansi[i - 259]),
        268 => dim(colors.fg),
        _ => colors.fg,
    }
}

pub fn dim(c: Rgb) -> Rgb {
    c.map(|v| (u16::from(v) * 2 / 3) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let l = |c: Rgb| {
            let f = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.040_45 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
        };
        let (x, y) = (l(a), l(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn cube_and_greys() {
        let p = get("Nexus", true);
        assert_eq!(index(&p, 16), [0, 0, 0]);
        assert_eq!(index(&p, 196), [255, 0, 0]);
        assert_eq!(index(&p, 231), [255, 255, 255]);
        assert_eq!(index(&p, 232), [8, 8, 8]);
        assert_eq!(index(&p, 257), p.bg);
        assert_eq!(get("no such", true), p);
    }

    #[test]
    fn every_palette_has_readable_text() {
        for p in PALETTES {
            for c in [p.light, p.dark] {
                assert!(contrast(c.fg, c.bg) >= 3.9, "{}", p.name);
            }
        }
    }
}
