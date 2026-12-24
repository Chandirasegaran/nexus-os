//! Carrying out partitions by hand. What writes to the disk, in this order:
//! `shrink_by_hand` (file systems only), `partition_by_hand` (one write of the
//! table) and `format_by_hand` (after `check_target` says it is the planned
//! partition). A power cut at any point leaves the systems that were not
//! deleted or formatted starting as before.

use super::{chroot, run, run_in, settle, table, uuid, Ctx, Devices, MAPPER, TARGET, WORK};
use crate::answers::{Fs, Use};
use crate::parse::{self, Table};
use crate::plan::hand::{Extra, Hand};
use crate::plan::Slot;
use crate::probe::{Disk, Part};
use crate::sys::{self, log, Mounts};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

/// The boot code at the start of an old MBR table.
const BOOT_CODE: usize = 440;
const KEYS: &str = "etc/nexus-keys";

/// A home, data or swap partition that is ready.
pub(super) struct Made {
    mount: Option<Use>,
    /// The device with the file system on it.
    device: String,
    fs: Fs,
    formatted: bool,
    /// The partition under an encrypted volume, and the volume's name.
    locked: Option<(String, &'static str)>,
}

fn mapper_name(mount: Use) -> &'static str {
    match mount {
        Use::Home => "nexus-home",
        Use::Data => "nexus-data",
        Use::Swap => "nexus-swap",
        Use::Root | Use::Boot => MAPPER,
    }
}

fn options(fs: Fs, root: bool) -> String {
    match (fs, root) {
        (Fs::Ext4, true) => "ext4 defaults,errors=remount-ro 0 1".into(),
        (Fs::Ext4, false) => "ext4 defaults 0 2".into(),
        (other, _) => format!("{} defaults 0 0", other.name()),
    }
}

fn node_name(disk: &str, number: u32) -> String {
    let p = if disk.ends_with(|c: char| c.is_ascii_digit()) {
        "p"
    } else {
        ""
    };
    format!("{disk}{p}{number}")
}

/// The script for `sfdisk`: the dump of the table as it is, without what is
/// deleted, with the new sizes and the new partitions. Lines of partitions that
/// stay are kept as they are, so their ids, names and flags stay too.
pub(super) fn table_script(disk: &str, dump: &str, hand: &Hand) -> Result<String, String> {
    let mut script = String::new();
    let mut seen = Vec::new();
    for line in dump.lines() {
        let Some((node, rest)) = line.split_once(" : ") else {
            script += line;
            script += "\n";
            continue;
        };
        let number = parse::number(node.trim());
        seen.push(number);
        if hand.deletes.contains(&number) {
            continue;
        }
        match hand.shrinks.iter().find(|s| s.number == number) {
            Some(s) => {
                let fields: Vec<String> = rest
                    .split(',')
                    .map(|f| {
                        if f.trim_start().starts_with("size=") {
                            format!(" size={}", s.new_sectors)
                        } else {
                            f.to_string()
                        }
                    })
                    .collect();
                script += &format!("{node} : {}\n", fields.join(","));
            }
            None => {
                script += line;
                script += "\n";
            }
        }
    }
    let shrunk = hand.shrinks.iter().map(|s| s.number);
    if let Some(n) = hand
        .deletes
        .iter()
        .copied()
        .chain(shrunk)
        .find(|n| !seen.contains(n))
    {
        return Err(format!("partition {n} is not in the table"));
    }
    for c in &hand.creates {
        if seen.contains(&c.number) && !hand.deletes.contains(&c.number) {
            return Err(format!("partition number {} is taken", c.number));
        }
        let name = if c.name.is_empty() {
            String::new()
        } else {
            format!(", name=\"{}\"", c.name)
        };
        script += &format!(
            "{} : start={}, size={}, type={}{name}\n",
            node_name(disk, c.number),
            c.start,
            c.sectors,
            c.kind
        );
    }
    Ok(script)
}

