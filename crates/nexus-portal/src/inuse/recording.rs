//! The screen recorder of the Snipping Tool: it holds a bus name while it
//! records.

use super::{Action, Hub, Kind, Use, now, program};
use crate::{capture::Result, recorder};
use std::sync::Arc;
use zbus::blocking::{Connection, fdo::DBusProxy};

fn uses(bus: &DBusProxy<'_>) -> Vec<Use> {
    let pid = recorder::NAME
        .try_into()
        .ok()
        .and_then(|n| bus.get_connection_unix_process_id(n).ok());
    // Only our recorder may wear the mark's stop button.
    pid.filter(|p| program(*p).as_deref() == Some("nexus-snip"))
        .map(|pid| Use {
            kind: Kind::Screen,
            key: recorder::KEY.into(),
            app_id: "org.nexusos.Snip".into(),
            name: "Screen recording".into(),
            pid,
            since: now(),
            target: String::new(),
            muted: false,
            actions: vec![Action::StopRecording],
        })
        .into_iter()
        .collect()
}

pub fn run(hub: Arc<Hub>) -> Result<()> {
    let conn = Connection::session()?;
    let bus = DBusProxy::new(&conn)?;
    let changes = bus.receive_name_owner_changed_with_args(&[(0, recorder::NAME)])?;
    hub.put((Kind::Screen, 1), uses(&bus));
    for _ in changes {
        hub.put((Kind::Screen, 1), uses(&bus));
    }
    Ok(())
}
