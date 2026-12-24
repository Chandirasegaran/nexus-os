//! How the weather looks.

use crate::{FIELD, Forecasts, Msg};
use chrono::NaiveDate;
use iced::{
    Alignment, Element, Length,
    widget::{Space, column, container, row, scrollable, text},
};
use nexus_app::{Cx, Kind, Ui, sidebar};
use nexus_forecast::{CREDIT, Forecast, degrees, icon, words};
use nexus_ui::glyph;

/// Id, name and how many of it make one km/h.
pub const WINDS: [(&str, &str, f64); 4] = [
    ("kmh", "km/h", 1.0),
    ("mph", "mph", 0.621_371),
    ("ms", "m/s", 0.277_778),
    ("kn", "knots", 0.539_957),
];

pub fn wind_unit(id: &str) -> (&'static str, &'static str, f64) {
    WINDS
        .into_iter()
        .find(|w| w.0 == id)
        .unwrap_or(WINDS[0])
}

fn compass(from: f64) -> &'static str {
    ["north", "north-east", "east", "south-east", "south", "south-west", "west", "north-west"]
        [((from + 22.5) / 45.0) as usize % 8]
}

fn rainfall(mm: f64, inches: bool) -> String {
    if inches {
        format!("{:.2} in", mm / 25.4)
    } else {
        format!("{mm:.1} mm")
    }
}

fn picture<'a>(ui: Ui, code: u32, day: bool, size: f32) -> Element<'a, Msg> {
    glyph::path_of(&icon(code, day), size, ui.ink()).into()
}

fn fact<'a>(ui: Ui, name: &'a str, value: String, note: String) -> Element<'a, Msg> {
    ui.well(
        column![
            ui.muted(name).size(13),
            text(value).size(20).color(ui.ink()),
            ui.muted(note).size(12),
        ]
        .spacing(4)
        .padding(14),
        12.0,
    )
    .width(Length::Fill)
    .height(96)
    .into()
}

impl Forecasts {
    pub fn page<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let places = self.places();
        if self.adding || places.is_empty() {
            return self.finder(ui, !places.is_empty());
        }
        let wide = cx.size.width >= 640.0;
        let width = if wide {
            cx.size.width - 180.0
        } else {
            cx.size.width
        };
        let body: Element<'a, Msg> = match places
            .get(self.selected)
            .and_then(|c| self.cache.of(c))
        {
            Some(f) => self.forecast(ui, f, width),
            None => column![
                ui.muted("No weather yet. It is asked for when this computer is online.")
            ]
            .into(),
        };
        let name = places
            .get(self.selected)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let mut head = row![
            ui.heading(name).width(Length::Fill),
            ui.button("Edit", Kind::Plain, Some(Msg::PlaceMenu), false),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if !wide && places.len() > 1 {
            head = head.push(ui.button("Places", Kind::Plain, Some(Msg::PickPlace), false));
        }
        let main = ui
            .scroll(column![head, body].spacing(14).padding(16))
            .height(Length::Fill)
            .width(Length::Fill);
        if !wide {
            return main.into();
        }
        // Only the first part of each name fits beside the weather.
        let labels: Vec<&str> = self
            .settings
            .city
            .iter()
            .chain(self.settings.places.iter())
            .take(places.len())
            .map(|c| c.name.split(',').next().unwrap_or(&c.name))
            .collect();
        row![
            sidebar(ui, &labels, self.selected, None, 180.0, Msg::Select),
            main
        ]
        .into()
    }

