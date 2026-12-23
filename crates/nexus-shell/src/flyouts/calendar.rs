//! The clock's panel: time, a month, and the notification centre.

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
};
use chrono::{Datelike, Duration, NaiveDate};
use iced::{
    Alignment, Element, Length,
    keyboard::{Key, key::Named},
    widget::{Space, column, container, image, row, text},
};
use nexus_notifications::Note;
use nexus_ui::{Kind, Ui, glyph, nav::Ring};

pub struct Calendar {
    /// The first day of the month shown.
    month: NaiveDate,
    ring: Ring,
}

/// Six weeks, Monday first, covering `month`.
pub fn grid(month: NaiveDate) -> Vec<NaiveDate> {
    let first = month.with_day(1).unwrap_or(month);
    let back = i64::from(first.weekday().num_days_from_monday());
    let start = first - Duration::days(back);
    (0..42).map(|i| start + Duration::days(i)).collect()
}

fn add_months(month: NaiveDate, by: i32) -> NaiveDate {
    let n = month.year() * 12 + month.month0() as i32 + by;
    NaiveDate::from_ymd_opt(n.div_euclid(12), n.rem_euclid(12) as u32 + 1, 1).unwrap_or(month)
}

impl Calendar {
    pub fn new(data: &Data) -> Self {
        Self {
            month: add_months(data.now.date_naive(), 0),
            ring: Ring::default(),
        }
    }
}

/// The picture that came with a notification.
pub fn note_picture<'a>(note: &Note, ui: Ui, size: f32) -> Option<Element<'a, Message>> {
    let handle = if let Some(i) = &note.image {
        image::Handle::from_rgba(i.width, i.height, i.rgba.as_ref().clone())
    } else {
        let path = note.image_path.as_deref().filter(|p| {
            std::path::Path::new(p).is_absolute() && std::path::Path::new(p).is_file()
        })?;
        image::Handle::from_path(path)
    };
    Some(
        image(handle)
            .width(size)
            .height(size)
            .opacity(ui.alpha)
            .into(),
    )
}

/// One notification with its buttons.
pub fn note_card<'a>(note: &'a Note, ui: Ui, focused: bool) -> Element<'a, Message> {
    let words = column![
        text(note.summary.as_str())
            .font(nexus_ui::bold())
            .color(ui.ink()),
        ui.muted(note.body.as_str()),
    ]
    .width(Length::Fill);
    let close = ui
        .icon_button(
            ui.symbol(glyph::CLOSE, 16.0),
            Some(Message::Do(Effect::Dismiss(note.id))),
            false,
            focused,
        )
        .width(28)
        .height(28);
    let mut top = row![].spacing(10);
    if let Some(picture) = note_picture(note, ui, 40.0) {
        top = top.push(picture);
    }
    let click = note
        .default_action()
        .map(|key| Message::Do(Effect::Invoke(note.id, key.to_owned())));
    let words: Element<'a, Message> = ui
        .tile_button(words, click.clone(), false, false)
        .width(Length::Fill)
        .into();
    let mut card = column![top.push(words).push(close)].spacing(6);
    let buttons: Vec<Element<'a, Message>> = note
        .actions
        .iter()
        .filter(|(k, _)| k != "default")
        .map(|(key, label)| {
            ui.button(
                label.as_str(),
                Kind::Plain,
                Some(Message::Do(Effect::Invoke(note.id, key.clone()))),
                false,
            )
            .height(28)
            .into()
        })
        .collect();
    if !buttons.is_empty() {
        card = card.push(row(buttons).spacing(6));
    }
    ui.well(
        card.padding(iced::Padding {
            top: 10.0,
            right: 6.0,
            bottom: 10.0,
            left: 12.0,
        }),
        10.0,
    )
    .width(Length::Fill)
    .into()
}

impl Panel for Calendar {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message> {
        let clock = column![
            text(data.time()).size(44).color(ui.ink()),
            ui.muted(data.now.format("%A %-d %B").to_string()),
        ]
        .spacing(4);

