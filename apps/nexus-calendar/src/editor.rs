//! The sheet an event is written in, and the one for a new calendar.

use crate::{Calendar, Msg};
use chrono::{Datelike, Duration, NaiveDate};
use iced::{
    Alignment, Element, Length,
    widget::{Id, Space, column, container, row, text, text_editor},
};
use nexus_agenda::{
    event::When,
    quick,
    rrule::{Freq, Rule, Until},
    store::{COLOURS, Draft},
};
use nexus_app::{Cx, Kind, Ui};
use serde_json::{Value, json};
use std::path::PathBuf;

/// What the event was when the sheet opened.
pub struct Orig {
    pub path: PathBuf,
    pub uid: String,
    pub key: When,
    pub draft: Draft,
    pub repeats: bool,
    pub calendar: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ends {
    Never,
    On,
    After,
}

#[derive(Debug, Clone)]
pub enum Field {
    Title(String),
    Place(String),
    AllDay(bool),
    StartDate(String),
    StartTime(String),
    EndDate(String),
    EndTime(String),
    Repeat(Option<Freq>),
    Every(String),
    Weekday(u8),
    Ends(Ends),
    Until(String),
    Count(String),
    Alarm(i64),
    Colour(Option<usize>),
    Calendar(usize),
}

pub struct Editor {
    pub orig: Option<Orig>,
    pub calendar: String,
    title: String,
    place: String,
    pub notes: text_editor::Content,
    all_day: bool,
    start: [String; 2],
    end: [String; 2],
    repeat: Option<Freq>,
    every: String,
    weekdays: u8,
    ends: Ends,
    until: String,
    count: String,
    /// The repeat controls were used: write the rule anew.
    ruled: bool,
    alarms: Vec<i64>,
    colour: Option<String>,
    pub error: String,
}

pub fn title_id() -> Id {
    Id::new("title")
}

const DATE: &str = "%-d %b %Y";
const TIME: &str = "%H:%M";
const DAYS: [chrono::Weekday; 7] = {
    use chrono::Weekday::*;
    [Mon, Tue, Wed, Thu, Fri, Sat, Sun]
};
const TIMED: [(i64, &str); 5] = [
    (0, "At start"),
    (-300, "5 min"),
    (-600, "10 min"),
    (-3600, "1 hour"),
    (-86_400, "1 day"),
];
/// Counted from the midnight the day begins.
const WHOLE: [(i64, &str); 3] = [
    (32_400, "That day 9:00"),
    (-21_600, "Day before 18:00"),
    (-54_000, "Day before 9:00"),
];

impl Editor {
    pub fn new(draft: Draft, orig: Option<Orig>, calendar: String) -> Self {
        let rule = draft.rule.as_deref().and_then(Rule::parse);
        let weekdays = rule
            .iter()
            .flat_map(|r| &r.by_day)
            .fold(0u8, |m, d| m | 1 << d.1.num_days_from_monday());
        let (ends, until, count) = match &rule {
            Some(Rule {
                count: Some(c), ..
            }) => (Ends::After, String::new(), c.to_string()),
            Some(Rule { until: Some(u), .. }) => {
                let d = match u {
                    Until::Date(d) => *d,
                    Until::Utc(t) | Until::Local(t) => t.date(),
                };
                (Ends::On, d.format(DATE).to_string(), "10".into())
            }
            _ => (Ends::Never, String::new(), "10".into()),
        };
        Self {
            title: draft.title,
            place: draft.place,
            notes: text_editor::Content::with_text(&draft.notes),
            all_day: draft.all_day,
            start: [
                draft.start.format(DATE).to_string(),
                if draft.all_day { "09:00".into() } else { draft.start.format(TIME).to_string() },
            ],
            end: [
                draft.end.format(DATE).to_string(),
                if draft.all_day { "10:00".into() } else { draft.end.format(TIME).to_string() },
            ],
            repeat: rule.as_ref().map(|r| r.freq),
            every: rule.as_ref().map_or(1, |r| r.interval).to_string(),
            weekdays,
            ends,
            until,
            count,
            ruled: orig.is_none() && draft.rule.is_some() && rule.is_none(),
            alarms: draft.alarms,
            colour: draft.colour,
            error: String::new(),
            orig,
            calendar,
        }
    }

