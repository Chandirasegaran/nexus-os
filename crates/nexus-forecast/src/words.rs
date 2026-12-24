//! Words, drawings and degrees for the weather codes.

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

const CLOUD: &str =
    "M7 15a4 4 0 0 1 .3-8 5.500 5.500 0 0 1 10.500 1.500 3.300 3.300 0 0 1-.3 6.500z";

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
            format!(
                "M8 19a4 4 0 0 1 .3-8 5.500 5.500 0 0 1 10.500 1.500 3.300 3.300 0 0 1-.3 6.500z{small}"
            )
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

    #[test]
    fn degrees_are_rounded() {
        assert_eq!(degrees(-0.4, false), "0°");
        assert_eq!(degrees(30.0, true), "86°");
        assert_eq!(words(61), "Rain");
    }
}
