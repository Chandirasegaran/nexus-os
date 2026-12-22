//! Shared NexusOS design tokens (Dark/Light + lightweight animation durations).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy)]
pub struct ThemeTokens {
    pub appearance: Appearance,
    pub accent_hex: &'static str,
    pub surface_rgba: [u8; 4],
    pub text_rgb: [u8; 3],
    pub border_rgba: [u8; 4],
    /// Fast hover/lift transition (ms) for crisp, low-resource feel.
    pub anim_hover_ms: u16,
    /// Flyout open/close transition (ms).
    pub anim_flyout_ms: u16,
}

impl ThemeTokens {
    pub const DARK: Self = Self {
        appearance: Appearance::Dark,
        accent_hex: "#4cc2ff",
        surface_rgba: [28, 32, 42, 198],
        text_rgb: [243, 246, 251],
        border_rgba: [255, 255, 255, 28],
        anim_hover_ms: 140,
        anim_flyout_ms: 160,
    };

    pub const LIGHT: Self = Self {
        appearance: Appearance::Light,
        accent_hex: "#0067c0",
        surface_rgba: [243, 246, 252, 198],
        text_rgb: [17, 24, 39],
        border_rgba: [15, 23, 42, 28],
        anim_hover_ms: 140,
        anim_flyout_ms: 160,
    };
}
