use super::*;
use crate::answers::{Keyboard, Manual};
use crate::parse::Ext;
use crate::probe::{name_systems, Esp};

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
        ..Disk::default()
    };
    let mut disks = [disk];
    name_systems(&mut disks);
    let [disk] = disks;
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
        from: None,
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
        clock_12h: false,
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
    assert_eq!(shrink.fs_bytes, shrink.new_sectors * 512);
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
        changes: Vec::new(),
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

/// Windows, then Pop!_OS on 40 GiB of ext4 (2 GiB used) and nothing free.
fn three() -> Probe {
    let mut probe = windows();
    let d = &mut probe.disks[0];
    d.bytes = 97 * GIB;
    d.last_lba = 97 * GIB_S - 34;
    let start = d.partitions[3].start + d.partitions[3].sectors;
    let mut pop = part(
        5,
        start,
        40 * GIB_S,
        "0FC63DAF-8483-4772-8E79-3D69D8477DE4",
        "ext4",
    );
    pop.linux = Some("Pop!_OS 24.04 LTS".into());
    pop.ext = Some(Ext {
        block: 4096,
        size: 40 * GIB,
        min: 2 * GIB,
        free: 38 * GIB,
        clean: true,
    });
    d.partitions.push(pop);
    let mut disks = std::mem::take(&mut probe.disks);
    name_systems(&mut disks);
    probe.disks = disks;
    probe
}

#[test]
fn room_from_an_ext4_linux() {
    let mut a = answers(Mode::AlongsideLinux);
    a.from = Some("/dev/vda5".into());
    a.size_gib = Some(26);
    let probe = three();
    let pop = probe.disks[0].partitions[4].clone();
    let p = plan(&probe, &a).unwrap();
    let shrink = p.layout.shrink.as_ref().unwrap();
    assert!(shrink.linux && shrink.number == 5);
    let (start, len) = sectors(&p.layout.root);
    assert_eq!(start, pop.start + shrink.new_sectors);
    assert!(start + len <= probe.disks[0].last_lba + 1);
    assert_eq!(shrink.new_sectors * 512, shrink.fs_bytes);
    // Pop keeps what it holds and 10 GiB more.
    assert!(shrink.fs_bytes >= 12 * GIB);
    assert_eq!(p.keeps, ["Windows", "Pop!_OS 24.04 LTS"]);
    assert!(p
        .changes
        .iter()
        .any(|c| c.contains("Make Pop!_OS 24.04 LTS")));
    assert!(p
        .warnings
        .iter()
        .any(|w| w.contains("not safe to interrupt")));
    a.size_gib = Some(32);
    assert_eq!(code(&probe, &a), "size");
}

#[test]
fn a_linux_that_cannot_shrink_is_refused_with_the_way_out() {
    let mut a = answers(Mode::AlongsideLinux);
    a.from = Some("/dev/vda5".into());
    let change = |f: &dyn Fn(&mut Part)| {
        let mut p = three();
        f(&mut p.disks[0].partitions[4]);
        let mut disks = std::mem::take(&mut p.disks);
        name_systems(&mut disks);
        p.disks = disks;
        plan(&p, &a).err().map(|r| (r.code, r.message))
    };
    for (fstype, code) in [
        ("crypto_LUKS", "linux-layout"),
        ("LVM2_member", "linux-layout"),
    ] {
        let (got, words) = change(&|p| {
            p.linux = None;
            p.fstype = fstype.into();
        })
        .unwrap();
        assert_eq!(got, code);
        assert!(words.contains("Free space"), "{words}");
    }
    let (got, words) = change(&|p| p.fstype = "btrfs".into()).unwrap();
    assert!(got == "linux-layout" && words.contains("btrfs"));
    assert_eq!(
        change(&|p| p.ext.as_mut().unwrap().clean = false)
            .unwrap()
            .0,
        "linux-damaged"
    );
    assert_eq!(
        change(&|p| p.ext.as_mut().unwrap().min = 20 * GIB)
            .unwrap()
            .0,
        "too-full"
    );
}

#[test]
fn the_choices_of_a_three_system_disk() {
    let mut probe = three();
    probe.disks[0].partitions[2].bitlocker = true;
    let mut disks = std::mem::take(&mut probe.disks);
    name_systems(&mut disks);
    probe.disks = disks;
    add_choices(&mut probe);
    let c = &probe.disks[0].choices;
    let find = |m: Mode| c.iter().find(|c| c.mode == m).unwrap();
    let win = find(Mode::AlongsideWindows).refusal.as_ref().unwrap();
    assert!(win.code == "bitlocker" && win.message.contains("Disk Management"));
    let linux = find(Mode::AlongsideLinux);
    assert!(linux.refusal.is_none(), "{:?}", linux.refusal);
    assert!(linux.min_gib >= 24 && linux.max_gib >= linux.default_gib);
    assert_eq!(
        find(Mode::UseFreeSpace).refusal.as_ref().unwrap().code,
        "no-space"
    );
    assert!(find(Mode::EraseDisk).refusal.is_none());
}

