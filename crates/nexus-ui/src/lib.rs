//! The NexusOS controls, matching `prototypes/desktop/project/nexus.css`.
//!
//! Everything hangs off one small value, [`Ui`]: the colours of the current
//! theme, the accent from settings and an opacity for fading whole panels.
//! Build it from the settings and rebuild it when they change; widgets made
//! from it then follow at once.
//!
//! ```no_run
//! # use nexus_ui::{Ui, Kind};
//! # #[derive(Clone)] enum Message { Save }
//! let ui = Ui::new(&nexus_config::load().settings.appearance);
//! let save: iced::Element<'_, Message> = ui.button("Save", Kind::Solid, Some(Message::Save), false).into();
//! ```
//!
//! | CSS | here |
//! |---|---|
//! | `.b`, `.b.solid` | [`Ui::button`] |
//! | `.i`, `.i.on` | [`Ui::icon_button`] |
//! | `.r`, `.r.on` | [`Ui::row_button`] |
//! | `.ra`, `.tbn` | [`Ui::rail_button`] |
//! | `.t` | [`Ui::toggle`] |
//! | `.s` | [`Ui::slider`] |
//! | `.f` | [`Ui::text_field`], [`Ui::search_field`] |
//! | `.pop` | [`Ui::panel`], [`Ui::menu`], [`Ui::dialog`] |
//! | `.scroll` | [`Ui::scroll`] |
//!
//! Load [`FONT_UI`] and [`FONT_MONO`] with `.font(..)` *after* any
//! `.settings(..)` call, which would otherwise drop them.
//!
//! A window's whole view goes in [`steady`] and [`glide`]: pointer places that
//! are right on a busy PC, and smooth scrolling.
//!
//! iced buttons cannot take keyboard focus, so controls have a `focused`
//! flag that draws the ring, and [`nav::Ring`] moves it with Tab and the
//! arrow keys. Window tabs for our own apps are in [`tabs`].

pub mod anim_icon;
pub mod fonts;
pub mod glide;
pub mod glyph;
pub mod icons;
pub mod marks;
pub mod motion;
pub mod nav;
pub mod osk;
pub mod status;
mod steady;
pub mod tabs;
pub mod tokens;
pub mod wall;
mod widgets;
pub use glide::{glide, raw_wheel, wheel_step};
pub use steady::{pointer_x, steady};

use iced::{Color, Font, font};
use nexus_config::Appearance;
use shell_core::theme::{self, Theme};
pub use widgets::{Kind, MenuItem};

/// Hanken Grotesk, to hand to `iced` at start.
pub const FONT_UI: &[u8] = include_bytes!("../../../assets/fonts/hanken-grotesk/HankenGrotesk.ttf");
/// Spline Sans Mono.
pub const FONT_MONO: &[u8] =
    include_bytes!("../../../assets/fonts/spline-sans-mono/SplineSansMono.ttf");

pub const fn ui_font() -> Font {
    Font::with_name("Hanken Grotesk")
}

pub const fn weight(weight: font::Weight) -> Font {
    Font {
        weight,
        ..ui_font()
    }
}

pub const fn bold() -> Font {
    weight(font::Weight::Semibold)
}

pub const fn mono() -> Font {
    Font::with_name("Spline Sans Mono")
}

/// The theme in use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ui {
    pub tokens: Theme,
    pub dark: bool,
    /// Multiplies every colour, to fade a panel in.
    pub alpha: f32,
}

impl Ui {
    pub fn new(appearance: &Appearance) -> Self {
        // Every program of ours makes one before it draws its first window.
        // Tests build their own font system.
        #[cfg(not(test))]
        fonts::install();
        let look = if appearance.dark {
            theme::Appearance::Dark
        } else {
            theme::Appearance::Light
        };
        let mut tokens = Theme::with_accent(look, theme::Color::rgb(appearance.accent_rgb()));
        if appearance.contrast {
            // Quiet words and lines come most of the way to the ink.
            let ink = tokens.ink;
            tokens.mute = tokens.mute.toward(ink, 0.6);
            tokens.line = tokens.line.toward(ink, 0.55);
        }
        Self {
            tokens,
            dark: appearance.dark,
            alpha: 1.0,
        }
    }

    pub fn faded(mut self, alpha: f32) -> Self {
        self.alpha *= alpha.clamp(0.0, 1.0);
        self
    }

    /// A ground colour `0xRRGGBB` turned to the hue of this theme's surfaces.
    pub fn in_hue(&self, rgb: u32) -> Color {
        self.color(theme::Color::rgb(rgb).with_hue_of(self.tokens.surface))
    }

    /// The same, in the hue of the bars.
    pub fn in_rail_hue(&self, rgb: u32) -> Color {
        self.color(theme::Color::rgb(rgb).with_hue_of(self.tokens.rail))
    }

    pub fn color(&self, c: theme::Color) -> Color {
        let [r, g, b, a] = c.to_f32();
        Color {
            r,
            g,
            b,
            a: a * self.alpha,
        }
    }

    pub fn surface(&self) -> Color {
        self.color(self.tokens.surface)
    }
    pub fn panel_fill(&self) -> Color {
        self.color(self.tokens.panel)
    }
    pub fn line(&self) -> Color {
        self.color(self.tokens.line)
    }
    pub fn ink(&self) -> Color {
        self.color(self.tokens.ink)
    }
    pub fn mute(&self) -> Color {
        self.color(self.tokens.mute)
    }
    pub fn hover(&self) -> Color {
        self.color(self.tokens.hover)
    }
    pub fn rail(&self) -> Color {
        self.color(self.tokens.rail)
    }
    pub fn rail_ink(&self) -> Color {
        self.color(self.tokens.rail_ink)
    }
    pub fn accent(&self) -> Color {
        self.color(self.tokens.accent)
    }
    pub fn on_accent(&self) -> Color {
        self.color(self.tokens.on_accent)
    }

    /// A theme colour as this `Ui` shows it, faded with the rest.
    pub fn color_of(&self, c: Color) -> Color {
        Color {
            a: c.a * self.alpha,
            ..c
        }
    }

    /// The status colours for this theme's panels.
    pub fn states(&self) -> tokens::States {
        if self.dark {
            tokens::DARK
        } else {
            tokens::LIGHT
        }
    }
}
