//! Disks through UDisks2, phones and network folders through GVfs. Everything
//! is asked for on a thread; a slow device never holds up the window.

use nexus_disks::health::{self, Objects, Properties, Reading};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{OwnedObjectPath, Value};

const UDISKS: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// The UDisks2 object, or a GVfs address.
    pub id: String,
    pub name: String,
    pub size: u64,
    pub mounted: Option<PathBuf>,
    /// Locked with a passphrase.
    pub locked: bool,
    pub removable: bool,
    pub phone: bool,
    /// Part of the running system: on the Disks page, not in the side bar.
    pub system: bool,
    /// What its drive says of itself.
    pub health: Option<Reading>,
}

fn text(p: &Properties, key: &str) -> String {
    p.get(key)
        .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
        .unwrap_or_default()
}

fn flag(p: &Properties, key: &str) -> bool {
    p.get(key)
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

fn number(p: &Properties, key: &str) -> u64 {
    p.get(key).and_then(|v| u64::try_from(v).ok()).unwrap_or(0)
}

fn path_of(p: &Properties, key: &str) -> String {
    p.get(key)
        .and_then(|v| OwnedObjectPath::try_from(v.try_clone().ok()?).ok())
        .map(|p| p.to_string())
        .unwrap_or_default()
}

/// The first mount point: a list of zero-ended byte strings.
fn mount_point(p: &Properties) -> Option<PathBuf> {
    let v = p.get("MountPoints")?.try_clone().ok()?;
    let list = Vec::<Vec<u8>>::try_from(v).ok()?;
    let mut first = list.into_iter().next()?;
    first.retain(|&b| b != 0);
    Some(PathBuf::from(
        <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(first),
    ))
}

/// What of UDisks2 the side bar offers: file systems and locked disks, without
/// the ones the running system stands on.
fn pick(objects: &Objects) -> Vec<Disk> {
    let mut out = Vec::new();
    for (path, ifaces) in objects {
        let Some(block) = ifaces.get("org.freedesktop.UDisks2.Block") else {
            continue;
        };
        if flag(block, "HintIgnore") {
            continue;
        }
        let fs = ifaces.get("org.freedesktop.UDisks2.Filesystem");
        let locked = ifaces.contains_key("org.freedesktop.UDisks2.Encrypted")
            // Unlocked ones appear again as their clear device.
            && !objects.values().any(|o| {
                o.get("org.freedesktop.UDisks2.Block")
                    .is_some_and(|b| path_of(b, "CryptoBackingDevice") == path.as_str())
            });
        if fs.is_none() && !locked {
            continue;
        }
        let mounted = fs.and_then(mount_point);
        // The root itself is the "System" row.
        if mounted.as_deref() == Some(Path::new("/")) {
            continue;
        }
        let system = mounted.as_deref().is_some_and(|m| {
            ["/boot", "/boot/efi", "/home", "/var", "/recovery"]
                .iter()
                .any(|s| m == Path::new(s))
        });
        let drive = objects
            .iter()
            .find(|(p, _)| p.as_str() == path_of(block, "Drive"))
            .and_then(|(_, i)| i.get("org.freedesktop.UDisks2.Drive"));
        let removable = drive.is_some_and(|d| flag(d, "Removable") || flag(d, "Ejectable"))
            || drive.is_some_and(|d| text(d, "ConnectionBus") == "usb");
        let size = number(block, "Size");
        let label = text(block, "IdLabel");
        let name = if !label.is_empty() {
            label
        } else if locked {
            format!("Locked {} disk", crate::types::size(size))
        } else {
            format!("{} disk", crate::types::size(size))
        };
        out.push(Disk {
            id: path.to_string(),
            name,
            size,
            mounted,
            locked,
            removable,
            phone: false,
            system,
            health: health::drive_of(objects, block).and_then(health::reading),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    out
}

fn udisks_objects(bus: &Connection) -> zbus::Result<Objects> {
    Proxy::new(bus, UDISKS, ROOT, "org.freedesktop.DBus.ObjectManager")?
        .call("GetManagedObjects", &())
}

/// The health of the drive the system itself is on.
fn system_health(objects: &Objects) -> Option<Reading> {
    let block = objects.values().find_map(|i| {
        let fs = i.get("org.freedesktop.UDisks2.Filesystem")?;
        (mount_point(fs).as_deref() == Some(Path::new("/")))
            .then(|| i.get("org.freedesktop.UDisks2.Block"))?
    })?;
    health::reading(health::drive_of(objects, block)?)
}

/// The volumes GVfs knows that UDisks2 does not: phones and cameras.
fn parse_gio(text: &str) -> Vec<Disk> {
    let mut out: Vec<Disk> = Vec::new();
    let mut name = String::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Volume(") {
            name = rest.split_once(": ").map_or("", |r| r.1).to_owned();
        } else if let Some(uri) = t.strip_prefix("activation_root=")
            && (uri.starts_with("mtp:") || uri.starts_with("gphoto2:") || uri.starts_with("afc:"))
        {
            out.push(Disk {
                id: uri.to_owned(),
                name: name.clone(),
                size: 0,
                mounted: None,
                locked: false,
                removable: true,
                phone: true,
                system: false,
                health: None,
            });
        }
    }
    out
}

fn gvfs_root() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("gvfs"))
}

/// Mounted GVfs folders, with a name to show.
pub fn network() -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = gvfs_root()
        .and_then(|r| std::fs::read_dir(r).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| (mount_name(&e.file_name().to_string_lossy()), e.path()))
        .collect();
    out.sort();
    out
}

