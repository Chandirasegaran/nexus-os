//! Turns facts and answers into an ordered list of changes, or a refusal in
//! plain words. Pure: it reads and writes nothing.

pub mod hand;

use crate::answers::{Answers, Mode, Nvidia, Use};
use crate::parse::Ntfs;
use crate::probe::{Disk, Part, Probe, System, BIOS_BOOT_GUID, DYNAMIC_GUIDS, ESP_GUID};
use serde::{Deserialize, Serialize};

pub const MIN_NEXUS_GIB: u64 = 24;
/// Free space Windows keeps after being shrunk.
pub const MIN_WINDOWS_FREE_GIB: u64 = 20;
/// Free space another Linux keeps after being shrunk.
pub const MIN_LINUX_FREE_GIB: u64 = 10;
/// Below this charge nothing is written while the charger is off.
pub const MIN_BATTERY: u8 = 50;
const ESP_MIB: u64 = 512;
const BOOT_MIB: u64 = 1024;
/// What our files need on an existing EFI System Partition.
const ESP_NEEDS: u64 = 30 << 20;
const GIB: u64 = 1 << 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

fn refuse<T>(code: &'static str, message: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal {
        code,
        message: message.into(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Slot {
    Existing(String),
    New { start: u64, sectors: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shrink {
    pub path: String,
    pub number: u32,
    pub old_sectors: u64,
    pub new_sectors: u64,
    /// New size of the file system: exactly the new partition. NTFS keeps its
    /// backup boot sector in the partition's last sector, where Windows and
    /// ntfsfix look for it.
    pub fs_bytes: u64,
    /// An ext4 file system of another Linux, not Windows' NTFS.
    #[serde(default)]
    pub linux: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub disk: String,
    pub uefi: bool,
    /// Table type of the disk after the install: "gpt" or "dos".
    pub table: String,
    /// Destroy everything and write a new table.
    pub wipe: bool,
    pub shrink: Option<Shrink>,
    pub bios_boot: Option<Slot>,
    /// UEFI only. A new one is formatted; an existing one never is.
    pub esp: Option<Slot>,
    /// Unencrypted `/boot`, only with encryption.
    pub boot: Option<Slot>,
    pub root: Slot,
    pub swap_mib: u64,
    /// Another operating system stays on the machine.
    pub dual_boot: bool,
    /// Partitions by hand: what goes beyond the fields above.
    #[serde(default)]
    pub hand: Option<hand::Hand>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    /// Pass this to `apply --confirm`.
    pub token: String,
    pub fingerprint: String,
    pub changes: Vec<String>,
    /// Those of `changes` by which something that is there now is lost.
    #[serde(default)]
    pub losing: Vec<String>,
    pub warnings: Vec<String>,
    /// Systems that stay, and systems that are lost, by name.
    pub keeps: Vec<String>,
    pub erases: Vec<String>,
    pub layout: Layout,
    pub answers: Answers,
}

fn human(bytes: u64) -> String {
    if bytes >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB as f64)
    } else {
        format!("{} MB", bytes >> 20)
    }
}

fn describe(disk: &Disk, p: &Part) -> String {
    let what = if p.windows {
        p.windows_name.clone().unwrap_or_else(|| "Windows".into())
    } else if let Some(linux) = &p.linux {
        linux.clone()
    } else if p.fstype.is_empty() {
        "unknown contents".to_string()
    } else {
        p.fstype.clone()
    };
    let label = if p.label.is_empty() {
        String::new()
    } else {
        format!(" \"{}\"", p.label)
    };
    format!(
        "{} ({}, {what}{label})",
        p.path,
        human(p.sectors * disk.sector)
    )
}

/// Everything about the partition table that must not change between plan and apply.
pub fn fingerprint(disk: &Disk) -> String {
    let mut s = format!(
        "{} {} {} {}",
        disk.path, disk.bytes, disk.table, disk.table_id
    );
    for p in &disk.partitions {
        s += &format!(
            "\n{} {} {} {} {} {} {} {}",
            p.path, p.start, p.sectors, p.kind, p.uuid, p.attrs, p.fstype, p.name
        );
    }
    s
}

fn hash(text: &str) -> String {
    let h = text.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{h:016x}")
}

fn swap_mib(ram_mib: u64, root_bytes: u64) -> u64 {
    let ram = ram_mib.next_multiple_of(1024).clamp(2048, 8192);
    ram.min((root_bytes >> 20) / 8)
}

/// Cuts new partitions from the start of a free region; root gets the rest.
struct Region {
    at: u64,
    end: u64,
    mib: u64,
}

impl Region {
    fn new(start: u64, sectors: u64, sector: u64) -> Self {
        let mib = (1 << 20) / sector;
        Self {
            at: start.next_multiple_of(mib),
            end: (start + sectors) / mib * mib,
            mib,
        }
    }

    fn take(&mut self, size_mib: u64) -> Slot {
        let slot = Slot::New {
            start: self.at,
            sectors: size_mib * self.mib,
        };
        self.at += size_mib * self.mib;
        slot
    }

    fn rest(&self) -> u64 {
        self.end.saturating_sub(self.at)
    }
}

/// What has to be created besides root, in MiB.
#[derive(Default)]
struct Need {
    bios_boot: bool,
    esp: bool,
    boot: bool,
}

impl Need {
    fn mib(&self) -> u64 {
        u64::from(self.bios_boot) + u64::from(self.esp) * ESP_MIB + u64::from(self.boot) * BOOT_MIB
    }

    fn count(&self) -> usize {
        usize::from(self.boot) + 1
    }
}

struct Built {
    layout: Layout,
    changes: Vec<String>,
    losing: Vec<String>,
    warnings: Vec<String>,
}

fn fill(layout: &mut Layout, need: &Need, mut region: Region, sector: u64, ram: u64) {
    if need.bios_boot {
        layout.bios_boot = Some(region.take(1));
    }
    if need.esp {
        layout.esp = Some(region.take(ESP_MIB));
    }
    if need.boot {
        layout.boot = Some(region.take(BOOT_MIB));
    }
    layout.swap_mib = swap_mib(ram, region.rest() * sector);
    layout.root = Slot::New {
        start: region.at,
        sectors: region.rest(),
    };
}

/// The EFI System Partition to reuse, or why a new one is needed.
fn pick_esp(disk: &Disk, warnings: &mut Vec<String>) -> Option<String> {
    let esps: Vec<&Part> = disk.partitions.iter().filter(|p| p.esp.is_some()).collect();
    let usable = esps.iter().find(|p| {
        p.esp
            .as_ref()
            .is_some_and(|e| !e.has_debian && e.free_bytes >= ESP_NEEDS)
    });
    if usable.is_none() && !esps.is_empty() {
        warnings.push(
            "The existing EFI System Partition is too full or already holds another Linux boot \
             loader, so NexusOS makes its own second one. The existing one is left as it is."
                .into(),
        );
    }
    usable.map(|p| p.path.clone())
}

fn check_table_matches_firmware(disk: &Disk, uefi: bool) -> Result<(), Refusal> {
    match (disk.table.as_str(), uefi) {
        ("dos", true) => refuse(
            "legacy-windows",
            "This disk uses the old MBR layout, but the installer was started in UEFI mode. \
             Restart, open the boot menu and pick the USB stick without \"UEFI\" in its name. \
             (Or convert Windows with mbr2gpt first.) Nothing was changed.",
        ),
        ("gpt", false) if disk.partitions.iter().any(|p| p.kind == ESP_GUID) => refuse(
            "uefi-windows",
            "The system on this disk starts in UEFI mode, but the installer was started in \
             legacy (BIOS) mode. Restart, open the boot menu and pick the entry for the USB \
             stick that says \"UEFI\". Nothing was changed.",
        ),
        ("gpt" | "dos", _) => Ok(()),
        _ => refuse(
            "no-table",
            "This disk has no partition table. Choose \"erase disk\".",
        ),
    }
}

fn check_dynamic(disk: &Disk) -> Result<(), Refusal> {
    let dynamic = disk.partitions.iter().any(|p| {
        DYNAMIC_GUIDS.contains(&p.kind.as_str()) || (disk.table == "dos" && p.kind == "42")
    });
    if dynamic {
        return refuse(
            "dynamic-disk",
            "This disk is a Windows dynamic disk or part of Storage Spaces. NexusOS cannot be \
             installed beside it. In Windows, move your data off and convert it back to a basic \
             disk, or choose another disk. Nothing was changed.",
        );
    }
    Ok(())
}

/// Free MBR slots (an extended partition counts as used; we add primaries only).
fn check_mbr_slots(disk: &Disk, need: &Need) -> Result<(), Refusal> {
    let used = disk.partitions.iter().filter(|p| p.number <= 4).count();
    if disk.table == "dos" && used + need.count() > 4 {
        return refuse(
            "mbr-full",
            "This disk already has too many partitions for its old MBR layout (at most 4). \
             In Windows, delete a partition you do not need, then try again. Nothing was changed.",
        );
    }
    Ok(())
}

/// GRUB embeds itself before the first partition on MBR disks.
fn check_mbr_gap(disk: &Disk, uefi: bool) -> Result<(), Refusal> {
    let first = disk
        .partitions
        .iter()
        .map(|p| p.start)
        .min()
        .unwrap_or(u64::MAX);
    if !uefi && disk.table == "dos" && first < 2048 {
        return refuse(
            "mbr-gap",
            "The first partition starts too close to the beginning of the disk to add a boot \
             menu. NexusOS cannot be installed beside this system. Nothing was changed.",
        );
    }
    Ok(())
}

fn need_for(disk: &Disk, answers: &Answers, uefi: bool, esp: &Option<String>) -> Need {
    Need {
        bios_boot: !uefi
            && disk.table == "gpt"
            && !disk.partitions.iter().any(|p| p.kind == BIOS_BOOT_GUID),
        esp: uefi && esp.is_none(),
        boot: answers.encrypt,
    }
}

fn base_layout(disk: &Disk, uefi: bool, esp: Option<String>) -> Layout {
    Layout {
        disk: disk.path.clone(),
        uefi,
        table: disk.table.clone(),
        wipe: false,
        shrink: None,
        bios_boot: None,
        esp: esp.map(Slot::Existing),
        boot: None,
        root: Slot::New {
            start: 0,
            sectors: 0,
        },
        swap_mib: 0,
        dual_boot: true,
        hand: None,
    }
}

fn erase(probe: &Probe, disk: &Disk, answers: &Answers) -> Result<Built, Refusal> {
    let uefi = probe.firmware == "uefi";
    let need = Need {
        bios_boot: !uefi,
        esp: uefi,
        boot: answers.encrypt,
    };
    let mib = (1 << 20) / disk.sector;
    // Leave room for the backup table at the end.
    let total = disk.bytes / disk.sector - mib;
    if total * disk.sector < (need.mib() + MIN_NEXUS_GIB * 1024) << 20 {
        return refuse(
            "too-small",
            format!("This disk is too small. NexusOS needs about {MIN_NEXUS_GIB} GB."),
        );
    }
    let mut layout = base_layout(disk, uefi, None);
    layout.table = "gpt".into();
    layout.wipe = true;
    layout.dual_boot = false;
    fill(
        &mut layout,
        &need,
        Region::new(mib, total - mib, disk.sector),
        disk.sector,
        probe.ram_mib,
    );
    let mut changes = vec![format!(
        "ERASE the whole disk {} ({} {}). Everything on it is lost.",
        disk.path,
        disk.model,
        human(disk.bytes)
    )];
    changes.extend(
        disk.partitions
            .iter()
            .map(|p| format!("  destroyed: {}", describe(disk, p))),
    );
    let losing = changes.clone();
    Ok(Built {
        layout,
        changes,
        losing,
        warnings: Vec::new(),
    })
}

/// ntfsresize cannot be interrupted safely, so a flat battery is a real risk.
pub const ON_BATTERY: &str = "The computer runs on its battery. Plug in the charger, then try \
     again. If the power fails while a system is being made smaller, it can need a repair. \
     Nothing was changed.";

const BITLOCKER_NOTE: &str = "BitLocker is on: keep its recovery key at hand. Windows may ask \
     for it after the boot menu changes. If it does, start Windows from the computer's own boot \
     menu instead.";

const WAY_OUT: &str = "Make free space inside that system or in Windows, then choose \
     \"Free space\". Nothing was changed.";

/// The system a partition holds, by the name people know it.
fn system_of<'a>(disk: &'a Disk, part: &str) -> Option<&'a System> {
    disk.systems.iter().find(|s| s.part == part)
}

