//! Carries out a plan. The order matters: until the very last step (the boot
//! menu) nothing changes how the machine starts, so a power cut leaves the
//! other system starting as before.
//!
//! Power loss, step by step. Harmless: the checks, the backup, writing new
//! partitions, formatting and filling them (the other systems are untouched and
//! the firmware still starts what it started), and shrinking a partition entry
//! after its file system. `ntfsresize` while it moves data: a file keeps its
//! content, because its writes are kept in order (`sys::in_order`), but the
//! volume may need Windows' own disk check. `resize2fs` stores the moved data
//! before it changes the inodes, but a cut may leave a file system that needs
//! `e2fsck`. Both need the charger, and the plan says so.
//!
//! ext4 is used for `/` unless the user chose another file system by hand: it
//! is Debian's default and the most robust choice after a power cut.
//!
//! By hand (`by_hand.rs`), deleting and creating happen in one write of the
//! table, after every shrink of a file system.

mod by_hand;

use crate::answers::{keyboards, Answers, Fs, Nvidia, Secrets};
use crate::parse::{self, Table};
use crate::plan::{Plan, Shrink, Slot};
use crate::probe::{Probe, System, BIOS_BOOT_GUID, ESP_GUID};
use crate::sys::{self, log, run, run_in, secret_line, Mounts};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const SOURCE: &str = "/run/live/rootfs/filesystem.squashfs";
const WORK: &str = "/run/nexus-installer";
const TARGET: &str = "/run/nexus-installer/target";
const LINUX_GUID: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";
const MAPPER: &str = "nexus-root";
const LIVE_FILES: &[&str] = &[
    "usr/libexec/nexus/live-setup",
    "usr/libexec/nexus/boot-report",
    "usr/libexec/nexus/live-welcome",
    "etc/systemd/system/nexus-live-setup.service",
    "etc/systemd/system/nexus-boot-report.service",
    "etc/systemd/system/multi-user.target.wants/nexus-live-setup.service",
    "etc/systemd/system/multi-user.target.wants/nexus-boot-report.service",
    "etc/sudoers.d/nexus-live",
    "etc/polkit-1/rules.d/49-nexus-live.rules",
    "usr/bin/nexus-installer",
    "usr/bin/nexus-setup",
    "usr/lib/nexusos/libnexus_write_order.so",
    "usr/share/applications/org.nexusos.Setup.desktop",
    "usr/share/icons/hicolor/scalable/apps/org.nexusos.Setup.svg",
    "var/lib/systemd/random-seed",
    "var/lib/dbus/machine-id",
];

pub struct Failure {
    pub message: String,
    /// What state the disk was left in, in plain words.
    pub disk_state: String,
}

/// Opens what `/etc/crypttab` lists after the system partition (package
/// `systemd-cryptsetup`).
const CRYPT_AT_BOOT: &str = "/usr/lib/systemd/system-generators/systemd-cryptsetup-generator";

/// Checks that need the live system's files. Run before anything is written.
pub fn preflight(a: &Answers) -> Result<(), String> {
    let root = if Path::new(SOURCE).is_dir() {
        SOURCE
    } else {
        ""
    };
    let read = |p: &str| fs::read_to_string(format!("{root}{p}")).unwrap_or_default();
    let zone = format!("{root}/usr/share/zoneinfo/{}", a.timezone);
    if !Path::new(&zone).is_file() {
        return Err(format!("Unknown time zone {}.", a.timezone));
    }
    if supported_locale(&read("/usr/share/i18n/SUPPORTED"), &a.locale).is_none() {
        return Err(format!("Unknown language {}.", a.locale));
    }
    let list = read("/usr/share/X11/xkb/rules/base.lst");
    let layouts: Vec<&str> = list
        .split("! layout")
        .nth(1)
        .unwrap_or("")
        .split("\n!")
        .next()
        .unwrap_or("")
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    if !a.keyboard.layout.split(',').all(|l| layouts.contains(&l)) {
        return Err(format!("Unknown keyboard layout {}.", a.keyboard.layout));
    }
    let taken = |file: &str| {
        read(file)
            .lines()
            .any(|l| l.split(':').next() == Some(&a.username))
    };
    if taken("/etc/passwd") || taken("/etc/group") {
        return Err(format!(
            "The user name {} is already used by the system.",
            a.username
        ));
    }
    Ok(())
}

/// Only called when the user accepted the licence.
fn microsoft_fonts() -> Result<(), String> {
    run_in(
        &in_target(&["debconf-set-selections"]),
        b"ttf-mscorefonts-installer msttcorefonts/accepted-mscorefonts-eula select true\n",
    )?;
    chroot(&[
        "apt-get",
        "install",
        "-y",
        "-q",
        "ttf-mscorefonts-installer",
    ])?;
    // The package succeeds even when its own download fails.
    let dir = fs::read_dir(format!("{TARGET}/usr/share/fonts/truetype/msttcorefonts"));
    let found = dir.is_ok_and(|d| {
        d.flatten().any(|f| {
            f.file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("arial.ttf")
        })
    });
    found
        .then_some(())
        .ok_or_else(|| "the font files were not downloaded".into())
}

struct Ctx<'a> {
    plan: &'a Plan,
    secrets: &'a Secrets,
    probe: &'a Probe,
    progress: &'a dyn Fn(&str, u8, &str),
    state: String,
    warnings: Vec<String>,
    /// By hand: home, data and swap as they were set up.
    extras: Vec<by_hand::Made>,
}

fn write(path: &str, text: &str) -> Result<(), String> {
    let full = format!("{TARGET}/{path}");
    log(&format!("write {full}"));
    if let Some(dir) = Path::new(&full).parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{full}: {e}"))?;
    }
    // Never write through a symlink that points out of the target.
    let _ = fs::remove_file(&full);
    fs::write(&full, text).map_err(|e| format!("{full}: {e}"))
}

fn in_target<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let mut all = vec!["chroot", TARGET];
    all.extend_from_slice(args);
    all
}

fn chroot(args: &[&str]) -> Result<String, String> {
    run(&in_target(args))
}

fn table(disk: &str) -> Result<Table, String> {
    parse::sfdisk(&run(&["sfdisk", "--json", disk])?)
}