/// `smb-share:server=nas,share=docs` as `docs on nas`.
fn mount_name(dir: &str) -> String {
    let (kind, rest) = dir.split_once(':').unwrap_or(("", dir));
    let get = |key: &str| {
        rest.split(',')
            .find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
    };
    let host = get("server").or_else(|| get("host")).unwrap_or(rest);
    match get("share") {
        Some(share) => format!("{share} on {host}"),
        None if kind.is_empty() => dir.to_owned(),
        None => format!("{host} ({kind})"),
    }
}

/// Every disk and device there is to show, and the health of the system's.
pub fn list() -> (Vec<Disk>, Option<Reading>) {
    let objects = Connection::system()
        .and_then(|bus| udisks_objects(&bus))
        .unwrap_or_default();
    let mut disks = pick(&objects);
    if let Ok(out) = Command::new("gio")
        .args(["mount", "-li"])
        .stderr(Stdio::null())
        .output()
    {
        let phones = parse_gio(&String::from_utf8_lossy(&out.stdout));
        let mounts = network();
        disks.extend(phones.into_iter().map(|mut p| {
            p.mounted = mounts
                .iter()
                .find(|m| m.0.contains("mtp") || m.0.contains("gphoto2"))
                .map(|m| m.1.clone());
            p
        }));
    }
    (disks, system_health(&objects))
}

/// Call `changed` whenever UDisks2 says anything changed. Sleeps in between.
pub fn watch(changed: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let Ok(bus) = Connection::system() else {
            return;
        };
        let Ok(rule) = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path_namespace(ROOT)
            .map(|b| b.build())
        else {
            return;
        };
        let Ok(mut signals) = MessageIterator::for_match_rule(rule, &bus, Some(64)) else {
            return;
        };
        while signals.next().is_some() {
            changed();
        }
    });
}

fn plain(e: zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, message, _) => {
            if name.contains("NotAuthorized") {
                "You are not allowed to do this".into()
            } else if name.contains("DeviceBusy") {
                "It is still in use. Close what is open on it".into()
            } else {
                message.unwrap_or_else(|| name.to_string())
            }
        }
        other => other.to_string(),
    }
}

fn call<B, R>(id: &str, iface: &str, method: &str, body: &B) -> Result<R, String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let bus = Connection::system().map_err(plain)?;
    let proxy = Proxy::new(&bus, UDISKS, id, iface).map_err(plain)?;
    proxy.call(method, body).map_err(plain)
}

type Options = HashMap<&'static str, Value<'static>>;

pub fn mount(id: &str) -> Result<PathBuf, String> {
    let at: String = call(
        id,
        "org.freedesktop.UDisks2.Filesystem",
        "Mount",
        &(Options::new(),),
    )?;
    Ok(at.into())
}

/// The clear device behind a locked one.
pub fn unlock(id: &str, passphrase: &str) -> Result<String, String> {
    let clear: OwnedObjectPath = call(
        id,
        "org.freedesktop.UDisks2.Encrypted",
        "Unlock",
        &(passphrase, Options::new()),
    )?;
    Ok(clear.to_string())
}

