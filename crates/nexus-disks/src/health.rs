//! Health through UDisks2. UDisks2 reads SMART itself every ten minutes, and
//! leaves a sleeping disk asleep; reading its properties touches no disk and
//! needs no password. A disk is failing only when it says so itself: odd raw
//! values and a high temperature are not a warning.

use std::collections::HashMap;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

pub type Properties = HashMap<String, OwnedValue>;
pub type Interfaces = HashMap<String, Properties>;
pub type Objects = HashMap<OwnedObjectPath, Interfaces>;

pub const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
pub const ATA: &str = "org.freedesktop.UDisks2.Drive.Ata";
pub const NVME: &str = "org.freedesktop.UDisks2.NVMe.Controller";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";

/// The NVMe critical warnings that mean data can be lost. `temperature` and
/// `pmr_readonly` (a memory region, not the disk's files) are left out.
const LOSS: [&str; 4] = ["spare", "degraded", "readonly", "volatile_mem"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub failing: bool,
    /// Degrees Celsius.
    pub temperature: Option<i32>,
}

impl Reading {
    /// The line under a disk. Nothing known is no line at all.
    pub fn words(&self) -> String {
        match self.temperature {
            _ if self.failing => "Failing: copy your files to another disk".into(),
            Some(t) => format!("Healthy, {t} °C"),
            None => "Healthy".into(),
        }
    }
}

fn flag(p: &Properties, key: &str) -> Option<bool> {
    p.get(key).and_then(|v| bool::try_from(v).ok())
}

fn number(p: &Properties, key: &str) -> Option<u64> {
    p.get(key).and_then(|v| u64::try_from(v).ok())
}

fn text(p: &Properties, key: &str) -> String {
    p.get(key)
        .and_then(|v| <&str>::try_from(v).ok())
        .unwrap_or_default()
        .to_owned()
}

fn path_of(p: &Properties, key: &str) -> Option<OwnedObjectPath> {
    p.get(key)
        .and_then(|v| OwnedObjectPath::try_from(v.try_clone().ok()?).ok())
}

/// Both interfaces give Kelvin, and 0 when they do not know.
fn celsius(kelvin: f64) -> Option<i32> {
    let c = (kelvin - 273.15).round();
    (kelvin > 0.0 && (-40.0..=150.0).contains(&c)).then_some(c as i32)
}

/// What a drive says of itself. `None`: it says nothing (a USB stick, a
/// virtual disk, SMART off, or not read yet).
pub fn reading(drive: &Interfaces) -> Option<Reading> {
    let updated = |p: &Properties| number(p, "SmartUpdated").is_some_and(|t| t > 0);
    if let Some(p) = drive.get(ATA)
        && flag(p, "SmartSupported") == Some(true)
        && flag(p, "SmartEnabled") == Some(true)
        && updated(p)
    {
        let kelvin = p
            .get("SmartTemperature")
            .and_then(|v| f64::try_from(v).ok());
        return Some(Reading {
            failing: flag(p, "SmartFailing")?,
            temperature: kelvin.and_then(celsius),
        });
    }
    let p = drive.get(NVME).filter(|p| updated(p))?;
    let warnings = p
        .get("SmartCriticalWarning")
        .and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok())?;
    let kelvin = p
        .get("SmartTemperature")
        .and_then(|v| u16::try_from(v).ok());
    Some(Reading {
        failing: warnings.iter().any(|w| LOSS.contains(&w.as_str())),
        temperature: kelvin.and_then(|k| celsius(k.into())),
    })
}

/// The drive a block device is on. An unlocked disk points to the locked one.
pub fn drive_of<'a>(objects: &'a Objects, block: &Properties) -> Option<&'a Interfaces> {
    let find = |path: Option<OwnedObjectPath>| objects.get(&path?);
    find(path_of(block, "Drive"))
        .or_else(|| {
            let behind = find(path_of(block, "CryptoBackingDevice"))?.get(BLOCK)?;
            find(path_of(behind, "Drive"))
        })
        .filter(|d| d.contains_key(DRIVE))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// The same for this disk after a restart.
    pub key: String,
    /// Model and size, safe to show.
    pub name: String,
    pub reading: Option<Reading>,
}