#[test]
fn a_low_battery_stops_every_way() {
    let mut probe = windows();
    probe.on_battery = true;
    probe.battery_percent = Some(30);
    assert_eq!(code(&probe, &answers(Mode::EraseDisk)), "on-battery");
    probe.battery_percent = Some(80);
    assert_eq!(code(&probe, &answers(Mode::EraseDisk)), "ok");
}

mod by_hand {
    use super::*;
    use crate::answers::{Change, Fs, PartRef, Use};
    use crate::plan::hand::{self, part_ref, preview};

    const G: u64 = 1024;

    /// Windows' disk grown to 200 GiB with Pop!_OS (60 GiB) and free space.
    fn three() -> Probe {
        let mut probe = windows();
        let disk = &mut probe.disks[0];
        disk.bytes = 200 * GIB;
        disk.last_lba = 200 * GIB_S - 34;
        let at = disk.partitions[3].start + disk.partitions[3].sectors;
        let mut pop = part(
            5,
            at,
            60 * GIB_S,
            "0FC63DAF-8483-4772-8E79-3D69D8477DE4",
            "ext4",
        );
        pop.linux = Some("Pop!_OS 24.04 LTS".into());
        pop.fs_uuid = "AB-1".into();
        pop.ext = Some(Ext {
            block: 4096,
            size: 60 * GIB,
            min: 8 * GIB,
            free: 40 * GIB,
            clean: true,
        });
        pop.folders = vec![("etc".into(), 0), ("home".into(), 0)];
        disk.partitions.push(pop);
        let used: Vec<_> = disk
            .partitions
            .iter()
            .map(|p| (p.start, p.sectors))
            .collect();
        disk.free = crate::probe::free_regions(2048, disk.last_lba, 512, &used);
        name_systems(&mut probe.disks);
        probe
    }

    fn hand(changes: Vec<Change>) -> Answers {
        let mut a = answers(Mode::Manual);
        a.manual.changes = changes;
        a
    }

    fn of(probe: &Probe, n: usize) -> PartRef {
        part_ref(&probe.disks[0], &probe.disks[0].partitions[n])
    }

    fn free(probe: &Probe) -> u64 {
        probe.disks[0].free[0].0
    }

    fn create(start: u64, gib: u64, mount: Use) -> Change {
        Change::Create {
            start,
            mib: gib * G,
            mount,
            fs: Fs::Ext4,
        }
    }

    fn set(part: PartRef, format: Option<Fs>, mount: Option<Use>) -> Change {
        let typed = hand::short(&part.path).to_string();
        Change::Set {
            part,
            shrink_mib: None,
            format,
            mount,
            typed,
        }
    }

    fn delete(part: PartRef) -> Change {
        let typed = hand::short(&part.path).to_string();
        Change::Delete { part, typed }
    }

    #[test]
    fn creates_system_home_and_swap_in_free_space() {
        let probe = three();
        let at = free(&probe);
        let a = hand(vec![
            create(at, 30, Use::Root),
            create(at + 30 * GIB_S, 20, Use::Home),
            create(at + 50 * GIB_S, 4, Use::Swap),
        ]);
        let p = plan(&probe, &a).unwrap();
        let h = p.layout.hand.as_ref().unwrap();
        assert_eq!(h.creates.len(), 3);
        assert_eq!(
            h.creates.iter().map(|c| c.number).collect::<Vec<_>>(),
            [6, 7, 8]
        );
        assert_eq!(p.layout.swap_mib, 0);
        assert_eq!(p.layout.esp, Some(Slot::Existing("/dev/vda1".into())));
        assert!(h.erased.is_empty() && h.deletes.is_empty() && h.shrinks.is_empty());
        assert!(p.losing.is_empty() && p.erases.is_empty());
        assert_eq!(p.keeps, ["Windows", "Pop!_OS 24.04 LTS"]);
    }

