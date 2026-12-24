//! The weather the service stored last. The lock program asks nobody.

use nexus_forecast::{OLD, degrees, words};

fn line(code: u32, celsius: f64, age: u64, fahrenheit: bool) -> Option<String> {
    if age > OLD {
        return None;
    }
    let mut out = format!("{} {}", degrees(celsius, fahrenheit), words(code));
    if age >= 60 * 60 {
        out = format!("{out}, {} h ago", age / 3600);
    }
    Some(out)
}

pub fn now() -> Option<String> {
    let fahrenheit = nexus_config::load().settings.weather.fahrenheit;
    let f = nexus_forecast::glance()?;
    line(
        f.code,
        f.temperature,
        nexus_forecast::now().saturating_sub(f.at),
        fahrenheit,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_weather_is_not_shown() {
        assert_eq!(line(3, 27.6, 100, false).as_deref(), Some("28° Cloudy"));
        assert_eq!(
            line(3, 27.6, 7300, true).as_deref(),
            Some("82° Cloudy, 2 h ago")
        );
        assert_eq!(line(3, 27.6, OLD + 1, false), None);
    }
}
