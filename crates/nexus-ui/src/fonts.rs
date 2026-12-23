//! Which fonts stand in for a letter the chosen one does not have.
//!
//! cosmic-text's own list for Linux asks DejaVu Sans before Noto Color Emoji,
//! so half the faces came out as black outlines.

use std::sync::Once;

use iced::advanced::graphics::text::cosmic_text::{Fallback, FontSystem, PlatformFallback, fontdb};
use iced::advanced::graphics::text::{cosmic_text, font_system};
use unicode_script::Script;

/// Google's emoji, to name where a picture is meant.
pub const EMOJI: iced::Font = iced::Font::with_name("Noto Color Emoji");

/// The fonts that keep plain signs (✓ → ▶ ★) as text come before the emoji.
/// None of them has the faces.
const FIRST: [&str; 5] = [
    "Noto Sans",
    "Noto Sans Math",
    "Noto Sans Symbols",
    "Noto Sans Symbols2",
    "Noto Color Emoji",
];

struct Nexus(Vec<&'static str>);

impl Nexus {
    fn new() -> Self {
        let rest = PlatformFallback.common_fallback().iter();
        let mut common = FIRST.to_vec();
        common.extend(rest.filter(|f| !FIRST.contains(f)));
        Self(common)
    }
}

impl Fallback for Nexus {
    fn common_fallback(&self) -> &[&'static str] {
        &self.0
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        PlatformFallback.forbidden_fallback()
    }

    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
        if script == Script::Tamil {
            return &["Anek Tamil", "Noto Sans Tamil"];
        }
        PlatformFallback.script_fallback(script, locale)
    }
}

/// `old` with our fallback list; its fonts are moved over, not loaded again.
pub fn with_fallback(old: FontSystem) -> FontSystem {
    let (locale, db) = old.into_locale_and_db();
    FontSystem::new_with_locale_and_db_and_fallback(locale, db, Nexus::new())
}

/// Puts the list in place in the font system everything is drawn with. Once;
/// call before the first window.
pub fn install() {
    static DONE: Once = Once::new();
    DONE.call_once(|| {
        let Ok(mut fonts) = font_system().write() else {
            return;
        };
        let empty = cosmic_text::FontSystem::new_with_locale_and_db(
            "en-US".into(),
            fontdb::Database::new(),
        );
        let old = std::mem::replace(fonts.raw(), empty);
        *fonts.raw() = with_fallback(old);
    });
}
