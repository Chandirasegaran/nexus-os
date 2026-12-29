//! What the person chose (`~/.config/nexus/backup.toml`), what happened so far
//! (`~/.local/state/nexus/backup.json`), and where all of that lies. No password
//! is in either: it is in the keyring or nowhere.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// The places the engine works with, so that a test can give its own.
#[derive(Debug, Clone)]
pub struct Env {
    pub home: PathBuf,
    pub config: PathBuf,
    pub state: PathBuf,
    pub cache: PathBuf,
    pub runtime: PathBuf,
    /// The `restic` program.
    pub restic: PathBuf,
    /// `/dev/disk/by-uuid`.
    pub by_uuid: PathBuf,
    pub mountinfo: PathBuf,
    /// The computer's name, under which its backups are kept.
    pub computer: String,
    /// The name exactly as the system has it, as restic's locks record it.
    pub hostname: String,
}

impl Env {
    pub fn from_process() -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()));
        let base = |var: &str, rest: &str| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(rest))
        };
        let host = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        Self {
            config: base("XDG_CONFIG_HOME", ".config").join("nexus"),
            state: base("XDG_STATE_HOME", ".local/state").join("nexus"),
            cache: base("XDG_CACHE_HOME", ".cache").join("nexus-backup"),
            runtime: base("XDG_RUNTIME_DIR", ".cache"),
            restic: "restic".into(),
            by_uuid: std::env::var_os("NEXUS_BY_UUID")
                .map_or_else(|| "/dev/disk/by-uuid".into(), PathBuf::from),
            mountinfo: "/proc/self/mountinfo".into(),
            computer: folder_name(host.trim()),
            hostname: host.trim().to_owned(),
            home,
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config.join("backup.toml")
    }

    pub fn state_file(&self) -> PathBuf {
        self.state.join("backup.json")
    }
}

