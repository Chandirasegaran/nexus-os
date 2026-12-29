//! The clock's panel: time, a month, and the notification centre.

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
};
use chrono::{Datelike, Duration, NaiveDate, Weekday};
use iced::{
    Alignment, Element, Length,
    keyboard::{Key, key::Named},
    widget::{Space, column, container, image, mouse_area, row, text},
};
use nexus_notifications::Note;
use nexus_ui::{Kind, Ui, glyph, nav::Ring};

pub struct Calendar {
    /// The first day of the month shown.
    month: NaiveDate,
    /// The day whose events are listed.
    day: NaiveDate,
    week_start: Weekday,
    /// The events of the weeks shown.
    events: Vec<Event>,
    ring: Ring,
}

struct Event {
    first: NaiveDate,
    last: NaiveDate,
    /// Empty for all day.
    time: String,
    title: String,
    colour: u32,
}

/// Events listed under the month before "and more".
const LISTED: usize = 3;

/// The events on the weeks of `month`, as the calendar files have them.
fn read(month: NaiveDate, week_start: Weekday, h24: bool) -> Vec<Event> {
    let Some(root) = nexus_agenda::store::root() else {
        return Vec::new();
    };
    let days = grid(month, week_start);
    let local = nexus_agenda::local_tz();
    nexus_agenda::store::Agenda::load(&root)
        .between(days[0], days[41], local)
        .into_iter()
        .map(|i| {
            let time = match i.at.event.start.all_day() {
                true => String::new(),
                false => i
                    .at
                    .start
                    .with_timezone(&local)
                    .format(if h24 { "%H:%M" } else { "%-I:%M %p" })
                    .to_string(),
            };
            let colours = nexus_agenda::store::COLOURS;
            Event {
                first: i.at.first_day,
                last: i.at.last_day,
                time,
                title: i.at.event.title,
                colour: colours
                    .iter()
                    .find(|c| c.0 == i.colour)
                    .map_or(colours[0].1, |c| c.1),
            }
        })
        .collect()
}