/// Is the new table exactly the old one with the planned changes?
pub(super) fn as_planned(disk: &str, before: &Table, after: &Table, hand: &Hand) -> bool {
    type Row = (String, u64, u64, String, String, String, String);
    let row = |e: &parse::Entry| -> Row {
        (
            e.node.clone(),
            e.start,
            e.size,
            e.kind.to_lowercase(),
            e.uuid.clone(),
            e.name.clone(),
            e.attrs.clone(),
        )
    };
    let mut wanted: Vec<Row> = before
        .partitions
        .iter()
        .filter(|e| !hand.deletes.contains(&parse::number(&e.node)))
        .map(|e| {
            let mut r = row(e);
            if let Some(s) = hand
                .shrinks
                .iter()
                .find(|s| s.number == parse::number(&e.node))
            {
                r.2 = s.new_sectors;
            }
            r
        })
        .collect();
    let mut found: Vec<Row> = after.partitions.iter().map(row).collect();
    for c in &hand.creates {
        let node = node_name(disk, c.number);
        let Some(at) = found.iter().position(|r| r.0 == node) else {
            return false;
        };
        let new = found.remove(at);
        if (new.1, new.2) != (c.start, c.sectors) || new.3 != c.kind.to_lowercase() {
            return false;
        }
    }
    wanted.sort();
    found.sort();
    before.label == after.label && before.id == after.id && wanted == found
}

