//! NexusOS design tokens, copied from `prototypes/desktop/project/nexus.css`.
//!
//! Motion values live in the `nexus-motion` crate.

/// An sRGB colour with straight (not premultiplied) alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgb(hex: u32) -> Self {
        Self::rgba(hex, 255)
    }

    pub const fn rgba(hex: u32, a: u8) -> Self {
        Self {
            r: (hex >> 16) as u8,
            g: (hex >> 8) as u8,
            b: hex as u8,
            a,
        }
    }

    /// Straight-alpha components in 0..=1, the form graphics libraries take.
    pub fn to_f32(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a].map(|c| f32::from(c) / 255.0)
    }

    /// This colour moved `part` (0..1) of the way to `other`.
    pub fn toward(self, other: Color, part: f32) -> Color {
        let mix = |a: u8, b: u8| {
            (f32::from(a) + (f32::from(b) - f32::from(a)) * part.clamp(0.0, 1.0)).round() as u8
        };
        Color {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
            a: self.a,
        }
    }

    /// `#rrggbb`, ignoring alpha.
    /// This colour, as light and as strong as before, in the hue of `other`.
    /// A grey `other` makes it grey.
    pub fn with_hue_of(self, other: Color) -> Color {
        let [l, a, b] = to_lab(self);
        let [_, oa, ob] = to_lab(other);
        let (strength, of) = (a.hypot(b), oa.hypot(ob));
        let part = if of < 0.02 { 0.0 } else { strength / of };
        from_lab([l, oa * part, ob * part], self.a)
    }

    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub appearance: Appearance,
    pub surface: Color,
    pub panel: Color,
    pub line: Color,
    pub ink: Color,
    pub mute: Color,
    pub hover: Color,
    /// Task bar and top bar.
    pub rail: Color,
    pub rail_ink: Color,
    pub accent: Color,
    pub on_accent: Color,
}

impl Theme {
    pub const LIGHT: Self = Self {
        appearance: Appearance::Light,
        surface: Color::rgb(0xFBFCFA),
        panel: Color::rgb(0xEDF2EC),
        line: Color::rgb(0xD3DCD3),
        ink: Color::rgb(0x14261F),
        mute: Color::rgb(0x4F6259),
        hover: Color::rgba(0x14261F, 20),
        rail: Color::rgb(0x153A30),
        rail_ink: Color::rgb(0xDCE9E2),
        accent: Color::rgb(0xF4C430),
        on_accent: Color::rgb(0x14261F),
    };

    pub const DARK: Self = Self {
        appearance: Appearance::Dark,
        surface: Color::rgb(0x14211C),
        panel: Color::rgb(0x1B2C26),
        line: Color::rgb(0x31463E),
        ink: Color::rgb(0xE8F0EA),
        mute: Color::rgb(0xA3B8AE),
        hover: Color::rgba(0xE8F0EA, 26),
        rail: Color::rgb(0x0B1915),
        ..Self::LIGHT
    };

    pub const fn of(appearance: Appearance) -> Self {
        match appearance {
            Appearance::Light => Self::LIGHT,
            Appearance::Dark => Self::DARK,
        }
    }
}

/// The accent the greens of [`Theme::LIGHT`] and [`Theme::DARK`] belong to.
const POLLEN: Color = Theme::LIGHT.accent;

impl Theme {
    /// The colours with this accent. Every accent brings its own ground, as in
    /// the start animation: green for Pollen, navy for Sky, plum for Rose. Only
    /// the hue turns; how light things are stays, and so does the contrast.
    pub fn with_accent(appearance: Appearance, accent: Color) -> Self {
        let base = Self::of(appearance);
        let turn = |c: Color| {
            if accent == POLLEN {
                c
            } else {
                c.with_hue_of(accent)
            }
        };
        // Whichever of the two reads better on it. A middling colour that
        // neither is clear on gets pure black or white, one of which always is.
        let inks = [Self::LIGHT.ink, Self::LIGHT.surface];
        let best = |a: Color, b: Color| {
            if contrast(a, accent) > contrast(b, accent) {
                a
            } else {
                b
            }
        };
        let mut on_accent = turn(best(inks[0], inks[1]));
        if contrast(on_accent, accent) < 4.5 {
            on_accent = best(Color::rgb(0x000000), Color::rgb(0xFFFFFF));
        }
        Self {
            appearance,
            surface: turn(base.surface),
            panel: turn(base.panel),
            line: turn(base.line),
            ink: turn(base.ink),
            mute: turn(base.mute),
            hover: turn(base.hover),
            rail: turn(base.rail),
            rail_ink: turn(base.rail_ink),
            accent,
            on_accent,
        }
    }

    pub fn is_dark(&self) -> bool {
        self.appearance == Appearance::Dark
    }
}

/// How well one colour reads on the other, 1 to 21.
fn contrast(a: Color, b: Color) -> f32 {
    let light = |c: Color| {
        let lin = |v: u8| (f32::from(v) / 255.0).powf(2.2);
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b) + 0.05
    };
    let (a, b) = (light(a), light(b));
    (a / b).max(b / a)
}

