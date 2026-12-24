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
}