/// The partition about to be formatted is the planned one: the kernel has it
/// where the plan has it, and an old one still holds what was probed.
fn check_target(
    node: &str,
    start: u64,
    sectors: u64,
    sector: u64,
    old: Option<&Part>,
) -> Result<(), String> {
    let name = node.trim_start_matches("/dev/");
    let number = |what: &str| {
        fs::read_to_string(format!("/sys/class/block/{name}/{what}"))
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    // The kernel counts in units of 512 bytes.
    let unit = sector / 512;
    if (number("start"), number("size")) != (Some(start * unit), Some(sectors * unit)) {
        return Err(format!(
            "{node} is not the planned partition; it is not formatted."
        ));
    }
    if let Some(p) = old {
        let out = sys::output(&["blkid", "-p", "-o", "export", node], None)?;
        let tags = parse::blkid(&out.stdout);
        let get = |k: &str| tags.get(k).cloned().unwrap_or_default();
        let same = p.bitlocker || (get("TYPE") == p.fstype && get("UUID") == p.fs_uuid);
        if !same {
            return Err(format!(
                "{node} holds something else now; it is not formatted."
            ));
        }
    }
    Ok(())
}

fn mkfs(fs: Fs, label: &str, device: &str) -> Result<(), String> {
    let force = if fs == Fs::Ext4 { "-F" } else { "-f" };
    let tool = format!("mkfs.{}", fs.name());
    run(&[&tool, force, "-q", "-L", label, device]).map(drop)
}

impl Ctx<'_> {
    fn hand(&self) -> Result<Hand, String> {
        self.plan
            .layout
            .hand
            .clone()
            .ok_or_else(|| "no by-hand plan".into())
    }

    fn disk(&self) -> Result<&Disk, String> {
        let l = &self.plan.layout;
        self.probe
            .disks
            .iter()
            .find(|d| d.path == l.disk)
            .ok_or_else(|| format!("{} is gone", l.disk))
    }

    /// Only the file systems; their partitions follow in the one table write.
    pub(super) fn shrink_by_hand(&mut self) -> Result<(), String> {
        for s in self.hand()?.shrinks {
            let name = self
                .disk()?
                .systems
                .iter()
                .find(|x| x.part == s.path)
                .map_or_else(|| s.path.clone(), |x| x.name.clone());
            if s.linux {
                self.shrink_ext4(&s, &name)?;
            } else {
                self.shrink_ntfs(&s)?;
            }
        }
        Ok(())
    }

    /// Deletes, new sizes and new partitions in one write of the table, which
    /// is then read again and compared with the plan.
    fn write_table(&mut self, hand: &Hand) -> Result<(), String> {
        if hand.deletes.is_empty() && hand.creates.is_empty() && hand.shrinks.is_empty() {
            return Ok(());
        }
        let disk = self.plan.layout.disk.clone();
        self.step("partition", 23, "Writing the partition table");
        for p in &self.disk()?.partitions {
            if p.fstype == "swap" {
                let _ = sys::output(&["swapoff", &p.path], None);
            }
        }
        let before = table(&disk)?;
        let dump = sys::output(&["sfdisk", "--dump", &disk], None)?;
        if dump.code != 0 {
            return Err("the partition table cannot be read".into());
        }
        let script = table_script(&disk, &dump.stdout, hand)?;
        log(&script);
        let dos = before.label == "dos";
        let mut code = [0; BOOT_CODE];
        if dos {
            fs::File::open(&disk)
                .and_then(|mut f| f.read_exact(&mut code))
                .map_err(|e| format!("{disk}: {e}"))?;
        }
        let written = run_in(
            &[
                "sfdisk",
                "--wipe",
                "never",
                "--wipe-partitions",
                "never",
                &disk,
            ],
            script.as_bytes(),
        );
        if dos {
            keep_boot_code(&disk, &code)?;
        }
        settle(&disk)?;
        let ok = written.is_ok()
            && table(&disk).is_ok_and(|after| as_planned(&disk, &before, &after, hand));
        if !ok {
            run_in(
                &["sfdisk", "--wipe", "never", &disk],
                dump.stdout.as_bytes(),
            )?;
            if dos {
                keep_boot_code(&disk, &code)?;
            }
            settle(&disk)?;
            return Err(format!(
                "The partition table did not change as expected and was put back. {}",
                written.err().unwrap_or_default()
            ));
        }
        Ok(())
    }

    pub(super) fn partition_by_hand(&mut self) -> Result<Devices, String> {
        let hand = self.hand()?;
        self.write_table(&hand)?;
        if !hand.erased.is_empty() || !hand.shrinks.is_empty() {
            self.state = "The partitions are changed as you chose. Systems you did not delete or format start as before. NexusOS is unfinished.".into();
        } else {
            self.state =
                "Your other systems start as before. The NexusOS partitions are unfinished.".into();
        }
        let now = table(&self.plan.layout.disk)?;
        let node = |slot: &Slot| match slot {
            Slot::Existing(path) => Ok(path.clone()),
            Slot::New { start, .. } => now
                .partitions
                .iter()
                .find(|p| p.start == *start)
                .map(|p| p.node.clone())
                .ok_or_else(|| "a new partition did not appear".to_string()),
        };
        let l = &self.plan.layout;
        Ok(Devices {
            bios_boot: l.bios_boot.as_ref().map(&node).transpose()?,
            esp: l.esp.as_ref().map(&node).transpose()?,
            boot: l.boot.as_ref().map(&node).transpose()?,
            root: node(&l.root)?,
        })
    }

    /// The node of a slot, after checking that it is the planned partition.
    /// Returns what was there before, for a partition that already existed.
    fn target(&self, slot: &Slot) -> Result<(String, Option<Part>), String> {
        let disk = self.disk()?;
        let (node, start, sectors, old) = match slot {
            Slot::Existing(path) => {
                let p = disk
                    .partitions
                    .iter()
                    .find(|p| &p.path == path)
                    .ok_or_else(|| format!("{path} is gone"))?;
                (path.clone(), p.start, p.sectors, Some(p.clone()))
            }
            Slot::New { start, sectors } => {
                let node = table(&disk.path)?
                    .partitions
                    .into_iter()
                    .find(|p| p.start == *start)
                    .ok_or("a new partition did not appear")?
                    .node;
                (node, *start, *sectors, None)
            }
        };
        check_target(&node, start, sectors, disk.sector, old.as_ref())?;
        // Old signatures would confuse the tools that look later.
        run(&["wipefs", "--all", "--force", &node])?;
        Ok((node, old))
    }

    /// LUKS2 on `node` with the passphrase, and a key file inside the encrypted
    /// system so that one passphrase opens everything. Returns the volume.
    fn lock(&self, node: &str, name: &'static str, mounts: &mut Mounts) -> Result<String, String> {
        let pass = self.secrets.passphrase.as_ref().ok_or("no passphrase")?;
        let dir = format!("{WORK}/keys");
        fs::create_dir_all(&dir).map_err(|e| format!("{dir}: {e}"))?;
        let key = format!("{dir}/{name}.key");
        let mut random = [0u8; 512];
        fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut random))
            .map_err(|e| format!("/dev/urandom: {e}"))?;
        fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o400)
            .open(&key)
            .and_then(|mut f| f.write_all(&random))
            .map_err(|e| format!("{key}: {e}"))?;
        run_in(
            &[
                "cryptsetup",
                "luksFormat",
                "--type",
                "luks2",
                "--batch-mode",
                "--key-file=-",
                node,
            ],
            pass.as_bytes(),
        )?;
        // A random key needs no slow key derivation.
        run_in(
            &[
                "cryptsetup",
                "luksAddKey",
                "--batch-mode",
                "--pbkdf",
                "pbkdf2",
                "--pbkdf-force-iterations",
                "1000",
                "--key-file=-",
                node,
                &key,
            ],
            pass.as_bytes(),
        )?;
        run(&["cryptsetup", "open", "--key-file", &key, node, name])?;
        mounts.mappers.push(name.into());
        Ok(format!("/dev/mapper/{name}"))
    }

    /// Returns the device that holds `/`.
    pub(super) fn format_by_hand(
        &mut self,
        dev: &Devices,
        mounts: &mut Mounts,
    ) -> Result<String, String> {
        let (l, hand) = (self.plan.layout.clone(), self.hand()?);
        let encrypt = self.plan.answers.encrypt;
        self.step("format", 26, "Formatting");
        if let Some(slot @ Slot::New { .. }) = &l.esp {
            let (esp, _) = self.target(slot)?;
            run(&["mkfs.vfat", "-F", "32", "-n", "NEXUSESP", &esp])?;
        }
        if let Some(slot) = &l.boot {
            let (boot, _) = self.target(slot)?;
            mkfs(Fs::Ext4, "nexusboot", &boot)?;
        }
        if let Some(slot @ Slot::New { .. }) = &l.bios_boot {
            self.target(slot)?;
        }
        let (node, _) = self.target(&l.root)?;
        if node != dev.root {
            return Err("the system partition moved; nothing more is written".into());
        }
        let root = if encrypt {
            let pass = self.secrets.passphrase.as_ref().ok_or("no passphrase")?;
            run_in(
                &[
                    "cryptsetup",
                    "luksFormat",
                    "--type",
                    "luks2",
                    "--batch-mode",
                    "--key-file=-",
                    &node,
                ],
                pass.as_bytes(),
            )?;
            run_in(
                &["cryptsetup", "open", "--key-file=-", &node, MAPPER],
                pass.as_bytes(),
            )?;
            mounts.mappers.push(MAPPER.into());
            format!("/dev/mapper/{MAPPER}")
        } else {
            node
        };
        mkfs(hand.root_fs, "nexusos", &root)?;
        for extra in &hand.extras {
            let made = self.make_extra(extra, encrypt, mounts)?;
            self.extras.push(made);
        }
        Ok(root)
    }

    fn make_extra(&self, e: &Extra, encrypt: bool, mounts: &mut Mounts) -> Result<Made, String> {
        let mut made = Made {
            mount: e.mount,
            device: String::new(),
            fs: e.fs,
            formatted: e.format,
            locked: None,
        };
        if !e.format {
            let Slot::Existing(path) = &e.slot else {
                return Err("a new partition must be formatted".into());
            };
            made.device = path.clone();
            return Ok(made);
        }
        let (node, old) = self.target(&e.slot)?;
        made.device = node.clone();
        if let (true, Some(mount)) = (encrypt, e.mount) {
            let name = mapper_name(mount);
            made.device = self.lock(&node, name, mounts)?;
            made.locked = Some((node, name));
        }
        if e.mount == Some(Use::Swap) {
            // Another system may name this swap by its id: it keeps it.
            let id = old.filter(|p| p.fstype == "swap").map(|p| p.fs_uuid);
            let mut args = vec!["mkswap", "-L", "nexusswap"];
            if let Some(id) = id.as_deref().filter(|i| !i.is_empty() && !encrypt) {
                args.extend(["-U", id]);
            }
            args.push(&made.device);
            run(&args)?;
        } else {
            let label = match e.mount {
                Some(Use::Home) => "nexushome",
                Some(Use::Data) => "nexusdata",
                _ => "data",
            };
            mkfs(e.fs, label, &made.device)?;
        }
        Ok(made)
    }

    /// `/home` and `/data` in the new system, after the copy.
    pub(super) fn mount_extras(&self, mounts: &mut Mounts) -> Result<(), String> {
        for m in &self.extras {
            if let Some(mount @ (Use::Home | Use::Data)) = m.mount {
                mounts.mount(&[&m.device], &format!("{TARGET}{}", mount.path()))?;
            }
        }
        Ok(())
    }

    pub(super) fn root_options(&self) -> String {
        let fs = self
            .plan
            .layout
            .hand
            .as_ref()
            .map_or(Fs::Ext4, |h| h.root_fs);
        options(fs, true)
    }

    pub(super) fn extra_fstab(&self) -> Result<String, String> {
        let mut lines = String::new();
        for m in &self.extras {
            match m.mount {
                Some(Use::Swap) => {
                    lines += &format!("UUID={} none swap sw 0 0\n", uuid(&m.device)?);
                }
                Some(mount @ (Use::Home | Use::Data)) => {
                    lines += &format!(
                        "UUID={} {} {}\n",
                        uuid(&m.device)?,
                        mount.path(),
                        options(m.fs, false)
                    );
                }
                _ => {}
            }
        }
        Ok(lines)
    }

    /// The other encrypted volumes, each with its key file, which this copies
    /// into the encrypted system.
    pub(super) fn extra_crypttab(&self) -> Result<String, String> {
        let mut lines = String::new();
        let dir = format!("{TARGET}/{KEYS}");
        for (node, name) in self.extras.iter().filter_map(|m| m.locked.as_ref()) {
            fs::create_dir_all(&dir).map_err(|e| format!("{dir}: {e}"))?;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("{dir}: {e}"))?;
            let (from, to) = (
                format!("{WORK}/keys/{name}.key"),
                format!("{dir}/{name}.key"),
            );
            fs::copy(&from, &to).map_err(|e| format!("{to}: {e}"))?;
            let _ = fs::remove_file(&from);
            lines += &format!(
                "{name} UUID={} /{KEYS}/{name}.key luks,discard\n",
                uuid(node)?
            );
        }
        Ok(lines)
    }

    /// A folder that was kept gets the start-up files it does not have, made as
    /// the user's own. Nothing that is there is replaced or given away.
    pub(super) fn fill_kept_home(&self) -> Result<(), String> {
        if self
            .plan
            .layout
            .hand
            .as_ref()
            .is_some_and(|h| h.uid.is_some())
        {
            let user = &self.plan.answers.username;
            let home = format!("/home/{user}/");
            chroot(&[
                "runuser",
                "-u",
                user,
                "--",
                "cp",
                "-r",
                "--update=none",
                "/etc/skel/.",
                &home,
            ])?;
        }
        Ok(())
    }

    /// A data partition that was formatted belongs to the new user; kept files
    /// keep their owners.
    pub(super) fn give_new_data(&self) -> Result<(), String> {
        let user = &self.plan.answers.username;
        if self
            .extras
            .iter()
            .any(|m| m.mount == Some(Use::Data) && m.formatted)
        {
            chroot(&["chown", &format!("{user}:{user}"), "/data"])?;
        }
        Ok(())
    }
}

