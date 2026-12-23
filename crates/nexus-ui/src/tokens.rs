//! The named values of the status icons, tiles and on-screen notices, for
//! light and dark surfaces. A theme editor will change these; nothing outside
//! this file writes a colour code for them.

use iced::Color;

/// Colours that depend on whether the surface under them is light or dark.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct States {
    /// Battery at 20 % or less.
    pub low: Color,
    /// Charging, and held at the limit.
    pub charge: Color,
    /// Battery saver; also the amber "no internet" mark.
    pub saver: Color,
    /// Performance mode.
    pub performance: Color,
    /// The stroke through a muted speaker or microphone.
    pub slash: Color,
    /// The level bar of a muted output.
    pub muted: Color,
    /// Strength of the ink in the empty part of the battery; the number over it
    /// must stay readable.
    pub empty: f32,
}

pub const DARK: States = States {
    low: Color::from_rgb8(0xFF, 0x7A, 0x66),
    charge: Color::from_rgb8(0x4C, 0xD0, 0x7D),
    saver: Color::from_rgb8(0xF5, 0xA6, 0x23),
    performance: Color::from_rgb8(0x6C, 0xB2, 0xFF),
    slash: Color::from_rgb8(0xFF, 0x6B, 0x57),
    muted: Color::from_rgb8(0x8A, 0x9A, 0x93),
    empty: 0.27,
};

pub const LIGHT: States = States {
    low: Color::from_rgb8(0xC9, 0x3A, 0x28),
    charge: Color::from_rgb8(0x1B, 0x7F, 0x43),
    saver: Color::from_rgb8(0xA8, 0x62, 0x00),
    performance: Color::from_rgb8(0x1D, 0x63, 0xC4),
    slash: Color::from_rgb8(0xD6, 0x45, 0x32),
    muted: Color::from_rgb8(0x8A, 0x9A, 0x93),
    empty: 0.27,
};

/// Sizes and radii, in the icons' 24 by 24 box unless said otherwise.
pub mod size {
    /// A status icon in the top bar, in logical pixels.
    pub const STATUS_ICON: f32 = 19.0;
    pub const STROKE: f32 = 1.8;
    /// The battery body, without and with the percent inside.
    pub const BATTERY: (f32, f32) = (19.5, 11.0);
    pub const BATTERY_INSIDE: (f32, f32) = (24.0, 13.0);
    pub const BATTERY_RADIUS: f32 = 3.5;
    pub const SOCKET_RADIUS: f32 = 3.5;

    /// The notice pill, in logical pixels.
    pub const PILL_HEIGHT: f32 = 58.0;
    pub const PILL_RADIUS: f32 = 29.0;
    pub const PILL_ICON: f32 = 32.0;
    pub const BAR_HEIGHT: f32 = 7.0;

    /// Quick settings tiles.
    pub const TILE_HEIGHT: f32 = 50.0;
    pub const TILE_GAP: f32 = 7.0;
    pub const TILE_RADIUS: f32 = 12.0;
    pub const TILE_ICON: f32 = 20.0;
}
