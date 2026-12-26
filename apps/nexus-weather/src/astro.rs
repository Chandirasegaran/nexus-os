//! Where the sun stands: the short almanac formula, good to a fraction of a
//! degree, which is far finer than the colours of a sky need.

/// Days since noon on 1 January 2000.
fn days(unix: u64) -> f64 {
    unix as f64 / 86_400.0 - 10_957.5
}

/// Degrees the sun is above the horizon.
pub fn sun(unix: u64, latitude: f64, longitude: f64) -> f64 {
    let n = days(unix);
    let g = (357.528 + 0.985_600_3 * n).to_radians();
    let along = 280.460 + 0.985_647_4 * n + 1.915 * g.sin() + 0.020 * (2.0 * g).sin();
    let (l, tilt) = (along.to_radians(), 23.439_f64.to_radians());
    let declination = (tilt.sin() * l.sin()).asin();
    let ascension = (l.sin() * tilt.cos()).atan2(l.cos()).to_degrees();
    let sidereal = 280.460_618_37 + 360.985_647_366_29 * n;
    let past_noon = (sidereal + longitude - ascension).to_radians();
    let lat = latitude.to_radians();
    (lat.sin() * declination.sin() + lat.cos() * declination.cos() * past_noon.cos())
        .asin()
        .to_degrees()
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
        assert!(high > 88.0, "{high}");
        // Under the feet half a turn away.
        assert!(sun(NOON, 23.4, 180.0) < -88.0);
        // Four hours before, 60 degrees lower on the equator's side.
        let morning = sun(NOON - 4 * 3600, 0.0, 0.0);
        assert!((25.0..30.0).contains(&morning), "{morning}");
    }
}