/// What can be taken from one system.
struct Room<'a> {
    part: &'a Part,
    name: String,
    linux: bool,
    /// Size of the file system now, and the least it can be.
    volume: u64,
    min: u64,
    keep_free_gib: u64,
}

fn room_in_windows<'a>(disk: &'a Disk, from: Option<&str>) -> Result<Room<'a>, Refusal> {
    let chosen = disk
        .partitions
        .iter()
        .filter(|p| p.windows || p.bitlocker)
        .filter(|p| from.is_none_or(|f| p.path == f))
        .max_by_key(|p| p.sectors);
    if disk.partitions.iter().any(|p| p.bitlocker) {
        return refuse(
            "bitlocker",
            "BitLocker (device encryption) is on, so Windows cannot be made smaller from here. \
             In Windows, open Disk Management, right-click drive C:, choose \"Shrink Volume\" \
             (this works with BitLocker on), then install into the free space. Keep the \
             BitLocker recovery key at hand. Nothing was changed.",
        );
    }
    let Some(win) = chosen.filter(|p| p.windows) else {
        return refuse(
            "no-windows",
            "No Windows installation was found on this disk. Nothing was changed.",
        );
    };
    let (volume, min) = match &win.ntfs {
        Some(Ntfs::Ok { volume, min }) => (*volume, *min),
        Some(Ntfs::Hibernated) => {
            return refuse(
                "hibernated",
                "Windows is hibernated or uses Fast Startup. Start Windows, turn off Fast Startup \
                 (Control Panel, Power Options, \"Choose what the power buttons do\"), then choose \
                 Shut down, not Restart or Sleep. Nothing was changed.",
            )
        }
        Some(Ntfs::Dirty) => {
            return refuse(
                "dirty",
                "The Windows disk was not closed cleanly or is waiting for a check. Start \
                 Windows, run \"chkdsk c: /f\" as administrator, restart Windows once so the check \
                 runs, then shut it down. Nothing was changed.",
            )
        }
        other => {
            let why = match other {
                Some(Ntfs::Broken(why)) => why.as_str(),
                _ => "it could not be read",
            };
            return refuse(
                "damaged",
                format!("The Windows disk has errors ({why}). Start Windows and run \"chkdsk c: /f\". Nothing was changed."),
            );
        }
    };
    Ok(Room {
        part: win,
        name: win.windows_name.clone().unwrap_or_else(|| "Windows".into()),
        linux: false,
        volume,
        min,
        keep_free_gib: MIN_WINDOWS_FREE_GIB,
    })
}

