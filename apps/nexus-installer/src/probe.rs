//! Read-only facts about the machine. Nothing here writes to a disk: every
//! file system is mounted read-only (ext4 also without replaying its journal).

use crate::parse::{self, Ntfs, Table};
use crate::sys::{self, Mounts};
use serde::Serialize;
use std::fs;
use std::io::Read;
use std::path::Path;

pub const ESP_GUID: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
pub const BIOS_BOOT_GUID: &str = "21686148-6449-6E6F-744E-656564454649";
/// Windows dynamic disks (LDM) and Storage Spaces.
pub const DYNAMIC_GUIDS: &[&str] = &[
    "5808C8AA-7E8F-42E0-85D2-E1E90434CFB3",
    "AF9B60A0-1431-4F62-BC68-3311714A69AD",
    "E75CAF8F-F680-4CEE-AFA3-B001E56EFC2D",
];

#[derive(Debug, Clone, Default, Serialize)]
pub struct Esp {
    pub free_bytes: u64,
    pub windows_boot: bool,
    /// Another boot loader already lives in `EFI/debian`.
    pub has_debian: bool,
    pub has_fallback: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Part {
    pub number: u32,
    pub path: String,
    pub start: u64,
    pub sectors: u64,
    /// GPT type GUID in upper case, or MBR type in lower case hex.
    pub kind: String,
    pub uuid: String,
    pub name: String,
    pub attrs: String,
    pub fstype: String,
    pub label: String,
    pub in_use: bool,
    pub bitlocker: bool,
    #[serde(skip)]
    pub ntfs: Option<Ntfs>,
    pub ntfs_state: Option<String>,
    pub esp: Option<Esp>,
    pub windows: bool,
    pub linux: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Disk {
    pub path: String,
    pub bytes: u64,
    pub sector: u64,
    pub model: String,
    pub removable: bool,
    pub read_only: bool,
    pub live_medium: bool,
    /// "gpt", "dos" or empty.
    pub table: String,
    pub table_id: String,
    pub first_lba: u64,
    pub last_lba: u64,
    pub partitions: Vec<Part>,
    /// Gaps between partitions as (first sector, sectors), 1 MiB aligned.
    pub free: Vec<(u64, u64)>,
    pub systems: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Probe {
    pub firmware: String,
    pub secure_boot: bool,
    pub ram_mib: u64,
    pub nvidia_gpu: bool,
    /// A laptop that runs from its battery, with no charger.
    pub on_battery: bool,
    pub disks: Vec<Disk>,
    pub blockers: Vec<String>,
}

pub fn free_regions(first: u64, last: u64, sector: u64, used: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mib = (1 << 20) / sector;
    let mut used = used.to_vec();
    used.sort_unstable();
    used.push((last + 1, 0));
    let mut at = first.max(mib);
    let mut free = Vec::new();
    for (start, size) in used {
        let from = at.next_multiple_of(mib);
        let to = start.min(last + 1) / mib * mib;
        if to > from + mib {
            free.push((from, to - from));
        }
        at = at.max(start + size);
    }
    free
}

fn secure_boot() -> bool {
    fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c")
        .is_ok_and(|v| v.get(4) == Some(&1))
}

fn ram_mib() -> u64 {
    let info = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    info.lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok())
        .map_or(0, |kib| kib / 1024)
}

fn first_sector(path: &str) -> [u8; 512] {
    let mut buf = [0; 512];
    if let Ok(mut f) = fs::File::open(path) {
        let _ = f.read_exact(&mut buf);
    }
    buf
}

/// Case-insensitive path lookup, for NTFS and FAT.
fn exists_nocase(root: &str, path: &str) -> bool {
    let mut at = std::path::PathBuf::from(root);
    path.split('/').all(|want| {
        let found = fs::read_dir(&at).ok().and_then(|dir| {
            dir.flatten()
                .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(want))
        });
        found.map(|e| at = e.path()).is_some()
    })
}

/// Mounts `part` read-only for the time of `look`.
fn peek<T>(part: &str, options: &[&str], look: impl FnOnce(&str) -> T) -> Option<T> {
    let at = "/run/nexus-installer/peek";
    let mut mounts = Mounts::default();
    let mut args = options.to_vec();
    args.push(part);
    mounts.mount(&args, at).ok()?;
    Some(look(at))
}

fn stat_free(path: &str) -> u64 {
    let out = sys::run(&["stat", "-f", "-c", "%a %S", path]).unwrap_or_default();
    let mut n = out
        .split_whitespace()
        .map(|v| v.parse::<u64>().unwrap_or(0));
    n.next().unwrap_or(0) * n.next().unwrap_or(0)
}

fn ntfs_state(path: &str) -> Ntfs {
    // ntfs-3g.probe: 14 = hibernated (also Windows fast startup), 15 = unclean.
    match sys::output(&["ntfs-3g.probe", "--readwrite", path], None).map(|o| o.code) {
        Ok(14) => return Ntfs::Hibernated,
        Ok(15) => return Ntfs::Dirty,
        _ => {}
    }
    match sys::output(&["ntfsresize", "--info", path], None) {
        Ok(o) => parse::ntfsresize_info(&o.text, o.code == 0),
        Err(e) => Ntfs::Broken(e),
    }
}

fn inspect(part: &mut Part) {
    part.bitlocker = &first_sector(&part.path)[3..11] == b"-FVE-FS-";
    if part.bitlocker {
        part.fstype = "BitLocker".into();
        return;
    }
    let out = sys::output(&["blkid", "-p", "-o", "export", &part.path], None);
    let tags = parse::blkid(&out.map(|o| o.stdout).unwrap_or_default());
    part.fstype = tags.get("TYPE").cloned().unwrap_or_default();
    part.label = tags.get("LABEL").cloned().unwrap_or_default();
    let path = part.path.clone();
    let is_esp = part.kind == ESP_GUID || part.kind == "ef";
    match part.fstype.as_str() {
        "ntfs" => {
            let state = ntfs_state(&path);
            part.windows = peek(&path, &["-t", "ntfs-3g", "-o", "ro"], |d| {
                exists_nocase(d, "Windows/System32")
            })
            .unwrap_or(false);
            part.ntfs_state = Some(
                match &state {
                    Ntfs::Ok { .. } => "ok",
                    Ntfs::Hibernated => "hibernated",
                    Ntfs::Dirty => "dirty",
                    Ntfs::Broken(_) => "damaged",
                }
                .into(),
            );
            part.ntfs = Some(state);
        }
        "vfat" if is_esp => {
            part.esp = peek(&path, &["-t", "vfat", "-o", "ro"], |d| Esp {
                free_bytes: stat_free(d),
                windows_boot: exists_nocase(d, "EFI/Microsoft/Boot/bootmgfw.efi"),
                has_debian: exists_nocase(d, "EFI/debian"),
                has_fallback: exists_nocase(d, "EFI/BOOT/BOOTX64.EFI"),
            });
        }
        "ext2" | "ext3" | "ext4" | "btrfs" | "xfs" => {
            let opts = match part.fstype.as_str() {
                "btrfs" => "ro",
                "xfs" => "ro,norecovery",
                _ => "ro,noload",
            };
            part.linux = peek(&path, &["-o", opts], |d| {
                let text = fs::read_to_string(format!("{d}/etc/os-release"))
                    .or_else(|_| fs::read_to_string(format!("{d}/usr/lib/os-release")))
                    .ok()?;
                let name = text.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="))?;
                Some(name.trim_matches('"').to_string())
            })
            .flatten();
        }
        _ => {}
    }
}

#[derive(serde::Deserialize)]
struct Lsblk {
    blockdevices: Vec<Block>,
}

#[derive(serde::Deserialize)]
struct Block {
    path: String,
    #[serde(rename = "type")]
    kind: String,
    size: u64,
    model: Option<String>,
    rm: bool,
    ro: bool,
    #[serde(rename = "log-sec")]
    sector: u64,
    #[serde(default)]
    mountpoints: Vec<Option<String>>,
    #[serde(default)]
    children: Vec<Block>,
}

impl Block {
    fn any(&self, test: &impl Fn(&str) -> bool) -> bool {
        self.mountpoints.iter().flatten().any(|m| test(m))
            || self.children.iter().any(|c| c.any(test))
    }

