//! Background playback desktop notification with Open and Stop actions.

use crate::player::{self, Cmd};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use zbus::zvariant::Value;

const NOTES: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

static ACTIVE_ID: AtomicU32 = AtomicU32::new(0);

fn show(conn: &zbus::blocking::Connection, body: &str) -> zbus::Result<u32> {
    let hints: HashMap<&str, Value<'_>> = [("desktop-entry", "org.nexusos.Music".into())]
        .into_iter()
        .collect();
    let reply = conn.call_method(
        Some(NOTES),
        PATH,
        Some(NOTES),
        "Notify",
        &(
            "Music",
            ACTIVE_ID.load(Ordering::Relaxed),
            "org.nexusos.Music",
            "Playing in the background",
            body,
            vec!["open", "Open Music", "stop", "Stop playing"],
            hints,
            -1i32,
        ),
    )?;
    reply.body().deserialize::<u32>()
}

/// Act on the buttons until the notification is gone.
fn follow(messages: zbus::blocking::MessageIterator, id: u32) {
    for message in messages.flatten() {
        let header = message.header();
        match header.member().map(|m| m.as_str()) {
            Some("ActionInvoked") => {
                if let Ok((got, action)) = message.body().deserialize::<(u32, String)>()
                    && got == id
                {
                    if action == "stop" {
                        player::send(Cmd::Stop);
                        return;
                    }
                    if action == "open" {
                        nexus_app::open(Vec::new());
                        return;
                    }
                }
            }
            Some("NotificationClosed") => {
                if let Ok((got, reason)) = message.body().deserialize::<(u32, u32)>()
                    && got == id
                    && reason != 1
                {
                    return;
                }
            }
            _ => {}
        }
    }
}

fn notify(body: &str) -> zbus::Result<()> {
    let conn = zbus::blocking::Connection::session()?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(NOTES)?
        .build();
    // Listening starts before the call, so that no answer is missed.
    let messages = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, None)?;
    let id = show(&conn, body)?;
    ACTIVE_ID.store(id, Ordering::Relaxed);
    follow(messages, id);
    Ok(())
}

/// Show a notification that music keeps playing, offering Open and Stop actions.
pub fn background(title: &str, artist: &str) {
    let body = if artist.is_empty() {
        title.to_owned()
    } else {
        format!("{title} — {artist}")
    };
    std::thread::spawn(move || {
        if let Err(e) = notify(&body) {
            eprintln!("music: no notification: {e}");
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
