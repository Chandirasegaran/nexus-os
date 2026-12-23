//! Left, right and case levels that earphones broadcast. Only the two formats
//! with open documentation: Apple's "proximity pairing" message (as described
//! by the furiousMAC continuity research) and the battery field of Google Fast
//! Pair's published specification. Unknown stays unknown.

use serde::Serialize;

pub const APPLE: u16 = 0x004c;
pub const APPLE_VENDOR: u16 = 0x004c;
pub const FAST_PAIR_UUID: &str = "0000fe2c-0000-1000-8000-00805f9b34fb";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
pub struct Level {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
pub struct Parts {
    pub left: Option<Level>,
    pub right: Option<Level>,
    pub case: Option<Level>,
}

impl Parts {
    pub fn is_empty(&self) -> bool {
        self.left.is_none() && self.right.is_none() && self.case.is_none()
    }
}

/// Apple's message (manufacturer data of company 0x004C): the product number
/// and the levels, in steps of ten.
pub fn apple(data: &[u8]) -> Option<(u16, Parts)> {
    // type 0x07, length 0x19, prefix 0x01 (a paired accessory)
    if data.len() < 8 || data[0] != 0x07 || data[1] != 0x19 || data[2] != 0x01 {
        return None;
    }
    let product = u16::from_le_bytes([data[3], data[4]]);
    // Which earbud is sending decides which half is which.
    let flipped = data[5] & 0x20 == 0;
    let (high, low) = (data[6] >> 4, data[6] & 0x0f);
    let (left, right) = if flipped { (high, low) } else { (low, high) };
    let charging = data[7] >> 4;
    let (left_bit, right_bit) = if flipped { (2, 1) } else { (1, 2) };
    let level = |value: u8, bit: u8| {
        (value <= 10).then(|| Level {
            percent: value * 10,
            charging: charging & bit != 0,
        })
    };
    let parts = Parts {
        left: level(left, left_bit),
        right: level(right, right_bit),
        case: level(data[7] & 0x0f, 4),
    };
    Some((product, parts))
}

/// Google Fast Pair service data: version and flags, then fields of
/// `length << 4 | type`; types 3 and 4 carry left, right and case.
pub fn fast_pair(data: &[u8]) -> Option<Parts> {
    // Three bytes alone are a model number, sent while pairing.
    if data.len() <= 3 {
        return None;
    }
    let mut rest = &data[1..];
    while let Some((&header, tail)) = rest.split_first() {
        let length = usize::from(header >> 4);
        let value = tail.get(..length)?;
        if matches!(header & 0x0f, 3 | 4) && length == 3 {
            let level = |b: u8| {
                let percent = b & 0x7f;
                (percent <= 100).then_some(Level {
                    percent,
                    charging: b & 0x80 != 0,
                })
            };
            let parts = Parts {
                left: level(value[0]),
                right: level(value[1]),
                case: level(value[2]),
            };
            return (!parts.is_empty()).then_some(parts);
        }
        rest = &tail[length..];
    }
    None
}

/// Vendor and product of a `Modalias` such as `bluetooth:v004Cp2014d0E2B`.
pub fn modalias(text: &str) -> Option<(u16, u16)> {
    let rest = text
        .strip_prefix("bluetooth:v")
        .or_else(|| text.strip_prefix("usb:v"))?;
    let vendor = u16::from_str_radix(rest.get(..4)?, 16).ok()?;
    let product = u16::from_str_radix(rest.get(4..9)?.strip_prefix('p')?, 16).ok()?;
    Some((vendor, product))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(percent: u8, charging: bool) -> Option<Level> {
        Some(Level { percent, charging })
    }

    #[test]
    fn apple_message_in_both_orientations() {
        let mut data = [0u8; 27];
        data[..8].copy_from_slice(&[0x07, 0x19, 0x01, 0x14, 0x20, 0x20, 0x98, 0x55]);
        let (product, parts) = apple(&data).unwrap();
        assert_eq!(product, 0x2014);
        assert_eq!(parts.left, at(80, true));
        assert_eq!(parts.right, at(90, false));
        assert_eq!(parts.case, at(50, true));
        data[5] = 0x00;
        data[7] = 0x0f;
        let (_, parts) = apple(&data).unwrap();
        assert_eq!(parts.left, at(90, false));
        assert_eq!(parts.right, at(80, false));
        assert_eq!(parts.case, None, "15 means not known");
        assert_eq!(apple(&[0x10, 0x05, 0x01]), None, "another Apple message");
    }

    #[test]
    fn fast_pair_battery_field() {
        // flags, a 4-byte filter, a 1-byte salt, then battery.
        let data = [0x00, 0x40, 1, 2, 3, 4, 0x11, 9, 0x33, 0x80 | 60, 75, 0x7f];
        let parts = fast_pair(&data).unwrap();
        assert_eq!(parts.left, at(60, true));
        assert_eq!(parts.right, at(75, false));
        assert_eq!(parts.case, None);
        assert_eq!(fast_pair(&[1, 2, 3]), None, "model number");
        assert_eq!(fast_pair(&[0x00, 0x40, 1]), None, "cut short");
    }

    #[test]
    fn product_from_modalias() {
        assert_eq!(
            modalias("bluetooth:v004Cp2014d0E2B"),
            Some((0x004c, 0x2014))
        );
        assert_eq!(modalias("nonsense"), None);
    }
}