/// Only an ext4 file system that was shut down cleanly is made smaller.
fn room_in_linux<'a>(disk: &'a Disk, from: Option<&str>) -> Result<Room<'a>, Refusal> {
    let linux = |p: &&Part| system_of(disk, &p.path).is_some_and(|s| s.kind == "linux");
    let Some(part) = disk
        .partitions
        .iter()
        .filter(linux)
        .filter(|p| from.is_none_or(|f| p.path == f))
        .max_by_key(|p| p.sectors)
    else {
        return refuse(
            "no-linux",
            "No other Linux was found there. Nothing was changed.",
        );
    };
    let name = system_of(disk, &part.path).map_or_else(|| "Linux".into(), |s| s.name.clone());
    let why = match part.fstype.as_str() {
        "ext4" => None,
        "crypto_LUKS" => Some("is encrypted"),
        "LVM2_member" => Some("uses LVM volumes"),
        "btrfs" => Some("uses the btrfs file system"),
        _ => Some("uses a file system that cannot be made smaller here"),
    };
    if let Some(why) = why {
        return refuse("linux-layout", format!("{name} {why}. {WAY_OUT}"));
    }
    if disk.partitions.iter().any(|p| p.fstype == "swsuspend") {
        return refuse(
            "linux-hibernated",
            "A Linux on this disk is hibernated. Start it, shut it down completely, then try again. Nothing was changed.",
        );
    }
    let Some(ext) = part.ext.as_ref().filter(|e| e.clean && e.min > 0) else {
        return refuse(
            "linux-damaged",
            format!("The disk of {name} has errors or was not shut down cleanly. Start it once and shut it down, then try again. Nothing was changed."),
        );
    };
    Ok(Room {
        part,
        name,
        linux: true,
        volume: ext.size,
        min: ext.min,
        keep_free_gib: MIN_LINUX_FREE_GIB,
    })
}

