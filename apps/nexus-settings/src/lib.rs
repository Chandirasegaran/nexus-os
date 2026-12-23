//! NexusOS Settings model & lightweight config serializer/deserializer.

use shell_core::config::TaskbarAlign;
use shell_core::icons::IconId;
use shell_core::theme::Appearance;

/// Windows 11-inspired Settings navigation sections, each paired with a pure-glyph IconId.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    System,
    BluetoothDevices,
    NetworkInternet,
    Personalization,
    Apps,
    Accounts,
    TimeLanguage,
    PrivacySecurity,
    SystemUpdate,
}

impl SettingsSection {
    pub const ALL: &'static [Self] = &[
        Self::System,
        Self::BluetoothDevices,
        Self::NetworkInternet,
        Self::Personalization,
        Self::Apps,
        Self::Accounts,
        Self::TimeLanguage,
        Self::PrivacySecurity,
        Self::SystemUpdate,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::BluetoothDevices => "Bluetooth & devices",
            Self::NetworkInternet => "Network & internet",
            Self::Personalization => "Personalization",
            Self::Apps => "Apps",
            Self::Accounts => "Accounts",
            Self::TimeLanguage => "Time & language",
            Self::PrivacySecurity => "Privacy & security",
            Self::SystemUpdate => "Nexus Update",
        }
    }

    pub const fn icon(self) -> IconId {
        match self {
            Self::System => IconId::Sysmon,
            Self::BluetoothDevices => IconId::Bluetooth,
            Self::NetworkInternet => IconId::Wifi,
            Self::Personalization => IconId::Widgets,
            Self::Apps => IconId::Files,
            Self::Accounts => IconId::Lock,
            Self::TimeLanguage => IconId::TaskView,
            Self::PrivacySecurity => IconId::Settings,
            Self::SystemUpdate => IconId::Restart,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserSettings {
    pub appearance: Appearance,
    pub accent_hex: String,
    pub wallpaper: String,
    pub taskbar_align: TaskbarAlign,
    pub animations: bool,
    pub fingerprint_enrolled: bool,
    pub ir_face_enrolled: bool,
    pub default_shell: String,
    pub scale_pct: u16,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            appearance: Appearance::Dark,
            accent_hex: "#f4c430".into(),
            wallpaper: "bloom".into(),
            taskbar_align: TaskbarAlign::Center,
            animations: true,
            fingerprint_enrolled: false,
            ir_face_enrolled: false,
            default_shell: "/usr/bin/zsh".into(),
            scale_pct: 100,
        }
    }
}

impl UserSettings {
    pub fn to_ini(&self) -> String {
        let app = match self.appearance { Appearance::Dark => "dark", Appearance::Light => "light" };
        let align = match self.taskbar_align { TaskbarAlign::Center => "center", TaskbarAlign::Left => "left" };
        format!(
            "appearance={app}\naccent_hex={}\nwallpaper={}\ntaskbar_align={align}\nanimations={}\nfingerprint_enrolled={}\nir_face_enrolled={}\ndefault_shell={}\nscale_pct={}\n",
            self.accent_hex, self.wallpaper, self.animations,
            self.fingerprint_enrolled, self.ir_face_enrolled, self.default_shell, self.scale_pct
        )
    }

    pub fn from_ini(src: &str) -> Self {
        let mut s = Self::default();
        for raw in src.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') { continue; }
            let Some((k, v)) = line.split_once('=') else { continue; };
            let val = v.trim();
            match k.trim() {
                "appearance" => s.appearance = if val == "light" { Appearance::Light } else { Appearance::Dark },
                "accent_hex" if val.len() == 7 && val.starts_with('#') && val[1..].chars().all(|c| c.is_ascii_hexdigit()) => s.accent_hex = val.to_lowercase(),
                "wallpaper" if !val.is_empty() && !val.chars().any(char::is_control) => s.wallpaper = val.to_string(),
                "taskbar_align" => s.taskbar_align = if val == "left" { TaskbarAlign::Left } else { TaskbarAlign::Center },
                "animations" => s.animations = val.eq_ignore_ascii_case("true"),
                "fingerprint_enrolled" => s.fingerprint_enrolled = val.eq_ignore_ascii_case("true"),
                "ir_face_enrolled" => s.ir_face_enrolled = val.eq_ignore_ascii_case("true"),
                "default_shell" if !val.is_empty() && !val.chars().any(char::is_control) => s.default_shell = val.to_string(),
                "scale_pct" => if let Ok(p) = val.parse::<u16>() { s.scale_pct = p.clamp(100, 250); },
                _ => {}
            }
        }
        s
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // reads better step by step
mod tests {
    use super::*;

    #[test]
    fn settings_ini_roundtrip_and_invalid_values() {
        let mut s = UserSettings::default();
        s.appearance = Appearance::Light;
        s.accent_hex = "#0067c0".into();
        s.wallpaper = "horizon".into();
        s.taskbar_align = TaskbarAlign::Left;
        s.animations = false;
        s.fingerprint_enrolled = true;
        s.ir_face_enrolled = true;
        s.default_shell = "/bin/zsh".into();
        s.scale_pct = 150;
        let dumped = s.to_ini();
        assert_eq!(UserSettings::from_ini(&dumped), s);

        let noisy = "# comment\nbadline\nscale_pct=999\naccent_hex=nope\n";
        let parsed = UserSettings::from_ini(noisy);
        assert_eq!(parsed.scale_pct, 250); // clamped high
        assert_eq!(parsed.accent_hex, "#f4c430"); // fallback kept

        let low_and_bad_hex = "scale_pct=50\naccent_hex=#zzzzzz\nwallpaper=bad\x00name\ndefault_shell=\x07zsh\n";
        let parsed2 = UserSettings::from_ini(low_and_bad_hex);
        assert_eq!(parsed2.scale_pct, 100); // clamped low
        assert_eq!(parsed2.accent_hex, "#f4c430"); // non-hex rejected
        assert_eq!(parsed2.wallpaper, "bloom"); // control char rejected
        assert_eq!(parsed2.default_shell, "/usr/bin/zsh"); // control char rejected
    }

    #[test]
    fn all_nine_settings_sections_have_titles_and_icons() {
        assert_eq!(SettingsSection::ALL.len(), 9);
        let mut titles = std::collections::HashSet::new();
        for sec in SettingsSection::ALL {
            assert!(!sec.title().is_empty());
            assert!(titles.insert(sec.title()), "duplicate title: {}", sec.title());
            assert!(!sec.icon().svg_bytes().is_empty());
        }
    }
}