    #[test]
    fn shrinks_windows_and_deletes_pop() {
        let probe = three();
        let win = of(&probe, 2);
        let new_end = win.start + 40 * GIB_S;
        let a = hand(vec![
            Change::Set {
                part: win,
                shrink_mib: Some(40 * G),
                format: None,
                mount: None,
                typed: String::new(),
            },
            create(new_end.next_multiple_of(2048), 13, Use::Swap),
            delete(of(&probe, 4)),
            create(of(&probe, 4).start, 90, Use::Root),
        ]);
        let p = plan(&probe, &a).unwrap();
        let h = p.layout.hand.as_ref().unwrap();
        assert_eq!(h.shrinks[0].new_sectors, 40 * GIB_S);
        assert!(!h.shrinks[0].linux);
        assert_eq!(h.deletes, [5]);
        assert_eq!(p.erases, ["Pop!_OS 24.04 LTS"]);
        assert_eq!(p.keeps, ["Windows"]);
        assert_eq!(p.losing.len(), 1);
    }

    #[test]
    fn keeps_a_home_only_when_the_account_fits() {
        let mut probe = three();
        probe.disks[0].partitions[4].linux = None;
        probe.disks[0].systems.retain(|s| s.kind != "linux");
        let at = free(&probe);
        let a = hand(vec![
            create(at, 30, Use::Root),
            set(of(&probe, 4), None, Some(Use::Home)),
        ]);
        let uid = |folders: &[(&str, u32)]| {
            let mut probe = probe.clone();
            probe.disks[0].partitions[4].folders =
                folders.iter().map(|f| (f.0.to_string(), f.1)).collect();
            plan(&probe, &a)
                .map(|p| p.layout.hand.unwrap().uid.unwrap())
                .map_err(|r| r.code)
        };
        assert_eq!(uid(&[("asha", 1001), ("bob", 1000)]), Ok(1001));
        assert_eq!(uid(&[("bob", 1000), ("lost+found", 0)]), Ok(1001));
        assert_eq!(uid(&[("asha", 0)]), Err("home-owner"));
        assert_eq!(uid(&[("asha", 1000), ("bob", 1000)]), Err("home-owner"));
    }

    #[test]
    fn a_system_cannot_be_kept_as_data() {
        let probe = three();
        let a = hand(vec![
            create(free(&probe), 30, Use::Root),
            set(of(&probe, 4), None, Some(Use::Home)),
        ]);
        assert_eq!(code(&probe, &a), "holds-system");
    }

    #[test]
    fn encryption_adds_a_boot_partition() {
        let probe = three();
        let mut a = hand(vec![create(free(&probe) + 2 * GIB_S, 30, Use::Root)]);
        a.encrypt = true;
        let p = plan(&probe, &a).unwrap();
        let (boot, len) = sectors(p.layout.boot.as_ref().unwrap());
        assert_eq!((boot, len), (free(&probe), GIB_S));
        assert!(p.changes.iter().any(|c| c.contains("which starting needs")));
    }

    #[test]
    fn refuses_hostile_wishes() {
        let probe = three();
        let at = free(&probe);
        let root = || create(at, 30, Use::Root);
        let c = |changes: Vec<Change>| code(&probe, &hand(changes));
        assert_eq!(c(vec![root()]), "ok");
        assert_eq!(c(vec![root(), delete(of(&probe, 0))]), "protected");
        assert_eq!(
            c(vec![
                root(),
                set(of(&probe, 0), Some(Fs::Ext4), Some(Use::Data))
            ]),
            "protected"
        );
        let shrink_esp = Change::Set {
            part: of(&probe, 0),
            shrink_mib: Some(100),
            format: None,
            mount: None,
            typed: String::new(),
        };
        assert_eq!(c(vec![root(), shrink_esp]), "protected");
        for wrong in [
            PartRef {
                id: "other".into(),
                ..of(&probe, 4)
            },
            PartRef {
                start: 1,
                ..of(&probe, 4)
            },
            PartRef {
                sectors: 1,
                ..of(&probe, 4)
            },
            PartRef {
                path: "/dev/vdb5".into(),
                ..of(&probe, 4)
            },
        ] {
            assert_eq!(c(vec![root(), delete(wrong)]), "changed");
        }
        let unnamed = Change::Delete {
            part: of(&probe, 4),
            typed: "vda3".into(),
        };
        assert_eq!(c(vec![root(), unnamed]), "confirm");
        assert_eq!(
            c(vec![root(), delete(of(&probe, 4)), delete(of(&probe, 4))]),
            "twice"
        );
        assert_eq!(c(vec![root(), create(at, 30, Use::Home)]), "no-room");
        assert_eq!(c(vec![create(at + 1, 30, Use::Root)]), "no-room");
        assert_eq!(c(vec![create(at, 1 << 50, Use::Root)]), "no-room");
        assert_eq!(c(vec![create(u64::MAX - 2047, 30, Use::Root)]), "no-room");
        assert_eq!(c(vec![create(at, 23, Use::Root)]), "too-small");
        assert_eq!(
            c(vec![root(), create(at + 30 * GIB_S, 30, Use::Root)]),
            "same-use"
        );
        assert_eq!(c(vec![]), "answers");
        assert_eq!(c(vec![create(at, 30, Use::Home)]), "no-root");
        assert_eq!(
            c(vec![set(of(&probe, 4), None, Some(Use::Root))]),
            "must-format"
        );
        let btrfs = Change::Create {
            start: at,
            mib: 30 * G,
            mount: Use::Root,
            fs: Fs::Btrfs,
        };
        assert_eq!(c(vec![btrfs]), "no-mkfs");
        let small = Change::Set {
            part: of(&probe, 2),
            shrink_mib: Some(2 * G),
            format: None,
            mount: None,
            typed: String::new(),
        };
        assert_eq!(c(vec![root(), small]), "size");
        let mut battery = probe.clone();
        battery.on_battery = true;
        let shrink = Change::Set {
            part: of(&probe, 4),
            shrink_mib: Some(30 * G),
            format: None,
            mount: None,
            typed: String::new(),
        };
        assert_eq!(code(&battery, &hand(vec![root(), shrink])), "on-battery");
    }

