//! Settings > System > Boot menu (docs/boot-menu.md): what a person chooses,
//! and asking the root service `org.nexusos.Boot1` for it.
//!
//! The choices are data. Every field is checked here before root uses it, and
//! nothing of them is ever given to a shell.

pub mod client;
pub mod menu;
pub mod service;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const BUS_NAME: &str = "org.nexusos.Boot1";
pub const BUS_PATH: &str = "/org/nexusos/Boot1";
/// [`Choices::default`]: whichever was started last.
pub const LAST: &str = "last";
/// The largest choices file or request that is read.
pub const MOST_BYTES: usize = 32 * 1024;
const MOST_ENTRIES: usize = 64;

/// An installed NexusOS has a boot menu of its own; the live system does not.
pub fn offered() -> bool {
    let there = |p: &str| std::path::Path::new(p).exists();
    there(crate::helper::HELPER) && there("/boot/grub/grub.cfg") && !there("/run/live")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Nexus,
    Windows,
    Linux,
    Firmware,
    #[default]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    /// The boot screen's colours.
    #[default]
    Accent,
    /// GRUB's own.
    Plain,
}

/// `/etc/nexus/boot.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Choices {
    pub version: u32,
    /// Entry keys, first first.
    pub order: Vec<String>,
    pub hidden: Vec<String>,
    pub names: BTreeMap<String, String>,
    /// An entry key, [`LAST`], or empty for NexusOS.
    pub default: String,
    /// Seconds; 0 starts at once (Esc, or Shift on BIOS, opens the menu), -1 waits.
    pub timeout: i32,
    pub look: Look,
    pub large: bool,
    /// The submenu with NexusOS's older kernels.
    pub older: bool,
    /// An extra entry with the simplest graphics.
    pub safe: bool,
    /// Extra words for NexusOS's kernel, separated by spaces.
    pub words: String,
}

pub const VERSION: u32 = 1;

/// A key as [`menu`] makes them: GRUB's ids and our own.
pub fn valid_key(key: &str) -> bool {
    (1..=200).contains(&key.len())
        && key != LAST
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-#/@:,~=".contains(&b))
}

/// A name that means nothing to GRUB inside single quotes, nor to anything
/// that reads the menu.
pub fn valid_name(name: &str) -> bool {
    let n = name.chars().count();
    (1..=60).contains(&n)
        && name.trim() == name
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-!()+,:/&@#".contains(c))
}

/// Kernel words that say what starts and from where are not to be set here:
/// a mistake in them leaves a computer that does not start.
pub fn valid_words(words: &str) -> Result<(), String> {
    const NEVER: [&str; 12] = [
        "root",
        "init",
        "rdinit",
        "systemd.unit",
        "rd.systemd.unit",
        "ro",
        "rw",
        "single",
        "rd.break",
        "boot",
        "initrd",
        "BOOT_IMAGE",
    ];
    if words.len() > 200 || words.split(' ').count() > 16 {
        return Err("Too many extra kernel words".into());
    }
    for word in words.split(' ').filter(|w| !w.is_empty()) {
        if !word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._=,:/+-".contains(&b))
        {
            return Err(format!(
                "\u{201c}{word}\u{201d} has a sign that is not allowed"
            ));
        }
        let name = word.split('=').next().unwrap_or_default();
        if NEVER.contains(&name) || name.is_empty() || name.chars().all(|c| c == '-') {
            return Err(format!("\u{201c}{word}\u{201d} cannot be set here"));
        }
    }
    Ok(())
}

impl Choices {
    /// Reads and checks; anything odd refuses the whole.
    pub fn read(json: &str) -> Result<Choices, String> {
        if json.len() > MOST_BYTES {
            return Err("The choices are too large".into());
        }
        let choices: Choices =
            serde_json::from_str(json).map_err(|e| format!("The choices cannot be read: {e}"))?;
        choices.valid()?;
        Ok(choices)
    }

