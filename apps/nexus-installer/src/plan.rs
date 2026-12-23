//! Turns facts and answers into an ordered list of changes, or a refusal in
//! plain words. Pure: it reads and writes nothing.

use crate::answers::{Answers, Mode, Nvidia};
use crate::parse::Ntfs;
use crate::probe::{Disk, Part, Probe, BIOS_BOOT_GUID, DYNAMIC_GUIDS, ESP_GUID};
use serde::{Deserialize, Serialize};

pub const MIN_NEXUS_GIB: u64 = 24;
/// Free space Windows keeps after being shrunk.
pub const MIN_WINDOWS_FREE_GIB: u64 = 20;
const ESP_MIB: u64 = 512;
const BOOT_MIB: u64 = 1024;
/// What our files need on an existing EFI System Partition.
const ESP_NEEDS: u64 = 20 << 20;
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
    /// New size of the NTFS file system: exactly the new partition, so that its
    /// backup boot sector lands in the partition's last sector, where Windows
    /// and ntfsfix look for it.
    pub ntfs_bytes: u64,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    /// Pass this to `apply --confirm`.
    pub token: String,
    pub fingerprint: String,
    pub changes: Vec<String>,
    pub warnings: Vec<String>,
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
        "Windows".to_string()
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
    Ok(Built {
        layout,
        changes,
        warnings: Vec::new(),
    })
}

/// ntfsresize cannot be interrupted safely, so a flat battery is a real risk.
pub const ON_BATTERY: &str = "The computer runs on its battery. Plug in the charger, then try \
     again. If the power fails while Windows is being made smaller, Windows can need a repair. \
     Nothing was changed.";

fn alongside(probe: &Probe, disk: &Disk, answers: &Answers) -> Result<Built, Refusal> {
    let uefi = probe.firmware == "uefi";
    check_dynamic(disk)?;
    if disk.partitions.iter().any(|p| p.bitlocker) {
        return refuse(
            "bitlocker",
            "BitLocker (device encryption) is turned on. In Windows, open Settings, search for \
             \"BitLocker\" or \"Device encryption\", turn it off, wait until decryption has \
             finished, then shut Windows down and try again. Nothing was changed.",
        );
    }
    let Some(win) = disk
        .partitions
        .iter()
        .filter(|p| p.windows)
        .max_by_key(|p| p.sectors)
    else {
        return refuse(
            "no-windows",
            "No Windows installation was found on this disk. Nothing was changed.",
        );
    };
    if probe.on_battery {
        return refuse("on-battery", ON_BATTERY);
    }
    check_table_matches_firmware(disk, uefi)?;
    check_mbr_gap(disk, uefi)?;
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

    let mut warnings = Vec::new();
    let esp = if uefi {
        pick_esp(disk, &mut warnings)
    } else {
        None
    };
    let need = need_for(disk, answers, uefi, &esp);
    check_mbr_slots(disk, &need)?;

    let mib = (1 << 20) / disk.sector;
    let keep = min.saturating_add(MIN_WINDOWS_FREE_GIB * GIB);
    // Unused space right after Windows joins what we free.
    let next = disk
        .partitions
        .iter()
        .map(|p| p.start)
        .filter(|s| *s > win.start)
        .min()
        .unwrap_or(disk.last_lba + 1)
        .min(disk.last_lba + 1);
    let gap = next.saturating_sub(win.start + win.sectors) * disk.sector;
    let spare = volume.saturating_sub(keep) + gap;
    let least = MIN_NEXUS_GIB * GIB + (need.mib() << 20);
    if spare < least {
        return refuse(
            "too-full",
            format!(
                "Windows has too little free space. NexusOS needs {} and Windows must keep {} \
                 free, but only {} can be taken. Delete files or uninstall programs in Windows, \
                 then try again. Nothing was changed.",
                human(least),
                human(MIN_WINDOWS_FREE_GIB * GIB),
                human(spare)
            ),
        );
    }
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

    let old_end = win.start + win.sectors;
    let region_end = next.max(old_end) / mib * mib;
    let new_end = ((region_end - wanted / disk.sector) / mib * mib).min(old_end);
    let new_sectors = new_end - win.start;
    let mut layout = base_layout(disk, uefi, esp);
    if new_sectors < win.sectors {
        layout.shrink = Some(Shrink {
            path: win.path.clone(),
            number: win.number,
            old_sectors: win.sectors,
            new_sectors,
            ntfs_bytes: new_sectors * disk.sector,
        });
    }
    fill(
        &mut layout,
        &need,
        Region::new(new_end, region_end - new_end, disk.sector),
        disk.sector,
        probe.ram_mib,
    );

    let changes = vec![
        format!("Back up the partition table of {}.", disk.path),
        format!(
            "Make Windows on {} smaller: {} -> {}. No Windows files are removed.",
            win.path,
            human(win.sectors * disk.sector),
            human(new_sectors * disk.sector)
        ),
    ];
    warnings.push("Back up your important files before changing partitions.".into());
    warnings.push("Keep the charger plugged in. If the power fails while Windows is being made smaller, Windows must repair its disk (chkdsk) before you use it again.".into());
    warnings
        .push("Windows will check its disk once the next time it starts. Let it finish.".into());
    Ok(Built {
        layout,
        changes,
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
    if disk.partitions.iter().any(|p| p.bitlocker) {
        warnings.push("BitLocker is on: Windows may ask for its recovery key after the boot menu changes. Find the key first.".into());
    }
    Ok(Built {
        layout,
        changes: vec![
            format!("Back up the partition table of {}.", disk.path),
            "Use only unused space. No existing partition is changed or formatted.".into(),
        ],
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
            || p.esp.is_some()
            || p.kind == ESP_GUID
            || p.kind == BIOS_BOOT_GUID
        {
            return refuse(
                "protected",
                format!(
                    "{} holds Windows or boot files and will not be formatted.",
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
            Some(_) => return refuse("esp-full", format!("{path} has less than 20 MB free.")),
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
    Ok(Built {
        layout,
        changes,
        warnings,
    })
}

/// The changes that follow from the layout, the same for every mode.
fn rest_of_changes(disk: &Disk, a: &Answers, l: &Layout, c: &mut Vec<String>) {
    let size = |s: &Slot| match s {
        Slot::New { sectors, .. } => human(sectors * disk.sector),
        Slot::Existing(p) => p.clone(),
    };
    if let Some(s @ Slot::New { .. }) = &l.bios_boot {
        c.push(format!("Create a {} BIOS boot partition.", size(s)));
    }
    match &l.esp {
        Some(s @ Slot::New { .. }) => c.push(format!("Create a {} EFI System Partition.", size(s))),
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
        c.push("Add the other systems, including Windows, to the boot menu.".into());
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
    let mut built = match answers.mode {
        Mode::EraseDisk => erase(probe, disk, answers),
        Mode::AlongsideWindows => alongside(probe, disk, answers),
        Mode::UseFreeSpace => free_space(probe, disk, answers),
        Mode::Manual => manual(probe, disk, answers),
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
        warnings: built.warnings,
        layout: built.layout,
        answers: answers.clone(),
    })
}

#[cfg(test)]
mod tests;
