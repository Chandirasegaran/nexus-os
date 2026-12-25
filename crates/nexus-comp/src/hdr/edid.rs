//! What a monitor's EDID says about colour: HDR (CTA-861), BT.2020, bit
//! depth, luminance and primaries. Pure; a broken EDID never panics.

/// Chromaticity of red, green, blue and white, as x and y.
pub type Chroma = [[f32; 2]; 4];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Colour {
    /// The SMPTE ST 2084 (PQ) curve.
    pub pq: bool,
    /// Takes BT.2020 RGB.
    pub bt2020: bool,
    /// Static metadata type 1, the only one the kernel sends.
    pub metadata: bool,
    /// Ten or more bits for each colour.
    pub deep: bool,
    /// Brightest the monitor wants to be sent, in nits.
    pub max_nits: Option<u16>,
    /// The same averaged over a whole picture.
    pub max_average_nits: Option<u16>,
    /// Darkest, in nits.
    pub min_nits: Option<f32>,
    pub chroma: Option<Chroma>,
}

const HEADER: [u8; 8] = [0, 255, 255, 255, 255, 255, 255, 0];

/// Read everything about colour from a whole EDID, all its blocks.
pub fn parse(edid: &[u8]) -> Colour {
    let mut out = Colour::default();
    if edid.len() < 128 || edid[..8] != HEADER {
        return out;
    }
    // Byte 20: digital input, and from EDID 1.4 its bits per colour.
    let (version, revision, input) = (edid[18], edid[19], edid[20]);
    if version == 1 && revision >= 4 && input & 0x80 != 0 {
        out.deep = matches!((input >> 4) & 7, 3..=6);
    }
    out.chroma = chroma(edid);
    for block in edid[128..].as_chunks::<128>().0 {
        if block[0] == 0x02 {
            cta(block, &mut out);
        }
    }
    out
}

/// The primaries of the base block, ten bits each.
fn chroma(edid: &[u8]) -> Option<Chroma> {
    let low = [edid[25], edid[26]];
    let at = |high: usize, byte: usize, shift: u32| {
        let v = (u16::from(edid[high]) << 2) | u16::from((low[byte] >> shift) & 3);
        f32::from(v) / 1024.0
    };
    let c = [
        [at(27, 0, 6), at(28, 0, 4)],
        [at(29, 0, 2), at(30, 0, 0)],
        [at(31, 1, 6), at(32, 1, 4)],
        [at(33, 1, 2), at(34, 1, 0)],
    ];
    // Zeros or nonsense: say nothing.
    c.iter()
        .all(|[x, y]| *x > 0.0 && *y > 0.0 && x + y <= 1.0)
        .then_some(c)
}

/// The data blocks of one CTA-861 extension.
fn cta(block: &[u8; 128], out: &mut Colour) {
    // Byte 2: where the timings start, so where the data blocks end.
    let end = usize::from(block[2]).min(127);
    let mut at = 4;
    while at < end {
        let (tag, len) = (block[at] >> 5, usize::from(block[at] & 31));
        let Some(data) = block
            .get(at + 1..at + 1 + len)
            .filter(|_| at + 1 + len <= end)
        else {
            return;
        };
        match (tag, data) {
            // HDMI vendor block (OUI 00-0C-03): deep colour flags.
            (3, [0x03, 0x0C, 0x00, _, _, flags, ..]) => out.deep |= flags & 0x30 != 0,
            (7, [0x05, colorimetry, ..]) => out.bt2020 |= colorimetry & 0x80 != 0,
            (7, [0x06, eotf, descriptors, rest @ ..]) => {
                out.pq |= eotf & 0x04 != 0;
                out.metadata |= descriptors & 0x01 != 0;
                let nits = |code: u8| 50.0 * 2f32.powf(f32::from(code) / 32.0);
                let max = rest.first().filter(|c| **c != 0).map(|c| nits(*c));
                out.max_nits = max.map(|n| n.min(10_000.0).round() as u16);
                out.max_average_nits = rest
                    .get(1)
                    .filter(|c| **c != 0)
                    .map(|c| nits(*c).min(10_000.0).round() as u16);
                out.min_nits = max
                    .zip(rest.get(2))
                    .map(|(max, c)| max * (f32::from(*c) / 255.0).powi(2) / 100.0);
            }
            _ => {}
        }
        at += 1 + len;
    }
}

/// Why this monitor cannot show HDR, or `None` if it can. In the words shown in
/// Settings.
pub fn monitor_refusal(c: &Colour) -> Option<&'static str> {
    if !c.pq || !c.metadata {
        Some("This monitor does not report HDR.")
    } else if !c.bt2020 {
        Some("This monitor does not report the wide colours HDR needs.")
    } else {
        None
    }
}

/// What the graphics card offers for one monitor.
#[derive(Debug, Clone, Copy, Default)]
pub struct Card {
    /// The connector has `HDR_OUTPUT_METADATA`.
    pub metadata: bool,
    /// The connector has `Colorspace` with a BT.2020 RGB value.
    pub colorspace: bool,
    /// Highest value of `max bpc`, 0 without it.
    pub max_bpc: u64,
    /// The plane takes a 10-bit picture.
    pub ten_bit: bool,
    /// The renderer can draw into a half-float picture.
    pub float_target: bool,
}