/// How much can be taken, in bytes: (the least NexusOS needs, the most there is).
fn limits(disk: &Disk, room: &Room, need: &Need) -> Result<(u64, u64, u64), Refusal> {
    let win = room.part;
    let keep = room.min.saturating_add(room.keep_free_gib * GIB);
    // Unused space right after it joins what we free.
    let next = disk
        .partitions
        .iter()
        .map(|p| p.start)
        .filter(|s| *s > win.start)
        .min()
        .unwrap_or(disk.last_lba + 1)
        .min(disk.last_lba + 1);
    let gap = next.saturating_sub(win.start + win.sectors) * disk.sector;
    let spare = room.volume.saturating_sub(keep) + gap;
    let least = MIN_NEXUS_GIB * GIB + (need.mib() << 20);
    if spare < least {
        let name = &room.name;
        return refuse(
            "too-full",
            format!(
                "{name} has too little free space. NexusOS needs {} and {name} must keep {} \
                 free, but only {} can be taken. Delete files or uninstall programs there, \
                 then try again. Nothing was changed.",
                human(least),
                human(room.keep_free_gib * GIB),
                human(spare)
            ),
        );
    }
    Ok((least, spare, next))
}

fn alongside(probe: &Probe, disk: &Disk, answers: &Answers) -> Result<Built, Refusal> {
    let uefi = probe.firmware == "uefi";
    check_dynamic(disk)?;
    let room = match answers.mode {
        Mode::AlongsideLinux => room_in_linux(disk, answers.from.as_deref())?,
        _ => room_in_windows(disk, answers.from.as_deref())?,
    };
    // Resizing cannot be interrupted, so no battery at all here.
    if probe.on_battery {
        return refuse("on-battery", ON_BATTERY);
    }
    check_table_matches_firmware(disk, uefi)?;
    check_mbr_gap(disk, uefi)?;

    let mut warnings = Vec::new();
    let esp = if uefi {
        pick_esp(disk, &mut warnings)
    } else {
        None
    };
    let need = need_for(disk, answers, uefi, &esp);
    check_mbr_slots(disk, &need)?;

    let (least, spare, next) = limits(disk, &room, &need)?;
    let wanted = match answers.size_gib {
        Some(g) => g.saturating_mul(GIB),
        None => (spare / 2).max(least),
    };
    if wanted < least || wanted > spare {
        return refuse(
            "size",
            format!(
                "Choose a size between {} and {}.",
                least.div_ceil(GIB),
                spare / GIB
            ),
        );
    }

    let mib = (1 << 20) / disk.sector;
    let (old, name) = (room.part, &room.name);
    let old_end = old.start + old.sectors;
    let region_end = next.max(old_end) / mib * mib;
    let new_end = ((region_end - wanted / disk.sector) / mib * mib).min(old_end);
    let new_sectors = new_end - old.start;
    let mut layout = base_layout(disk, uefi, esp);
    let mut changes = vec![format!("Back up the partition table of {}.", disk.path)];
    if new_sectors < old.sectors {
        layout.shrink = Some(Shrink {
            path: old.path.clone(),
            number: old.number,
            old_sectors: old.sectors,
            new_sectors,
            fs_bytes: new_sectors * disk.sector,
            linux: room.linux,
        });
        changes.push(format!(
            "Make {name} on {} smaller: {} -> {}. None of its files are removed.",
            old.path,
            human(old.sectors * disk.sector),
            human(new_sectors * disk.sector)
        ));
        warnings.push("Back up your important files before changing partitions.".into());
        warnings.push(format!(
            "Keep the charger plugged in and do not turn the computer off. Making {name} smaller is not safe to interrupt: a power cut then can leave it needing a repair."
        ));
        if !room.linux {
            warnings.push(
                "Windows will check its disk once the next time it starts. Let it finish.".into(),
            );
        }
    }
    fill(
        &mut layout,
        &need,
        Region::new(new_end, region_end - new_end, disk.sector),
        disk.sector,
        probe.ram_mib,
    );
    Ok(Built {
        layout,
        changes,
        losing: Vec::new(),
        warnings,
    })
}

