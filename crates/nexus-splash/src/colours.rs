//! The splash's colours and the rules that derive one from another. Settings,
//! the compositor and the screen program all use these functions, so they
//! agree.

/// An opaque sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub const WHITE: Rgb = Rgb(255, 255, 255);
pub const BLACK: Rgb = Rgb(0, 0, 0);
/// The "always green" background.
pub const GREEN: Rgb = Rgb(0x15, 0x3A, 0x30);
/// The default accent, Pollen.
pub const POLLEN: Rgb = Rgb(0xF4, 0xC4, 0x30);

/// Built-in accents and the background that goes with each.
pub const PAIRS: [(&str, Rgb, Rgb); 8] = [
    ("Pollen", POLLEN, GREEN),
    ("Tangerine", Rgb(0xFF, 0xAA, 0x5C), Rgb(0x3A, 0x24, 0x16)),
    ("Coral", Rgb(0xFF, 0x94, 0x78), Rgb(0x3F, 0x1F, 0x1B)),
    ("Rose", Rgb(0xF5, 0xA3, 0xC0), Rgb(0x3B, 0x1D, 0x2B)),
    ("Lilac", Rgb(0xC9, 0xA9, 0xF2), Rgb(0x2A, 0x21, 0x45)),
    ("Sky", Rgb(0x7C, 0xC4, 0xE8), Rgb(0x14, 0x30, 0x4A)),
    ("Mint", Rgb(0x7F, 0xD8, 0xBE), Rgb(0x0E, 0x3B, 0x3B)),
    ("Leaf", Rgb(0xA5, 0xD6, 0x7A), Rgb(0x23, 0x3A, 0x1C)),
];

/// The contrast every text must have against the background.
pub const TEXT_CONTRAST: f64 = 4.5;

impl Rgb {
    /// Exactly `#RRGGBB`, nothing else.
    pub fn parse(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(hex, 16).ok()?;
        Some(Self((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }

    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }

    /// Relative luminance (WCAG).
    pub fn luminance(self) -> f64 {
        0.2126 * linear(self.0) + 0.7152 * linear(self.1) + 0.0722 * linear(self.2)
    }

    fn oklab(self) -> [f64; 3] {
        let (r, g, b) = (linear(self.0), linear(self.1), linear(self.2));
        let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
        let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
        let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
        [
            0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
            1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
            0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
        ]
    }

    fn from_oklab([l, a, b]: [f64; 3]) -> Self {
        let lc = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
        let m = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
        let s = (l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
        Self(
            srgb(4.076_741_662_1 * lc - 3.307_711_591_3 * m + 0.230_969_929_2 * s),
            srgb(-1.268_438_004_6 * lc + 2.609_757_401_1 * m - 0.341_319_396_5 * s),
            srgb(-0.004_196_086_3 * lc - 0.703_418_614_7 * m + 1.707_614_701_0 * s),
        )
    }
}

fn linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb(c: f64) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let v = if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0).round() as u8
}

/// WCAG contrast ratio, 1 to 21.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (a.luminance(), b.luminance());
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `color-mix(in oklab, a share, b)`.
pub fn mix(a: Rgb, share: f64, b: Rgb) -> Rgb {
    let (x, y) = (a.oklab(), b.oklab());
    Rgb::from_oklab([0, 1, 2].map(|i| x[i] * share + y[i] * (1.0 - share)))
}

/// Text colour on `background`: the background tinted into white, or into
/// black where that reads better, with at most `share` of the background and
/// less if needed to reach [`TEXT_CONTRAST`].
fn readable(background: Rgb, share: f64) -> Rgb {
    let base = if contrast(WHITE, background) >= contrast(BLACK, background) {
        WHITE
    } else {
        BLACK
    };
    let mut share = share;
    while share > 0.0 {
        let c = mix(background, share, base);
        if contrast(c, background) >= TEXT_CONTRAST {
            return c;
        }
        share -= 0.01;
    }
    base
}

/// Ring and title.
pub fn ink(background: Rgb) -> Rgb {
    readable(background, 0.12)
}

/// Secondary text.
pub fn soft_ink(background: Rgb) -> Rgb {
    readable(background, 0.30)
}

/// The background that follows an accent: its pair if it is a built-in one,
/// else a deep shade of the same hue.
pub fn follow(accent: Rgb) -> Rgb {
    if let Some((_, _, bg)) = PAIRS.iter().find(|p| p.1 == accent) {
        return *bg;
    }
    let [_, a, b] = accent.oklab();
    let chroma = a.hypot(b);
    let k = if chroma > 0.055 { 0.055 / chroma } else { 1.0 };
    let mut l = 0.31;
    loop {
        let bg = Rgb::from_oklab([l, a * k, b * k]);
        if contrast(soft_ink(bg), bg) >= TEXT_CONTRAST && contrast(WHITE, bg) >= 9.0 || l < 0.15 {
            return bg;
        }
        l -= 0.01;
    }
}

/// What the user chose for the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    Follow,
    Black,
    Green,
    Custom(Rgb),
}

