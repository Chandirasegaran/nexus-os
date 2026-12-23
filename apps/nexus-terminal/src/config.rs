//! `$XDG_CONFIG_HOME/nexus/terminal.toml`.

use crate::links::Custom;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

/// "No limit" is held here, so that a runaway program cannot use all memory.
pub const UNLIMITED_LINES: usize = 1_000_000;
pub const DEFAULT_WORD_CHARS: &str = "-,./?%&#:_=+@~";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CursorShape {
    #[default]
    Beam,
    Block,
    Underline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NewTabAt {
    #[default]
    End,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OnExit {
    #[default]
    Close,
    Restart,
    Hold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EraseKey {
    #[default]
    Auto,
    /// `^H`.
    Backspace,
    /// `^?`.
    Delete,
    /// `ESC [ 3 ~`.
    Sequence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RendererChoice {
    /// Software, unless a profile wants see-through windows.
    #[default]
    Auto,
    Software,
    Gpu,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub default_profile: String,
    pub theme: ThemeChoice,
    /// Empty for the built-in Spline Sans Mono.
    pub font: String,
    /// In points.
    pub font_size: f32,
    pub line_height: f32,
    pub letter_width: f32,
    pub ligatures: bool,
    pub bold_is_bright: bool,
    pub blink_text: bool,
    pub cursor_shape: CursorShape,
    pub cursor_blink: bool,
    pub zoom_with_scroll: bool,
    /// Besides letters and digits, what counts as part of a word.
    pub word_chars: String,
    pub copy_toast: bool,
    pub audible_bell: bool,
    pub visual_bell: bool,
    pub restore_session: bool,
    pub restore_window_size: bool,
    pub confirm_close: bool,
    pub inhibit_logout: bool,
    pub new_tab: NewTabAt,
    pub middle_click_closes: bool,
    /// Let programs put text on the clipboard (OSC 52). They can never read it.
    pub osc52_write: bool,
    pub ignore_program_title: bool,
    /// Tell when a command that ran this long ends out of sight; 0 is never.
    pub notify_after_seconds: u64,
    pub renderer: RendererChoice,
    pub columns: u16,
    pub rows: u16,
    pub padding: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            default_profile: "Default".into(),
            theme: ThemeChoice::System,
            font: String::new(),
            font_size: 12.0,
            line_height: 1.45,
            letter_width: 1.0,
            ligatures: false,
            bold_is_bright: false,
            blink_text: true,
            cursor_shape: CursorShape::Beam,
            cursor_blink: false,
            zoom_with_scroll: true,
            word_chars: DEFAULT_WORD_CHARS.into(),
            copy_toast: true,
            audible_bell: true,
            visual_bell: true,
            restore_session: true,
            restore_window_size: true,
            confirm_close: true,
            inhibit_logout: true,
            new_tab: NewTabAt::End,
            middle_click_closes: true,
            osc52_write: false,
            ignore_program_title: false,
            notify_after_seconds: 10,
            renderer: RendererChoice::Auto,
            columns: 92,
            rows: 26,
            padding: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub palette: String,
    pub opacity: f32,
    /// Run this instead of the user's shell: program and arguments.
    pub command: Vec<String>,
    pub login_shell: bool,
    /// Lines kept; negative for no limit.
    pub scrollback: i64,
    pub scroll_on_output: bool,
    pub scroll_on_keystroke: bool,
    pub on_exit: OnExit,
    pub preserve_directory: bool,
    pub backspace: EraseKey,
    pub delete: EraseKey,
    pub links: Vec<Custom>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: "Default".into(),
            palette: "Nexus".into(),
            opacity: 1.0,
            command: Vec::new(),
            login_shell: true,
            scrollback: 10_000,
            scroll_on_output: false,
            scroll_on_keystroke: true,
            on_exit: OnExit::Close,
            preserve_directory: true,
            backspace: EraseKey::Auto,
            delete: EraseKey::Auto,
            links: Vec::new(),
        }
    }
}

impl Profile {
    pub fn history_lines(&self) -> usize {
        if self.scrollback < 0 {
            UNLIMITED_LINES
        } else {
            (self.scrollback as usize).min(UNLIMITED_LINES)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub general: General,
    #[serde(rename = "profile")]
    pub profiles: Vec<Profile>,
    /// Shortcut name to key, e.g. `new-tab = "ctrl+shift+t"`; "" turns one off.
    pub keys: BTreeMap<String, String>,
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut c: Config = nexus_config::toml::from_str(text).map_err(|e| e.to_string())?;
        c.fix();
        Ok(c)
    }

    /// Keep values in range and at least one profile.
    pub fn fix(&mut self) {
        let g = &mut self.general;
        let range = |v: f32, lo: f32, hi: f32, d: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        };
        g.font_size = range(g.font_size, 6.0, 48.0, 12.0);
        g.line_height = range(g.line_height, 1.0, 2.5, 1.45);
        g.letter_width = range(g.letter_width, 0.8, 2.0, 1.0);
        g.columns = g.columns.clamp(20, 500);
        g.rows = g.rows.clamp(5, 200);
        if self.profiles.is_empty() {
            self.profiles.push(Profile::default());
        }
        for p in &mut self.profiles {
            p.opacity = range(p.opacity, 0.2, 1.0, 1.0);
        }
    }

    pub fn profile(&self, name: &str) -> &Profile {
        self.profiles
            .iter()
            .find(|p| p.name == name)
            .or_else(|| {
                self.profiles
                    .iter()
                    .find(|p| p.name == self.general.default_profile)
            })
            .unwrap_or(&self.profiles[0])
    }

    pub fn to_toml(&self) -> String {
        nexus_config::toml::to_string_pretty(self).unwrap_or_default()
    }

    /// Software drawing unless asked for: it starts faster, uses a fifth of
    /// the memory and handles opacity.
    pub fn needs_gpu(&self) -> bool {
        self.general.renderer == RendererChoice::Gpu
    }

    pub fn see_through(&self) -> bool {
        self.profiles.iter().any(|p| p.opacity < 1.0)
    }
}

pub fn path() -> Option<PathBuf> {
    Some(nexus_config::config_dir()?.join("terminal.toml"))
}

/// The saved settings; on a mistake the defaults and what was wrong.
pub fn load() -> (Config, Option<String>) {
    let text = path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    match Config::parse(&text) {
        Ok(c) => (c, None),
        Err(e) => {
            let mut c = Config::default();
            c.fix();
            (c, Some(e))
        }
    }
}

pub fn save(c: &Config) -> std::io::Result<()> {
    let path = path().ok_or_else(|| std::io::Error::other("no config folder"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    nexus_config::write_atomic(&path, c.to_toml().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults_and_round_trips() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.general.font_size, 12.0);
        assert_eq!(c.profiles.len(), 1);
        assert!(!c.general.cursor_blink && !c.general.osc52_write);
        assert!(!c.needs_gpu() && !c.see_through());
        assert_eq!(Config::parse(&c.to_toml()).unwrap(), c);
    }

    #[test]
    fn values_are_clamped_and_profiles_found() {
        let c = Config::parse(
            "[general]\nfont_size = 900\ndefault_profile = 'B'\n\
             [[profile]]\nname = 'A'\nopacity = 0\n\
             [[profile]]\nname = 'B'\nscrollback = -1\n\
             [keys]\nnew-tab = 'ctrl+t'\n",
        )
        .unwrap();
        assert_eq!(c.general.font_size, 48.0);
        assert_eq!(c.profile("A").opacity, 0.2);
        assert_eq!(c.profile("gone").name, "B");
        assert_eq!(c.profile("B").history_lines(), UNLIMITED_LINES);
        assert!(c.see_through() && !c.needs_gpu());
        assert_eq!(c.keys["new-tab"], "ctrl+t");
        assert!(Config::parse("[general]\nfont_size = 'x'").is_err());
    }
}