    #[test]
    fn old_mbr_disks_take_four_and_no_logical_ones() {
        let mut probe = three();
        probe.firmware = "bios".into();
        let disk = &mut probe.disks[0];
        disk.table = "dos".into();
        disk.table_id = "0x1234".into();
        for p in &mut disk.partitions {
            p.uuid.clear();
            p.kind = "83".into();
        }
        disk.partitions.retain(|p| p.number != 2 && p.number != 4);
        disk.partitions[0].esp = None;
        disk.partitions[0].kind = "7".into();
        disk.partitions[2].number = 2;
        let used: Vec<_> = disk
            .partitions
            .iter()
            .map(|p| (p.start, p.sectors))
            .collect();
        disk.free = crate::probe::free_regions(2048, disk.last_lba, 512, &used);
        let at = disk.free.iter().max_by_key(|f| f.1).unwrap().0;
        assert_eq!(of(&probe, 1).id, "0x1234-3");
        let two = vec![
            create(at, 30, Use::Root),
            create(at + 30 * GIB_S, 4, Use::Swap),
        ];
        assert_eq!(code(&probe, &hand(two.clone())), "mbr-full");
        let p = plan(&probe, &hand(vec![two[0].clone()])).unwrap();
        let new = &p.layout.hand.unwrap().creates[0];
        assert_eq!((new.number, new.kind.as_str()), (4, "83"));
        let mut logical = probe.clone();
        logical.disks[0].partitions[0].kind = "5".into();
        assert_eq!(code(&logical, &hand(vec![two[0].clone()])), "mbr-logical");
    }

    #[test]
    fn suggests_a_system_and_a_home() {
        let probe = three();
        let changes = hand::suggest(&probe, &probe.disks[0], false).unwrap();
        assert_eq!(code(&probe, &hand(changes.clone())), "ok");
        assert_eq!(
            changes.len(),
            1,
            "less than 100 GB free: one system partition"
        );
        let mut big = three();
        big.disks[0].bytes = 400 * GIB;
        big.disks[0].last_lba = 400 * GIB_S - 34;
        let at = free(&big);
        big.disks[0].free = vec![(at, big.disks[0].last_lba / 2048 * 2048 - at)];
        let changes = hand::suggest(&big, &big.disks[0], true).unwrap();
        let mut a = hand(changes);
        a.encrypt = true;
        let p = plan(&big, &a).unwrap();
        assert_eq!(p.layout.hand.unwrap().creates.len(), 3);
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n.max(1)
        }

