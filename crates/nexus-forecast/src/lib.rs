//! Weather for the whole desktop. One program, `nexus-weather-service`, asks
//! Open-Meteo and writes a cache file; everything else only reads that file.
//!
//! Nothing is asked until the user has chosen a place, nothing without a
//! network, and each place at most once in half an hour. Only coordinates
//! rounded to two places are sent. Answers are untrusted: they are cut at a
//! size, and every number and string is checked before it is kept.
#![forbid(unsafe_code)]

use nexus_config::City;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    io::Read,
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
const ANSWER: u64 = 200_000;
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
    let program = std::env::var_os("NEXUS_WEATHER_SERVICE")
        .unwrap_or_else(|| "nexus-weather-service".into());
    if let Err(e) = Command::new(program).stdin(Stdio::null()).status() {
        eprintln!("weather: cannot start the service: {e}");
    }
}

/// Whether there is a way out: a default route in the kernel's tables.
fn route(v4: &str, v6: &str) -> bool {
    let four = v4.lines().skip(1).any(|l| {
        let mut f = l.split_whitespace();
        f.next().is_some_and(|i| i != "lo") && f.next() == Some("00000000")
    });
    let six = v6.lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() == 10 && f[9] != "lo" && f[1] == "00" && f[0].bytes().all(|b| b == b'0')
    });
    four || six
}

fn online() -> bool {
    let read = |p| std::fs::read_to_string(p).unwrap_or_default();
    route(&read("/proc/net/route"), &read("/proc/net/ipv6_route"))
}

/// A server on this computer that stands in for Open-Meteo in tests.
fn stand_in() -> Option<String> {
    std::env::var("NEXUS_WEATHER_URL")
        .ok()
        .filter(|u| u.starts_with("http://127.0.0.1:"))
}

fn get(url: &str, proto: &str) -> Result<Value, String> {
    let mut child = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--fail",
            "--proto",
            proto,
            "--max-time",
            "10",
            "--max-filesize",
            "200000",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    let mut body = Vec::new();
    if let Some(out) = child.stdout.take() {
        let _ = out.take(ANSWER + 1).read_to_end(&mut body);
    }
    if body.len() as u64 > ANSWER {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the answer was too large".into());
    }
    if !child.wait().is_ok_and(|s| s.success()) {
        return Err("Open-Meteo could not be reached".into());
    }
    serde_json::from_slice(&body).map_err(|_| "Open-Meteo sent something unexpected".into())
}

fn number(v: &Value, least: f64, most: f64) -> Option<f64> {
    v.as_f64().filter(|n| (least..=most).contains(n))
}

fn degrees_c(v: &Value) -> Option<f64> {
    number(v, -100.0, 70.0)
}

fn code(v: &Value) -> Option<u32> {
    v.as_u64().filter(|c| *c <= 99).map(|c| c as u32)
}

/// A string of exactly this shape; `0` stands for any digit.
fn shaped<'a>(v: &'a Value, shape: &str) -> Option<&'a str> {
    let s = v.as_str()?;
    (s.len() == shape.len()
        && s.bytes().zip(shape.bytes()).all(|(a, b)| {
            if b == b'0' {
                a.is_ascii_digit()
            } else {
                a == b
            }
        }))
    .then_some(s)
}

const DATE: &str = "0000-00-00";
const TIME: &str = "0000-00-00T00:00";