fn settle(disk: &str) -> Result<(), String> {
    let _ = sys::output(&["partx", "--update", disk], None);
    run(&["udevadm", "settle"]).map(drop)
}

fn uuid(dev: &str) -> Result<String, String> {
    let out = run(&["blkid", "-p", "-s", "UUID", "-o", "value", dev])?;
    match out.trim() {
        "" => Err(format!("{dev} has no UUID")),
        id => Ok(id.to_string()),
    }
}

/// Device nodes of the partitions in the plan.
struct Devices {
    bios_boot: Option<String>,
    esp: Option<String>,
    boot: Option<String>,
    root: String,
}

impl Ctx<'_> {
    fn step(&self, step: &str, percent: u8, message: &str) {
        log(&format!("== {percent}% {step}: {message}"));
        (self.progress)(step, percent, message);
    }

    /// The partition table, and the first and last megabyte of every partition
    /// that changes, kept in RAM, on the EFI partition that is there, and later
    /// on the new system.
    fn backup(&mut self) -> Result<(), String> {
        let l = &self.plan.layout;
        let disk = &l.disk;
        self.step("backup", 3, "Saving a copy of the partition table");
        let dir = format!("{WORK}/backup");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let dump = sys::output(&["sfdisk", "--dump", disk], None)?;
        fs::write(format!("{dir}/partition-table.sfdisk"), dump.stdout)
            .map_err(|e| e.to_string())?;
        let copy = |from: &str, to: &str, skip_mib: u64| {
            let (input, output) = (format!("if={from}"), format!("of={dir}/{to}"));
            let skip = format!("skip={skip_mib}");
            run(&[
                "dd",
                &input,
                &output,
                &skip,
                "bs=1M",
                "count=1",
                "status=none",
            ])
            .map(drop)
        };
        copy(disk, "first-mib.bin", 0)?;
        let mut changed: Vec<&str> = l.shrink.iter().map(|s| s.path.as_str()).collect();
        if let Some(h) = &l.hand {
            changed.extend(h.shrinks.iter().map(|s| s.path.as_str()));
            changed.extend(h.erased.iter().map(String::as_str));
        }
        for slot in [Some(&l.root), l.boot.as_ref()].into_iter().flatten() {
            if let Slot::Existing(path) = slot {
                changed.push(path);
            }
        }
        let mut restore = format!(
            "#!/bin/sh\n# Puts the partition table of {disk} back as it was before NexusOS was\n\
             # installed. Run as root from a live system, inside this folder.\n\
             sfdisk --wipe never {disk} < partition-table.sfdisk\n"
        );
        let old = self.probe.disks.iter().find(|d| &d.path == disk);
        for part in old.iter().flat_map(|d| &d.partitions) {
            if !changed.contains(&part.path.as_str()) {
                continue;
            }
            let sector = old.map_or(512, |d| d.sector);
            let last = ((part.sectors * sector) >> 20).saturating_sub(1);
            let n = part.number;
            copy(&part.path, &format!("part{n}-first-mib.bin"), 0)?;
            copy(&part.path, &format!("part{n}-last-mib.bin"), last)?;
            restore += &format!(
                "# Only if the start or end of {path} was damaged:\n\
                 # dd if=part{n}-first-mib.bin of={path} bs=1M\n\
                 # dd if=part{n}-last-mib.bin of={path} bs=1M seek={last}\n",
                path = part.path
            );
        }
        fs::write(format!("{dir}/restore.sh"), restore).map_err(|e| e.to_string())?;
        if let Err(e) = self.backup_on_esp(true) {
            log(&format!("no copy on the EFI System Partition: {e}"));
        }
        Ok(())
    }

    /// The copy on an existing EFI partition survives a power cut, and Windows
    /// and Linux can both read it there. Taken away again after success.
    fn backup_on_esp(&self, keep: bool) -> Result<(), String> {
        let l = &self.plan.layout;
        let Some(Slot::Existing(esp)) = &l.esp else {
            return Ok(());
        };
        if l.wipe {
            return Ok(());
        }
        let at = format!("{WORK}/esp");
        let mut mounts = Mounts::default();
        mounts.mount(&["-t", "vfat", esp], &at)?;
        let folder = format!("{at}/EFI/nexusos/backup");
        if keep {
            run(&["mkdir", "-p", &folder])?;
            run(&["cp", "-r", &format!("{WORK}/backup/."), &folder])?;
        } else {
            run(&["rm", "-rf", &format!("{at}/EFI/nexusos")])?;
        }
        drop(mounts);
        flush(esp)
    }

    /// Makes the file system smaller first and only then its partition, so the
    /// file system never extends beyond the partition, whenever the power fails.
    fn shrink(&mut self) -> Result<(), String> {
        let layout = &self.plan.layout;
        if layout.hand.is_some() {
            return self.shrink_by_hand();
        }
        let Some(s) = &layout.shrink else {
            return Ok(());
        };
        let name = self
            .probe
            .disks
            .iter()
            .flat_map(|d| &d.systems)
            .find(|x| x.part == s.path)
            .map_or_else(|| "The other system".to_string(), |x| x.name.clone());
        if s.linux {
            self.shrink_ext4(s, &name)?;
        } else {
            self.shrink_ntfs(s)?;
        }

        self.step(
            "shrink-partition",
            20,
            &format!("Shrinking the partition of {name}"),
        );
        let before = table(&layout.disk)?;
        let number = s.number.to_string();
        run_in(
            &[
                "sfdisk",
                "--wipe",
                "never",
                "--wipe-partitions",
                "never",
                "-N",
                &number,
                &layout.disk,
            ],
            format!(", {}\n", s.new_sectors).as_bytes(),
        )?;
        settle(&layout.disk)?;
        let after = table(&layout.disk)?;
        let same = before.partitions.len() == after.partitions.len()
            && before
                .partitions
                .iter()
                .zip(&after.partitions)
                .all(|(a, b)| {
                    let size = if a.node == s.path {
                        s.new_sectors
                    } else {
                        a.size
                    };
                    (&a.node, a.start, size, &a.kind, &a.uuid, &a.name, &a.attrs)
                        == (
                            &b.node, b.start, b.size, &b.kind, &b.uuid, &b.name, &b.attrs,
                        )
                });
        if !same {
            let dump = fs::read(format!("{WORK}/backup/partition-table.sfdisk"))
                .map_err(|e| e.to_string())?;
            run_in(&["sfdisk", "--wipe", "never", &layout.disk], &dump)?;
            settle(&layout.disk)?;
            return Err("The partition table did not change as expected and was restored.".into());
        }
        self.state = format!(
            "{name} was made smaller and starts as before. The freed space is unused or holds an unfinished NexusOS."
        );
        Ok(())
    }

    fn check_charger() -> Result<(), String> {
        if crate::probe::on_battery(Path::new("/sys/class/power_supply")) {
            return Err(crate::plan::ON_BATTERY.into());
        }
        Ok(())
    }

    fn shrink_ntfs(&mut self, s: &Shrink) -> Result<(), String> {
        let size = s.fs_bytes.to_string();
        self.step("check-windows", 5, "Checking the Windows file system");
        run(&["ntfsresize", "--info", &s.path])?;
        self.step("trial-resize", 7, "Trying the resize without writing");
        // Nothing is written yet: without the library it ends here.
        sys::in_order(&["ntfsresize", "--no-action", "--size", &size, &s.path], None)?;
        Self::check_charger()?;
        self.step(
            "resize-windows",
            10,
            "Making Windows smaller. Do not turn the computer off",
        );
        self.state = "Resizing the Windows file system was interrupted. Start Windows and let it check the disk. The partition table is unchanged.".into();
        sys::in_order(&["ntfsresize", "--size", &size, &s.path], Some(b"y\n"))?;
        self.state = "The Windows file system was made smaller; the partition table is unchanged. Windows starts as before and may check its disk once.".into();
        Ok(())
    }

    fn shrink_ext4(&mut self, s: &Shrink, name: &str) -> Result<(), String> {
        let path = &s.path;
        self.step("check-linux", 5, &format!("Checking the disk of {name}"));
        if sys::output(&["e2fsck", "-f", "-n", path], None)?.code != 0 {
            return Err(format!(
                "The disk of {name} has errors. Start it once and shut it down, then try again."
            ));
        }
        // resize2fs wants a check that is written down. 1 means "repaired".
        self.state = format!("The check of {name} was interrupted. It starts as before.");
        if !matches!(
            sys::output(&["e2fsck", "-f", "-p", path], None)?.code,
            0 | 1
        ) {
            return Err(format!(
                "The check of {name} failed. It was not made smaller."
            ));
        }
        Self::check_charger()?;
        self.step(
            "resize-linux",
            10,
            &format!("Making {name} smaller. Do not turn the computer off"),
        );
        self.state = format!("Making {name} smaller was interrupted. Before using it, start a live system and run \"e2fsck -f {path}\". The partition table is unchanged.");
        run(&["resize2fs", path, &format!("{}K", s.fs_bytes / 1024)])?;
        self.state = format!("The file system of {name} was made smaller; the partition table is unchanged. It starts as before.");
        Ok(())
    }

    fn partition(&mut self) -> Result<Devices, String> {
        if self.plan.layout.hand.is_some() {
            return self.partition_by_hand();
        }
        let l = &self.plan.layout;
        let gpt = l.table == "gpt";
        let slots = [
            (&l.bios_boot, BIOS_BOOT_GUID, "BIOS boot"),
            (&l.esp, ESP_GUID, "EFI system partition"),
            (&l.boot, LINUX_GUID, "NexusOS boot"),
            (&Some(l.root.clone()), LINUX_GUID, "NexusOS"),
        ];
        let mut script = if l.wipe {
            format!("label: {}\n", l.table)
        } else {
            String::new()
        };
        let mut new = false;
        for (slot, guid, name) in &slots {
            if let Some(Slot::New { start, sectors }) = slot {
                new = true;
                let kind = if gpt {
                    format!("type={guid}, name=\"{name}\"")
                } else {
                    "type=83".into()
                };
                script += &format!("start={start}, size={sectors}, {kind}\n");
            }
        }
        self.step("partition", 23, "Writing the partition table");
        if l.wipe {
            self.state =
                "The disk is being erased; its old contents cannot be started any more.".into();
            let old = self.probe.disks.iter().find(|d| d.path == l.disk);
            for part in old.iter().flat_map(|d| &d.partitions) {
                let _ = sys::output(&["swapoff", &part.path], None);
                run(&["wipefs", "--all", "--force", &part.path])?;
            }
            run(&["wipefs", "--all", "--force", &l.disk])?;
            run_in(
                &[
                    "sfdisk",
                    "--wipe",
                    "always",
                    "--wipe-partitions",
                    "always",
                    &l.disk,
                ],
                script.as_bytes(),
            )?;
        } else if new {
            run_in(
                &[
                    "sfdisk",
                    "--append",
                    "--wipe",
                    "never",
                    "--wipe-partitions",
                    "never",
                    &l.disk,
                ],
                script.as_bytes(),
            )?;
        }
        settle(&l.disk)?;
        self.state = if l.wipe {
            "The disk was erased and holds an unfinished NexusOS. Run the installer again."
        } else {
            "Your other systems start as before. The NexusOS partitions are unfinished."
        }
        .into();

        let now = table(&l.disk)?;
        let node = |slot: &Slot| match slot {
            Slot::Existing(path) => Ok(path.clone()),
            Slot::New { start, .. } => now
                .partitions
                .iter()
                .find(|p| p.start == *start)
                .map(|p| p.node.clone())
                .ok_or_else(|| "a new partition did not appear".to_string()),
        };
        Ok(Devices {
            bios_boot: l.bios_boot.as_ref().map(&node).transpose()?,
            esp: l.esp.as_ref().map(&node).transpose()?,
            boot: l.boot.as_ref().map(&node).transpose()?,
            root: node(&l.root)?,
        })
    }

    /// Returns the device that holds `/`.
    fn format(&mut self, dev: &Devices, mounts: &mut Mounts) -> Result<String, String> {
        if self.plan.layout.hand.is_some() {
            return self.format_by_hand(dev, mounts);
        }
        let l = &self.plan.layout;
        self.step("format", 26, "Formatting");
        if let (Some(Slot::New { .. }), Some(esp)) = (&l.esp, &dev.esp) {
            run(&["mkfs.vfat", "-F", "32", "-n", "NEXUSESP", esp])?;
        }
        if let Some(boot) = &dev.boot {
            run(&["mkfs.ext4", "-F", "-q", "-L", "nexusboot", boot])?;
        }
        if let Some(bios) = &dev.bios_boot {
            run(&["wipefs", "--all", "--force", bios])?;
        }
        let mut root = dev.root.clone();
        if let (true, Some(pass)) = (self.plan.answers.encrypt, &self.secrets.passphrase) {
            run_in(
                &[
                    "cryptsetup",
                    "luksFormat",
                    "--type",
                    "luks2",
                    "--batch-mode",
                    "--key-file=-",
                    &root,
                ],
                pass.as_bytes(),
            )?;
            run_in(
                &["cryptsetup", "open", "--key-file=-", &root, MAPPER],
                pass.as_bytes(),
            )?;
            mounts.mappers.push(MAPPER.into());
            root = format!("/dev/mapper/{MAPPER}");
        }
        run(&["mkfs.ext4", "-F", "-q", "-L", "nexusos", &root])?;
        Ok(root)
    }

    fn copy(&self) -> Result<(), String> {
        let du = run(&["du", "-sxk", SOURCE])?;
        let total = du
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1)
            * 1024;
        let start = used_bytes(TARGET);
        fs::create_dir_all(format!("{TARGET}/boot")).map_err(|e| format!("{TARGET}/boot: {e}"))?;
        self.step("copy", 30, "Copying NexusOS");
        // /boot goes on its own: kernel packages hard link files from /usr into
        // it, and with encryption it is another file system.
        let mut rest = Vec::new();
        for entry in fs::read_dir(SOURCE).map_err(|e| format!("{SOURCE}: {e}"))? {
            let entry = entry.map_err(|e| format!("{SOURCE}: {e}"))?;
            if entry.file_name() != "boot" {
                rest.push(entry.path());
            }
        }
        self.copy_part(&rest, TARGET, start, total)?;
        let boot = [format!("{SOURCE}/boot/.").into()];
        self.copy_part(&boot, &format!("{TARGET}/boot"), start, total)
    }

    fn copy_part(&self, from: &[PathBuf], to: &str, start: u64, total: u64) -> Result<(), String> {
        log(&format!("$ cp -a {from:?} {to}"));
        // To a file, not a pipe: many messages must not block cp.
        let errors = format!("{WORK}/copy-errors.txt");
        let errors_file = fs::File::create(&errors).map_err(|e| format!("{errors}: {e}"))?;
        let mut child = Command::new("cp")
            .arg("-a")
            .args(from)
            .arg(to)
            .env("LC_ALL", "C")
            .stderr(errors_file)
            .spawn()
            .map_err(|e| format!("cp: {e}"))?;
        let mut shown = 30;
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                if status.success() {
                    return Ok(());
                }
                let text = fs::read_to_string(&errors).unwrap_or_default();
                let lines: Vec<&str> = text.lines().take(20).collect();
                log(&format!("cp: {status}\n{}", lines.join("\n")));
                let why = lines
                    .first()
                    .map_or_else(|| status.to_string(), |l| l.to_string());
                return Err(format!("copying the system failed: {why}"));
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
            let done = used_bytes(TARGET).saturating_sub(start).min(total);
            let percent = 30 + (done * 44 / total.max(1)) as u8;
            if percent > shown {
                shown = percent;
                (self.progress)("copy", percent, "Copying NexusOS");
            }
        }
    }

    /// Everything that was only for the live system goes.
    fn clean(&self) -> Result<(), String> {
        self.step("clean", 76, "Removing the live system's parts");
        chroot(&[
            "dpkg",
            "--purge",
            "live-boot-initramfs-tools",
            "live-boot",
            "live-boot-doc",
        ])?;
        for file in LIVE_FILES {
            let _ = fs::remove_file(format!("{TARGET}/{file}"));
        }
        if let Ok(dir) = fs::read_dir(format!("{TARGET}/etc/ssh")) {
            for entry in dir.flatten() {
                if entry.file_name().to_string_lossy().starts_with("ssh_host_") {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        // The image holds one TLS key for anybody to read, which servers
        // installed later would use: this computer gets its own.
        if Path::new(&format!("{TARGET}/usr/sbin/make-ssl-cert")).exists() {
            let new = ["make-ssl-cert", "generate-default-snakeoil", "--force-overwrite"];
            if let Err(e) = chroot(&new) {
                log(&format!("no new TLS key, so the image's one goes: {e}"));
                for file in ["private/ssl-cert-snakeoil.key", "certs/ssl-cert-snakeoil.pem"] {
                    let _ = fs::remove_file(format!("{TARGET}/etc/ssl/{file}"));
                }
            }
        }
        write("etc/machine-id", "")
    }

    fn configure(&self, dev: &Devices, root: &str) -> Result<(), String> {
        let (l, a) = (&self.plan.layout, &self.plan.answers);
        self.step("configure", 78, "Writing the settings");
        let mut fstab = format!("UUID={} / {}\n", uuid(root)?, self.root_options());
        if let Some(boot) = &dev.boot {
            fstab += &format!("UUID={} /boot ext4 defaults 0 2\n", uuid(boot)?);
        }
        if let Some(esp) = &dev.esp {
            fstab += &format!("UUID={} /boot/efi vfat umask=0077 0 1\n", uuid(esp)?);
        }
        fstab += &self.extra_fstab()?;
        if l.swap_mib > 0 {
            let size = format!("{}M", l.swap_mib);
            let file = format!("{TARGET}/swapfile");
            // btrfs needs a file of its own kind, without copy on write.
            if l.hand.as_ref().is_some_and(|h| h.root_fs == Fs::Btrfs) {
                run(&["btrfs", "filesystem", "mkswapfile", "--size", &size, &file])?;
            } else {
                run(&["mkswap", "--size", &size, "--file", &file])?;
            }
            fstab += "/swapfile none swap sw 0 0\n";
        }
        write("etc/fstab", &fstab)?;
        if a.encrypt {
            let mut crypttab = format!("{MAPPER} UUID={} none luks,discard\n", uuid(&dev.root)?);
            crypttab += &self.extra_crypttab()?;
            write("etc/crypttab", &crypttab)?;
            // The passphrase prompt uses the chosen keyboard.
            write("etc/initramfs-tools/conf.d/nexus-keyboard", "KEYMAP=y\n")?;
        }
        write("etc/hostname", &format!("{}\n", a.hostname))?;
        write("etc/hosts", &format!("127.0.0.1\tlocalhost\n127.0.1.1\t{}\n::1\t\tlocalhost ip6-localhost ip6-loopback\n", a.hostname))?;
        // Keep the languages the image already offers and add the chosen one.
        let mut gen = fs::read_to_string(format!("{TARGET}/etc/locale.gen")).unwrap_or_default();
        let list =
            fs::read_to_string(format!("{TARGET}/usr/share/i18n/SUPPORTED")).unwrap_or_default();
        let language = supported_locale(&list, &a.locale).unwrap_or_else(|| a.locale.clone());
        for locale in ["en_US.UTF-8", &language] {
            let line = format!("{locale} UTF-8");
            if !gen.lines().any(|l| l.trim() == line) {
                gen = format!("{}\n{line}\n", gen.trim_end());
            }
        }
        write("etc/locale.gen", gen.trim_start())?;
        // Debian 13 keeps the language in /etc/locale.conf and links the old name to it.
        write("etc/locale.conf", &format!("LANG={language}\n"))?;
        let old = format!("{TARGET}/etc/default/locale");
        let _ = fs::remove_file(&old);
        std::os::unix::fs::symlink("../locale.conf", &old).map_err(|e| format!("{old}: {e}"))?;
        let (desktop, console) = keyboards(&a.keyboard);
        let switch = if console.layout.contains(',') {
            "grp:alt_shift_toggle"
        } else {
            ""
        };
        write("etc/default/keyboard", &format!(
            "XKBMODEL=\"pc105\"\nXKBLAYOUT=\"{}\"\nXKBVARIANT=\"{}\"\nXKBOPTIONS=\"{switch}\"\nBACKSPACE=\"guess\"\n",
            console.layout, console.variant
        ))?;
        // nexus-comp reads the keyboard from each user's settings.
        write(
            "etc/skel/.config/nexus/shortcuts.toml",
            &format!(
                "[keyboard]\nlayout = \"{}\"\nvariant = \"{}\"\n",
                desktop.layout, desktop.variant
            ),
        )?;
        if a.clock_12h {
            write(
                "etc/skel/.config/nexus/settings.toml",
                "[clock]\nh24 = false\n",
            )?;
        }
        write("etc/timezone", &format!("{}\n", a.timezone))?;
        let local = format!("{TARGET}/etc/localtime");
        let _ = fs::remove_file(&local);
        std::os::unix::fs::symlink(format!("/usr/share/zoneinfo/{}", a.timezone), &local)
            .map_err(|e| format!("{local}: {e}"))?;
        // What `timedatectl set-local-rtc 1` writes: the same clock as Windows.
        write("etc/adjtime", "0.0 0 0.0\n0\nLOCAL\n")?;
        // greetd: the image's own config is already the one for installed
        // systems (the live system overrides it in memory only).
        let (style, timeout) = if l.dual_boot {
            ("menu", 5)
        } else {
            ("hidden", 1)
        };
        // Never resume from, or switch on, another system's swap.
        write("etc/initramfs-tools/conf.d/nexus-resume", "RESUME=none\n")?;
        let skip: Vec<String> = self.others().into_iter().map(|o| o.2).collect();
        write("etc/default/grub", &format!(
            "GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE={style}\nGRUB_TIMEOUT={timeout}\nGRUB_DISTRIBUTOR=\"NexusOS\"\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash loglevel=3 vt.global_cursor_default=0 systemd.gpt_auto=0 \\$nexus_vt\"\nGRUB_GFXMODE=auto\nGRUB_GFXPAYLOAD_LINUX=keep\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_EARLY_INITRD_LINUX_CUSTOM=\"nexus-splash.img\"\nGRUB_DISABLE_OS_PROBER=false\nGRUB_OS_PROBER_SKIP_LIST=\"{}\"\n",
            skip.join(" ")
        ))
    }

    fn accounts(&self) -> Result<(), String> {
        let a = &self.plan.answers;
        self.step("account", 81, "Creating your account");
        chroot(&["locale-gen"])?;
        let groups =
            fs::read_to_string(format!("{TARGET}/etc/group")).map_err(|e| e.to_string())?;
        let have: Vec<&str> = groups.lines().filter_map(|l| l.split(':').next()).collect();
        let wanted: Vec<&str> = [
            "sudo",
            "video",
            "render",
            "input",
            "audio",
            "netdev",
            "plugdev",
            "bluetooth",
            "lpadmin",
            "dialout",
        ]
        .into_iter()
        .filter(|g| have.contains(g))
        .collect();
        if !wanted.contains(&"sudo") {
            return Err("the sudo group is missing".into());
        }
        let groups = wanted.join(",");
        let uid = self.plan.layout.hand.as_ref().and_then(|h| h.uid);
        let uid = uid.map(|u| u.to_string());
        let mut useradd = vec![
            "useradd",
            "--create-home",
            "--shell",
            "/usr/bin/zsh",
            "--comment",
            &a.full_name,
            "--groups",
            &groups,
        ];
        // A folder that is already there keeps its owner.
        if let Some(uid) = &uid {
            useradd.extend(["--uid", uid]);
        }
        useradd.push(&a.username);
        chroot(&useradd)?;
        self.fill_kept_home()?;
        self.give_new_data()?;
        let line = secret_line(&format!("{}:", a.username), &self.secrets.password);
        run_in(&in_target(&["chpasswd"]), &line)?;
        chroot(&["usermod", "--password", "!", "root"]).map(drop)
    }

    /// Downloads for this machine and user. A failure never fails the install.
    fn extras(&mut self) -> Result<(), String> {
        let a = &self.plan.answers;
        let (nvidia, fonts) = (a.nvidia == Nvidia::Proprietary, a.microsoft_fonts);
        let cpu = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let cpu = cpu
            .lines()
            .find(|l| l.starts_with("vendor_id"))
            .unwrap_or("");
        let wanted =
            nexus_drivers::extra_packages(&nexus_drivers::system_modaliases(), cpu, nvidia);
        let missing: Vec<&str> = wanted
            .into_iter()
            .filter(|p| {
                let out = sys::output(
                    &in_target(&["dpkg-query", "-W", "-f", "${db:Status-Status}", p]),
                    None,
                );
                !out.is_ok_and(|o| o.stdout == "installed")
            })
            .collect();
        self.step("drivers", 84, "Checking drivers for this computer");
        if missing.is_empty() && !fonts {
            return Ok(());
        }
        // Borrow the live system's name servers for the downloads.
        let real = format!("{TARGET}/etc/resolv.conf");
        let saved = format!("{TARGET}/etc/resolv.conf.saved");
        let had = fs::rename(&real, &saved).is_ok();
        write(
            "etc/resolv.conf",
            &fs::read_to_string("/etc/resolv.conf").unwrap_or_default(),
        )?;
        let parts = match (nvidia, fonts) {
            (true, _) => "contrib non-free",
            _ => "contrib",
        };
        if nvidia || fonts {
            write("etc/apt/sources.list.d/nexus-extra.list", &format!(
                "deb http://deb.debian.org/debian trixie {parts}\ndeb http://deb.debian.org/debian trixie-updates {parts}\ndeb http://security.debian.org/debian-security trixie-security {parts}\n"
            ))?;
        }
        let online = chroot(&["apt-get", "update", "-q", "--error-on=any"]);
        if !missing.is_empty() {
            self.step(
                "drivers",
                85,
                &format!("Downloading {}", missing.join(", ")),
            );
            let mut install = vec![
                "apt-get",
                "install",
                "-y",
                "-q",
                "-o",
                "APT::Install-Recommends=true",
            ];
            install.extend(&missing);
            if let Err(e) = online.clone().and_then(|_| chroot(&install)) {
                log(&e);
                self.warnings.push(format!(
                    "These drivers could not be installed (no internet?): {}. Install them later.",
                    missing.join(", ")
                ));
            }
        }
        if fonts {
            self.step("fonts", 87, "Downloading Microsoft's core fonts");
            if let Err(e) = online.and_then(|_| microsoft_fonts()) {
                log(&e);
                // Leave no half-configured package behind.
                let _ = chroot(&["dpkg", "--purge", "ttf-mscorefonts-installer"]);
                self.warnings.push("Microsoft's fonts could not be installed (no internet?). Install ttf-mscorefonts-installer later.".into());
            }
        }
        let _ = fs::remove_file(&real);
        if had {
            let _ = fs::rename(&saved, &real);
        }
        Ok(())
    }

    fn initramfs(&self) -> Result<(), String> {
        self.step("initramfs", 88, "Preparing the start-up files");
        let boot = fs::read_dir(format!("{TARGET}/boot")).map_err(|e| e.to_string())?;
        let mut kernels = Vec::new();
        for entry in boot.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("initrd.img-") {
                let _ = fs::remove_file(entry.path());
            } else if let Some(version) = name.strip_prefix("vmlinuz-") {
                kernels.push(version.to_string());
            }
        }
        if kernels.is_empty() {
            return Err("no kernel was copied".into());
        }
        for version in kernels {
            chroot(&["update-initramfs", "-c", "-k", &version])?;
        }
        Ok(())
    }

    /// Systems that stay, other than on a disk that is erased.
    fn kept(&self) -> impl Iterator<Item = &System> {
        let l = &self.plan.layout;
        self.probe
            .disks
            .iter()
            .filter(move |d| !(l.wipe && d.path == l.disk))
            .flat_map(|d| &d.systems)
            .filter(move |s| !l.hand.as_ref().is_some_and(|h| h.erased.contains(&s.part)))
    }

    fn check_menu(&mut self) {
        let menu = fs::read_to_string(format!("{TARGET}/boot/grub/grub.cfg")).unwrap_or_default();
        let windows = self.kept().any(|s| s.kind == "windows");
        if windows && !menu.contains("Windows") {
            self.warnings.push("Windows was not added to the NexusOS boot menu. Start it from the firmware's boot menu.".into());
        }
    }

    /// Menu entries for Linux systems that start through systemd-boot: theirs
    /// is chain-loaded, so their kernels and updates stay their business.
    fn others(&self) -> Vec<(String, String, String)> {
        let mut found: Vec<(String, String, String)> = Vec::new();
        for s in self.kept() {
            let part = |path: &str| {
                self.probe
                    .disks
                    .iter()
                    .flat_map(|d| &d.partitions)
                    .find(|p| p.path == path)
            };
            let Some(esp) = s.systemd_boot.as_deref().and_then(part) else {
                continue;
            };
            let linux = part(&s.part).map(|p| p.fs_uuid.clone()).unwrap_or_default();
            if let Some(entry) = chain_entry(&s.name, &esp.fs_uuid) {
                if found.iter().all(|f| f.1 != esp.fs_uuid) {
                    found.push((entry, esp.fs_uuid.clone(), safe_uuid(&linux)));
                }
            }
        }
        found
    }

    fn write_others(&mut self) -> Result<(), String> {
        let others = self.others();
        if others.is_empty() {
            return Ok(());
        }
        let entries: String = others.iter().map(|o| o.0.as_str()).collect();
        let script = "etc/grub.d/30_os-prober-nexus";
        write(
            script,
            &format!("#!/bin/sh\n# Other systems with a boot loader of their own.\nexec tail -n +4 \"$0\"\n{entries}"),
        )?;
        fs::set_permissions(
            format!("{TARGET}/{script}"),
            fs::Permissions::from_mode(0o755),
        )
        .map_err(|e| format!("{script}: {e}"))?;
        if self.probe.secure_boot {
            self.warnings.push("Secure Boot is on: if the other Linux does not start from the NexusOS boot menu, choose it in the computer's own boot menu.".into());
        }
        Ok(())
    }

    /// Last, because this is what changes how the computer starts.
    fn bootloader(&mut self, dev: &Devices) -> Result<(), String> {
        let l = &self.plan.layout;
        self.step("bootloader", 92, "Installing the boot menu");
        self.state = "NexusOS is copied but its boot menu is unfinished. If this computer does not start your other system, choose it in the firmware's boot menu.".into();
        // The splash's colour file must exist before the menu that names it.
        if Path::new(&format!("{TARGET}/usr/bin/nexus-splash")).exists() {
            chroot(&["nexus-splash", "set-colours"])?;
        }
        if !l.uefi {
            // The menu exists before the MBR points at it.
            fs::create_dir_all(format!("{TARGET}/boot/grub")).map_err(|e| e.to_string())?;
            chroot(&["update-grub"])?;
            self.check_menu();
            chroot(&["grub-install", "--target=i386-pc", &l.disk])?;
            return Ok(());
        }
        let esp = dev.esp.as_deref().ok_or("no EFI System Partition")?;
        // Debian's signed GRUB only reads EFI/debian, so that is our folder.
        // It is new: a partition that already had one is not used.
        chroot(&[
            "grub-install",
            "--target=x86_64-efi",
            "--efi-directory=/boot/efi",
            "--bootloader-id=debian",
            "--uefi-secure-boot",
            "--no-nvram",
        ])?;
        chroot(&["update-grub"])?;
        self.check_menu();
        let l = &self.plan.layout;
        let efi = format!("{TARGET}/boot/efi/EFI");
        // The fallback name only on a partition we made ourselves.
        if matches!(l.esp, Some(Slot::New { .. })) {
            fs::create_dir_all(format!("{efi}/BOOT")).map_err(|e| e.to_string())?;
            for (from, to) in [
                ("grubx64.efi", "grubx64.efi"),
                ("mmx64.efi", "mmx64.efi"),
                ("shimx64.efi", "BOOTX64.EFI"),
            ] {
                fs::copy(format!("{efi}/debian/{from}"), format!("{efi}/BOOT/{to}"))
                    .map_err(|e| format!("cannot write the fallback boot file {to}: {e}"))?;
            }
        }

        let part = table(&l.disk)?
            .partitions
            .into_iter()
            .find(|p| p.node == esp)
            .ok_or("the EFI System Partition is not on this disk")?;
        let number = parse::number(&part.node).to_string();
        let before = boot_entries();
        // A new entry goes first in the boot order; all others stay.
        let added = run(&[
            "efibootmgr",
            "--quiet",
            "--create",
            "--disk",
            &l.disk,
            "--part",
            &number,
            "--loader",
            "\\EFI\\debian\\shimx64.efi",
            "--label",
            "NexusOS",
        ]);
        match added {
            // Only an older NexusOS of this very partition is taken away.
            Ok(_) => {
                for e in &before {
                    if e.label == "NexusOS"
                        && !part.uuid.is_empty()
                        && e.path.to_lowercase().contains(&part.uuid.to_lowercase())
                    {
                        delete_entry(&e.id);
                    }
                }
            }
            Err(e) => {
                log(&e);
                self.warnings.push("The firmware did not accept a NexusOS boot entry. Pick NexusOS (or this disk) in the firmware's boot menu.".into());
            }
        }
        Ok(())
    }

    fn run(&mut self) -> Result<(), String> {
        let mut mounts = Mounts::default();
        self.backup()?;
        self.shrink()?;
        let dev = self.partition()?;
        let root = self.format(&dev, &mut mounts)?;

        mounts.mount(&[&root], TARGET)?;
        if let Some(boot) = &dev.boot {
            mounts.mount(&[boot], &format!("{TARGET}/boot"))?;
        }
        self.copy()?;
        self.mount_extras(&mut mounts)?;
        if let Some(esp) = &dev.esp {
            mounts.mount(
                &["-t", "vfat", "-o", "umask=0077", esp],
                &format!("{TARGET}/boot/efi"),
            )?;
        }
        for (args, at) in [
            (["--rbind", "/dev"], "dev"),
            (["-t", "proc"], "proc"),
            (["-t", "sysfs"], "sys"),
            (["-t", "tmpfs"], "run"),
        ] {
            let mut full = args.to_vec();
            if args[0] == "-t" {
                full.push(args[1]);
            }
            mounts.mount(&full, &format!("{TARGET}/{at}"))?;
        }
        // os-prober reads udev's records.
        mounts.mount(&["--bind", "/run/udev"], &format!("{TARGET}/run/udev"))?;
        if self.plan.layout.uefi {
            mounts.mount(
                &["-t", "efivarfs", "efivarfs"],
                &format!("{TARGET}/sys/firmware/efi/efivars"),
            )?;
        }

        self.clean()?;
        self.configure(&dev, &root)?;
        self.write_others()?;
        self.accounts()?;
        self.extras()?;
        self.initramfs()?;
        self.bootloader(&dev)?;

        self.step("finish", 97, "Finishing");
        write(
            "etc/nexusos-install",
            &format!(
                "installed_by=nexus-installer {}\nuefi={}\n",
                env!("CARGO_PKG_VERSION"),
                self.plan.layout.uefi
            ),
        )?;
        let kept = format!("{TARGET}/var/lib/nexus-installer");
        run(&["mkdir", "-p", "-m", "700", &kept])?;
        run(&["cp", "-r", &format!("{WORK}/backup/."), &kept])?;
        self.backup_on_esp(false)?;
        if let Some(path) = sys::log_path() {
            run(&[
                "install",
                "-D",
                "-m",
                "600",
                &path,
                &format!("{TARGET}/var/log/nexus-installer.log"),
            ])?;
        }
        run(&["sync"])?;
        match &self.plan.layout.esp {
            Some(Slot::Existing(esp)) => flush(esp),
            _ => Ok(()),
        }
    }
}

/// Makes the drive write out what it holds: unmounting a FAT volume does not.
fn flush(device: &str) -> Result<(), String> {
    fs::File::open(device)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("cannot finish writing {device}: {e}"))
}