fn keep_boot_code(disk: &str, code: &[u8; BOOT_CODE]) -> Result<(), String> {
    let mut now = [0; BOOT_CODE];
    let fail = |e: std::io::Error| format!("{disk}: {e}");
    fs::File::open(disk)
        .and_then(|mut f| f.read_exact(&mut now))
        .map_err(fail)?;
    if &now != code {
        log("the table write changed the boot code; putting it back");
        fs::OpenOptions::new()
            .write(true)
            .open(disk)
            .and_then(|mut f| {
                f.write_all(code)?;
                f.sync_all()
            })
            .map_err(fail)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::hand::NewPart;
    use crate::plan::Shrink;

    const DUMP: &str =
        "label: gpt\nlabel-id: AB\ndevice: /dev/nvme0n1\nunit: sectors\nsector-size: 512\n\n\
        /dev/nvme0n1p1 : start=        2048, size=      532480, type=E, uuid=U1, name=\"EFI\"\n\
        /dev/nvme0n1p2 : start=      534528, size=     1000000, type=W, uuid=U2\n\
        /dev/nvme0n1p3 : start=     1536000, size=     1000000, type=L, uuid=U3\n";

    fn hand() -> Hand {
        Hand {
            deletes: vec![3],
            shrinks: vec![Shrink {
                path: "/dev/nvme0n1p2".into(),
                number: 2,
                old_sectors: 1000000,
                new_sectors: 500000,
                fs_bytes: 0,
                linux: false,
            }],
            creates: vec![NewPart {
                number: 3,
                start: 1036288,
                sectors: 2048,
                kind: "0FC6".into(),
                name: "NexusOS".into(),
            }],
            ..Hand::default()
        }
    }

    #[test]
    fn writes_only_the_planned_changes_in_the_table() {
        let script = table_script("/dev/nvme0n1", DUMP, &hand()).unwrap();
        assert!(script.contains("label-id: AB\n"));
        assert!(script.contains("size=      532480, type=E, uuid=U1, name=\"EFI\""));
        assert!(
            script.contains("/dev/nvme0n1p2 : start=      534528, size=500000, type=W, uuid=U2\n")
        );
        assert!(!script.contains("U3"));
        assert!(script
            .ends_with("/dev/nvme0n1p3 : start=1036288, size=2048, type=0FC6, name=\"NexusOS\"\n"));
        let mut wrong = hand();
        wrong.deletes = vec![7];
        assert!(table_script("/dev/nvme0n1", DUMP, &wrong).is_err());
        wrong.deletes = vec![];
        assert!(
            table_script("/dev/nvme0n1", DUMP, &wrong).is_err(),
            "number 3 is taken"
        );
    }

    #[test]
    fn a_table_that_differs_is_noticed() {
        let entry = |n: u32, start: u64, size: u64, uuid: &str| parse::Entry {
            node: format!("/dev/vda{n}"),
            start,
            size,
            kind: "0fc6".into(),
            uuid: uuid.into(),
            name: String::new(),
            attrs: String::new(),
        };
        let table = |partitions| Table {
            label: "gpt".into(),
            id: "AB".into(),
            firstlba: None,
            lastlba: None,
            sectorsize: 512,
            partitions,
        };
        let before = table(vec![
            entry(1, 2048, 100, "U1"),
            entry(2, 4096, 1000000, "U2"),
            entry(3, 2000000, 100, "U3"),
        ]);
        let new = entry(3, 1036288, 2048, "N");
        let after = table(vec![
            entry(1, 2048, 100, "U1"),
            entry(2, 4096, 500000, "U2"),
            new.clone(),
        ]);
        assert!(as_planned("/dev/vda", &before, &after, &hand()));
        let moved = table(vec![
            entry(1, 2049, 100, "U1"),
            entry(2, 4096, 500000, "U2"),
            new.clone(),
        ]);
        assert!(!as_planned("/dev/vda", &before, &moved, &hand()));
        let lost = table(vec![entry(2, 4096, 500000, "U2"), new]);
        assert!(!as_planned("/dev/vda", &before, &lost, &hand()));
    }
}
