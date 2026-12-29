//! Backups with restic, as the person: which folders, to which disk, when, and
//! bringing files back. The originals are only ever read. Nothing on the disk
//! is removed unless the person chose to keep older versions for a time only.
#![forbid(unsafe_code)]

pub mod config;
pub mod disks;
pub mod keyring;
pub mod place;
pub mod restic;
pub mod rules;

use config::{Config, Env, Keep, Kind, Plan, Problem, State, Target};
pub use place::Report;
use restic::Repo;
use rustix::fs::{FlockOperation, flock};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The folder on a disk that holds the backups of all computers.
pub const FOLDER: &str = "NexusOS Backup";
const TAG: &str = "nexusos";
/// How much of the data a check reads back.
const SAMPLE: &str = "--read-data-subset=200M";

/// Where passwords are kept.
pub trait Secrets {
    fn get(&self, repo: &str) -> Option<String>;
    fn set(&self, repo: &str, password: &str) -> Result<(), String>;
}

/// Write over a secret before its memory is let go.
pub fn wipe(secret: &mut String) {
    let mut bytes = std::mem::take(secret).into_bytes();
    bytes.fill(0);
    std::hint::black_box(&bytes);
}

/// A name or words from a disk or a backup, safe to show.
pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            // Controls, and the marks that turn the reading order around.
            c if c.is_control() => '\u{fffd}',
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}' => {
                '\u{fffd}'
            }
            c => c,
        })
        .collect()
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// --- one run at a time -------------------------------------------------------

/// What a run in progress says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub percent: u8,
    /// The restic at work.
    pub pid: u32,
}

fn lock_file(env: &Env) -> std::io::Result<fs::File> {
    fs::create_dir_all(&env.runtime)?;
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(env.runtime.join("nexus-backup.lock"))
}

/// One run at a time. From here on "Stop" means this run: what was asked of an
/// earlier one is cleared, and never what was asked since the lock was taken.
fn lock(env: &Env) -> Result<fs::File, Problem> {
    let file = lock_file(env).map_err(|e| Problem::with(Kind::Other, e.to_string()))?;
    for _ in 0..10 {
        let before = SystemTime::now();
        if flock(&file, FlockOperation::NonBlockingLockExclusive).is_ok() {
            forget_stop(env, before);
            return Ok(file);
        }
        // Somebody may only be looking.
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(Problem::new(Kind::Busy))
}

/// Clear a "Stop" that is older than `before`.
fn forget_stop(env: &Env, before: SystemTime) {
    // The time of a file runs a few milliseconds behind the clock.
    let older = |t: SystemTime| t + Duration::from_millis(50) < before;
    let path = stop_file(env);
    if fs::metadata(&path)
        .and_then(|m| m.modified())
        .is_ok_and(older)
    {
        let _ = fs::remove_file(path);
    }
}

fn status_file(env: &Env) -> PathBuf {
    env.runtime.join("nexus-backup.json")
}

/// The run in progress, if there is one.
pub fn running(env: &Env) -> Option<Status> {
    let file = lock_file(env).ok()?;
    if flock(&file, FlockOperation::NonBlockingLockShared).is_ok() {
        return None;
    }
    Some(config::load_json(&status_file(env)))
}

fn tell(env: &Env, percent: u8, pid: u32) {
    if let Ok(bytes) = serde_json::to_vec(&Status { percent, pid }) {
        let _ = config::write_private(&status_file(env), &bytes);
    }
}

fn stop_file(env: &Env) -> PathBuf {
    env.runtime.join("nexus-backup.stop")
}

/// Stop the run in progress, at whatever it is doing. What is already on the
/// disk stays.
pub fn stop(env: &Env) {
    if running(env).is_none() {
        return;
    }
    let _ = config::write_private(&stop_file(env), b"");
    // Read after the file is there: a restic that starts now sees it.
    if let Some(pid) = running(env)
        .and_then(|s| i32::try_from(s.pid).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
    }
}

// --- setting up --------------------------------------------------------------

/// What the person picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Where {
    Disk {
        uuid: String,
        name: String,
    },
    /// `same_disk`: they were told that it does not help when the disk breaks.
    Folder {
        path: PathBuf,
        same_disk: bool,
    },
}

