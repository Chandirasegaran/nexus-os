//! The work itself. Everything that changes the system here needs root; the
//! window uses the reading half (`plan`) as a normal user. Programs are run
//! by full path with an environment of our own, never through a shell; package
//! names are checked before they become arguments.

use crate::{
    DebInfo, Error, Plan, Result, Status,
    apt::{Package, apt, field, free, installed, needs_restart, read, said},
    base_name, package_name, parse_simulation, protect, sanitize, undo, write_atomic,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Seek},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::{SystemTime, UNIX_EPOCH},
};

pub const STATE: &str = "/var/lib/nexus/apps";
const RESTART: &str = "/run/nexus-apps-restart";
/// Where GRUB looks before it shows the undo entry.
const GRUB_FLAG: &str = "/boot/nexus-undo-available";
const KERNEL_APT: &str = "/etc/apt/apt.conf.d/55nexus-good-kernel";
/// The most a `.deb` may weigh.
const MOST_DEB: u64 = 4 << 30;
/// Room that must stay free besides what is written.
const SPARE: u64 = 200 << 20;
/// What the refusal starts with when only the undo does not fit.
pub const NO_ROOM: &str = "No room to keep an undo";

/// A change somebody asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Job {
    Install(Vec<String>),
    /// The token `inspect` gave.
    InstallDeb(String),
    Remove { names: Vec<String>, purge: bool },
    /// Everything when empty.
    Update(Vec<String>),
    CleanUp,
}

/// Percent (0 to 100) and what is being done.
pub type Progress<'a> = &'a mut dyn FnMut(u32, &str);

pub struct Work {
    pub state: PathBuf,
}

impl Default for Work {
    fn default() -> Self {
        Self { state: STATE.into() }
    }
}

impl Work {
    pub fn undo(&self) -> undo::Store {
        undo::Store(self.state.join("undo"))
    }

    fn incoming(&self) -> PathBuf {
        self.state.join("incoming")
    }

    fn deb(&self, token: &str) -> Result<PathBuf> {
        let fine = !token.is_empty()
            && token.len() <= 64
            && token.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
        let path = self.incoming().join(format!("{token}.deb"));
        (fine && path.is_file())
            .then_some(path)
            .ok_or(Error::ReopenFile)
    }

    fn protected(&self, installed: &HashMap<String, Package>) -> protect::Protected {
        let listed = fs::read_to_string(protect::LIST).unwrap_or_default();
        let good = fs::read_to_string(self.state.join("good-kernel")).unwrap_or_default();
        let mut extra: Vec<String> = installed
            .iter()
            .filter(|p| p.1.essential)
            .map(|p| p.0.clone())
            .collect();
        if !good.trim().is_empty() {
            extra.push(format!("linux-image-{}", good.trim()));
        }
        protect::Protected::new(&listed, extra)
    }

    /// apt-get's words for a job, after the options.
    fn words(&self, job: &Job) -> Result<Vec<String>> {
        match job {
            Job::Install(names) => {
                check_names(names)?;
                // A name apt does not know would be read as a pattern.
                for n in names {
                    if read("/usr/bin/apt-cache", &["show", "--no-all-versions", "--", n]).is_err() {
                        return Err(Error::NoSuchPackage(n.clone()));
                    }
                }
                named_args(&["install"], names)
            }
            Job::InstallDeb(token) => Ok(vec![
                "install".into(),
                "--allow-downgrades".into(),
                "--".into(),
                self.deb(token)?.to_string_lossy().into_owned(),
            ]),
            Job::Remove { names, purge } => {
                named_args(&[if *purge { "purge" } else { "remove" }], names)
            }
            Job::Update(names) if names.is_empty() => {
                Ok(vec!["upgrade".into(), "--with-new-pkgs".into()])
            }
            Job::Update(names) => {
                check_names(names)?;
                let have = installed()?;
                if let Some(n) = names.iter().find(|n| !have.contains_key(*n)) {
                    return Err(Error::NotInstalled(n.clone()));
                }
                named_args(&["install", "--only-upgrade"], names)
            }
            Job::CleanUp => Ok(vec!["autoremove".into()]),
        }
    }