    fn holds(&self, path: &str) -> bool {
        self.path == path || self.children.iter().any(|c| c.holds(path))
    }
}

pub fn probe() -> Result<Probe, String> {
    // A mapping left by an installer that was killed.
    if fs::metadata("/dev/mapper/nexus-root").is_ok() {
        let _ = sys::run(&["cryptsetup", "close", "nexus-root"]);
    }
    let out = sys::run(&[
        "lsblk",
        "--json",
        "--bytes",
        "--tree",
        "-o",
        "PATH,TYPE,SIZE,MODEL,RM,RO,LOG-SEC,MOUNTPOINTS",
    ])?;
    let lsblk: Lsblk = serde_json::from_str(&out).map_err(|e| format!("lsblk: {e}"))?;
    let live_source =
        sys::run(&["findmnt", "-n", "-o", "SOURCE", "/run/live/medium"]).unwrap_or_default();
    let live_source = live_source.trim();

    let mut disks = Vec::new();
    for dev in lsblk
        .blockdevices
        .iter()
        .filter(|d| d.kind == "disk" && d.size > 0)
    {
        let name = dev.path.trim_start_matches("/dev/");
        if ["fd", "ram", "zram", "nbd"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            continue;
        }
        let live_medium = (!live_source.is_empty() && dev.holds(live_source))
            || dev.any(&|m| m.starts_with("/run/live/") || m.starts_with("/usr/lib/live/"));
        let mut disk = Disk {
            path: dev.path.clone(),
            bytes: dev.size,
            sector: dev.sector,
            model: dev.model.clone().unwrap_or_default().trim().to_string(),
            removable: dev.rm,
            read_only: dev.ro,
            live_medium,
            ..Disk::default()
        };
        let table: Option<Table> = sys::output(&["sfdisk", "--json", &dev.path], None)
            .ok()
            .filter(|o| o.code == 0)
            .and_then(|o| parse::sfdisk(&o.stdout).ok());
        if let Some(t) = table {
            disk.sector = t.sectorsize;
            let sectors = disk.bytes / disk.sector;
            disk.table_id = t.id.clone();
            disk.first_lba = t.firstlba.unwrap_or(2048);
            disk.last_lba = t.lastlba.unwrap_or(sectors.saturating_sub(1));
            disk.table = t.label.clone();
            for e in &t.partitions {
                let kind = if t.label == "gpt" {
                    e.kind.to_uppercase()
                } else {
                    e.kind.to_lowercase()
                };
                let block = dev.children.iter().find(|c| c.path == e.node);
                let mut part = Part {
                    number: parse::number(&e.node),
                    path: e.node.clone(),
                    start: e.start,
                    sectors: e.size,
                    kind,
                    uuid: e.uuid.clone(),
                    name: e.name.clone(),
                    attrs: e.attrs.clone(),
                    in_use: block
                        .is_some_and(|b| b.any(&|m| m != "[SWAP]") || !b.children.is_empty()),
                    ..Part::default()
                };
                // The live medium is never offered, so there is no need to look inside.
                let extended = matches!(part.kind.as_str(), "5" | "f" | "85") && t.label == "dos";
                if !disk.live_medium && !part.in_use && !extended {
                    inspect(&mut part);
                }
                disk.partitions.push(part);
            }
            let used: Vec<_> = disk
                .partitions
                .iter()
                .map(|p| (p.start, p.sectors))
                .collect();
            disk.free = free_regions(disk.first_lba, disk.last_lba, disk.sector, &used);
        } else {
            let sectors = disk.bytes / disk.sector;
            disk.first_lba = 2048;
            disk.last_lba = sectors.saturating_sub(34);
        }
        for p in &disk.partitions {
            if p.windows || p.esp.as_ref().is_some_and(|e| e.windows_boot) {
                if !disk.systems.iter().any(|s| s == "Windows") {
                    disk.systems.push("Windows".into());
                }
            } else if p.bitlocker {
                disk.systems
                    .push("BitLocker-encrypted volume (probably Windows)".into());
            }
            disk.systems.extend(p.linux.clone());
        }
        disks.push(disk);
    }

    let efi = fs::metadata("/sys/firmware/efi").is_ok();
    let mut blockers = Vec::new();
    if !disks.iter().any(|d| !d.live_medium && !d.read_only) {
        blockers.push("No disk to install to was found. If this computer uses Intel RST/RAID, switch it to AHCI in the firmware settings.".to_string());
    }
    let ram = ram_mib();
    if ram < 1800 {
        blockers.push(format!(
            "NexusOS needs at least 2 GB of memory; this computer has {ram} MiB."
        ));
    }
    let modaliases = nexus_drivers::system_modaliases();
    Ok(Probe {
        firmware: if efi { "uefi" } else { "bios" }.into(),
        secure_boot: efi && secure_boot(),
        ram_mib: ram,
        nvidia_gpu: nexus_drivers::has_nvidia_gpu(&modaliases),
        on_battery: on_battery(Path::new("/sys/class/power_supply")),
        disks,
        blockers,
    })
}

/// True when the computer's own battery is in use and no charger is on.
/// Batteries of mice and headsets have the scope "Device" and do not count.
pub fn on_battery(supplies: &Path) -> bool {
    let mut battery = false;
    for supply in fs::read_dir(supplies).into_iter().flatten().flatten() {
        let read = |name| fs::read_to_string(supply.path().join(name)).unwrap_or_default();
        if read("scope").trim() == "Device" {
            continue;
        }
        if read("type").trim() == "Battery" {
            match read("status").trim() {
                "Charging" | "Full" | "Not charging" => return false,
                _ => battery |= read("present").trim() != "0",
            }
        } else if read("online").trim().parse::<u8>().is_ok_and(|on| on > 0) {
            return false;
        }
    }
    battery
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_when_a_laptop_has_no_charger() {
        let check = |name: &str, supplies: &[&[(&str, &str)]]| {
            let dir =
                std::env::temp_dir().join(format!("nexus-power-{}-{name}", std::process::id()));
            for (i, files) in supplies.iter().enumerate() {
                let supply = dir.join(i.to_string());
                fs::create_dir_all(&supply).unwrap();
                for (file, text) in *files {
                    fs::write(supply.join(file), format!("{text}\n")).unwrap();
                }
            }
            let result = on_battery(&dir);
            let _ = fs::remove_dir_all(&dir);
            result
        };
        let using = [("type", "Battery"), ("status", "Discharging")];
        let mouse = [
            ("type", "Battery"),
            ("status", "Discharging"),
            ("scope", "Device"),
        ];
        assert!(!check("desktop", &[]));
        assert!(!check("mouse", &[&mouse]));
        assert!(check(
            "unplugged",
            &[&using, &[("type", "Mains"), ("online", "0")]]
        ));
        assert!(!check(
            "plugged",
            &[&using, &[("type", "Mains"), ("online", "1")]]
        ));
        assert!(!check(
            "usb-c",
            &[&using, &[("type", "USB"), ("online", "1")]]
        ));
        assert!(!check(
            "full",
            &[&[("type", "Battery"), ("status", "Full")]]
        ));
    }

    #[test]
    fn finds_gaps_between_partitions() {
        // 1 GiB disk, partitions at 1-101 MiB and 501-601 MiB.
        let mib = 2048;
        let free = free_regions(
            34,
            1024 * mib - 34,
            512,
            &[(501 * mib, 100 * mib), (mib, 100 * mib)],
        );
        assert_eq!(free, vec![(101 * mib, 400 * mib), (601 * mib, 422 * mib)]);
        assert!(free_regions(34, 100 * mib, 512, &[(mib, 100 * mib)]).is_empty());
    }
}
