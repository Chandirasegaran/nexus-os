//! `nexus-disks`: run by a timer in the session. It looks once, says what is
//! due and ends; it stays only while its notice is up, so that the button
//! works, and looks again every half hour while it does.
#![forbid(unsafe_code)]

use async_io::{Timer, block_on};
use futures_lite::{FutureExt as _, StreamExt as _};
use nexus_disks::{
    health::{self, Drive, Objects},
    said::{Notice, Open, Said},
    space,
};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};
use zbus::{Connection, Proxy, zvariant::Value};

const APP: &str = "NexusOS Disks";
const AGAIN: Duration = Duration::from_secs(30 * 60);

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

fn said_file() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".local/state"))
        .join("nexus/disks-said.json")
}

fn load() -> Said {
    fs::read(said_file())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Whole or not at all. On a full disk it may fail, and is then said again.
fn save(said: &Said) {
    let path = said_file();
    let new = path.with_extension("new");
    let saved = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| Ok(serde_json::to_vec(said)?))
        .and_then(|b| fs::write(&new, b))
        .and_then(|()| fs::rename(&new, &path));
    if let Err(e) = saved {
        eprintln!("nexus-disks: {}: {e}", path.display());
    }
}

/// Tests give their own, as if the computer had been restarted.
fn boot_id() -> String {
    std::env::var("NEXUS_DISKS_BOOT_ID").unwrap_or_else(|_| {
        fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .unwrap_or_default()
            .trim()
            .to_owned()
    })
}

/// The live system and the installer: nothing there is the person's yet.
fn live(cmdline: &str) -> bool {
    cmdline.split_whitespace().any(|w| w == "boot=live")
}

async fn drives() -> Vec<Drive> {
    let objects = async {
        let system = Connection::system().await?;
        let manager = Proxy::new(
            &system,
            "org.freedesktop.UDisks2",
            "/org/freedesktop/UDisks2",
            "org.freedesktop.DBus.ObjectManager",
        )
        .await?;
        manager
            .call::<_, _, Objects>("GetManagedObjects", &())
            .await
    };
    match objects.await {
        Ok(o) => health::drives(&o),
        Err(e) => {
            eprintln!("nexus-disks: UDisks2: {e}");
            Vec::new()
        }
    }
}

/// Do not disturb, a full-screen program or a shared screen, as for updates.
async fn held(session: &Connection) -> bool {
    let clock = chrono::Local::now();
    let minutes = chrono::Timelike::hour(&clock) * 60 + chrono::Timelike::minute(&clock);
    if nexus_config::load().settings.quiet_at(minutes) {
        return true;
    }
    let full = nexus_ipc::Client::connect()
        .and_then(|mut c| c.request(&nexus_ipc::Request::Windows))
        .is_ok_and(|reply| {
            matches!(reply, nexus_ipc::Reply::Windows { windows }
                if windows.iter().any(|w| w.focused && w.state == "fullscreen"))
        });
    if full {
        return true;
    }
    // Asked only of a portal that runs: asking another would start it.
    let portal = "org.freedesktop.impl.portal.desktop.nexus";
    let Ok(bus) = zbus::fdo::DBusProxy::new(session).await else {
        return false;
    };
    let Ok(name) = zbus::names::BusName::try_from(portal) else {
        return false;
    };
    if !bus.name_has_owner(name).await.unwrap_or(false) {
        return false;
    }
    let shares = session
        .call_method(
            Some(portal),
            "/org/nexusos/Portal",
            Some("org.nexusos.Portal"),
            "List",
            &(),
        )
        .await
        .ok()
        .and_then(|m| m.body().deserialize::<String>().ok());
    shares.is_some_and(|s| s.trim() != "[]" && !s.trim().is_empty())
}