fn rgb(c: u32) -> iced::Color {
    iced::Color::from_rgb8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// Six weeks, from `start` of the week, covering `month`.
pub fn grid(month: NaiveDate, start: Weekday) -> Vec<NaiveDate> {
    let first = month.with_day(1).unwrap_or(month);
    let back = i64::from(
        (7 + first.weekday().num_days_from_monday() - start.num_days_from_monday()) % 7,
    );
    let start = first - Duration::days(back);
    (0..42).map(|i| start + Duration::days(i)).collect()
}

fn add_months(month: NaiveDate, by: i32) -> NaiveDate {
    let n = month.year() * 12 + month.month0() as i32 + by;
    NaiveDate::from_ymd_opt(n.div_euclid(12), n.rem_euclid(12) as u32 + 1, 1).unwrap_or(month)
}

impl Calendar {
    pub fn new(data: &Data) -> Self {
        let mut calendar = Self {
            month: add_months(data.now.date_naive(), 0),
            day: data.now.date_naive(),
            week_start: nexus_agenda::Prefs::of(&nexus_config::load().table).week_start,
            events: Vec::new(),
            ring: Ring::default(),
        };
        calendar.load(data);
        calendar
    }

    fn load(&mut self, data: &Data) {
        self.events = read(self.month, self.week_start, data.settings.clock.h24);
    }

    fn turn(&mut self, month: NaiveDate, data: &Data) {
        if month != self.month {
            self.month = month;
            self.load(data);
        }
    }

    /// Look at `day`, turning to its month.
    fn pick(&mut self, day: NaiveDate, data: &Data) {
        self.day = day;
        self.turn(add_months(day, 0), data);
    }

    fn on(&self, day: NaiveDate) -> impl Iterator<Item = &Event> {
        self.events
            .iter()
            .filter(move |e| e.first <= day && e.last >= day)
    }

    /// The chosen day's events; a click opens the Calendar.
    fn agenda<'a>(&'a self, data: &Data, ui: Ui) -> Option<Element<'a, Message>> {
        let all: Vec<&Event> = self.on(self.day).collect();
        if all.is_empty() && self.day == data.now.date_naive() {
            return None;
        }
        let mut list = column![ui.muted(self.day.format("%A %-d %B").to_string()).size(13)]
            .spacing(2);
        if all.is_empty() {
            list = list.push(ui.muted("Nothing on this day.").size(13));
        }
        for e in all.iter().take(LISTED) {
            let colour = rgb(e.colour);
            let words = if e.time.is_empty() {
                e.title.clone()
            } else {
                format!("{}  {}", e.time, e.title)
            };
            let line = row![
                container(Space::new().width(3).height(14)).style(move |_| container::Style {
                    background: Some(colour.into()),
                    ..container::Style::default()
                }),
                container(
                    text(words)
                        .size(13)
                        .color(ui.ink())
                        .wrapping(text::Wrapping::None)
                )
                .width(Length::Fill)
                .clip(true),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            let open = Message::Do(Effect::Exec(vec!["nexus-calendar".into()]));
            list = list.push(
                ui.tile_button(line, Some(open), false, false)
                    .width(Length::Fill),
            );
        }
        if all.len() > LISTED {
            list = list.push(ui.muted(format!("and {} more", all.len() - LISTED)).size(13));
        }
        Some(list.into())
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

const SUMMARY_LINES: f32 = 2.0;
const BODY_LINES: f32 = 4.0;
const BUTTON: f32 = 28.0;
const PICTURE: f32 = 40.0;
const ABOVE_BUTTONS: f32 = 10.0;
/// What the card takes beside the words: its own edges, the gap and the cross.
const BESIDE: f32 = 12.0 + 6.0 + 10.0 + 28.0;

fn line_height() -> f32 {
    crate::notice::height("A", nexus_ui::ui_font(), f32::INFINITY)
}

fn short<'a>(words: text::Text<'a>, lines: Option<f32>) -> Element<'a, Message> {
    match lines {
        Some(n) => container(words)
            .max_height((n * line_height()).ceil())
            .clip(true)
            .into(),
        None => words.into(),
    }
}

/// How tall the popped up card is at this width, measured in the fonts it is
/// drawn in: its window has to be exactly as tall.
pub fn toast_height(note: &Note, ui: Ui, width: f32) -> f32 {
    let picture = if note_picture(note, ui, PICTURE).is_some() {
        PICTURE
    } else {
        0.0
    };
    let room = width - BESIDE - if picture > 0.0 { picture + 10.0 } else { 0.0 };
    let block = |words: &str, font, lines: f32| {
        if words.is_empty() {
            return 0.0;
        }
        crate::notice::height(words, font, room).min((lines * line_height()).ceil())
    };
    let words = block(&note.summary, nexus_ui::bold(), SUMMARY_LINES).max(line_height())
        + block(&note.body, nexus_ui::ui_font(), BODY_LINES);
    let buttons = if note.actions.iter().any(|a| a.0 != "default") {
        ABOVE_BUTTONS + BUTTON
    } else {
        0.0
    };
    (20.0 + words.max(picture).max(28.0) + buttons).ceil()
}

