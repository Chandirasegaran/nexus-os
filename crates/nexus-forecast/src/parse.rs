//! Reading what Open-Meteo sends. Every number and string is checked.

use crate::{Day, Forecast, Hour, round};
use nexus_config::City;
use serde_json::Value;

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

pub(crate) fn parse_forecast(v: &Value, city: &City, at: u64) -> Option<Forecast> {
    let c = &v["current"];
    let hours = parse_hours(&v["hourly"])?;
    let days = parse_days(&v["daily"])?;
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
        cloud: number(&c["cloud_cover"], 0.0, 100.0).unwrap_or(0.0),
        offset: number(&v["utc_offset_seconds"], -50_400.0, 50_400.0).unwrap_or(0.0) as i32,
        hours,
        days,
    })
}

fn parse_hours(h: &Value) -> Option<Vec<Hour>> {
    let hours: Vec<Hour> = (0..h["time"].as_array()?.len().min(24))
        .map(|i| {
            Some(Hour {
                time: shaped(&h["time"][i], TIME)?.into(),
                temperature: degrees_c(&h["temperature_2m"][i])?,
                code: code(&h["weather_code"][i])?,
                day: h["is_day"][i].as_u64() != Some(0),
                chance: number(&h["precipitation_probability"][i], 0.0, 100.0).unwrap_or(0.0),
                wind: number(&h["wind_speed_10m"][i], 0.0, 500.0)?,
                cloud: number(&h["cloud_cover"][i], 0.0, 100.0).unwrap_or(0.0),
                rain: number(&h["precipitation"][i], 0.0, 500.0).unwrap_or(0.0),
            })
        })
        .collect::<Option<_>>()?;
    Some(hours)
}

fn parse_days(d: &Value) -> Option<Vec<Day>> {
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
    (!days.is_empty()).then_some(days)
}

pub(crate) fn parse_cities(v: &Value) -> Vec<City> {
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    fn city() -> City {
        City {
            name: "Testville".into(),
            latitude: 13.08268,
            longitude: 80.27072,
        }
    }

    pub(crate) fn answer() -> Value {
        json!({
            "current": {"temperature_2m": 30.4, "apparent_temperature": 33.0,
                "relative_humidity_2m": 70, "weather_code": 2, "is_day": 1,
                "wind_speed_10m": 12.0, "wind_direction_10m": 90, "precipitation": 0.0,
                "cloud_cover": 40},
            "utc_offset_seconds": 19800,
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
        assert_eq!((f.offset, f.cloud), (19800, 40.0));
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
    }
}
