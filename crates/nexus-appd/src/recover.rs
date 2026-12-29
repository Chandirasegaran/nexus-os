//! Going back: undoing the last update, finishing what a power cut left, and
//! remembering the kernel that booted well.

use crate::{
    Error, Result,
    apt::{apt, installed, needs_restart, read, said},
    base_name, package_name, parse_simulation,
    work::{Progress, RESTART, Work},
    write_atomic,
};
use std::{fs, path::Path};

const KERNEL_APT: &str = "/etc/apt/apt.conf.d/55nexus-good-kernel";

impl Work {
    /// Take the newest change back, without a network.
    pub fn take_back(&self, progress: Progress) -> Result<()> {
        let _lock = self.lock()?;
        let store = self.undo();
        let Some((id, manifest)) = store.list().into_iter().next() else {
            return Err(Error::NothingToUndo);
        };
        let debs = store.folder(id).join("debs");
        let mut files: Vec<String> = fs::read_dir(&debs)?
            .flatten()
            .map(|e| e.path().to_string_lossy().into_owned())
            .filter(|p| p.ends_with(".deb"))
            .collect();
        if files.len() < manifest.changed.len() + manifest.removed.len() {
            return Err(Error::IncompleteUndo);
        }
        files.sort();
        let mut args = self.offline()?;
        // Not --no-download: apt then loses the local files' own paths. With no
        // lists there is nothing it could download.
        args.extend(["install", "--allow-downgrades", "--"].map(str::to_owned));
        args.append(&mut files);
        let added = removable(&manifest.added);
        args.extend(added.iter().map(|n| format!("{n}-")));
        self.mark_busy(true)?;
        // An update that stopped half way must be finished first before apt installs undo debs.
        let _ = crate::apt::command("/usr/bin/dpkg")
            .args(["--configure", "-a"])
            .output();
        self.undo_takes_only(&args, &added)?;
        apt(&args, None, progress)?;
        // Best-effort busy flag removal after successful undo.
        let _ = self.mark_busy(false);
        if manifest
            .changed
            .iter()
            .map(|c| c.0.as_str())
            .chain(manifest.removed.iter().map(|r| r.0.as_str()))
            .any(needs_restart)
        {
            // Best-effort restart hint after undoing system packages.
            let _ = write_atomic(Path::new(RESTART), b"");
        }
        // Best-effort: without it the same version may install again tonight.
        let _ = self.remember_undone(&manifest.changed);
        store.remove(id)?;
        self.tell_grub();
        Ok(())
    }

    /// apt's options for knowing nothing but what is installed. With the
    /// package lists in view it takes a kept version that a repository also
    /// names for that one, and wants to fetch it.
    fn offline(&self) -> Result<Vec<String>> {
        let empty = self.state.join("no-lists");
        fs::create_dir_all(empty.join("partial"))?;
        let lists = format!("Dir::State::Lists={}", empty.display());
        Ok([
            "-o",
            &lists,
            "-o",
            "Dir::Cache::pkgcache=",
            "-o",
            "Dir::Cache::srcpkgcache=",
        ]
        .map(str::to_owned)
        .to_vec())
    }

    /// An undo removes what the update added, never a part of the system that
    /// something installed since has come to need.
    fn undo_takes_only(&self, args: &[String], added: &[&str]) -> Result<()> {
        let mut words = vec!["-s", "-q", "-o", "Debug::NoLocking=1"];
        words.extend(args.iter().map(String::as_str));
        let mut plan = parse_simulation(&read("/usr/bin/apt-get", &words)?);
        plan.remove
            .retain(|c| !added.iter().any(|a| base_name(a) == base_name(&c.name)));
        match self.protected(&installed()?).refusal(&plan, &[]) {
            Some(why) => Err(Error::Protected(why)),
            None => Ok(()),
        }
    }

    /// Whether an install did not finish.
    pub fn unfinished(&self) -> bool {
        self.state.join("busy").exists() || self.unfinished_packages()
    }

    /// Finish what a power cut or a failed package left.
    pub fn repair(&self, progress: Progress) -> Result<String> {
        let _lock = self.lock()?;
        self.repair_locked(progress)
    }