    /// What a job would do, and whether it may.
    pub fn plan(&self, job: &Job) -> Result<Plan> {
        let words = self.words(job)?;
        // Without the lock: a simulation changes nothing.
        let mut args = vec!["-s", "-q", "-o", "Debug::NoLocking=1"];
        args.extend(words.iter().map(String::as_str));
        let mut plan = parse_simulation(&read("/usr/bin/apt-get", &args)?);
        let have = installed()?;
        self.fill_sizes(job, &mut plan, &have)?;
        let asked: &[String] = match job {
            Job::Remove { names, .. } => names,
            _ => &[],
        };
        plan.refused = self.protected(&have).refusal(&plan, asked);
        plan.undo_room = !keeps_undo(job, &plan) || self.room_for_undo(&plan, &have);
        Ok(plan)
    }

    fn fill_sizes(
        &self,
        job: &Job,
        plan: &mut Plan,
        have: &HashMap<String, Package>,
    ) -> Result<()> {
        for c in &mut plan.remove {
            c.kb = have.get(base_name(&c.name)).map_or(0, |p| p.kb);
        }
        let file = match job {
            Job::InstallDeb(token) => Some(self.deb(token)?),
            _ => None,
        };
        for c in &mut plan.install {
            let new = c.new.as_deref().unwrap_or_default();
            c.kb = package_kb(&c.name, new, file.as_deref());
        }
        Ok(())
    }

    fn room_for_undo(&self, plan: &Plan, have: &HashMap<String, Package>) -> bool {
        let kb: u64 = plan
            .install
            .iter()
            .chain(&plan.remove)
            .filter(|c| c.old.is_some())
            .filter_map(|c| Some(have.get(base_name(&c.name))?.kb))
            .sum();
        free(&self.state) > kb.saturating_mul(1024).saturating_add(SPARE)
    }

    fn mark_busy(&self, busy: bool) -> io::Result<()> {
        let path = self.state.join("busy");
        if busy {
            let f = fs::File::create(&path)?;
            f.sync_all()?;
            fs::File::open(&self.state)?.sync_all()
        } else {
            remove_if_exists(&path)
        }
    }

