//! What logind tells us: the computer is about to sleep, or somebody asked for
//! the session to be locked. Its `Unlock` request is not listened to: only the
//! lock program can end a lock.

use crate::state::Nexus;
use smithay::reexports::calloop::channel::{self, Sender};
use std::{sync::mpsc, time::Duration};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{OwnedFd, OwnedObjectPath},
};

const NAME: &str = "org.freedesktop.login1";
/// logind allows delays of 5 s by default.
const SHOW_LIMIT: Duration = Duration::from_secs(4);

enum Ask {
    Lock,
    Sleep(mpsc::Sender<()>),
}

pub fn watch(state: &mut Nexus) {
    let (send, receive) = channel::channel();
    let inserted = state
        .handle
        .insert_source(receive, |event, _, state: &mut Nexus| match event {
            channel::Event::Msg(Ask::Lock) => state.lock_now(),
            channel::Event::Msg(Ask::Sleep(shown)) => state.lock_for_sleep(shown),
            channel::Event::Closed => {}
        });
    if let Err(err) = inserted {
        tracing::error!("cannot listen to logind: {err}");
        return;
    }
    let sleeps = send.clone();
    std::thread::spawn(move || {
        if let Err(err) = before_sleep(sleeps) {
            tracing::warn!("the screen will not lock before sleep: {err}");
        }
    });
    std::thread::spawn(move || {
        if let Err(err) = lock_requests(send) {
            tracing::warn!("lock requests from logind are not heard: {err}");
        }
    });
}

fn manager(connection: &Connection) -> zbus::Result<Proxy<'static>> {
    Proxy::new(
        connection,
        NAME,
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
}

/// Holds sleep back until every screen shows the lock.
fn before_sleep(send: Sender<Ask>) -> zbus::Result<()> {
    let connection = Connection::system()?;
    let manager = manager(&connection)?;
    let signals = manager.receive_signal("PrepareForSleep")?;
    let hold = || -> zbus::Result<OwnedFd> {
        manager
            .call_method(
                "Inhibit",
                &("sleep", "NexusOS", "Lock the screen first", "delay"),
            )?
            .body()
            .deserialize()
    };
    let mut held = Some(hold()?);
    for signal in signals {
        if signal.body().deserialize::<bool>()? {
            let (shown, wait) = mpsc::channel();
            if send.send(Ask::Sleep(shown)).is_err() {
                break;
            }
            if wait.recv_timeout(SHOW_LIMIT).is_err() {
                tracing::warn!("sleeping before every screen showed the lock picture");
            }
            held = None;
        } else if held.is_none() {
            held = Some(hold()?);
        }
    }
    drop(held);
    Ok(())
}

fn lock_requests(send: Sender<Ask>) -> zbus::Result<()> {
    let connection = Connection::system()?;
    let manager = manager(&connection)?;
    let path: OwnedObjectPath = match std::env::var("XDG_SESSION_ID") {
        Ok(id) => manager.call_method("GetSession", &(id,))?,
        Err(_) => manager.call_method("GetSessionByPID", &(std::process::id(),))?,
    }
    .body()
    .deserialize()?;
    let session = Proxy::new(&connection, NAME, path, "org.freedesktop.login1.Session")?;
    for _ in session.receive_signal("Lock")? {
        if send.send(Ask::Lock).is_err() {
            break;
        }
    }
    Ok(())
}