    pub fn set(&mut self, field: Field) {
        let short = |s: String| s.chars().take(200).collect::<String>();
        self.error.clear();
        self.ruled |= matches!(
            field,
            Field::Repeat(_)
                | Field::Every(_)
                | Field::Weekday(_)
                | Field::Ends(_)
                | Field::Until(_)
                | Field::Count(_)
        );
        match field {
            Field::Title(s) => self.title = short(s),
            Field::Place(s) => self.place = short(s),
            Field::AllDay(on) => {
                self.all_day = on;
                // The other kind of reminder makes no sense any more.
                self.alarms.clear();
            }
            Field::StartDate(s) => {
                // The end moves along.
                let was = date(&self.start[0]);
                self.start[0] = short(s);
                if let (Some(a), Some(b), Some(end)) = (was, date(&self.start[0]), date(&self.end[0]))
                {
                    let moved = end.checked_add_signed(b - a);
                    if let Some(moved) = moved.filter(|_| (b - a).num_days().abs() < 40_000) {
                        self.end[0] = moved.format(DATE).to_string();
                    }
                }
            }
            Field::StartTime(s) => {
                let was = quick::clock_time(&self.start[1]);
                self.start[1] = short(s);
                if let (Some(a), Some(b), Some(end)) = (
                    was,
                    quick::clock_time(&self.start[1]),
                    quick::clock_time(&self.end[1]),
                ) {
                    self.end[1] = end.overflowing_add_signed(b - a).0.format(TIME).to_string();
                }
            }
            Field::EndDate(s) => self.end[0] = short(s),
            Field::EndTime(s) => self.end[1] = short(s),
            Field::Repeat(f) => self.repeat = f,
            Field::Every(s) => self.every = s.chars().filter(char::is_ascii_digit).take(3).collect(),
            Field::Weekday(d) => self.weekdays ^= 1 << d,
            Field::Ends(e) => {
                self.ends = e;
                if e == Ends::On
                    && self.until.is_empty()
                    && let Some(d) = date(&self.start[0])
                {
                    self.until = (d + Duration::days(90)).format(DATE).to_string();
                }
            }
            Field::Until(s) => self.until = short(s),
            Field::Count(s) => self.count = s.chars().filter(char::is_ascii_digit).take(4).collect(),
            Field::Alarm(a) => match self.alarms.iter().position(|x| *x == a) {
                Some(i) => {
                    self.alarms.remove(i);
                }
                None => self.alarms.push(a),
            },
            Field::Colour(c) => self.colour = c.map(|i| COLOURS[i].0.into()),
            Field::Calendar(_) => {}
        }
    }

    fn rule(&self, start: NaiveDate, today: NaiveDate) -> Result<Option<String>, &'static str> {
        let old = self.orig.as_ref().and_then(|o| o.draft.rule.clone());
        if !self.ruled {
            return Ok(match &self.orig {
                Some(_) => old,
                None => self.new_rule(start, today)?,
            });
        }
        self.new_rule(start, today)
    }

    fn new_rule(&self, start: NaiveDate, today: NaiveDate) -> Result<Option<String>, &'static str> {
        let Some(freq) = self.repeat else {
            return Ok(None);
        };
        let mut rule = Rule::new(freq);
        rule.interval = self.every.parse().ok().filter(|n| *n > 0).unwrap_or(1);
        if freq == Freq::Weekly {
            rule.by_day = (0..7)
                .filter(|d| self.weekdays & (1 << d) != 0)
                .map(|d| (0, DAYS[d]))
                .collect();
        }
        match self.ends {
            Ends::Never => {}
            Ends::On => {
                let until = quick::field_date(&self.until, today)
                    .filter(|u| *u >= start)
                    .ok_or("The last day is before the first, or not a date")?;
                // The end of that day, whatever the time of the event.
                rule.until = Some(if self.all_day {
                    Until::Date(until)
                } else {
                    let end = until.and_hms_opt(23, 59, 59).unwrap_or_default();
                    let at = nexus_agenda::event::instant(nexus_agenda::local_tz(), end);
                    Until::Utc(at.naive_utc())
                });
            }
            Ends::After => {
                rule.count = Some(
                    self.count
                        .parse()
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or("How many times?")?,
                );
            }
        }
        Ok(Some(rule.to_string()))
    }

    /// The fields as an event, or `None` with `error` saying why not.
    pub fn draft(&mut self, today: NaiveDate) -> Option<Draft> {
        match self.read(today) {
            Ok(d) => Some(d),
            Err(e) => {
                self.error = e.into();
                None
            }
        }
    }

    fn read(&self, today: NaiveDate) -> Result<Draft, &'static str> {
        let day = |s: &str| quick::field_date(s, today).ok_or("That is not a date");
        let (first, last) = (day(&self.start[0])?, day(&self.end[0])?);
        let time = |d: NaiveDate, s: &str| {
            let t = if self.all_day {
                Default::default()
            } else {
                quick::clock_time(s).ok_or("That is not a time, such as 14:00")?
            };
            Ok::<_, &str>(d.and_time(t))
        };
        let (start, end) = (time(first, &self.start[1])?, time(last, &self.end[1])?);
        if end < start {
            return Err("It ends before it begins");
        }
        if !(1600..=2999).contains(&start.year()) || (end - start).num_days() > 3000 {
            return Err("Those dates are too far apart");
        }
        let title = self.title.trim();
        Ok(Draft {
            title: if title.is_empty() { "New event".into() } else { title.into() },
            place: self.place.trim().into(),
            notes: self.notes.text().trim_end_matches('\n').into(),
            colour: self.colour.clone(),
            all_day: self.all_day,
            start,
            end,
            rule: self.rule(first, today)?,
            alarms: self.alarms.clone(),
        })
    }

    pub fn debug(&self) -> Value {
        json!({
            "title": self.title,
            "place": self.place,
            "all_day": self.all_day,
            "start": self.start.join(" "),
            "end": self.end.join(" "),
            "repeat": self.repeat.map(|f| format!("{f:?}")),
            "alarms": self.alarms,
            "calendar": self.calendar,
            "new": self.orig.is_none(),
            "error": self.error,
        })
    }
}

