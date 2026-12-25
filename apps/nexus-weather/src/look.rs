//! What the sky of a place looks like at a moment: numbers only, so that one
//! sky can fade into another. Every colour of the sky is in this file.

use crate::astro;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb(pub f32, pub f32, pub f32);

const fn hex(v: u32) -> Rgb {
    Rgb(
        ((v >> 16) & 0xff) as f32 / 255.0,
        ((v >> 8) & 0xff) as f32 / 255.0,
        (v & 0xff) as f32 / 255.0,
    )
}

impl Rgb {
    pub fn mix(self, to: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        Rgb(
            self.0 + (to.0 - self.0) * t,
            self.1 + (to.1 - self.1) * t,
            self.2 + (to.2 - self.2) * t,
        )
    }
}

/// Words on the sky.
pub const INK: Rgb = hex(0xFFFFFF);
/// Laid over the side where the words are, this strongly.
pub const SCRIM: Rgb = hex(0x000000);
pub const SCRIM_ALPHA: f32 = 0.52;
/// How much of a moving cloud the words' side takes away: the shade itself is
/// painted on what stands still, under the clouds.
pub const CLOUD_HIDDEN: f32 = 0.7;
/// Most a cloud, a fog band and a flash may cover what is behind them.
#[cfg(test)]
pub const CLOUD_ALPHA: f32 = 0.6;
pub const FOG_ALPHA: f32 = 0.30;
pub const FLASH_ALPHA: f32 = 0.22;
pub const FLASH: Rgb = hex(0xDCE4FF);
pub const FOG: Rgb = hex(0xD5DCE0);
pub const RAIN: Rgb = hex(0xBFD8F2);
pub const SNOW: Rgb = hex(0xFFFFFF);
pub const STAR: Rgb = hex(0xF4F6FF);
pub const SUN: Rgb = hex(0xFFD56A);
pub const SUN_LOW: Rgb = hex(0xFF9A52);
pub const MOON: Rgb = hex(0xE8ECF5);

/// Top and bottom of a sky, and the far hills before it.
#[derive(Clone, Copy)]
struct Tones {
    top: Rgb,
    bottom: Rgb,
    hill: Rgb,
}

const fn tones(top: u32, bottom: u32, hill: u32) -> Tones {
    Tones {
        top: hex(top),
        bottom: hex(bottom),
        hill: hex(hill),
    }
}

const NIGHT: Tones = tones(0x070C1F, 0x24365F, 0x111C36);
const DUSK: Tones = tones(0x2A2F66, 0xD9774F, 0x3B2B4F);
const DAY: Tones = tones(0x1B5CAE, 0x6AAEE0, 0x2C6470);
const GREY_DAY: Tones = tones(0x46586A, 0x8796A3, 0x3D5058);
const GREY_NIGHT: Tones = tones(0x10151F, 0x2C3441, 0x161D27);
const STORM_DAY: Tones = tones(0x222838, 0x545D72, 0x252D3A);
const FOG_DAY: Tones = tones(0x66737E, 0x9CA7AE, 0x626F75);
const SNOW_DAY: Tones = tones(0x56708F, 0xA7BACB, 0x8195A8);

const CLOUD_DAY: Rgb = hex(0xEDF2F8);
const CLOUD_GREY: Rgb = hex(0xC3CDD8);
const CLOUD_STORM: Rgb = hex(0x6B7388);
const CLOUD_NIGHT: Rgb = hex(0x46536F);

impl Tones {
    fn mix(self, to: Tones, t: f32) -> Tones {
        Tones {
            top: self.top.mix(to.top, t),
            bottom: self.bottom.mix(to.bottom, t),
            hill: self.hill.mix(to.hill, t),
        }
    }
}

/// The weather at one moment, as far as the sky shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conditions {
    pub code: u32,
    /// Percent.
    pub cloud: f64,
    /// Millimetres in the hour.
    pub rain: f64,
    /// km/h, and degrees the wind comes from.
    pub wind: f64,
    pub from: f64,
    pub unix: u64,
    pub latitude: f64,
    pub longitude: f64,
}

