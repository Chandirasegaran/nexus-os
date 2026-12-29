//! Which file system is mounted where, and which disks can hold a backup.

use crate::config::{Env, Target};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

/// One line of `mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// The folder of the file system that is mounted; `/` for all of it.
    pub root: PathBuf,
    pub at: PathBuf,
    pub kind: String,
    pub source: PathBuf,
}

/// `\040` and the like back to bytes.
fn unescape(s: &str) -> PathBuf {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let octal = (b[i] == b'\\' && i + 3 < b.len())
            .then(|| std::str::from_utf8(&b[i + 1..i + 4]).ok())
            .flatten()
            .and_then(|d| u8::from_str_radix(d, 8).ok());
        match octal {
            Some(c) => {
                out.push(c);
                i += 4;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    PathBuf::from(OsString::from_vec(out))
}

pub fn parse_mounts(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (before, after) = line.split_once(" - ")?;
            let mut before = before.split(' ').skip(3);
            let (root, at) = (before.next()?, before.next()?);
            let mut after = after.split(' ');
            Some(Mount {
                root: unescape(root),
                at: unescape(at),
                kind: after.next()?.to_owned(),
                source: unescape(after.next()?),
            })
        })
        .collect()
}

pub fn mounts(env: &Env) -> Vec<Mount> {
    parse_mounts(&fs::read_to_string(&env.mountinfo).unwrap_or_default())
}

/// The mount a path is on.
pub fn mount_of<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    // The last of equals wins: it lies on top.
    mounts
        .iter()
        .filter(|m| path.starts_with(&m.at))
        .max_by_key(|m| m.at.components().count())
}

/// The device of the file system with this UUID, if it is there.
pub fn device(env: &Env, uuid: &str) -> Option<PathBuf> {
    // A UUID is a name, never a path.
    if uuid.is_empty() || !uuid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    fs::canonicalize(env.by_uuid.join(uuid)).ok()
}

/// Where the file system with this UUID is mounted, as a whole.
pub fn mounted_at(env: &Env, uuid: &str) -> Option<PathBuf> {
    let device = device(env, uuid)?;
    mounts(env)
        .into_iter()
        .rev()
        .find(|m| {
            m.root == Path::new("/") && fs::canonicalize(&m.source).is_ok_and(|s| s == device)
        })
        .map(|m| m.at)
}

/// The UUID of the file system on a device.
pub fn uuid_of(env: &Env, device: &Path) -> Option<String> {
    let device = fs::canonicalize(device).ok()?;
    fs::read_dir(&env.by_uuid)
        .ok()?
        .flatten()
        .find(|e| fs::canonicalize(e.path()).is_ok_and(|d| d == device))
        .and_then(|e| e.file_name().into_string().ok())
}

/// A path inside a disk: no way out of it.
pub fn inside(relative: &str) -> Option<&Path> {
    let p = Path::new(relative);
    p.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then_some(p)
}

/// Where the backup is now, if its disk or folder is there. Nothing is made.
pub fn place(env: &Env, target: &Target) -> Option<PathBuf> {
    match target {
        Target::Disk { uuid, path, .. } => Some(mounted_at(env, uuid)?.join(inside(path)?)),
        Target::Folder { path } => path.is_dir().then(|| path.clone()),
    }
}

