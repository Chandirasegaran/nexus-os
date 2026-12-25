//! The colour maths of HDR, on the CPU. The shaders in `shaders.rs` do the
//! same and are tested against this.
//!
//! An HDR screen is composed in linear light with BT.2020 primaries, where 1.0
//! is SDR white: the brightness the user chose for normal apps.

pub type Mat = [[f32; 3]; 3];

/// Nits of the PQ curve's 1.0.
pub const PQ_PEAK: f32 = 10_000.0;
/// Nits of 1.0 in Windows scRGB content.
pub const SCRGB_UNIT: f32 = 80.0;
/// SDR brightness: lowest, highest and first value of the slider.
pub const SDR_NITS: (u32, u32, u32) = (80, 480, 203);
#[cfg(test)]
/// Below this, screenshots of HDR content keep colours as they are.
const KNEE: f32 = 0.75;

/// How pixel values are turned into light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tf {
    #[default]
    Srgb,
    Gamma22,
    Pq,
    /// Linear light where 1.0 is the content's white, such as a terminal that
    /// blends in linear light.
    ExtLinear,
    /// Windows scRGB: linear light where 1.0 is 80 nits.
    ScRgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Primaries {
    #[default]
    Srgb,
    Bt2020,
    DisplayP3,
}

/// What a surface's pixels mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Source {
    pub tf: Tf,
    pub primaries: Primaries,
    /// The pixels are YUV, which the driver turns into RGB on its own; see
    /// [`yuv_fix`].
    pub yuv: bool,
}

/// What a monitor in SDR really does with a pixel, so that turning HDR on
/// leaves dark shades as they were. sRGB content gets it too, as under GNOME
/// and KDE: the sRGB curve itself would lift the shadows.
pub const SDR_GAMMA: f32 = 2.2;

pub fn sdr_decode(v: f32) -> f32 {
    v.max(0.0).powf(SDR_GAMMA)
}

#[cfg(test)]
pub fn sdr_encode(v: f32) -> f32 {
    v.clamp(0.0, 1.0).powf(1.0 / SDR_GAMMA)
}

pub const PQ_M1: f32 = 2610.0 / 16384.0;
pub const PQ_M2: f32 = 2523.0 / 4096.0 * 128.0;
pub const PQ_C1: f32 = 3424.0 / 4096.0;
pub const PQ_C2: f32 = 2413.0 / 4096.0 * 32.0;
pub const PQ_C3: f32 = 2392.0 / 4096.0 * 32.0;

/// SMPTE ST 2084: signal to light, 1.0 being 10 000 nits.
pub fn pq_decode(v: f32) -> f32 {
    let p = v.clamp(0.0, 1.0).powf(1.0 / PQ_M2);
    ((p - PQ_C1).max(0.0) / (PQ_C2 - PQ_C3 * p)).powf(1.0 / PQ_M1)
}

#[cfg(test)]
/// Light to PQ signal, 1.0 being 10 000 nits.
pub fn pq_encode(l: f32) -> f32 {
    let p = l.clamp(0.0, 1.0).powf(PQ_M1);
    ((PQ_C1 + PQ_C2 * p) / (1.0 + PQ_C3 * p)).powf(PQ_M2)
}

impl Primaries {
    /// Red, green, blue and white as x and y.
    pub const fn chroma(self) -> [[f32; 2]; 4] {
        const D65: [f32; 2] = [0.3127, 0.3290];
        match self {
            Self::Srgb => [[0.640, 0.330], [0.300, 0.600], [0.150, 0.060], D65],
            Self::Bt2020 => [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046], D65],
            Self::DisplayP3 => [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060], D65],
        }
    }
}

