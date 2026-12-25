//! Screens and speakers that can be cast to. The looking is `nexus-castd`'s
//! (docs/casting.md); it looks only while this page or the Cast panel is open.

use super::{Fx, Msg, State as Shared};
use crate::rows::{Group, Row, group};
use zbus::{MatchRule, blocking, message::Type};

const NAME: &str = "org.nexusos.Cast1";
const PATH: &str = "/org/nexusos/Cast1";
const PROGRAM: &str = "/usr/libexec/nexus-castd";

/// (id, name, kind), and a note about what cannot be reached.
pub type Seen = Result<(Vec<(String, String, String)>, String), String>;

#[derive(Default)]
pub struct State {
    /// Held while the page is open: castd stops looking when it is gone.
    conn: Option<blocking::Connection>,
    seen: Option<Seen>,
}

fn list(conn: &blocking::Connection) -> Seen {
    conn.call_method(Some(NAME), PATH, Some(NAME), "List", &())
        .and_then(|r| r.body().deserialize())
        .map_err(|e| e.to_string())
}

fn follow(conn: &blocking::Connection, tx: &async_channel::Sender<Msg>) -> Result<(), String> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .path(PATH)
        .and_then(|r| r.interface(NAME))
        .and_then(|r| r.member("Changed"))
        .map_err(|e| e.to_string())?
        .build();
    let signals = blocking::MessageIterator::for_match_rule(rule, conn, Some(16))
        .map_err(|e| e.to_string())?;
    conn.call_method(Some(NAME), PATH, Some(NAME), "Open", &())
        .map_err(|e| e.to_string())?;
    let say = |seen: Seen| tx.send_blocking(Msg::Casting(seen)).is_ok();
    if !say(list(conn)) {
        return Ok(());
    }
    for message in signals {
        if message.is_err() || !say(list(conn)) {
            break;
        }
    }
    Ok(())
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
    if s.casting.conn.is_some() || !std::path::Path::new(PROGRAM).exists() {
        return;
    }
    let conn = match blocking::Connection::session() {
        Ok(conn) => conn,
        Err(e) => {
            s.casting.seen = Some(Err(e.to_string()));
            return;
        }
    };
    s.casting.conn = Some(conn.clone());
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        if let Err(e) = follow(&conn, &tx) {
            let _ = tx.send_blocking(Msg::Casting(Err(e)));
        }
    });
    fx.task(iced::Task::run(rx, |m| m));
}

pub fn leave(s: &mut Shared) {
    if let Some(conn) = s.casting.conn.take() {
        let _ = conn.close();
    }
    s.casting.seen = None;
}

pub fn update(s: &mut Shared, seen: Seen) {
    // An answer that was on its way when the page was left.
    if s.casting.conn.is_some() {
        s.casting.seen = Some(seen);
    }
}

/// What can be done with a device of this kind.
fn can(kind: &str) -> &'static str {
    match kind {
        "chromecast" | "miracast" => "Screen, films, music and photos",
        "speaker" | "airplay" => "All sound",
        _ => "Films, music and photos",
    }
}

fn rows(installed: bool, seen: Option<&Seen>) -> Vec<Group> {
    let how = Row::info("cast-how", "To cast", "Press Win+K")
        .help("Or use the Cast tile in quick settings. For one file: right-click it in Files.");
    let mut found = Vec::new();
    match seen {
        _ if !installed => found.push(Row::info("cast-devices", "Casting", "Not installed")),
        None => found.push(Row::info("cast-devices", "Looking", "\u{2026}")),
        Some(Err(e)) => {
            found.push(Row::info("cast-devices", "Casting could not start", "").help(e.clone()));
        }
        Some(Ok((devices, note))) => {
            for (id, name, kind) in devices {
                found.push(Row::info(format!("cast:{id}"), name, can(kind)));
            }
            if devices.is_empty() {
                found.push(Row::info("cast-devices", "No devices found yet", "").help(
                    "The device must be on and on the same network. Chromecast, Google TV \
                     and DLNA televisions work. Televisions that only have Miracast are not \
                     supported yet.",
                ));
            }
            if !note.is_empty() {
                found.push(Row::info("cast-note", "Note", "").help(note.clone()));
            }
        }
    }
    vec![group("Devices nearby", found), group("Casting", vec![how])]
}

pub fn groups(s: &Shared) -> Vec<Group> {
    rows(
        std::path::Path::new(PROGRAM).exists(),
        s.casting.seen.as_ref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_list_and_a_failure_say_why() {
        let words = |g: Vec<Group>| format!("{:?}", g[0].rows[0].help);
        let none: Seen = Ok((Vec::new(), String::new()));
        assert!(words(rows(true, Some(&none))).contains("Miracast"));
        let failed: Seen = Err("Connection timed out".into());
        assert!(words(rows(true, Some(&failed))).contains("timed out"));
    }
}
