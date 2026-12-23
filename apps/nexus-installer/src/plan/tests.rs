use super::*;
use crate::answers::{Keyboard, Manual};
use crate::probe::Esp;

const MIB: u64 = 2048;
const GIB_S: u64 = 1024 * MIB;

fn part(n: u32, start: u64, sectors: u64, kind: &str, fstype: &str) -> Part {
    Part {
        number: n,
        path: format!("/dev/vda{n}"),
        start,
        sectors,
        kind: kind.into(),
        fstype: fstype.into(),
        uuid: format!("U{n}"),
        ..Part::default()
    }
}

/// ESP, MSR, Windows (54 GiB, 1 GiB used), recovery.
fn windows() -> Probe {
    let mut esp = part(1, MIB, 260 * MIB, ESP_GUID, "vfat");
    esp.esp = Some(Esp {
        free_bytes: 200 << 20,
        windows_boot: true,
        ..Esp::default()
    });
    let msr = part(
        2,
        261 * MIB,
        16 * MIB,
        "E3C9E316-0B5C-4DB8-817D-F92DF00215AE",
        "",
    );
    let mut win = part(
        3,
        277 * MIB,
        54 * GIB_S,
        "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7",
        "ntfs",
    );
    win.windows = true;
    win.ntfs = Some(Ntfs::Ok {
        volume: 54 * GIB - 4096,
        min: GIB,
    });
    let rec_start = 277 * MIB + 54 * GIB_S;
    let rec = part(
        4,
        rec_start,
        700 * MIB,
        "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC",
        "ntfs",
    );
    let disk = Disk {
        path: "/dev/vda".into(),
        bytes: 56 * GIB,
        sector: 512,
        table: "gpt".into(),
        first_lba: 2048,
        last_lba: 56 * GIB_S - 34,
        partitions: vec![esp, msr, win, rec],
        systems: vec!["Windows".into()],
        ..Disk::default()
    };
    Probe {
        firmware: "uefi".into(),
        ram_mib: 2000,
        disks: vec![disk],
        ..Probe::default()
    }
}

fn answers(mode: Mode) -> Answers {
    Answers {
        mode,
        disk: "/dev/vda".into(),
        size_gib: None,
        manual: Manual::default(),
        encrypt: false,
        full_name: "Asha".into(),
        username: "asha".into(),
        hostname: "box".into(),
        locale: "en_US.UTF-8".into(),
        keyboard: Keyboard {
            layout: "us".into(),
            variant: String::new(),
        },
        timezone: "Etc/UTC".into(),
        nvidia: Nvidia::Nouveau,
        microsoft_fonts: false,
    }
}

fn code(probe: &Probe, a: &Answers) -> &'static str {
    plan(probe, a).err().map_or("ok", |r| r.code)
}

fn sectors(slot: &Slot) -> (u64, u64) {
    match slot {
        Slot::New { start, sectors } => (*start, *sectors),
        Slot::Existing(p) => panic!("existing {p}"),
    }
}

#[test]
fn alongside_shrinks_windows_and_stays_inside_the_freed_space() {
    let mut a = answers(Mode::AlongsideWindows);
    a.size_gib = Some(24);
    let probe = windows();
    let p = plan(&probe, &a).unwrap();
    let shrink = p.layout.shrink.as_ref().unwrap();
    let win = &probe.disks[0].partitions[2];
    assert_eq!(shrink.number, 3);
    assert_eq!(shrink.new_sectors, 30 * GIB_S);
    assert_eq!(shrink.ntfs_bytes, shrink.new_sectors * 512);
    assert_eq!(p.layout.esp, Some(Slot::Existing("/dev/vda1".into())));
    let (start, len) = sectors(&p.layout.root);
    assert_eq!(start, win.start + shrink.new_sectors);
    // Ends exactly where Windows ended: recovery is untouched.
    assert_eq!(start + len, win.start + win.sectors);
    assert!(!p.layout.wipe && p.layout.dual_boot);
    assert_eq!(p.layout.swap_mib, 2048);
    assert!(p.changes.iter().any(|c| c.contains("without formatting")));
    // Encryption carves /boot out of the same space, so the minimum grows.
    a.encrypt = true;
    assert_eq!(code(&probe, &a), "size");
    a.size_gib = Some(26);
    a.encrypt = true;
    let p = plan(&probe, &a).unwrap();
    let (boot, boot_len) = sectors(p.layout.boot.as_ref().unwrap());
    assert_eq!(boot + boot_len, sectors(&p.layout.root).0);
}

#[test]
fn a_small_or_foreign_esp_gets_a_second_one() {
    for (free, debian) in [(1 << 20, false), (200 << 20, true)] {
        let mut probe = windows();
        let esp = probe.disks[0].partitions[0].esp.as_mut().unwrap();
        (esp.free_bytes, esp.has_debian) = (free, debian);
        let p = plan(&probe, &answers(Mode::AlongsideWindows)).unwrap();
        assert!(matches!(p.layout.esp, Some(Slot::New { .. })));
        assert!(!p.warnings.is_empty());
    }
}