pub fn mul(m: &Mat, v: [f32; 3]) -> [f32; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

fn matmul(a: &Mat, b: &Mat) -> Mat {
    let mut out = [[0.0; 3]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    out
}

fn inverse(m: &Mat) -> Mat {
    let cofactor = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let det: f32 = (0..3).map(|c| m[0][c] * cofactor(0, c)).sum();
    let mut out = [[0.0; 3]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            *cell = cofactor(c, r) / det;
        }
    }
    out
}

/// Linear RGB of these primaries to CIE XYZ.
fn to_xyz(p: Primaries) -> Mat {
    let [r, g, b, w] = p.chroma();
    let xyz = |[x, y]: [f32; 2]| [x / y, 1.0, (1.0 - x - y) / y];
    let (r, g, b, w) = (xyz(r), xyz(g), xyz(b), xyz(w));
    let m = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    // Scale each primary so that equal parts make white.
    let s = mul(&inverse(&m), w);
    m.map(|row| [row[0] * s[0], row[1] * s[1], row[2] * s[2]])
}

/// Linear light from one set of primaries to another (all have D65 white).
pub fn gamut(from: Primaries, to: Primaries) -> Mat {
    matmul(&inverse(&to_xyz(to)), &to_xyz(from))
}

/// Red and blue weights of the luma of BT.601, BT.709 and BT.2020.
const BT601: (f32, f32) = (0.299, 0.114);
const BT709: (f32, f32) = (0.2126, 0.0722);
const BT2020: (f32, f32) = (0.2627, 0.0593);

/// Luma and chroma differences to RGB.
pub fn from_yuv((kr, kb): (f32, f32)) -> Mat {
    let kg = 1.0 - kr - kb;
    let (r, b) = (2.0 * (1.0 - kr), 2.0 * (1.0 - kb));
    [
        [1.0, 0.0, r],
        [1.0, -b * kb / kg, -r * kr / kg],
        [1.0, b, 0.0],
    ]
}

/// The driver turns every YUV buffer into RGB as if it were BT.601, which is
/// wrong for HDR video. Both conversions are straight lines through the same
/// points of the limited range, so one matrix puts it right.
pub fn yuv_fix(primaries: Primaries) -> Mat {
    let right = match primaries {
        Primaries::Bt2020 => BT2020,
        Primaries::Srgb | Primaries::DisplayP3 => BT709,
    };
    matmul(&from_yuv(right), &inverse(&from_yuv(BT601)))
}

impl Source {
    /// What the decoded value is multiplied by on a screen whose SDR white is
    /// `sdr` nits. SDR content follows the slider; HDR content is absolute.
    pub fn gain(self, sdr: f32) -> f32 {
        match self.tf {
            Tf::Srgb | Tf::Gamma22 | Tf::ExtLinear => 1.0,
            Tf::Pq => PQ_PEAK / sdr,
            Tf::ScRgb => SCRGB_UNIT / sdr,
        }
    }

    /// What to multiply the driver's RGB by, before the curve.
    pub fn yuv_matrix(self) -> Mat {
        if self.yuv {
            yuv_fix(self.primaries)
        } else {
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        }
    }

    fn curve(self, v: f32) -> f32 {
        match self.tf {
            Tf::Srgb | Tf::Gamma22 => sdr_decode(v),
            Tf::Pq => pq_decode(v),
            Tf::ExtLinear | Tf::ScRgb => v,
        }
    }

    /// An encoded colour as the screen's linear light.
    pub fn decode(self, sdr: f32, rgb: [f32; 3]) -> [f32; 3] {
        let gain = self.gain(sdr);
        mul(
            &gamut(self.primaries, Primaries::Bt2020),
            mul(&self.yuv_matrix(), rgb).map(|v| self.curve(v) * gain),
        )
    }
}

#[cfg(test)]
/// The screen's linear light as the PQ signal the monitor gets.
pub fn to_monitor(sdr: f32, linear: [f32; 3]) -> [f32; 3] {
    linear.map(|v| pq_encode(v.max(0.0) * sdr / PQ_PEAK))
}

#[cfg(test)]
/// Bring `x` (1.0 = SDR white) into 0..=1. With no HDR content (`peak` 1) SDR
/// colours pass through untouched; otherwise everything above the knee is
/// bent so that `peak` lands on 1.
pub fn roll_off(x: f32, peak: f32) -> f32 {
    if peak <= 1.0 {
        return x.min(1.0);
    }
    if x <= KNEE {
        return x;
    }
    let (d, range, span) = (x.min(peak) - KNEE, 1.0 - KNEE, peak - KNEE);
    KNEE + d / (1.0 + d * (1.0 / range - 1.0 / span))
}

#[cfg(test)]
/// The screen's linear light as an sRGB picture, for screenshots and sharing.
/// The curve is applied to the brightest channel, so hues stay.
pub fn tone_map(linear: [f32; 3], peak: f32) -> [f32; 3] {
    let rgb = mul(&gamut(Primaries::Bt2020, Primaries::Srgb), linear).map(|v| v.max(0.0));
    let top = rgb[0].max(rgb[1]).max(rgb[2]);
    let k = if top > 0.0 {
        roll_off(top, peak) / top
    } else {
        0.0
    };
    rgb.map(|v| sdr_encode(v * k))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32, within: f32) {
        assert!((a - b).abs() <= within, "{a} is not {b}");
    }

    #[test]
    fn sdr_shades_are_as_bright_as_without_hdr() {
        // Dark grey 20 on a gamma 2.2 monitor whose white is 203 nits.
        let nits = Source::default().decode(203.0, [20.0 / 255.0; 3])[0] * 203.0;
        near(nits, 203.0 * (20.0f32 / 255.0).powf(2.2), 0.01);
        for i in 0..=255 {
            let v = i as f32 / 255.0;
            near(sdr_encode(sdr_decode(v)), v, 1e-5);
        }
    }

    #[test]
    fn yuv_video_gets_its_own_matrix() {
        for (primaries, weights) in [(Primaries::Bt2020, BT2020), (Primaries::Srgb, BT709)] {
            for rgb in [[0.6, 0.45, 0.3], [0.1, 0.7, 0.2], [0.5, 0.5, 0.5]] {
                // As the video holds it, and as the driver reads it.
                let yuv = mul(&inverse(&from_yuv(weights)), rgb);
                let driver = mul(&from_yuv(BT601), yuv);
                let video = Source {
                    tf: Tf::Pq,
                    primaries,
                    yuv: true,
                };
                let right = Source {
                    yuv: false,
                    ..video
                };
                for (a, b) in video
                    .decode(203.0, driver)
                    .iter()
                    .zip(right.decode(203.0, rgb))
                {
                    near(*a, b, b * 0.001 + 1e-4);
                }
            }
        }
    }

    #[test]
    fn pq_curve() {
        // Values of SMPTE ST 2084.
        for (nits, signal) in [
            (0.0, 0.0),
            (100.0, 0.508_078),
            (203.0, 0.580_689),
            (1000.0, 0.751_827),
            (10_000.0, 1.0),
        ] {
            near(pq_encode(nits / PQ_PEAK), signal, 2e-4);
            near(pq_decode(signal) * PQ_PEAK, nits, nits * 0.002 + 0.01);
        }
    }

    #[test]
    fn bt2020_matrices() {
        // ITU-R BT.2087 and its inverse.
        let there = [
            [0.627_404, 0.329_283, 0.043_313],
            [0.069_097, 0.919_540, 0.011_362],
            [0.016_391, 0.088_013, 0.895_595],
        ];
        let back = [
            [1.660_491, -0.587_641, -0.072_850],
            [-0.124_550, 1.132_9, -0.008_349],
            [-0.018_151, -0.100_579, 1.118_73],
        ];
        let a = gamut(Primaries::Srgb, Primaries::Bt2020);
        let b = gamut(Primaries::Bt2020, Primaries::Srgb);
        for r in 0..3 {
            for c in 0..3 {
                near(a[r][c], there[r][c], 2e-4);
                near(b[r][c], back[r][c], 2e-4);
            }
        }
    }

    #[test]
    fn white_stays_white_at_the_chosen_brightness() {
        let linear = Source::default().decode(203.0, [1.0; 3]);
        for v in linear {
            near(v, 1.0, 1e-5);
        }
        for v in to_monitor(203.0, linear) {
            near(v, 0.580_689, 2e-4);
        }
        for v in to_monitor(400.0, linear) {
            near(v, pq_encode(0.04), 1e-4);
        }
    }

    #[test]
    fn pq_content_is_absolute() {
        let pq = Source {
            tf: Tf::Pq,
            primaries: Primaries::Bt2020,
            yuv: false,
        };
        let v = pq_encode(0.1);
        for sdr in [80.0, 203.0, 480.0] {
            for o in to_monitor(sdr, pq.decode(sdr, [v; 3])) {
                near(o, v, 1e-4);
            }
        }
        let linear = Source {
            tf: Tf::ExtLinear,
            primaries: Primaries::Srgb,
            yuv: false,
        };
        // The content's own white follows the slider.
        for v in linear.decode(160.0, [1.0; 3]) {
            near(v, 1.0, 1e-4);
        }
        let scrgb = Source {
            tf: Tf::ScRgb,
            primaries: Primaries::Srgb,
            yuv: false,
        };
        for v in scrgb.decode(160.0, [2.0; 3]) {
            near(v, 1.0, 1e-4);
        }
    }

    #[test]
    fn screenshots_of_sdr_are_unchanged() {
        for i in 0..=255 {
            let v = i as f32 / 255.0;
            let linear = Source::default().decode(203.0, [v, 1.0 - v, 0.3]);
            let out = tone_map(linear, 1.0);
            for (o, want) in out.iter().zip([v, 1.0 - v, 0.3]) {
                near(*o * 255.0, want * 255.0, 0.3);
            }
        }
    }

    #[test]
    fn highlights_roll_off() {
        let peak = 1000.0 / 203.0;
        near(roll_off(0.5, peak), 0.5, 0.0);
        near(roll_off(peak, peak), 1.0, 1e-5);
        near(roll_off(50.0, peak), 1.0, 1e-5);
        let mut last = 0.0;
        for i in 0..600 {
            let y = roll_off(i as f32 * 0.01, peak);
            assert!(y >= last && y <= 1.0, "{i}: {y} after {last}");
            last = y;
        }
        // No jump where HDR content appears.
        near(roll_off(0.9, 1.000_01), 0.9, 1e-4);
        assert!(tone_map([4.0, 4.0, 4.0], peak)[0] > tone_map([1.0; 3], peak)[0]);
    }
}