/// Every drive, in a fixed order.
pub fn drives(objects: &Objects) -> Vec<Drive> {
    let mut out: Vec<Drive> = objects
        .values()
        .filter_map(|i| {
            let d = i.get(DRIVE)?;
            let size = number(d, "Size").unwrap_or(0);
            let model = clean(&format!("{} {}", text(d, "Vendor"), text(d, "Model")));
            let serial = text(d, "Serial");
            Some(Drive {
                key: format!("{model}/{serial}/{size}"),
                name: name(&model, size),
                reading: reading(i),
            })
        })
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// The model comes from the hardware: no control, direction or markup
/// characters, and not too long.
pub fn clean(raw: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '<' | '>' | '&' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let spaced: String = raw
        .chars()
        .map(|c| if hidden(c) { ' ' } else { c })
        .collect();
    let words: Vec<&str> = spaced.split_whitespace().collect();
    words.join(" ").chars().take(40).collect()
}

fn name(model: &str, size: u64) -> String {
    let model = if model.is_empty() { "A disk" } else { model };
    // As the maker counts, and as the box says.
    match size {
        0 => model.to_owned(),
        s if s >= 1_000_000_000_000 => {
            format!("{model} ({} TB)", (s as f64 / 1e11).round() / 10.0)
        }
        s => format!("{model} ({} GB)", (s as f64 / 1e9).round()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn props(list: Vec<(&str, Value<'_>)>) -> Properties {
        list.into_iter()
            .map(|(k, v)| (k.to_owned(), v.try_to_owned().unwrap()))
            .collect()
    }

    fn ata(supported: bool, enabled: bool, updated: u64, failing: bool, kelvin: f64) -> Interfaces {
        let p = props(vec![
            ("SmartSupported", supported.into()),
            ("SmartEnabled", enabled.into()),
            ("SmartUpdated", updated.into()),
            ("SmartFailing", failing.into()),
            ("SmartTemperature", kelvin.into()),
            ("SmartNumBadSectors", 8_i64.into()),
        ]);
        Interfaces::from([(ATA.to_owned(), p)])
    }

    fn nvme(updated: u64, warnings: &[&str], kelvin: u16) -> Interfaces {
        let p = props(vec![
            ("SmartUpdated", updated.into()),
            ("SmartCriticalWarning", Value::from(warnings.to_vec())),
            ("SmartTemperature", kelvin.into()),
        ]);
        Interfaces::from([(NVME.to_owned(), p)])
    }

    #[test]
    fn a_sata_disk_is_failing_only_when_it_says_so() {
        // Bad sectors alone are not a warning.
        let fine = reading(&ata(true, true, 1, false, 307.15)).unwrap();
        assert_eq!((fine.failing, fine.temperature), (false, Some(34)));
        assert_eq!(fine.words(), "Healthy, 34 °C");
        let bad = reading(&ata(true, true, 1, true, 0.0)).unwrap();
        assert_eq!((bad.failing, bad.temperature), (true, None));
        assert_eq!(bad.words(), "Failing: copy your files to another disk");
    }

    #[test]
    fn nothing_known_is_nothing_said() {
        assert_eq!(reading(&ata(false, true, 1, true, 300.0)), None);
        assert_eq!(reading(&ata(true, false, 1, true, 300.0)), None);
        assert_eq!(reading(&ata(true, true, 0, true, 300.0)), None);
        assert_eq!(reading(&nvme(0, &["spare"], 300)), None);
        // A USB stick, and properties that are not there.
        assert_eq!(reading(&Interfaces::new()), None);
        let empty = Interfaces::from([(ATA.to_owned(), Properties::new())]);
        assert_eq!(reading(&empty), None);
        let empty = Interfaces::from([(NVME.to_owned(), Properties::new())]);
        assert_eq!(reading(&empty), None);
    }

    #[test]
    fn every_nvme_warning() {
        for (warning, failing) in [
            ("spare", true),
            ("degraded", true),
            ("readonly", true),
            ("volatile_mem", true),
            ("temperature", false),
            ("pmr_readonly", false),
            ("something_new", false),
        ] {
            let r = reading(&nvme(1, &[warning], 310)).unwrap();
            assert_eq!(r.failing, failing, "{warning}");
        }
        assert!(!reading(&nvme(1, &[], 310)).unwrap().failing);
        assert!(
            reading(&nvme(1, &["temperature", "spare"], 360))
                .unwrap()
                .failing
        );
        assert_eq!(reading(&nvme(1, &[], 0)).unwrap().temperature, None);
        assert_eq!(reading(&nvme(1, &[], 65535)).unwrap().temperature, None);
    }

    #[test]
    fn a_model_cannot_fake_a_message() {
        assert_eq!(
            clean("  Evil\n<b>disk</b>\u{202e}\u{7} &amp; co "),
            "Evil b disk /b amp; co"
        );
        assert_eq!(clean(&"x".repeat(300)).len(), 40);
        assert_eq!(
            name("Samsung SSD 860", 500_107_862_016),
            "Samsung SSD 860 (500 GB)"
        );
        assert_eq!(name("", 2_000_398_934_016), "A disk (2 TB)");
        assert_eq!(name("Old", 0), "Old");
    }
}