/// The card of one notification. `toast`: the one that pops up, which shows
/// no more than the first lines; the list in the calendar shows everything.
pub fn note_card<'a>(note: &'a Note, ui: Ui, focused: bool, toast: bool) -> Element<'a, Message> {
    let mut words = column![short(
        text(note.summary.as_str())
            .font(nexus_ui::bold())
            .color(ui.ink()),
        toast.then_some(SUMMARY_LINES),
    )]
    .width(Length::Fill);
    if !note.body.is_empty() {
        words = words.push(short(
            ui.muted(note.body.as_str()),
            toast.then_some(BODY_LINES),
        ));
    }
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
    // A question that has to be answered has no way out but its buttons.
    let close = (note.id != crate::memory::PAUSED_NOTE).then_some(close);
    if let Some(picture) = note_picture(note, ui, PICTURE) {
        top = top.push(picture);
    }
    let click = note
        .default_action()
        .map(|key| Message::Do(Effect::Invoke(note.id, key.to_owned())));
    let words: Element<'a, Message> = ui
        .tile_button(words, click.clone(), false, false)
        .width(Length::Fill)
        .into();
    let mut card = column![top.push(words).extend(close.map(Into::into))].spacing(ABOVE_BUTTONS);
    let buttons: Vec<Element<'a, Message>> = note
        .actions
        .iter()
        .filter(|(k, _)| k != "default")
        .enumerate()
        .map(|(n, (key, label))| {
            ui.button(
                label.as_str(),
                if n == 0 { Kind::Solid } else { Kind::Raised },
                Some(Message::Do(Effect::Invoke(note.id, key.clone()))),
                false,
            )
            .height(BUTTON)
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
        let days = grid(self.month, self.week_start);
        month = month.push(row(days.iter().take(7).map(|d| {
            let name = d.format("%a").to_string();
            cell(name.chars().take(2).collect(), ui.mute(), None).into()
        })));
        let today = data.now.date_naive();
        for week in days.chunks(7) {
            month = month.push(row(week.iter().map(|d| {
                let (colour, fill) = if *d == today {
                    (ui.on_accent(), Some(ui.accent()))
                } else if d.month() == self.month.month() {
                    (ui.ink(), None)
                } else {
                    (ui.mute(), None)
                };
                // A dot marks a day with something on.
                let dot = self.on(*d).next().map(|e| {
                    if *d == today {
                        ui.on_accent()
                    } else {
                        rgb(e.colour)
                    }
                });
                let edge = (*d == self.day && self.day != today).then(|| ui.accent());
                let number = column![
                    text(d.day().to_string()).size(13).color(colour),
                    container(Space::new().width(4).height(4)).style(move |_| container::Style {
                        background: dot.map(Into::into),
                        border: iced::border::rounded(2),
                        ..container::Style::default()
                    }),
                ]
                .align_x(Alignment::Center);
                let day = container(number)
                    .center_x(Length::Fill)
                    .center_y(26)
                    .style(move |_| container::Style {
                        background: fill.map(Into::into),
                        border: iced::Border {
                            color: edge.unwrap_or(iced::Color::TRANSPARENT),
                            width: 1.0,
                            radius: 6.0.into(),
                        },
                        ..container::Style::default()
                    });
                mouse_area(day)
                    .on_press(Message::Input(Input::Day(*d)))
                    .into()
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
                list = list.push(note_card(note, ui, self.ring.is(n), false));
                n += 1;
            }
        }
        let clear = (!data.notes.is_empty()).then_some(Message::Do(Effect::ClearNotes));
        let mut top = column![clock, month].spacing(12);
        if let Some(agenda) = self.agenda(data, ui) {
            top = top.push(agenda);
        }
        let content = column![
            top,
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
            self.turn(add_months(self.month, -1), data);
        } else if press.is(Named::PageDown) {
            self.turn(add_months(self.month, 1), data);
        } else if press.is(Named::ArrowLeft) {
            self.pick(self.day - Duration::days(1), data);
        } else if press.is(Named::ArrowRight) {
            self.pick(self.day + Duration::days(1), data);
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

    fn input(&mut self, input: Input, data: &Data) -> Vec<Effect> {
        match input {
            Input::Tab(by) => self.turn(add_months(self.month, by), data),
            Input::Day(day) => self.pick(day, data),
            _ => {}
        }
        Vec::new()
    }

    fn refresh(&mut self, data: &Data) {
        self.load(data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_starts_on_its_week() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let g = grid(d(2026, 12, 1), Weekday::Mon);
        assert_eq!(g[0], d(2026, 11, 30));
        assert_eq!(g[1], d(2026, 12, 1));
        assert_eq!(grid(d(2026, 12, 1), Weekday::Sun)[0], d(2026, 11, 29));
        assert_eq!(add_months(d(2026, 12, 1), 1), d(2027, 1, 1));
        assert_eq!(add_months(d(2026, 1, 1), -1), d(2025, 12, 1));
    }
}
