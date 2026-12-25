//! Win+K and the Cast tile: screens and speakers nearby. One click starts,
//! and the same place stops it.

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    cast::{self, Act},
    effect::Effect,
};
use iced::{
    Element, Length,
    keyboard::key::Named,
    widget::{column, scrollable},
};
use nexus_ui::{Kind, Ui};
use std::path::PathBuf;

#[derive(Debug)]
pub struct Cast {
    /// A film or song from Files, waiting for a device.
    file: Option<PathBuf>,
    focus: usize,
}

impl Cast {
    pub fn new(file: Option<PathBuf>) -> Self {
        cast::open();
        Self { file, focus: 0 }
    }

    /// Each row: what it says, what is under the name, and what a click does.
    fn rows(&self, data: &Data) -> Vec<(String, &'static str, Option<Act>)> {
        let file = self.file.as_ref();
        data.cast
            .devices
            .iter()
            .map(|(id, name, kind)| {
                let id = id.clone();
                let (says, act) = match (kind.as_str(), file) {
                    ("chromecast" | "dlna" | "speaker", Some(f)) => {
                        ("Play the file", Some(Act::File(id, f.clone())))
                    }
                    (_, Some(_)) => ("Cannot play a file", None),
                    ("chromecast" | "miracast", None) => ("Show the screen", Some(Act::Screen(id))),
                    ("speaker" | "airplay", None) => ("Play all sound", Some(Act::Sound(id))),
                    _ => ("Right-click a file in Files to cast it", None),
                };
                (name.clone(), says, act)
            })
            .collect()
    }

    fn busy(data: &Data) -> bool {
        matches!(data.cast.state.as_str(), "connecting" | "casting")
    }

    fn choices(&self, data: &Data) -> Vec<Act> {
        let stop = Self::busy(data).then_some(Act::Stop);
        stop.into_iter()
            .chain(self.rows(data).into_iter().filter_map(|r| r.2))
            .collect()
    }
}

impl Drop for Cast {
    fn drop(&mut self) {
        cast::close();
    }
}

impl Panel for Cast {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let view = &data.cast;
        let mut list = column![ui.heading("Cast")].spacing(4);
        if let Some(file) = &self.file {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            list = list.push(ui.muted(name.into_owned()).size(13).width(Length::Fill));
        }
        let mut at = 0;
        if Self::busy(data) {
            let what = if view.state == "casting" {
                format!("Casting to {}", view.name)
            } else {
                format!("Connecting to {}\u{2026}", view.name)
            };
            list = list.push(ui.text(what));
            if !view.trouble.is_empty() {
                list = list.push(ui.muted(view.trouble.clone()).size(12));
            }
            list = list.push(ui.button(
                "Stop",
                Kind::Solid,
                Some(Message::Do(Effect::Cast(Act::Stop))),
                self.focus == at,
            ));
            at += 1;
        } else if view.state == "failed" {
            list = list.push(ui.muted(view.trouble.clone()).size(13).width(Length::Fill));
        }
        let rows = self.rows(data);
        if rows.is_empty() {
            list = list.push(
                ui.muted("Looking for screens and speakers\u{2026}")
                    .size(13),
            );
            list = list.push(
                ui.muted("Televisions with only Miracast are not supported yet.")
                    .size(12)
                    .width(Length::Fill),
            );
        }
        for (name, says, act) in rows {
            let focused = act.is_some() && self.focus == at;
            at += usize::from(act.is_some());
            list = list.push(
                ui.row_button(
                    column![ui.text(name), ui.muted(says).size(12)].spacing(1),
                    act.map(|a| Message::Do(Effect::Cast(a))),
                    false,
                    focused,
                )
                .height(48),
            );
        }
        if !view.note.is_empty() {
            list = list.push(ui.muted(view.note.clone()).size(12).width(Length::Fill));
        }
        ui.panel(scrollable(list.padding(12)).height(Length::Shrink), 16.0)
            .width(320)
            .max_height((room.height - 16.0).max(200.0))
            .into()
    }

    fn place(&self, _data: &Data, _room: Room) -> Place {
        Place::top_right()
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        let choices = self.choices(data);
        let count = choices.len().max(1);
        if press.is(Named::ArrowDown) || press.is(Named::Tab) {
            self.focus = (self.focus + 1) % count;
        } else if press.is(Named::ArrowUp) {
            self.focus = (self.focus + count - 1) % count;
        } else if (press.is(Named::Enter) || press.is(Named::Space))
            && let Some(act) = choices.get(self.focus)
        {
            return vec![Effect::Cast(act.clone())];
        }
        Vec::new()
    }

    fn input(&mut self, _input: Input, _data: &Data) -> Vec<Effect> {
        Vec::new()
    }
}
