//! A cast that is running (`nexus-castd`), so that it can be seen and stopped
//! from the top bar.

use super::{Action, Hub, Kind, Use, now};
use crate::capture::Result;
use std::sync::Arc;
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
};

const NAME: &str = "org.nexusos.Cast1";
const PATH: &str = "/org/nexusos/Cast1";

/// Who runs the daemon now, if anybody: asking must not start it.
fn owner(conn: &Connection) -> Option<String> {
    conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "GetNameOwner",
        &(NAME,),
    )
    .ok()?
    .body()
    .deserialize()
    .ok()
}

fn uses(conn: &Connection) -> Vec<Use> {
    let status: Option<(String, String, String, String)> = owner(conn).and_then(|_| {
        conn.call_method(Some(NAME), PATH, Some(NAME), "Status", &())
            .ok()?
            .body()
            .deserialize()
            .ok()
    });
    status
        .filter(|s| s.0 == "casting")
        .map(|(_, _, device, _)| Use {
            kind: Kind::Screen,
            key: "cast".into(),
            app_id: "org.nexusos.Cast".into(),
            name: "Casting".into(),
            pid: 0,
            since: now(),
            target: device,
            muted: false,
            actions: vec![Action::StopCasting],
        })
        .into_iter()
        .collect()
}

pub fn stop() -> Result<()> {
    Connection::session()?.call_method(Some(NAME), PATH, Some(NAME), "Stop", &())?;
    Ok(())
}

pub fn run(hub: Arc<Hub>) -> Result<()> {
    let conn = Connection::session()?;
    let changed = MatchRule::builder()
        .msg_type(Type::Signal)
        .path(PATH)?
        .interface(NAME)?
        .member("Changed")?
        .build();
    let left = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, NAME)?
        .build();
    // One thread for each of the two signals.
    let other = (hub.clone(), conn.clone());
    let gone = MessageIterator::for_match_rule(left, &conn, None)?;
    std::thread::spawn(move || {
        for _ in gone {
            other.0.put((Kind::Screen, 2), uses(&other.1));
        }
    });
    let signals = MessageIterator::for_match_rule(changed, &conn, Some(32))?;
    // One may be running already, when the desktop was started again.
    hub.put((Kind::Screen, 2), uses(&conn));
    for _ in signals {
        hub.put((Kind::Screen, 2), uses(&conn));
    }
    Ok(())
}
