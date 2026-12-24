use super::{Fx, Msg, State as Shared, system};
use crate::rows::{Group, Row, Value, group};
use iced::Task;
use nexus_system::{
    Update,
    privacy::{self as switches, Device},
};
use std::{collections::HashMap, path::Path};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedValue;

/// Where `xdg-desktop-portal` keeps what each app may do: table and id.
const STORES: [(&str, &str, &str, &str); 3] = [
    ("camera", "devices", "camera", "Camera"),
    ("microphone", "devices", "microphone", "Microphone"),
    ("location", "location", "location", "Location"),
];

#[derive(Debug, Clone, Default)]
pub struct Privacy {
    /// Per entry of `STORES`: each app and whether it may.
    pub apps: Vec<Vec<(String, bool)>>,
    pub firewall: Option<bool>,
    pub encrypted: Option<bool>,
    /// `None` on a computer that does not start with UEFI.
    pub secure_boot: Option<bool>,
    /// What the lock screen may show.
    pub lock: nexus_config::LockScreen,
}

/// The lock screen's switches: the row, the key in `[lock]`, the words.
const LOCK: [(&str, &str, &str); 4] = [
    ("lock-weather", "weather", "Weather"),
    ("lock-music", "music", "Music that plays"),
    ("lock-notices", "notices", "Number of notifications"),
    ("lock-notice-text", "notice_text", "What notifications say"),
];

fn shown(lock: &nexus_config::LockScreen, key: &str) -> bool {
    match key {
        "weather" => lock.weather,
        "music" => lock.music,
        "notices" => lock.notices,
        _ => lock.notice_text,
    }
}

fn store(c: &Connection) -> zbus::Result<Proxy<'_>> {
    Proxy::new(
        c,
        "org.freedesktop.impl.portal.PermissionStore",
        "/org/freedesktop/impl/portal/PermissionStore",
        "org.freedesktop.impl.portal.PermissionStore",
    )
}

fn allowed(table: &str, words: &[String]) -> bool {
    let first = words.first().map_or("", String::as_str);
    if table == "location" {
        first != "NONE"
    } else {
        first != "no"
    }
}

fn apps(c: &Connection, table: &str, id: &str) -> Vec<(String, bool)> {
    let answer: zbus::Result<(HashMap<String, Vec<String>>, OwnedValue)> =
        store(c).and_then(|p| p.call("Lookup", &(table, id)));
    let mut apps: Vec<(String, bool)> = answer
        .map(|(map, _)| {
            map.iter()
                .filter(|(app, _)| !app.is_empty())
                .map(|(app, words)| (app.clone(), allowed(table, words)))
                .collect()
        })
        .unwrap_or_default();
    apps.sort();
    apps
}

/// Whether the file system at `/` lies on an encrypted volume.
fn encrypted() -> Option<bool> {
    let mounts = std::fs::read_to_string("/proc/self/mounts").ok()?;
    let device = mounts
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            Some((f.next()?, f.next()?))
        })
        .find(|(_, at)| *at == "/")?
        .0;
    let real = std::fs::canonicalize(device).ok()?;
    let name = real.file_name()?.to_str()?;
    let uuid = std::fs::read_to_string(format!("/sys/class/block/{name}/dm/uuid"));
    Some(uuid.is_ok_and(|u| u.starts_with("CRYPT-")))
}

fn secure_boot(firmware: &Path) -> Option<bool> {
    if !firmware.join("efi").is_dir() {
        return None;
    }
    let var = firmware.join("efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c");
    // Four bytes of attributes, then the value.
    Some(std::fs::read(var).is_ok_and(|b| b.get(4) == Some(&1)))
}

fn read() -> Privacy {
    let session = Connection::session();
    let listed = STORES
        .iter()
        .map(|(_, table, id, _)| match &session {
            Ok(c) => apps(c, table, id),
            Err(_) => Vec::new(),
        })
        .collect();
    let firewall = system::bus().ok().and_then(|c| {
        let systemd = Proxy::new(
            &c,
            "org.freedesktop.systemd1",
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        )
        .ok()?;
        let path: zbus::zvariant::OwnedObjectPath =
            systemd.call("LoadUnit", &("nftables.service",)).ok()?;
        let unit = Proxy::new(
            &c,
            "org.freedesktop.systemd1",
            path,
            "org.freedesktop.systemd1.Unit",
        )
        .ok()?;
        let state: String = unit.get_property("ActiveState").ok()?;
        Some(state == "active")
    });
    Privacy {
        lock: nexus_config::LockScreen::of(&nexus_config::load().table),
        apps: listed,
        firewall,
        encrypted: encrypted(),
        secure_boot: secure_boot(Path::new("/sys/firmware")),
    }
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
    fx.task(system::later(|| Msg::Privacy(Box::new(read()), None)));
    s.switches.get_or_insert_with(|| {
        let handle = switches::start();
        fx.task(Task::run(handle.updates(), Msg::Switches));
        handle
    });
}

pub fn switched(update: Update<switches::State, switches::Event>, fx: &mut Fx) {
    if let Update::Event(switches::Event::Failed { message }) = update {
        fx.say(message);
    }
}

/// The off switches: the row, the store's row it goes before, the device.
const SWITCHES: [(&str, &str, Device); 3] = [
    ("camera-allowed", "camera", Device::Camera),
    ("microphone-allowed", "microphone", Device::Microphone),
    ("location-allowed", "location", Device::Location),
];