/// The name glibc's own list has for a UTF-8 language: most end in ".UTF-8",
/// some ("en_IN", "ta_IN") do not.
fn supported_locale(list: &str, wanted: &str) -> Option<String> {
    let has = |name: &str| list.lines().any(|l| l.trim() == format!("{name} UTF-8"));
    let short = wanted.replacen(".UTF-8", "", 1);
    if has(wanted) {
        Some(wanted.into())
    } else {
        has(&short).then_some(short)
    }
}

/// Only characters a UUID has, so it is safe in a shell file.
fn safe_uuid(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_ascii_hexdigit() || *c == '-')
        .collect()
}

/// A GRUB entry for another system's systemd-boot. The name comes from that
/// system's own files, so nothing in it may mean anything to GRUB or a shell.
pub fn chain_entry(name: &str, esp_uuid: &str) -> Option<String> {
    let name: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || " ._-!()+".contains(*c))
        .take(60)
        .collect();
    let uuid = safe_uuid(esp_uuid);
    (!name.trim().is_empty() && !uuid.is_empty()).then(|| {
        format!(
            "menuentry '{name}' --class os {{\n\tinsmod part_gpt\n\tinsmod fat\n\tinsmod chain\n\tsearch --no-floppy --fs-uuid --set=root {uuid}\n\tchainloader /EFI/systemd/systemd-bootx64.efi\n}}\n"
        )
    })
}