    pub fn valid(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err("The choices are of another version".into());
        }
        for list in [&self.order, &self.hidden] {
            if list.len() > MOST_ENTRIES || !list.iter().all(|k| valid_key(k)) {
                return Err("The list of entries is not right".into());
            }
            let mut unique: Vec<&String> = list.iter().collect();
            unique.sort();
            unique.dedup();
            if unique.len() != list.len() {
                return Err("An entry is listed twice".into());
            }
        }
        if self.names.len() > MOST_ENTRIES || !self.names.keys().all(|k| valid_key(k)) {
            return Err("The names are not right".into());
        }
        if let Some(bad) = self.names.values().find(|n| !valid_name(n)) {
            return Err(format!("\u{201c}{bad}\u{201d} cannot be used as a name"));
        }
        if !(self.default.is_empty() || self.default == LAST || valid_key(&self.default)) {
            return Err("The entry to start is not right".into());
        }
        if !(-1..=60).contains(&self.timeout) {
            return Err("The waiting time is 0 to 60 seconds, or none".into());
        }
        valid_words(&self.words)
    }
}

/// The menu and what is chosen for it, as the page shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct State {
    pub entries: Vec<Entry>,
    pub choices: Choices,
    /// Choices have been applied; else these are read from the menu.
    pub applied: bool,
    /// There is a choices file that cannot be read: the standard menu is made.
    pub unreadable: bool,
    /// GRUB can write on this computer: "last used" and restart into work.
    pub writes: bool,
    pub uefi: bool,
    /// What the firmware starts first, if it says.
    pub first: Option<String>,
    pub nexus_first: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Entry {
    pub key: String,
    /// The menu's own title; [`Choices::names`] may say another.
    pub title: String,
    pub kind: Kind,
    /// Can be started once from here.
    pub restart: bool,
}

/// One system a scan came across.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// The key its menu entry has or will have.
    pub key: String,
    pub name: String,
    pub kind: Kind,
    /// "here" in the menu already, "new" or "gone".
    pub status: String,
}

/// A line of `os-prober`: the device, the key's beginning, name and kind.
pub fn probed(line: &str) -> Option<(String, &'static str, String, Kind)> {
    let mut parts = line.splitn(4, ':');
    let device = parts.next()?.split('@').next()?;
    let long = parts.next()?;
    let short = parts.next()?;
    let how = parts.next()?.trim();
    let safe = device.starts_with("/dev/")
        && device
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-_".contains(&b));
    if !safe {
        return None;
    }
    let windows = long.contains("Windows") || short.starts_with("Windows");
    let (prefix, kind) = match how {
        "efi" => (
            "osprober-efi-",
            if windows { Kind::Windows } else { Kind::Other },
        ),
        "chain" => (
            "osprober-chain-",
            if windows { Kind::Windows } else { Kind::Other },
        ),
        "linux" => ("osprober-gnulinux-simple-", Kind::Linux),
        _ => return None,
    };
    let name: String = (if long.is_empty() { short } else { long })
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    Some((device.to_owned(), prefix, name, kind))
}

