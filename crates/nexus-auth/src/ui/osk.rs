//! The on-screen keyboard of the sign-in screens. It is drawn by the program
//! that holds the password and types straight into its locked buffer: there is
//! no virtual-keyboard protocol, so no other program can type or listen. Its
//! messages name keys by their place, never by what they type.

use super::{Colours, Message, Screen};
use iced::{
    Alignment, Background, Border, Color, Element, Length,
    widget::{button, column, container, row, text},
};
use xkbcommon::xkb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Row and place in [`Osk::rows`].
    Char(usize, usize),
    Shift,
    Symbols,
    Back,
    Space,
    Enter,
    Hide,
}

/// Lower and upper letters of one key.
type Cap = (String, String);

#[derive(Default)]
pub struct Osk {
    pub shift: bool,
    pub symbols: bool,
    /// The layout the letters were read for.
    named: Option<String>,
    letters: Vec<Vec<Cap>>,
}

/// The physical rows, by the names every keymap has.
const ROWS: [&[&str]; 4] = [
    &["AE01", "AE02", "AE03", "AE04", "AE05", "AE06", "AE07", "AE08", "AE09", "AE10", "AE11", "AE12"],
    &["AD01", "AD02", "AD03", "AD04", "AD05", "AD06", "AD07", "AD08", "AD09", "AD10", "AD11", "AD12"],
    &["AC01", "AC02", "AC03", "AC04", "AC05", "AC06", "AC07", "AC08", "AC09", "AC10", "AC11", "BKSL"],
    &["TLDE", "AB01", "AB02", "AB03", "AB04", "AB05", "AB06", "AB07", "AB08", "AB09", "AB10"],
];

const SIGNS: [[&str; 2]; 4] = [
    ["1234567890-=", "!@#$%^&*()_+"],
    ["[]{}<>/\\|`~", "[]{}<>/\\|`~"],
    [";:'\",.?!@#&", ";:'\",.?!@#&"],
    ["+-*/=_$%^()", "+-*/=_$%^()"],
];

fn symbol_rows() -> Vec<Vec<Cap>> {
    SIGNS
        .iter()
        .map(|[low, high]| {
            low.chars()
                .zip(high.chars())
                .map(|(l, h)| (l.to_string(), h.to_string()))
                .collect()
        })
        .collect()
}

/// The keyboard of the layout called `name`, from the same rules and settings
/// the compositor reads.
fn read(name: &str) -> Vec<Vec<Cap>> {
    let table = nexus_config::load().table;
    let own = |key: &str, var: &str| {
        table
            .get("keyboard")
            .and_then(|k| k.get(key))
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .or_else(|| std::env::var(var).ok())
            .unwrap_or_default()
    };
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let Some(map) = xkb::Keymap::new_from_names(
        &context,
        "",
        "",
        &own("layout", "XKB_DEFAULT_LAYOUT"),
        &own("variant", "XKB_DEFAULT_VARIANT"),
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    ) else {
        return Vec::new();
    };
    let layout = (0..map.num_layouts())
        .find(|i| map.layout_get_name(*i) == name)
        .unwrap_or(0);
    ROWS.iter()
        .map(|row| {
            row.iter()
                .filter_map(|code| {
                    let key = map.key_by_name(*code)?;
                    let cap = |level| {
                        map.key_get_syms_by_level(key, layout, level)
                            .first()
                            .and_then(|s| char::from_u32(xkb::keysym_to_utf32(*s)))
                            .filter(|c| !c.is_control())
                            .map(String::from)
                    };
                    let low = cap(0)?;
                    let high = cap(1).unwrap_or_else(|| low.clone());
                    Some((low, high))
                })
                .collect()
        })
        .collect()
}

