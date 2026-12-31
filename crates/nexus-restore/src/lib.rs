//! Restore points of NexusOS (docs/upgrades.md, "Step 3").
//!
//! A point holds "the other system": `/usr`, `/etc`, the package database and
//! the kernel that runs. Going back exchanges it with the live one, one atomic
//! rename at a time, from the start-up file (`flip`). Afterwards the point
//! holds the newer system, so that going forward is the same exchange again.
//!
//! Nothing outside the system folders is read, written or removed. Every path
//! is below the `Root` the caller gave.
#![forbid(unsafe_code)]

pub mod boot;
pub mod flip;
pub mod keep;
pub mod make;
pub mod tree;

use serde::{Deserialize, Serialize};
use std::{
    fmt, fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

/// How many points are kept. A further one waits until one is removed.
pub const KEEP: usize = 2;
/// Where the points are, below the root.
pub const STORE: &str = "var/lib/nexus/restore";
/// Where their kernels are, below the root: where GRUB can read them.
pub const BOOT_STORE: &str = "boot/nexus-restore";
/// What is exchanged: the live path below the root, the name in a point's
/// `tree`, and whether it is a folder.
pub const ITEMS: [(&str, &str, bool); 5] = [
    ("usr", "usr", true),
    ("etc", "etc", true),
    ("var/lib/dpkg", "dpkg", true),
    ("var/lib/nexusos", "nexusos", true),
    ("var/lib/apt/extended_states", "extended_states", false),
];

#[derive(Debug)]
pub enum Error {
    /// This computer's layout is one we do not handle.
    Layout(String),
    /// The point is not fit to go back to.
    Unusable(String),
    NoSpace { need: u64, free: u64 },
    Full,
    NoSuchPoint,
    Refused(String),
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Layout(why) => write!(f, "A restore point cannot be made here: {why}."),
            Self::Unusable(why) => write!(f, "This restore point cannot be used: {why}."),
            Self::NoSpace { need, free } => write!(
                f,
                "A restore point needs about {} MB, {} MB are free.",
                need / 1_000_000 + 1,
                free / 1_000_000
            ),
            Self::Full => write!(f, "Two restore points are kept. Remove one first."),
            Self::NoSuchPoint => write!(f, "There is no such restore point."),
            Self::Refused(why) | Self::Io(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl From<rustix::io::Errno> for Error {
    fn from(e: rustix::io::Errno) -> Self {
        Self::Io(io::Error::from(e).to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Names the path in an I/O error.
pub(crate) fn at<T, E: fmt::Display>(path: &Path, r: std::result::Result<T, E>) -> Result<T> {
    r.map_err(|e| Error::Io(format!("{}: {e}", path.display())))
}

/// Percent and what is being done.
pub type Progress<'a> = &'a mut dyn FnMut(u32, &str);

/// A point's number as text: digits only, so it can be no path and no option.
pub fn parse_id(text: &str) -> Option<u32> {
    let fine = !text.is_empty()
        && text.len() <= 6
        && !text.starts_with('0')
        && text.bytes().all(|b| b.is_ascii_digit());
    fine.then(|| text.parse().ok()).flatten()
}

/// A version or kernel release as it may appear in the boot menu.
pub fn plain_word(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 100
        && !text.starts_with(['-', '.'])
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-~:_".contains(&b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Holds {
    /// The system from before an update: one can go back to it.
    Before,
    /// The system one came back from: one can go forward to it.
    After,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub id: u32,
    /// NexusOS as it is in the point.
    pub version: String,
    /// Its kernel.
    pub kernel: String,
    /// Seconds since 1970, when the point was made.
    pub when: u64,
    pub holds: Holds,
    /// Going forward is offered until a newer point is made.
    pub forward: bool,
    /// Somebody went back past this point: what it holds is newer than what
    /// runs, so it is no way back until they go forward again.
    #[serde(default)]
    pub passed: bool,
    /// Checksum of the list of files; none until it was recorded.
    pub list: Option<u32>,
}

/// Where everything is. In tests a folder; on a computer `/`.
#[derive(Debug, Clone)]
pub struct Root(PathBuf);

impl Root {
    /// `/` is taken only on a NexusOS.
    pub fn new(path: &Path) -> Result<Self> {
        let path = at(path, fs::canonicalize(path))?;
        if path == Path::new("/") {
            let os = fs::read_to_string("/usr/lib/os-release").unwrap_or_default();
            if !os.lines().any(|l| l == "ID=nexusos" || l == "ID=\"nexusos\"") {
                return Err(Error::Refused("This is not a NexusOS.".into()));
            }
        }
        Ok(Self(path))
    }

    pub fn join(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn store(&self) -> PathBuf {
        self.join(STORE)
    }

    pub fn point(&self, id: u32) -> PathBuf {
        self.store().join(id.to_string())
    }

    pub fn boot_point(&self, id: u32) -> PathBuf {
        self.join(BOOT_STORE).join(id.to_string())
    }

    fn ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = fs::read_dir(self.store())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| parse_id(e.file_name().to_str()?))
            .collect();
        ids.sort_unstable();
        ids
    }

    pub fn manifest(&self, id: u32) -> Result<Manifest> {
        let bytes = fs::read(self.point(id).join("manifest.json")).map_err(|_| Error::NoSuchPoint)?;
        let m: Manifest = serde_json::from_slice(&bytes)
            .map_err(|_| Error::Unusable("its description is broken".into()))?;
        if m.format != 1 || m.id != id || !plain_word(&m.version) || !plain_word(&m.kernel) {
            return Err(Error::Unusable("its description is not one we know".into()));
        }
        Ok(m)
    }

    pub fn write_manifest(&self, m: &Manifest) -> Result<()> {
        let bytes = serde_json::to_vec(m).map_err(|e| Error::Io(e.to_string()))?;
        write_atomic(&self.point(m.id).join("manifest.json"), &bytes)
    }

    /// The complete points, oldest first.
    pub fn points(&self) -> Vec<Manifest> {
        self.ids()
            .into_iter()
            .filter_map(|id| self.manifest(id).ok())
            .collect()
    }

    /// The points one can go back to. Not one that was gone back to already,
    /// and not one that was passed on the way.
    pub fn offered_back(&self) -> Vec<Manifest> {
        self.points()
            .into_iter()
            .filter(|m| m.holds == Holds::Before && !m.passed)
            .collect()
    }

    /// The boot menu shows what has a title: exactly the points one can go
    /// back to.
    pub(crate) fn sync_titles(&self) -> Result<()> {
        let offered: Vec<u32> = self.offered_back().iter().map(|m| m.id).collect();
        for m in self.points() {
            if offered.contains(&m.id) {
                make::write_title(self, &m)?;
            } else {
                remove_title(self, m.id)?;
            }
        }
        Ok(())
    }

    /// Folders of points that were never finished.
    pub fn drop_unfinished(&self) -> Result<()> {
        if flip::pending(self) {
            return Ok(());
        }
        for id in self.ids() {
            if !self.point(id).join("manifest.json").exists() {
                remove_tree(&self.point(id))?;
                remove_tree(&self.boot_point(id))?;
            }
        }
        Ok(())
    }

    pub(crate) fn next_id(&self) -> u32 {
        self.ids().last().map_or(1, |n| n + 1)
    }

    /// Remove a point, on a person's word.
    pub fn remove(&self, id: u32) -> Result<()> {
        if flip::pending(self) || self.store().join(flip::WENT).exists() {
            return Err(Error::Refused(
                "Going back is not finished. Restart first.".into(),
            ));
        }
        if !self.point(id).is_dir() {
            return Err(Error::NoSuchPoint);
        }
        // Out of the menu first, then without its description: half removed it
        // is never offered.
        remove_title(self, id)?;
        match fs::remove_file(self.point(id).join("manifest.json")) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        sync_dir(&self.point(id))?;
        remove_tree(&self.boot_point(id))?;
        remove_tree(&self.point(id))
    }

    /// The store, for root only.
    pub(crate) fn make_store(&self) -> Result<()> {
        let store = self.store();
        let mut b = fs::DirBuilder::new();
        at(&store, b.recursive(true).mode(0o755).create(store.parent().unwrap_or(&store)))?;
        at(&store, b.mode(0o700).create(&store))?;
        // As it may have been made with other rights before.
        at(
            &store,
            fs::set_permissions(&store, std::os::unix::fs::PermissionsExt::from_mode(0o700)),
        )
    }

    /// Refuse every layout we have not thought about, with its reason.
    pub fn check_layout(&self) -> Result<()> {
        let layout = |why: &str| Err(Error::Layout(why.into()));
        for (link, to) in [("bin", "usr/bin"), ("sbin", "usr/sbin"), ("lib", "usr/lib")] {
            match fs::read_link(self.join(link)) {
                Ok(t) if t == Path::new(to) || t == Path::new("/").join(to) => {}
                _ => return layout(&format!("/{link} is not a link into /usr")),
            }
        }
        let dev = at(self.path(), fs::metadata(self.path()))?.dev();
        for rel in ["usr", "etc", "var", "var/lib", "var/lib/dpkg", "var/lib/apt"] {
            match fs::symlink_metadata(self.join(rel)) {
                Ok(m) if m.is_dir() && m.dev() == dev => {}
                Ok(m) if m.is_dir() => return layout(&format!("/{rel} is on another disk or volume")),
                _ => return layout(&format!("/{rel} is not a folder")),
            }
        }
        for rel in ["var/lib/nexus", STORE, "var/lib/nexusos"] {
            if let Ok(m) = fs::symlink_metadata(self.join(rel))
                && (!m.is_dir() || m.dev() != dev)
            {
                return layout(&format!("/{rel} is not a folder on the system's disk"));
            }
        }
        let mounts = at(
            Path::new("/proc/self/mountinfo"),
            fs::read_to_string("/proc/self/mountinfo"),
        )?;
        if let Some(found) = mounted_below(&mounts, self.path()) {
            return layout(&format!("something is mounted at /{found}"));
        }
        if !self.join("boot/grub").is_dir() {
            return layout("the computer does not start with GRUB");
        }
        Ok(())
    }
}

/// The first mount at or below a folder that is exchanged, or the store.
fn mounted_below(mountinfo: &str, root: &Path) -> Option<String> {
    let guarded = ["usr", "etc", "var/lib/dpkg", "var/lib/nexus", "var/lib/nexusos", "var/lib/apt"];
    mountinfo.lines().find_map(|line| {
        let point = unescape(line.split(' ').nth(4)?);
        let rel = Path::new(&point).strip_prefix(root).ok()?;
        guarded
            .iter()
            .any(|g| rel.starts_with(g))
            .then(|| rel.display().to_string())
    })
}

/// mountinfo writes space, tab, newline and backslash as `\ooo`.
fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        let code = rest
            .get(at + 1..at + 4)
            .and_then(|c| u8::from_str_radix(c, 8).ok());
        match code {
            Some(c) => {
                out.push(c as char);
                rest = &rest[at + 4..];
            }
            None => {
                out.push('\\');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The installed NexusOS, from the package database below the root.
pub fn installed_version(status: &str) -> Option<String> {
    status.split("\n\n").find_map(|block| {
        let field = |name: &str| {
            block
                .lines()
                .find_map(|l| l.strip_prefix(name))
                .map(str::trim)
        };
        (field("Package:") == Some("nexusos") && field("Status:")?.ends_with(" installed"))
            .then(|| field("Version:").map(str::to_owned))
            .flatten()
    })
}

pub(crate) fn remove_title(root: &Root, id: u32) -> Result<()> {
    let title = root.boot_point(id).join("title");
    match fs::remove_file(&title) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => at(&title, Err(e)),
        Err(_) => Ok(()),
        Ok(()) => sync_dir(&root.boot_point(id)),
    }
}

pub fn free(path: &Path) -> u64 {
    path.ancestors()
        .find_map(|p| rustix::fs::statvfs(p).ok())
        .map_or(0, |s| s.f_bavail.saturating_mul(s.f_frsize))
}

/// With the reserve kept for root: for what has to happen on a full disk.
pub(crate) fn free_for_root(path: &Path) -> u64 {
    path.ancestors()
        .find_map(|p| rustix::fs::statvfs(p).ok())
        .map_or(0, |s| s.f_bfree.saturating_mul(s.f_frsize))
}

pub(crate) fn sync_dir(dir: &Path) -> Result<()> {
    at(dir, fs::File::open(dir).and_then(|d| d.sync_all()))
}

/// Everything written so far to the disk that holds `path`.
pub(crate) fn sync_disk(path: &Path) -> Result<()> {
    let f = at(path, fs::File::open(path))?;
    at(path, rustix::fs::syncfs(&f))
}

/// Whole or not at all, also through a power cut.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("new");
    at(&tmp, (|| {
        let mut f = fs::File::create(&tmp)?;
        io::Write::write_all(&mut f, bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })())?;
    sync_dir(path.parent().unwrap_or(Path::new(".")))
}

/// Remove one of our own folders. It never follows a link.
pub(crate) fn remove_tree(dir: &Path) -> Result<()> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => at(dir, Err(e)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_digits_and_nothing_else() {
        assert_eq!(parse_id("1"), Some(1));
        assert_eq!(parse_id("999999"), Some(999_999));
        for bad in ["", "0", "01", "-1", "+1", "1 ", "1/..", "..", "1000000", "1;reboot", "x"] {
            assert_eq!(parse_id(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn words_for_the_boot_menu() {
        assert!(plain_word("0.1.2~rc1") && plain_word("6.12.43+deb13-amd64"));
        for bad in ["", "a b", "a\"b", "$x", "a'b", "-a", ".a", "a\nb", "a/b"] {
            assert!(!plain_word(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_version_of_an_installed_package() {
        let status = "Package: a\nStatus: install ok installed\nVersion: 1\n\n\
                      Package: nexusos\nStatus: install ok installed\nVersion: 0.1.2\n";
        assert_eq!(installed_version(status).as_deref(), Some("0.1.2"));
        let gone = "Package: nexusos\nStatus: deinstall ok config-files\nVersion: 0.1.2\n";
        assert_eq!(installed_version(gone), None);
    }

    #[test]
    fn mounts_that_would_be_carried_off_are_found() {
        let line = |p: &str| format!("36 35 98:0 / {p} rw - ext4 /dev/x rw\n");
        let root = Path::new("/r");
        for (mount, found) in [
            ("/r/usr", true),
            ("/r/usr/local", true),
            ("/r/etc/ma\\040x", true),
            ("/r/var/lib/dpkg", true),
            ("/r", false),
            ("/r/home", false),
            ("/r/usrx", false),
            ("/r/var/log", false),
            ("/r/boot", false),
            ("/usr", false),
        ] {
            assert_eq!(mounted_below(&line(mount), root).is_some(), found, "{mount}");
        }
    }
}