/// The firmware's order and its entries, from `efibootmgr`:
/// (order, [(number, label, loader)]).
pub fn firmware(out: &str) -> (Vec<String>, Vec<(String, String, String)>) {
    let number = |id: &str| id.len() == 4 && id.bytes().all(|b| b.is_ascii_hexdigit());
    let order = out
        .lines()
        .find_map(|l| l.strip_prefix("BootOrder:"))
        .map(|l| {
            l.trim()
                .split(',')
                .filter(|i| number(i))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let entries = out
        .lines()
        .filter_map(|line| {
            let (id, rest) = line.strip_prefix("Boot")?.split_once(' ')?;
            let id = id.trim_end_matches('*');
            let (label, path) = rest.split_once('\t').unwrap_or((rest, ""));
            number(id).then(|| (id.to_owned(), label.trim().to_owned(), path.to_owned()))
        })
        .collect();
    (order, entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> Choices {
        Choices {
            version: VERSION,
            timeout: 5,
            older: true,
            ..Choices::default()
        }
    }

    #[test]
    fn good_choices_are_read_again() {
        let mut c = good();
        c.order = vec!["gnulinux-simple-ab".into(), "osprober-efi-4C1B-A5EC".into()];
        c.names
            .insert("osprober-efi-4C1B-A5EC".into(), "Windows 11 (work)".into());
        c.default = LAST.into();
        c.words = "nomodeset amdgpu.dc=0".into();
        assert_eq!(Choices::read(&serde_json::to_string(&c).unwrap()), Ok(c));
    }

    #[test]
    fn bad_choices_are_refused_whole() {
        type Spoil = fn(&mut Choices);
        let spoils: &[Spoil] = &[
            |c| c.version = 2,
            |c| c.order = vec!["a b".into()],
            |c| c.order = vec!["x'; reboot".into()],
            |c| c.order = vec!["a".into(), "a".into()],
            |c| c.order = (0..65).map(|i| format!("e{i}")).collect(),
            |c| c.hidden = vec![String::new()],
            |c| c.default = "$(x)".into(),
            |c| c.timeout = 61,
            |c| c.timeout = -2,
            |c| {
                c.names
                    .insert("a".into(), "O'Brien".into())
                    .map_or((), drop)
            },
            |c| c.names.insert("a".into(), "x\ny".into()).map_or((), drop),
            |c| {
                c.names
                    .insert("a".into(), "$prefix".into())
                    .map_or((), drop)
            },
            |c| c.names.insert("a".into(), "a {".into()).map_or((), drop),
            |c| c.names.insert("a".into(), " ".into()).map_or((), drop),
            |c| c.names.insert("a".into(), "x".repeat(61)).map_or((), drop),
            |c| c.words = "root=/dev/sda1".into(),
            |c| c.words = "init=/bin/sh".into(),
            |c| c.words = "quiet;reboot".into(),
            |c| c.words = "$x".into(),
            |c| c.words = "a\nlinux".into(),
            |c| c.words = "--".into(),
            |c| c.words = "x".repeat(201),
        ];
        for (i, spoil) in spoils.iter().enumerate() {
            let mut c = good();
            spoil(&mut c);
            let json = serde_json::to_string(&c).unwrap();
            assert!(Choices::read(&json).is_err(), "case {i}: {json}");
        }
        for text in [
            "",
            "[]",
            "{\"version\":1,\"script\":\"x\"}",
            "{\"version\":1",
        ] {
            assert!(Choices::read(text).is_err(), "{text}");
        }
        assert!(Choices::read(&" ".repeat(MOST_BYTES + 1)).is_err());
    }

    #[test]
    fn probed_lines_and_firmware_entries_are_read() {
        let (dev, prefix, name, kind) =
            probed("/dev/vda1@/EFI/Microsoft/Boot/bootmgfw.efi:Windows Boot Manager:Windows:efi")
                .unwrap();
        assert_eq!(
            (dev.as_str(), prefix, kind),
            ("/dev/vda1", "osprober-efi-", Kind::Windows)
        );
        assert_eq!(name, "Windows Boot Manager");
        let linux = probed("/dev/vda3:Debian GNU/Linux 13:Debian:linux").unwrap();
        assert_eq!(linux.1, "osprober-gnulinux-simple-");
        for bad in [
            "",
            "x",
            "/dev/vda1 -x:a:b:efi",
            "/etc/passwd:a:b:efi",
            "/dev/a:b:c:hurd",
        ] {
            assert!(probed(bad).is_none(), "{bad}");
        }
        let (order, entries) = firmware(
            "BootCurrent: 0001\nBootOrder: 0001,0000\nBoot0000* Windows Boot Manager\tHD(1)/x\nBoot0001* NexusOS\tHD(1,GPT,abc)/y\nBootzz no\n",
        );
        assert_eq!(order, ["0001", "0000"]);
        assert_eq!(
            entries[1],
            ("0001".into(), "NexusOS".into(), "HD(1,GPT,abc)/y".into())
        );
        assert_eq!(entries.len(), 2);
    }
}
