//! `nexus-faced`: face unlock. systemd starts it on the first connection, as a
//! user of its own, fenced in by its unit. It takes no arguments.

use nexus_auth::pin::{self, Reply};
use nexus_faced::{
    engine::Limits,
    server::{self, Authority, Passwords, Service},
    store::Store,
    v4l2,
};
use std::{
    collections::HashMap,
    os::{fd::AsFd, unix::net::UnixStream},
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use zbus::zvariant::{Fd, Value};

/// polkit, which shows our password window.
struct Polkit;

impl Authority for Polkit {
    fn allows(&self, peer: &UnixStream, uid: u32, action: &str, gone: &dyn Fn() -> bool) -> bool {
        ask(peer, uid, action, gone).unwrap_or(false)
    }
}

fn ask(peer: &UnixStream, uid: u32, action: &str, gone: &dyn Fn() -> bool) -> Option<bool> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let process = server::peer_pidfd(peer)?;
    let bus = zbus::blocking::Connection::system().ok()?;
    let authority = zbus::blocking::Proxy::new(
        &bus,
        "org.freedesktop.PolicyKit1",
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    )
    .ok()?;
    let id = format!("nexus-faced-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::SeqCst));
    let subject = (
        "unix-process",
        HashMap::from([
            ("pidfd", Value::from(Fd::from(process.as_fd()))),
            ("uid", Value::from(i32::try_from(uid).ok()?)),
        ]),
    );
    let none = HashMap::<&str, &str>::new();
    std::thread::scope(|scope| {
        let asked = scope.spawn(|| {
            // 1: the person may be asked.
            authority.call::<_, _, (bool, bool, HashMap<String, String>)>(
                "CheckAuthorization",
                &(&subject, action, &none, 1u32, id.as_str()),
            )
        });
        let mut cancelled = false;
        while !asked.is_finished() {
            if !cancelled && gone() {
                cancelled = true;
                // Closes the password window.
                let _ = authority.call::<_, _, ()>("CancelCheckAuthorization", &(id.as_str(),));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let (yes, _, _) = asked.join().ok()?.ok()?;
        Some(yes && !gone())
    })
}

/// `nexus-authd`, which sees every use of a password.
struct Authd;

impl Passwords for Authd {
    fn used(&self, name: &str) -> Option<u64> {
        match pin::ask(Path::new(pin::SOCKET), &[b"since", name.as_bytes()]) {
            Ok(Reply::Used(stamp)) => Some(stamp),
            _ => None,
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    nexus_auth::private_memory();
    let listener = server::inherited().ok_or("started without a socket")?;
    let service = Service {
        store: Store("/var/lib/nexus-faced".into()),
        marker: "/run/nexus-faced/camera".into(),
        passwd: "/etc/passwd".into(),
        cameras: Box::new(v4l2::System::default()),
        model: nexus_faced::installed_model(),
        authority: Box::new(Polkit),
        passwords: Box::new(Authd),
        limits: Limits::default(),
        camera: Default::default(),
        records: Default::default(),
        trying: Default::default(),
    };
    // Longer than "Try it now" is good for.
    server::run(service, listener, Some(Duration::from_secs(180)))?;
    Ok(())
}
