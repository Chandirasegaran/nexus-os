//! Background playback desktop notification with Open and Stop actions.

use crate::player::{self, Cmd};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use zbus::zvariant::Value;

const NOTES: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

static ACTIVE_ID: AtomicU32 = AtomicU32::new(0);

/// Show a notification that music keeps playing, offering Open and Stop actions.
pub fn background(title: &str, artist: &str) {
    let title = title.to_owned();
    let artist = artist.to_owned();
    std::thread::spawn(move || {
        let Ok(conn) = zbus::blocking::Connection::session() else {
            return;
        };
        let rule = match zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(NOTES)
        {
            Ok(b) => b.build(),
            Err(_) => return,
        };
        let messages = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, None).ok();
        let body = if artist.is_empty() {
            title
        } else {
            format!("{title} — {artist}")
        };
        let hints: HashMap<&str, Value<'_>> =
            [("desktop-entry", "org.nexusos.Music".into())]
                .into_iter()
                .collect();
        let prev = ACTIVE_ID.load(Ordering::Relaxed);
        let reply = conn.call_method(
            Some(NOTES),
            PATH,
            Some(NOTES),
            "Notify",
            &(
                "Music",
                prev,
                "org.nexusos.Music",
                "Playing in the background",
                body,
                vec!["open", "Open Music", "stop", "Stop playing"],
                hints,
                -1i32,
            ),
        );
        let Ok(msg) = reply else {
            return;
        };
        let Ok(id) = msg.body().deserialize::<u32>() else {
            return;
        };
        ACTIVE_ID.store(id, Ordering::Relaxed);
        let Some(messages) = messages else {
            return;
        };
        for message in messages.flatten() {
            let header = message.header();
            match header.member().map(|m| m.as_str()) {
                Some("ActionInvoked") => {
                    if let Ok((got, action)) = message.body().deserialize::<(u32, String)>()
                        && got == id
                    {
                        if action == "stop" {
                            player::send(Cmd::Stop);
                            break;
                        }
                        if action == "open" {
                            nexus_app::open(Vec::new());
                            break;
                        }
                    }
                }
                Some("NotificationClosed") => {
                    if let Ok((got, reason)) = message.body().deserialize::<(u32, u32)>()
                        && got == id
                        && reason != 1
                    {
                        break;
                    }
                }
                _ => {}
            }
        }
    });
}

/// Close the background playback notification if one is showing.
pub fn dismiss() {
    let id = ACTIVE_ID.swap(0, Ordering::Relaxed);
    if id == 0 {
        return;
    }
    std::thread::spawn(move || {
        let Ok(conn) = zbus::blocking::Connection::session() else {
            return;
        };
        // Best-effort close: if the notification already timed out, D-Bus ignores it.
        let _ = conn.call_method(Some(NOTES), PATH, Some(NOTES), "CloseNotification", &(id,));
    });
}
