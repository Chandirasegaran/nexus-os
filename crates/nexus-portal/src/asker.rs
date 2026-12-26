//! Which program is asking. The frontend gives an app id only for sandboxed
//! programs; for the rest, the request's path names the caller's bus
//! connection, and the bus knows its process.

use nexus_launcher::{app_of, data_dirs};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Asker {
    pub pid: u32,
    pub app_id: String,
    pub name: String,
}

/// `…/request/1_42/token` or `…/session/1_42/token` to `:1.42`.
pub fn sender_of(path: &str) -> Option<String> {
    let mut parts = path
        .strip_prefix("/org/freedesktop/portal/desktop/")?
        .split('/');
    let kind = parts.next()?;
    let sender = parts.next()?;
    let ok = matches!(kind, "request" | "session")
        && !sender.is_empty()
        && sender.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    ok.then(|| format!(":{}", sender.replace('_', ".")))
}

pub async fn identify(bus: &zbus::Connection, app_id: &str, path: &str) -> Asker {
    let pid = match sender_of(path) {
        Some(sender) => bus
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetConnectionUnixProcessID",
                &sender,
            )
            .await
            .ok()
            .and_then(|m| m.body().deserialize::<u32>().ok())
            .unwrap_or(0),
        None => 0,
    };
    named(pid, app_id)
}

/// A name a person knows for the program with this app id or process.
pub fn named(pid: u32, app_id: &str) -> Asker {
    let program = (pid != 0)
        .then(|| std::fs::read_link(format!("/proc/{pid}/exe")).ok())
        .flatten()
        .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .map(|p| p.trim_end_matches(" (deleted)").to_owned())
        // Ours, with no window and so no entry of its own.
        .map(|p| if p == "nexus-castd" { "Casting".into() } else { p });
    let dirs = data_dirs();
    let found = app_of(&dirs, app_id).or_else(|| app_of(&dirs, program.as_deref()?));
    match found {
        Some((id, entry)) => Asker {
            pid,
            app_id: id,
            name: entry.name,
        },
        None => Asker {
            pid,
            app_id: app_id.to_owned(),
            name: program.unwrap_or_else(|| {
                if app_id.is_empty() {
                    "A program".into()
                } else {
                    app_id.to_owned()
                }
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caller_is_read_from_the_path() {
        assert_eq!(
            sender_of("/org/freedesktop/portal/desktop/request/1_42/t1").as_deref(),
            Some(":1.42")
        );
        assert_eq!(
            sender_of("/org/freedesktop/portal/desktop/session/1_7/a").as_deref(),
            Some(":1.7")
        );
        assert_eq!(
            sender_of("/org/freedesktop/portal/desktop/request/x/t"),
            None
        );
        assert_eq!(sender_of("/elsewhere"), None);
    }
}
