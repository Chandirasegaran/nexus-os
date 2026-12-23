//! Requests in progress, and the frontend going away.

use std::{
    collections::HashMap,
    process::Child,
    sync::{Arc, Mutex, PoisonError},
};
use zbus::{ObjectServer, zvariant::ObjectPath};

/// The response codes of the portal interfaces.
pub const OK: u32 = 0;
pub const CANCELLED: u32 = 1;
pub const FAILED: u32 = 2;

pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Only `xdg-desktop-portal` may call the portal interfaces. Anyone on the bus
/// can reach them, and what they take on trust (the app id, "already allowed",
/// restore data) would give a screen away without a question.
pub async fn from_portal(bus: &zbus::Connection, header: &zbus::message::Header<'_>) -> bool {
    let Some(sender) = header.sender() else {
        return false;
    };
    let pid = bus
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixProcessID",
            &sender.as_str(),
        )
        .await
        .ok()
        .and_then(|m| m.body().deserialize::<u32>().ok());
    let ok = pid.is_some_and(is_portal);
    if !ok {
        eprintln!("refused a portal call from {sender}");
    }
    ok
}

fn is_portal(pid: u32) -> bool {
    let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else {
        return false;
    };
    // An upgrade replaces the file under a running program.
    let exe = exe.to_string_lossy();
    let clean = std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|env| {
        !env.split(|&b| b == 0)
            .any(|v| v.starts_with(b"LD_PRELOAD=") || v.starts_with(b"LD_AUDIT="))
    });
    exe.trim_end_matches(" (deleted)") == "/usr/libexec/xdg-desktop-portal" && clean
}

/// The window asking the person, so that `Close` can take it away.
pub type Asking = Arc<Mutex<Option<Child>>>;

/// `org.freedesktop.impl.portal.Request`: lives while a question is open.
pub struct Request {
    pub asking: Asking,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    async fn close(&self) {
        if let Some(child) = lock(&self.asking).as_mut() {
            let _ = child.kill();
        }
    }
}

/// Put a `Request` at `handle` while `work` runs.
pub async fn with_request<T>(
    server: &ObjectServer,
    handle: &ObjectPath<'_>,
    work: impl AsyncFnOnce(Asking) -> T,
) -> T {
    let asking = Asking::default();
    let added = server
        .at(
            handle,
            Request {
                asking: asking.clone(),
            },
        )
        .await
        .unwrap_or(false);
    let out = work(asking).await;
    if added {
        let _ = server.remove::<Request, _>(handle).await;
    }
    out
}

/// Show the chooser window with `question` and wait for the answer.
pub async fn ask(
    asking: &Asking,
    question: &nexus_portal::Question,
) -> Option<nexus_portal::Answer> {
    let json = serde_json::to_string(question).ok()?;
    let asking = asking.clone();
    blocking::unblock(move || {
        use std::{io::Read, process::Stdio};
        let program = std::env::current_exe()
            .ok()?
            .with_file_name("nexus-portal-chooser");
        let mut child = std::process::Command::new(program)
            .arg(json)
            .stdout(Stdio::piped())
            .spawn()
            .inspect_err(|err| eprintln!("cannot show the question: {err}"))
            .ok()?;
        let mut out = child.stdout.take()?;
        *lock(&asking) = Some(child);
        let mut answer = String::new();
        let _ = out.read_to_string(&mut answer);
        let status = lock(&asking).take()?.wait().ok()?;
        status
            .success()
            .then(|| serde_json::from_str(answer.lines().next()?).ok())
            .flatten()
    })
    .await
}

/// Call `gone` whenever `xdg-desktop-portal` leaves the bus.
pub fn watch(
    conn: &zbus::blocking::Connection,
    gone: impl Fn() + Send + 'static,
) -> zbus::Result<()> {
    let dbus = zbus::blocking::fdo::DBusProxy::new(conn)?;
    let changes =
        dbus.receive_name_owner_changed_with_args(&[(0, "org.freedesktop.portal.Desktop")])?;
    std::thread::Builder::new()
        .name("frontend-watch".into())
        .spawn(move || {
            for change in changes {
                if change.args().is_ok_and(|a| a.new_owner().is_none()) {
                    gone();
                }
            }
        })
        .map_err(zbus::Error::from)?;
    Ok(())
}

/// Options by name, as they come.
pub type Options<'a> = HashMap<&'a str, zbus::zvariant::Value<'a>>;
pub type Results = HashMap<&'static str, zbus::zvariant::OwnedValue>;

pub fn option_u32(o: &Options<'_>, key: &str) -> Option<u32> {
    o.get(key).and_then(|v| v.downcast_ref::<u32>().ok())
}

pub fn option_bool(o: &Options<'_>, key: &str) -> bool {
    o.get(key)
        .and_then(|v| v.downcast_ref::<bool>().ok())
        .unwrap_or(false)
}

pub fn option_str(o: &Options<'_>, key: &str) -> Option<String> {
    o.get(key)
        .and_then(|v| v.downcast_ref::<&str>().ok())
        .map(str::to_owned)
}

pub fn value(v: impl Into<zbus::zvariant::Value<'static>>) -> Option<zbus::zvariant::OwnedValue> {
    v.into().try_to_owned().ok()
}
