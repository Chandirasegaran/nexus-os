//! Weather for the whole desktop. One program, `nexus-weather-service`, asks
//! Open-Meteo and writes a cache file; everything else only reads that file.
//!
//! Nothing is asked until the user has chosen a place, nothing without a
//! network, and each place at most once in half an hour. Only coordinates
//! rounded to two places are sent. Answers are untrusted: they are cut at a
//! size, and every number and string is checked before it is kept.
#![forbid(unsafe_code)]

mod error;
mod net;
mod parse;
mod service;
mod words;

pub use error::Error;
pub use service::{search, update};
pub use words::{degrees, icon, words};

use nexus_config::City;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

/// How long an answer is good for, and the shortest time between two requests
/// for one place.
pub const FRESH: u64 = 30 * 60;
/// Older than this it is not shown outside the app.
pub const OLD: u64 = 3 * 60 * 60;
/// Most places kept.
pub const PLACES: usize = 8;
const CACHE: u64 = 256 << 10;

/// Said wherever the data is shown in full.
pub const CREDIT: &str = "Weather data by Open-Meteo.com (CC BY 4.0)";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hour {
    /// `2026-12-24T15:00`, the place's own time.
    pub time: String,
    pub temperature: f64,
    pub code: u32,
    pub day: bool,
    /// Chance of rain or snow, percent.
    pub chance: f64,
    /// km/h.
    pub wind: f64,
    /// Cloud cover, percent.
    pub cloud: f64,
    /// Millimetres in the hour.
    pub rain: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Day {
    /// `2026-12-24`.
    pub date: String,
    pub code: u32,
    pub high: f64,
    pub low: f64,
    pub chance: f64,
    /// Millimetres.
    pub rain: f64,
    pub wind: f64,
    pub uv: f64,
    /// `06:31`; empty where the sun does not rise or set.
    pub sunrise: String,
    pub sunset: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    pub city: String,
    pub latitude: f64,
    pub longitude: f64,
    /// Seconds since 1970 when it was fetched.
    pub at: u64,
    pub temperature: f64,
    pub feels: f64,
    pub code: u32,
    pub day: bool,
    pub humidity: f64,
    /// km/h.
    pub wind: f64,
    /// Degrees, where the wind comes from.
    pub from: f64,
    pub rain: f64,
    /// Cloud cover, percent.
    pub cloud: f64,
    /// Seconds the place's clock is ahead of UTC.
    pub offset: i32,
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
}

/// A request that failed, so that it is not made again at once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tried {
    pub place: String,
    pub at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cache {
    pub places: Vec<Forecast>,
    pub tried: Vec<Tried>,
}

/// Coordinates as they are sent and compared: about a kilometre.
pub fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0 + 0.0
}

fn key(latitude: f64, longitude: f64) -> String {
    format!("{:.2},{:.2}", round(latitude), round(longitude))
}

impl Cache {
    pub fn of(&self, city: &City) -> Option<&Forecast> {
        let want = key(city.latitude, city.longitude);
        self.places
            .iter()
            .find(|f| key(f.latitude, f.longitude) == want)
    }

    /// Whether a request for this place may be made now.
    pub fn due(&self, city: &City, now: u64) -> bool {
        let want = key(city.latitude, city.longitude);
        let recent = |at: u64| now >= at && now - at < FRESH;
        !self.of(city).is_some_and(|f| recent(f.at))
            && !self.tried.iter().any(|t| t.place == want && recent(t.at))
    }
}

/// The places the user chose: the main one first.
pub fn places(w: &nexus_config::Weather) -> Vec<City> {
    let Some(main) = &w.city else {
        return Vec::new();
    };
    let mut all = vec![main.clone()];
    for c in &w.places {
        let k = key(c.latitude, c.longitude);
        if all.len() < PLACES && all.iter().all(|a| key(a.latitude, a.longitude) != k) {
            all.push(c.clone());
        }
    }
    all
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn cache_path() -> Option<PathBuf> {
    Some(nexus_config::cache_dir()?.join("weather.json"))
}

/// The cache file; empty when there is none or it is not a small plain file.
pub fn cache() -> Cache {
    // A missing or damaged cache is the same as none: it is asked for again.
    let read = || -> Option<Cache> {
        let path = cache_path()?;
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > CACHE {
            return None;
        }
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    };
    read().unwrap_or_default()
}

/// The main place's weather if it is recent enough to show at a glance.
pub fn glance() -> Option<Forecast> {
    let settings = nexus_config::load().settings.weather;
    let city = settings.city?;
    let found = cache().of(&city)?.clone();
    (now().saturating_sub(found.at) <= OLD).then_some(found)
}

/// Whether the service would ask for anything now.
pub fn stale(w: &nexus_config::Weather) -> bool {
    let (cache, now) = (cache(), now());
    places(w).iter().any(|c| cache.due(c, now))
}

/// Run the service and wait for it. It does nothing when nothing is due.
pub fn ask() {
    let program =
        std::env::var_os("NEXUS_WEATHER_SERVICE").unwrap_or_else(|| "nexus-weather-service".into());
    if let Err(e) = Command::new(program).stdin(Stdio::null()).status() {
        eprintln!("weather: cannot start the service: {e}");
    }
}
