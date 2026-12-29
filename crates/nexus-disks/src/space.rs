//! How much room is left, and when that is worth saying. Only file systems on
//! disks of this computer are looked at, never a network folder, a live
//! system, a read-only disk or a removable one.

use std::path::{Path, PathBuf};

const GB: u64 = 1_000_000_000;
const MB: u64 = 1_000_000;

/// A separate `/boot` up to this size is watched with limits of its own.
pub const BOOT_MOST: u64 = 4 * GB;

/// File systems that lie on a disk here. Everything else (network, overlay,
/// memory, squashfs, sshfs) is left alone.
const LOCAL: [&str; 13] = [
    "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "jfs", "bcachefs", "vfat", "exfat", "ntfs3",
    "fuseblk", "zfs",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// The one disk, or the system's when the home folder has its own.
    System,
    /// The home folder's own disk.
    Home,
    /// A small `/boot` of its own: full, it stops updates.
    Boot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    pub what: What,
    pub at: PathBuf,
    /// Bytes a normal user can still use.
    pub free: u64,
    /// Those and the used ones.
    pub all: u64,
}

impl Room {
    /// Below this it is nearly full: a tenth free, and never more than 5 GB.
    /// Early on purpose, while saving and updates still work, since nothing is
    /// ever deleted for the person and they need time to choose. The cap keeps
    /// a big disk from being told with hundreds of GB left, the tenth a small
    /// one from being "full" all the time. `/boot` needs room for one more
    /// start-up file.
    pub fn low(&self) -> u64 {
        match self.what {
            What::Boot => 200 * MB,
            _ => (self.all / 10).min(5 * GB),
        }
    }

    /// Below this it is said once more: 1 %, never more than 500 MB.
    pub fn very_low(&self) -> u64 {
        match self.what {
            What::Boot => 80 * MB,
            _ => (self.all / 100).min(500 * MB),
        }
    }

    /// 0: enough room, 1: nearly full, 2: almost nothing left.
    pub fn level(&self) -> u8 {
        u8::from(self.free < self.low()) + u8::from(self.free < self.very_low())
    }

    /// What was said counts until this much is free again: twice the limit,
    /// so that a disk at the edge is not told again and again.
    pub fn enough_again(&self) -> bool {
        self.free >= self.low() * 2
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub dev: String,
    pub point: PathBuf,
    pub fstype: String,
    pub source: String,
    pub read_only: bool,
}

/// Spaces and the like are written as `\040`.
fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let octal = (bytes[i] == b'\\')
            .then(|| field.get(i + 1..i + 4))
            .flatten()
            .and_then(|o| u8::from_str_radix(o, 8).ok());
        out.push(octal.unwrap_or(bytes[i]));
        i += if octal.is_some() { 4 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `/proc/self/mountinfo`.
pub fn mounts(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (before, after) = line.split_once(" - ")?;
            let before: Vec<&str> = before.split(' ').collect();
            let after: Vec<&str> = after.split(' ').collect();
            let read_only = |options: &str| options.split(',').any(|o| o == "ro");
            Some(Mount {
                dev: (*before.get(2)?).to_owned(),
                point: unescape(before.get(4)?).into(),
                read_only: read_only(before.get(5)?) || after.get(2).is_some_and(|o| read_only(o)),
                fstype: (*after.first()?).to_owned(),
                source: unescape(after.get(1)?),
            })
        })
        .collect()
}

fn local(m: &Mount) -> bool {
    !m.read_only
        && LOCAL.contains(&m.fstype.as_str())
        && (m.source.starts_with("/dev/") || m.fstype == "zfs")
}

/// The file system a path is on: the deepest mount above it, and of two at the
/// same place the later one, which hides the other.
fn on<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    mounts
        .iter()
        .filter(|m| path.starts_with(&m.point))
        .max_by_key(|m| m.point.components().count())
}

/// Which file systems to look at. Two folders of one disk count once.
pub fn watched<'a>(
    mounts: &'a [Mount],
    home: &Path,
    removable: impl Fn(&Mount) -> bool,
) -> Vec<(What, &'a Mount)> {
    let ours = |m: &&Mount| local(m) && !removable(m);
    let root = on(mounts, Path::new("/")).filter(ours);
    let mut out: Vec<(What, &Mount)> = root.into_iter().map(|m| (What::System, m)).collect();
    let seen = |out: &[(What, &Mount)], m: &Mount| out.iter().any(|(_, o)| o.source == m.source);
    if let Some(m) = on(mounts, home).filter(ours)
        && !seen(&out, m)
    {
        out.push((What::Home, m));
    }
    let boot = Path::new("/boot");
    if let Some(m) = on(mounts, boot).filter(ours).filter(|m| m.point == boot)
        && !seen(&out, m)
    {
        out.push((What::Boot, m));
    }
    out
}