fn free_space(probe: &Probe, disk: &Disk, answers: &Answers) -> Result<Built, Refusal> {
    let uefi = probe.firmware == "uefi";
    check_dynamic(disk)?;
    check_table_matches_firmware(disk, uefi)?;
    check_mbr_gap(disk, uefi)?;
    let mut warnings = Vec::new();
    let esp = if uefi {
        pick_esp(disk, &mut warnings)
    } else {
        None
    };
    let need = need_for(disk, answers, uefi, &esp);
    check_mbr_slots(disk, &need)?;
    let least = MIN_NEXUS_GIB * GIB + (need.mib() << 20);
    let Some(&(start, sectors)) = disk.free.iter().max_by_key(|f| f.1) else {
        return refuse(
            "no-space",
            "There is no unused space on this disk. Nothing was changed.",
        );
    };
    if sectors * disk.sector < least {
        return refuse(
            "no-space",
            format!(
                "The largest unused space is {}, but NexusOS needs {}. Nothing was changed.",
                human(sectors * disk.sector),
                human(least)
            ),
        );
    }
    let mut use_sectors = sectors;
    if let Some(g) = answers.size_gib {
        let wanted = g.saturating_mul(GIB);
        if wanted < least || wanted > sectors * disk.sector {
            return refuse(
                "size",
                format!(
                    "Choose a size between {} and {}.",
                    least.div_ceil(GIB),
                    sectors * disk.sector / GIB
                ),
            );
        }
        use_sectors = wanted / disk.sector;
    }
    let mut layout = base_layout(disk, uefi, esp);
    layout.dual_boot = !disk.systems.is_empty();
    fill(
        &mut layout,
        &need,
        Region::new(start, use_sectors, disk.sector),
        disk.sector,
        probe.ram_mib,
    );
    Ok(Built {
        layout,
        changes: vec![
            format!("Back up the partition table of {}.", disk.path),
            "Use only unused space. No existing partition is changed or formatted.".into(),
        ],
        losing: Vec::new(),
        warnings,
    })
}