fn parse_forecast(v: &Value, city: &City, at: u64) -> Option<Forecast> {
    let c = &v["current"];
    let h = &v["hourly"];
    let hours: Vec<Hour> = (0..h["time"].as_array()?.len().min(24))
        .map(|i| {
            Some(Hour {
                time: shaped(&h["time"][i], TIME)?.into(),
                temperature: degrees_c(&h["temperature_2m"][i])?,
                code: code(&h["weather_code"][i])?,
                day: h["is_day"][i].as_u64() != Some(0),
                chance: number(&h["precipitation_probability"][i], 0.0, 100.0).unwrap_or(0.0),
                wind: number(&h["wind_speed_10m"][i], 0.0, 500.0)?,
            })
        })
        .collect::<Option<_>>()?;
    let d = &v["daily"];
    let clock = |v: &Value| shaped(v, TIME).map_or(String::new(), |s| s[11..].into());
    // The last days may be missing numbers: stop there.
    let days: Vec<Day> = (0..d["time"].as_array()?.len().min(10))
        .map_while(|i| {
            Some(Day {
                date: shaped(&d["time"][i], DATE)?.into(),
                code: code(&d["weather_code"][i])?,
                high: degrees_c(&d["temperature_2m_max"][i])?,
                low: degrees_c(&d["temperature_2m_min"][i])?,
                chance: number(&d["precipitation_probability_max"][i], 0.0, 100.0).unwrap_or(0.0),
                rain: number(&d["precipitation_sum"][i], 0.0, 3000.0).unwrap_or(0.0),
                wind: number(&d["wind_speed_10m_max"][i], 0.0, 500.0).unwrap_or(0.0),
                uv: number(&d["uv_index_max"][i], 0.0, 30.0).unwrap_or(0.0),
                sunrise: clock(&d["sunrise"][i]),
                sunset: clock(&d["sunset"][i]),
            })
        })
        .collect();
    if days.is_empty() {
        return None;
    }
    Some(Forecast {
        city: city.name.clone(),
        latitude: round(city.latitude),
        longitude: round(city.longitude),
        at,
        temperature: degrees_c(&c["temperature_2m"])?,
        feels: degrees_c(&c["apparent_temperature"])?,
        code: code(&c["weather_code"])?,
        day: c["is_day"].as_u64() != Some(0),
        humidity: number(&c["relative_humidity_2m"], 0.0, 100.0)?,
        wind: number(&c["wind_speed_10m"], 0.0, 500.0)?,
        from: number(&c["wind_direction_10m"], 0.0, 360.0)?,
        rain: number(&c["precipitation"], 0.0, 500.0).unwrap_or(0.0),
        hours,
        days,
    })
}

fn fetch(city: &City, at: u64) -> Result<Forecast, String> {
    let (base, proto) = match stand_in() {
        Some(base) => (base, "=http"),
        None => ("https://api.open-meteo.com".into(), "=https"),
    };
    let url = format!(
        "{base}/v1/forecast?latitude={:.2}&longitude={:.2}\
         &current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,is_day,\
         wind_speed_10m,wind_direction_10m,precipitation\
         &hourly=temperature_2m,weather_code,is_day,precipitation_probability,wind_speed_10m\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,\
         precipitation_sum,wind_speed_10m_max,uv_index_max,sunrise,sunset\
         &timezone=auto&forecast_days=10&forecast_hours=24",
        round(city.latitude),
        round(city.longitude)
    );
    parse_forecast(&get(&url, proto)?, city, at).ok_or_else(|| "incomplete forecast".into())
}

