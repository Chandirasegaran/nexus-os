//! What the sky of a place looks like at a moment. Every colour of the sky is in this file.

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
    pub unix: u64,
    pub latitude: f64,
    pub longitude: f64,
}

/// The colours of a sky.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Look {
    pub top: Tint,
    pub bottom: Tint,
    pub hill: Tint,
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
fn colours(c: &Conditions, sun_up: f64, cloud: f32) -> Tones {
    let dawn = smooth(-12.0, -1.0, sun_up);
    let day = smooth(1.0, 16.0, sun_up);
    let mut sky = NIGHT.mix(DUSK, dawn).mix(DAY, day);
    let light = smooth(-8.0, 6.0, sun_up);
    let by_light = |night: Tones, lit: Tones| night.mix(lit, light);
    sky = sky.mix(by_light(GREY_NIGHT, GREY_DAY), (cloud - 0.45) * 1.8);
    match c.code {
        45 | 48 => sky = sky.mix(by_light(GREY_NIGHT, FOG_DAY), 0.9),
        71..=77 | 85 | 86 => sky = sky.mix(by_light(GREY_NIGHT, SNOW_DAY), 0.85),
        95..=99 => sky = sky.mix(by_light(GREY_NIGHT, STORM_DAY), 0.95),
        _ => {}
    }
    sky
}

pub fn look(c: &Conditions) -> Look {
    let up = astro::sun(c.unix, c.latitude, c.longitude);
    let sky = colours(c, up, covered(c.code, c.cloud));
    Look {
        top: sky.top.into(),
        bottom: sky.bottom.into(),
        hill: sky.hill.into(),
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
                    unix: 1_798_070_400 + step * 1800,
                    latitude: -23.0,
                    longitude: 0.0,
                });
                for behind in [sky.top, sky.bottom, sky.hill] {
                    let c = over(behind.into(), SCRIM, SCRIM_ALPHA);
                    let ratio = contrast(color(INK), color(c));
                    assert!(ratio >= 4.5, "code {code}, step {step}: {ratio}");
                }
            }
        }
    }

    #[test]
    fn day_and_night_differ() {
        let at = |unix| {
            look(&Conditions {
                code: 0,
                cloud: 0.0,
                unix,
                latitude: -23.0,
                longitude: 0.0,
            })
        };
        let (day, night) = (at(1_798_113_600), at(1_798_070_400));
        let light = |l: Look| l.top.0 + l.top.1 + l.top.2;
        assert!(light(day) > 3.0 * light(night), "{day:?} {night:?}");
    }
}
