//! Numbers as people read them.

use chrono::{DateTime, NaiveDate, NaiveDateTime};

/// Id, name and how many of it make one km/h.
pub const WINDS: [(&str, &str, f64); 4] = [
    ("kmh", "km/h", 1.0),
    ("mph", "mph", 0.621_371),
    ("ms", "m/s", 0.277_778),
    ("kn", "knots", 0.539_957),
];

pub fn wind_unit(id: &str) -> (&'static str, &'static str, f64) {
    WINDS.into_iter().find(|w| w.0 == id).unwrap_or(WINDS[0])
}

/// The quarter the wind comes from.
pub fn compass(from: f64) -> &'static str {
    const NAMES: [&str; 8] = [
        "north",
        "north-east",
        "east",
        "south-east",
        "south",
        "south-west",
        "west",
        "north-west",
    ];
    NAMES[((from + 22.5) / 45.0) as usize % 8]
}

pub fn rainfall(mm: f64, inches: bool) -> String {
    if inches {
        format!("{:.2} in", mm / 25.4)
    } else {
        format!("{mm:.1} mm")
    }
}

pub fn uv_words(uv: f64) -> &'static str {
    match uv.round() as i64 {
        ..=2 => "Low",
        3..=5 => "Moderate",
        6..=7 => "High",
        8..=10 => "Very high",
        _ => "Extreme",
    }
}

pub fn age(seconds: u64) -> String {
    match seconds / 60 {
        0 => "just now".into(),
        m @ 1..120 => format!("{m} min ago"),
        m => format!("{} h ago", m / 60),
    }
}

/// `Today`, then `Fri 25`. A date that cannot be read is shown as it is.
pub fn day_name(index: usize, date: &str) -> String {
    if index == 0 {
        return "Today".into();
    }
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_or_else(|_| date.into(), |d| d.format("%a %-d").to_string())
}

/// The moment a place's own `2026-12-24T15:00` stands for.
pub fn unix_of(local: &str, offset: i32) -> Option<u64> {
    let wall = NaiveDateTime::parse_from_str(local, "%Y-%m-%dT%H:%M").ok()?;
    u64::try_from(wall.and_utc().timestamp() - i64::from(offset)).ok()
}

/// The place's clock at a moment: `15:42`.
pub fn clock(unix: u64, offset: i32) -> String {
    let wall = i64::try_from(unix).unwrap_or(0) + i64::from(offset);
    DateTime::from_timestamp(wall, 0).map_or_else(String::new, |d| d.format("%H:%M").to_string())
}

/// The part of a place's name before the first comma.
pub fn short(name: &str) -> &str {
    name.split(',').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_well() {
        assert_eq!(compass(350.0), "north");
        assert_eq!(compass(90.0), "east");
        assert_eq!(rainfall(25.4, true), "1.00 in");
        assert_eq!(age(30), "just now");
        assert_eq!(age(3 * 3600), "3 h ago");
        assert_eq!(day_name(1, "2026-12-25"), "Fri 25");
        assert_eq!(wind_unit("").1, "km/h");
        let t = unix_of("2026-12-24T17:30", 19_800).expect("a time");
        assert_eq!(t, 1_798_113_600);
        assert_eq!(clock(t, 19_800), "17:30");
        assert_eq!(short("Chennai, India"), "Chennai");
    }
}
