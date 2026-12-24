//! The weather the shell stored last. The lock program asks nobody.

use std::time::{SystemTime, UNIX_EPOCH};

/// Older than this it is not shown.
const OLD: u64 = 3 * 60 * 60;

fn words(code: u64) -> &'static str {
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

fn line(json: &str, now: u64, fahrenheit: bool) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let age = now.saturating_sub(v["at"].as_u64()?);
    if age > OLD {
        return None;
    }
    let mut t = v["temperature"].as_f64().filter(|t| t.abs() < 200.0)?;
    if fahrenheit {
        t = t * 9.0 / 5.0 + 32.0;
    }
    let mut out = format!("{:.0}° {}", t.round() + 0.0, words(v["code"].as_u64()?));
    if age >= 60 * 60 {
        out = format!("{out}, {} h ago", age / 3600);
    }
    Some(out)
}

pub fn now() -> Option<String> {
    let settings = nexus_config::load().settings.weather;
    settings.city.as_ref()?;
    let path = nexus_config::cache_dir()?.join("weather.json");
    // Only a small plain file.
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 64 << 10 {
        return None;
    }
    let time = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    line(&std::fs::read_to_string(path).ok()?, time, settings.fahrenheit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_weather_is_not_shown() {
        let json = r#"{"temperature": 27.6, "code": 3, "at": 1000}"#;
        assert_eq!(line(json, 1100, false).as_deref(), Some("28° Cloudy"));
        assert_eq!(line(json, 1000 + 7300, true).as_deref(), Some("82° Cloudy, 2 h ago"));
        assert_eq!(line(json, 1000 + OLD + 1, false), None);
        assert_eq!(line("{}", 0, false), None);
    }
}