/// What the service does: ask for each chosen place that is due.
pub fn update() -> Result<(), String> {
    let settings = nexus_config::load().settings.weather;
    let chosen = places(&settings);
    let path = cache_path().ok_or("no home directory")?;
    if chosen.is_empty() {
        // Weather was turned off: forget what was known.
        let _ = std::fs::remove_file(&path);
        return Ok(());
    }
    if stand_in().is_none() && !online() {
        return Ok(());
    }
    let dir = path.parent().ok_or("no cache directory")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // One fetcher at a time, so that no place is asked for twice.
    let lock = std::fs::File::create(dir.join("weather.lock")).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let mut cache = cache();
    let mut problem = None;
    for city in &chosen {
        let now = now();
        if !cache.due(city, now) {
            continue;
        }
        let want = key(city.latitude, city.longitude);
        cache.tried.retain(|t| t.place != want);
        match fetch(city, now) {
            Ok(f) => {
                cache
                    .places
                    .retain(|p| key(p.latitude, p.longitude) != want);
                cache.places.push(f);
            }
            Err(e) => {
                cache.tried.push(Tried {
                    place: want,
                    at: now,
                });
                problem = Some(e);
            }
        }
    }
    // Places no longer chosen are forgotten.
    cache.places.retain(|p| {
        let k = key(p.latitude, p.longitude);
        chosen.iter().any(|c| key(c.latitude, c.longitude) == k)
    });
    for p in &mut cache.places {
        let k = key(p.latitude, p.longitude);
        if let Some(c) = chosen.iter().find(|c| key(c.latitude, c.longitude) == k) {
            p.city.clone_from(&c.name);
        }
    }
    cache.tried.truncate(PLACES * 2);
    let json = serde_json::to_vec(&cache).map_err(|e| e.to_string())?;
    nexus_config::write_atomic(&path, &json).map_err(|e| e.to_string())?;
    problem.map_or(Ok(()), Err)
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn parse_cities(v: &Value) -> Vec<City> {
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .take(8)
        .filter_map(|r| {
            let clean = |v: &Value| {
                let s: String = v.as_str()?.chars().filter(|c| !c.is_control()).collect();
                let s: String = s.trim().chars().take(60).collect();
                (!s.is_empty()).then_some(s)
            };
            let mut name = clean(&r["name"])?;
            let first = name.clone();
            for part in ["admin1", "country"] {
                if let Some(p) = clean(&r[part]).filter(|p| *p != first) {
                    name = format!("{name}, {p}");
                }
            }
            Some(City {
                name,
                latitude: round(number(&r["latitude"], -90.0, 90.0)?),
                longitude: round(number(&r["longitude"], -180.0, 180.0)?),
            })
        })
        .collect()
}

/// Places of this name, for the user to pick from. Sends only the typed name.
pub fn search(name: &str) -> Result<Vec<City>, String> {
    let name: String = name.trim().chars().take(80).collect();
    let (base, proto) = match stand_in() {
        Some(base) => (base, "=http"),
        None => ("https://geocoding-api.open-meteo.com".into(), "=https"),
    };
    let url = format!("{base}/v1/search?count=5&name={}", encode(&name));
    Ok(parse_cities(&get(&url, proto)?))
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

const CLOUD: &str = "M7 15a4 4 0 0 1 .3-8 5.500 5.500 0 0 1 10.500 1.500 3.300 3.300 0 0 1-.3 6.500z";

/// A line drawing for the code, as an SVG path in a 24 by 24 box.
pub fn icon(code: u32, day: bool) -> String {
    let sun = "M12 8a4 4 0 1 0 .01 0zM12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.500 1.500M17.500 17.500L19 19M19 5l-1.500 1.500M6.500 17.500L5 19";
    let moon = "M19 14.500A8 8 0 1 1 9.500 5a6.500 6.500 0 0 0 9.500 9.500z";
    let under = |extra: &str| format!("{CLOUD}{extra}");
    match code {
        0 => (if day { sun } else { moon }).into(),
        1 | 2 => {
            let small = if day {
                "M8 6.500a3 3 0 0 1 5-2M7 1v1.500M2 6h1.500M3.500 2.500l1 1"
            } else {
                "M11 3a3.500 3.500 0 0 1-4.500 4"
            };
            format!("M8 19a4 4 0 0 1 .3-8 5.500 5.500 0 0 1 10.500 1.500 3.300 3.300 0 0 1-.3 6.500z{small}")
        }
        45 | 48 => "M4 8h16M3 12h13M19 12h2M6 16h15M3 16h.01M5 20h14".into(),
        51..=67 | 80..=82 => under("M8 18l-1 3M12.500 18l-1 3M17 18l-1 3"),
        71..=77 | 85 | 86 => under("M8 18.500v.01M12 21v.01M16 18.500v.01M8 22v.01M16 22v.01"),
        95..=99 => under("M13 14l-3 5h4l-2 4"),
        _ => under(""),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn city() -> City {
        City {
            name: "Testville".into(),
            latitude: 13.08268,
            longitude: 80.27072,
        }
    }

    pub fn answer() -> Value {
        json!({
            "current": {"temperature_2m": 30.4, "apparent_temperature": 33.0,
                "relative_humidity_2m": 70, "weather_code": 2, "is_day": 1,
                "wind_speed_10m": 12.0, "wind_direction_10m": 90, "precipitation": 0.0},
            "hourly": {"time": ["2026-12-24T15:00"], "temperature_2m": [30.0],
                "weather_code": [2], "is_day": [1], "precipitation_probability": [null],
                "wind_speed_10m": [10.0]},
            "daily": {"time": ["2026-12-24", "2026-12-25"], "weather_code": [61, null],
                "temperature_2m_max": [31.0, 30.0], "temperature_2m_min": [24.5, 24.0],
                "precipitation_probability_max": [80, 0], "precipitation_sum": [4.2, 0],
                "wind_speed_10m_max": [20, 10], "uv_index_max": [7, 7],
                "sunrise": ["2026-12-24T06:28", ""], "sunset": ["2026-12-24T17:50", ""]}
        })
    }

    #[test]
    fn answers_are_checked() {
        let f = parse_forecast(&answer(), &city(), 5).unwrap();
        assert_eq!((f.latitude, f.longitude), (13.08, 80.27));
        assert_eq!(f.days.len(), 1);
        assert_eq!(f.days[0].sunrise, "06:28");
        assert_eq!(f.hours[0].chance, 0.0);
        for (path, bad) in [
            ("/current/temperature_2m", json!(1e9)),
            ("/current/weather_code", json!(5000)),
            ("/hourly/time/0", json!("now; rm -rf /")),
        ] {
            let mut v = answer();
            *v.pointer_mut(path).unwrap() = bad;
            assert!(parse_forecast(&v, &city(), 5).is_none(), "{path}");
        }
    }

    #[test]
    fn places_and_names() {
        let found = parse_cities(&json!({"results":[
            {"name":"Chennai\n","admin1":"Tamil Nadu","country":"India","latitude":13.08784,"longitude":80.27847},
            {"name":"Nowhere","latitude":300,"longitude":0}]}));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Chennai, Tamil Nadu, India");
        assert_eq!(found[0].latitude, 13.09);
        assert_eq!(encode("a b&c"), "a%20b%26c");
    }

    #[test]
    fn half_an_hour_between_requests() {
        let mut cache = Cache::default();
        assert!(cache.due(&city(), 100));
        cache
            .places
            .push(parse_forecast(&answer(), &city(), 100).unwrap());
        assert!(!cache.due(&city(), 100 + FRESH - 1));
        assert!(cache.due(&city(), 100 + FRESH));
        cache.places.clear();
        cache.tried.push(Tried {
            place: key(13.08, 80.27),
            at: 100,
        });
        assert!(!cache.due(&city(), 200));
        assert_eq!(places(&nexus_config::Weather::default()), Vec::new());
    }

    #[test]
    fn a_way_out_or_none() {
        let v4 = "Iface Destination Gateway\neth0 00000000 0102A8C0 0003\n";
        assert!(route(v4, ""));
        assert!(!route("Iface Destination\neth0 0002A8C0 0\n", ""));
        assert!(!route("", ""));
        let z = "0".repeat(32);
        assert!(route("", &format!("{z} 00 {z} 00 {z} 00 00 00 00 eth0")));
        assert!(!route("", &format!("{z} 00 {z} 00 {z} 00 00 00 00 lo")));
        assert_eq!(degrees(-0.4, false), "0°");
        assert_eq!(degrees(30.0, true), "86°");
    }
}
