//! What the screens know, without any drawing.

use nexus_installer::answers::{Mode, Use};
use nexus_installer::plan::{Layout, Slot, hand};
use nexus_installer::probe::{Disk, Probe};

/// XKB layouts offered, the common ones first.
pub const KEYBOARDS: &[(&str, &str, &str)] = &[
    ("English (US)", "us", ""),
    ("English (India)", "in", "eng"),
    ("English (UK)", "gb", ""),
    ("Tamil (Tamil99)", "in", "tamilnet"),
    ("Tamil (InScript)", "in", "tam"),
    ("Hindi", "in", ""),
    ("German", "de", ""),
    ("French", "fr", ""),
    ("Spanish", "es", ""),
    ("Portuguese (Brazil)", "br", ""),
    ("Japanese", "jp", ""),
    ("Russian", "ru", ""),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Windows,
    Linux,
    Unknown,
    Data,
    /// A new partition for files or swap.
    Home,
    Free,
    Ours,
}

/// One piece of a disk's picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub look: Look,
    pub name: String,
    pub bytes: u64,
    pub free: Option<u64>,
}

pub fn size(bytes: u64) -> String {
    let gib = bytes as f64 / (1u64 << 30) as f64;
    if gib >= 10.0 {
        format!("{gib:.0} GB")
    } else if gib >= 1.0 {
        format!("{gib:.1} GB")
    } else {
        format!("{} MB", bytes >> 20)
    }
}

fn pieces(disk: &Disk) -> Vec<(u64, u64, Segment)> {
    let sector = disk.sector.max(512);
    let mut all: Vec<(u64, u64, Segment)> = disk
        .partitions
        .iter()
        // The extended partition of an old table only holds others.
        .filter(|p| !(disk.table == "dos" && matches!(p.kind.as_str(), "5" | "f" | "85")))
        .map(|p| {
            let system = disk.systems.iter().find(|s| s.part == p.path);
            let (look, name, free) = match system {
                Some(s) => {
                    let look = match s.kind.as_str() {
                        "windows" => Look::Windows,
                        "linux" => Look::Linux,
                        _ => Look::Unknown,
                    };
                    (look, s.name.clone(), s.free_bytes)
                }
                None => {
                    let name = if p.esp.is_some() {
                        "Boot files".to_string()
                    } else if !p.label.is_empty() {
                        p.label.clone()
                    } else if !p.fstype.is_empty() {
                        p.fstype.clone()
                    } else {
                        "Reserved".into()
                    };
                    (Look::Data, name, None)
                }
            };
            let segment = Segment {
                look,
                name,
                bytes: p.sectors * sector,
                free,
            };
            (p.start, p.sectors, segment)
        })
        .collect();
    all.extend(disk.free.iter().map(|&(start, sectors)| {
        let segment = Segment {
            look: Look::Free,
            name: "Free".into(),
            bytes: sectors * sector,
            free: None,
        };
        (start, sectors, segment)
    }));
    all.sort_by_key(|p| p.0);
    all
}

/// The disk as it is.
pub fn before(disk: &Disk) -> Vec<Segment> {
    if disk.partitions.is_empty() {
        return vec![Segment {
            look: Look::Free,
            name: "Free".into(),
            bytes: disk.bytes,
            free: None,
        }];
    }
    pieces(disk).into_iter().map(|p| p.2).collect()
}

