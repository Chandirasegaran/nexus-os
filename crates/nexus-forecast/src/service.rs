//! What the service and the place search do.

use crate::{
    Cache, Error, Forecast, PLACES, Tried, cache, cache_path, key,
    net::{get, online, stand_in},
    now,
    parse::{parse_cities, parse_forecast},
    places, round,
};
use nexus_config::City;
use std::path::Path;

fn fetch(city: &City, at: u64) -> Result<Forecast, Error> {
    let (base, proto) = match stand_in() {
        Some(base) => (base, "=http"),
        None => ("https://api.open-meteo.com".into(), "=https"),
    };
    let url = format!(
        "{base}/v1/forecast?latitude={:.2}&longitude={:.2}\
         &current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,is_day,\
         wind_speed_10m,wind_direction_10m,precipitation,cloud_cover\
         &hourly=temperature_2m,weather_code,is_day,precipitation_probability,wind_speed_10m,cloud_cover,precipitation\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,\
         precipitation_sum,wind_speed_10m_max,uv_index_max,sunrise,sunset\
         &timezone=auto&forecast_days=10&forecast_hours=24",
        round(city.latitude),
        round(city.longitude)
    );
    parse_forecast(&get(&url, proto)?, city, at).ok_or(Error::Incomplete)
}

/// What the service does: ask for each chosen place that is due.
pub fn update() -> Result<(), Error> {
    let settings = nexus_config::load().settings.weather;
    let chosen = places(&settings);
    let path = cache_path().ok_or(Error::NoHome)?;
    if chosen.is_empty() {
        // Weather was turned off: forget what was known.
        return forget(&path);
    }
    if stand_in().is_none() && !online() {
        return Ok(());
    }
    let dir = path.parent().ok_or(Error::NoHome)?;
    let store = |e: std::io::Error| Error::Store(e.to_string());
    std::fs::create_dir_all(dir).map_err(store)?;
    // One fetcher at a time, so that no place is asked for twice.
    let lock = std::fs::File::create(dir.join("weather.lock")).map_err(store)?;
    lock.lock().map_err(store)?;
    let mut cache = cache();
    let mut problem = None;
    for city in &chosen {
        let now = now();
        if cache.due(city, now)
            && let Err(e) = ask_for(&mut cache, city, now)
        {
            problem = Some(e);
        }
    }
    keep(&mut cache, &chosen);
    let json = serde_json::to_vec(&cache).map_err(|e| Error::Store(e.to_string()))?;
    nexus_config::write_atomic(&path, &json).map_err(store)?;
    problem.map_or(Ok(()), Err)
}

fn forget(path: &Path) -> Result<(), Error> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::Store(e.to_string())),
        _ => Ok(()),
    }
}

/// One place: its answer, or a note that it was tried.
fn ask_for(cache: &mut Cache, city: &City, now: u64) -> Result<(), Error> {
    let want = key(city.latitude, city.longitude);
    cache.tried.retain(|t| t.place != want);
    match fetch(city, now) {
        Ok(f) => {
            cache
                .places
                .retain(|p| key(p.latitude, p.longitude) != want);
            cache.places.push(f);
            Ok(())
        }
        Err(e) => {
            cache.tried.push(Tried {
                place: want,
                at: now,
            });
            Err(e)
        }
    }
}

/// Places no longer chosen are forgotten; the others keep their chosen names.
fn keep(cache: &mut Cache, chosen: &[City]) {
    let find = |p: &Forecast| {
        let k = key(p.latitude, p.longitude);
        chosen.iter().find(|c| key(c.latitude, c.longitude) == k)
    };
    cache.places.retain(|p| find(p).is_some());
    for p in &mut cache.places {
        if let Some(c) = find(p) {
            p.city.clone_from(&c.name);
        }
    }
    cache.tried.truncate(PLACES * 2);
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Places of this name, for the user to pick from. Sends only the typed name.
pub fn search(name: &str) -> Result<Vec<City>, Error> {
    let name: String = name.trim().chars().take(80).collect();
    let (base, proto) = match stand_in() {
        Some(base) => (base, "=http"),
        None => ("https://geocoding-api.open-meteo.com".into(), "=https"),
    };
    let url = format!("{base}/v1/search?count=5&name={}", encode(&name));
    Ok(parse_cities(&get(&url, proto)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_an_hour_between_requests() {
        use crate::{FRESH, parse::tests::answer};
        let city = City {
            name: "Testville".into(),
            latitude: 13.08268,
            longitude: 80.27072,
        };
        let mut cache = Cache::default();
        assert!(cache.due(&city, 100));
        cache
            .places
            .push(parse_forecast(&answer(), &city, 100).expect("a forecast"));
        assert!(!cache.due(&city, 100 + FRESH - 1));
        assert!(cache.due(&city, 100 + FRESH));
        cache.places.clear();
        cache.tried.push(Tried {
            place: key(13.08, 80.27),
            at: 100,
        });
        assert!(!cache.due(&city, 200));
        assert_eq!(places(&nexus_config::Weather::default()), Vec::new());
        assert_eq!(encode("a b&c"), "a%20b%26c");
    }
}
