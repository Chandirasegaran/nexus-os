//! Screen shares, as our portal says them.

use super::{Action, Hub, Kind, Use};
use crate::{SHARES_INTERFACE, SHARES_NAME, SHARES_PATH, Share, capture::Result};
use std::sync::Arc;
use zbus::blocking::{Connection, MessageIterator, fdo::DBusProxy};

fn uses(json: &str) -> Vec<Use> {
    let shares: Vec<Share> = serde_json::from_str(json).unwrap_or_default();
    shares
        .into_iter()
        .map(|s| {
            let mut actions = vec![Action::StopSharing { share: s.id }];
            if s.pid > 1 {
                actions.push(Action::Close { pid: s.pid });
            }
            Use {
                kind: Kind::Screen,
                key: format!("share-{}", s.id),
                app_id: s.app_id,
                name: s.name,
                pid: s.pid,
                since: s.since,
                target: s.target,
                muted: false,
                actions,
            }
        })
        .collect()
}

pub fn stop(share: u64) -> Result<()> {
    Connection::session()?.call_method(
        Some(SHARES_NAME),
        SHARES_PATH,
        Some(SHARES_INTERFACE),
        "Stop",
        &share,
    )?;
    Ok(())
}

pub fn run(hub: Arc<Hub>) -> Result<()> {
    let conn = Connection::session()?;
    // One stream for both, so that they are seen in order.
    let changed = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(SHARES_INTERFACE)?
        .member("Changed")?
        .build();
    let owner = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, SHARES_NAME)?
        .build();
    let bus = DBusProxy::new(&conn)?;
    bus.add_match_rule(changed)?;
    bus.add_match_rule(owner)?;
    let messages = MessageIterator::from(&conn);
    // Asking a portal that is not running would start it.
    if bus.name_has_owner(SHARES_NAME.try_into()?)? {
        let reply = conn.call_method(
            Some(SHARES_NAME),
            SHARES_PATH,
            Some(SHARES_INTERFACE),
            "List",
            &(),
        )?;
        hub.set(Kind::Screen, uses(&reply.body().deserialize::<String>()?));
    }
    for message in messages {
        let message = message?;
        let header = message.header();
        match header.member().map(|m| m.as_str()) {
            Some("Changed") => {
                // Only the portal itself may say what is shared.
                let from = bus.get_name_owner(SHARES_NAME.try_into()?).ok();
                if from.as_ref().map(|n| n.as_str()) == header.sender().map(|s| s.as_str()) {
                    hub.set(Kind::Screen, uses(&message.body().deserialize::<String>()?));
                }
            }
            Some("NameOwnerChanged") => {
                let (_, _, new): (String, String, String) = message.body().deserialize()?;
                if new.is_empty() {
                    hub.set(Kind::Screen, Vec::new());
                }
            }
            _ => {}
        }
    }
    Ok(())
}