#[derive(Debug, PartialEq, Eq)]
pub struct BootEntry {
    pub id: String,
    pub label: String,
    pub path: String,
}

/// The entries in the output of `efibootmgr`.
pub fn parse_entries(out: &str) -> Vec<BootEntry> {
    out.lines()
        .filter_map(|line| {
            let (id, rest) = line.strip_prefix("Boot")?.split_once(' ')?;
            let id = id.trim_end_matches('*');
            if id.len() != 4 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            let (label, path) = rest.split_once('\t').unwrap_or((rest, ""));
            Some(BootEntry {
                id: id.into(),
                label: label.trim().into(),
                path: path.into(),
            })
        })
        .collect()
}

fn boot_entries() -> Vec<BootEntry> {
    parse_entries(&run(&["efibootmgr"]).unwrap_or_default())
}

fn delete_entry(id: &str) {
    let _ = run(&["efibootmgr", "--quiet", "--delete-bootnum", "--bootnum", id]);
}

fn boot_order() -> Option<String> {
    let out = run(&["efibootmgr"]).ok()?;
    let line = out.lines().find_map(|l| l.strip_prefix("BootOrder:"))?;
    Some(line.trim().to_string())
}

/// After a failed install: no entry of ours, and the order as it was.
fn put_back(order: &str, had: &[BootEntry]) {
    if boot_order().as_deref() == Some(order) {
        return;
    }
    for e in boot_entries() {
        if e.label == "NexusOS" && had.iter().all(|h| h.id != e.id) {
            delete_entry(&e.id);
        }
    }
    let _ = run(&["efibootmgr", "--quiet", "--bootorder", order]);
}

