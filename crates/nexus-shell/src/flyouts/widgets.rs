//! Weather (Win+W). Nothing is asked of anyone until the user names a city;
//! the answer comes from Open-Meteo, is cached, and says where it came from.
//! `curl` fetches, so the shell carries no network code of its own.

use super::{Input, Panel, Place, Press, Room};
use crate::{
    app::{Data, Message},
    effect::Effect,
    ext::{self, Ext},
    search::url_encode,
};
use iced::{
    Alignment, Element, Length,
    keyboard::key::Named,
    widget::{Space, column, row, text},
};
use nexus_config::City;
use nexus_ui::{Kind, Ui, nav::Ring};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};

pub const FIELD: &str = "city-search";
/// How long an answer is good for.
const FRESH: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Day {
    pub date: String,
    pub code: u32,
    pub high: f64,
    pub low: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    pub city: String,
    pub temperature: f64,
    pub code: u32,
    pub days: Vec<Day>,
    /// Seconds since 1970 when it was fetched.
    pub at: u64,
}

/// What a WMO weather code means.
pub fn words(code: u32) -> &'static str {
    match code {
        0 => "Clear",
        1 | 2 => "Partly cloudy",
        3 => "Cloudy",
        45 | 48 => "Fog",
        51..=57 => "Drizzle",
        61..=67 | 80..=82 => "Rain",
        71..=77 | 85 | 86 => "Snow",
        95..=99 => "Thunderstorm",
        _ => "Unknown",
    }
}

pub fn degrees(celsius: f64, fahrenheit: bool) -> String {
    let v = if fahrenheit {
        celsius * 9.0 / 5.0 + 32.0
    } else {
        celsius
    };
    format!("{:.0}°", v.round() + 0.0)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn cache() -> Option<std::path::PathBuf> {
    Some(nexus_config::cache_dir()?.join("weather.json"))
}

pub fn cached() -> Option<Forecast> {
    serde_json::from_str(&std::fs::read_to_string(cache()?).ok()?).ok()
}

fn get(url: &str) -> Result<serde_json::Value, String> {
    let out = std::process::Command::new("curl")
        .args([
            "--silent",
            "--fail",
            "--proto",
            "=https",
            "--max-time",
            "10",
            "--max-filesize",
            "200000",
            url,
        ])
        .output()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if !out.status.success() {
        return Err("Open-Meteo could not be reached".into());
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "Open-Meteo sent something unexpected".into())
}

pub fn parse_cities(v: &serde_json::Value) -> Vec<City> {
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let mut name = r["name"].as_str()?.to_owned();
            for part in ["admin1", "country"] {
                if let Some(p) = r[part].as_str().filter(|p| *p != name) {
                    name = format!("{name}, {p}");
                }
            }
            Some(City {
                name,
                latitude: r["latitude"].as_f64()?,
                longitude: r["longitude"].as_f64()?,
            })
        })
        .collect()
}

pub fn parse_forecast(v: &serde_json::Value, city: &str, at: u64) -> Option<Forecast> {
    let daily = &v["daily"];
    let days = daily["time"]
        .as_array()?
        .iter()
        .enumerate()
        .map(|(i, date)| {
            Some(Day {
                date: date.as_str()?.to_owned(),
                code: daily["weather_code"][i].as_u64()? as u32,
                high: daily["temperature_2m_max"][i].as_f64()?,
                low: daily["temperature_2m_min"][i].as_f64()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Forecast {
        city: city.to_owned(),
        temperature: v["current"]["temperature_2m"].as_f64()?,
        code: v["current"]["weather_code"].as_u64()? as u32,
        days,
        at,
    })
}

fn search(name: String) {
    std::thread::spawn(move || {
        let url = format!(
            "https://geocoding-api.open-meteo.com/v1/search?count=5&name={}",
            url_encode(&name)
        );
        ext::send(Ext::Cities(get(&url).map(|v| parse_cities(&v))));
    });
}

/// Ask for the city's weather unless the answer we have is still good.
pub fn refresh(city: Option<&City>, have: Option<&Forecast>) {
    let Some(city) = city else { return };
    if have.is_some_and(|f| f.city == city.name && now().saturating_sub(f.at) < FRESH.as_secs()) {
        return;
    }
    let city = city.clone();
    std::thread::spawn(move || {
        let url = format!(
            "https://api.open-meteo.com/v1/forecast?latitude={:.3}&longitude={:.3}\
             &current=temperature_2m,weather_code\
             &daily=weather_code,temperature_2m_max,temperature_2m_min\
             &timezone=auto&forecast_days=5",
            city.latitude, city.longitude
        );
        let result = get(&url).and_then(|v| {
            parse_forecast(&v, &city.name, now()).ok_or_else(|| "incomplete forecast".into())
        });
        if let (Ok(f), Some(path)) = (&result, cache())
            && let Ok(json) = serde_json::to_vec(f)
        {
            let _ = nexus_config::write_atomic(&path, &json);
        }
        ext::send(Ext::Weather(result));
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
                        for day in &w.days {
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
                        let age = now().saturating_sub(w.at) / 60;
                        content = content.push(
                            ui.muted(format!("From open-meteo.com, {age} min ago"))
                                .size(12),
                        );
                    }
                    None => {
                        content = content.push(ui.muted(if self.message.is_empty() {
                            "Asking open-meteo.com…"
                        } else {
                            self.message.as_str()
                        }));
                    }
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read() {
        let cities = parse_cities(&serde_json::json!({"results":[
            {"name":"Chennai","admin1":"Tamil Nadu","country":"India","latitude":13.08,"longitude":80.27}]}));
        assert_eq!(cities[0].name, "Chennai, Tamil Nadu, India");
        let f = parse_forecast(
            &serde_json::json!({"current":{"temperature_2m":30.4,"weather_code":2},
                "daily":{"time":["2026-12-23"],"weather_code":[61],
                "temperature_2m_max":[31.0],"temperature_2m_min":[24.5]}}),
            "Chennai",
            5,
        )
        .unwrap();
        assert_eq!(degrees(f.temperature, false), "30°");
        assert_eq!(degrees(-0.4, false), "0°");
        assert_eq!(words(f.days[0].code), "Rain");
        assert!(parse_forecast(&serde_json::json!({}), "x", 0).is_none());
    }
}
