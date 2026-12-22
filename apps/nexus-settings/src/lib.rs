//! NexusOS Settings model & lightweight config serializer/deserializer.

use shell_core::config::TaskbarAlign;
use shell_core::theme::Appearance;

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
            accent_hex: "#4cc2ff".into(),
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
                "accent_hex" if val.len() == 7 && val.starts_with('#') => s.accent_hex = val.to_lowercase(),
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
mod tests {
    use super::*;

    #[test]
    fn settings_ini_roundtrip_and_invalid_values() {
        let mut s = UserSettings::default();
        s.appearance = Appearance::Light;
        s.taskbar_align = TaskbarAlign::Left;
        s.ir_face_enrolled = true;
        s.scale_pct = 150;
        let dumped = s.to_ini();
        assert_eq!(UserSettings::from_ini(&dumped), s);

        let noisy = "# comment\nbadline\nscale_pct=999\naccent_hex=nope\n";
        let parsed = UserSettings::from_ini(noisy);
        assert_eq!(parsed.scale_pct, 250); // clamped
        assert_eq!(parsed.accent_hex, "#4cc2ff"); // fallback kept
    }
}
