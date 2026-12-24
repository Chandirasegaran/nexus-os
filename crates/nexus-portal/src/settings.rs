//! `org.freedesktop.impl.portal.Settings`: dark mode and the accent colour, so
//! that Firefox and GTK programs follow the desktop.

use crate::{PORTAL_PATH, frontend::value};
use std::collections::HashMap;
use zbus::{object_server::SignalEmitter, zvariant::OwnedValue};

const APPEARANCE: &str = "org.freedesktop.appearance";

pub struct Settings;

/// The same choices under the names GTK 4 asks for on Wayland.
const GNOME: &str = "org.gnome.desktop.interface";
const NAMESPACES: [&str; 2] = [APPEARANCE, GNOME];

fn values(namespace: &str) -> HashMap<&'static str, OwnedValue> {
    let loaded = nexus_config::load();
    let a = loaded.settings.appearance;
    let rgb = a.accent_rgb();
    let part = |shift: u32| f64::from((rgb >> shift) & 0xff) / 255.0;
    let cursor = loaded
        .table
        .get("pointer")
        .and_then(|p| p.get("size"))
        .and_then(|s| s.as_integer())
        .and_then(|s| i32::try_from(s).ok())
        .unwrap_or(24);
    let list = match namespace {
        APPEARANCE => vec![
            ("color-scheme", value(if a.dark { 1u32 } else { 2u32 })),
            ("accent-color", value((part(16), part(8), part(0)))),
            ("contrast", value(u32::from(a.contrast))),
        ],
        GNOME => vec![
            (
                "color-scheme",
                value(if a.dark { "prefer-dark" } else { "default" }),
            ),
            (
                "gtk-theme",
                value(if a.dark { "Adwaita-dark" } else { "Adwaita" }),
            ),
            ("icon-theme", value("Adwaita")),
            ("font-name", value("Hanken Grotesk 11")),
            ("text-scaling-factor", value(a.text_factor())),
            ("cursor-size", value(cursor)),
            ("enable-animations", value(!a.reduce_motion)),
        ],
        _ => Vec::new(),
    };
    list.into_iter()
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
        NAMESPACES
            .into_iter()
            .filter(|n| wanted(&namespaces, n))
            .map(|n| (n, values(n)))
            .collect()
    }

    async fn read(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedValue> {
        values(namespace)
            .remove(key)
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
    let mut before = NAMESPACES.map(values);
    let watching = nexus_config::watch(move || {
        let now = NAMESPACES.map(values);
        let Ok(iface) = conn.object_server().interface::<_, Settings>(PORTAL_PATH) else {
            return;
        };
        for ((namespace, now), before) in NAMESPACES.into_iter().zip(&now).zip(&before) {
            for (key, v) in now {
                if before.get(key) != Some(v) {
                    let _ = zbus::block_on(Settings::setting_changed(
                        iface.signal_emitter(),
                        namespace,
                        key,
                        v,
                    ));
                }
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

    #[test]
    fn appearance_and_gnome_keys_present() {
        let app = values(APPEARANCE);
        assert!(app.contains_key("color-scheme"));
        assert!(app.contains_key("accent-color"));
        assert!(app.contains_key("contrast"));
        let gnome = values(GNOME);
        assert!(gnome.contains_key("color-scheme"));
        assert!(gnome.contains_key("gtk-theme"));
        assert!(gnome.contains_key("icon-theme"));
        assert!(gnome.contains_key("font-name"));
    }
}
