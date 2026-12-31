//! Partitions by hand. The user's wishes are carried out one after another on
//! a copy of the disk; what cannot be done is refused in words and left out.
//! Pure, like the rest of the planner: the window uses it to draw the disk and
//! the engine uses it again, on its own probe, to plan.

use super::{
    check_dynamic, check_mbr_gap, check_table_matches_firmware, human, pick_esp, refuse, swap_mib,
    system_of, Layout, Refusal, Shrink, Slot, BOOT_MIB, ESP_MIB, GIB, MIN_LINUX_FREE_GIB,
    MIN_NEXUS_GIB, MIN_WINDOWS_FREE_GIB, ON_BATTERY,
};
use crate::answers::{Change, Fs, PartRef, Use};
use crate::parse::Ntfs;
use crate::probe::{free_regions, Disk, Part, Probe, BIOS_BOOT_GUID, ESP_GUID};
use serde::{Deserialize, Serialize};

const LINUX_GUID: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";
const HOME_GUID: &str = "933AC7E1-2EB4-4F13-B844-0E14E2AEF915";
const SWAP_GUID: &str = "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F";
/// Room other files keep on a partition that is made smaller.
const MIN_DATA_FREE_GIB: u64 = 1;
/// The smallest partition offered for each use, in MiB.
pub fn least_mib(mount: Use) -> u64 {
    match mount {
        Use::Root => MIN_NEXUS_GIB * 1024,
        Use::Home | Use::Data => 1024,
        Use::Boot => 500,
        Use::Swap => 512,
    }
}

/// One new partition of the table to be written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPart {
    pub number: u32,
    pub start: u64,
    pub sectors: u64,
    /// GPT type GUID, or MBR type in hex.
    pub kind: String,
    pub name: String,
}

/// A partition besides `/`, `/boot` and the boot partitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extra {
    pub slot: Slot,
    pub mount: Option<Use>,
    pub fs: Fs,
    pub format: bool,
}

/// What the by-hand choice adds to the layout.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hand {
    pub shrinks: Vec<Shrink>,
    /// Numbers of the partitions that are deleted.
    pub deletes: Vec<u32>,
    pub creates: Vec<NewPart>,
    pub root_fs: Fs,
    pub extras: Vec<Extra>,
    /// The account's number, when a kept home asks for one.
    pub uid: Option<u32>,
    /// Paths of partitions whose contents are lost.
    pub erased: Vec<String>,
}

/// A partition the engine adds by itself, because starting needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auto {
    BiosBoot,
    Esp,
    Boot,
}

/// A piece of the disk as it would be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub start: u64,
    pub sectors: u64,
    pub number: u32,
    /// Of an existing partition; empty for free space and new ones.
    pub path: String,
    pub free: bool,
    pub new: bool,
    pub auto: Option<Auto>,
    /// Which change made a new partition.
    pub change: Option<usize>,
    pub mount: Option<Use>,
    pub format: Option<Fs>,
    pub shrunk: bool,
}

/// One line of "What will change".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Delete {
        path: String,
        name: String,
        bytes: u64,
    },
    Shrink {
        path: String,
        name: String,
        from: u64,
        to: u64,
    },
    Format {
        path: String,
        name: String,
        fs: Fs,
        mount: Option<Use>,
    },
    Use {
        path: String,
        name: String,
        mount: Use,
    },
    New {
        mount: Use,
        bytes: u64,
        fs: Fs,
    },
    Auto {
        auto: Auto,
        bytes: u64,
    },
    Esp {
        path: String,
    },
}

impl What {
    /// True when something that is there now is lost.
    pub fn loses(&self) -> bool {
        matches!(self, What::Delete { .. } | What::Format { .. })
    }