    fn finder<'a>(&'a self, ui: Ui, can_leave: bool) -> Element<'a, Msg> {
        let mut list = column![
            ui.heading("Add a place"),
            ui.search_field("City name, then Enter", &self.query)
                .id(FIELD)
                .on_input(Msg::Typed)
                .on_submit(Msg::Find),
        ]
        .spacing(12);
        if !self.message.is_empty() {
            list = list.push(ui.muted(self.message.as_str()));
        }
        for (i, city) in self.found.iter().enumerate() {
            list = list.push(
                ui.row_button(
                    ui.text(city.name.as_str()),
                    Some(Msg::Pick(i)),
                    false,
                    i == self.ring,
                )
                .width(Length::Fill),
            );
        }
        list = list.push(
            ui.muted(
                "open-meteo.com receives the name you type, the place's position \
                 rounded to about a kilometre, and your IP address. \
                 Your location is never detected.",
            )
            .size(12),
        );
        if can_leave {
            list = list.push(ui.button("Cancel", Kind::Plain, Some(Msg::Cancel), false));
        }
        container(ui.scroll(list.padding(24)))
            .max_width(520)
            .center_x(Length::Fill)
            .into()
    }

    fn forecast<'a>(&'a self, ui: Ui, f: &'a Forecast, width: f32) -> Element<'a, Msg> {
        let far = self.settings.fahrenheit;
        let (_, unit, per) = wind_unit(&self.settings.wind);
        let now = ui.well(
            row![
                picture(ui, f.code, f.day, 64.0),
                text(degrees(f.temperature, far)).size(52).color(ui.ink()),
                column![
                    ui.text(words(f.code)),
                    ui.muted(format!("Feels like {}", degrees(f.feels, far))),
                ]
                .spacing(4),
            ]
            .spacing(18)
            .padding(18)
            .align_y(Alignment::Center),
            14.0,
        )
        .width(Length::Fill);

        // The next hours, as bars of the chosen measure.
        let value = |h: &nexus_forecast::Hour| match self.metric {
            0 => h.temperature,
            1 => h.chance,
            _ => h.wind * per,
        };
        let (low, high) = f.hours.iter().map(value).fold(
            (f64::MAX, f64::MIN),
            |(a, b), v| (a.min(v), b.max(v)),
        );
        let base = match self.metric {
            0 => low - 2.0,
            _ => 0.0,
        };
        let top = if self.metric == 1 { 100.0 } else { high };
        let mut strip = row![].spacing(4);
        for h in &f.hours {
            let v = value(h);
            let share = ((v - base) / (top - base).max(1.0)).clamp(0.0, 1.0) as f32;
            let label = match self.metric {
                0 => degrees(v, far),
                1 => format!("{v:.0}%"),
                _ => format!("{v:.0}"),
            };
            let accent = ui.accent();
            let bar = container(Space::new().width(14).height(4.0 + 44.0 * share)).style(move |_| {
                container::Style {
                    background: Some(accent.into()),
                    border: iced::border::rounded(4),
                    ..container::Style::default()
                }
            });
            strip = strip.push(
                column![
                    ui.text(label).size(13),
                    container(bar).height(52).align_bottom(52),
                    picture(ui, h.code, h.day, 20.0),
                    ui.muted(h.time.get(11..).unwrap_or("")).size(12),
                ]
                .width(46)
                .spacing(6)
                .align_x(Alignment::Center),
            );
        }
        let measure = if self.metric == 2 {
            format!("Next 24 hours, wind in {unit}")
        } else {
            "Next 24 hours".into()
        };
        let hours = ui.well(
            column![
                row![
                    ui.text(measure).width(Length::Fill),
                    ui.segmented(&["Temp", "Rain", "Wind"], self.metric, Msg::Metric, None),
                ]
                .align_y(Alignment::Center),
                scrollable(strip.padding(iced::Padding::ZERO.bottom(12))).direction(
                    scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::new().width(5).scroller_width(5)
                    )
                ),
            ]
            .spacing(12)
            .padding(14),
            14.0,
        );

        // Ten days, each with its range on a common scale.
        let coldest = f.days.iter().map(|d| d.low).fold(f64::MAX, f64::min);
        let warmest = f.days.iter().map(|d| d.high).fold(f64::MIN, f64::max);
        let span = (warmest - coldest).max(1.0);
        let roomy = width >= 500.0;
        let mut days = column![ui.text(format!("{} days", f.days.len()))].spacing(10);
        for (i, d) in f.days.iter().enumerate() {
            let name = match i {
                0 => "Today".into(),
                _ => NaiveDate::parse_from_str(&d.date, "%Y-%m-%d")
                    .map_or_else(|_| d.date.clone(), |n| n.format("%a %-d").to_string()),
            };
            let before = (120.0 * (d.low - coldest) / span) as f32;
            let length = (120.0 * (d.high - d.low) / span).max(4.0) as f32;
            let accent = ui.accent();
            let mut line = row![
                ui.text(name).width(64),
                picture(ui, d.code, true, 20.0),
                ui.muted(format!("{:.0}%", d.chance)).size(13).width(40),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            if roomy {
                line = line.push(ui.muted(words(d.code)).size(13).width(Length::Fill));
            } else {
                line = line.push(Space::new().width(Length::Fill));
            }
            line = line.push(ui.muted(degrees(d.low, far)).width(36));
            if roomy {
                line = line.push(
                    row![
                        Space::new().width(before),
                        container(Space::new().width(length).height(6)).style(move |_| {
                            container::Style {
                                background: Some(accent.into()),
                                border: iced::border::rounded(3),
                                ..container::Style::default()
                            }
                        })
                    ]
                    .width(124),
                );
            }
            days = days.push(line.push(ui.text(degrees(d.high, far)).width(36)));
        }
        let days = ui.well(days.padding(14), 14.0).width(Length::Fill);

        let today = f.days.first();
        let sun = |s: Option<&String>| {
            s.filter(|s| !s.is_empty())
                .map_or("none".to_owned(), Clone::clone)
        };
        let facts = column![
            row![
                fact(
                    ui,
                    "Wind",
                    format!("{:.0} {unit}", f.wind * per),
                    format!("From the {}", compass(f.from)),
                ),
                fact(ui, "Humidity", format!("{:.0}%", f.humidity), String::new()),
                fact(
                    ui,
                    "Rain today",
                    rainfall(today.map_or(0.0, |d| d.rain), far),
                    format!("{} now", rainfall(f.rain, far)),
                ),
            ]
            .spacing(10),
            row![
                fact(ui, "Sunrise", sun(today.map(|d| &d.sunrise)), String::new()),
                fact(ui, "Sunset", sun(today.map(|d| &d.sunset)), String::new()),
                fact(
                    ui,
                    "UV index",
                    format!("{:.0}", today.map_or(0.0, |d| d.uv)),
                    "Highest today".into(),
                ),
            ]
            .spacing(10),
        ]
        .spacing(10);

        let age = nexus_forecast::now().saturating_sub(f.at) / 60;
        let age = if age < 120 {
            format!("{age} min ago")
        } else {
            format!("{} h ago", age / 60)
        };
        column![
            now,
            hours,
            days,
            facts,
            ui.muted(format!("{CREDIT}. Asked {age}.")).size(12)
        ]
        .spacing(14)
        .into()
    }
}