/// The top folder of the choice and how to find it again.
fn resolve(env: &Env, choice: &Where) -> Result<(PathBuf, Target), Problem> {
    match choice {
        Where::Disk { uuid, name } => {
            let at = disks::mount(env, uuid).ok_or_else(|| Problem::new(Kind::Away))?;
            if disks::same_disk(env, &at, &env.home) {
                return Err(Problem::with(
                    Kind::SameDisk,
                    "That is the disk your files are on. It does not help when the disk breaks.",
                ));
            }
            let target = Target::Disk {
                uuid: uuid.clone(),
                path: String::new(),
                name: name.clone(),
            };
            Ok((at, target))
        }
        Where::Folder { path, same_disk } => {
            let path = fs::canonicalize(path)
                .ok()
                .filter(|p| p.is_dir())
                .ok_or_else(|| Problem::new(Kind::Away))?;
            if disks::network(env, &path) {
                return Err(Problem::new(Kind::Network));
            }
            let same = disks::same_disk(env, &path, &env.home);
            if same && !same_disk {
                return Err(Problem::new(Kind::SameDisk));
            }
            // On another disk: find it by that disk, wherever it is mounted.
            let mounts = disks::mounts(env);
            let disk = disks::mount_of(&mounts, &path)
                .filter(|m| !same && m.root == Path::new("/") && m.at != Path::new("/"))
                .and_then(|m| Some((m.at.clone(), disks::uuid_of(env, &m.source)?)));
            Ok(match disk {
                Some((at, uuid)) => {
                    let name = at.file_name().map(|n| clean(&n.to_string_lossy()));
                    let target = Target::Disk {
                        uuid,
                        path: String::new(),
                        name: name.unwrap_or_else(|| "Disk".into()),
                    };
                    (path, target)
                }
                None => (path.clone(), Target::Folder { path }),
            })
        }
    }
}

/// The target of the repository in `dir`, for a choice resolved to `target`.
fn at(env: &Env, target: Target, dir: &Path) -> Result<Target, Problem> {
    Ok(match target {
        Target::Disk { uuid, name, .. } => {
            let path = disks::mounted_at(env, &uuid)
                .and_then(|m| {
                    dir.strip_prefix(m)
                        .ok()
                        .and_then(Path::to_str)
                        .map(str::to_owned)
                })
                .ok_or_else(|| Problem::new(Kind::Away))?;
            Target::Disk { uuid, path, name }
        }
        Target::Folder { .. } => Target::Folder {
            path: dir.to_owned(),
        },
    })
}

