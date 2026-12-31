//! Jobs: what may be asked for, what it would do, and doing it. Everything
//! that changes the system here needs root; the window uses the reading half
//! (`plan`) as a normal user. Programs are run
//! by full path with an environment of our own, never through a shell; package
//! names are checked before they become arguments.

use crate::{
    Error, Plan, Result, Status, Stop,
    apt::{Package, apt, apt_until, field, free, installed, needs_restart, read, said},
    base_name, package_name, parse_simulation, protect, undo, write_atomic,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const STATE: &str = "/var/lib/nexus/apps";
pub(crate) const RESTART: &str = "/run/nexus-apps-restart";
/// Where GRUB looks before it shows the undo entry.
const GRUB_FLAG: &str = "/boot/nexus-undo-available";
/// Where apt keeps what it downloaded.
const ARCHIVES: &str = "/var/cache/apt/archives";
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
    Remove {
        names: Vec<String>,
        purge: bool,
    },
    /// Everything when empty.
    Update(Vec<String>),
    CleanUp,
    /// What installs by itself: installed packages, each to one version. Only
    /// the hourly job makes it; nothing that comes over the bus can.
    #[serde(skip)]
    Fixes(Vec<(String, String)>),
}

/// Percent (0 to 100) and what is being done.
pub type Progress<'a> = &'a mut dyn FnMut(u32, &str);

pub struct Work {
    pub state: PathBuf,
}

impl Default for Work {
    fn default() -> Self {
        Self {
            state: STATE.into(),
        }
    }
}

impl Work {
    pub fn undo(&self) -> undo::Store {
        undo::Store(self.state.join("undo"))
    }

    pub(crate) fn incoming(&self) -> PathBuf {
        self.state.join("incoming")
    }

    pub(crate) fn deb(&self, token: &str) -> Result<PathBuf> {
        let fine = !token.is_empty()
            && token.len() <= 64
            && token.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
        let path = self.incoming().join(format!("{token}.deb"));
        (fine && path.is_file())
            .then_some(path)
            .ok_or(Error::ReopenFile)
    }

    pub(crate) fn protected(&self, installed: &HashMap<String, Package>) -> protect::Protected {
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
                in_package_list(names)?;
                named_args(&["install"], names)
            }
            Job::InstallDeb(token) => Ok(vec![
                "install".into(),
                "--allow-downgrades".into(),
                "--".into(),
                self.deb(token)?.to_string_lossy().into_owned(),
            ]),
            Job::Remove { names, purge } => {
                all_installed(names)?;
                named_args(&[if *purge { "purge" } else { "remove" }], names)
            }
            Job::Update(names) if names.is_empty() => {
                Ok(vec!["upgrade".into(), "--with-new-pkgs".into()])
            }
            Job::Update(names) => {
                all_installed(names)?;
                named_args(&["install", "--only-upgrade"], names)
            }
            Job::CleanUp => Ok(vec!["autoremove".into()]),
            Job::Fixes(all) => {
                all_installed(&all.iter().map(|p| base_name(&p.0).to_owned()).collect::<Vec<_>>())?;
                pinned_args(all)
            }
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

