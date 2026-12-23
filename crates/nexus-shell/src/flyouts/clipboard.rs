//! Clipboard history (Win+V).

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    clipboard::Content,
    effect::Effect,
};
use iced::{
    Alignment, Element, Length,
    keyboard::key::Named,
    widget::{Space, column, container, image, row, text},
};
use nexus_ui::{Kind, Ui, glyph, nav::Ring};

pub const FIELD: &str = "clip-search";

#[derive(Default)]
pub struct Clipboard {
    query: String,
    ring: Ring,
}

/// The first lines of a copy, short enough for a card.
pub fn preview(text: &str) -> String {
    let mut out: String = text.trim().lines().take(3).collect::<Vec<_>>().join("\n");
    if out.chars().count() > 160 {
        out = out.chars().take(160).collect::<String>() + "\u{2026}";
    }
    out
}

impl Panel for Clipboard {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let header = row![
            ui.heading("Clipboard"),
            Space::new().width(Length::Fill),
            ui.button(
                "Clear all",
                Kind::Plain,
                (!data.clips.entries.is_empty()).then_some(Message::Do(Effect::ClearClips)),
                false
            )
            .height(32),
        ]
        .align_y(Alignment::Center);
        let search = ui
            .text_field("Search what you copied", &self.query)
            .id(FIELD)
            .on_input(|t| Message::Input(Input::Text(t)));
        let mut list = column![].spacing(8);
        let entries = data.clips.view(&self.query);
        if !data.settings.clipboard.history {
            list = list.push(ui.muted("Clipboard history is turned off."));
        } else if entries.is_empty() {
            list = list.push(ui.muted(if self.query.is_empty() {
                "Nothing copied yet. History is kept in memory only."
            } else {
                "Nothing matches."
            }));
        }
        for (i, entry) in entries.iter().enumerate() {
            let body: Element<'a, Message> = match &entry.content {
                Content::Text(t) => text(preview(t)).into(),
                Content::Image(bytes) => image(image::Handle::from_bytes(bytes.to_vec()))
                    .height(90)
                    .opacity(ui.alpha)
                    .into(),
            };
            let paste = ui
                .tile_button(
                    container(body).padding(10).width(Length::Fill).clip(true),
                    Some(Message::Do(Effect::Paste(entry.id))),
                    false,
                    self.ring.is(i),
                )
                .width(Length::Fill);
            let small = |path, on, effect| {
                ui.icon_button(ui.symbol(path, 16.0), Some(Message::Do(effect)), on, false)
                    .width(30)
                    .height(30)
            };
            let tools = column![
                small(
                    glyph::PIN,
                    entry.pinned,
                    Effect::PinClip(entry.id, !entry.pinned)
                ),
                small(glyph::TRASH, false, Effect::DeleteClip(entry.id)),
            ];
            list = list.push(
                ui.well(row![paste, tools].spacing(2).padding(4), 10.0)
                    .width(Length::Fill),
            );
        }
        let content = column![header, search, ui.scroll(list).height(Length::Fill)]
            .spacing(10)
            .padding(16);
        ui.panel(content, 16.0)
            .width(360)
            .height((room.height - 16.0).min(480.0))
            .into()
    }

    fn place(&self, _: &Data, _: Room) -> Place {
        Place::bottom(Alignment::End, 8.0)
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        let entries = data.clips.view(&self.query);
        let at = self.ring.at.filter(|i| *i < entries.len());
        if press.is(Named::Enter) {
            return entries
                .get(at.unwrap_or(0))
                .map(|e| Effect::Paste(e.id))
                .into_iter()
                .collect();
        }
        if press.is(Named::Delete) {
            return at
                .map(|i| Effect::DeleteClip(entries[i].id))
                .into_iter()
                .collect();
        }
        if press.modifiers.control()
            && matches!(&press.key, iced::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("p"))
        {
            return at
                .map(|i| Effect::PinClip(entries[i].id, !entries[i].pinned))
                .into_iter()
                .collect();
        }
        if press.is(Named::ArrowDown) || press.is(Named::ArrowUp) || press.is(Named::Tab) {
            self.ring.key(&press.key, press.modifiers, entries.len(), 1);
        }
        Vec::new()
    }

    fn input(&mut self, input: Input, _: &Data) -> Vec<Effect> {
        if let Input::Text(t) = input {
            self.query = t;
            self.ring = Ring::first();
        }
        Vec::new()
    }

    fn field(&self) -> Option<&'static str> {
        Some(FIELD)
    }
}