fn empty_or_new(dir: &Path) -> bool {
    match fs::read_dir(dir) {
        Ok(mut entries) => entries.next().is_none(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

fn new_id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map(|s| s.chars().filter(char::is_ascii_hexdigit).take(12).collect())
        .unwrap_or_else(|_| format!("{:x}", now()))
}

fn fresh(env: &Env, target: Target, repo: String, password: bool) -> Config {
    Config {
        target,
        id: new_id(),
        repo,
        password,
        folders: config::user_folders(env)
            .into_iter()
            .filter(|f| f.2)
            .map(|f| f.1)
            .collect(),
        whole_home: false,
        plan: Plan::default(),
        keep: Keep::default(),
        since: now(),
    }
}

fn keep_config(
    env: &Env,
    secrets: &dyn Secrets,
    config: Config,
    password: Option<&str>,
) -> Result<Config, Problem> {
    if let Some(p) = password {
        secrets
            .set(&config.repo, p)
            .map_err(|e| Problem::with(Kind::NoPassword, e))?;
    }
    config::save(env, &config).map_err(|e| Problem::with(Kind::Other, e.to_string()))?;
    config::save_state(
        env,
        &State {
            repo: config.repo.clone(),
            seen: true,
            ..State::default()
        },
    );
    Ok(config)
}

fn good_password(password: Option<&str>) -> Result<Option<&str>, Problem> {
    match password.filter(|p| !p.is_empty()) {
        Some(p) if p.contains(['\n', '\r', '\0']) => Err(Problem::with(
            Kind::Password,
            "A password cannot have a line break in it.",
        )),
        p => Ok(p),
    }
}

/// Make a new, empty backup at the chosen place. A folder that holds anything
/// is left alone and another name is used.
pub fn setup(
    env: &Env,
    secrets: &dyn Secrets,
    choice: &Where,
    password: Option<&str>,
) -> Result<Config, Problem> {
    let password = good_password(password)?;
    let _lock = lock(env)?;
    let (root, target) = resolve(env, choice)?;
    let base = root.join(FOLDER);
    let dir = (1..100)
        .map(|n| match n {
            1 => base.join(&env.computer),
            n => base.join(format!("{} {n}", env.computer)),
        })
        .find(|d| empty_or_new(d))
        .ok_or_else(|| Problem::with(Kind::Other, "There are too many backups there already."))?;
    fs::create_dir_all(&dir).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => {
            Problem::new(Kind::NotAllowed)
        }
        std::io::ErrorKind::StorageFull => Problem::new(Kind::Full),
        _ => Problem::with(Kind::Other, e.to_string()),
    })?;
    let repo = Repo::new(env, dir.clone(), password.map(str::to_owned));
    repo.ask(["init", "--json"])?;
    let config = fresh(env, at(env, target, &dir)?, repo.id()?, password.is_some());
    keep_config(env, secrets, config, password)
}

fn is_repo(dir: &Path) -> bool {
    dir.join("config").is_file() && dir.join("keys").is_dir() && dir.join("data").is_dir()
}

/// The backups found in a disk or folder, of this computer and of others.
pub fn existing(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if is_repo(root) {
        out.push(root.to_owned());
    }
    for base in [root.join(FOLDER), root.to_owned()] {
        for entry in fs::read_dir(base).into_iter().flatten().flatten() {
            let dir = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) && is_repo(&dir) && !out.contains(&dir) {
                out.push(dir);
            }
        }
    }
    out.sort();
    out
}

/// Use a backup that is there, such as one of an old computer. Nothing is
/// written to it now: the plan is "by hand".
pub fn adopt(
    env: &Env,
    secrets: &dyn Secrets,
    choice: &Where,
    dir: &Path,
    password: Option<&str>,
) -> Result<Config, Problem> {
    let password = good_password(password)?;
    let _lock = lock(env)?;
    let (_, target) = resolve(env, choice)?;
    if !is_repo(dir) {
        return Err(Problem::new(Kind::Gone));
    }
    let id = Repo::new(env, dir.to_owned(), password.map(str::to_owned)).id()?;
    let mut config = fresh(env, at(env, target, dir)?, id, password.is_some());
    config.plan = Plan::Manual;
    keep_config(env, secrets, config, password)
}

/// Keep a password given again, after trying it.
pub fn give_password(env: &Env, secrets: &dyn Secrets, password: &str) -> Result<(), Problem> {
    let config = config::load(env).ok_or_else(|| Problem::new(Kind::Gone))?;
    let dir = disks::place(env, &config.target).ok_or_else(|| Problem::new(Kind::Away))?;
    if Repo::new(env, dir, Some(password.to_owned())).id()? != config.repo {
        return Err(Problem::new(Kind::Gone));
    }
    secrets
        .set(&config.repo, password)
        .map_err(|e| Problem::with(Kind::NoPassword, e))?;
    let mut state = config::state(env);
    state.problem = None;
    config::save_state(env, &state);
    Ok(())
}

