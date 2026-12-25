//! The apps behind the tray's arrow, and a tray program's own menu.

use super::{Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
    tray::{self, Act},
};
use iced::{
    Alignment, Element, Length,
    keyboard::{Key, key::Named},
    widget::{Space, column, container, row, text},
};
use nexus_tray::{Entry, Toggle};
use nexus_ui::{
    Kind as Button, Ui, glyph,
    nav::{Act as Nav, Ring},
};

const WIDTH: f32 = 280.0;
const LINE: f32 = 34.0;
const RULE: f32 = 9.0;

fn one_line<'a>(words: &str, size: f32) -> Element<'a, Message> {
    container(
        text(words.to_owned())
            .size(size)
            .wrapping(text::Wrapping::None),
    )
    .width(Length::Fill)
    .clip(true)
    .into()
}

/// Without a top bar the icons are in the task bar.
fn side(data: &Data) -> Alignment {
    if data.settings.top_bar.show {
        Alignment::Start
    } else {
        Alignment::End
    }
}

/// The apps that have no room on the bar.
#[derive(Default)]
pub struct More {
    ring: Ring,
}

impl Panel for More {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let (_, rest) = data.tray.parts(&data.settings);
        let mut list = column![].padding(8);
        for (i, item) in rest.iter().enumerate() {
            let show = ui.button(
                "Show on bar",
                Button::Plain,
                Some(Message::Do(tray::effect(Act::Show(item.key.clone())))),
                false,
            );
            let line = row![
                tray::face(&data.tray, item, 22.0, ui.ink(), false, ui),
                one_line(&item.name, 14.0),
                show,
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            let open = Effect::Chain(vec![
                Effect::Close,
                tray::effect(Act::Open(item.key.clone())),
            ]);
            list = list.push(
                iced::widget::mouse_area(
                    ui.row_button(line, Some(Message::Do(open)), false, self.ring.is(i))
                        .height(48),
                )
                .on_right_release(Message::Do(tray::effect(Act::Menu(item.key.clone())))),
            );
        }
        let high = (rest.len() as f32 * 48.0 + 16.0).min(room.height - 16.0);
        ui.panel(ui.scroll(list), 12.0)
            .width(320)
            .height(high)
            .into()
    }

    fn place(&self, data: &Data, _: Room) -> Place {
        Place {
            y: side(data),
            ..Place::top_right()
        }
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        let (_, rest) = data.tray.parts(&data.settings);
        if press.is(Named::ContextMenu) {
            return self
                .ring
                .at
                .and_then(|i| rest.get(i))
                .map(|i| tray::effect(Act::Menu(i.key.clone())))
                .into_iter()
                .collect();
        }
        match self.ring.key(&press.key, press.modifiers, rest.len(), 1) {
            Nav::Activate(i) => rest.get(i).map_or_else(Vec::new, |item| {
                vec![Effect::Close, tray::effect(Act::Open(item.key.clone()))]
            }),
            _ => Vec::new(),
        }
    }
}

/// A program's menu. A submenu takes the place of the one it is in.
pub struct Menu {
    x: f32,
    ring: Ring,
    /// The submenus gone into.
    inside: Vec<i32>,
}

fn under<'a>(lines: &'a [Entry], inside: &[i32]) -> Option<(&'a [Entry], &'a str)> {
    let mut at = (lines, "");
    for id in inside {
        let entry = at.0.iter().find(|e| e.id == *id && e.submenu)?;
        at = (&entry.children, &entry.label);
    }
    Some(at)
}

impl Menu {
    pub fn new(x: f32) -> Self {
        Self {
            x,
            ring: Ring::default(),
            inside: Vec::new(),
        }
    }

    fn lines<'a>(&self, data: &'a Data) -> (&'a [Entry], &'a str) {
        data.tray
            .menu
            .as_ref()
            .and_then(|m| under(m.lines.as_deref()?, &self.inside))
            .unwrap_or((&[], ""))
    }

    /// The lines that can be chosen, by their place.
    fn stops(lines: &[Entry]) -> Vec<usize> {
        (0..lines.len())
            .filter(|&i| lines[i].enabled && !lines[i].separator)
            .collect()
    }

    fn choose(&self, key: &str, entry: &Entry) -> Vec<Effect> {
        if entry.submenu {
            vec![tray::effect(Act::Sub(key.to_owned(), entry.id))]
        } else {
            vec![
                tray::effect(Act::Click(key.to_owned(), entry.id)),
                Effect::Close,
            ]
        }
    }
}