/// Unmount, and for a drive that can be taken out, switch it off. Returns
/// only when everything is written.
pub fn eject(id: &str) -> Result<(), String> {
    let bus = Connection::system().map_err(plain)?;
    let objects = udisks_objects(&bus).map_err(plain)?;
    let Some((_, ifaces)) = objects.iter().find(|(p, _)| p.as_str() == id) else {
        return Err("It is no longer there".into());
    };
    if ifaces
        .get("org.freedesktop.UDisks2.Filesystem")
        .is_some_and(|fs| mount_point(fs).is_some())
    {
        call::<_, ()>(
            id,
            "org.freedesktop.UDisks2.Filesystem",
            "Unmount",
            &(Options::new(),),
        )?;
    }
    let Some(block) = ifaces.get("org.freedesktop.UDisks2.Block") else {
        return Ok(());
    };
    let drive = path_of(block, "Drive");
    let d = objects
        .iter()
        .find(|(p, _)| p.as_str() == drive)
        .and_then(|(_, i)| i.get("org.freedesktop.UDisks2.Drive"));
    let Some(d) = d else { return Ok(()) };
    // Another part of the same drive is still in use: leave the drive on.
    let busy = objects.iter().any(|(p, i)| {
        p.as_str() != id
            && i.get("org.freedesktop.UDisks2.Block")
                .is_some_and(|b| path_of(b, "Drive") == drive)
            && i.get("org.freedesktop.UDisks2.Filesystem")
                .is_some_and(|fs| mount_point(fs).is_some())
    });
    if busy {
        return Ok(());
    }
    let iface = "org.freedesktop.UDisks2.Drive";
    if flag(d, "Ejectable") {
        call::<_, ()>(&drive, iface, "Eject", &(Options::new(),))?;
    }
    if flag(d, "CanPowerOff") {
        call::<_, ()>(&drive, iface, "PowerOff", &(Options::new(),))?;
    }
    Ok(())
}

/// `gio mount`, answering what it asks. `Err` when it wants a password and
/// there is none, or it fails.
pub fn gio_mount(uri: &str, password: Option<&str>) -> Result<(), String> {
    // A name starting with a dash would be read as an option.
    if uri.starts_with('-') || !uri.contains(':') {
        return Err("This is not an address".into());
    }
    let mut c = Command::new("gio")
        .args(["mount", uri])
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("gio did not start: {e}"))?;
    let (Some(mut input), Some(mut out)) = (c.stdin.take(), c.stdout.take()) else {
        return Err("gio did not start".into());
    };
    let mut asked = Vec::new();
    let mut byte = [0u8; 1];
    let mut wants_password = false;
    while out.read(&mut byte).is_ok_and(|n| n > 0) {
        asked.push(byte[0]);
        if !asked.ends_with(b": ") {
            continue;
        }
        let line = String::from_utf8_lossy(&asked).to_lowercase();
        let answer = if line.contains("password") {
            match password {
                Some(p) => p,
                None => {
                    wants_password = true;
                    break;
                }
            }
        } else {
            // The user and domain that are suggested.
            ""
        };
        if writeln!(input, "{answer}").is_err() {
            break;
        }
        // Asked twice for the same: the answer was wrong.
        if asked.len() > 4000 {
            break;
        }
    }
    if wants_password {
        let _ = c.kill();
        let _ = c.wait();
        return Err("password".into());
    }
    drop(input);
    let done = c.wait_with_output().map_err(|e| e.to_string())?;
    if done.status.success() {
        Ok(())
    } else {
        let why = String::from_utf8_lossy(&done.stderr);
        Err(why.trim().chars().take(200).collect())
    }
}

pub fn gio_unmount(path_or_uri: &str) -> Result<(), String> {
    let done = Command::new("gio")
        .args(["mount", "-u", path_or_uri])
        .output()
        .map_err(|e| e.to_string())?;
    if done.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gvfs_names_and_volumes() {
        assert_eq!(mount_name("smb-share:server=nas,share=docs"), "docs on nas");
        assert_eq!(
            mount_name("sftp:host=example.org,user=x"),
            "example.org (sftp)"
        );
        let t = "Volume(0): Pixel 8\n  Type: GProxyVolume\n  activation_root=mtp://Google_Pixel/\n";
        let d = parse_gio(t);
        assert_eq!((d[0].name.as_str(), d[0].phone), ("Pixel 8", true));
    }
}