/// The backup of the settings, checked to be the right one. Writes nothing.
fn open<'a>(
    env: &'a Env,
    secrets: &dyn Secrets,
    config: &Config,
    mount: bool,
    stop: Option<PathBuf>,
) -> Result<Repo<'a>, Problem> {
    let dir = match &config.target {
        Target::Disk { uuid, path, .. } if mount => {
            let at = disks::mount(env, uuid).ok_or_else(|| Problem::new(Kind::Away))?;
            at.join(disks::inside(path).ok_or_else(|| Problem::new(Kind::Gone))?)
        }
        target => disks::place(env, target).ok_or_else(|| Problem::new(Kind::Away))?,
    };
    // Looked at first: an empty mount folder must stay empty.
    if !dir.join("config").is_file() {
        return Err(Problem::new(Kind::Gone));
    }
    let password = match config.password {
        true => Some(
            secrets
                .get(&config.repo)
                .ok_or_else(|| Problem::new(Kind::NoPassword))?,
        ),
        false => None,
    };
    let mut repo = Repo::new(env, dir, password);
    repo.stop = stop;
    if repo.id()? != config.repo {
        return Err(Problem::new(Kind::Gone));
    }
    Ok(repo)
}

// --- making a backup ---------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Asked,
    Timer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    NotSetUp,
    NotDue,
    Made,
}

/// The chosen folders that are there, none inside another, and the names of
/// those that are not.
fn sources(env: &Env, config: &Config) -> (Vec<PathBuf>, Vec<String>) {
    let mut wanted = config.folders.clone();
    if config.whole_home {
        wanted.insert(0, env.home.clone());
    }
    let (mut found, mut missing) = (Vec::new(), Vec::new());
    for folder in wanted {
        match fs::canonicalize(&folder) {
            Ok(real) if real.is_dir() => found.push(real),
            _ => missing.push(clean(
                &folder
                    .file_name()
                    .unwrap_or(folder.as_os_str())
                    .to_string_lossy(),
            )),
        }
    }
    found.sort();
    found.dedup();
    let all = found.clone();
    found.retain(|f| !all.iter().any(|o| o != f && f.starts_with(o)));
    (found, missing)
}

