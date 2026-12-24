//! Programmer mode controls: word size, base rows, and interactive bit grid.

use crate::app::{Calculator, Msg};
use iced::{
    Alignment, Element, Length,
    widget::{Space, column, container, row, text},
};
use nexus_app::Ui;
use shell_core::calc::prog::Base;

/// `short` windows give the grid only the lines it needs, and slimmer rows.
pub fn view<'a>(app: &Calculator, ui: Ui, width: f32, short: bool) -> Element<'a, Msg> {
    let c = &app.calc;
    let mut index = 0;
    let mut ring = || {
        index += 1;
        app.ring == Some(index - 1)
    };
    let mut words = row![].spacing(2);
    for bits in [8, 16, 32, 64] {
        let on = c.word.0 == bits;
        let face = container(text(format!("{bits} bit")).size(12)).center(Length::Fill);
        let key = ui
            .tile_button(face, Some(Msg::Word(bits)), false, ring())
            .width(56)
            .height(24);
        words = words.push(if on { Element::from(ui.well(key, 8.0)) } else { key.into() });
    }
    let value = c.bits().ok();
    let bases = base_rows(app, ui, value, if short { 20.0 } else { 23.0 }, &mut ring);
    let grid = bit_grid(c.word.0, value, ui, width, &mut ring);
    column![
        words,
        bases,
        // Tall windows keep room for 64 bits, so that nothing above moves.
        container(grid)
            .width(Length::Fill)
            .height(if short { Length::Shrink } else { Length::Fixed(4.0 * 21.0) })
            .align_x(Alignment::Center),
    ]
    .spacing(4)
    .into()
}

fn base_rows<'a>(
    app: &Calculator,
    ui: Ui,
    value: Option<shell_core::calc::prog::Value>,
    height: f32,
    ring: &mut impl FnMut() -> bool,
) -> Element<'a, Msg> {
    let c = &app.calc;
    let mut bases = column![];
    for base in Base::ALL {
        let shown = value.map_or_else(String::new, |v| grouped(&c.word.write(v.bits, base), base));
        let on = c.base == base;
        let color = if on { ui.ink() } else { ui.mute() };
        let size = if shown.len() > 48 { 10.0 } else { 13.0 };
        let line = row![
            text(base.name()).size(11).color(color).width(34),
            text(shown).size(size).font(nexus_ui::mono()).color(color),
        ]
        .align_y(Alignment::Center);
        let key = ui
            .tile_button(
                container(line).center_y(Length::Fill).padding([0, 8]),
                Some(Msg::Base(base)),
                false,
                ring(),
            )
            .width(Length::Fill)
            .height(height);
        bases = bases.push(if on { Element::from(ui.well(key, 8.0)) } else { key.into() });
    }
    bases.into()
}

fn bit_grid<'a>(
    word_bits: u32,
    value: Option<shell_core::calc::prog::Value>,
    ui: Ui,
    width: f32,
    ring: &mut impl FnMut() -> bool,
) -> Element<'a, Msg> {
    let cell = ((width - 16.0 - 3.0 * 10.0) / 16.0).clamp(12.0, 26.0);
    let mut grid = column![].spacing(1);
    for line in (0..word_bits.div_ceil(16)).rev() {
        let low = line * 16;
        let high = (low + 16).min(word_bits);
        let mut cells = row![].align_y(Alignment::Center);
        for bit in (low..high).rev() {
            let set = value.is_some_and(|v| v.bits >> bit & 1 == 1);
            let face = container(
                text(if set { "1" } else { "0" })
                    .size(13)
                    .font(nexus_ui::mono())
                    .color(match (set, ui.dark) {
                        (true, true) => ui.accent(),
                        (true, false) => ui.ink(),
                        _ => ui.mute(),
                    }),
            )
            .center(Length::Fill);
            cells = cells.push(
                ui.tile_button(face, Some(Msg::Bit(bit)), false, ring())
                    .width(cell)
                    .height(20),
            );
            if bit % 4 == 0 && bit > low {
                cells = cells.push(Space::new().width(10));
            }
        }
        // A single line needs no number: it would read as one more bit.
        let number = if word_bits > 16 { format!("{low}") } else { String::new() };
        let label = text(number).size(10).color(ui.mute());
        grid = grid.push(
            row![cells, label.width(18)]
                .spacing(4)
                .align_y(Alignment::Center),
        );
    }
    grid.into()
}

/// Hex and binary in fours, octal in threes, for reading.
pub fn grouped(digits: &str, base: Base) -> String {
    let size = match base {
        Base::Hex | Base::Bin => 4,
        Base::Oct => 3,
        Base::Dec => return digits.replace('-', "−"),
    };
    let chars: Vec<char> = digits.chars().collect();
    let first = chars.len() % size;
    let mut out = String::new();
    for (i, c) in chars.iter().enumerate() {
        if i > 0 && (i + size - first).is_multiple_of(size) {
            out.push(' ');
        }
        out.push(*c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_from_the_right() {
        assert_eq!(grouped("1FFFF", Base::Hex), "1 FFFF");
        assert_eq!(grouped("11110000", Base::Bin), "1111 0000");
        assert_eq!(grouped("-123", Base::Dec), "−123");
    }
}