    pub fn prepare(&self) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(&self.state)?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(self.incoming())
    }

    /// Do a job. `without_undo`: the person was told there is no room.
    pub fn run(&self, job: &Job, without_undo: bool, progress: Progress) -> Result<()> {
        self.prepare()?;
        let plan = self.plan(job)?;
        if let Some(why) = &plan.refused {
            return Err(Error::Protected(why.clone()));
        }
        let keep = keeps_undo(job, &plan) && !without_undo;
        if keep && !plan.undo_room {
            return Err(Error::NoRoomForUndo);
        }
        if keep {
            progress(0, "Keeping the old versions for an undo");
            self.keep(&plan)
                .map_err(|e| Error::UndoSaveFailed(e.to_string()))?;
        }
        let auto = auto_marked(job);
        self.mark_busy(true)?;
        let done = apt(&self.words(job)?, None, progress);
        restore_auto_marks(&auto);
        self.finish_run(job, &plan, &done);
        done
    }

    fn finish_run(&self, job: &Job, plan: &Plan, done: &Result<()>) {
        match done {
            Ok(()) => {
                // Best-effort flag cleanup; startup repair re-checks dpkg --audit anyway.
                let _ = self.mark_busy(false);
                if plan.install.iter().any(|c| needs_restart(&c.name)) {
                    // Best-effort restart hint file.
                    let _ = write_atomic(Path::new(RESTART), b"");
                }
                if let Job::InstallDeb(token) = job
                    && let Ok(path) = self.deb(token)
                {
                    // Best-effort cleanup of the staged .deb copy.
                    let _ = fs::remove_file(path);
                }
            }
            // A failed package must not leave the others unfinished.
            Err(_) => {
                let _ = self.repair(&mut |_, _| {});
            }
        }
    }

    /// Save what `plan` will change: the installed packages, packed again.
    fn keep(&self, plan: &Plan) -> Result<()> {
        let store = self.undo();
        store.prune()?;
        let (id, dir) = store.begin()?;
        let result = self.repack_into(plan, &dir, |m| store.finish(id, m));
        if result.is_err() {
            // Best-effort cleanup of an incomplete undo directory.
            let _ = store.remove(id);
        }
        self.tell_grub();
        result
    }

    fn repack_into(
        &self,
        plan: &Plan,
        dir: &Path,
        finish: impl FnOnce(&undo::Manifest) -> io::Result<()>,
    ) -> Result<()> {
        let debs = dir.join("debs");
        fs::DirBuilder::new().mode(0o700).create(&debs)?;
        let mut manifest = undo::Manifest {
            when: now(),
            ..undo::Manifest::default()
        };
        for c in plan.install.iter().chain(&plan.remove) {
            match (&c.old, &c.new) {
                (None, Some(_)) => manifest.added.push(c.name.clone()),
                (Some(old), new) => {
                    repack_package(&c.name, &debs)?;
                    match new {
                        Some(new) => {
                            manifest
                                .changed
                                .push((c.name.clone(), old.clone(), new.clone()));
                        }
                        None => manifest.removed.push((c.name.clone(), old.clone())),
                    }
                }
                (None, None) => {}
            }
        }
        finish(&manifest)?;
        Ok(())
    }

    /// The boot menu shows "Undo the last update" while this file is there.
    fn tell_grub(&self) {
        let flag = Path::new(GRUB_FLAG);
        if self.undo().list().is_empty() {
            // Best-effort flag removal when /boot may be absent in tests.
            let _ = remove_if_exists(flag);
        } else {
            // Best-effort flag creation when /boot is mounted read-write.
            let _ = write_atomic(flag, b"");
        }
    }

    /// Take the newest change back, without a network.
    pub fn take_back(&self, progress: Progress) -> Result<()> {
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
        let mut args: Vec<String> = ["install", "--allow-downgrades", "--no-download", "--"]
            .map(str::to_owned)
            .to_vec();
        args.append(&mut files);
        args.extend(
            manifest
                .added
                .iter()
                .filter(|n| package_name(base_name(n)))
                .map(|n| format!("{n}-")),
        );
        self.prepare()?;
        self.mark_busy(true)?;
        // An update that stopped half way must be finished first before apt installs undo debs.
        let _ = crate::apt::command("/usr/bin/dpkg")
            .args(["--configure", "-a"])
            .output();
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
        store.remove(id)?;
        self.tell_grub();
        Ok(())
    }

    /// Whether an install did not finish.
    pub fn unfinished(&self) -> bool {
        self.state.join("busy").exists() || self.unfinished_packages()
    }

    /// Finish what a power cut or a failed package left.
    pub fn repair(&self, progress: Progress) -> Result<String> {
        if !self.unfinished() {
            return Ok(String::new());
        }
        progress(0, "Finishing an install that was interrupted");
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

    fn unfinished_packages(&self) -> bool {
        read("/usr/bin/dpkg", &["--audit"]).is_ok_and(|s| !s.trim().is_empty())
    }

    /// Fetch the package lists.
    pub fn refresh(&self, progress: Progress) -> Result<()> {
        apt(&["update".into()], None, progress)
    }

    /// Copy a `.deb` to root's folder and look at the copy, which is what will
    /// be installed. `file` came from the caller; its path is never used.
    pub fn inspect(&self, mut file: fs::File, uid: u32) -> Result<DebInfo> {
        self.prepare()?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > MOST_DEB {
            return Err(Error::NotPackageFile);
        }
        if meta.len() == 0 {
            return Err(Error::BrokenPackage);
        }
        if free(&self.state) < meta.len().saturating_add(SPARE) {
            return Err(Error::NoSpace);
        }
        let mine = format!("{uid:x}-");
        clear_incoming(&self.incoming(), &mine)?;
        let token = format!("{mine}{}", random()?);
        let path = self.incoming().join(format!("{token}.deb"));
        let result = copy_and_look(self, &mut file, meta.len(), &token, &path);
        if result.is_err() {
            // Best-effort cleanup of failed staged .deb copy.
            let _ = fs::remove_file(&path);
        }
        result
    }

    fn look(&self, token: &str, path: &Path) -> Result<DebInfo> {
        let file = path.to_str().ok_or(Error::BrokenPackage)?;
        let control = read("/usr/bin/dpkg-deb", &["-f", file]).map_err(|_| Error::BrokenPackage)?;
        // The whole of it is read, so that a cut-off download is found now.
        let whole = crate::apt::command("/usr/bin/dpkg-deb")
            .args(["--fsys-tarfile", file])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !whole.success() {
            return Err(Error::BrokenPackage);
        }
        let get = |k, max| sanitize(field(&control, k).unwrap_or_default(), max);
        let package = get("Package", 128);
        if !package_name(&package) {
            return Err(Error::BrokenPackage);
        }
        let version = get("Version", 128);
        let known_source = read("/usr/bin/apt-cache", &["madison", "--", &package])
            .is_ok_and(|s| {
                s.lines()
                    .any(|l| l.split('|').nth(1).is_some_and(|v| v.trim() == version))
            });
        let mut info = DebInfo {
            token: token.to_owned(),
            installed: installed()?.get(&package).map(|p| sanitize(&p.version, 128)),
            kb: get("Installed-Size", 32).parse().unwrap_or(0),
            summary: get("Description", 240),
            maintainer: get("Maintainer", 160),
            package,
            version,
            known_source,
            plan: Plan::default(),
        };
        match self.plan(&Job::InstallDeb(token.to_owned())) {
            Ok(plan) => info.plan = plan,
            Err(why) => info.plan.refused = Some(why.to_string()),
        }
        Ok(info)
    }

    pub fn status(&self) -> Status {
        Status {
            busy: false,
            repaired: fs::read_to_string(self.state.join("repaired")).unwrap_or_default(),
            restart_needed: Path::new(RESTART).exists()
                || Path::new("/run/reboot-required").exists(),
            undo: self.undo().info(),
        }
    }

    pub fn repair_seen(&self) {
        // Best-effort removal of seen repair banner file.
        let _ = remove_if_exists(&self.state.join("repaired"));
    }

    /// The running kernel booted well: it is never removed.
    pub fn boot_good(&self) -> Result<()> {
        self.prepare()?;
        let release = rustix::system::uname().release().to_string_lossy().into_owned();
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

fn check_names(names: &[String]) -> Result<()> {
    if names.is_empty() || names.len() > 500 || !names.iter().all(|n| package_name(n)) {
        return Err(Error::InvalidPackageName);
    }
    Ok(())
}

fn named_args(verb: &[&str], names: &[String]) -> Result<Vec<String>> {
    check_names(names)?;
    let mut words: Vec<String> = verb.iter().map(|s| (*s).to_owned()).collect();
    words.push("--".into());
    words.extend_from_slice(names);
    Ok(words)
}

fn package_kb(name: &str, new: &str, deb: Option<&Path>) -> u64 {
    let shown = read(
        "/usr/bin/apt-cache",
        &["show", "--no-all-versions", "--", &format!("{name}={new}")],
    )
    .ok()
    .and_then(|s| field(&s, "Installed-Size")?.parse().ok());
    shown
        .or_else(|| {
            let f = deb?.to_str()?;
            let out = read("/usr/bin/dpkg-deb", &["-f", f, "Package", "Installed-Size"]).ok()?;
            (field(&out, "Package")? == name)
                .then(|| field(&out, "Installed-Size")?.parse().ok())?
        })
        .unwrap_or(0)
}

fn auto_marked(job: &Job) -> String {
    match job {
        Job::Update(names) if !names.is_empty() => {
            let mut args = vec!["showauto", "--"];
            args.extend(names.iter().map(String::as_str));
            read("/usr/bin/apt-mark", &args).unwrap_or_default()
        }
        _ => String::new(),
    }
}

fn restore_auto_marks(auto: &str) {
    if !auto.trim().is_empty() {
        let mut args = vec!["auto", "--"];
        args.extend(auto.split_whitespace().filter(|n| package_name(n)));
        // Best-effort preservation of apt-mark auto flags.
        let _ = read("/usr/bin/apt-mark", &args);
    }
}

fn repack_package(name: &str, debs: &Path) -> Result<()> {
    if !package_name(base_name(name)) {
        return Err(Error::InvalidPackageName);
    }
    let out = crate::apt::command("/usr/bin/dpkg-repack")
        .arg(name)
        .current_dir(debs)
        .output()
        .map_err(|e| Error::Command {
            program: "dpkg-repack".into(),
            detail: format!("dpkg-repack: {e}"),
        })?;
    if out.status.success() {
        Ok(())
    } else {
        Err(Error::Command {
            program: "dpkg-repack".into(),
            detail: said(&String::from_utf8_lossy(&out.stderr)),
        })
    }
}

fn clear_incoming(dir: &Path, prefix: &str) -> io::Result<()> {
    for e in fs::read_dir(dir)?.flatten() {
        if e.file_name().to_string_lossy().starts_with(prefix) {
            // Best-effort removal of previous staged file for this user.
            let _ = fs::remove_file(e.path());
        }
    }
    Ok(())
}

fn copy_and_look(
    work: &Work,
    file: &mut fs::File,
    limit: u64,
    token: &str,
    path: &Path,
) -> Result<DebInfo> {
    // Rewind if seekable in case the caller read a header first.
    let _ = file.seek(io::SeekFrom::Start(0));
    let mut copy = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    let copied = io::copy(&mut file.take(limit.saturating_add(1)), &mut copy)?;
    if copied == 0 || copied > limit {
        return Err(Error::BrokenPackage);
    }
    copy.sync_all()?;
    // apt's own user reads local files; the folder keeps others out.
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))?;
    work.look(token, path)
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// An undo is kept for what replaces installed versions.
fn keeps_undo(job: &Job, plan: &Plan) -> bool {
    matches!(job, Job::Update(_) | Job::InstallDeb(_)) && plan.install.iter().any(|c| c.old.is_some())
}

fn random() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_become_fixed_words() {
        let w = Work { state: "/nonexistent".into() };
        assert_eq!(
            w.words(&Job::Remove { names: vec!["vlc".into()], purge: false }).unwrap(),
            ["remove", "--", "vlc"]
        );
        for bad in ["-o", "/tmp/a.deb", "a*", "x; reboot"] {
            assert!(w.words(&Job::Remove { names: vec![bad.into()], purge: true }).is_err(), "{bad}");
            assert!(w.words(&Job::Install(vec![bad.into()])).is_err(), "{bad}");
        }
        assert!(w.words(&Job::InstallDeb("../../etc/x".into())).is_err());
        assert!(w.words(&Job::InstallDeb("0-abc".into())).is_err());
    }

    #[test]
    fn inspect_rejects_empty_and_non_file() {
        let dir = std::env::temp_dir().join(format!("nexus-work-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let w = Work { state: dir.clone() };
        let empty = dir.join("empty.deb");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&empty, b"").unwrap();
        assert_eq!(
            w.inspect(fs::File::open(&empty).unwrap(), 1000).unwrap_err(),
            Error::BrokenPackage
        );
        let folder = fs::File::open(&dir).unwrap();
        assert_eq!(w.inspect(folder, 1000).unwrap_err(), Error::NotPackageFile);
        let _ = fs::remove_dir_all(&dir);
    }
}