impl Osk {
    /// Read the letters again if the layout changed.
    pub fn follow(&mut self, layout: &str) {
        if self.named.as_deref() != Some(layout) {
            self.letters = read(layout);
            // Without a keymap the signs page still types.
            if self.letters.iter().all(Vec::is_empty) {
                self.letters = ["1234567890-=", "qwertyuiop[]", "asdfghjkl;'\\", "`zxcvbnm,./"]
                    .iter()
                    .map(|r| r.chars().map(|c| (c.to_string(), c.to_uppercase().to_string())).collect())
                    .collect();
            }
            self.named = Some(layout.to_owned());
        }
    }

    fn rows(&self) -> Vec<Vec<Cap>> {
        if self.symbols {
            symbol_rows()
        } else {
            self.letters.clone()
        }
    }

    /// What the key at this place types now.
    pub fn typed(&self, row: usize, at: usize) -> Option<String> {
        let (low, high) = self.rows().get(row)?.get(at)?.clone();
        Some(if self.shift { high } else { low })
    }

    /// The height it takes with keys `key` high.
    pub fn height(key: f32) -> f32 {
        5.0 * key + 4.0 * GAP + 2.0 * PAD
    }
}

const GAP: f32 = 4.0;
const PAD: f32 = 8.0;

impl Screen {
    fn cap<'a>(&self, label: String, key: Key, width: Length, high: f32, on: bool) -> Element<'a, Message> {
        let Colours {
            ink,
            accent,
            on_accent,
            key: face,
            ..
        } = self.colours();
        let quiet = self.access.hide_keys;
        let size = if label.chars().count() > 1 { 14.0 } else { 18.0 };
        button(
            container(text(label).size(size).color(if on { on_accent } else { ink }))
                .center(Length::Fill),
        )
        .width(width)
        .height(high)
        .padding(0)
        .on_press(Message::Osk(key))
        .style(move |_, status| button::Style {
            background: Some(Background::Color(if on {
                accent
            } else if !quiet && status == button::Status::Pressed {
                Color { a: 0.45, ..accent }
            } else if !quiet && status == button::Status::Hovered {
                Color { a: 0.22, ..ink }
            } else {
                face
            })),
            border: Border {
                color: Color { a: 0.18, ..ink },
                width: 1.0,
                radius: 8.0.into(),
            },
            ..button::Style::default()
        })
        .into()
    }

    /// The keyboard, `width` wide with keys `high` tall.
    pub(super) fn keyboard_view<'a>(&'a self, width: f32, high: f32) -> Element<'a, Message> {
        let card = self.colours().card;
        let mut all = column![].spacing(GAP);
        for (r, caps) in self.osk.rows().iter().enumerate() {
            let mut line = row![].spacing(GAP);
            if r == 3 {
                line = line.push(self.cap("Shift".into(), Key::Shift, Length::FillPortion(3), high, self.osk.shift));
            }
            for (i, (low, up)) in caps.iter().enumerate() {
                let label = if self.osk.shift { up } else { low };
                line = line.push(self.cap(label.clone(), Key::Char(r, i), Length::FillPortion(2), high, false));
            }
            if r == 3 {
                line = line.push(self.cap("Back".into(), Key::Back, Length::FillPortion(3), high, false));
            }
            all = all.push(line);
        }
        let symbols = if self.osk.symbols { "Letters" } else { "?123" };
        let mut last = row![
            self.cap("Hide".into(), Key::Hide, Length::FillPortion(3), high, false),
            self.cap(symbols.into(), Key::Symbols, Length::FillPortion(3), high, false),
            self.cap("Space".into(), Key::Space, Length::FillPortion(10), high, false),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center);
        last = last.push(self.cap("Enter".into(), Key::Enter, Length::FillPortion(4), high, false));
        all = all.push(last);
        container(all)
            .padding(PAD)
            .width(width)
            .style(move |_| container::background(card).border(Border::default().rounded(14)))
            .into()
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
        o.shift = true;
        assert_eq!(o.typed(1, 0).as_deref(), Some("Q"));
        o.symbols = true;
        assert_eq!(o.typed(0, 0).as_deref(), Some("!"));
        assert_eq!(o.typed(9, 0), None);
        assert!(!format!("{:?}", Key::Char(1, 0)).contains('q'));
    }
}
