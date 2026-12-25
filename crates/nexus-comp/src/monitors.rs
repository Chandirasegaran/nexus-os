//! Which connected monitors are lit, which copy another, and what a monitor
//! says about itself. Pure, so it is tested without a graphics card.

use nexus_ipc::{Mode, OutputSetting};
use smithay::utils::Transform;
use std::collections::BTreeMap;

/// Parse `"normal"`, `"90"`, `"180"`, or `"270"`.
pub fn parse_transform(name: &str) -> Option<Transform> {
    match name {
        "normal" => Some(Transform::Normal),
        "90" => Some(Transform::_90),
        "180" => Some(Transform::_180),
        "270" => Some(Transform::_270),
        _ => None,
    }
}

pub fn transform_name(transform: Transform) -> &'static str {
    match transform {
        Transform::_90 => "90",
        Transform::_180 => "180",
        Transform::_270 => "270",
        _ => "normal",
    }
}

/// What the screens were last asked to do, by connector name.
pub type Wanted = BTreeMap<String, OutputSetting>;

/// A connected monitor, lit or not.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Info {
    pub name: String,
    pub make: String,
    pub model: String,
    pub serial: String,
    pub modes: Vec<Mode>,
    pub mode: Option<Mode>,
    /// What it says about colour.
    pub colour: crate::hdr::edid::Colour,
    /// Why it cannot show HDR, if it cannot.
    pub hdr_refusal: Option<&'static str>,
}

/// What one connected monitor is to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Role {
    /// Part of the desktop.
    Desktop,
    /// Shows a copy of this connector.
    Mirror(String),
    Off,
}

/// The role of each of `connected`. A copy of a monitor that is missing, off
/// or itself a copy shows the desktop; and if nothing would show the desktop,
/// everything does: the screens are never all left dark.
pub fn roles(connected: &[String], wanted: &Wanted) -> Vec<Role> {
    let setting = |name: &str| wanted.get(name);
    let desktop = |name: &str| {
        connected.iter().any(|c| c == name)
            && setting(name).is_none_or(|s| s.enabled && s.mirror_of.is_none())
    };
    let roles: Vec<Role> = connected
        .iter()
        .map(|name| match setting(name) {
            Some(s) if !s.enabled => Role::Off,
            Some(OutputSetting {
                mirror_of: Some(of),
                ..
            }) if of != name && desktop(of) => Role::Mirror(of.clone()),
            _ => Role::Desktop,
        })
        .collect();
    if roles.contains(&Role::Desktop) {
        roles
    } else {
        vec![Role::Desktop; connected.len()]
    }
}

/// Make, product name and serial number from a monitor's EDID block.
pub fn edid_identity(edid: &[u8]) -> (String, String, String) {
    let mut out = (String::new(), String::new(), String::new());
    if edid.len() < 128 || edid[..8] != [0, 255, 255, 255, 255, 255, 255, 0] {
        return out;
    }
    let id = u16::from_be_bytes([edid[8], edid[9]]);
    out.0 = [10, 5, 0]
        .iter()
        .map(|shift| ((id >> shift) & 31) as u8)
        .filter(|c| (1..=26).contains(c))
        .map(|c| char::from(b'A' + c - 1))
        .collect();
    out.1 = format!("{:04X}", u16::from_le_bytes([edid[10], edid[11]]));
    let serial = u32::from_le_bytes([edid[12], edid[13], edid[14], edid[15]]);
    if serial != 0 {
        out.2 = serial.to_string();
    }
    for block in edid[54..126].as_chunks::<18>().0 {
        if block[..3] != [0, 0, 0] {
            continue;
        }
        let text: String = block[5..]
            .iter()
            .take_while(|c| **c != b'\n' && **c != 0)
            .filter(|c| c.is_ascii_graphic() || **c == b' ')
            .map(|c| char::from(*c))
            .collect();
        let text = text.trim().to_owned();
        match block[3] {
            0xFC if !text.is_empty() => out.1 = text,
            0xFF if !text.is_empty() => out.2 = text,
            _ => {}
        }
    }
    out
}