/// A sky. `x` and `y` of the sun and moon are shares of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Look {
    pub top: Tint,
    pub bottom: Tint,
    pub hill: Tint,
    pub cloud_ink: Tint,
    /// Each from 0 to 1.
    pub cloud: f32,
    pub rain: f32,
    pub snow: f32,
    pub fog: f32,
    pub storm: f32,
    pub stars: f32,
    /// x, y, how visible.
    pub sun: [f32; 3],
    /// How near the sun is to the horizon.
    pub low_sun: f32,
    pub moon: [f32; 3],
    pub phase: f32,
    /// Pixels a second the clouds drift; negative is to the left.
    pub drift: f32,
}

/// A colour with a default, so that a look can start empty.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Tint(pub f32, pub f32, pub f32);

impl From<Rgb> for Tint {
    fn from(c: Rgb) -> Self {
        Tint(c.0, c.1, c.2)
    }
}

impl From<Tint> for Rgb {
    fn from(c: Tint) -> Self {
        Rgb(c.0, c.1, c.2)
    }
}

fn smooth(from: f64, to: f64, v: f64) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    (t * t * (3.0 - 2.0 * t)) as f32
}

/// How hard it rains and snows, 0 to 1.
fn falling(code: u32, mm: f64) -> (f32, f32) {
    let by_code: f32 = match code {
        51..=57 => 0.25,
        61 | 80 | 66 => 0.4,
        63 | 81 => 0.65,
        65 | 82 | 67 => 1.0,
        95..=99 => 0.8,
        71 | 85 => 0.4,
        73 => 0.65,
        75 | 86 => 1.0,
        77 => 0.3,
        _ => 0.0,
    };
    match code {
        71..=77 | 85 | 86 => (0.0, by_code),
        51..=67 | 80..=82 | 95..=99 => (by_code.max((mm / 8.0).min(1.0) as f32), 0.0),
        _ => (0.0, 0.0),
    }
}

fn covered(code: u32, percent: f64) -> f32 {
    let least = match code {
        0 => 0.0,
        1 => 0.2,
        2 => 0.45,
        45 | 48 => 0.6,
        _ => 0.9,
    };
    ((percent / 100.0) as f32).clamp(least, 1.0)
}

/// The sky's colours for the sun's height and the weather.
fn colours(c: &Conditions, sun_up: f64, cloud: f32) -> (Tones, Rgb) {
    let dawn = smooth(-12.0, -1.0, sun_up);
    let day = smooth(1.0, 16.0, sun_up);
    let mut sky = NIGHT.mix(DUSK, dawn).mix(DAY, day);
    let light = smooth(-8.0, 6.0, sun_up);
    let by_light = |night: Tones, lit: Tones| night.mix(lit, light);
    sky = sky.mix(by_light(GREY_NIGHT, GREY_DAY), (cloud - 0.45) * 1.8);
    let mut ink = CLOUD_DAY.mix(CLOUD_GREY, (cloud - 0.5) * 2.0);
    match c.code {
        45 | 48 => sky = sky.mix(by_light(GREY_NIGHT, FOG_DAY), 0.9),
        71..=77 | 85 | 86 => sky = sky.mix(by_light(GREY_NIGHT, SNOW_DAY), 0.85),
        95..=99 => {
            sky = sky.mix(by_light(GREY_NIGHT, STORM_DAY), 0.95);
            ink = CLOUD_STORM;
        }
        _ => {}
    }
    (sky, CLOUD_NIGHT.mix(ink, light))
}

/// Where a body is drawn: the words stand on the left, so its path keeps right.
fn place(at: astro::Position, visible: f32) -> [f32; 3] {
    let x = (0.74 + at.hour_angle / 180.0 * 0.36).clamp(0.58, 0.93) as f32;
    let y = 0.78 - (at.elevation / 75.0).clamp(-0.1, 1.0) as f32 * 0.64;
    [x, y, visible * smooth(-4.0, 1.0, at.elevation)]
}

pub fn look(c: &Conditions) -> Look {
    let sun = astro::sun(c.unix, c.latitude, c.longitude);
    let (moon, phase) = astro::moon(c.unix, c.latitude, c.longitude);
    let cloud = covered(c.code, c.cloud);
    let (rain, snow) = falling(c.code, c.rain);
    let fog = if matches!(c.code, 45 | 48) { 1.0 } else { 0.0 };
    let (sky, cloud_ink) = colours(c, sun.elevation, cloud);
    let clear = 1.0 - ((cloud - 0.4) * 1.8).clamp(0.0, 1.0);
    let dark = 1.0 - smooth(-12.0, -3.0, sun.elevation);
    let east = -(c.from.to_radians().sin()) as f32;
    Look {
        top: sky.top.into(),
        bottom: sky.bottom.into(),
        hill: sky.hill.into(),
        cloud_ink: cloud_ink.into(),
        cloud,
        rain,
        snow,
        fog,
        storm: if matches!(c.code, 95..=99) { 1.0 } else { 0.0 },
        stars: dark * (1.0 - cloud).max(0.0) * (1.0 - fog),
        sun: place(sun, clear * (1.0 - fog * 0.7)),
        low_sun: 1.0 - smooth(3.0, 20.0, sun.elevation),
        moon: place(moon, clear * dark.max(0.25) * (1.0 - fog * 0.7)),
        phase: phase as f32,
        drift: east * (4.0 + c.wind.min(90.0) as f32 * 0.9),
    }
}