/// A computer's name that can be a folder's name.
pub fn folder_name(host: &str) -> String {
    let clean: String = host
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | ','
                )
        })
        .take(60)
        .collect();
    let clean = clean.trim_matches(|c| c == '.' || c == ' ').to_owned();
    if clean.is_empty() {
        "This computer".into()
    } else {
        clean
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Target {
    /// A disk known by its file system, wherever it is mounted.
    Disk {
        uuid: String,
        /// The folder of the backup on it.
        path: String,
        name: String,
    },
    Folder {
        path: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Plan {
    #[default]
    Daily,
    Weekly,
    /// Whenever the disk is there.
    Connect,
    Manual,
}

/// How long older versions stay. `All` removes nothing, and is what a new
/// backup has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Keep {
    #[default]
    All,
    Month,
    HalfYear,
    Year,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub target: Target,
    /// This installation: only snapshots with it are ever removed.
    pub id: String,
    /// The repository's own id: another one in its place is not written to.
    pub repo: String,
    pub password: bool,
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    #[serde(default)]
    pub whole_home: bool,
    #[serde(default)]
    pub plan: Plan,
    #[serde(default)]
    pub keep: Keep,
    /// When it was set up.
    #[serde(default)]
    pub since: u64,
}

/// What went wrong, so that the page and the notices can act on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// The disk or folder is not there.
    Away,
    /// It is there, the backup on it is not.
    Gone,
    Full,
    Password,
    NoPassword,
    Busy,
    Disk,
    NotAllowed,
    NoFolders,
    NoProgram,
    Stopped,
    /// A folder on the disk the files are on, not yet agreed to.
    SameDisk,
    /// A folder on another computer.
    Network,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub kind: Kind,
    pub words: String,
}

impl Problem {
    pub fn new(kind: Kind) -> Self {
        let words = match kind {
            Kind::Away => "The backup disk or folder is not there.",
            Kind::Gone => "The backup is no longer in its place. Nothing was written.",
            Kind::Full => {
                "The backup disk is full. Nothing was removed: the older backups are kept."
            }
            Kind::Password => "The password is not right.",
            Kind::NoPassword => "The backup's password is not in the keyring.",
            Kind::Busy => "A backup is already running, or another computer is using this one.",
            Kind::Disk => "The backup disk could not be read or written. It may be failing.",
            Kind::NotAllowed => "You are not allowed to write to that place.",
            Kind::NoFolders => "None of the chosen folders is there.",
            Kind::NoProgram => "The program restic is not installed.",
            Kind::Stopped => "The backup was stopped.",
            Kind::SameDisk => "This does not help when the disk breaks.",
            Kind::Network => "Folders on other computers cannot be used yet.",
            Kind::Other => "The backup did not work.",
        };
        Self {
            kind,
            words: words.into(),
        }
    }

    pub fn with(kind: Kind, words: impl Into<String>) -> Self {
        Self {
            kind,
            words: words.into(),
        }
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The repository this is about.
    pub repo: String,
    pub last_ok: u64,
    pub last_try: u64,
    pub problem: Option<Problem>,
    /// Files of the last backup that could not be read, and some of them.
    pub skipped: u64,
    pub skipped_names: Vec<String>,
    /// Chosen folders that were not there.
    pub missing: Vec<String>,
    pub since_check: u32,
    pub last_check: u64,
    pub damaged: bool,
    /// Whether the disk was there when last looked.
    pub seen: bool,
    pub noticed_at: u64,
    pub noticed: String,
}

pub fn load(env: &Env) -> Option<Config> {
    toml::from_str(&fs::read_to_string(env.config_file()).ok()?).ok()
}

pub fn save(env: &Env, config: &Config) -> io::Result<()> {
    let text = toml::to_string(config).map_err(io::Error::other)?;
    write_private(&env.config_file(), text.as_bytes())
}

/// Stop using the backup. What is on the disk stays.
pub fn forget(env: &Env) -> io::Result<()> {
    for file in [env.config_file(), env.state_file()] {
        match fs::remove_file(file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

pub fn load_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn state(env: &Env) -> State {
    load_json(&env.state_file())
}

pub fn save_state(env: &Env, state: &State) {
    let saved = serde_json::to_vec(state)
        .map_err(io::Error::other)
        .and_then(|b| write_private(&env.state_file(), &b));
    if let Err(e) = saved {
        eprintln!("nexus-backup: {e}");
    }
}

/// All or nothing, and readable by the person only.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    // The whole name: `x.json` and `x.stop` may be written at the same moment.
    let mut new = path.as_os_str().to_owned();
    new.push(format!(".new-{}", std::process::id()));
    let new = PathBuf::from(new);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&new, path)
}

/// The person's folders that can be chosen, in the order shown: name, place,
/// and whether a new backup has it.
pub fn user_folders(env: &Env) -> Vec<(&'static str, PathBuf, bool)> {
    let set = fs::read_to_string(env.config.with_file_name("user-dirs.dirs")).unwrap_or_default();
    [
        ("Documents", "XDG_DOCUMENTS_DIR", true),
        ("Pictures", "XDG_PICTURES_DIR", true),
        ("Music", "XDG_MUSIC_DIR", true),
        ("Videos", "XDG_VIDEOS_DIR", true),
        ("Desktop", "XDG_DESKTOP_DIR", true),
        // Mostly what can be fetched again, and often large.
        ("Downloads", "XDG_DOWNLOAD_DIR", false),
    ]
    .into_iter()
    .map(|(name, key, on)| {
        let found = set.lines().find_map(|l| {
            let value = l
                .trim()
                .strip_prefix(key)?
                .strip_prefix('=')?
                .trim_matches('"');
            match value.strip_prefix("$HOME/") {
                Some(rest) if !rest.is_empty() => Some(env.home.join(rest)),
                _ => Path::new(value).is_absolute().then(|| PathBuf::from(value)),
            }
        });
        // A folder set to the home itself means "none".
        let at = found
            .filter(|p| *p != env.home)
            .unwrap_or_else(|| env.home.join(name));
        (name, at, on)
    })
    .collect()
}