/// Lightness and the two colour axes of Oklab, where turning the hue does not
/// change how light a colour looks.
fn to_lab(c: Color) -> [f32; 3] {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(c.r), lin(c.g), lin(c.b));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn from_lab([l, a, b]: [f32; 3], alpha: u8) -> Color {
    let x = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let y = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let z = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    let out = |v: f32| {
        let v = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    Color {
        r: out(4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z),
        g: out(-1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z),
        b: out(-0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z),
        a: alpha,
    }
}

/// The accent that suits a picture, from its RGBA pixels: the hue most of its
/// colour has, as light and as strong as the accents to choose from, so that it
/// reads as well as they do. `None` for a picture without colour.
pub fn accent_of(rgba: &[u8]) -> Option<Color> {
    const HUES: usize = 24;
    let pixels = rgba.as_chunks::<4>().0;
    // Some thousand pixels say as much as all of them. An odd step does not
    // run down one column.
    let step = (pixels.len() / 6000).max(1) | 1;
    let mut sums = [[0.0f32; 3]; HUES];
    let mut seen = 0.0f32;
    for p in pixels.iter().step_by(step) {
        seen += 1.0;
        let [l, a, b] = to_lab(Color::rgb(
            u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]),
        ));
        let strong = a.hypot(b);
        // Greys, near black and near white have no hue worth the name.
        if strong < 0.035 || !(0.15..0.97).contains(&l) {
            continue;
        }
        let turn = (b.atan2(a) / std::f32::consts::TAU).rem_euclid(1.0);
        let at = &mut sums[(turn * HUES as f32) as usize % HUES];
        at[0] += strong;
        at[1] += a;
        at[2] += b;
    }
    // A hue on the border of two counts for both.
    let near = |i: usize, k: usize| {
        sums[(i + HUES - 1) % HUES][k] + sums[i][k] + sums[(i + 1) % HUES][k]
    };
    let best = (0..HUES).max_by(|x, y| near(*x, 0).total_cmp(&near(*y, 0)))?;
    if near(best, 0) <= seen * 0.002 {
        return None;
    }
    let (a, b) = (near(best, 1), near(best, 2));
    let long = a.hypot(b).max(f32::EPSILON);
    Some(from_lab([0.82, a / long * 0.115, b / long * 0.115], 255))
}

/// Plain wallpaper until real ones arrive: a mid green from the prototype's
/// default "Confluence" wallpaper, light enough that the rail stands out.
pub const WALLPAPER: Color = Color::rgb(0x417A68);
/// Highlight behind hovered or active items on the rail.
pub const RAIL_HOVER: Color = Color::rgba(0xDCE9E2, 41);
/// Resting fill of the task bar search field.
pub const RAIL_FIELD: Color = Color::rgba(0xDCE9E2, 36);
/// Height of the task bar at its medium size, in logical pixels.
pub const TASK_BAR_HEIGHT: u32 = 60;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_match_prototype() {
        assert_eq!(Theme::LIGHT.rail.hex(), "#153a30");
        assert_eq!(Theme::DARK.rail.hex(), "#0b1915");
        assert_eq!(Theme::DARK.accent.hex(), "#f4c430");
    }

    #[test]
    fn a_picture_gives_an_accent_of_its_colour() {
        let picture = |parts: &[(u32, usize)]| -> Vec<u8> {
            parts
                .iter()
                .flat_map(|&(rgb, n)| {
                    std::iter::repeat_n([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255], n)
                })
                .flatten()
                .collect()
        };
        // A dark blue sea with a small red boat, under a grey sky.
        let sea = accent_of(&picture(&[(0x12355B, 60_000), (0xC03028, 900), (0x9A9A9A, 40_000)]));
        let sea = sea.unwrap();
        assert!(sea.b > sea.g && sea.g > sea.r, "{}", sea.hex());
        let wood = accent_of(&picture(&[(0x5A3416, 50_000), (0xFFFFFF, 50_000)])).unwrap();
        assert!(wood.r > wood.g && wood.g > wood.b, "{}", wood.hex());
        for accent in [sea, wood] {
            let theme = Theme::with_accent(Appearance::Dark, accent);
            assert!(contrast(theme.on_accent, accent) > 7.0, "{}", accent.hex());
            assert!(contrast(accent, theme.surface) > 7.0, "{}", accent.hex());
        }
        // Without colour there is nothing to take.
        assert_eq!(accent_of(&picture(&[(0x808080, 5000), (0x101010, 5000)])), None);
        assert_eq!(accent_of(&[]), None);
    }

    #[test]
    fn every_accent_brings_its_ground_and_stays_readable() {
        for look in [Appearance::Light, Appearance::Dark] {
            assert_eq!(Theme::with_accent(look, POLLEN), Theme::of(look));
            for accent in [
                0xFFAA5C, 0xFF9478, 0xF5A3C0, 0xC9A9F2, 0xE6A2E6, 0xA6B6FA, 0x70D4DA, 0xCBDA5C, 0x7CC4E8, 0x7FD8BE, 0xA5D67A, 0x112233,
                0x808080, 0xFFFFFF, 0x000000,
            ] {
                let t = Theme::with_accent(look, Color::rgb(accent));
                assert!(contrast(t.ink, t.surface) > 11.0, "{accent:06x} ink");
                assert!(contrast(t.mute, t.panel) > 4.5, "{accent:06x} mute");
                assert!(contrast(t.rail_ink, t.rail) > 7.0, "{accent:06x} rail");
                assert!(contrast(t.on_accent, t.accent) >= 4.5, "{accent:06x} on it");
            }
        }
        // Any colour at all, since one may come from the wallpaper.
        for step in (0..=0xFF_FFFF).step_by(0x0903) {
            let t = Theme::with_accent(Appearance::Dark, Color::rgb(step));
            assert!(contrast(t.on_accent, t.accent) >= 4.5, "{step:06x}");
        }
        let sky = Theme::with_accent(Appearance::Dark, Color::rgb(0x7CC4E8)).surface;
        assert!(sky.b > sky.g && sky.g > sky.r, "{}", sky.hex());
        let rose = Theme::with_accent(Appearance::Dark, Color::rgb(0xF5A3C0)).surface;
        assert!(rose.r > rose.g && rose.b > rose.g, "{}", rose.hex());
    }
}