/// A path as a pattern that means only itself.
fn literal(path: &Path) -> OsString {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let mut out = Vec::new();
    for &b in path.as_os_str().as_bytes() {
        if matches!(b, b'*' | b'?' | b'[' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    OsString::from_vec(out)
}

/// Caches, the trash, half restored files and the backup itself.
fn excludes(env: &Env, repo: &Path) -> Vec<OsString> {
    let mut out = Vec::new();
    for dir in [".cache", ".local/share/Trash"] {
        out.push(literal(&env.home.join(dir)));
    }
    out.push(literal(&env.cache));
    out.push(literal(repo));
    // The whole folder of backups, other computers' too.
    if let Some(base) = repo.parent().filter(|p| p.ends_with(FOLDER)) {
        out.push(literal(base));
    }
    out.extend([".Trash-*", ".nexus-restore-*", ".var/app/*/cache"].map(OsString::from));
    out
}

/// Locks that a pulled cable left. Only when all of them are of this computer.
fn unlock_own(repo: &Repo<'_>) {
    let Ok(list) = repo.ask(["list", "locks", "--no-lock"]) else {
        return;
    };
    let ids: Vec<&str> = list.lines().filter(|l| !l.is_empty()).collect();
    let ours = ids.iter().all(|id| {
        repo.ask(["cat", "lock", id, "--no-lock"])
            .ok()
            .and_then(|out| serde_json::from_str::<serde_json::Value>(&out).ok())
            .is_some_and(|v| v["hostname"].as_str() == Some(repo.env.hostname.as_str()))
    });
    // restic itself leaves the locks of a restic that still runs.
    if !ids.is_empty() && ours {
        let _ = repo.ask(["unlock"]);
    }
}

fn backup(
    env: &Env,
    config: &Config,
    repo: &Repo<'_>,
    state: &mut State,
    progress: &mut dyn FnMut(u8),
) -> Result<(), Problem> {
    let (sources, missing) = sources(env, config);
    if sources.is_empty() {
        return Err(Problem::new(Kind::NoFolders));
    }
    let tags = format!("{TAG},pc-{}", config.id);
    let mut args: Vec<OsString> = [
        "backup",
        "--json",
        "--one-file-system",
        "--exclude-caches",
        "--host",
        &env.computer,
        "--tag",
        &tags,
    ]
    .map(OsString::from)
    .to_vec();
    for pattern in excludes(env, &repo.dir) {
        args.push("--exclude".into());
        args.push(pattern);
    }
    args.push("--".into());
    args.extend(sources.into_iter().map(Into::into));
    let mut pid = 0;
    let started = std::cell::Cell::new(0);
    let mut last = 0;
    let ended = repo.run(
        &args,
        |p| {
            started.set(p);
            tell(env, 0, p);
        },
        |line| {
            pid = started.get();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                return;
            };
            if let Some(done) = v["percent_done"].as_f64() {
                let percent = (done * 100.0).clamp(0.0, 100.0) as u8;
                if percent != last {
                    last = percent;
                    tell(env, percent, pid);
                    progress(percent);
                }
            }
        },
    )?;
    // 3: made, but some files could not be read.
    if !ended.ok() && ended.code != Some(3) {
        return Err(if repo.dir.join("config").is_file() {
            ended.problem()
        } else {
            Problem::with(Kind::Away, "The disk was taken away during the backup.")
        });
    }
    state.skipped = if ended.code == Some(3) {
        ended.unread.max(1)
    } else {
        0
    };
    state.skipped_names = ended.unread_names;
    state.missing = missing;
    Ok(())
}

/// Remove older versions of this computer, when the person chose a time.
fn thin(env: &Env, config: &Config, repo: &Repo<'_>) -> Result<(), Problem> {
    let Some(keep) = rules::keep_args(config.keep) else {
        return Ok(());
    };
    let tags = format!("{TAG},pc-{}", config.id);
    let mut args = vec!["forget", "--prune", "--host", &env.computer, "--tag", &tags];
    args.extend(keep);
    let ended = repo.run(&args, |p| tell(env, 100, p), |_| {})?;
    if ended.ok() {
        Ok(())
    } else {
        Err(ended.problem())
    }
}

/// Look whether the backup is whole, reading some of the data back.
fn verify(env: &Env, repo: &Repo<'_>, state: &mut State) -> Result<(), Problem> {
    let ended = repo.run(["check", SAMPLE], |p| tell(env, 100, p), |_| {})?;
    if ended.ok() {
        state.damaged = false;
        state.since_check = 0;
        state.last_check = now();
        return Ok(());
    }
    let problem = ended.problem();
    // A check that could not run says nothing about the backup.
    if matches!(problem.kind, Kind::Other | Kind::Disk) && repo.dir.join("config").is_file() {
        state.damaged = true;
    }
    Err(problem)
}

fn state_of(env: &Env, config: &Config) -> State {
    let state = config::state(env);
    if state.repo == config.repo {
        state
    } else {
        State {
            repo: config.repo.clone(),
            ..State::default()
        }
    }
}

/// Make a backup: when asked, or when the timer finds one due.
pub fn run(
    env: &Env,
    secrets: &dyn Secrets,
    why: Why,
    progress: &mut dyn FnMut(u8),
) -> Result<Ran, Problem> {
    let Some(config) = config::load(env) else {
        return Ok(Ran::NotSetUp);
    };
    let _lock = match lock(env) {
        Ok(lock) => lock,
        Err(_) if why == Why::Timer => return Ok(Ran::NotDue),
        Err(e) => return Err(e),
    };
    tell(env, 0, 0);
    let mut state = state_of(env, &config);
    let there = match &config.target {
        Target::Disk { uuid, .. } => disks::device(env, uuid).is_some(),
        Target::Folder { path } => path.join("config").is_file(),
    };
    let appeared = there && !state.seen;
    state.seen = there;
    if why == Why::Timer && !rules::due(config.plan, state.last_ok, now(), there, appeared) {
        config::save_state(env, &state);
        return Ok(Ran::NotDue);
    }
    let started = now();
    state.last_try = started;
    let done = open(env, secrets, &config, true, Some(stop_file(env))).and_then(|repo| {
        unlock_own(&repo);
        backup(env, &config, &repo, &mut state, progress)?;
        state.last_ok = started;
        state.since_check += 1;
        thin(env, &config, &repo)?;
        if rules::check_due(&state, now()) {
            verify(env, &repo, &mut state)?;
        }
        Ok(())
    });
    state.problem = done.as_ref().err().cloned();
    config::save_state(env, &state);
    let _ = fs::remove_file(status_file(env));
    // Answered; the lock is still held.
    let _ = fs::remove_file(stop_file(env));
    done.map(|()| Ran::Made)
}

/// Check the backup now.
pub fn check(env: &Env, secrets: &dyn Secrets) -> Result<(), Problem> {
    let config = config::load(env).ok_or_else(|| Problem::new(Kind::Gone))?;
    let _lock = lock(env)?;
    let mut state = state_of(env, &config);
    let done = open(env, secrets, &config, true, Some(stop_file(env))).and_then(|repo| {
        unlock_own(&repo);
        verify(env, &repo, &mut state)
    });
    config::save_state(env, &state);
    let _ = fs::remove_file(status_file(env));
    // Answered; the lock is still held.
    let _ = fs::remove_file(stop_file(env));
    done
}

// --- bringing back -----------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub id: String,
    pub time: u64,
    pub host: String,
    pub user: String,
    pub paths: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub dir: bool,
    pub size: u64,
}

