//! The four tabs and the alarm's sheet.

use crate::{Clock, Edit, Msg, Tab, hour_id, search_id};
use chrono::{Datelike, Offset};
use chrono_tz::Tz;
use iced::{
    Alignment, Element, Length, Padding,
    widget::{Id, Space, column, container, row, text},
};
use nexus_app::{Cx, Kind, Ui, search};
use nexus_ui::glyph;

const DAYS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
const WIDTH: f32 = 520.0;

pub fn custom_id() -> Id {
    Id::new("custom")
}

fn days_name(mask: u8) -> String {
    match mask {
        0 => "Once".into(),
        127 => "Every day".into(),
        0b001_1111 => "Weekdays".into(),
        0b110_0000 => "Weekends".into(),
        m => (0..7)
            .filter(|d| m & (1 << d) != 0)
            .map(|d| DAYS[d])
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// `1:02:03`, or `02:03` under an hour.
fn span(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match h {
        0 => format!("{m:02}:{s:02}"),
        h => format!("{h}:{m:02}:{s:02}"),
    }
}

fn tenths(ms: u64) -> String {
    format!("{}.{}", span(ms / 1000), ms / 100 % 10)
}

/// Digits that keep their width, so that running numbers do not jiggle.
fn digits<'a>(words: String, size: f32) -> iced::widget::Text<'a> {
    text(words).size(size).font(iced::Font::MONOSPACE)
}

fn card<'a>(ui: Ui, picked: bool, content: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    let fill = ui.panel_fill();
    let edge = if picked { ui.accent() } else { iced::Color::TRANSPARENT };
    container(content)
        .width(Length::Fill)
        .padding([10, 14])
        .style(move |_| container::Style {
            background: Some(fill.into()),
            border: iced::border::rounded(10).width(2).color(edge),
            ..container::Style::default()
        })
        .into()
}

fn cross<'a>(ui: Ui, msg: Msg) -> Element<'a, Msg> {
    ui.icon_button(ui.symbol(glyph::CLOSE, 16.0), Some(msg), false, false)
        .width(30)
        .height(30)
        .into()
}

impl Clock {
    fn time<Z: chrono::TimeZone>(&self, t: &chrono::DateTime<Z>) -> String
    where
        Z::Offset: std::fmt::Display,
    {
        t.format(if self.h24 { "%H:%M" } else { "%-I:%M %p" })
            .to_string()
    }

    pub fn page<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let body = match self.tab {
            Tab::World => self.world(ui),
            Tab::Alarms => self.alarms(ui),
            Tab::Timers => self.timers(ui),
            Tab::Stopwatch => self.watch(ui),
        };
        container(container(body).max_width(WIDTH).height(Length::Fill))
            .center_x(Length::Fill)
            .height(Length::Fill)
            .padding(12)
            .into()
    }

    fn list<'a>(ui: Ui, rows: iced::widget::Column<'a, Msg>) -> Element<'a, Msg> {
        ui.scroll(rows.spacing(8).padding(Padding::ZERO.right(12.0)))
            .height(Length::Fill)
            .into()
    }

    fn world<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let here = self.now.with_timezone(&self.local);
        let top = column![
            text(self.time(&here)).size(48).color(ui.ink()),
            ui.muted(here.format("%A %-d %B %Y").to_string()),
        ]
        .align_x(Alignment::Center)
        .width(Length::Fill);
        let field = search(ui, search_id(), "Add a city", &self.query, Msg::Query)
            .on_submit(Msg::AddFirst);
        let mut rows = column![];
        if !self.query.trim().is_empty() {
            for p in &self.found {
                let words = row![
                    ui.text(p.name.as_str()),
                    Space::new().width(Length::Fill),
                    ui.muted(p.zone.as_str()).size(13)
                ]
                .align_y(Alignment::Center);
                rows = rows.push(ui.row_button(words, Some(Msg::AddPlace(p.clone())), false, false));
            }
            if self.found.is_empty() {
                rows = rows.push(ui.muted("No city of that name."));
            }
        } else {
            let offset = here.offset().fix().local_minus_utc();
            for (i, p) in self.data.places.iter().enumerate() {
                let Ok(zone) = p.zone.parse::<Tz>() else {
                    continue;
                };
                let there = self.now.with_timezone(&zone);
                let minutes = (there.offset().fix().local_minus_utc() - offset) / 60;
                let day = match there.date_naive().num_days_from_ce()
                    - here.date_naive().num_days_from_ce()
                {
                    0 => "Today",
                    1 => "Tomorrow",
                    _ => "Yesterday",
                };
                let apart = match minutes {
                    0 => "same time".to_owned(),
                    m => {
                        let ahead = if m > 0 { "ahead" } else { "behind" };
                        match (m.abs() / 60, m.abs() % 60) {
                            (h, 0) => format!("{h} h {ahead}"),
                            (h, m) => format!("{h} h {m} min {ahead}"),
                        }
                    }
                };
                let light = if (6..18).contains(&chrono::Timelike::hour(&there)) {
                    "Day"
                } else {
                    "Night"
                };
                let words = row![
                    column![
                        ui.heading(p.name.as_str()),
                        ui.muted(format!("{day}, {apart} · {light}")).size(13)
                    ]
                    .width(Length::Fill),
                    text(self.time(&there)).size(28).color(ui.ink()),
                    cross(ui, Msg::RemovePlace(i)),
                ]
                .spacing(10)
                .align_y(Alignment::Center);
                rows = rows.push(card(ui, self.pick == Some(i), words));
            }
        }
        column![top, field, Self::list(ui, rows)].spacing(10).into()
    }

    /// Said only where an alarm cannot wake the computer.
    fn no_wake<'a>(&self, ui: Ui) -> Option<Element<'a, Msg>> {
        (!self.wakes).then(|| {
            ui.muted("This computer cannot wake itself. Nothing rings while it sleeps or is off.")
                .size(13)
                .into()
        })
    }

    fn alarms<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let mut rows = column![];
        for (i, a) in self.data.alarms.iter().enumerate() {
            let on = self.active(a);
            let at = chrono::NaiveTime::from_hms_opt(a.hour.into(), a.minute.into(), 0)
                .unwrap_or_default();
            let time = at
                .format(if self.h24 { "%H:%M" } else { "%-I:%M %p" })
                .to_string();
            let mut under = days_name(a.days);
            if !a.label.is_empty() {
                under = format!("{} · {under}", a.label);
            }
            if let Some(next) = a.next_after(self.now, self.local) {
                let minutes = (next - self.now).num_minutes() + 1;
                under = if minutes < 60 {
                    format!("{under} · in {minutes} min")
                } else if minutes < 24 * 60 {
                    format!("{under} · in {} h {} min", minutes / 60, minutes % 60)
                } else {
                    under
                };
            }
            let colour = if on { ui.ink() } else { ui.mute() };
            let words = column![
                text(time).size(30).color(colour),
                ui.muted(under).size(13)
            ]
            .width(Length::Fill);
            let line = row![
                ui.tile_button(words, Some(Msg::EditAlarm(i)), false, false)
                    .width(Length::Fill),
                ui.toggle(on, Some(Msg::AlarmOn(i)), false),
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            rows = rows.push(card(ui, self.pick == Some(i), line));
        }
        if self.data.alarms.is_empty() {
            rows = rows.push(ui.muted(
                "No alarms. They ring with this window closed, not with the computer off.",
            ));
        }
        column![Self::list(ui, rows)]
            .push(self.no_wake(ui))
            .push(row![
                Space::new().width(Length::Fill),
                ui.button("New alarm", Kind::Solid, Some(Msg::NewAlarm), false),
            ])
            .spacing(10)
            .into()
    }

    fn timers<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let now = self.now_ms();
        let presets = row([1u64, 5, 10, 25].map(|m| {
            ui.button(
                format!("{m} min"),
                Kind::Raised,
                Some(Msg::Preset(m * 60)),
                false,
            )
            .into()
        }))
        .spacing(6);
        let custom = row![
            ui.text_field("Minutes or 1:30", &self.custom)
                .id(custom_id())
                .on_input(Msg::Custom)
                .on_submit(Msg::AddCustom),
            ui.button("Start", Kind::Solid, Some(Msg::AddCustom), false),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let mut rows = column![];
        for (i, t) in self.data.timers.iter().enumerate() {
            let done = t.done(now);
            let running = t.running(now);
            // A second is shown until it has wholly passed.
            let left = span(t.left_ms(now).div_ceil(1000));
            let state = if done {
                "Time is up"
            } else if running {
                "Running"
            } else if t.left.is_some() {
                "Paused"
            } else {
                "Ready"
            };
            let mut line = row![
                column![
                    digits(left, 30.0).color(ui.ink()),
                    ui.muted(format!("{state} · {}", span(t.seconds))).size(13)
                ]
                .width(Length::Fill)
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if !done {
                let name = if running { "Pause" } else { "Start" };
                line = line.push(ui.button(name, Kind::Raised, Some(Msg::TimerToggle(i)), false));
            }
            line = line
                .push(ui.button("Reset", Kind::Plain, Some(Msg::TimerReset(i)), false))
                .push(cross(ui, Msg::TimerRemove(i)));
            rows = rows.push(card(ui, self.pick == Some(i), line));
        }
        if self.data.timers.is_empty() {
            rows = rows.push(ui.muted("Timers ring also when this window is closed."));
        }
        column![presets, custom, Self::list(ui, rows)]
            .push(self.no_wake(ui))
            .spacing(10)
            .into()
    }

    fn watch<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let watch = &self.data.watch;
        let total = watch.total(self.now_ms());
        let running = watch.started.is_some();
        let time = container(digits(tenths(total), 56.0).color(ui.ink()))
            .center_x(Length::Fill)
            .padding([8, 0]);
        let mut buttons = row![
            ui.button(
                if running { "Stop" } else { "Start" },
                Kind::Solid,
                Some(Msg::WatchToggle),
                false
            )
        ]
        .spacing(8);
        if running {
            buttons = buttons.push(ui.button("Lap", Kind::Raised, Some(Msg::Lap), false));
        } else if total > 0 {
            buttons = buttons.push(ui.button("Reset", Kind::Raised, Some(Msg::WatchReset), false));
        }
        let mut rows = column![];
        for (i, at) in watch.laps.iter().enumerate().rev() {
            let before = i.checked_sub(1).map_or(0, |p| watch.laps[p]);
            let line = row![
                ui.muted(format!("Lap {}", i + 1)).width(70),
                digits(tenths(at.saturating_sub(before)), 16.0).color(ui.ink()),
                Space::new().width(Length::Fill),
                digits(tenths(*at), 16.0).color(ui.mute()),
            ]
            .align_y(Alignment::Center);
            rows = rows.push(card(ui, false, line));
        }
        column![
            time,
            container(buttons).center_x(Length::Fill),
            Self::list(ui, rows)
        ]
        .spacing(10)
        .into()
    }

    pub fn sheet<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<Element<'a, Msg>> {
        let ui = cx.ui;
        let e: &Edit = self.edit.as_ref()?;
        let chip = |label: String, on: bool, msg: Msg| {
            let kind = if on { Kind::Solid } else { Kind::Raised };
            ui.button(label, kind, Some(msg), false).height(30)
        };
        let field = |hint: &str, value: &str| ui.text_field(hint, value).on_submit(Msg::SaveAlarm);
        let time = row![
            field("07", &e.hour).id(hour_id()).on_input(Msg::Hour).width(64),
            ui.heading(":"),
            field("00", &e.minute).on_input(Msg::Minute).width(64),
            ui.muted("24 hour").size(13),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let days = row((0..7u8).map(|d| {
            chip(
                DAYS[usize::from(d)].into(),
                e.days & (1 << d) != 0,
                Msg::Day(d),
            )
            .into()
        }))
        .spacing(4)
        .wrap();
        let snooze = row([0u32, 5, 10, 15].map(|m| {
            let name = match m {
                0 => "Off".into(),
                m => format!("{m} min"),
            };
            chip(name, e.snooze == m, Msg::Snooze(m)).into()
        }))
        .spacing(4);
        let label = |s: &'a str| container(ui.muted(s).size(13)).width(60);
        let line = |name: &'a str, content: Element<'a, Msg>| {
            row![label(name), content].spacing(8).align_y(Alignment::Center)
        };
        let mut form = column![
            ui.heading(if e.at.is_some() { "Alarm" } else { "New alarm" }),
            line("Time", time.into()),
            line("Days", days.into()),
            line(
                "Label",
                field("Wake up", &e.label).on_input(Msg::Label).into()
            ),
            line("Snooze", snooze.into()),
        ]
        .spacing(12);
        // One sound is no choice.
        if self.sounds.len() > 1 {
            let name = self
                .sounds
                .iter()
                .find(|v| v.id == e.sound)
                .unwrap_or(&self.sounds[0])
                .name
                .clone();
            form = form.push(line("Sound", chip(name, false, Msg::PickSound).into()));
        }
        if e.error {
            form = form.push(ui.text("Hours go to 23, minutes to 59.").size(13));
        }
        let mut buttons = row![].spacing(8);
        if e.at.is_some() {
            buttons = buttons.push(ui.button("Delete", Kind::Raised, Some(Msg::DeleteAlarm), false));
        }
        buttons = buttons
            .push(Space::new().width(Length::Fill))
            .push(ui.button("Cancel", Kind::Plain, Some(Msg::Close), false))
            .push(ui.button("Save", Kind::Solid, Some(Msg::SaveAlarm), false));
        form = form.push(buttons);
        Some(
            ui.panel(form.padding(18), 16.0)
                .width((cx.size.width - 32.0).min(440.0))
                .into(),
        )
    }
}