/// `t` of the way from one sky to another.
pub fn mix(a: &Look, b: &Look, t: f32) -> Look {
    let t = t.clamp(0.0, 1.0);
    let n = |a: f32, b: f32| a + (b - a) * t;
    let c = |a: Tint, b: Tint| Tint::from(Rgb::from(a).mix(b.into(), t));
    let p = |a: [f32; 3], b: [f32; 3]| [n(a[0], b[0]), n(a[1], b[1]), n(a[2], b[2])];
    Look {
        top: c(a.top, b.top),
        bottom: c(a.bottom, b.bottom),
        hill: c(a.hill, b.hill),
        cloud_ink: c(a.cloud_ink, b.cloud_ink),
        cloud: n(a.cloud, b.cloud),
        rain: n(a.rain, b.rain),
        snow: n(a.snow, b.snow),
        fog: n(a.fog, b.fog),
        storm: n(a.storm, b.storm),
        stars: n(a.stars, b.stars),
        sun: p(a.sun, b.sun),
        low_sun: n(a.low_sun, b.low_sun),
        moon: p(a.moon, b.moon),
        phase: n(a.phase, b.phase),
        drift: n(a.drift, b.drift),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::Color;
    use nexus_ui::status::contrast;

    fn over(under: Rgb, top: Rgb, alpha: f32) -> Rgb {
        under.mix(top, alpha)
    }

    fn color(c: Rgb) -> Color {
        Color::from_rgb(c.0, c.1, c.2)
    }

    #[test]
    fn words_can_be_read_on_every_sky() {
        let codes = [0, 1, 2, 3, 45, 51, 61, 65, 71, 75, 95, 99];
        // A whole day in half hours, at a place where the sun stands high.
        for code in codes {
            for step in 0..48 {
                let sky = look(&Conditions {
                    code,
                    cloud: 50.0,
                    rain: 2.0,
                    wind: 20.0,
                    from: 90.0,
                    unix: 1_798_070_400 + step * 1800,
                    latitude: -23.0,
                    longitude: 0.0,
                });
                for behind in [sky.top, sky.bottom, sky.hill] {
                    // The lightest the picture can be there.
                    // As the sky is painted: the shade lies on what stands
                    // still, and what moves over it is weakened instead.
                    let misted = over(behind.into(), FOG, FOG_ALPHA * sky.fog);
                    let shaded = over(misted, SCRIM, SCRIM_ALPHA);
                    let weak = 1.0 - CLOUD_HIDDEN;
                    let mut c = over(shaded, sky.cloud_ink.into(), CLOUD_ALPHA * weak);
                    c = over(c, FLASH, FLASH_ALPHA * 0.5 * sky.storm);
                    let ratio = contrast(color(INK), color(c));
                    assert!(ratio >= 4.5, "code {code}, step {step}: {ratio}");
                }
            }
        }
    }

    #[test]
    fn day_and_night_differ_and_fade() {
        let at = |unix| Conditions {
            code: 0,
            cloud: 0.0,
            rain: 0.0,
            wind: 10.0,
            from: 90.0,
            unix,
            latitude: -23.0,
            longitude: 0.0,
        };
        let (day, night) = (look(&at(1_798_113_600)), look(&at(1_798_070_400)));
        assert!(day.sun[2] > 0.9 && day.stars == 0.0);
        assert!(night.sun[2] == 0.0 && night.stars > 0.9);
        // A wind from the east blows to the left.
        assert!(day.drift < 0.0);
        assert_eq!(mix(&day, &night, 0.0), day);
        assert_eq!(mix(&day, &night, 1.0).stars, night.stars);
        assert_eq!(falling(73, 0.0), (0.0, 0.65));
    }
}