/// Why HDR cannot be offered, or `None` if it can.
pub fn refusal(monitor: &Colour, card: &Card) -> Option<&'static str> {
    monitor_refusal(monitor).or_else(|| {
        if !card.metadata || !card.colorspace || card.max_bpc < 10 {
            Some("The graphics driver cannot send HDR to this monitor.")
        } else if !card.ten_bit || !card.float_target {
            Some("The graphics chip cannot draw in HDR.")
        } else {
            None
        }
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A base block and one CTA block holding `data` blocks.
    pub fn edid(data: &[&[u8]]) -> Vec<u8> {
        let mut e = vec![0u8; 256];
        e[..8].copy_from_slice(&HEADER);
        (e[18], e[19], e[20]) = (1, 4, 0xB0);
        // BT.709 primaries and D65, as ten-bit numbers.
        e[25..35].copy_from_slice(&[0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54]);
        e[126] = 1;
        (e[128], e[129]) = (2, 3);
        let mut at = 132;
        for d in data {
            e[at..at + d.len()].copy_from_slice(d);
            at += d.len();
        }
        e[130] = (at - 128) as u8;
        e
    }

    /// Colorimetry BT.2020 RGB, then HDR static metadata with PQ and three
    /// luminance values.
    pub const HDR: [&[u8]; 2] = [
        &[0xE3, 0x05, 0xC0, 0x00],
        &[0xE6, 0x06, 0x05, 0x01, 96, 64, 50],
    ];

    #[test]
    fn an_hdr_monitor_is_read() {
        let c = parse(&edid(&HDR));
        assert!(c.pq && c.bt2020 && c.metadata && c.deep);
        assert_eq!(c.max_nits, Some(400));
        assert_eq!(c.max_average_nits, Some(200));
        assert!((c.min_nits.unwrap() - 400.0 * (50.0f32 / 255.0).powi(2) / 100.0).abs() < 1e-4);
        let [r, _, _, w] = c.chroma.unwrap();
        assert!(
            (r[0] - 0.64).abs() < 0.002 && (r[1] - 0.33).abs() < 0.002,
            "{r:?}"
        );
        assert!(
            (w[0] - 0.3127).abs() < 0.002 && (w[1] - 0.329).abs() < 0.002,
            "{w:?}"
        );
        assert_eq!(monitor_refusal(&c), None);
    }

    #[test]
    fn luminance_may_be_missing() {
        let c = parse(&edid(&[HDR[0], &[0xE3, 0x06, 0x05, 0x01]]));
        assert!(c.pq && c.metadata);
        assert_eq!((c.max_nits, c.min_nits), (None, None));
    }

    #[test]
    fn an_sdr_monitor_says_why() {
        let c = parse(&edid(&[]));
        assert!(!c.pq && !c.bt2020);
        assert!(monitor_refusal(&c).unwrap().contains("HDR"));
        let c = parse(&edid(&HDR[1..]));
        assert!(monitor_refusal(&c).unwrap().contains("wide colours"));
    }

    #[test]
    fn hdmi_deep_colour() {
        let mut e = edid(&[&[0x66, 0x03, 0x0C, 0x00, 0x10, 0x00, 0x10]]);
        e[20] = 0x80;
        assert!(parse(&e).deep);
        e[138] = 0;
        assert!(!parse(&e).deep);
    }

    #[test]
    fn broken_edids_do_not_panic() {
        let good = edid(&HDR);
        for len in 0..good.len() {
            parse(&good[..len]);
        }
        // Every byte set to every extreme value.
        for at in 0..good.len() {
            for v in [0, 1, 0x1F, 0x7F, 0xE0, 0xFF] {
                let mut e = good.clone();
                e[at] = v;
                parse(&e);
            }
        }
        // A data block that runs past the end of its collection.
        let mut e = edid(&HDR);
        e[130] = 6;
        assert!(!parse(&e).pq);
        parse(&[0xFF; 384]);
        parse(&[]);
    }

    #[test]
    fn the_card_must_play_along() {
        let monitor = parse(&edid(&HDR));
        let card = Card {
            metadata: true,
            colorspace: true,
            max_bpc: 12,
            ten_bit: true,
            float_target: true,
        };
        assert_eq!(refusal(&monitor, &card), None);
        for card in [
            Card {
                metadata: false,
                ..card
            },
            Card {
                colorspace: false,
                ..card
            },
            Card { max_bpc: 8, ..card },
        ] {
            assert!(refusal(&monitor, &card).unwrap().contains("driver"));
        }
        for card in [
            Card {
                ten_bit: false,
                ..card
            },
            Card {
                float_target: false,
                ..card
            },
        ] {
            assert!(refusal(&monitor, &card).unwrap().contains("chip"));
        }
    }
}