async fn send(proxy: &Proxy<'_>, replaces: u32, n: &Notice) -> zbus::Result<u32> {
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("urgency", Value::U8(if n.urgent { 2 } else { 1 }));
    hints.insert("desktop-entry", Value::from("org.nexusos.Files"));
    proxy
        .call(
            "Notify",
            &(
                APP,
                replaces,
                "drive-harddisk",
                n.summary.as_str(),
                n.body.as_str(),
                vec!["default", "Open", "open", n.button],
                hints,
                -1i32,
            ),
        )
        .await
}

fn open(what: &Open) {
    let mut command = match what {
        Open::Disks => {
            let mut c = std::process::Command::new("nexus-files");
            c.arg("--disks");
            c
        }
        Open::Analyzer(folder) => {
            let mut c = std::process::Command::new("baobab");
            c.arg(folder);
            c
        }
        Open::CleanUp => {
            let mut c = std::process::Command::new("nexus-apps");
            c.args(["--page", "updates"]);
            c
        }
    };
    // It goes on when we end: the service has `KillMode=process`.
    match command.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(e) => eprintln!("nexus-disks: {what:?}: {e}"),
    }
}

/// Say what is due. The notices that are up are kept, to answer their buttons.
async fn look(
    session: &Connection,
    proxy: &Proxy<'_>,
    up: &mut HashMap<u32, Notice>,
) -> Result<(), String> {
    let drives = drives().await;
    let rooms = space::rooms(&home());
    let before = load();
    let mut said = before.clone();
    said.settle(&boot_id(), &rooms);
    let mut due = said.due(&drives, &rooms, &home(), false);
    // Asked only when there is something that could wait.
    if due.iter().any(|n| !n.urgent) && held(session).await {
        due = said.due(&drives, &rooms, &home(), true);
    }
    let mut failed = None;
    for notice in due {
        let old = up
            .iter()
            .find(|(_, n)| n.same_thing(&notice))
            .map_or(0, |(id, _)| *id);
        match send(proxy, old, &notice).await {
            Ok(id) => {
                said.record(&notice);
                up.remove(&old);
                up.insert(id, notice);
            }
            // Not recorded: said at the next look.
            Err(e) => failed = Some(e.to_string()),
        }
    }
    if said != before {
        save(&said);
    }
    failed.map_or(Ok(()), Err)
}

async fn run() -> Result<(), String> {
    if live(&fs::read_to_string("/proc/cmdline").unwrap_or_default()) {
        return Ok(());
    }
    let text = |e: zbus::Error| e.to_string();
    let session = Connection::session().await.map_err(text)?;
    let proxy = Proxy::new(
        &session,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await
    .map_err(text)?;
    let mut signals = proxy.receive_all_signals().await.map_err(text)?;
    let again = std::env::var("NEXUS_DISKS_AGAIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(AGAIN, Duration::from_secs);
    let mut up = HashMap::new();
    look(&session, &proxy, &mut up).await?;
    let mut next = Instant::now() + again;
    while !up.is_empty() {
        let signal = async { Some(signals.next().await) };
        let timer = async {
            Timer::at(next).await;
            None
        };
        match signal.or(timer).await {
            None => {
                if let Err(e) = look(&session, &proxy, &mut up).await {
                    eprintln!("nexus-disks: {e}");
                }
                next = Instant::now() + again;
            }
            // The bus is gone.
            Some(None) => break,
            Some(Some(m)) => match m.header().member().map(|m| m.as_str()) {
                Some("ActionInvoked") => {
                    if let Ok((id, _)) = m.body().deserialize::<(u32, String)>()
                        && let Some(notice) = up.remove(&id)
                    {
                        open(&notice.open);
                    }
                }
                // 1: its time ran out; it stays in the list with its button.
                Some("NotificationClosed") => {
                    if let Ok((id, why)) = m.body().deserialize::<(u32, u32)>()
                        && why != 1
                    {
                        up.remove(&id);
                    }
                }
                _ => {}
            },
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match block_on(run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexus-disks: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_live_system_is_left_alone() {
        assert!(super::live("BOOT_IMAGE=/live/vmlinuz boot=live components"));
        assert!(!super::live("BOOT_IMAGE=/vmlinuz root=UUID=x ro quiet"));
    }
}