        let arrow = |path, by| {
            ui.icon_button(
                ui.symbol(path, 18.0),
                Some(Message::Input(Input::Tab(by))),
                false,
                false,
            )
            .width(28)
            .height(28)
        };
        let mut month = column![
            row![
                ui.heading(self.month.format("%B %Y").to_string()),
                Space::new().width(Length::Fill),
                arrow(glyph::CHEVRON_LEFT, -1),
                arrow(glyph::CHEVRON_RIGHT, 1),
            ]
            .align_y(Alignment::Center)
        ]
        .spacing(2);
        let cell = |content: String, colour, fill: Option<iced::Color>| {
            container(text(content).size(13).color(colour))
                .center_x(Length::Fill)
                .center_y(26)
                .style(move |_| container::Style {
                    background: fill.map(Into::into),
                    border: iced::border::rounded(6),
                    ..container::Style::default()
                })
        };
        month = month.push(row(["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
            .map(|d| cell(d.into(), ui.mute(), None).into())));
        let today = data.now.date_naive();
        for week in grid(self.month).chunks(7) {
            month = month.push(row(week.iter().map(|d| {
                let (colour, fill) = if *d == today {
                    (ui.on_accent(), Some(ui.accent()))
                } else if d.month() == self.month.month() {
                    (ui.ink(), None)
                } else {
                    (ui.mute(), None)
                };
                cell(d.day().to_string(), colour, fill).into()
            })));
        }

        let dnd = data.settings.notifications.do_not_disturb;
        let header = row![
            ui.heading("Notifications"),
            Space::new().width(Length::Fill),
            if dnd {
                glyph::bell_off(18.0, ui.ink())
            } else {
                glyph::line(glyph::BELL, 18.0, ui.mute())
            },
            ui.muted("Do not disturb").size(13),
            ui.toggle(dnd, Some(Message::Do(Effect::Dnd(!dnd))), false),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let mut list = column![].spacing(8);
        if data.notes.is_empty() {
            list = list.push(ui.muted("No notifications."));
        }
        let mut n = 0;
        for (app, notes) in data.notes.groups() {
            list = list.push(ui.muted(app.to_owned()).size(13));
            for note in notes {
                list = list.push(note_card(note, ui, self.ring.is(n)));
                n += 1;
            }
        }
        let clear = (!data.notes.is_empty()).then_some(Message::Do(Effect::ClearNotes));
        let content = column![
            clock,
            month,
            ui.rule(),
            header,
            ui.scroll(list).height(Length::Fill),
            ui.button("Clear all", Kind::Plain, clear, false),
        ]
        .spacing(12)
        .padding(18);
        ui.panel(content, 16.0)
            .width(340)
            .height((room.height - 16.0).min(720.0))
            .into()
    }

    fn place(&self, _: &Data, _: Room) -> Place {
        Place::top_right()
    }

    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect> {
        let ids: Vec<u32> = data
            .notes
            .groups()
            .iter()
            .flat_map(|(_, notes)| notes.iter().map(|n| n.id))
            .collect();
        if press.is(Named::PageUp) {
            self.month = add_months(self.month, -1);
        } else if press.is(Named::PageDown) {
            self.month = add_months(self.month, 1);
        } else if press.is(Named::Delete) || press.key == Key::Named(Named::Enter) {
            if let Some(id) = self.ring.at.and_then(|i| ids.get(i)) {
                if press.is(Named::Delete) {
                    return vec![Effect::Dismiss(*id)];
                }
                if let Some(key) = data.notes.get(*id).and_then(Note::default_action) {
                    return vec![Effect::Invoke(*id, key.to_owned())];
                }
            }
        } else {
            self.ring.key(&press.key, press.modifiers, ids.len(), 1);
        }
        Vec::new()
    }

    fn input(&mut self, input: Input, _: &Data) -> Vec<Effect> {
        if let Input::Tab(by) = input {
            self.month = add_months(self.month, by);
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_starts_on_its_week() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let g = grid(d(2026, 12, 1));
        assert_eq!(g[0], d(2026, 11, 30));
        assert_eq!(g[1], d(2026, 12, 1));
        assert_eq!(add_months(d(2026, 12, 1), 1), d(2027, 1, 1));
        assert_eq!(add_months(d(2026, 1, 1), -1), d(2025, 12, 1));
    }
}