/// The switch of one device, on while it may be used.
fn switch(s: &Shared, entry: &str) -> Option<Row> {
    let state = s.switches.as_ref()?.state();
    if !state.available {
        return None;
    }
    let (id, _, device) = SWITCHES.iter().find(|x| x.1 == entry)?;
    let (name, off) = match device {
        Device::Camera => ("Camera", state.camera_off),
        Device::Microphone => ("Microphone", state.microphone_off),
        Device::Location => ("Location", state.location_off),
    };
    Some(Row::toggle(*id, name, !off).help("Off means off for every app."))
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let recent = group(
        "Recently used",
        vec![
            Row::toggle(
                "recent-keep",
                "Keep recently used files and programs",
                s.settings().privacy.keep_recent,
            ),
            Row::button("recent-clear", "Clear the list", "Clear"),
        ],
    );
    let Some(p) = &s.privacy else {
        return vec![recent];
    };
    let mut out = vec![recent];
    for (i, (entry, _, _, title)) in STORES.iter().enumerate() {
        let apps = p.apps.get(i).cloned().unwrap_or_default();
        let mut rows = if apps.is_empty() {
            vec![Row::info(*entry, "Apps", "No app has asked")]
        } else {
            apps.iter()
                .enumerate()
                .map(|(n, (app, on))| {
                    let id = if n == 0 {
                        (*entry).to_owned()
                    } else {
                        format!("{entry}:{app}")
                    };
                    Row::new(id, app.clone(), crate::rows::Control::Toggle(*on))
                })
                .collect()
        };
        if let Some(row) = switch(s, entry) {
            rows.insert(0, row);
        }
        out.push(group(*title, rows));
    }
    out.push(group(
        "On the lock screen",
        LOCK.iter()
            .map(|(id, key, name)| Row::toggle(*id, *name, shown(&p.lock, key)))
            .collect(),
    ));
    out.push(group(
        "Screen",
        vec![Row::info(
            "screen-share",
            "Screen sharing",
            "Asked every time; the top bar shows while it runs",
        )],
    ));
    let mut security = Vec::new();
    if let Some(on) = p.firewall {
        security.push(Row::info(
            "firewall",
            "Firewall",
            if on { "On" } else { "Off" },
        ));
    }
    if let Some(on) = p.encrypted {
        security.push(Row::info(
            "encryption",
            "Disk encryption",
            if on { "On" } else { "Off" },
        ));
    }
    security.push(Row::info(
        "secure-boot",
        "Secure Boot",
        match p.secure_boot {
            Some(true) => "On",
            Some(false) => "Off",
            None => "This computer does not start with UEFI",
        },
    ));
    out.push(group("Security", security));
    out
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    if let Some((_, key, _)) = LOCK.iter().find(|row| row.0 == id) {
        if value == Value::Flip
            && let Some(p) = &s.privacy
        {
            let (key, on) = (*key, !shown(&p.lock, key));
            fx.task(system::later(move || {
                let done = nexus_config::LockScreen::keep(key, on);
                Msg::Privacy(Box::new(read()), done.err().map(|e| e.to_string()))
            }));
        }
        return;
    }
    match id {
        "recent-keep" => return s.save(fx, |set| set.privacy.keep_recent ^= true),
        "recent-clear" => {
            match nexus_config::used::clear() {
                Ok(()) => fx.say("The list is empty"),
                Err(e) => fx.say(format!("Not cleared: {e}")),
            }
            return;
        }
        _ => {}
    }
    if let Some((_, _, device)) = SWITCHES.iter().find(|x| x.0 == id) {
        if value == Value::Flip
            && let Some(h) = &s.switches
        {
            let state = h.state();
            let off = !match device {
                Device::Camera => state.camera_off,
                Device::Microphone => state.microphone_off,
                Device::Location => state.location_off,
            };
            h.send(switches::Command::Set {
                device: *device,
                off,
            });
        }
        return;
    }
    let (entry, app) = match id.split_once(':') {
        Some((e, a)) => (e, Some(a.to_owned())),
        None => (id, None),
    };
    let Some(i) = STORES.iter().position(|x| x.0 == entry) else {
        return;
    };
    let Some(p) = &s.privacy else {
        return;
    };
    let apps = p.apps.get(i).cloned().unwrap_or_default();
    let found = match &app {
        Some(a) => apps.iter().find(|x| x.0 == *a),
        None => apps.first(),
    };
    let Some((app, on)) = found.cloned() else {
        return;
    };
    if value != Value::Flip {
        return;
    }
    let (_, table, key, _) = STORES[i];
    let words: Vec<&str> = match (table, on) {
        ("location", true) => vec!["NONE", "0"],
        ("location", false) => vec!["EXACT", "0"],
        (_, true) => vec!["no"],
        (_, false) => vec!["yes"],
    };
    fx.task(system::later(move || {
        let done = Connection::session().and_then(|c| {
            store(&c)?.call::<_, _, ()>("SetPermission", &(table, true, key, app.as_str(), words))
        });
        Msg::Privacy(Box::new(read()), done.err().map(|e| system::why(&e)))
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_are_read_as_the_portal_writes_them() {
        let w = |s: &str| vec![s.to_owned()];
        assert!(allowed("devices", &w("yes")) && !allowed("devices", &w("no")));
        assert!(allowed("location", &w("EXACT")) && !allowed("location", &w("NONE")));
        assert_eq!(secure_boot(Path::new("/nonexistent")), None);
    }
}