#[test]
fn refuses_in_plain_words_without_touching() {
    let a = answers(Mode::AlongsideWindows);
    assert_eq!(code(&windows(), &a), "ok");
    let change = |f: &dyn Fn(&mut Probe)| {
        let mut p = windows();
        f(&mut p);
        code(&p, &a)
    };
    assert_eq!(
        change(&|p| p.disks[0].partitions[2].bitlocker = true),
        "bitlocker"
    );
    assert_eq!(
        change(&|p| p.disks[0].partitions[2].ntfs = Some(Ntfs::Hibernated)),
        "hibernated"
    );
    assert_eq!(
        change(&|p| p.disks[0].partitions[2].ntfs = Some(Ntfs::Dirty)),
        "dirty"
    );
    assert_eq!(
        change(&|p| p.disks[0].partitions[2].ntfs = Some(Ntfs::Broken("x".into()))),
        "damaged"
    );
    assert_eq!(
        change(&|p| p.disks[0].partitions[2].ntfs = Some(Ntfs::Ok {
            volume: 54 * GIB,
            min: 20 * GIB
        })),
        "too-full"
    );
    assert_eq!(
        change(&|p| p.disks[0].partitions[2].windows = false),
        "no-windows"
    );
    assert_eq!(change(&|p| p.on_battery = true), "on-battery");
    assert_eq!(change(&|p| p.disks[0].live_medium = true), "live-medium");
    assert_eq!(
        change(&|p| p.disks[0].partitions[0].in_use = true),
        "in-use"
    );
    assert_eq!(change(&|p| p.firmware = "bios".into()), "uefi-windows");
    assert_eq!(
        change(&|p| p.disks[0].table = "dos".into()),
        "legacy-windows"
    );
    assert_eq!(
        change(&|p| p.disks[0].partitions[3].kind = DYNAMIC_GUIDS[1].into()),
        "dynamic-disk"
    );
}

#[test]
fn mbr_needs_a_free_slot() {
    let mut probe = windows();
    probe.firmware = "bios".into();
    let d = &mut probe.disks[0];
    d.table = "dos".into();
    d.partitions.remove(1);
    d.partitions[0].esp = None;
    for p in &mut d.partitions {
        p.kind = "7".into();
    }
    let mut a = answers(Mode::AlongsideWindows);
    assert_eq!(code(&probe, &a), "ok");
    a.encrypt = true;
    assert_eq!(code(&probe, &a), "mbr-full");
}

#[test]
fn erase_uses_the_whole_disk() {
    let probe = windows();
    let mut a = answers(Mode::EraseDisk);
    let p = plan(&probe, &a).unwrap();
    assert!(p.layout.wipe && !p.layout.dual_boot && p.layout.bios_boot.is_none());
    assert!(matches!(p.layout.esp, Some(Slot::New { .. })));
    assert!(p.changes[0].contains("ERASE"));
    let mut bios = windows();
    bios.firmware = "bios".into();
    let p = plan(&bios, &a).unwrap();
    assert!(p.layout.esp.is_none() && p.layout.bios_boot.is_some());
    a.encrypt = true;
    assert!(plan(&probe, &a).unwrap().layout.boot.is_some());
    let mut small = windows();
    small.disks[0].bytes = 20 * GIB;
    assert_eq!(code(&small, &a), "too-small");
}

#[test]
fn free_space_and_manual() {
    let mut probe = windows();
    let a = answers(Mode::UseFreeSpace);
    assert_eq!(code(&probe, &a), "no-space");
    probe.disks[0].bytes = 100 * GIB;
    probe.disks[0].free = vec![(60 * GIB_S, 30 * GIB_S)];
    let p = plan(&probe, &a).unwrap();
    assert!(p.layout.shrink.is_none() && !p.layout.wipe);

    let mut a = answers(Mode::Manual);
    a.manual = Manual {
        root: "/dev/vda3".into(),
        esp: Some("/dev/vda1".into()),
        boot: None,
    };
    assert_eq!(code(&probe, &a), "protected");
    a.manual.root = "/dev/vda1".into();
    assert_eq!(code(&probe, &a), "protected");
    a.manual.root = "/dev/vda4".into();
    assert_eq!(code(&probe, &a), "too-small");
    a.manual.root = "/dev/vda3".into();
    probe.disks[0].partitions[2].windows = false;
    assert_eq!(code(&probe, &a), "ok");
    a.encrypt = true;
    assert_eq!(code(&probe, &a), "no-boot");
}

#[test]
fn the_token_is_bound_to_disk_and_answers() {
    let a = answers(Mode::AlongsideWindows);
    let p = plan(&windows(), &a).unwrap();
    assert_eq!(p.token, plan(&windows(), &a).unwrap().token);
    let mut other = windows();
    other.disks[0].partitions[3].sectors -= 2048;
    assert_ne!(p.token, plan(&other, &a).unwrap().token);
    let mut b = a.clone();
    b.hostname = "other".into();
    assert_ne!(p.token, plan(&windows(), &b).unwrap().token);
}