impl Background {
    /// `follow`, `black`, `green` or `#RRGGBB`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "follow" => Some(Self::Follow),
            "black" => Some(Self::Black),
            "green" => Some(Self::Green),
            _ => Rgb::parse(s).map(Self::Custom),
        }
    }

    /// What [`Self::parse`] reads.
    pub fn name(self) -> String {
        match self {
            Self::Follow => "follow".into(),
            Self::Black => "black".into(),
            Self::Green => "green".into(),
            Self::Custom(c) => c.hex(),
        }
    }

    pub fn colour(self, accent: Rgb) -> Rgb {
        match self {
            Self::Follow => follow(accent),
            Self::Black => BLACK,
            Self::Green => GREEN,
            Self::Custom(c) => c,
        }
    }
}

/// The three colours the splash is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colours {
    /// The dot.
    pub accent: Rgb,
    /// The ring and the title.
    pub ring: Rgb,
    pub background: Rgb,
}

impl Default for Colours {
    fn default() -> Self {
        Self::new(POLLEN, Background::Follow)
    }
}

impl Colours {
    pub fn new(accent: Rgb, background: Background) -> Self {
        let background = background.colour(accent);
        Self {
            accent,
            ring: ink(background),
            background,
        }
    }

    /// Secondary text.
    pub fn soft(&self) -> Rgb {
        soft_ink(self.background)
    }

    pub fn to_conf(&self) -> String {
        format!(
            "accent={}\nring={}\nbackground={}\n",
            self.accent.hex(),
            self.ring.hex(),
            self.background.hex()
        )
    }

    /// Strict: only the lines `accent=`, `ring=` and `background=` followed by
    /// `#RRGGBB`, each at most once. Anything else means the whole text is not
    /// trusted and the result is `None`.
    pub fn parse_conf(text: &str) -> Option<Self> {
        if text.len() > 512 {
            return None;
        }
        let mut found: [Option<Rgb>; 3] = [None; 3];
        for line in text.lines() {
            let (key, value) = line.split_once('=')?;
            let i = ["accent", "ring", "background"]
                .iter()
                .position(|k| *k == key)?;
            if found[i].replace(Rgb::parse(value)?).is_some() {
                return None;
            }
        }
        let accent = found[0].unwrap_or(POLLEN);
        let background = found[2].unwrap_or_else(|| follow(accent));
        Some(Self {
            accent,
            ring: found[1].unwrap_or_else(|| ink(background)),
            background,
        })
    }

    /// The colours in the file, or the defaults if it is missing or wrong.
    pub fn load(path: &str) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| Self::parse_conf(&t))
            .unwrap_or_default()
    }

    /// The colours of this system, as the screen program shows them.
    pub fn system() -> Self {
        Self::load(crate::CONF)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn readable_on(c: Colours) {
        assert!(contrast(c.ring, c.background) >= TEXT_CONTRAST, "{c:?}");
        assert!(contrast(c.soft(), c.background) >= TEXT_CONTRAST, "{c:?}");
    }

    #[test]
    fn built_in_pairs_are_followed_and_readable() {
        for (name, accent, bg) in PAIRS {
            let c = Colours::new(accent, Background::Follow);
            assert_eq!(c.background, bg, "{name}");
            readable_on(c);
            assert!(contrast(accent, bg) >= 4.5, "{name}");
        }
    }

    #[test]
    fn black_is_exactly_black() {
        let c = Colours::new(POLLEN, Background::parse("black").unwrap());
        assert_eq!(c.background, Rgb(0, 0, 0));
        readable_on(c);
    }

    #[test]
    fn a_light_background_gets_dark_text() {
        for light in ["#FFFFFF", "#F4F1E8", "#BFF0DD", "#FFD000"] {
            let c = Colours::new(POLLEN, Background::parse(light).unwrap());
            assert!(c.ring.luminance() < c.background.luminance(), "{light}");
            readable_on(c);
        }
    }

    #[test]
    fn every_background_is_readable() {
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(15) {
                for b in (0..=255).step_by(51) {
                    let bg = Rgb(r as u8, g as u8, b as u8);
                    readable_on(Colours::new(POLLEN, Background::Custom(bg)));
                }
            }
        }
    }

    #[test]
    fn a_free_accent_gets_a_deep_shade_of_its_hue() {
        for accent in [
            "#FF0000", "#00AEEF", "#8A2BE2", "#777777", "#000000", "#FFFFFF",
        ] {
            let accent = Rgb::parse(accent).unwrap();
            let c = Colours::new(accent, Background::Follow);
            readable_on(c);
            assert!(c.background.luminance() < 0.08, "{accent:?} {c:?}");
        }
        let red = follow(Rgb(255, 0, 0));
        assert!(red.0 > red.1 && red.0 > red.2, "{red:?}");
        let blue = follow(Rgb(0, 80, 255));
        assert!(blue.2 > blue.0 && blue.2 > blue.1, "{blue:?}");
    }

    #[test]
    fn the_parser_is_strict() {
        let c = Colours::new(PAIRS[5].1, Background::Follow);
        assert_eq!(Colours::parse_conf(&c.to_conf()), Some(c));
        for bad in [
            "accent=#F4C43",
            "accent=F4C430",
            "accent=#F4C430 ",
            "accent=#+4C430",
            "accent=#F4C430\naccent=#F4C430",
            "colour=#F4C430",
            "accent=$(reboot)",
            "nonsense",
            "accent=#F4C430\n\n",
        ] {
            assert_eq!(Colours::parse_conf(bad), None, "{bad:?}");
        }
    }
}