    pub(crate) fn mark_busy(&self, busy: bool) -> io::Result<()> {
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
        // The kept packages carry the computer's own settings files, with the
        // passwords that only root may read in some of them.
        let undo = self.undo().0;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&undo)?;
        // One made by an earlier NexusOS was open to everyone.
        fs::set_permissions(&undo, fs::Permissions::from_mode(0o700))?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(self.incoming())
    }

    /// Only one program changes packages at a time: the service, the boot
    /// units and root's command line all wait here.
    pub(crate) fn lock(&self) -> Result<JobLock> {
        self.prepare()?;
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(self.state.join("lock"))?;
        rustix::fs::flock(&file, rustix::fs::FlockOperation::LockExclusive)
            .map_err(io::Error::from)?;
        Ok(JobLock {
            _file: file,
            _inhibit: inhibit(),
        })
    }

    /// Do a job. `without_undo`: the person was told there is no room.
    pub fn run(&self, job: &Job, without_undo: bool, progress: Progress) -> Result<()> {
        self.run_until(job, without_undo, &Stop::default(), progress)
    }

    /// `run`, which `stop` can cancel while it waits or downloads.
    pub fn run_until(
        &self,
        job: &Job,
        without_undo: bool,
        stop: &Stop,
        progress: Progress,
    ) -> Result<()> {
        let _lock = self.lock()?;
        wait_for_apt(stop, progress)?;
        let plan = self.plan(job)?;
        if let Some(why) = &plan.refused {
            return Err(Error::Protected(why.clone()));
        }
        let keep = keeps_undo(job, &plan) && !without_undo;
        if keep && !plan.undo_room {
            return Err(Error::NoRoomForUndo);
        }
        let mut words = self.words(job)?;
        match job {
            Job::Update(_) => room_to_download(&["upgrade".into(), "--with-new-pkgs".into()])?,
            Job::Fixes(_) => {
                // Nothing that installs by itself takes a package away.
                if let Some(gone) = plan.remove.first() {
                    return Err(Error::Protected(format!(
                        "This would remove {}.",
                        gone.name
                    )));
                }
                room_to_download(&words)?;
            }
            _ => {}
        }
        // What showed no removal must not turn into one.
        if plan.remove.is_empty() && !matches!(job, Job::Remove { .. } | Job::CleanUp) {
            words.insert(0, "--no-remove".into());
        }
        let removes = matches!(job, Job::Remove { .. } | Job::CleanUp);
        if !removes {
            fetch(&words, stop, progress)?;
        }
        // From here on it is not cancelled.
        stop.close()?;
        if keep {
            progress(0, "keep");
            self.keep(&plan)
                .map_err(|e| Error::UndoSaveFailed(e.to_string()))?;
        }
        let auto = auto_marked(job);
        self.allow_mending(job)?;
        self.mark_busy(true)?;
        let done = apt(&words, None, &mut |percent, stage| {
            // All is here by now; apt still calls reading a file from the disk
            // a download.
            if stage != "download" {
                progress(percent, if removes { "remove" } else { stage });
            }
        });
        restore_auto_marks(&auto);
        self.finish_run(job, &plan, &done);
        done
    }

    fn finish_run(&self, job: &Job, plan: &Plan, done: &Result<()>) {
        match done {
            Ok(()) => {
                // Best-effort flag cleanup; startup repair re-checks dpkg --audit anyway.
                let _ = self.mark_busy(false);
                // Nobody is there to empty apt's cache after these, and it
                // would fill the disk month by month.
                if let Job::Fixes(_) = job {
                    drop_downloaded(Path::new(ARCHIVES), plan);
                }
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
                let _ = self.repair_locked(&mut |_, _| {});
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
    pub(crate) fn tell_grub(&self) {
        let flag = Path::new(GRUB_FLAG);
        if self.undo().list().is_empty() {
            // Best-effort flag removal when /boot may be absent in tests.
            let _ = remove_if_exists(flag);
        } else {
            // Best-effort flag creation when /boot is mounted read-write.
            let _ = write_atomic(flag, b"");
        }
    }

    /// Fetch the package lists.
    pub fn refresh(&self, progress: Progress) -> Result<()> {
        let _lock = self.lock()?;
        wait_for_apt(&Stop::default(), progress)?;
        apt(&["update".into()], None, progress)
    }

    /// Fetch what an update would install, so that installing is quick. It
    /// changes nothing.
    pub fn download(&self, progress: Progress) -> Result<()> {
        let _lock = self.lock()?;
        room_to_download(&["upgrade".into(), "--with-new-pkgs".into()])?;
        apt(
            &[
                "-d".into(),
                "upgrade".into(),
                "--with-new-pkgs".into(),
            ],
            None,
            progress,
        )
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
}

/// Held while a job runs. Both let go when it is dropped.
pub(crate) struct JobLock {
    _file: fs::File,
    _inhibit: Option<zbus::zvariant::OwnedFd>,
}

/// Asks logind not to switch off or sleep while packages change. Best effort:
/// without logind, as in the boot menu's undo, the job goes on.
fn inhibit() -> Option<zbus::zvariant::OwnedFd> {
    let bus = zbus::blocking::Connection::system().ok()?;
    let reply = bus
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &(
                "shutdown:sleep",
                "NexusOS",
                "Installing or updating apps",
                "block",
            ),
        )
        .ok()?;
    reply.body().deserialize().ok()
}

/// Where apt and dpkg keep others out.
const APT_LOCKS: [&str; 4] = [
    "/var/lib/dpkg/lock-frontend",
    "/var/lib/dpkg/lock",
    "/var/lib/apt/lists/lock",
    "/var/cache/apt/archives/lock",
];

/// Whether another program has apt or dpkg. It is only looked at: apt takes the
/// locks itself.
pub(crate) fn apt_taken() -> bool {
    let taken = |path: &str| {
        fs::OpenOptions::new().write(true).open(path).is_ok_and(|f| {
            // Let go again when the file is closed, at the end of this line.
            rustix::fs::fcntl_lock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive)
                .is_err()
        })
    };
    APT_LOCKS.iter().any(|p| taken(p))
}

/// Wait while another program has apt.
fn wait_for_apt(stop: &Stop, progress: Progress) -> Result<()> {
    for _ in 0..3600 {
        if !apt_taken() {
            return Ok(());
        }
        if stop.asked() {
            return Err(Error::Stopped);
        }
        progress(0, "wait");
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    Err(Error::Message(
        "Another program is still installing. Try again later.".into(),
    ))
}

/// Download first, which changes nothing and so may be stopped. The stage says
/// how many bytes there are to fetch.
fn fetch(words: &[String], stop: &Stop, progress: Progress) -> Result<()> {
    let mut args = vec!["--print-uris", "-y", "-qq", "-o", "Debug::NoLocking=1"];
    args.extend(words.iter().map(String::as_str));
    let need = bytes_to_fetch(&read("/usr/bin/apt-get", &args)?);
    if need == 0 {
        return Ok(());
    }
    let stage = format!("download {need}");
    progress(0, &stage);
    let mut args = vec!["-d".to_owned()];
    args.extend_from_slice(words);
    apt_until(&args, None, Some(stop), &mut |percent, what| {
        if what == "download" {
            progress(percent, &stage);
        }
    })
}

/// What `--print-uris` lists to get, without what is on this disk already: the
/// `.deb` being installed, or a repository in a folder.
fn bytes_to_fetch(uris: &str) -> u64 {
    let remote: String = uris
        .lines()
        .filter(|l| !l.starts_with("'file:"))
        .map(|l| format!("{l}\n"))
        .collect();
    crate::update::offer::sizes(&remote)
        .iter()
        .map(|s| s.1)
        .sum()
}

/// Room for what has to be downloaded and unpacked, or nothing starts.
fn room_to_download(words: &[String]) -> Result<()> {
    let mut args = vec!["--print-uris", "-y", "-qq", "-o", "Debug::NoLocking=1"];
    args.extend(words.iter().map(String::as_str));
    let uris = read("/usr/bin/apt-get", &args)?;
    let need: u64 = crate::update::offer::sizes(&uris)
        .iter()
        .map(|s| s.1)
        .sum();
    // Unpacked it is some three times as large, beside the old files for a while.
    let cache = free(Path::new("/var/cache/apt/archives"));
    let root = free(Path::new("/usr"));
    if need > 0 && (cache < need + (20 << 20) || root < need.saturating_mul(3) + SPARE) {
        return Err(Error::NoSpace);
    }
    Ok(())
}

fn check_names(names: &[String]) -> Result<()> {
    if names.is_empty() || names.len() > 500 || !names.iter().all(|n| package_name(n)) {
        return Err(Error::InvalidPackageName);
    }
    Ok(())
}

/// Each name is a real package, spelled exactly: apt reads a name it does not
/// know as a pattern (`a.` would match half the archive).
fn in_package_list(names: &[String]) -> Result<()> {
    check_names(names)?;
    let mut args = vec!["show", "--no-all-versions", "--"];
    args.extend(names.iter().map(String::as_str));
    let none = || Error::NoSuchPackage(names[0].clone());
    let shown = read("/usr/bin/apt-cache", &args).map_err(|_| none())?;
    let known: HashSet<&str> = shown
        .lines()
        .filter_map(|l| l.strip_prefix("Package: "))
        .collect();
    match names.iter().find(|n| !known.contains(n.as_str())) {
        Some(n) => Err(Error::NoSuchPackage(n.clone())),
        None => Ok(()),
    }
}

fn all_installed(names: &[String]) -> Result<()> {
    check_names(names)?;
    let have = installed()?;
    match names.iter().find(|n| !have.contains_key(*n)) {
        Some(n) => Err(Error::NotInstalled(n.clone())),
        None => Ok(()),
    }
}

fn named_args(verb: &[&str], names: &[String]) -> Result<Vec<String>> {
    check_names(names)?;
    let mut words: Vec<String> = verb.iter().map(|s| (*s).to_owned()).collect();
    words.push("--".into());
    words.extend_from_slice(names);
    Ok(words)
}

/// `name=version` for each. Both come from apt, and are checked all the same.
fn pinned_args(all: &[(String, String)]) -> Result<Vec<String>> {
    let version = |v: &str| {
        v.starts_with(|c: char| c.is_ascii_digit())
            && v.len() <= 128
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-~:".contains(&b))
    };
    if all.is_empty() || all.len() > 500 {
        return Err(Error::InvalidPackageName);
    }
    let mut words = vec!["install".into(), "--only-upgrade".into(), "--".into()];
    for (name, v) in all {
        if !crate::update::origin::plain(name) || !version(v) {
            return Err(Error::InvalidPackageName);
        }
        words.push(format!("{name}={v}"));
    }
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

/// Remove the files apt downloaded for `plan`: `name_version_arch.deb`, with
/// the colon of an epoch written `%3a`.
fn drop_downloaded(cache: &Path, plan: &Plan) {
    let wanted: Vec<String> = plan
        .install
        .iter()
        .filter_map(|c| {
            let version = c.new.as_deref()?.replace(':', "%3a");
            Some(format!("{}_{version}_", base_name(&c.name)))
        })
        .collect();
    for file in fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = file.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".deb") && wanted.iter().any(|w| name.starts_with(w.as_str())) {
            // Best-effort: what stays is only room taken.
            let _ = fs::remove_file(file.path());
        }
    }
}

fn auto_marked(job: &Job) -> String {
    match job {
        Job::Update(names) if !names.is_empty() => show_auto(names.iter()),
        Job::Fixes(all) => show_auto(all.iter().map(|p| &p.0)),
        _ => String::new(),
    }
}

/// Which of `names` apt installed for another's sake: installing a package by
/// name marks it as wanted, and this is put back.
fn show_auto<'a>(names: impl Iterator<Item = &'a String>) -> String {
    let mut args = vec!["showauto", "--"];
    args.extend(names.map(String::as_str));
    read("/usr/bin/apt-mark", &args).unwrap_or_default()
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

pub(crate) fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// An undo is kept for what replaces installed versions.
fn keeps_undo(job: &Job, plan: &Plan) -> bool {
    matches!(job, Job::Update(_) | Job::InstallDeb(_) | Job::Fixes(_))
        && plan.install.iter().any(|c| c.old.is_some())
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
    fn what_is_on_the_disk_already_is_no_download() {
        let uris = "'file:/tmp/a.deb' a_1_all.deb 644 \n\
                    'http://deb.debian.org/pool/b.deb' b_1_all.deb 1000 SHA256:x\n";
        assert_eq!(bytes_to_fetch(uris), 1000);
    }

    #[test]
    fn only_the_hourly_job_can_make_one_of_fixes() {
        assert!(serde_json::from_str::<Job>(r#"{"Fixes":[["vlc","1"]]}"#).is_err());
        assert!(serde_json::to_string(&Job::Fixes(Vec::new())).is_err());
    }

    #[test]
    fn fixes_are_names_with_versions() {
        let one = |n: &str, v: &str| pinned_args(&[(n.to_owned(), v.to_owned())]);
        assert_eq!(
            one("openssl", "3.5.1-1+deb13u1").unwrap(),
            ["install", "--only-upgrade", "--", "openssl=3.5.1-1+deb13u1"]
        );
        assert!(one("libc6:i386", "2:1.0~rc1").is_ok());
        for (name, version) in [("-o", "1"), ("a*", "1"), ("vlc", ""), ("vlc", "1 x"), ("vlc", "1/sid"), ("vlc-", "1")] {
            assert!(one(name, version).is_err(), "{name}={version}");
        }
        assert!(pinned_args(&[]).is_err());
    }

    #[test]
    fn an_undo_is_kept_for_fixes_too() {
        let plan = Plan {
            install: vec![crate::Change {
                old: Some("1".into()),
                ..crate::Change::default()
            }],
            ..Plan::default()
        };
        assert!(keeps_undo(&Job::Fixes(vec![("a".into(), "2".into())]), &plan));
    }

    #[test]
    fn only_what_was_installed_leaves_the_cache() {
        let dir = std::env::temp_dir().join(format!("nexus-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (gone, stays) = ("vim_2%3a9.1-2_amd64.deb", "vim_2%3a9.1-1_amd64.deb");
        for f in [gone, stays, "other_1_all.deb"] {
            fs::write(dir.join(f), "x").unwrap();
        }
        let plan = Plan {
            install: vec![crate::Change {
                name: "vim".into(),
                new: Some("2:9.1-2".into()),
                ..crate::Change::default()
            }],
            ..Plan::default()
        };
        drop_downloaded(&dir, &plan);
        assert!(!dir.join(gone).exists());
        assert!(dir.join(stays).exists() && dir.join("other_1_all.deb").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kept_packages_are_for_root_alone() {
        let state = std::env::temp_dir().join(format!("nexus-undo-mode-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        // As an older NexusOS left it: open to everyone, a package inside.
        fs::create_dir_all(state.join("undo/1/debs")).unwrap();
        fs::set_permissions(state.join("undo"), fs::Permissions::from_mode(0o755)).unwrap();
        let w = Work {
            state: state.clone(),
        };
        let mode = || {
            fs::metadata(state.join("undo"))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777
        };
        w.prepare().unwrap();
        assert_eq!(mode(), 0o700);
        // And on a new computer, before anything is kept.
        fs::remove_dir_all(state.join("undo")).unwrap();
        w.prepare().unwrap();
        assert_eq!(mode(), 0o700);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn jobs_become_fixed_words() {
        let w = Work {
            state: "/nonexistent".into(),
        };
        assert_eq!(
            named_args(&["remove"], &["vlc".into()]).unwrap(),
            ["remove", "--", "vlc"]
        );
        for bad in ["-o", "/tmp/a.deb", "a*", "x; reboot"] {
            assert!(
                w.words(&Job::Remove {
                    names: vec![bad.into()],
                    purge: true
                })
                .is_err(),
                "{bad}"
            );
            assert!(w.words(&Job::Install(vec![bad.into()])).is_err(), "{bad}");
        }
        assert!(w.words(&Job::InstallDeb("../../etc/x".into())).is_err());
        assert!(w.words(&Job::InstallDeb("0-abc".into())).is_err());
    }
}