fn date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%d %b %Y").ok()
}

/// A small toggle button, filled when on.
fn chip<'a>(ui: Ui, label: &'a str, on: bool, msg: Msg) -> Element<'a, Msg> {
    let kind = if on { Kind::Solid } else { Kind::Raised };
    ui.button(label, kind, Some(msg), false).height(30).into()
}

impl Calendar {
    pub fn sheet<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<Element<'a, Msg>> {
        let ui = cx.ui;
        let width = (cx.size.width - 32.0).min(520.0);
        if let Some((name, colour)) = &self.new_calendar {
            let body = column![
                ui.heading("New calendar"),
                ui.text_field("Name", name)
                    .id(title_id())
                    .on_input(Msg::CalendarName)
                    .on_submit(Msg::CalendarDone),
                colour_dots(ui, Some(*colour), false, |c| Msg::CalendarColour(c.unwrap_or(0))),
                row![
                    Space::new().width(Length::Fill),
                    ui.button("Cancel", Kind::Plain, Some(Msg::Close), false),
                    ui.button("Create", Kind::Solid, Some(Msg::CalendarDone), false),
                ]
                .spacing(8),
            ]
            .spacing(14)
            .padding(20);
            return Some(ui.panel(body, 16.0).width(width.min(380.0)).into());
        }
        let e = self.editor.as_ref()?;
        let field = |hint: &str, value: &str, make: fn(String) -> Field| {
            ui.text_field(hint, value)
                .on_input(move |s| Msg::Field(make(s)))
                .on_submit(Msg::Save)
        };
        let label = |s: &'a str| container(ui.muted(s).size(13)).width(64);
        let line = |name: &'a str, content: Element<'a, Msg>| {
            row![label(name), content].spacing(8).align_y(Alignment::Center)
        };