        /// Mostly sensible, sometimes nonsense.
        fn change(&mut self, probe: &Probe, items: &[hand::Item]) -> Change {
            let disk = &probe.disks[0];
            let mut part = part_ref(
                disk,
                &disk.partitions[self.below(disk.partitions.len() as u64) as usize],
            );
            if self.below(12) == 0 {
                match self.below(4) {
                    0 => part.id.push('x'),
                    1 => part.start += self.below(5000),
                    2 => part.sectors = self.below(u64::MAX),
                    _ => part.path = "/dev/vda9".into(),
                }
            }
            let typed = if self.below(8) == 0 {
                "no".into()
            } else {
                hand::short(&part.path).to_string()
            };
            let mount =
                [Use::Root, Use::Home, Use::Boot, Use::Swap, Use::Data][self.below(5) as usize];
            let fs = [Fs::Ext4, Fs::Ext4, Fs::Btrfs, Fs::Xfs][self.below(4) as usize];
            match self.below(6) {
                0 => Change::Keep { part },
                1 => Change::Delete { part, typed },
                2 => Change::Set {
                    part,
                    shrink_mib: (self.below(3) == 0).then(|| self.below(80 * G)),
                    format: (self.below(2) == 0).then_some(fs),
                    mount: (self.below(2) == 0).then_some(mount),
                    typed,
                },
                _ => {
                    let free: Vec<_> = items.iter().filter(|i| i.free).collect();
                    let (mut start, room) = match free.get(self.below(free.len() as u64) as usize) {
                        Some(f) => (f.start, f.sectors / 2048),
                        None => (self.below(200 * GIB_S), 50 * G),
                    };
                    let mut mib = 1 + self.below(room.min(60 * G));
                    match self.below(10) {
                        0 => start += self.below(10 * GIB_S),
                        1 => mib = self.below(u64::MAX),
                        2 => start = self.below(u64::MAX),
                        _ => {}
                    }
                    Change::Create {
                        start,
                        mib,
                        mount,
                        fs,
                    }
                }
            }
        }
    }

    #[test]
    fn no_wishes_make_partitions_overlap_or_touch_what_is_protected() {
        let mut rng = Random(0x9e3779b97f4a7c15);
        let (mut planned, mut refused) = (0, 0);
        for round in 0..6000u64 {
            let mut probe = three();
            probe.filesystems = vec!["btrfs".into(), "xfs".into()];
            if round % 3 == 1 {
                probe.firmware = "bios".into();
            }
            let disk = probe.disks[0].clone();
            let encrypt = rng.below(3) == 0;
            let mut changes = Vec::new();
            // Half the runs keep only what is accepted, as the window does.
            let sensible = round % 2 == 0;
            for _ in 0..1 + rng.below(8) {
                let seen = preview(&probe, &disk, &changes, encrypt, "asha");
                changes.push(rng.change(&probe, &seen.items));
                if sensible
                    && !preview(&probe, &disk, &changes, encrypt, "asha")
                        .invalid
                        .is_empty()
                {
                    changes.pop();
                }
            }
            let found = preview(&probe, &disk, &changes, encrypt, "asha");
            let mut end = 0;
            for i in &found.items {
                assert!(i.start >= end, "overlap {round}: {changes:?}");
                assert!(i.sectors > 0, "empty {round}");
                end = i.start.checked_add(i.sectors).unwrap();
                if i.new {
                    assert!(i.start % 2048 == 0 && i.sectors % 2048 == 0, "{round}");
                    assert!(end <= disk.last_lba + 1, "past the end {round}");
                }
                if let Some(old) = disk
                    .partitions
                    .iter()
                    .find(|p| !i.new && !i.free && p.path == i.path)
                {
                    assert!(
                        i.start == old.start && i.sectors <= old.sectors,
                        "moved {round}"
                    );
                }
            }
            let h = found.layout.hand.as_ref().unwrap();
            // The ESP stays whole and unformatted; unnamed partitions stay as they are.
            let esp = found.items.iter().find(|i| i.path == "/dev/vda1").unwrap();
            assert!(
                !esp.shrunk && esp.format.is_none() && esp.mount.is_none(),
                "{round}"
            );
            assert!(!h.deletes.contains(&1) && !h.erased.contains(&"/dev/vda1".to_string()));
            for p in &disk.partitions {
                if changes
                    .iter()
                    .all(|c| c.part().is_none_or(|r| r.path != p.path))
                {
                    let i = found.items.iter().find(|i| i.path == p.path).unwrap();
                    assert!(
                        i.sectors == p.sectors && i.format.is_none() && i.mount.is_none(),
                        "{round}"
                    );
                }
            }
            for u in [Use::Root, Use::Home, Use::Boot, Use::Swap, Use::Data] {
                assert!(
                    found.items.iter().filter(|i| i.mount == Some(u)).count() <= 1,
                    "{round}"
                );
            }
            match plan(&probe, &hand(changes.clone())) {
                Ok(p) => {
                    planned += 1;
                    let h = p.layout.hand.unwrap();
                    assert!(found.items.iter().any(|i| i.mount == Some(Use::Root)));
                    for path in &h.erased {
                        assert!(changes.iter().any(|c| matches!(c,
                            Change::Delete { part, typed } if &part.path == path && typed == hand::short(path))
                            || matches!(c, Change::Set { part, .. } if &part.path == path)), "{round}");
                    }
                }
                Err(_) => refused += 1,
            }
        }
        assert!(
            planned > 300 && refused > 300,
            "{planned} planned, {refused} refused"
        );
    }
}