fn manual(probe: &Probe, disk: &Disk, answers: &Answers) -> Result<Built, Refusal> {
    let uefi = probe.firmware == "uefi";
    check_dynamic(disk)?;
    check_table_matches_firmware(disk, uefi)?;
    check_mbr_gap(disk, uefi)?;
    let m = &answers.manual;
    let part = |path: &str| -> Result<&Part, Refusal> {
        match disk.partitions.iter().find(|p| p.path == path) {
            Some(p) if p.in_use => refuse("in-use", format!("{path} is in use.")),
            Some(p) => Ok(p),
            None => refuse(
                "no-partition",
                format!("{path} is not a partition of {}.", disk.path),
            ),
        }
    };
    let formattable = |p: &Part, least: u64| -> Result<(), Refusal> {
        if p.windows
            || p.bitlocker
            || p.fstype == "swsuspend"
            || p.esp.is_some()
            || p.kind == ESP_GUID
            || p.kind == BIOS_BOOT_GUID
        {
            return refuse(
                "protected",
                format!(
                    "{} holds Windows, boot files or a hibernated system and will not be formatted.",
                    p.path
                ),
            );
        }
        if p.sectors * disk.sector < least {
            return refuse(
                "too-small",
                format!(
                    "{} is too small: at least {} is needed.",
                    p.path,
                    human(least)
                ),
            );
        }
        Ok(())
    };
    let root = part(&m.root)?;
    formattable(root, MIN_NEXUS_GIB * GIB)?;

    let mut layout = base_layout(disk, uefi, None);
    layout.root = Slot::Existing(root.path.clone());
    layout.swap_mib = swap_mib(probe.ram_mib, root.sectors * disk.sector);
    layout.dual_boot = !disk.systems.is_empty();
    let mut warnings = Vec::new();
    if uefi {
        let Some(path) = &m.esp else {
            return refuse("no-esp", "Choose the EFI System Partition to use.");
        };
        match &part(path)?.esp {
            Some(e) if e.free_bytes >= ESP_NEEDS => {
                if e.has_debian {
                    warnings.push(format!(
                        "The boot menu already in EFI/debian on {path} is replaced."
                    ));
                }
            }
            Some(_) => return refuse("esp-full", format!("{path} has less than 30 MB free.")),
            None => return refuse("no-esp", format!("{path} is not an EFI System Partition.")),
        }
        layout.esp = Some(Slot::Existing(path.clone()));
    } else if disk.table == "gpt" && !disk.partitions.iter().any(|p| p.kind == BIOS_BOOT_GUID) {
        return refuse("no-bios-boot", "Starting in BIOS mode from this disk needs a 1 MB \"BIOS boot\" partition. Create one, or use another install choice.");
    }
    match (&m.boot, answers.encrypt) {
        (Some(path), _) => {
            let boot = part(path)?;
            formattable(boot, 500 << 20)?;
            if boot.path == root.path {
                return refuse(
                    "same-partition",
                    "/boot and / must be different partitions.",
                );
            }
            layout.boot = Some(Slot::Existing(path.clone()));
        }
        (None, true) => return refuse("no-boot", "Encryption needs a separate /boot partition."),
        (None, false) => {}
    }
    let mut changes = vec![format!(
        "FORMAT {} as the NexusOS system. Its contents are lost.",
        describe(disk, root)
    )];
    if let Some(Slot::Existing(p)) = &layout.boot {
        changes.push(format!("FORMAT {p} as /boot. Its contents are lost."));
    }
    let losing = changes.clone();
    Ok(Built {
        layout,
        changes,
        losing,
        warnings,
    })
}

/// Partitions by hand: everything asked for must be possible.
fn by_hand(probe: &Probe, disk: &Disk, answers: &Answers) -> Result<Built, Refusal> {
    if disk.table.is_empty() {
        check_table_matches_firmware(disk, probe.firmware == "uefi")?;
    }
    let found = hand::preview(
        probe,
        disk,
        &answers.manual.changes,
        answers.encrypt,
        &answers.username,
    );
    if let Some(r) = found
        .invalid
        .into_iter()
        .map(|(_, r)| r)
        .chain(found.missing)
        .next()
    {
        return Err(r);
    }
    let mut changes = vec![format!("Back up the partition table of {}.", disk.path)];
    changes.extend(found.lines.iter().map(|l| l.english()));
    let losing = found
        .lines
        .iter()
        .filter(|l| l.loses())
        .map(|l| l.english())
        .collect();
    Ok(Built {
        layout: found.layout,
        changes,
        losing,
        warnings: found.warnings,
    })
}