    pub(crate) fn repair_locked(&self, progress: Progress) -> Result<String> {
        if !self.unfinished() {
            return Ok(String::new());
        }
        progress(0, "finish");
        self.unpack_again();
        let out = crate::apt::command("/usr/bin/dpkg")
            .args(["--configure", "-a", "--force-confdef", "--force-confold"])
            .output()?;
        let first = (!out.status.success()).then(|| said(&String::from_utf8_lossy(&out.stderr)));
        // "-f install" may want to remove: not parts of the system.
        let sim = read("/usr/bin/apt-get", &["-s", "-q", "-f", "install"])?;
        let fix = self
            .protected(&installed()?)
            .refusal(&parse_simulation(&sim), &[]);
        let done = match fix {
            Some(why) => Err(Error::Protected(why)),
            None => apt(&["-f".into(), "install".into()], None, progress),
        };
        let words = match (&done, self.unfinished_packages()) {
            (Ok(()), false) => "An install that was interrupted has been finished.".to_owned(),
            (result, _) => format!(
                "An install could not be finished: {}",
                result
                    .as_ref()
                    .err()
                    .map(ToString::to_string)
                    .or(first)
                    .unwrap_or_default()
            ),
        };
        if !self.unfinished_packages() {
            // Best-effort clear of busy marker once dpkg reports no broken packages.
            let _ = self.mark_busy(false);
        }
        // Best-effort persistence of repair notice for the window.
        let _ = write_atomic(&self.state.join("repaired"), words.as_bytes());
        Ok(words)
    }

    /// A power cut while NexusOS was being unpacked leaves it half there, and
    /// only its own file can mend that. Only copies that root made are used:
    /// apt's cache and ours.
    fn unpack_again(&self) {
        let half = read(
            "/usr/bin/dpkg-query",
            &["-W", "-f=${db:Status-Status} ${db:Status-Eflag}", crate::update::PACKAGE],
        )
        .is_ok_and(|s| s.starts_with("half-installed") || s.ends_with("reinstreq"));
        if !half {
            return;
        }
        let mut files: Vec<_> = [
            Path::new("/var/cache/apt/archives").to_path_buf(),
            self.incoming(),
        ]
        .iter()
        .filter_map(|d| fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "deb")
                && p.to_str().is_some_and(|f| {
                    read("/usr/bin/dpkg-deb", &["-f", f, "Package"])
                        .is_ok_and(|n| n.trim() == crate::update::PACKAGE)
                })
        })
        .collect();
        files.sort_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
        if let Some(newest) = files.pop() {
            // What fails here shows in the configure step that follows.
            let _ = crate::apt::command("/usr/bin/dpkg")
                .args(["--unpack", "--force-confdef", "--force-confold", "--"])
                .arg(newest)
                .output();
        }
    }

    fn unfinished_packages(&self) -> bool {
        read("/usr/bin/dpkg", &["--audit"]).is_ok_and(|s| !s.trim().is_empty())
    }

    /// The running kernel booted well: it is never removed.
    pub fn boot_good(&self) -> Result<()> {
        self.prepare()?;
        self.restore_good();
        let release = running_kernel();
        if !release
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-~_".contains(&b))
        {
            return Err(Error::OddKernelName);
        }
        let file = self.state.join("good-kernel");
        let new = fs::read_to_string(&file).map_or(true, |old| old != release);
        write_atomic(&file, release.as_bytes())?;
        // The undo entry in the boot menu starts this one.
        if new && Path::new("/usr/sbin/update-grub").exists() {
            // Best-effort grub menu refresh; boot continues either way.
            let _ = crate::apt::command("/usr/sbin/update-grub").output();
        }
        let escaped = release.replace('.', "\\.").replace('+', "\\+");
        write_atomic(
            Path::new(KERNEL_APT),
            format!(
                "// Written by nexus-appd: the last kernel that booted well.\nAPT::NeverAutoRemove:: \"^linux-(image|headers)-{escaped}$\";\n"
            )
            .as_bytes(),
        )?;
        Ok(())
    }
}

fn running_kernel() -> String {
    rustix::system::uname()
        .release()
        .to_string_lossy()
        .into_owned()
}

/// What an update added and an undo takes away again. The running kernel
/// stays: dpkg will not remove it, and one kernel more harms nothing.
fn removable(added: &[String]) -> Vec<&str> {
    let running = format!("linux-image-{}", running_kernel());
    added
        .iter()
        .map(String::as_str)
        .filter(|n| package_name(base_name(n)) && base_name(n) != running)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_undo_leaves_the_running_kernel() {
        let added = [
            format!("linux-image-{}", running_kernel()),
            "linux-image-9.9-amd64".to_owned(),
            "newdep:i386".to_owned(),
            "-oevil".to_owned(),
        ];
        assert_eq!(removable(&added), ["linux-image-9.9-amd64", "newdep:i386"]);
    }
}
