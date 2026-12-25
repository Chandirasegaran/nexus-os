//! Win+P: the four ways to use two screens, and the question whether to keep
//! the change, which answers "no" by itself.

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
};
use iced::{
    Alignment, Element, Length,
    keyboard::key::Named,
    widget::{Space, column, container, row, text},
};
use nexus_system::screens::Projection;
use nexus_ui::{Kind, Ui};
use std::time::Instant;

pub const CHOICES: [Projection; 4] = [
    Projection::ThisOnly,
    Projection::Duplicate,
    Projection::Extend,
    Projection::SecondOnly,
];

pub fn name(p: Projection) -> &'static str {
    match p {
        Projection::ThisOnly => "This screen only",
        Projection::Duplicate => "Duplicate",
        Projection::Extend => "Extend",
        Projection::SecondOnly => "Second screen only",
    }
}

/// A small picture of the two screens: filled ones are lit.
fn picture<'a>(ui: Ui, p: Projection, ink: iced::Color) -> Element<'a, Message> {
    let screen = |lit: bool, label: &'static str| {
        let fill = if lit {
            ink.scale_alpha(0.3)
        } else {
            iced::Color::TRANSPARENT
        };
        container(text(label).size(10).color(ink))
            .center(Length::Fill)
            .width(26)
            .height(18)
            .style(move |_| container::Style {
                background: Some(fill.into()),
                border: iced::Border {
                    color: ink,
                    width: 1.2,
                    radius: 3.0.into(),
                },
                ..container::Style::default()
            })
    };
    let _ = ui;
    let (first, second) = match p {
        Projection::ThisOnly => ((true, "1"), (false, "")),
        Projection::Duplicate => ((true, "1"), (true, "1")),
        Projection::Extend => ((true, "1"), (true, "2")),
        Projection::SecondOnly => ((false, ""), (true, "2")),
    };
    row![screen(first.0, first.1), screen(second.0, second.1)]
        .spacing(3)
        .into()
}

/// The outside monitors with no brightness over DDC/CI, once they were asked.
fn buttons_only(data: &Data) -> Vec<String> {
    let power = &data.sys.power;
    if !power.detected {
        return Vec::new();
    }
    let answers = |name: &str, model: &str| {
        power.external.iter().any(|m| {
            m.percent.is_some()
                && (m.output.as_deref() == Some(name)
                    || m.output.is_none() && !model.is_empty() && m.name.contains(model))
        })
    };
    data.outputs
        .iter()
        .filter(|o| !crate::sys::internal(&o.name) && !answers(&o.name, &o.model))
        .map(|o| {
            if o.model.is_empty() {
                o.name.clone()
            } else {
                o.model.clone()
            }
        })
        .collect()
}

#[derive(Debug, Default)]
pub struct Project {
    focus: usize,
    /// Moved on by pressing P again, so letting go of Win chooses.
    stepped: bool,
}

impl Project {
    pub fn new(data: &Data) -> Self {
        Self {
            focus: data
                .screens
                .shown()
                .and_then(|p| CHOICES.iter().position(|c| *c == p))
                .unwrap_or(0),
            stepped: false,
        }
    }
}

impl Panel for Project {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, _room: Room) -> Element<'a, Message> {
        let single = data.screens.monitors.len() < 2;
        let shown = data.screens.shown();
        let mut list = column![ui.heading("Screens")].spacing(4);
        if single {
            list = list.push(
                ui.muted("Only one screen is connected.")
                    .size(13)
                    .width(Length::Fill),
            );
        }
        for (i, p) in CHOICES.iter().enumerate() {
            let selected = shown == Some(*p) && !single;
            let ink = if selected { ui.on_accent() } else { ui.ink() };
            list = list.push(
                ui.row_button(
                    row![picture(ui, *p, ink), text(name(*p))]
                        .spacing(14)
                        .align_y(Alignment::Center),
                    (!single).then(|| Message::Do(Effect::Project(*p))),
                    selected,
                    self.focus == i && !single,
                )
                .height(46),
            );
        }
        // A monitor that does not answer over the cable has no slider.
        for name in buttons_only(data) {
            list = list.push(
                ui.muted(format!("{name}: can only be dimmed with its own buttons."))
                    .size(12)
                    .width(Length::Fill),
            );
        }
        ui.panel(list.padding(12), 16.0).width(300).into()
    }

    fn place(&self, _data: &Data, _room: Room) -> Place {
        Place::top_right()
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        if press.is(Named::ArrowDown) || press.is(Named::Tab) {
            self.focus = (self.focus + 1) % 4;
        } else if press.is(Named::ArrowUp) {
            self.focus = (self.focus + 3) % 4;
        } else if (press.is(Named::Enter) || press.is(Named::Space))
            && data.screens.monitors.len() > 1
        {
            return vec![Effect::Project(CHOICES[self.focus])];
        }
        Vec::new()
    }

    fn input(&mut self, input: Input, data: &Data) -> Vec<Effect> {
        if data.screens.monitors.len() < 2 {
            return Vec::new();
        }
        match input {
            Input::Cycle => {
                self.focus = (self.focus + 1) % 4;
                self.stepped = true;
            }
            Input::Release if std::mem::take(&mut self.stepped) => {
                return vec![Effect::Project(CHOICES[self.focus])];
            }
            _ => {}
        }
        Vec::new()
    }
}

/// "Keep these display settings?"
#[derive(Debug, Default)]
pub struct Keep {
    /// 0 is going back, the safe answer to a blind Enter.
    focus: usize,
}

impl Panel for Keep {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, _room: Room) -> Element<'a, Message> {
        let left = data.screens.deadline().map_or(0, |d| {
            d.saturating_duration_since(Instant::now())
                .as_secs_f32()
                .ceil() as u64
        });
        let buttons = row![
            Space::new().width(Length::Fill),
            ui.button(
                "Keep changes",
                Kind::Plain,
                Some(Message::Do(Effect::Keep(true))),
                self.focus == 1
            ),
            ui.button(
                "Revert",
                Kind::Solid,
                Some(Message::Do(Effect::Keep(false))),
                self.focus == 0
            ),
        ]
        .spacing(8);
        let body = column![
            text("Keep these display settings?")
                .size(20)
                .font(nexus_ui::bold())
                .color(ui.ink()),
            ui.muted(format!("Going back in {left} s")),
            buttons
        ]
        .spacing(14);
        ui.panel(body.padding(20), 16.0).width(380).into()
    }

    fn place(&self, _data: &Data, room: Room) -> Place {
        Place::centre((room.height / 2.0 - 90.0).max(0.0))
    }

    fn key(&mut self, press: &Press, _data: &Data) -> Vec<Effect> {
        if press.is(Named::ArrowLeft) || press.is(Named::ArrowRight) || press.is(Named::Tab) {
            self.focus = 1 - self.focus;
        } else if press.is(Named::Enter) || press.is(Named::Space) {
            return vec![Effect::Keep(self.focus == 1)];
        }
        Vec::new()
    }
}