fn seconds(time: &str) -> u64 {
    chrono::DateTime::parse_from_rfc3339(time)
        .ok()
        .and_then(|t| u64::try_from(t.timestamp()).ok())
        .unwrap_or(0)
}

/// An absolute path without `..`, as everything from a backup must be.
pub fn plain(path: &Path) -> bool {
    let mut parts = path.components();
    parts.next() == Some(Component::RootDir)
        && parts.clone().next().is_some()
        && parts.all(|c| matches!(c, Component::Normal(_)))
}

/// A backup opened for looking and bringing back. Takes no lock, so it works
/// on a full or write-protected disk.
pub struct Backup<'a> {
    repo: Repo<'a>,
}

impl<'a> Backup<'a> {
    pub fn open(env: &'a Env, secrets: &dyn Secrets) -> Result<Self, Problem> {
        let config = config::load(env).ok_or_else(|| Problem::new(Kind::Gone))?;
        Ok(Self {
            repo: open(env, secrets, &config, true, None)?,
        })
    }

    /// Newest first.
    pub fn snapshots(&self) -> Result<Vec<Snapshot>, Problem> {
        let out = self.repo.ask(["snapshots", "--json", "--no-lock"])?;
        let list: Vec<serde_json::Value> =
            serde_json::from_str(&out).map_err(|_| Problem::new(Kind::Other))?;
        let mut all: Vec<Snapshot> = list
            .iter()
            .filter_map(|v| {
                let id = v["id"].as_str()?;
                id.chars().all(|c| c.is_ascii_hexdigit()).then(|| Snapshot {
                    id: id.to_owned(),
                    time: seconds(v["time"].as_str().unwrap_or_default()),
                    host: clean(v["hostname"].as_str().unwrap_or_default()),
                    user: v["username"].as_str().unwrap_or_default().to_owned(),
                    paths: v["paths"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.as_str().map(PathBuf::from))
                        .filter(|p| plain(p))
                        .collect(),
                })
            })
            .collect();
        all.sort_by_key(|s| std::cmp::Reverse(s.time));
        Ok(all)
    }

