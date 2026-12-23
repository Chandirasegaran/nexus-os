//! `org.freedesktop.impl.portal.Settings`: dark mode and the accent colour, so
//! that Firefox and GTK programs follow the desktop.

use crate::{PORTAL_PATH, frontend::value};
use std::collections::HashMap;
use zbus::{object_server::SignalEmitter, zvariant::OwnedValue};

const APPEARANCE: &str = "org.freedesktop.appearance";

pub struct Settings;

fn values() -> HashMap<&'static str, OwnedValue> {
    let a = nexus_config::load().settings.appearance;
    let rgb = a.accent_rgb();
    let part = |shift: u32| f64::from((rgb >> shift) & 0xff) / 255.0;
    [
        ("color-scheme", value(if a.dark { 1u32 } else { 2u32 })),
        ("accent-color", value((part(16), part(8), part(0)))),
        ("contrast", value(0u32)),
    ]
    .into_iter()
    .filter_map(|(k, v)| Some((k, v?)))
    .collect()
}

/// Whether `namespace` is one of those asked for; a trailing `*` is a prefix.
fn wanted(asked: &[String], namespace: &str) -> bool {
    asked.is_empty()
        || asked.iter().any(|a| {
            a.is_empty()
                || a == namespace
                || a.strip_suffix('*')
                    .is_some_and(|p| namespace.starts_with(p))
        })
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
impl Settings {
    async fn read_all(
        &self,
        namespaces: Vec<String>,
    ) -> HashMap<&'static str, HashMap<&'static str, OwnedValue>> {
        wanted(&namespaces, APPEARANCE)
            .then(|| (APPEARANCE, values()))
            .into_iter()
            .collect()
    }

    async fn read(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedValue> {
        (namespace == APPEARANCE)
            .then(|| values().remove(key))
            .flatten()
            .ok_or_else(|| zbus::fdo::Error::Failed("no such setting".into()))
    }

    #[zbus(signal)]
    async fn setting_changed(
        emitter: &SignalEmitter<'_>,
        namespace: &str,
        key: &str,
        value: &zbus::zvariant::Value<'_>,
    ) -> zbus::Result<()>;

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }
}

/// Tell listeners what changed whenever the settings file does.
pub fn follow(conn: &zbus::blocking::Connection) {
    let conn = conn.clone();
    let mut before = values();
    let watching = nexus_config::watch(move || {
        let now = values();
        let Ok(iface) = conn.object_server().interface::<_, Settings>(PORTAL_PATH) else {
            return;
        };
        for (key, v) in &now {
            if before.get(key) != Some(v) {
                let _ = zbus::block_on(Settings::setting_changed(
                    iface.signal_emitter(),
                    APPEARANCE,
                    key,
                    v,
                ));
            }
        }
        before = now;
    });
    if let Err(err) = watching {
        eprintln!("settings are not followed: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespaces_match_by_prefix() {
        assert!(wanted(&[], APPEARANCE));
        assert!(wanted(&["org.freedesktop.*".into()], APPEARANCE));
        assert!(!wanted(&["org.gnome.*".into()], APPEARANCE));
    }
}
