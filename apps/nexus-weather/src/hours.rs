//! The next 24 hours as a line: which value, its scale and its labels.

use nexus_forecast::{Hour, degrees};

pub const NAMES: [&str; 3] = ["Temperature", "Rain", "Wind"];

#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub label: String,
    /// Height on the chart, 0 to 1.
    pub height: f32,
    pub time: String,
    pub code: u32,
    pub day: bool,
}

/// `metric` is 0 temperature, 1 chance of rain, 2 wind (`per` km/h).
pub fn points(hours: &[Hour], metric: usize, fahrenheit: bool, per: f64) -> Vec<Point> {
    let value = |h: &Hour| match metric {
        0 => h.temperature,
        1 => h.chance,
        _ => h.wind * per,
    };
    let (low, high) = hours
        .iter()
        .map(value)
        .fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let (base, top) = match metric {
        0 => (low - 1.0, high + 1.0),
        1 => (0.0, 100.0),
        _ => (0.0, high.max(10.0)),
    };
    hours
        .iter()
        .enumerate()
        .map(|(i, h)| Point {
            label: match metric {
                0 => degrees(h.temperature, fahrenheit),
                1 => format!("{:.0}%", h.chance),
                _ => format!("{:.0}", value(h)),
            },
            height: ((value(h) - base) / (top - base).max(1.0)).clamp(0.0, 1.0) as f32,
            time: match i {
                0 => "Now".into(),
                _ => h.time.get(11..).unwrap_or_default().into(),
            },
            code: h.code,
            day: h.day,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_follow_the_values() {
        let hour = |t: f64| Hour {
            time: "2026-12-24T15:00".into(),
            temperature: t,
            code: 0,
            day: true,
            chance: 50.0,
            wind: 36.0,
            cloud: 0.0,
            rain: 0.0,
        };
        let hours = [hour(10.0), hour(20.0)];
        let p = points(&hours, 0, false, 1.0);
        assert!(p[0].height < 0.2 && p[1].height > 0.8);
        assert_eq!((p[0].time.as_str(), p[1].time.as_str()), ("Now", "15:00"));
        assert_eq!(points(&hours, 1, false, 1.0)[0].height, 0.5);
        assert_eq!(points(&hours, 2, false, 0.5)[0].label, "18");
        assert!(points(&[], 0, false, 1.0).is_empty());
    }
}
