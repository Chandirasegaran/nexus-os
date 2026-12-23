//! Run a command (Win+R).

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
};
use iced::{
    Alignment, Element, Length,
    keyboard::key::Named,
    widget::{Space, column, row},
};
use nexus_ui::{Kind, Ui};

pub const FIELD: &str = "run-command";

#[derive(Default)]
pub struct Run {
    line: String,
}

impl Panel for Run {
    fn view<'a>(&'a self, _: &'a Data, ui: Ui, _: Room) -> Element<'a, Message> {
        let go = (!self.line.trim().is_empty())
            .then(|| Message::Do(Effect::Run(self.line.trim().into())));
        let content = column![
            ui.heading("Run"),
            ui.muted("Type the name of a program, with any options."),
            ui.text_field("Command", &self.line)
                .id(FIELD)
                .on_input(|t| Message::Input(Input::Text(t))),
            row![
                Space::new().width(Length::Fill),
                ui.button("Cancel", Kind::Plain, Some(Message::CloseFlyout), false),
                ui.button("Run", Kind::Solid, go, false),
            ]
            .spacing(8),
        ]
        .spacing(10)
        .padding(16);
        ui.panel(content, 16.0).width(380).into()
    }

    fn place(&self, _: &Data, _: Room) -> Place {
        Place::bottom(Alignment::Start, 10.0)
    }

    fn key(&mut self, press: &Press, _: &Data) -> Vec<Effect> {
        if press.is(Named::Enter) && !self.line.trim().is_empty() {
            return vec![Effect::Run(self.line.trim().into())];
        }
        Vec::new()
    }

    fn input(&mut self, input: Input, _: &Data) -> Vec<Effect> {
        if let Input::Text(t) = input {
            self.line = t;
        }
        Vec::new()
    }

    fn field(&self) -> Option<&'static str> {
        Some(FIELD)
    }
}
