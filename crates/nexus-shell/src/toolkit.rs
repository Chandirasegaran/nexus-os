//! Dark mode and the fonts for programs that do not ask the portal: GTK 3 and
//! GTK 4 read GSettings on Wayland, and `settings.ini` for the dark variant.
//!
//! A value the user set by hand is left alone until they change the same thing
//! in Settings: what we wrote last is remembered, and a key is written only
//! when our own choice changes, or when nobody has ever set it.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

const SCHEMA: &str = "org.gnome.desktop.interface";

fn wanted() -> Vec<(&'static str, String)> {
    let loaded = nexus_config::load();
    let a = loaded.settings.appearance;
    let cursor = loaded
        .table
        .get("pointer")
        .and_then(|p| p.get("size"))
        .and_then(|s| s.as_integer())
        .unwrap_or(24);
    let text = |s: &str| format!("'{s}'");
    vec![
        (
            "color-scheme",
            text(if a.dark { "prefer-dark" } else { "default" }),
        ),
        (
            "gtk-theme",
            text(if a.dark { "Adwaita-dark" } else { "Adwaita" }),
        ),
        ("icon-theme", text("Adwaita")),
        ("font-name", text("Hanken Grotesk 11")),
        ("text-scaling-factor", format!("{:?}", a.text_factor())),
        ("cursor-size", cursor.to_string()),
        ("enable-animations", (!a.reduce_motion).to_string()),
    ]
}

/// Whether to write `want`, given what we wrote last, and whether the key
/// still has the value it came with.
fn due(want: &str, last: Option<&str>, untouched: impl FnOnce() -> bool) -> bool {
    match last {
        Some(last) => last != want,
        None => untouched(),
    }
}

fn get(key: &str, defaults: bool) -> Option<String> {
    let mut command = Command::new("gsettings");
    if defaults {
        // Reads the schema's own value, past anything the user set.
        command.env("GSETTINGS_BACKEND", "memory");
    }
    let out = command.args(["get", SCHEMA, key]).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// `old` with `gtk-application-prefer-dark-theme` set, everything else kept.
fn with_dark(old: &str, dark: bool) -> String {
    const KEY: &str = "gtk-application-prefer-dark-theme";
    let line = format!("{KEY}={}", u8::from(dark));
    let mut lines: Vec<&str> = old.lines().collect();
    if let Some(l) = lines
        .iter_mut()
        .find(|l| l.split('=').next().is_some_and(|k| k.trim() == KEY))
    {
        *l = &line;
    } else if let Some(at) = lines.iter().position(|l| l.trim() == "[Settings]") {
        lines.insert(at + 1, &line);
    } else {
        lines.push("[Settings]");
        lines.push(&line);
    }
    lines.join("\n") + "\n"
}

fn value_of<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim())
}

fn ini(config: &Path, version: &str, dark: bool, written: &mut BTreeMap<String, String>) {
    let path = config.join(version).join("settings.ini");
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let want = u8::from(dark).to_string();
    let record = format!("{version}/dark");
    let untouched = || value_of(&old, "gtk-application-prefer-dark-theme").is_none();
    if !due(&want, written.get(&record).map(String::as_str), untouched) {
        return;
    }
    let done = nexus_config::write_atomic(&path, with_dark(&old, dark).as_bytes());
    match done {
        Ok(()) => {
            written.insert(record, want);
        }
        Err(e) => eprintln!("nexus-shell: {}: {e}", path.display()),
    }
}

fn sync() {
    let Some(record) = nexus_config::data_dir().map(|d| d.join("toolkit.json")) else {
        return;
    };
    let mut written: BTreeMap<String, String> = std::fs::read_to_string(&record)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let before = written.clone();
    let dark = nexus_config::load().settings.appearance.dark;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")));
    if let Some(config) = config {
        ini(&config, "gtk-3.0", dark, &mut written);
        ini(&config, "gtk-4.0", dark, &mut written);
    }
    for (key, want) in wanted() {
        let untouched = || get(key, false).is_some_and(|now| Some(now) == get(key, true));
        if !due(&want, written.get(key).map(String::as_str), untouched) {
            continue;
        }
        let done = Command::new("gsettings")
            .args(["set", SCHEMA, key, &want])
            .status();
        if done.is_ok_and(|s| s.success()) {
            written.insert(key.to_owned(), want);
        }
    }
    // The other toolkits keep a list of recent files too.
    let keep = nexus_config::load()
        .settings
        .privacy
        .keep_recent
        .to_string();
    let key = "remember-recent-files";
    if written.get(key).map_or(keep == "false", |was| *was != keep) {
        let done = Command::new("gsettings")
            .args(["set", "org.gnome.desktop.privacy", key, &keep])
            .status();
        if done.is_ok_and(|s| s.success()) {
            written.insert(key.to_owned(), keep);
        }
    }
    if written != before
        && let Ok(text) = serde_json::to_string(&written)
    {
        let _ = nexus_config::write_atomic(&record, text.as_bytes());
    }
}

/// Bring the other toolkits up to date, away from the drawing thread.
pub fn follow() {
    static ONE: Mutex<()> = Mutex::new(());
    std::thread::spawn(|| {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        sync();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_own_values_stay() {
        assert!(due("1", None, || true));
        assert!(!due("1", None, || false));
        assert!(!due("1", Some("1"), || true), "nothing changed here");
        assert!(due("0", Some("1"), || false), "changed in Settings");
        assert!(wanted().iter().any(|(k, _)| *k == "icon-theme"));
        assert_eq!(
            with_dark("[Settings]\ngtk-font-name=X 9\n", true),
            "[Settings]\ngtk-application-prefer-dark-theme=1\ngtk-font-name=X 9\n"
        );
        assert_eq!(
            with_dark("", false),
            "[Settings]\ngtk-application-prefer-dark-theme=0\n"
        );
        assert_eq!(
            with_dark("[Settings]\ngtk-application-prefer-dark-theme=1\n", false),
            "[Settings]\ngtk-application-prefer-dark-theme=0\n"
        );
    }
}
