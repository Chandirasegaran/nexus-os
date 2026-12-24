//! Weather (Win+W). The weather service fetches and caches; this only shows the
//! cache. Nothing is asked of anyone until the user names a city.

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
    ext::{self, Ext},
};
use iced::{
    Alignment, Element, Length,
    keyboard::key::Named,
    widget::{Space, column, row, text},
};
use nexus_config::City;
use nexus_forecast::{CREDIT, degrees, words};
use nexus_ui::{Kind, Ui, nav::Ring};

pub const FIELD: &str = "city-search";

fn search(name: String) {
    std::thread::spawn(move || {
        let found = nexus_forecast::search(&name).map_err(|e| e.to_string());
        ext::send(Ext::Cities(found));
    });
}

#[derive(Default)]
pub struct Widgets {
    query: String,
    cities: Vec<City>,
    message: String,
    ring: Ring,
    choosing: bool,
}

const NOTICE: &str = "NexusOS asks open-meteo.com for this. It receives the city's position and your IP address. Your location is never detected.";

impl Panel for Widgets {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, _: Room) -> Element<'a, Message> {
        let mut content = column![].spacing(10);
        let f = data.settings.weather.fahrenheit;
        match &data.settings.weather.city {
            Some(city) if !self.choosing => {
                content = content.push(ui.heading(city.name.as_str()));
                match data.forecast.as_ref().filter(|w| w.city == city.name) {
                    Some(w) => {
                        content = content.push(
                            row![
                                text(degrees(w.temperature, f)).size(44).color(ui.ink()),
                                ui.text(words(w.code))
                            ]
                            .spacing(12)
                            .align_y(Alignment::Center),
                        );
                        for day in w.days.iter().take(5) {
                            let name = chrono::NaiveDate::parse_from_str(&day.date, "%Y-%m-%d")
                                .map_or_else(
                                    |_| day.date.clone(),
                                    |d| d.format("%a %-d").to_string(),
                                );
                            content = content.push(row![
                                ui.text(name).width(70),
                                ui.muted(words(day.code)).width(Length::Fill),
                                ui.text(format!(
                                    "{} / {}",
                                    degrees(day.high, f),
                                    degrees(day.low, f)
                                )),
                            ]);
                        }
                        let age = nexus_forecast::now().saturating_sub(w.at) / 60;
                        content =
                            content.push(ui.muted(format!("{CREDIT}, {age} min ago")).size(12));
                    }
                    None => {
                        content = content.push(ui.muted(if self.message.is_empty() {
                            "No recent weather. It is asked for when this computer is online."
                        } else {
                            self.message.as_str()
                        }));
                    }
                }
                content = content.push(ui.button(
                    "Open Weather",
                    Kind::Solid,
                    Some(Message::Do(Effect::Exec(vec!["nexus-weather".into()]))),
                    false,
                ));
                content = content.push(
                    row![
                        ui.button(
                            "Change city",
                            Kind::Plain,
                            Some(Message::Input(Input::Tab(1))),
                            false
                        ),
                        ui.button(
                            "Turn off",
                            Kind::Plain,
                            Some(Message::Do(Effect::City(None))),
                            false
                        ),
                        Space::new().width(Length::Fill),
                        ui.button(
                            if f { "°F" } else { "°C" },
                            Kind::Plain,
                            Some(Message::Do(Effect::Fahrenheit(!f))),
                            false
                        ),
                    ]
                    .spacing(8),
                );
            }
            _ => {
                content = content
                    .push(ui.heading("Weather"))
                    .push(ui.muted("Off until you choose a city."))
                    .push(
                        ui.text_field("City name, then Enter", &self.query)
                            .id(FIELD)
                            .on_input(|t| Message::Input(Input::Text(t))),
                    );
                if !self.message.is_empty() {
                    content = content.push(ui.muted(self.message.as_str()));
                }
                for (i, city) in self.cities.iter().enumerate() {
                    content = content.push(ui.row_button(
                        ui.text(city.name.as_str()),
                        Some(Message::Do(Effect::City(Some(city.clone())))),
                        false,
                        self.ring.is(i),
                    ));
                }
                content = content.push(ui.muted(NOTICE).size(12));
            }
        }
        ui.panel(content.padding(16), 16.0).width(340).into()
    }

    fn place(&self, _: &Data, _: Room) -> Place {
        Place::bottom(Alignment::Start, 10.0)
    }

    fn key(&mut self, press: &Press, _: &Data) -> Vec<Effect> {
        if press.is(Named::Enter) {
            if let Some(city) = self.ring.at.and_then(|i| self.cities.get(i)) {
                self.choosing = false;
                return vec![Effect::City(Some(city.clone()))];
            }
            if !self.query.trim().is_empty() {
                self.message = "Searching open-meteo.com…".into();
                search(self.query.trim().to_owned());
            }
        } else if press.is(Named::ArrowDown) || press.is(Named::ArrowUp) || press.is(Named::Tab) {
            self.ring
                .key(&press.key, press.modifiers, self.cities.len(), 1);
        }
        Vec::new()
    }

    fn input(&mut self, input: Input, _: &Data) -> Vec<Effect> {
        match input {
            Input::Text(t) => {
                self.query = t;
                self.cities.clear();
                self.ring = Ring::default();
            }
            Input::Tab(_) => self.choosing = true,
            Input::Cities(Ok(c)) => {
                self.message = if c.is_empty() {
                    "No city of that name.".into()
                } else {
                    String::new()
                };
                self.ring = if c.is_empty() {
                    Ring::default()
                } else {
                    Ring::first()
                };
                self.cities = c;
            }
            Input::Cities(Err(e)) => self.message = e,
            _ => {}
        }
        Vec::new()
    }

    fn refresh(&mut self, data: &Data) {
        if data.settings.weather.city.is_some() {
            self.choosing = false;
            self.cities.clear();
        }
    }

    fn field(&self) -> Option<&'static str> {
        Some(FIELD)
    }
}