/// The names of the whole disks under a block device (`sda` for `sda2`, the
/// disks under an encrypted one).
fn whole_disks(name: &str, depth: u8, out: &mut Vec<String>) {
    let sys = Path::new("/sys/class/block").join(name);
    let slaves: Vec<String> = fs::read_dir(sys.join("slaves"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    if !slaves.is_empty() && depth < 4 {
        for s in slaves {
            whole_disks(&s, depth + 1, out);
        }
    } else if sys.join("partition").exists()
        && let Ok(real) = fs::canonicalize(&sys)
        && let Some(parent) = real.parent().and_then(Path::file_name)
    {
        out.push(parent.to_string_lossy().into_owned());
    } else {
        out.push(name.to_owned());
    }
}

fn disks_under(mounts: &[Mount], path: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(source) = mount_of(mounts, path).and_then(|m| fs::canonicalize(&m.source).ok())
        && let Some(name) = source.file_name()
    {
        whole_disks(&name.to_string_lossy(), 0, &mut out);
    }
    out
}

/// Whether `a` and `b` break together: one file system, or one physical disk.
pub fn same_disk(env: &Env, a: &Path, b: &Path) -> bool {
    let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
    if dev(a).is_some() && dev(a) == dev(b) {
        return true;
    }
    let mounts = mounts(env);
    let first = disks_under(&mounts, a);
    disks_under(&mounts, b).iter().any(|d| first.contains(d))
}

/// A folder on another computer. Not offered: restic on them is not proved.
pub fn network(env: &Env, path: &Path) -> bool {
    mount_of(&mounts(env), path).is_some_and(|m| {
        matches!(
            m.kind.as_str(),
            "fuse.gvfsd-fuse"
                | "fuse.sshfs"
                | "nfs"
                | "nfs4"
                | "cifs"
                | "smb3"
                | "smbfs"
                | "davfs"
                | "fuse.davfs"
                | "9p"
        )
    })
}

/// A disk that can hold a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// The UDisks2 object.
    pub id: String,
    pub uuid: String,
    pub name: String,
    pub size: u64,
    pub mounted: Option<PathBuf>,
}

type Properties = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

const UDISKS: &str = "org.freedesktop.UDisks2";

fn text(p: &Properties, key: &str) -> String {
    p.get(key)
        .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
        .unwrap_or_default()
}

fn object(p: &Properties, key: &str) -> String {
    p.get(key)
        .and_then(|v| OwnedObjectPath::try_from(v.try_clone().ok()?).ok())
        .map(|p| p.to_string())
        .unwrap_or_default()
}

fn mount_points(p: &Properties) -> Vec<PathBuf> {
    p.get("MountPoints")
        .and_then(|v| Vec::<Vec<u8>>::try_from(v.try_clone().ok()?).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|mut b| {
            b.retain(|&c| c != 0);
            PathBuf::from(OsString::from_vec(b))
        })
        .collect()
}

/// The physical drive of a block object, through encryption.
fn drive(objects: &Objects, ifaces: &HashMap<String, Properties>) -> String {
    let Some(block) = ifaces.get("org.freedesktop.UDisks2.Block") else {
        return String::new();
    };
    let behind = object(block, "CryptoBackingDevice");
    let outer = objects
        .iter()
        .find(|(p, _)| p.as_str() == behind)
        .and_then(|(_, i)| i.get("org.freedesktop.UDisks2.Block"));
    object(outer.unwrap_or(block), "Drive")
}

/// Disks other than the ones the system and the person's files are on.
fn pick(objects: &Objects, home: &Path) -> Vec<Disk> {
    let filesystems: Vec<_> = objects
        .iter()
        .filter_map(|(path, ifaces)| {
            let fs = ifaces.get("org.freedesktop.UDisks2.Filesystem")?;
            Some((path, ifaces, mount_points(fs)))
        })
        .collect();
    // The deepest mount that holds the home folder.
    let home_mount = filesystems
        .iter()
        .flat_map(|f| &f.2)
        .filter(|m| home.starts_with(m))
        .max_by_key(|m| m.components().count())
        .cloned();
    let ours: Vec<String> = filesystems
        .iter()
        .filter(|(_, _, at)| {
            at.iter().any(|m| {
                Some(m) == home_mount.as_ref()
                    || ["/", "/home", "/boot", "/boot/efi"]
                        .iter()
                        .any(|s| m == Path::new(s))
            })
        })
        .map(|(_, ifaces, _)| drive(objects, ifaces))
        .filter(|d| d.len() > 1)
        .collect();
    let mut out: Vec<Disk> = filesystems
        .into_iter()
        .filter_map(|(path, ifaces, at)| {
            let block = ifaces.get("org.freedesktop.UDisks2.Block")?;
            let ignore = block
                .get("HintIgnore")
                .and_then(|v| bool::try_from(v).ok())
                .unwrap_or(false);
            let uuid = text(block, "IdUUID");
            if ignore || uuid.is_empty() || ours.contains(&drive(objects, ifaces)) {
                return None;
            }
            let size = block
                .get("Size")
                .and_then(|v| u64::try_from(v).ok())
                .unwrap_or(0);
            let label = text(block, "IdLabel");
            let name = if label.is_empty() {
                format!("{:.0} GB disk", size as f64 / 1e9)
            } else {
                crate::clean(&label)
            };
            Some(Disk {
                id: path.to_string(),
                uuid,
                name,
                size,
                mounted: at.into_iter().next(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.uuid.cmp(&b.uuid)));
    out
}

fn objects(bus: &Connection) -> zbus::Result<Objects> {
    Proxy::new(
        bus,
        UDISKS,
        "/org/freedesktop/UDisks2",
        "org.freedesktop.DBus.ObjectManager",
    )?
    .call("GetManagedObjects", &())
}

pub fn list(env: &Env) -> Vec<Disk> {
    Connection::system()
        .and_then(|bus| objects(&bus))
        .map(|o| pick(&o, &env.home))
        .unwrap_or_default()
}

/// Mount a disk the person chose, the ordinary way, as a click in Files does.
/// Never with a password question.
pub fn mount(env: &Env, uuid: &str) -> Option<PathBuf> {
    if let Some(at) = mounted_at(env, uuid) {
        return Some(at);
    }
    // Just plugged in: udisks may need a moment to know it.
    for _ in 0..5 {
        device(env, uuid)?;
        if ask_to_mount(uuid).is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    // Looked at whatever was answered: somebody else may have mounted it.
    mounted_at(env, uuid)
}

/// `None` while udisks does not know the disk yet.
fn ask_to_mount(uuid: &str) -> Option<()> {
    let bus = Connection::system().ok()?;
    let found = objects(&bus).ok()?.into_iter().find(|(_, i)| {
        i.contains_key("org.freedesktop.UDisks2.Filesystem")
            && i.get("org.freedesktop.UDisks2.Block")
                .is_some_and(|b| text(b, "IdUUID") == uuid)
    })?;
    let proxy = Proxy::new(
        &bus,
        UDISKS,
        found.0.as_str(),
        "org.freedesktop.UDisks2.Filesystem",
    )
    .ok()?;
    let options: HashMap<&str, Value<'_>> =
        HashMap::from([("auth.no_user_interaction", Value::from(true))]);
    let _ = proxy.call::<_, _, String>("Mount", &(options,));
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_with_spaces_and_the_deepest_one() {
        let m = parse_mounts(
            "25 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
             90 25 8:17 / /media/ana/My\\040Disk rw shared:1 - vfat /dev/sdb1 rw\n\
             91 25 8:2 /srv /mnt/bind rw - ext4 /dev/sda2 rw\n",
        );
        assert_eq!(m[1].at, Path::new("/media/ana/My Disk"));
        assert_eq!(m[2].root, Path::new("/srv"));
        let on = mount_of(&m, Path::new("/media/ana/My Disk/x")).unwrap();
        assert_eq!(on.source, Path::new("/dev/sdb1"));
    }

    #[test]
    fn a_disk_is_found_by_its_uuid_only() {
        let dir = std::env::temp_dir().join(format!("nxbk-uuid-{}", std::process::id()));
        let _ = fs::create_dir_all(dir.join("by-uuid"));
        fs::write(dir.join("sdb1"), "").unwrap();
        fs::write(dir.join("sdc1"), "").unwrap();
        let _ = std::os::unix::fs::symlink("../sdb1", dir.join("by-uuid/1234-ABCD"));
        let info = dir.join("mountinfo");
        fs::write(
            &info,
            format!("1 0 0:1 / /media/x rw - vfat {}/sdc1 rw\n", dir.display()),
        )
        .unwrap();
        let mut env = Env::from_process();
        env.by_uuid = dir.join("by-uuid");
        env.mountinfo = info.clone();
        // Another disk on the old mount point is not it.
        assert_eq!(mounted_at(&env, "1234-ABCD"), None);
        fs::write(
            &info,
            format!("1 0 0:1 / /media/y rw - vfat {}/sdb1 rw\n", dir.display()),
        )
        .unwrap();
        assert_eq!(mounted_at(&env, "1234-ABCD"), Some("/media/y".into()));
        assert_eq!(mounted_at(&env, "0000-0000"), None);
        assert_eq!(mounted_at(&env, "../sdb1"), None);
        assert_eq!(
            inside("NexusOS Backup/pc"),
            Some(Path::new("NexusOS Backup/pc"))
        );
        assert_eq!(inside("../x"), None);
        assert_eq!(inside("/etc"), None);
        fs::remove_dir_all(dir).unwrap();
    }

    fn value<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
        v.into().try_to_owned().unwrap()
    }

    fn filesystem(drive: &str, uuid: &str, at: &str) -> HashMap<String, Properties> {
        let block = Properties::from([
            (
                "Drive".into(),
                value(zbus::zvariant::ObjectPath::try_from(drive.to_owned()).unwrap()),
            ),
            ("IdUUID".into(), value(uuid)),
            ("Size".into(), value(64_000_000_000u64)),
        ]);
        let points: Vec<Vec<u8>> = if at.is_empty() {
            Vec::new()
        } else {
            vec![at.bytes().chain([0]).collect()]
        };
        HashMap::from([
            ("org.freedesktop.UDisks2.Block".into(), block),
            (
                "org.freedesktop.UDisks2.Filesystem".into(),
                Properties::from([("MountPoints".into(), value(points))]),
            ),
        ])
    }

    #[test]
    fn never_the_disk_the_files_are_on() {
        let path = |s: &str| OwnedObjectPath::try_from(s.to_owned()).unwrap();
        let objects = Objects::from([
            (path("/b/sda2"), filesystem("/d/a", "root", "/")),
            (
                path("/b/sda3"),
                filesystem("/d/a", "data", "/media/ana/data"),
            ),
            (path("/b/sdb1"), filesystem("/d/b", "stick", "")),
            (path("/b/sdc1"), filesystem("/d/c", "home", "/srv/homes")),
        ]);
        let found: Vec<String> = pick(&objects, Path::new("/srv/homes/ana"))
            .into_iter()
            .map(|d| d.uuid)
            .collect();
        assert_eq!(found, ["stick"]);
    }
}