/// The disk as the plan leaves it.
pub fn after(disk: &Disk, layout: &Layout) -> Vec<Segment> {
    let sector = disk.sector.max(512);
    let mut all = if layout.wipe {
        Vec::new()
    } else {
        pieces(disk)
    };
    if let Some(s) = &layout.shrink {
        for (start, sectors, segment) in &mut all {
            let part = disk.partitions.iter().find(|p| p.path == s.path);
            if part.is_some_and(|p| p.start == *start) && segment.look != Look::Free {
                let freed = sectors.saturating_sub(s.new_sectors) * sector;
                *sectors = s.new_sectors;
                segment.bytes = s.new_sectors * sector;
                segment.free = segment.free.map(|f| f.saturating_sub(freed));
            }
        }
    }
    let slots = [
        (&layout.bios_boot, "Boot"),
        (&layout.esp, "Boot files"),
        (&layout.boot, "NexusOS start-up"),
        (&Some(layout.root.clone()), "NexusOS"),
    ];
    for (slot, name) in slots {
        match slot {
            Some(Slot::New { start, sectors }) => {
                // New partitions take the place of free space they cover.
                let end = start + sectors;
                let mut kept = Vec::new();
                for (at, len, segment) in all {
                    if segment.look != Look::Free || at + len <= *start || at >= end {
                        kept.push((at, len, segment));
                        continue;
                    }
                    for (from, to) in [(at, *start), (end, at + len)] {
                        // Slivers under 16 MB are alignment, not room.
                        if to > from && (to - from) * sector >= 16 << 20 {
                            let mut rest = segment.clone();
                            rest.bytes = (to - from) * sector;
                            kept.push((from, to - from, rest));
                        }
                    }
                }
                all = kept;
                let segment = Segment {
                    look: Look::Ours,
                    name: name.into(),
                    bytes: sectors * sector,
                    free: None,
                };
                all.push((*start, *sectors, segment));
            }
            Some(Slot::Existing(path)) if name.starts_with("NexusOS") => {
                if let Some(p) = disk.partitions.iter().find(|p| &p.path == path) {
                    for (start, _, segment) in &mut all {
                        if *start == p.start {
                            (segment.look, segment.name, segment.free) =
                                (Look::Ours, name.into(), None);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    all.sort_by_key(|p| p.0);
    all.into_iter().map(|p| p.2).collect()
}

/// The disk as the by-hand wishes leave it.
pub fn by_hand(disk: &Disk, items: &[hand::Item]) -> Vec<Segment> {
    let sector = disk.sector.max(512);
    let old = before(disk);
    let part = |path: &str| {
        disk.partitions
            .iter()
            .find(|p| p.path == path)
            .and_then(|p| {
                pieces(disk)
                    .into_iter()
                    .position(|x| x.0 == p.start && x.2.look != Look::Free)
            })
    };
    items
        .iter()
        .filter(|i| i.sectors * sector >= 16 << 20)
        .map(|i| {
            let bytes = i.sectors * sector;
            let kept = (!i.new && !i.free)
                .then(|| part(&i.path))
                .flatten()
                .and_then(|n| old.get(n));
            let (look, name) = match (i.free, i.mount, kept) {
                (true, ..) => (Look::Free, "Free".into()),
                (_, Some(Use::Root), _) => (Look::Ours, "NexusOS".into()),
                (_, Some(Use::Boot), _) => (Look::Ours, "NexusOS start-up".into()),
                (_, Some(Use::Home), _) => (Look::Home, "Home".into()),
                (_, Some(Use::Swap), _) => (Look::Home, "Swap".into()),
                (_, Some(Use::Data), _) => (Look::Home, "Data".into()),
                (_, None, Some(x)) if i.format.is_none() => (x.look, x.name.clone()),
                _ => (Look::Data, "Boot files".into()),
            };
            Segment {
                look,
                name,
                bytes,
                free: None,
            }
        })
        .collect()
}

/// The disks that can be installed to.
pub fn targets(probe: &Probe) -> Vec<&Disk> {
    probe
        .disks
        .iter()
        .filter(|d| !d.live_medium && !d.read_only)
        .collect()
}

/// The last part of the disk's path: what must be typed before it is erased.
pub fn short_name(disk: &Disk) -> &str {
    disk.path.rsplit('/').next().unwrap_or(&disk.path)
}

/// "Windows 11 and Pop!_OS".
pub fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the last button says.
pub fn install_label(mode: Mode, disk: &str, keeps: &[String]) -> String {
    match mode {
        Mode::EraseDisk => format!("Erase {disk} and install"),
        _ if keeps.is_empty() => "Install".into(),
        _ => format!("Install beside {}", and_list(keeps)),
    }
}

/// 0 (none) to 4: length first, then kinds of characters.
pub fn strength(password: &str) -> u8 {
    let n = password.chars().count();
    if n == 0 {
        return 0;
    }
    let kinds = [
        password.chars().any(char::is_lowercase),
        password.chars().any(char::is_uppercase),
        password.chars().any(|c| c.is_ascii_digit()),
        password.chars().any(|c| !c.is_alphanumeric()),
    ]
    .iter()
    .filter(|k| **k)
    .count();
    match (n, kinds) {
        (0..=5, _) => 1,
        (6..=9, 0..=2) => 2,
        (6..=9, _) | (10..=13, 0..=2) => 3,
        _ => 4,
    }
}

/// An account name from a person's name.
pub fn account_name(full: &str) -> String {
    let mut s: String = full
        .split_whitespace()
        .next()
        .unwrap_or("")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .skip_while(char::is_ascii_digit)
        .collect();
    s.truncate(32);
    s
}

/// Time zones of `zone1970.tab`, sorted.
pub fn zones(table: &str) -> Vec<String> {
    let mut all: Vec<String> = table
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(2))
        .map(str::to_string)
        .collect();
    all.sort();
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_installer::probe::{Part, System};

    const GIB_S: u64 = 2 << 20;

    fn disk() -> Disk {
        let part = |n: u64, start: u64, sectors: u64| Part {
            path: format!("/dev/vda{n}"),
            start,
            sectors,
            ..Part::default()
        };
        let system = |kind: &str, name: &str, part: &str| System {
            kind: kind.into(),
            name: name.into(),
            part: part.into(),
            free_bytes: Some(30 << 30),
            ..System::default()
        };
        Disk {
            path: "/dev/vda".into(),
            sector: 512,
            partitions: vec![
                part(1, 2048, 50 * GIB_S),
                part(2, 2048 + 50 * GIB_S, 40 * GIB_S),
            ],
            systems: vec![
                system("windows", "Windows 11", "/dev/vda1"),
                system("linux", "Pop!_OS 24.04", "/dev/vda2"),
            ],
            ..Disk::default()
        }
    }

    #[test]
    fn the_picture_after_shows_the_room_taken() {
        let d = disk();
        let layout = Layout {
            disk: d.path.clone(),
            uefi: true,
            table: "gpt".into(),
            wipe: false,
            shrink: Some(nexus_installer::plan::Shrink {
                path: "/dev/vda2".into(),
                number: 2,
                old_sectors: 40 * GIB_S,
                new_sectors: 14 * GIB_S,
                fs_bytes: 0,
                linux: true,
            }),
            bios_boot: None,
            esp: None,
            boot: None,
            root: Slot::New {
                start: 2048 + 64 * GIB_S,
                sectors: 26 * GIB_S,
            },
            swap_mib: 0,
            dual_boot: true,
            hand: None,
        };
        assert_eq!(before(&d).len(), 2);
        let now = after(&d, &layout);
        let names: Vec<_> = now
            .iter()
            .map(|s| (s.name.as_str(), size(s.bytes)))
            .collect();
        assert_eq!(
            names,
            [
                ("Windows 11", "50 GB".to_string()),
                ("Pop!_OS 24.04", "14 GB".to_string()),
                ("NexusOS", "26 GB".to_string())
            ]
        );
        assert_eq!(now[1].free, Some(4 << 30));
    }

    #[test]
    fn words_and_names() {
        let keeps = ["Windows".to_string(), "Pop!_OS".to_string()];
        assert_eq!(
            install_label(Mode::UseFreeSpace, "vda", &keeps),
            "Install beside Windows and Pop!_OS"
        );
        assert_eq!(
            install_label(Mode::EraseDisk, "vda", &[]),
            "Erase vda and install"
        );
        assert_eq!(account_name("Asha Rani"), "asha");
        assert_eq!(account_name("9 Lives"), "");
        assert_eq!(
            (strength(""), strength("abc"), strength("abcdefgh")),
            (0, 1, 2)
        );
        assert_eq!(strength("Abcdefghij1!xy"), 4);
        assert_eq!(
            zones("# c\nIN\t+2232+08822\tAsia/Kolkata\n"),
            ["Asia/Kolkata"]
        );
    }
}