/// Bytes in use on the file system that holds `path`.
fn used_bytes(path: &str) -> u64 {
    let out = sys::output(&["stat", "-f", "-c", "%b %f %S", path], None);
    let text = out.map(|o| o.stdout).unwrap_or_default();
    let n: Vec<u64> = text
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    if n.len() == 3 {
        (n[0] - n[1]) * n[2]
    } else {
        0
    }
}

/// Runs the plan. `probe` must be fresh and the plan must match it.
pub fn apply(
    plan: &Plan,
    probe: &Probe,
    secrets: &Secrets,
    progress: &dyn Fn(&str, u8, &str),
) -> Result<Vec<String>, Failure> {
    let early = |message: String| Failure {
        message,
        disk_state: "Nothing was changed.".into(),
    };
    if !Path::new(SOURCE).is_dir() {
        return Err(early("This only runs on the NexusOS live system.".into()));
    }
    secrets.check(plan.answers.encrypt).map_err(early)?;
    preflight(&plan.answers).map_err(early)?;
    // Without it the other encrypted partitions are never opened and the
    // installed system stops in emergency mode.
    let locked = plan.answers.encrypt
        && plan.layout.hand.as_ref().is_some_and(|h| h.extras.iter().any(|e| e.format));
    if locked && !Path::new(&format!("{SOURCE}{CRYPT_AT_BOOT}")).is_file() && !Path::new(CRYPT_AT_BOOT).is_file() {
        return Err(early("This system cannot open a second encrypted partition at start. Encrypt the system partition only, or do not encrypt.".into()));
    }
    let mut ctx = Ctx {
        plan,
        secrets,
        probe,
        progress,
        extras: Vec::new(),
        state: "Nothing was changed.".into(),
        warnings: plan.warnings.clone(),
    };
    let order = plan.layout.uefi.then(boot_order).flatten();
    let had = if order.is_some() {
        boot_entries()
    } else {
        Vec::new()
    };
    let result = ctx.run();
    match result {
        Ok(()) => {
            ctx.step("done", 100, "NexusOS is installed");
            Ok(ctx.warnings)
        }
        Err(message) => {
            if let Some(order) = &order {
                put_back(order, &had);
            }
            let disk_state = ctx.state.clone();
            log(&format!("FAILED: {message}\n{disk_state}"));
            Err(Failure {
                message,
                disk_state,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_systems_name_cannot_write_the_menu() {
        let e = chain_entry("Pop!_OS\" {\n}; $(reboot) 24", "AB12-3F\" x").unwrap();
        assert!(
            e.starts_with("menuentry 'Pop!_OS  (reboot) 24' --class os {"),
            "{e}"
        );
        assert!(e.contains("--set=root AB12-3F\n"));
        assert!(chain_entry("\"$", "AB").is_none() && chain_entry("x", "").is_none());
    }

    #[test]
    fn finds_a_language_under_either_name() {
        let list = "en_US.UTF-8 UTF-8\nen_IN UTF-8\nde_DE ISO-8859-1\n";
        let found = |w| supported_locale(list, w);
        assert_eq!(found("en_US.UTF-8").as_deref(), Some("en_US.UTF-8"));
        assert_eq!(found("en_IN.UTF-8").as_deref(), Some("en_IN"));
        assert_eq!(found("de_DE.UTF-8"), None);
    }

    #[test]
    fn reads_firmware_entries() {
        let out = "BootCurrent: 0001\nBootOrder: 0001,0000\nBoot0000* Windows Boot Manager\tHD(1,GPT,ab)/File(x)\nBoot0001  NexusOS\tHD(1,GPT,cd)\n";
        let e = parse_entries(out);
        assert_eq!(e.len(), 2);
        assert_eq!(
            (e[0].id.as_str(), e[0].label.as_str()),
            ("0000", "Windows Boot Manager")
        );
        assert_eq!(
            (e[1].label.as_str(), e[1].path.as_str()),
            ("NexusOS", "HD(1,GPT,cd)")
        );
    }
}