/// The changes that follow from the layout, the same for every mode.
fn rest_of_changes(disk: &Disk, a: &Answers, l: &Layout, c: &mut Vec<String>) {
    let size = |s: &Slot| match s {
        Slot::New { sectors, .. } => human(sectors * disk.sector),
        Slot::Existing(p) => p.clone(),
    };
    if let Some(h) = &l.hand {
        if a.encrypt {
            c.push("Encrypt NexusOS and what is new or formatted for it (LUKS2). One passphrase is asked at every start and cannot be recovered.".into());
        }
        let swap = if l.swap_mib > 0 {
            format!(", with a {} MB swap file", l.swap_mib)
        } else {
            String::new()
        };
        let mounted: Vec<&str> = h
            .extras
            .iter()
            .filter_map(|e| e.mount.filter(|m| *m != Use::Swap).map(Use::path))
            .collect();
        let also = match mounted.as_slice() {
            [] => String::new(),
            list => format!(" Set up {} at every start.", list.join(" and ")),
        };
        c.push(format!(
            "Copy NexusOS onto the system partition{swap}.{also}"
        ));
    } else {
        if let Some(s @ Slot::New { .. }) = &l.bios_boot {
            c.push(format!("Create a {} BIOS boot partition.", size(s)));
        }
        match &l.esp {
            Some(s @ Slot::New { .. }) => {
                c.push(format!("Create a {} EFI System Partition.", size(s)))
            }
            Some(Slot::Existing(p)) => c.push(format!(
                "Keep the EFI System Partition {p}; add NexusOS files to it without formatting it."
            )),
            None => {}
        }
        if let Some(s @ Slot::New { .. }) = &l.boot {
            c.push(format!(
                "Create a {} /boot partition (ext4, not encrypted).",
                size(s)
            ));
        }
        if let s @ Slot::New { .. } = &l.root {
            c.push(format!("Create a {} NexusOS partition.", size(s)));
        }
        if a.encrypt {
            c.push("Encrypt the NexusOS partition (LUKS2). The passphrase is asked at every start and cannot be recovered.".into());
        }
        c.push(format!(
            "Format it as ext4 and copy NexusOS onto it, with a {} MB swap file.",
            l.swap_mib
        ));
    }
    c.push(format!(
        "Set language {}, keyboard {}, time zone {}, computer name \"{}\". The hardware clock keeps local time, like Windows.",
        a.locale, a.keyboard.layout, a.timezone, a.hostname
    ));
    c.push(format!(
        "Create the administrator \"{}\" with zsh. The root account stays locked.",
        a.username
    ));
    if a.nvidia == Nvidia::Proprietary {
        c.push("Download and install NVIDIA's own graphics driver (needs internet).".into());
    }
    if a.microsoft_fonts {
        c.push("Download and install Microsoft's core fonts, whose licence you accepted (needs internet).".into());
    }
    c.push(if l.uefi {
        "Install the boot menu (GRUB with Debian's signed shim) and start it first. Other boot entries are kept.".into()
    } else {
        format!("Install the boot menu (GRUB) into the start of {}.", l.disk)
    });
    if l.dual_boot {
        c.push("Add the other systems to the boot menu.".into());
    }
}

pub fn plan(probe: &Probe, answers: &Answers) -> Result<Plan, Refusal> {
    if let Err(message) = answers.check() {
        return refuse("answers", message);
    }
    let Some(disk) = probe.disks.iter().find(|d| d.path == answers.disk) else {
        return refuse("no-disk", format!("There is no disk {}.", answers.disk));
    };
    if disk.live_medium {
        return refuse(
            "live-medium",
            "That is the disk NexusOS is running from. Choose another one.",
        );
    }
    if disk.read_only {
        return refuse("read-only", "That disk is read-only.");
    }
    if let Some(busy) = disk.partitions.iter().find(|p| p.in_use) {
        return refuse(
            "in-use",
            format!("{} is in use. Close anything using it first.", busy.path),
        );
    }
    if probe.on_battery && probe.battery_percent.is_some_and(|p| p < MIN_BATTERY) {
        return refuse(
            "on-battery",
            format!("The battery is below {MIN_BATTERY} % and no charger is plugged in. Plug it in, then try again. Nothing was changed."),
        );
    }
    let mut built = match answers.mode {
        Mode::EraseDisk => erase(probe, disk, answers),
        Mode::AlongsideWindows | Mode::AlongsideLinux => alongside(probe, disk, answers),
        Mode::UseFreeSpace => free_space(probe, disk, answers),
        Mode::Manual if answers.manual.changes.is_empty() => manual(probe, disk, answers),
        Mode::Manual => by_hand(probe, disk, answers),
    }?;
    rest_of_changes(disk, answers, &built.layout, &mut built.changes);
    if answers.nvidia == Nvidia::Proprietary {
        if probe.secure_boot {
            built.warnings.push("Secure Boot is on: the NVIDIA driver loads only after you enrol its key. After installing, run \"sudo mokutil --import /var/lib/dkms/mok.pub\", restart, and choose \"Enroll MOK\".".into());
        }
        if !probe.nvidia_gpu {
            built
                .warnings
                .push("No NVIDIA graphics card was detected.".into());
        }
    }
    let names = |list: &mut Vec<String>, disk: &Disk| {
        list.extend(disk.systems.iter().map(|s| s.name.clone()))
    };
    let (mut keeps, mut erases) = (Vec::new(), Vec::new());
    for d in probe.disks.iter().filter(|d| !d.live_medium) {
        if d.path == disk.path && built.layout.wipe {
            names(&mut erases, d);
        } else {
            names(&mut keeps, d);
        }
    }
    // A manual choice may delete or format a system.
    if answers.mode == Mode::Manual {
        let gone: Vec<&String> = match &built.layout.hand {
            Some(h) => h.erased.iter().collect(),
            None => match &built.layout.root {
                Slot::Existing(root) => vec![root],
                Slot::New { .. } => Vec::new(),
            },
        };
        for path in gone {
            if let Some(s) = system_of(disk, path) {
                keeps.retain(|k| *k != s.name);
                erases.push(s.name.clone());
            }
        }
    }
    if !keeps.is_empty() {
        built
            .changes
            .push(format!("Left as they are: {}.", keeps.join(", ")));
    }
    if !built.layout.wipe && disk.partitions.iter().any(|p| p.bitlocker) {
        built.warnings.push(BITLOCKER_NOTE.into());
    }
    let fingerprint = fingerprint(disk);
    let bound =
        serde_json::to_string(&(&built.layout, answers, &fingerprint)).map_err(|e| Refusal {
            code: "internal",
            message: e.to_string(),
        })?;
    Ok(Plan {
        token: hash(&bound),
        fingerprint,
        changes: built.changes,
        losing: built.losing,
        warnings: built.warnings,
        keeps,
        erases,
        layout: built.layout,
        answers: answers.clone(),
    })
}