        let when = |name: &'a str, value: &[String; 2], d: fn(String) -> Field, t: fn(String) -> Field| {
            let mut r = row![field("Date", &value[0], d).width(140)].spacing(8);
            if !e.all_day {
                r = r.push(field("Time", &value[1], t).width(90));
            }
            line(name, r.into())
        };
        let mut form = column![
            field("Title", &e.title, Field::Title).id(title_id()),
            line(
                "All day",
                ui.toggle(e.all_day, Some(Msg::Field(Field::AllDay(!e.all_day))), false)
                    .into()
            ),
            when("Starts", &e.start, Field::StartDate, Field::StartTime),
            when("Ends", &e.end, Field::EndDate, Field::EndTime),
            line("Place", field("Place", &e.place, Field::Place).into()),
        ]
        .spacing(10);

        let repeats = [
            ("Never", None),
            ("Daily", Some(Freq::Daily)),
            ("Weekly", Some(Freq::Weekly)),
            ("Monthly", Some(Freq::Monthly)),
            ("Yearly", Some(Freq::Yearly)),
        ];
        let choices = row(repeats.map(|(name, f)| {
            chip(ui, name, e.repeat == f, Msg::Field(Field::Repeat(f)))
        }))
        .spacing(4)
        .wrap();
        form = form.push(line("Repeats", choices.into()));
        let odd = e.repeat.is_none()
            && !e.ruled
            && e.orig.as_ref().is_some_and(|o| o.draft.rule.is_some());
        if odd {
            form = form.push(ui.muted("It repeats in a way set by another program.").size(13));
        }
        if let Some(freq) = e.repeat {
            let unit = match freq {
                Freq::Daily => "days",
                Freq::Weekly => "weeks",
                Freq::Monthly => "months",
                Freq::Yearly => "years",
            };
            form = form.push(line(
                "Every",
                row![
                    field("1", &e.every, Field::Every).width(60),
                    ui.muted(unit).size(13)
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into(),
            ));
            if freq == Freq::Weekly {
                let days = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
                let chips = row((0..7u8).map(|d| {
                    let on = e.weekdays & (1 << d) != 0;
                    chip(ui, days[usize::from(d)], on, Msg::Field(Field::Weekday(d)))
                }))
                .spacing(4)
                .wrap();
                form = form.push(line("On", chips.into()));
            }
            let mut ends = row![
                chip(ui, "Never", e.ends == Ends::Never, Msg::Field(Field::Ends(Ends::Never))),
                chip(ui, "On date", e.ends == Ends::On, Msg::Field(Field::Ends(Ends::On))),
                chip(ui, "After", e.ends == Ends::After, Msg::Field(Field::Ends(Ends::After))),
            ]
            .spacing(4)
            .align_y(Alignment::Center);
            match e.ends {
                Ends::Never => {}
                Ends::On => ends = ends.push(field("Date", &e.until, Field::Until).width(120)),
                Ends::After => {
                    ends = ends
                        .push(field("10", &e.count, Field::Count).width(56))
                        .push(ui.muted("times").size(13));
                }
            }
            form = form.push(line("Stops", ends.wrap().into()));
        }

        let offered: &[(i64, &str)] = if e.all_day { &WHOLE } else { &TIMED };
        let reminders = row(offered
            .iter()
            .map(|(s, name)| chip(ui, name, e.alarms.contains(s), Msg::Field(Field::Alarm(*s)))))
        .spacing(4)
        .wrap();
        form = form.push(line("Remind", reminders.into()));
        let colour = e
            .colour
            .as_deref()
            .and_then(|c| COLOURS.iter().position(|k| k.0 == c));
        form = form.push(line(
            "Colour",
            colour_dots(ui, colour, true, |c| Msg::Field(Field::Colour(c))),
        ));
        if self.agenda.calendars.len() > 1 {
            let chips = row(self.agenda.calendars.iter().enumerate().map(|(i, c)| {
                chip(
                    ui,
                    &c.name,
                    c.name == e.calendar,
                    Msg::Field(Field::Calendar(i)),
                )
            }))
            .spacing(4)
            .wrap();
            form = form.push(line("Calendar", chips.into()));
        }
        form = form.push(line(
            "Notes",
            text_editor(&e.notes)
                .on_action(Msg::Notes)
                .height(80)
                .size(14)
                .style(move |_, _| text_editor::Style {
                    background: ui.panel_fill().into(),
                    border: iced::border::rounded(8).width(1).color(ui.line()),
                    placeholder: ui.mute(),
                    value: ui.ink(),
                    selection: ui.accent().scale_alpha(0.4),
                })
                .into(),
        ));

        let mut buttons = row![].spacing(8).align_y(Alignment::Center);
        if e.orig.is_some() {
            buttons = buttons.push(ui.button("Delete", Kind::Raised, Some(Msg::AskDelete), false));
        }
        buttons = buttons
            .push(Space::new().width(Length::Fill))
            .push(ui.button("Cancel", Kind::Plain, Some(Msg::Close), false))
            .push(ui.button("Save", Kind::Solid, Some(Msg::Save), false));
        let mut foot = column![].spacing(8);
        if !e.error.is_empty() {
            foot = foot.push(text(&e.error).size(13).color(ui.ink()));
        }
        foot = foot.push(buttons);
        let body = column![
            ui.scroll(container(form).padding(iced::Padding::ZERO.right(12.0)))
                .height(Length::Fill),
            foot,
        ]
        .spacing(12)
        .padding(16);
        Some(
            ui.panel(body, 16.0)
                .width(width)
                .height((cx.size.height - 56.0).min(640.0))
                .into(),
        )
    }
}

fn colour_dots<'a>(
    ui: Ui,
    chosen: Option<usize>,
    with_none: bool,
    pick: impl Fn(Option<usize>) -> Msg,
) -> Element<'a, Msg> {
    let mut dots = row![].spacing(4).align_y(Alignment::Center);
    if with_none {
        dots = dots.push(chip(ui, "Calendar's", chosen.is_none(), pick(None)));
    }
    for (i, (_, rgb)) in COLOURS.iter().enumerate() {
        let colour = crate::view::rgb(*rgb);
        let ring = if chosen == Some(i) { ui.ink() } else { iced::Color::TRANSPARENT };
        let dot = container(Space::new().width(18).height(18)).style(move |_| container::Style {
            background: Some(colour.into()),
            border: iced::border::rounded(9).width(2).color(ring),
            ..container::Style::default()
        });
        dots = dots.push(
            ui.icon_button(dot, Some(pick(Some(i))), false, false)
                .width(28)
                .height(28),
        );
    }
    dots.into()
}