/// The white point of a colour temperature as red, green and blue factors,
/// 1.0 at 6500 K (after Tanner Helland's fit of the black body curve).
pub fn white_point(kelvin: u32) -> [f32; 3] {
    let raw = |k: f32| {
        let t = k / 100.0;
        let green = 99.470_8 * t.ln() - 161.119_57;
        let blue = if t <= 19.0 {
            0.0
        } else {
            138.517_73 * (t - 10.0).ln() - 305.044_8
        };
        [255.0, green.clamp(0.0, 255.0), blue.clamp(0.0, 255.0)]
    };
    let [r, g, b] = raw(kelvin.clamp(1000, 6500) as f32);
    let [wr, wg, wb] = raw(6500.0);
    [r / wr, g / wg, b / wb].map(|c| c.min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(name: &str, enabled: bool, mirror: Option<&str>) -> (String, OutputSetting) {
        (
            name.into(),
            OutputSetting {
                name: name.into(),
                enabled,
                x: 0,
                y: 0,
                scale: 1.0,
                mode: None,
                mirror_of: mirror.map(Into::into),
                transform: None,
                primary: false,
                hdr: None,
                sdr_nits: None,
            },
        )
    }

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn roles_follow_the_wishes() {
        let two = names(&["A", "B"]);
        assert_eq!(roles(&two, &Wanted::new()), [Role::Desktop, Role::Desktop]);
        let w = Wanted::from([set("B", false, None)]);
        assert_eq!(roles(&two, &w), [Role::Desktop, Role::Off]);
        let w = Wanted::from([set("B", true, Some("A"))]);
        assert_eq!(roles(&two, &w), [Role::Desktop, Role::Mirror("A".into())]);
    }

    #[test]
    fn the_screens_are_never_all_dark() {
        let two = names(&["A", "B"]);
        // The only lit one was unplugged.
        let w = Wanted::from([set("A", false, None)]);
        assert_eq!(roles(&names(&["A"]), &w), [Role::Desktop]);
        let w = Wanted::from([set("A", false, None), set("B", false, None)]);
        assert_eq!(roles(&two, &w), [Role::Desktop, Role::Desktop]);
        // Each a copy of the other, or of one that is off or gone.
        let w = Wanted::from([set("A", true, Some("B")), set("B", true, Some("A"))]);
        assert_eq!(roles(&two, &w), [Role::Desktop, Role::Desktop]);
        let w = Wanted::from([set("A", false, None), set("B", true, Some("A"))]);
        assert_eq!(roles(&two, &w), [Role::Off, Role::Desktop]);
        let w = Wanted::from([set("B", true, Some("gone"))]);
        assert_eq!(roles(&two, &w), [Role::Desktop, Role::Desktop]);
    }

    #[test]
    fn edid_names_the_monitor() {
        let mut edid = [0u8; 128];
        edid[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        // "DEL", product 0x4142, serial 7.
        edid[8..16].copy_from_slice(&[0x10, 0xAC, 0x42, 0x41, 7, 0, 0, 0]);
        let (make, model, serial) = edid_identity(&edid);
        assert_eq!((make.as_str(), model.as_str()), ("DEL", "4142"));
        assert_eq!(serial, "7");
        edid[54..72].copy_from_slice(b"\0\0\0\xfc\0U2720Q\n      ");
        edid[72..90].copy_from_slice(b"\0\0\0\xff\0ABC123\n      ");
        let (_, model, serial) = edid_identity(&edid);
        assert_eq!((model.as_str(), serial.as_str()), ("U2720Q", "ABC123"));
        assert_eq!(edid_identity(&[1, 2, 3]).0, "");
    }

    #[test]
    fn warmer_means_less_blue() {
        assert_eq!(white_point(6500), [1.0, 1.0, 1.0]);
        let [r, g, b] = white_point(3500);
        assert!(r == 1.0 && g < 0.85 && b < g && b > 0.3, "{r} {g} {b}");
        assert!(white_point(2500)[2] < b);
    }

    #[test]
    fn transform_names_round_trip() {
        for name in ["normal", "90", "180", "270"] {
            let t = parse_transform(name).unwrap();
            assert_eq!(transform_name(t), name);
        }
        assert_eq!(parse_transform("flipped"), None);
    }
}