    /// What one folder of a version holds, folders first; without a folder,
    /// the folders the version was made of.
    pub fn browse(&self, snapshot: &Snapshot, dir: Option<&Path>) -> Result<Vec<Entry>, Problem> {
        let Some(dir) = dir else {
            return Ok(snapshot
                .paths
                .iter()
                .map(|p| Entry {
                    path: p.clone(),
                    dir: true,
                    size: 0,
                })
                .collect());
        };
        if !plain(dir) {
            return Err(Problem::new(Kind::Other));
        }
        let mut entries = Vec::new();
        let args: [&std::ffi::OsStr; 6] = [
            "ls".as_ref(),
            "--json".as_ref(),
            "--no-lock".as_ref(),
            snapshot.id.as_ref(),
            "--".as_ref(),
            dir.as_os_str(),
        ];
        let ended = self.repo.run(
            args,
            |_| {},
            |line| {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                    return;
                };
                let Some(path) = v["path"].as_str().map(PathBuf::from) else {
                    return;
                };
                if v["struct_type"] == "node" && plain(&path) && path.parent() == Some(dir) {
                    entries.push(Entry {
                        path,
                        dir: v["type"] == "dir",
                        size: v["size"].as_u64().unwrap_or(0),
                    });
                }
            },
        )?;
        if !ended.ok() {
            return Err(ended.problem());
        }
        entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.path.cmp(&b.path)));
        Ok(entries)
    }

    /// Where a path of the backup belongs on this computer: the old home
    /// folder is the home folder of now.
    pub fn home_of(&self, snapshot: &Snapshot, path: &Path) -> PathBuf {
        let old = Path::new("/home").join(&snapshot.user);
        match path.strip_prefix(&old) {
            Ok(rest) if !snapshot.user.is_empty() && old != self.repo.env.home => {
                self.repo.env.home.join(rest)
            }
            _ => path.to_owned(),
        }
    }

    /// Bring files and folders back: to where they were, or into `to`.
    /// Nothing that exists is written over or removed.
    pub fn restore(
        &self,
        snapshot: &Snapshot,
        items: &[PathBuf],
        to: Option<&Path>,
        progress: &mut dyn FnMut(u8),
    ) -> Result<Report, Problem> {
        if items.iter().any(|p| !plain(p)) {
            return Err(Problem::new(Kind::Other));
        }
        if let Some(to) = to
            && !to.is_dir()
        {
            return Err(Problem::with(Kind::Away, "The chosen folder is not there."));
        }
        let stamp = chrono::TimeZone::timestamp_opt(&chrono::Local, snapshot.time as i64, 0)
            .single()
            .map(|t| t.format("%Y-%m-%d %H.%M").to_string())
            .unwrap_or_default();
        // A folder that is there already is filled from inside it: its own
        // parent, such as /home, may not be ours to write in.
        let mut wanted = Vec::new();
        for item in items {
            let dest = to.is_none().then(|| self.home_of(snapshot, item));
            match dest {
                Some(d) if d.is_dir() && !d.is_symlink() => {
                    let inside = self.browse(snapshot, Some(item))?;
                    wanted.extend(inside.into_iter().map(|e| e.path));
                }
                _ => wanted.push(item.clone()),
            }
        }
        let mut groups: std::collections::BTreeMap<PathBuf, Vec<PathBuf>> = Default::default();
        for item in wanted {
            if let Some(parent) = item.parent() {
                groups
                    .entry(parent.to_owned())
                    .or_default()
                    .push(item.clone());
            }
        }
        let mut report = Report::default();
        let total: usize = groups.values().map(|g| g.len().div_ceil(200)).sum();
        let mut done = 0;
        for (parent, items) in &groups {
            let dest = match to {
                Some(to) => to.to_owned(),
                None => self.home_of(snapshot, parent),
            };
            for some in items.chunks(200) {
                self.restore_into(
                    snapshot,
                    parent,
                    some,
                    &dest,
                    &stamp,
                    &mut report,
                    &mut |p| {
                        progress(((done * 100 + usize::from(p)) / total.max(1)) as u8);
                    },
                )?;
                done += 1;
            }
        }
        Ok(report)
    }

    #[allow(clippy::too_many_arguments)]
    fn restore_into(
        &self,
        snapshot: &Snapshot,
        parent: &Path,
        items: &[PathBuf],
        dest: &Path,
        stamp: &str,
        report: &mut Report,
        progress: &mut dyn FnMut(u8),
    ) -> Result<(), Problem> {
        let cannot = |e: std::io::Error| {
            let kind = match e.kind() {
                std::io::ErrorKind::StorageFull => Kind::Full,
                _ => Kind::NotAllowed,
            };
            Problem::with(
                kind,
                format!(
                    "Cannot write to {}: {e}. Choose a folder instead.",
                    clean(&dest.to_string_lossy())
                ),
            )
        };
        fs::create_dir_all(dest).map_err(cannot)?;
        let staging = dest.join(format!(".nexus-restore-{}", new_id()));
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&staging)
                .map_err(cannot)?;
        }
        let mut from = OsString::from(format!("{}:", snapshot.id));
        from.push(parent);
        let mut args: Vec<OsString> = ["restore", "--json", "--no-lock", "--sparse", "--verify"]
            .map(OsString::from)
            .to_vec();
        args.push("--target".into());
        args.push(staging.clone().into());
        for item in items {
            if let Some(name) = item.file_name() {
                let mut pattern = OsString::from("/");
                pattern.push(literal(Path::new(name)));
                args.push("--include".into());
                args.push(pattern);
            }
        }
        args.push("--".into());
        args.push(from);
        let ended = self.repo.run(
            &args,
            |_| {},
            |line| {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(line)
                    && let Some(done) = v["percent_done"].as_f64()
                {
                    progress((done * 100.0).clamp(0.0, 100.0) as u8);
                }
            },
        );
        let ended = match ended {
            Ok(e) if e.ok() => e,
            other => {
                // Only what restic wrote a moment ago; half files are of no use.
                place::clear_staging(&staging);
                return Err(match other {
                    Ok(e) if e.problem().kind == Kind::Full => Problem::with(
                        Kind::Full,
                        "There is not enough room there to bring the files back.",
                    ),
                    Ok(e) => e.problem(),
                    Err(p) => p,
                });
            }
        };
        drop(ended);
        for item in items {
            let Some(name) = item.file_name() else {
                continue;
            };
            place::place(&staging.join(name), &dest.join(name), stamp, report);
        }
        place::clear_staging(&staging);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_pressed_as_the_run_begins_is_not_lost() {
        let dir = std::env::temp_dir().join(format!("nxbk-stop-{}", std::process::id()));
        let mut env = Env::from_process();
        env.runtime = dir.clone();
        // One left by an earlier run is cleared.
        fs::create_dir_all(&dir).unwrap();
        fs::write(stop_file(&env), "").unwrap();
        std::thread::sleep(Duration::from_millis(80));
        let held = lock(&env).unwrap();
        assert!(!stop_file(&env).exists());
        // One pressed from the moment the run can be seen on stays.
        assert!(running(&env).is_some());
        stop(&env);
        forget_stop(&env, SystemTime::now());
        assert!(stop_file(&env).exists());
        drop(held);
        // With nothing running there is nothing to stop.
        fs::remove_file(stop_file(&env)).unwrap();
        stop(&env);
        assert!(!stop_file(&env).exists());
        fs::remove_dir_all(dir).unwrap();
    }

    /// Both are in one folder and differ only in their ending.
    #[test]
    fn a_stop_and_the_progress_can_be_written_at_once() {
        let dir = std::env::temp_dir().join(format!("nxbk-both-{}", std::process::id()));
        let mut env = Env::from_process();
        env.runtime = dir.clone();
        let theirs = env.clone();
        let telling = std::thread::spawn(move || {
            for i in 0..300 {
                tell(&theirs, (i % 100) as u8, i);
            }
        });
        for _ in 0..300 {
            config::write_private(&stop_file(&env), b"").unwrap();
            fs::remove_file(stop_file(&env)).unwrap();
        }
        telling.join().unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
