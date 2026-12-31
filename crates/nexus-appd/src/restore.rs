//! Restore points, as the app service offers them (docs/upgrades.md, "Step 3").
//! The engine is `nexus-restore`; here are the questions before it runs, the
//! boot menu, and what the first start after going back has to do.

use crate::{
    Error, Plan, Result, base_name,
    apt::command,
    work::{NO_ROOM, Progress, Work},
    write_atomic,
};
use nexus_restore::{Holds, Manifest, Root, boot, flip, make, tree};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

/// A point this old is offered for removal.
const OLD: u64 = 14 * 24 * 3600;
/// Below this much free space, too.
const SHORT: u64 = 5 << 30;
/// Room the update itself takes, when its plan does not say.
const MORE: u64 = 300 << 20;
/// The version somebody went back from: it does not install by itself.
const HELD: &str = "restore-held";
/// What the desktop says once after going back or forward.
pub const WENT: &str = "restore-went.json";
const USED: &str = "restore-used.json";
/// The start-up file's part: without it there is no going back.
const IN_INITRAMFS: [&str; 2] = ["scripts/local-bottom/nexus-restore", "libexec/nexus-restore"];
const NEEDED: [&str; 3] = [
    "/usr/libexec/nexus-restore",
    "/usr/share/initramfs-tools/scripts/local-bottom/nexus-restore",
    "/etc/grub.d/12_nexus_restore",
];
const ENV: &str = "/boot/grub/grubenv";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Info {
    pub id: u32,
    pub version: String,
    pub when: u64,
    /// Bytes it uses, as last measured; 0 when not known.
    pub used: u64,
    pub back: bool,
    pub forward: bool,
    /// Old, or space is short: removing it is suggested.
    pub suggest_removal: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overview {
    /// Whether this computer can have restore points at all.
    pub supported: bool,
    pub points: Vec<Info>,
    /// Why the last going back did not happen.
    pub failed: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Went {
    pub back: bool,
    pub version: String,
    pub when: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn words(e: nexus_restore::Error) -> Error {
    use nexus_restore::Error as E;
    match e {
        E::NoSpace { .. } => Error::Message(format!(
            "{NO_ROOM}: {e} Free some space, or go on without a way back."
        )),
        E::Full => Error::Message(TWO_KEPT.into()),
        e => Error::Message(e.to_string()),
    }
}

/// What an update says when both places are taken. Settings knows these words
/// and offers to remove the older point.
pub const TWO_KEPT: &str = "Two restore points are kept. Remove the older one in Settings > Update.";

/// Only a NexusOS with all the parts.
fn root() -> Option<Root> {
    let root = Root::new(Path::new("/")).ok()?;
    (NEEDED.iter().all(|p| Path::new(p).exists()) && root.check_layout().is_ok()).then_some(root)
}

fn running() -> String {
    rustix::system::uname()
        .release()
        .to_string_lossy()
        .into_owned()
}

/// NexusOS itself gets another version.
pub fn new_version(plan: &Plan) -> bool {
    plan.install.iter().any(|c| {
        base_name(&c.name) == crate::update::PACKAGE && c.old.is_some() && c.old != c.new
    })
}

fn update_grub() {
    if Path::new("/usr/sbin/update-grub").exists() {
        // Best-effort: the old menu stays, and starts the system.
        let _ = command("/usr/sbin/update-grub").output();
    }
}

fn editenv(args: &[&str]) {
    if Path::new(ENV).exists() {
        // Best-effort: without it a bad start is not noticed, no more.
        let _ = command("/usr/bin/grub-editenv").arg(ENV).args(args).output();
    }
}

/// The start-up file that will be kept must be able to go back.
fn initramfs_ready(release: &str) -> Result<()> {
    let image = format!("/boot/initrd.img-{release}");
    let has_it = || {
        command("/usr/bin/lsinitramfs")
            .arg(&image)
            .output()
            .is_ok_and(|out| {
                let list = String::from_utf8_lossy(&out.stdout);
                IN_INITRAMFS
                    .iter()
                    .all(|want| list.lines().any(|l| l.ends_with(want)))
            })
    };
    if has_it() {
        return Ok(());
    }
    let _ = command("/usr/sbin/update-initramfs")
        .args(["-u", "-k", release])
        .output();
    has_it().then_some(()).ok_or_else(|| {
        Error::Message("The start-up file could not be prepared for a restore point.".into())
    })
}

/// apt and dpkg keep out while the system is copied.
fn hold_dpkg() -> Result<Vec<fs::File>> {
    ["/var/lib/dpkg/lock-frontend", "/var/lib/dpkg/lock"]
        .iter()
        .map(|path| {
            let file = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)?;
            rustix::fs::fcntl_lock(&file, rustix::fs::FlockOperation::LockExclusive)
                .map_err(std::io::Error::from)?;
            Ok(file)
        })
        .collect()
}

impl Work {
    fn measure(&self, root: &Root) {
        let used: Vec<(u32, u64)> = root
            .points()
            .iter()
            .map(|m| {
                let system = tree::used(&root.point(m.id)).unwrap_or(0);
                let boot = tree::used(&root.boot_point(m.id)).unwrap_or(0);
                (m.id, system + boot)
            })
            .collect();
        if let Ok(bytes) = serde_json::to_vec(&used) {
            // Best-effort: only the size on the page.
            let _ = write_atomic(&self.state.join(USED), &bytes);
        }
    }

    pub fn restore_overview(&self) -> Overview {
        let Some(root) = root() else {
            return Overview::default();
        };
        let used: Vec<(u32, u64)> = fs::read(self.state.join(USED))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let back: Vec<u32> = root.offered_back().iter().map(|m| m.id).collect();
        let short = nexus_restore::free(&root.store()) < SHORT;
        let info = |m: Manifest| Info {
            id: m.id,
            used: used.iter().find(|u| u.0 == m.id).map_or(0, |u| u.1),
            back: back.contains(&m.id),
            forward: m.holds == Holds::After && m.forward,
            suggest_removal: short || now().saturating_sub(m.when) > OLD,
            version: m.version,
            when: m.when,
        };
        Overview {
            supported: true,
            points: root.points().into_iter().map(info).collect(),
            failed: fs::read_to_string(root.store().join(flip::FAILED)).unwrap_or_default(),
        }
    }

    /// Whether `plan` is one a restore point is made before, and can it be:
    /// asked before anything is downloaded or changed.
    pub(crate) fn restore_wanted(&self, plan: &Plan) -> Result<bool> {
        if !new_version(plan) {
            return Ok(false);
        }
        let Some(root) = root() else {
            return Ok(false);
        };
        root.drop_unfinished().map_err(words)?;
        if root.points().len() >= nexus_restore::KEEP {
            return Err(words(nexus_restore::Error::Full));
        }
        let changed: u64 = plan.install.iter().map(|c| c.kb * 1024).sum();
        make::room(&root, &running(), changed.max(MORE)).map_err(words)?;
        Ok(true)
    }

    /// Make a point of the system as it is. The job lock is held.
    pub(crate) fn restore_make_locked(&self, progress: Progress) -> Result<u32> {
        let root = root().ok_or_else(|| {
            Error::Message("This computer cannot keep a restore point.".into())
        })?;
        let release = running();
        progress(0, "point");
        initramfs_ready(&release)?;
        // Reading a whole system must not make the computer slow. Best-effort.
        let _ = command("/usr/bin/ionice")
            .args(["-c", "2", "-n", "7", "-p"])
            .arg(rustix::thread::gettid().as_raw_nonzero().to_string())
            .output();
        let held = hold_dpkg()?;
        let made = make::make(&root, &release, now(), progress).map_err(words);
        drop(held);
        let made = made?;
        self.measure(&root);
        update_grub();
        Ok(made.id)
    }

    /// "Make a restore point" in Settings.
    pub fn restore_make(&self, progress: Progress) -> Result<()> {
        let _lock = self.lock()?;
        self.restore_make_locked(progress).map(drop)
    }

    /// The update stopped before it changed anything: the point made for it a
    /// moment ago is the running system once more, and would only take a place.
    pub(crate) fn restore_unused(&self, id: u32) {
        if let Some(root) = root() {
            // Best-effort: at worst it stays, and the person removes it.
            let _ = root.remove(id);
            self.measure(&root);
            update_grub();
        }
    }

    /// Both places are taken: a new NexusOS waits for the person.
    pub(crate) fn restore_full(&self) -> bool {
        root().is_some_and(|r| r.points().len() >= nexus_restore::KEEP)
    }

    /// The restart that was to follow did not happen: forget what was asked,
    /// or the next start, whenever it is, would still do it.
    pub fn restore_cancel(&self) -> Result<()> {
        let _lock = self.lock()?;
        if let Some(root) = root() {
            flip::cancel(&root);
        }
        Ok(())
    }

    pub fn restore_remove(&self, id: u32) -> Result<()> {
        let _lock = self.lock()?;
        let root = root().ok_or(Error::NothingToUndo)?;
        root.remove(id).map_err(words)?;
        // What it said about an earlier try is over with it.
        let _ = fs::remove_file(root.store().join(flip::FAILED));
        self.measure(&root);
        update_grub();
        Ok(())
    }

    /// Go back, or forward again, at the next start.
    pub fn restore_go(&self, id: u32, back: bool) -> Result<()> {
        let _lock = self.lock()?;
        let root = root().ok_or(Error::NothingToUndo)?;
        let _ = fs::remove_file(root.store().join(flip::FAILED));
        initramfs_ready(&running())?;
        flip::request(&root, id, back).map_err(words)
    }

    /// The new version is in: the next starts are watched (99_zz_nexus_restore).
    pub(crate) fn restore_updated(&self) {
        // Best-effort: the version somebody left is installed again, by choice.
        let _ = fs::remove_file(self.state.join(HELD));
        if let Some(root) = root() {
            editenv(&["set", "nexus_trial=0"]);
            self.measure(&root);
        }
    }

    /// The login screen came up.
    pub(crate) fn restore_good(&self) {
        editenv(&["unset", "nexus_trial"]);
        // Modules lent to the start after going back. Best-effort: only room.
        if let Ok(root) = Root::new(Path::new("/")) {
            let _ = flip::return_modules(&root, &running());
        }
    }

    /// The version somebody went back from.
    pub fn restore_left(&self) -> Option<String> {
        let version = fs::read_to_string(self.state.join(HELD)).ok()?;
        Some(version.trim().to_owned()).filter(|v| !v.is_empty())
    }

    /// The first start after going back or forward. True: start once more.
    pub fn after_going_back(&self) -> Result<bool> {
        let _lock = self.lock()?;
        let root = Root::new(Path::new("/")).map_err(words)?;
        let Some(done) = boot::settle(&root, &running(), &mut || Ok(())).map_err(words)? else {
            return Ok(false);
        };
        if done.back {
            write_atomic(&self.state.join(HELD), done.left.as_bytes())?;
        } else {
            let _ = fs::remove_file(self.state.join(HELD));
        }
        // Marks of an install in the system that was left.
        for mark in ["busy", "repaired", "tonight", "update-failed", "update-tried"] {
            let _ = fs::remove_file(self.state.join(mark));
        }
        // Its undo would not fit this system: put away with the point.
        let undo = self.state.join("undo");
        if !self.undo().list().is_empty() {
            let aside = root.point(done.id).join("undo");
            if aside.exists() {
                fs::remove_dir_all(&aside)?;
            }
            fs::rename(&undo, &aside)?;
        }
        self.tell_grub();
        editenv(&["unset", "nexus_trial"]);
        let went = Went {
            back: done.back,
            version: done.now,
            when: now(),
        };
        let bytes = serde_json::to_vec(&went).map_err(|e| Error::Io(e.to_string()))?;
        write_atomic(&self.state.join(WENT), &bytes)?;
        self.measure(&root);
        update_grub();
        boot::done(&root).map_err(words)?;
        Ok(done.restart)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_simulation;

    #[test]
    fn a_point_is_for_a_new_nexusos_only() {
        let plan = |text| parse_simulation(text);
        assert!(new_version(&plan("Inst nexusos [0.1.1] (0.1.2 NexusOS [amd64])\n")));
        assert!(new_version(&plan("Inst nexusos:amd64 [0.1.1] (0.2.0 local)\n")));
        // Not the first installation, not the same again, not other packages.
        assert!(!new_version(&plan("Inst nexusos (0.1.2 NexusOS [amd64])\n")));
        assert!(!new_version(&plan("Inst nexusos [0.1.2] (0.1.2 NexusOS [amd64])\n")));
        assert!(!new_version(&plan("Inst vlc [1] (2 Debian [amd64])\n")));
    }

    #[test]
    fn no_room_offers_to_go_on_without() {
        let e = words(nexus_restore::Error::NoSpace {
            need: 2_000_000_000,
            free: 100_000_000,
        });
        assert!(e.to_string().starts_with(NO_ROOM), "{e}");
        assert_eq!(words(nexus_restore::Error::Full).to_string(), TWO_KEPT);
    }
}