/// One thing that can be chosen for a disk, or why it cannot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Choice {
    pub mode: Mode,
    /// The partition room is taken from, and its system's name.
    pub from: Option<String>,
    pub name: String,
    pub min_gib: u64,
    pub max_gib: u64,
    pub default_gib: u64,
    pub refusal: Option<Why>,
}

/// A refusal as it travels to the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Why {
    pub code: String,
    pub message: String,
}

/// Stand-in answers to ask `plan` whether a choice is possible.
fn trial(disk: &str, mode: Mode, from: Option<String>) -> Answers {
    Answers {
        mode,
        disk: disk.into(),
        from,
        size_gib: None,
        manual: Default::default(),
        encrypt: false,
        full_name: "A".into(),
        username: "a".into(),
        hostname: "a".into(),
        locale: "en_US.UTF-8".into(),
        keyboard: crate::answers::Keyboard {
            layout: "us".into(),
            variant: String::new(),
        },
        timezone: "Etc/UTC".into(),
        nvidia: Nvidia::Nouveau,
        clock_12h: false,
        microsoft_fonts: false,
    }
}

/// Every choice for one disk, with the limits of its size.
pub fn choices(probe: &Probe, disk: &Disk) -> Vec<Choice> {
    let mut list = Vec::new();
    let mut add = |mode: Mode, from: Option<String>, name: String| {
        let outcome = plan(probe, &trial(&disk.path, mode, from.clone()));
        let mut choice = Choice {
            mode,
            from: from.clone(),
            name,
            min_gib: 0,
            max_gib: 0,
            default_gib: 0,
            refusal: None,
        };
        // Manual is offered whenever the disk can be touched at all.
        match outcome {
            Ok(p) => {
                let sectors = match p.layout.root {
                    Slot::New { sectors, .. } => sectors,
                    Slot::Existing(_) => 0,
                };
                let now = (sectors * disk.sector) / GIB;
                let (least, most) = match mode {
                    Mode::AlongsideWindows | Mode::AlongsideLinux => {
                        let room = if mode == Mode::AlongsideLinux {
                            room_in_linux(disk, from.as_deref())
                        } else {
                            room_in_windows(disk, from.as_deref())
                        };
                        let need = Need {
                            esp: matches!(p.layout.esp, Some(Slot::New { .. })),
                            bios_boot: p.layout.bios_boot.is_some(),
                            boot: false,
                        };
                        room.and_then(|r| limits(disk, &r, &need))
                            .map_or((0, 0), |(a, b, _)| (a, b))
                    }
                    _ => {
                        let free = disk.free.iter().map(|f| f.1).max().unwrap_or(0);
                        (MIN_NEXUS_GIB * GIB, free * disk.sector)
                    }
                };
                if matches!(mode, Mode::EraseDisk) {
                    choice.default_gib = now;
                } else {
                    choice.min_gib = least.div_ceil(GIB);
                    choice.max_gib = most / GIB;
                    choice.default_gib = match mode {
                        Mode::UseFreeSpace => choice.max_gib,
                        _ => (choice.max_gib / 2).max(choice.min_gib),
                    };
                }
            }
            Err(r) => {
                choice.refusal = Some(Why {
                    code: r.code.into(),
                    message: r.message,
                })
            }
        }
        list.push(choice);
    };
    for s in &disk.systems {
        let from = (!s.part.is_empty()).then(|| s.part.clone());
        match s.kind.as_str() {
            "windows" => add(Mode::AlongsideWindows, from, s.name.clone()),
            "linux" => add(Mode::AlongsideLinux, from, s.name.clone()),
            _ => {}
        }
    }
    add(Mode::UseFreeSpace, None, String::new());
    add(Mode::EraseDisk, None, String::new());
    list
}

/// Fills in the choices of every disk, for the window.
pub fn add_choices(probe: &mut Probe) {
    let found: Vec<_> = probe.disks.iter().map(|d| choices(probe, d)).collect();
    for (disk, list) in probe.disks.iter_mut().zip(found) {
        disk.choices = list;
    }
}

#[cfg(test)]
mod tests;
