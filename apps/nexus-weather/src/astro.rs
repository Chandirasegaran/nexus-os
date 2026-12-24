//! Where the sun and the moon stand: the short almanac formulas, good to a
//! fraction of a degree, which is far finer than a picture of the sky needs.

/// A body in the sky of one place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    /// Degrees above the horizon.
    pub elevation: f64,
    /// Degrees past the meridian: negative in the east, positive in the west.
    pub hour_angle: f64,
}

/// The sun's place along its path and, for the moon's phase, along the year.
struct Ecliptic {
    longitude: f64,
    latitude: f64,
}

/// Days since noon on 1 January 2000.
fn days(unix: u64) -> f64 {
    unix as f64 / 86_400.0 - 10_957.5
}

fn sun_ecliptic(n: f64) -> Ecliptic {
    let mean = 280.460 + 0.985_647_4 * n;
    let g = (357.528 + 0.985_600_3 * n).to_radians();
    Ecliptic {
        longitude: mean + 1.915 * g.sin() + 0.020 * (2.0 * g).sin(),
        latitude: 0.0,
    }
}

fn moon_ecliptic(n: f64) -> Ecliptic {
    let mean = 218.316 + 13.176_396 * n;
    let anomaly = (134.963 + 13.064_993 * n).to_radians();
    let distance = (93.272 + 13.229_350 * n).to_radians();
    Ecliptic {
        longitude: mean + 6.289 * anomaly.sin(),
        latitude: 5.128 * distance.sin(),
    }
}

fn above(body: &Ecliptic, n: f64, latitude: f64, longitude: f64) -> Position {
    let tilt = 23.439_f64.to_radians();
    let (l, b) = (body.longitude.to_radians(), body.latitude.to_radians());
    let declination = (b.sin() * tilt.cos() + b.cos() * tilt.sin() * l.sin()).asin();
    let ascension = (l.sin() * tilt.cos() - b.tan() * tilt.sin())
        .atan2(l.cos())
        .to_degrees();
    let sidereal = 280.460_618_37 + 360.985_647_366_29 * n;
    let hour_angle = (sidereal + longitude - ascension + 180.0).rem_euclid(360.0) - 180.0;
    let lat = latitude.to_radians();
    let elevation = (lat.sin() * declination.sin()
        + lat.cos() * declination.cos() * hour_angle.to_radians().cos())
    .asin()
    .to_degrees();
    Position {
        elevation,
        hour_angle,
    }
}

pub fn sun(unix: u64, latitude: f64, longitude: f64) -> Position {
    let n = days(unix);
    above(&sun_ecliptic(n), n, latitude, longitude)
}

/// The moon and its phase: 0 new, 0.5 full, towards 1 waning.
pub fn moon(unix: u64, latitude: f64, longitude: f64) -> (Position, f64) {
    let n = days(unix);
    let moon = moon_ecliptic(n);
    let phase = (moon.longitude - sun_ecliptic(n).longitude).rem_euclid(360.0) / 360.0;
    (above(&moon, n, latitude, longitude), phase)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 24 December 2026, 12:00 UTC.
    const NOON: u64 = 1_798_113_600;

    #[test]
    fn the_sun_is_where_it_should_be() {
        // Overhead near the southern tropic at Greenwich noon.
        let high = sun(NOON, -23.4, 0.0);
        assert!(high.elevation > 88.0, "{high:?}");
        // Under the feet half a turn away.
        assert!(sun(NOON, 23.4, 180.0).elevation < -88.0);
        // In the east in the morning.
        assert!(sun(NOON - 4 * 3600, 0.0, 0.0).hour_angle < -50.0);
    }

    #[test]
    fn the_moon_is_full_when_it_should_be() {
        // Full moon of 24 December 2026, 01:28 UTC.
        let (_, phase) = moon(NOON - 38_000, 0.0, 0.0);
        assert!((phase - 0.5).abs() < 0.03, "{phase}");
    }
}