/// A USB stick or a card, as the kernel says.
fn removable(m: &Mount) -> bool {
    let Ok(device) = std::fs::canonicalize(&m.source) else {
        return false;
    };
    let Some(name) = device.file_name() else {
        return false;
    };
    let Ok(sys) = std::fs::canonicalize(Path::new("/sys/class/block").join(name)) else {
        return false;
    };
    // A partition has no such file; its disk, one folder up, has.
    let flag = std::fs::read_to_string(sys.join("removable"))
        .or_else(|_| std::fs::read_to_string(sys.join("../removable")));
    flag.is_ok_and(|f| f.trim() == "1")
}

/// The room on the system, the home folder and `/boot`, as it is now.
pub fn rooms(home: &Path) -> Vec<Room> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let mounts = mounts(&text);
    let home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_owned());
    watched(&mounts, &home, removable)
        .into_iter()
        .filter_map(|(what, m)| {
            let s = rustix::fs::statvfs(&m.point).ok()?;
            let free = s.f_bavail * s.f_frsize;
            // Without what is kept for the system.
            let all = (s.f_blocks.saturating_sub(s.f_bfree) + s.f_bavail) * s.f_frsize;
            (all > 0 && (what != What::Boot || all <= BOOT_MOST)).then(|| Room {
                what,
                at: m.point.clone(),
                free,
                all,
            })
        })
        .collect()
}

/// `3.1 GB`, `240 MB`.
pub fn size(bytes: u64) -> String {
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else {
        format!("{} MB", bytes / MB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(all: u64, free: u64) -> Room {
        Room {
            what: What::System,
            at: "/".into(),
            free,
            all,
        }
    }

    #[test]
    fn limits_for_small_and_huge_disks() {
        for (all, low, very_low) in [
            (20 * GB, 2 * GB, 200 * MB),
            (32 * GB, 3200 * MB, 320 * MB),
            (64 * GB, 5 * GB, 500 * MB),
            (100 * GB, 5 * GB, 500 * MB),
            (512 * GB, 5 * GB, 500 * MB),
            (8000 * GB, 5 * GB, 500 * MB),
        ] {
            let r = room(all, 0);
            assert_eq!((r.low(), r.very_low()), (low, very_low), "{all}");
            assert_eq!(room(all, low).level(), 0);
            assert_eq!(room(all, low - 1).level(), 1);
            assert_eq!(room(all, very_low - 1).level(), 2);
            assert!(!room(all, 2 * low - 1).enough_again());
            assert!(room(all, 2 * low).enough_again());
        }
        let mut boot = room(GB, 199 * MB);
        boot.what = What::Boot;
        assert_eq!(boot.level(), 1);
        boot.free = 79 * MB;
        assert_eq!(boot.level(), 2);
    }

    const TABLE: &str = "\
29 1 254:0 / / rw,relatime shared:1 - ext4 /dev/sda2 rw
30 29 8:3 / /home rw,relatime - ext4 /dev/sda3 rw
31 29 8:1 / /boot rw,relatime - ext4 /dev/sda1 rw
32 29 0:50 / /home/me/nas rw - cifs //nas/share rw
33 29 8:17 / /media/me/My\\040Stick rw - vfat /dev/sdb1 rw
";

    fn points(table: &str, home: &str) -> Vec<(What, String)> {
        let m = mounts(table);
        watched(&m, Path::new(home), |_| false)
            .into_iter()
            .map(|(w, m)| (w, m.point.display().to_string()))
            .collect()
    }

    #[test]
    fn the_system_home_and_boot_are_watched() {
        use What::{Boot, Home, System};
        let at = |w, p: &str| (w, p.to_owned());
        assert_eq!(
            points(TABLE, "/home/me"),
            [at(System, "/"), at(Home, "/home"), at(Boot, "/boot")]
        );
        assert_eq!(mounts(TABLE)[4].point, Path::new("/media/me/My Stick"));
        // Two folders of one btrfs disk count once.
        let btrfs = "1 0 0:30 /@ / rw - btrfs /dev/sda2 rw\n\
                     2 1 0:31 /@home /home rw - btrfs /dev/sda2 rw\n";
        assert_eq!(points(btrfs, "/home/me"), [at(System, "/")]);
    }

    #[test]
    fn network_live_read_only_and_removable_disks_are_left_alone() {
        for table in [
            "1 0 0:30 / / rw - overlay overlay rw",
            "1 0 0:30 / / rw - nfs4 server:/root rw",
            "1 0 8:1 / / ro,relatime - ext4 /dev/sda1 rw",
            "1 0 8:1 / / rw,relatime - ext4 /dev/sda1 ro,errors=remount-ro",
            "1 0 0:30 / / rw - tmpfs tmpfs rw",
            "1 0 0:30 / / rw - fuse.sshfs me@host: rw",
        ] {
            assert_eq!(points(table, "/home/me"), [], "{table}");
        }
        let m = mounts(TABLE);
        let none = watched(&m, Path::new("/home/me"), |_| true);
        assert!(none.is_empty());
        let nas = points(TABLE, "/home/me/nas");
        assert!(!nas.iter().any(|(w, _)| *w == What::Home), "{nas:?}");
    }

    #[test]
    fn sizes_in_words() {
        assert_eq!(size(3_100_000_000), "3.1 GB");
        assert_eq!(size(240_500_000), "240 MB");
    }
}
