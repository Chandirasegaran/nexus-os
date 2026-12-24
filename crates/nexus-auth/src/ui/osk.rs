//! The on-screen keyboard of the sign-in screens. It is drawn by the program
//! that holds the password and types straight into its locked buffer: there is
//! no virtual-keyboard protocol, so no other program can type or listen. Its
//! messages name keys by their place, never by what they type.

use super::{Colours, Message, Screen};
use iced::{Color, Element};
pub use nexus_ui::osk::{Key, KeyStyle, Osk, ShiftState, lock_view};

impl Screen {
    /// The keyboard, `width` wide with keys `high` tall.
    pub(super) fn keyboard_view<'a>(&'a self, width: f32, high: f32) -> Element<'a, Message> {
        let Colours {
            ink,
            accent,
            on_accent,
            key: face,
            card,
            ..
        } = self.colours();
        let style = KeyStyle {
            ink,
            on_ink: on_accent,
            face,
            control: card,
            hover: Color { a: 0.22, ..ink },
            pressed: Color { a: 0.45, ..accent },
            on: accent,
            border: Color { a: 0.18, ..ink },
            surface: card,
            quiet: self.access.hide_keys,
            radius: 8.0,
        };
        lock_view(&self.osk, style, width, high, Message::Osk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_type_capitals_and_signs_and_name_no_text() {
        let mut o = Osk::default();
        o.follow("English (US)");
        assert_eq!(o.typed(1, 0).as_deref(), Some("q"));
        o.shift = ShiftState::Once;
        assert_eq!(o.typed(1, 0).as_deref(), Some("Q"));
        o.symbols = true;
        assert_eq!(o.typed(0, 0).as_deref(), Some("!"));
        assert_eq!(o.typed(9, 0), None);
        assert!(!format!("{:?}", Key::Char(1, 0)).contains('q'));
    }
}