    pub fn english(&self) -> String {
        let as_what = |mount: Use| match mount {
            Use::Root => "the NexusOS system (/)",
            Use::Home => "home files (/home)",
            Use::Boot => "boot files (/boot)",
            Use::Swap => "swap",
            Use::Data => "other files (/data)",
        };
        match self {
            What::Delete { path, name, bytes } => format!(
                "DELETE {path} ({name}, {}). Everything on it is lost.",
                human(*bytes)
            ),
            What::Shrink { path, name, from, to } => format!(
                "Make {name} on {path} smaller: {} -> {}. None of its files are removed.",
                human(*from),
                human(*to)
            ),
            What::Format { path, name, fs, mount } => {
                let kind = match mount {
                    Some(Use::Swap) => "swap",
                    _ => fs.name(),
                };
                let what = mount.map_or(String::new(), |m| format!(" for {}", as_what(m)));
                format!("FORMAT {path} ({name}) as {kind}{what}. Its contents are lost.")
            }
            What::Use { path, name, mount } => format!(
                "Use {path} ({name}) for {}. Its files are kept.",
                as_what(*mount)
            ),
            What::New { mount, bytes, fs } => {
                let kind = match mount {
                    Use::Swap => String::new(),
                    Use::Boot => ", ext4".into(),
                    _ => format!(", {}", fs.name()),
                };
                format!("New partition for {}: {}{kind}.", as_what(*mount), human(*bytes))
            }
            What::Auto { auto, bytes } => {
                let what = match auto {
                    Auto::BiosBoot => "BIOS boot partition",
                    Auto::Esp => "EFI System Partition",
                    Auto::Boot => "/boot partition (ext4, not encrypted)",
                };
                format!("Also create a {} {what}, which starting needs.", human(*bytes))
            }
            What::Esp { path } => format!(
                "Keep the EFI System Partition {path}; add NexusOS files to it without formatting it."
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Preview {
    /// The disk as it would be, free space included, in order.
    pub items: Vec<Item>,
    pub lines: Vec<What>,
    /// Changes that cannot be made (they are left out), and why.
    pub invalid: Vec<(usize, Refusal)>,
    /// What still has to be chosen before installing.
    pub missing: Vec<Refusal>,
    pub warnings: Vec<String>,
    pub layout: Layout,
}

/// The id by which a partition is recognised.
pub fn part_id(disk: &Disk, p: &Part) -> String {
    if disk.table == "dos" || p.uuid.is_empty() {
        format!("{}-{}", disk.table_id, p.number)
    } else {
        p.uuid.clone()
    }
}

pub fn part_ref(disk: &Disk, p: &Part) -> PartRef {
    PartRef {
        path: p.path.clone(),
        id: part_id(disk, p),
        start: p.start,
        sectors: p.sectors,
    }
}

/// The last part of a path, which the user types to lose it.
pub fn short(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn extended(disk: &Disk, p: &Part) -> bool {
    disk.table == "dos" && matches!(p.kind.as_str(), "5" | "f" | "85")
}

fn has_extended(disk: &Disk) -> bool {
    disk.partitions.iter().any(|p| extended(disk, p))
}

fn is_esp(p: &Part) -> bool {
    p.esp.is_some() || p.kind == ESP_GUID || p.kind == "ef"
}

/// The name people know a partition's contents by.
pub fn name_of(disk: &Disk, p: &Part) -> String {
    if let Some(s) = system_of(disk, &p.path) {
        s.name.clone()
    } else if is_esp(p) {
        "boot files".into()
    } else if !p.label.is_empty() {
        p.label.clone()
    } else if !p.fstype.is_empty() {
        p.fstype.clone()
    } else {
        "no file system".into()
    }
}

/// Never deleted, formatted or made smaller.
pub fn protected(disk: &Disk, p: &Part) -> Option<Refusal> {
    let why = if is_esp(p) {
        "holds the files that start this computer's systems"
    } else if p.kind == BIOS_BOOT_GUID {
        "is needed to start this computer"
    } else if p.fstype == "swsuspend" {
        "holds a hibernated system; start it and shut it down first"
    } else if extended(disk, p) {
        "holds other partitions"
    } else if p.in_use {
        "is in use"
    } else {
        return None;
    };
    Some(Refusal {
        code: "protected",
        message: format!("{} {why}. It is left as it is.", p.path),
    })
}

/// The least a partition can be made, in bytes, or why it cannot be.
pub fn smallest(disk: &Disk, p: &Part) -> Result<u64, Refusal> {
    if let Some(r) = protected(disk, p) {
        return Err(r);
    }
    let name = name_of(disk, p);
    if p.bitlocker {
        return refuse(
            "bitlocker",
            "BitLocker (device encryption) is on, so this partition cannot be made smaller from \
             here. In Windows, use Disk Management, \"Shrink Volume\".",
        );
    }
    match (p.fstype.as_str(), &p.ntfs, &p.ext) {
        ("ntfs", Some(Ntfs::Ok { min, .. }), _) => {
            let keep = if p.windows {
                MIN_WINDOWS_FREE_GIB
            } else {
                MIN_DATA_FREE_GIB
            };
            Ok(min.saturating_add(keep * GIB))
        }
        ("ntfs", Some(Ntfs::Hibernated), _) => refuse(
            "hibernated",
            "Windows is hibernated or uses Fast Startup. Start Windows, turn off Fast Startup and \
             shut it down.",
        ),
        ("ntfs", Some(Ntfs::Dirty), _) => refuse(
            "dirty",
            "The Windows disk was not closed cleanly. Start Windows, let it check the disk, then \
             shut it down.",
        ),
        ("ext4", _, Some(e)) if e.clean && e.min > 0 => {
            if disk.partitions.iter().any(|x| x.fstype == "swsuspend") {
                return refuse(
                    "linux-hibernated",
                    "A Linux on this disk is hibernated. Start it and shut it down first.",
                );
            }
            let keep = if p.linux.is_some() {
                MIN_LINUX_FREE_GIB
            } else {
                MIN_DATA_FREE_GIB
            };
            Ok(e.min.saturating_add(keep * GIB))
        }
        ("ext4", _, _) => refuse(
            "linux-damaged",
            format!("The disk of {name} has errors or was not shut down cleanly."),
        ),
        ("ntfs", _, _) => refuse(
            "damaged",
            "The Windows disk has errors. Start Windows and run \"chkdsk c: /f\".",
        ),
        _ => refuse(
            "cannot-shrink",
            format!("{name} on {} cannot be made smaller here.", p.path),
        ),
    }
}

/// A file system can be made with what the live system carries.
fn offered(probe: &Probe, fs: Fs) -> Result<(), Refusal> {
    if fs == Fs::Ext4 || probe.filesystems.iter().any(|f| f == fs.name()) {
        Ok(())
    } else {
        refuse(
            "no-mkfs",
            format!("This system cannot make {} file systems.", fs.name()),
        )
    }
}

struct Copy<'a> {
    probe: &'a Probe,
    disk: &'a Disk,
    mib: u64,
    items: Vec<Item>,
    /// Existing partitions a change already names.
    named: Vec<String>,
}

impl Copy<'_> {
    fn free(&self) -> Vec<(u64, u64)> {
        let used: Vec<_> = self.items.iter().map(|i| (i.start, i.sectors)).collect();
        let d = self.disk;
        free_regions(d.first_lba, d.last_lba, d.sector, &used)
    }

    fn taken(&self, mount: Use) -> Result<(), Refusal> {
        if self.items.iter().any(|i| i.mount == Some(mount)) {
            return refuse(
                "same-use",
                format!("Another partition is already used for {}.", mount.path()),
            );
        }
        Ok(())
    }

    fn big_enough(&self, mount: Use, sectors: u64) -> Result<(), Refusal> {
        let least = least_mib(mount) << 20;
        if sectors.saturating_mul(self.disk.sector) < least {
            return refuse(
                "too-small",
                format!("{} needs at least {}.", mount.path(), human(least)),
            );
        }
        Ok(())
    }

    fn may_change_table(&self) -> Result<(), Refusal> {
        if has_extended(self.disk) {
            return refuse(
                "mbr-logical",
                "This disk has logical partitions (an old MBR layout). Partitions are not made, \
                 deleted or made smaller on it here; use Windows' Disk Management.",
            );
        }
        Ok(())
    }

    fn existing(&mut self, r: &PartRef) -> Result<(&Part, usize), Refusal> {
        let Some(p) = self.disk.partitions.iter().find(|p| p.path == r.path) else {
            return refuse(
                "changed",
                format!("{} is not a partition of {}.", r.path, self.disk.path),
            );
        };
        if part_id(self.disk, p) != r.id || p.start != r.start || p.sectors != r.sectors {
            return refuse(
                "changed",
                format!(
                    "{} is not as it was when it was chosen. Start again.",
                    r.path
                ),
            );
        }
        if self.named.contains(&r.path) {
            return refuse("twice", format!("{} is listed twice.", r.path));
        }
        let Some(i) = self.items.iter().position(|i| i.path == r.path) else {
            return refuse("changed", format!("{} is not there.", r.path));
        };
        Ok((p, i))
    }

    fn typed(p: &Part, typed: &str) -> Result<(), Refusal> {
        if typed.trim() != short(&p.path) {
            return refuse(
                "confirm",
                format!("Type {} to lose what is on it.", short(&p.path)),
            );
        }
        Ok(())
    }

    fn number(&self) -> Result<u32, Refusal> {
        let most = if self.disk.table == "dos" { 4 } else { 128 };
        match (1..=most).find(|n| self.items.iter().all(|i| i.number != *n)) {
            Some(n) => Ok(n),
            None if self.disk.table == "dos" => refuse(
                "mbr-full",
                "This disk can have 4 partitions at most (old MBR layout). Delete one you do \
                 not need first.",
            ),
            None => refuse("gpt-full", "This disk cannot have more partitions."),
        }
    }

    fn create(
        &mut self,
        start: u64,
        mib: u64,
        change: Option<usize>,
        auto: Option<Auto>,
    ) -> Result<usize, Refusal> {
        self.may_change_table()?;
        let number = self.number()?;
        let sectors = mib.saturating_mul(self.mib);
        let inside = self.free().iter().any(|&(at, len)| {
            start >= at && start.saturating_add(sectors) <= at + len && sectors > 0
        });
        if !start.is_multiple_of(self.mib) || !inside {
            return refuse("no-room", "There is not that much free space there.");
        }
        if self.disk.table == "dos" && start + sectors > u64::from(u32::MAX) {
            return refuse(
                "mbr-reach",
                "An old MBR layout cannot reach that far into the disk.",
            );
        }
        self.items.push(Item {
            start,
            sectors,
            number,
            path: String::new(),
            free: false,
            new: true,
            auto,
            change,
            mount: None,
            format: None,
            shrunk: false,
        });
        Ok(self.items.len() - 1)
    }

    fn change(&mut self, n: usize, change: &Change) -> Result<(), Refusal> {
        match change {
            Change::Keep { part } => {
                let path = self.existing(part)?.0.path.clone();
                self.named.push(path);
            }
            Change::Delete { part, typed } => {
                let disk = self.disk;
                let (p, i) = self.existing(part)?;
                if let Some(r) = protected(disk, p) {
                    return Err(r);
                }
                Self::typed(p, typed)?;
                let path = p.path.clone();
                self.may_change_table()?;
                self.items.remove(i);
                self.named.push(path);
            }
            Change::Set {
                part,
                shrink_mib,
                format,
                mount,
                typed,
            } => {
                let (probe, disk, mib) = (self.probe, self.disk, self.mib);
                let (p, i) = self.existing(part)?;
                let p = p.clone();
                let mut sectors = p.sectors;
                if let Some(size) = shrink_mib {
                    if format.is_some() {
                        return refuse("shrink-format", "Formatting does not need a smaller size.");
                    }
                    let least = smallest(disk, &p)?;
                    if probe.on_battery {
                        return refuse("on-battery", ON_BATTERY);
                    }
                    let end = p.start.saturating_add(size.saturating_mul(mib)) / mib * mib;
                    sectors = end.saturating_sub(p.start);
                    if sectors >= p.sectors || sectors * disk.sector < least {
                        return refuse(
                            "size",
                            format!(
                                "Choose a size between {} and {} GB.",
                                least.div_ceil(GIB),
                                p.sectors * disk.sector / GIB
                            ),
                        );
                    }
                    self.may_change_table()?;
                }
                if format.is_some() {
                    if let Some(r) = protected(disk, &p) {
                        return Err(r);
                    }
                    if !p.fstype.is_empty() || system_of(disk, &p.path).is_some() {
                        Self::typed(&p, typed)?;
                    }
                }
                if let Some(fs) = *format {
                    offered(probe, fs)?;
                }
                if let Some(mount) = *mount {
                    if let Some(r) = protected(disk, &p) {
                        return Err(r);
                    }
                    self.taken(mount)?;
                    self.big_enough(mount, sectors)?;
                    if format.is_none() {
                        if !matches!(mount, Use::Home | Use::Data) {
                            return refuse(
                                "must-format",
                                format!(
                                    "A partition used for {} is always formatted.",
                                    mount.path()
                                ),
                            );
                        }
                        if p.windows || p.linux.is_some() {
                            return refuse(
                                "holds-system",
                                format!(
                                    "{} holds {}. Format it, or choose another partition.",
                                    p.path,
                                    name_of(disk, &p)
                                ),
                            );
                        }
                        if !matches!(p.fstype.as_str(), "ext4" | "btrfs" | "xfs") {
                            return refuse(
                                "cannot-keep",
                                format!(
                                    "The files on {} cannot be kept for this use; format it.",
                                    p.path
                                ),
                            );
                        }
                        if mount == Use::Home && p.folders.iter().any(|f| f.0.starts_with('@')) {
                            return refuse(
                                "subvolumes",
                                format!(
                                    "{} uses btrfs subvolumes and cannot be taken as home. Use it \
                                     for other files, or format it.",
                                    p.path
                                ),
                            );
                        }
                    } else if mount == Use::Boot && *format != Some(Fs::Ext4) {
                        return refuse("boot-ext4", "/boot is always ext4.");
                    }
                }
                let item = &mut self.items[i];
                item.shrunk = sectors < item.sectors;
                item.sectors = sectors;
                item.format = *format;
                item.mount = *mount;
                self.named.push(p.path);
            }
            Change::Create {
                start,
                mib,
                mount,
                fs,
            } => {
                offered(self.probe, *fs)?;
                if *mount == Use::Boot && *fs != Fs::Ext4 {
                    return refuse("boot-ext4", "/boot is always ext4.");
                }
                self.taken(*mount)?;
                self.big_enough(*mount, mib.saturating_mul(self.mib))?;
                let i = self.create(*start, *mib, Some(n), None)?;
                (self.items[i].mount, self.items[i].format) = (Some(*mount), Some(*fs));
            }
        }
        Ok(())
    }
}

/// The account number for a kept home: the one of the folder with the user's
/// name, else one that owns nothing there.
fn account(home: &Part, username: &str) -> Result<u32, Refusal> {
    let others = |uid: u32| {
        home.folders
            .iter()
            .any(|(name, owner)| name != username && *owner == uid)
    };
    match home.folders.iter().find(|f| f.0 == username) {
        Some(&(_, uid)) if (1000..60000).contains(&uid) && !others(uid) => Ok(uid),
        Some(&(_, uid)) => refuse(
            "home-owner",
            format!(
                "The home partition has a folder \"{username}\" that belongs to account number \
                 {uid}, which cannot be given to you. Choose another account name, or format the \
                 partition."
            ),
        ),
        None => Ok((1000..60000).find(|u| !others(*u)).unwrap_or(1000)),
    }
}

pub fn preview(
    probe: &Probe,
    disk: &Disk,
    changes: &[Change],
    encrypt: bool,
    username: &str,
) -> Preview {
    let uefi = probe.firmware == "uefi";
    let mib = (1 << 20) / disk.sector.max(512);
    let mut copy = Copy {
        probe,
        disk,
        mib,
        items: disk
            .partitions
            .iter()
            .map(|p| Item {
                start: p.start,
                sectors: p.sectors,
                number: p.number,
                path: p.path.clone(),
                free: false,
                new: false,
                auto: None,
                change: None,
                mount: None,
                format: None,
                shrunk: false,
            })
            .collect(),
        named: Vec::new(),
    };
    let mut invalid = Vec::new();
    for (n, change) in changes.iter().enumerate() {
        if let Err(r) = copy.change(n, change) {
            invalid.push((n, r));
        }
    }

    let mut missing = Vec::new();
    let mut warnings = Vec::new();
    let mut need = |r: Result<(), Refusal>| {
        if let Err(r) = r {
            missing.push(r);
        }
    };
    need(check_dynamic(disk));
    need(check_table_matches_firmware(disk, uefi));
    need(check_mbr_gap(disk, uefi));
    if !copy.items.iter().any(|i| i.mount == Some(Use::Root)) {
        need(refuse(
            "no-root",
            "Choose one partition for the NexusOS system.",
        ));
    }

    // What starting needs and nobody chose.
    let esp = if uefi {
        pick_esp(disk, &mut warnings)
    } else {
        None
    };
    let mut autos = Vec::new();
    if !uefi && disk.table == "gpt" && !disk.partitions.iter().any(|p| p.kind == BIOS_BOOT_GUID) {
        autos.push((Auto::BiosBoot, 1));
    }
    if uefi && esp.is_none() {
        autos.push((Auto::Esp, ESP_MIB));
    }
    if encrypt && !copy.items.iter().any(|i| i.mount == Some(Use::Boot)) {
        autos.push((Auto::Boot, BOOT_MIB));
    }
    for (auto, size) in autos {
        let room = copy.free().into_iter().find(|f| f.1 >= size * mib);
        let made = room.map(|(at, _)| copy.create(at, size, None, Some(auto)));
        match made {
            Some(Ok(i)) => {
                if auto == Auto::Boot {
                    (copy.items[i].mount, copy.items[i].format) = (Some(Use::Boot), Some(Fs::Ext4));
                }
            }
            Some(Err(r)) => need(Err(r)),
            None => need(refuse(
                "no-boot-room",
                format!("Leave {size} MB of free space for what starting needs."),
            )),
        }
    }

    // The layout and the words, from the finished copy.
    let mut layout = super::base_layout(disk, uefi, esp.clone());
    let mut hand = Hand::default();
    let mut lines = Vec::new();
    let part_of = |path: &str| disk.partitions.iter().find(|p| p.path == path);
    for p in &disk.partitions {
        if copy.items.iter().all(|i| i.path != p.path) {
            hand.deletes.push(p.number);
            hand.erased.push(p.path.clone());
            lines.push(What::Delete {
                path: p.path.clone(),
                name: name_of(disk, p),
                bytes: p.sectors * disk.sector,
            });
        }
    }
    copy.items.sort_by_key(|i| i.start);
    for item in &copy.items {
        let bytes = item.sectors * disk.sector;
        let old = part_of(&item.path).filter(|_| !item.new);
        let slot = match old {
            Some(p) => Slot::Existing(p.path.clone()),
            None => Slot::New {
                start: item.start,
                sectors: item.sectors,
            },
        };
        let fs = item
            .format
            .unwrap_or_else(|| match old.map(|p| p.fstype.as_str()) {
                Some("btrfs") => Fs::Btrfs,
                Some("xfs") => Fs::Xfs,
                _ => Fs::Ext4,
            });
        match old {
            Some(p) => {
                let name = name_of(disk, p);
                if item.shrunk {
                    hand.shrinks.push(Shrink {
                        path: p.path.clone(),
                        number: p.number,
                        old_sectors: p.sectors,
                        new_sectors: item.sectors,
                        fs_bytes: bytes,
                        linux: p.fstype == "ext4",
                    });
                    lines.push(What::Shrink {
                        path: p.path.clone(),
                        name: name.clone(),
                        from: p.sectors * disk.sector,
                        to: bytes,
                    });
                }
                if item.format.is_some() {
                    hand.erased.push(p.path.clone());
                    lines.push(What::Format {
                        path: p.path.clone(),
                        name,
                        fs,
                        mount: item.mount,
                    });
                } else if let Some(mount) = item.mount {
                    lines.push(What::Use {
                        path: p.path.clone(),
                        name,
                        mount,
                    });
                }
            }
            None => {
                let kind = match (item.auto, item.mount) {
                    (Some(Auto::BiosBoot), _) => (BIOS_BOOT_GUID, "BIOS boot"),
                    (Some(Auto::Esp), _) => (ESP_GUID, "EFI system partition"),
                    (_, Some(Use::Boot)) => (LINUX_GUID, "NexusOS boot"),
                    (_, Some(Use::Root)) => (LINUX_GUID, "NexusOS"),
                    (_, Some(Use::Home)) => (HOME_GUID, "NexusOS home"),
                    (_, Some(Use::Swap)) => (SWAP_GUID, "NexusOS swap"),
                    _ => (LINUX_GUID, "NexusOS data"),
                };
                let dos = match item.mount {
                    Some(Use::Swap) => "82",
                    _ => "83",
                };
                let gpt = disk.table == "gpt";
                hand.creates.push(NewPart {
                    number: item.number,
                    start: item.start,
                    sectors: item.sectors,
                    kind: if gpt { kind.0 } else { dos }.into(),
                    name: if gpt { kind.1 } else { "" }.into(),
                });
                match (item.auto, item.mount) {
                    (Some(auto), _) => lines.push(What::Auto { auto, bytes }),
                    (None, Some(mount)) => lines.push(What::New { mount, bytes, fs }),
                    _ => {}
                }
            }
        }
        match (item.auto, item.mount) {
            (Some(Auto::BiosBoot), _) => layout.bios_boot = Some(slot),
            (Some(Auto::Esp), _) => layout.esp = Some(slot),
            (_, Some(Use::Root)) => {
                layout.root = slot;
                hand.root_fs = fs;
                let ram = swap_mib(probe.ram_mib, bytes);
                layout.swap_mib = ram;
            }
            (_, Some(Use::Boot)) => layout.boot = Some(slot),
            (_, mount) if mount.is_some() || item.format.is_some() => hand.extras.push(Extra {
                slot,
                mount,
                fs,
                format: item.format.is_some(),
            }),
            _ => {}
        }
    }
    if hand.extras.iter().any(|e| e.mount == Some(Use::Swap)) {
        layout.swap_mib = 0;
    }
    if let Some(path) = &esp {
        lines.push(What::Esp { path: path.clone() });
    }

    // Swap that another system used keeps its id (see `apply`).
    let kept_home = hand
        .extras
        .iter()
        .find(|e| e.mount == Some(Use::Home) && !e.format);
    if let Some(Extra {
        slot: Slot::Existing(path),
        ..
    }) = kept_home
    {
        if let Some(p) = part_of(path) {
            match account(p, username) {
                Ok(uid) => hand.uid = Some(uid),
                Err(r) => missing.push(r),
            }
        }
        if encrypt {
            warnings.push(format!(
                "{path} keeps its files and stays unencrypted: only what is new or formatted is encrypted."
            ));
        }
    }
    if !hand.shrinks.is_empty() {
        warnings.push("Back up your important files before changing partitions.".into());
        warnings.push("Keep the charger plugged in and do not turn the computer off. Making a system smaller is not safe to interrupt.".into());
        if hand.shrinks.iter().any(|s| !s.linux) {
            warnings.push(
                "Windows will check its disk once the next time it starts. Let it finish.".into(),
            );
        }
    }
    let lost_linux = disk
        .systems
        .iter()
        .any(|s| s.kind == "linux" && hand.erased.contains(&s.part));
    if !uefi && lost_linux {
        warnings.push("The boot menu of this computer may belong to the Linux you remove. If the installation stops before its end, start from the USB stick again.".into());
    }

    let mut items = copy.items.clone();
    items.extend(copy.free().into_iter().map(|(start, sectors)| Item {
        start,
        sectors,
        number: 0,
        path: String::new(),
        free: true,
        new: false,
        auto: None,
        change: None,
        mount: None,
        format: None,
        shrunk: false,
    }));
    items.sort_by_key(|i| i.start);
    layout.dual_boot = disk.systems.iter().any(|s| !hand.erased.contains(&s.part));
    layout.hand = Some(hand);
    Preview {
        items,
        lines,
        invalid,
        missing,
        warnings,
        layout,
    }
}

/// "Suggest for me": in the largest free space, a 60 GB system and the rest
/// for home files; one system partition when there is less than 100 GB.
pub fn suggest(probe: &Probe, disk: &Disk, encrypt: bool) -> Result<Vec<Change>, Refusal> {
    let mib = (1 << 20) / disk.sector.max(512);
    let Some((start, sectors)) = disk.free.iter().copied().max_by_key(|f| f.1) else {
        return refuse(
            "no-space",
            "There is no free space. Make a system smaller first.",
        );
    };
    // Leave room for what starting needs, which goes in front.
    let empty = preview(probe, disk, &[], encrypt, "");
    let autos: u64 = empty
        .items
        .iter()
        .filter(|i| i.auto.is_some())
        .map(|i| i.sectors / mib)
        .sum();
    let start = start + autos * mib;
    let room = (sectors / mib).saturating_sub(autos);
    if room < least_mib(Use::Root) {
        return refuse(
            "no-space",
            format!(
                "The free space is too small: NexusOS needs {MIN_NEXUS_GIB} GB. Make a system \
                 smaller first."
            ),
        );
    }
    let create = |start, size, mount| Change::Create {
        start,
        mib: size,
        mount,
        fs: Fs::Ext4,
    };
    let system = 60 * 1024;
    let changes = if room < 100 * 1024 {
        vec![create(start, room, Use::Root)]
    } else {
        vec![
            create(start, system, Use::Root),
            create(start + system * mib, room - system, Use::Home),
        ]
    };
    Ok(changes)
}
