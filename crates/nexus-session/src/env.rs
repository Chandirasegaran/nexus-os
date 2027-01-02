//! The environment of everything in the session.

/// What every program in a NexusOS session is told. Values already set by the
/// user or the login system are kept.
pub fn session_environment(
    have: impl Fn(&str) -> Option<String>,
    keyboard_file: &str,
) -> Vec<(String, String)> {
    // These describe this session, whatever the parent said.
    let mut out: Vec<(String, String)> = [
        // Chromium and Electron programs choose where to keep secrets by this
        // name. They do not know ours, so GNOME follows it: they then use the
        // keyring. Ours stays first, for the portals.
        ("XDG_CURRENT_DESKTOP", "NexusOS:GNOME"),
        ("XDG_SESSION_DESKTOP", "nexusos"),
        ("XDG_SESSION_TYPE", "wayland"),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .to_vec();
    // greetd reads no profile files. The user's own programs come last, so that
    // none of them takes the place of the system's.
    let home = have("HOME").unwrap_or_default();
    let path = have("PATH").filter(|p| !p.is_empty()).unwrap_or_else(|| {
        "/usr/local/bin:/usr/bin:/bin:/usr/local/games:/usr/games".into()
    });
    if !home.is_empty() && !path.split(':').any(|d| d == format!("{home}/.local/bin")) {
        out.push(("PATH".into(), format!("{path}:{home}/.local/bin")));
    }
    let mut default = |key: &str, value: String| {
        if have(key).is_none_or(|v| v.is_empty()) && !value.is_empty() {
            out.push((key.to_owned(), value));
        }
    };
    // Toolkits that still need asking to use Wayland.
    default("MOZ_ENABLE_WAYLAND", "1".into());
    // Use the desktop portal for file dialogs in GTK and Firefox.
    default("GTK_USE_PORTAL", "1".into());
    default("QT_QPA_PLATFORM", "wayland;xcb".into());
    // QGnomePlatform (Qt 5 and 6) follows our GSettings for dark mode and
    // fonts, and asks the portal for file dialogs.
    default("QT_QPA_PLATFORMTHEME", "gnome".into());
    default("ELECTRON_OZONE_PLATFORM_HINT", "auto".into());
    default("_JAVA_AWT_WM_NONREPARENTING", "1".into());
    // The keyboard chosen for the console applies to the desktop too.
    for (key, from) in [
        ("XKB_DEFAULT_LAYOUT", "XKBLAYOUT"),
        ("XKB_DEFAULT_VARIANT", "XKBVARIANT"),
        ("XKB_DEFAULT_MODEL", "XKBMODEL"),
        ("XKB_DEFAULT_OPTIONS", "XKBOPTIONS"),
    ] {
        default(key, setting(keyboard_file, from).unwrap_or_default());
    }
    out
}

/// `NAME="value"` from a shell-style settings file.
fn setting(text: &str, name: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        let value = line.trim().strip_prefix(name)?.strip_prefix('=')?;
        Some(value.trim().trim_matches(['"', '\'']).to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_the_user_set_and_reads_the_keyboard() {
        let vars = session_environment(
            |k| (k == "QT_QPA_PLATFORM").then(|| "xcb".into()),
            "# comment\nXKBLAYOUT=\"us,in\"\nXKBVARIANT=\"\"\n",
        );
        assert!(!vars.iter().any(|v| v.0 == "PATH"), "no home, no change");
        let own = session_environment(
            |k| match k {
                "HOME" => Some("/home/a".into()),
                "PATH" => Some("/usr/bin".into()),
                _ => None,
            },
            "",
        );
        assert!(own.contains(&("PATH".into(), "/usr/bin:/home/a/.local/bin".into())));
        let get = |k: &str| vars.iter().find(|v| v.0 == k).map(|v| v.1.as_str());
        assert_eq!(get("XDG_CURRENT_DESKTOP"), Some("NexusOS:GNOME"));
        assert_eq!(get("XDG_SESSION_TYPE"), Some("wayland"));
        assert_eq!(get("MOZ_ENABLE_WAYLAND"), Some("1"));
        assert_eq!(get("GTK_USE_PORTAL"), Some("1"));
        assert_eq!(get("QT_QPA_PLATFORM"), None);
        assert_eq!(get("QT_QPA_PLATFORMTHEME"), Some("gnome"));
        assert_eq!(get("XKB_DEFAULT_LAYOUT"), Some("us,in"));
        assert_eq!(get("XKB_DEFAULT_VARIANT"), None);
    }
}