impl Panel for Menu {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let Some(menu) = &data.tray.menu else {
            return Space::new().into();
        };
        let (lines, title) = self.lines(data);
        let sub = !self.inside.is_empty();
        if lines.is_empty() && !sub {
            let words = if menu.lines.is_none() {
                "This app does not answer."
            } else {
                "This app has no menu now."
            };
            return ui.panel(ui.text(words), 12.0).padding(16).into();
        }
        let mut list = column![].padding(6);
        let mut high = 12.0;
        if sub {
            let line = row![
                glyph::line(glyph::CHEVRON_LEFT, 16.0, ui.ink()),
                text(title.to_owned()).font(nexus_ui::bold())
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            list = list.push(
                ui.row_button(
                    line,
                    Some(Message::Input(super::Input::Tab(-1))),
                    false,
                    self.ring.is(0),
                )
                .height(LINE),
            );
            high += LINE;
        }
        // One column for ticks and pictures, only when there are any.
        let signs = lines
            .iter()
            .any(|l| l.toggle.is_some() || menu.picture(l.id).is_some());
        let stops = Self::stops(lines);
        for (i, entry) in lines.iter().enumerate() {
            if entry.separator {
                let line = ui.line();
                high += RULE;
                list = list.push(
                    container(container(Space::new().width(Length::Fill).height(1)).style(
                        move |_| container::Style {
                            background: Some(line.into()),
                            ..container::Style::default()
                        },
                    ))
                    .padding([4, 10]),
                );
                continue;
            }
            high += LINE;
            let ink = ui
                .ink()
                .scale_alpha(if entry.enabled { 1.0 } else { 0.45 });
            let mut line = row![].spacing(10).align_y(Alignment::Center);
            if signs {
                let sign: Element<'a, Message> = match (entry.toggle, menu.picture(entry.id)) {
                    (Some(Toggle::Check(true)), _) => glyph::line(glyph::CHECK, 16.0, ink).into(),
                    (Some(Toggle::Radio(true)), _) => container(Space::new().width(8).height(8))
                        .style(move |_| container::Style {
                            background: Some(ink.into()),
                            border: iced::border::rounded(4),
                            ..container::Style::default()
                        })
                        .into(),
                    (_, Some(picture)) => picture.view(16.0, ink, false),
                    _ => Space::new().into(),
                };
                line = line.push(container(sign).center_x(18).center_y(18));
            }
            line = line.push(
                container(
                    text(entry.label.clone())
                        .color(ink)
                        .wrapping(text::Wrapping::None),
                )
                .width(Length::Fill)
                .clip(true),
            );
            if !entry.shortcut.is_empty() {
                line = line.push(ui.muted(entry.shortcut.clone()).size(12));
            }
            if entry.submenu {
                line = line.push(glyph::line(glyph::CHEVRON_RIGHT, 16.0, ink));
            }
            let stop = stops.iter().position(|s| *s == i);
            let message = entry.enabled.then(|| {
                if entry.submenu {
                    Message::Input(super::Input::Tab(entry.id))
                } else {
                    Message::Do(Effect::Chain(self.choose(&menu.key, entry)))
                }
            });
            let focus = stop.is_some_and(|s| self.ring.is(s + usize::from(sub)));
            list = list.push(ui.row_button(line, message, false, focus).height(LINE));
        }
        ui.panel(ui.scroll(list), 12.0)
            .width(WIDTH)
            .height(high.min(room.height - 16.0))
            .into()
    }

    fn place(&self, data: &Data, room: Room) -> Place {
        let x = (self.x - 24.0).min(room.width - WIDTH - 8.0).max(8.0);
        Place {
            x: Alignment::Start,
            y: side(data),
            margin: (x, 8.0),
        }
    }

    fn input(&mut self, input: super::Input, data: &Data) -> Vec<Effect> {
        let super::Input::Tab(id) = input else {
            return Vec::new();
        };
        self.ring = Ring::default();
        if id < 0 {
            self.inside.pop();
            return Vec::new();
        }
        self.inside.push(id);
        data.tray
            .menu
            .as_ref()
            .map(|m| tray::effect(Act::Sub(m.key.clone(), id)))
            .into_iter()
            .collect()
    }

    /// The program changed its menu: leave a submenu that is gone.
    fn refresh(&mut self, data: &Data) {
        let lines = data.tray.menu.as_ref().and_then(|m| m.lines.as_deref());
        while !self.inside.is_empty() && under(lines.unwrap_or_default(), &self.inside).is_none() {
            self.inside.pop();
        }
    }

    fn back(&mut self, _: &Data) -> Option<Vec<Effect>> {
        self.inside.pop()?;
        self.ring = Ring::default();
        Some(Vec::new())
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        let (lines, _) = self.lines(data);
        let stops = Self::stops(lines);
        let sub = usize::from(!self.inside.is_empty());
        if press.key == Key::Named(Named::ArrowLeft) && sub == 1 {
            return self.input(super::Input::Tab(-1), data);
        }
        let entry = |at: usize| at.checked_sub(sub).and_then(|i| lines.get(*stops.get(i)?));
        let chosen = if press.key == Key::Named(Named::ArrowRight) {
            self.ring.at.filter(|&a| entry(a).is_some_and(|e| e.submenu))
        } else {
            match self
                .ring
                .key(&press.key, press.modifiers, stops.len() + sub, 1)
            {
                Nav::Activate(i) => Some(i),
                _ => None,
            }
        };
        let Some(at) = chosen else { return Vec::new() };
        let Some(entry) = entry(at) else {
            return self.input(super::Input::Tab(-1), data);
        };
        if entry.submenu {
            let id = entry.id;
            return self.input(super::Input::Tab(id), data);
        }
        let key = data.tray.menu.as_ref().map(|m| m.key.clone());
        key.map_or_else(Vec::new, |k| self.choose(&k, entry))
    }
}
