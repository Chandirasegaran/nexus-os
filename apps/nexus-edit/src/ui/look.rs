//! The colours of the text area, for dark and light.

use iced::Color;
use nexus_edit::syntax::Kind;
use nexus_ui::Ui;

#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub ink: Color,
    pub mute: Color,
    pub caret: Color,
    pub current: Color,
    pub selected: Color,
    pub found: Color,
    pub bracket: Color,
    pub thumb: Color,
    syntax: [Color; 5],
}

impl Look {
    pub fn new(ui: Ui) -> Self {
        let with = |c: Color, a: f32| Color { a, ..c };
        let rgb = Color::from_rgb8;
        let syntax = if ui.dark {
            [
                ui.mute(),
                rgb(0x9C, 0xD6, 0x8A),
                rgb(0x6C, 0xB2, 0xFF),
                rgb(0xF5, 0xB4, 0x6B),
                rgb(0x5F, 0xD0, 0xC5),
            ]
        } else {
            [
                ui.mute(),
                rgb(0x2E, 0x6B, 0x1F),
                rgb(0x1D, 0x55, 0xB0),
                rgb(0x9A, 0x4E, 0x00),
                rgb(0x0B, 0x6B, 0x66),
            ]
        };
        Self {
            ink: ui.ink(),
            mute: ui.mute(),
            caret: ui.accent(),
            current: with(ui.ink(), 0.05),
            selected: with(ui.accent(), 0.35),
            found: with(rgb(0xF5, 0xC5, 0x23), 0.33),
            bracket: with(ui.ink(), 0.22),
            thumb: with(ui.ink(), 0.25),
            syntax,
        }
    }

    pub fn of(&self, k: Kind) -> Color {
        self.syntax[match k {
            Kind::Comment => 0,
            Kind::Text => 1,
            Kind::Keyword => 2,
            Kind::Number => 3,
            Kind::Name => 4,
        }]
    }
}
