//! The root side of remote access: what is kept, and the port that is open
//! only while `nexus-remoted` is there, only on networks marked as private.

use std::{
    fs,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::PathBuf,
};

use zbus::{Connection, zvariant::OwnedObjectPath};

use crate::{
    dbus::{self, get},
    network::{NM, NM_PATH},
    remote::{Record, TAG, rules},
};

const DIR: &str = "/var/lib/nexus/remote";

/// Who holds the port open.
#[derive(Default)]
pub struct Open {
    /// Bus names, each with its account.
    pub who: Vec<(String, u32)>,
    /// The rules that are loaded.
    loaded: String,
    /// Loading failed: try again.
    pub stale: bool,
}

fn file(uid: u32) -> PathBuf {
    PathBuf::from(format!("{DIR}/{uid}"))
}

fn marker(uid: u32) -> PathBuf {
    PathBuf::from(format!("{DIR}/{uid}.on"))
}

pub fn is_on(uid: u32) -> bool {
    marker(uid).exists()
}

pub fn read(uid: u32) -> Option<Record> {
    serde_json::from_slice(&fs::read(file(uid)).ok()?).ok()
}

fn folder() -> Result<(), String> {
    fs::create_dir_all(DIR)
        .and_then(|()| fs::set_permissions(DIR, fs::Permissions::from_mode(0o755)))
        .map_err(|e| format!("{DIR}: {e}"))
}

/// Replaced as a whole, readable by root alone.
pub fn write(uid: u32, record: &Record) -> Result<(), String> {
    folder()?;
    let new = file(uid).with_extension("new");
    let _ = fs::remove_file(&new);
    let text = serde_json::to_vec(record).map_err(|e| e.to_string())?;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)
        .and_then(|mut f| f.write_all(&text).and_then(|()| f.sync_all()))
        .and_then(|()| fs::rename(&new, file(uid)))
        .map_err(|e| format!("cannot keep the account: {e}"))
}

pub fn switch(uid: u32, on: bool) -> Result<(), String> {
    folder()?;
    let done = if on {
        fs::write(marker(uid), b"")
            .and_then(|()| fs::set_permissions(marker(uid), fs::Permissions::from_mode(0o644)))
    } else {
        match fs::remove_file(marker(uid)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    };
    done.map_err(|e| format!("cannot switch: {e}"))
}

/// The interfaces that carry one of `marked` now. A VPN that runs on another
/// interface is left out: its mark would open that one.
async fn interfaces(conn: &Connection, marked: &[String]) -> Vec<String> {
    let mut names = Vec::new();
    if marked.is_empty() {
        return names;
    }
    let Some(manager) = dbus::get_all(conn, NM, NM_PATH, NM).await else {
        return names;
    };
    let active: Vec<OwnedObjectPath> = get(&manager, "ActiveConnections").unwrap_or_default();
    for path in active {
        let kind = "org.freedesktop.NetworkManager.Connection.Active";
        let Some(active) = dbus::get_all(conn, NM, path.as_str(), kind).await else {
            continue;
        };
        let uuid: String = get(&active, "Uuid").unwrap_or_default();
        // 2 is activated.
        if !marked.contains(&uuid)
            || get::<u32>(&active, "State") != Some(2)
            || get::<bool>(&active, "Vpn") == Some(true)
        {
            continue;
        }
        let devices: Vec<OwnedObjectPath> = get(&active, "Devices").unwrap_or_default();
        for device in devices {
            let kind = "org.freedesktop.NetworkManager.Device";
            let Some(device) = dbus::get_all(conn, NM, device.as_str(), kind).await else {
                continue;
            };
            let name = get::<String>(&device, "IpInterface")
                .filter(|n| !n.is_empty())
                .or_else(|| get(&device, "Interface"));
            names.extend(name);
        }
    }
    names.sort();
    names.dedup();
    names
}

/// Make the firewall match who holds the port and which networks are private.
pub async fn sync(conn: &Connection, open: &mut Open) {
    let marked: Vec<String> = open
        .who
        .iter()
        .filter(|(_, uid)| is_on(*uid))
        .filter_map(|(_, uid)| read(*uid))
        .flat_map(|r| r.private)
        .collect();
    let names = interfaces(conn, &marked).await;
    let wanted = rules(names.iter().map(String::as_str));
    if wanted == open.loaded && !open.stale {
        return;
    }
    match super::firewall::load_tagged(TAG, &wanted) {
        Ok(()) => {
            open.loaded = wanted;
            open.stale = false;
        }
        Err(e) => {
            open.stale = true;
            eprintln!("nexus-system-helper: {e}");
        }
    }
}
