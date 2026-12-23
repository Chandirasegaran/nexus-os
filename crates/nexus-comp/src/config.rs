//! Settings: a few switches from the environment, the rest from
//! `$XDG_CONFIG_HOME/nexus/shortcuts.toml`. A bad file is reported and the
//! defaults stay.

use crate::shortcuts::{Action, Table};
use nexus_motion::{Policy, Spec};
use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf, time::Duration};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct File {
    bindings: BTreeMap<String, String>,
    hot_corners: HotCornerFile,
    keyboard: Keyboard,
    display: Display,
    /// `[outputs."eDP-1"]`: settings of one monitor.
    outputs: BTreeMap<String, OutputConfig>,
    pointer: Pointer,
    touchpad: Touchpad,
    power: Power,
}

/// One monitor. Anything left out is chosen by the system.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OutputConfig {
    /// `1920x1080` or `1920x1080@60`.
    pub mode: Option<String>,
    pub scale: Option<f64>,
    /// Top left corner in the desktop, `[x, y]`.
    pub position: Option<(i32, i32)>,
}

impl OutputConfig {
    /// Width, height and refresh rate in Hz of the wanted mode.
    pub fn wanted_mode(&self) -> Option<(u16, u16, Option<u32>)> {
        let text = self.mode.as_deref()?;
        let (size, rate) = match text.split_once('@') {
            Some((size, rate)) => (size, Some(rate.parse::<f64>().ok()?.round() as u32)),
            None => (text, None),
        };
        let (w, h) = size.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?, rate))
    }
}

/// Mice.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pointer {
    /// -1 (slowest) to 1 (fastest).
    pub speed: f64,
    /// Move the same distance whatever the speed of the hand.
    pub flat: bool,
    pub natural_scroll: bool,
    pub left_handed: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Touchpad {
    pub speed: f64,
    pub natural_scroll: bool,
    pub tap: bool,
    pub tap_drag: bool,
    pub disable_while_typing: bool,
    pub left_handed: bool,
}

impl Default for Touchpad {
    fn default() -> Self {
        // As on Windows.
        Self {
            speed: 0.0,
            natural_scroll: true,
            tap: true,
            tap_drag: true,
            disable_while_typing: true,
            left_handed: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Power {
    /// Turn the screens off after this many seconds without input; 0 never.
    pub screen_off_after_s: u64,
}

impl Default for Power {
    fn default() -> Self {
        Self {
            screen_off_after_s: 600,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct HotCornerFile {
    top_left: String,
    top_right: String,
    bottom_left: String,
    bottom_right: String,
    dwell_ms: u64,
}

impl Default for HotCornerFile {
    fn default() -> Self {
        Self {
            top_left: "overview".into(),
            top_right: "none".into(),
            bottom_left: "none".into(),
            bottom_right: "show-desktop".into(),
            dwell_ms: 180,
        }
    }
}

/// xkb settings. `layout` may list several, separated by commas.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Keyboard {
    pub layout: String,
    pub variant: String,
    pub options: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Display {
    scale: f64,
}

impl Default for Display {
    fn default() -> Self {
        Self { scale: 1.0 }
    }
}

#[derive(Debug, Clone)]
pub struct HotCorners {
    /// Top left, top right, bottom left, bottom right.
    pub actions: [Option<Action>; 4],
    pub dwell: Duration,
}

#[derive(Debug, Clone)]
pub struct Config {
    /// `NEXUS_MOTION` = full | fades | off.
    pub motion: Policy,
    /// `NEXUS_DEBUG_FRAMES=1` logs rendered frames once a second.
    pub debug_frames: bool,
    /// `NEXUS_MOTION_SLOW=10` makes window motion ten times longer, to look at it.
    pub slow: u32,
    /// `NEXUS_TEST_INPUT=1` lets IPC inject gestures.
    pub test_input: bool,
    /// `NEXUS_OUTPUTS=2` splits the nested window into side-by-side outputs.
    pub outputs: u32,
    /// `NEXUS_XWAYLAND=0` turns X11 support off.
    pub xwayland: bool,
    pub shortcuts: Table,
    pub hot_corners: HotCorners,
    pub keyboard: Keyboard,
    /// Output scale.
    pub scale: f64,
    pub monitors: BTreeMap<String, OutputConfig>,
    pub pointer: Pointer,
    pub touchpad: Touchpad,
    pub power: Power,
}

impl Config {
    /// The motion for one row of the table, as this session wants it.
    pub fn motion(&self, spec: Spec) -> Spec {
        let mut spec = self.motion.apply(spec);
        spec.duration *= self.slow;
        spec
    }

    /// The scale of the monitor called `name`.
    pub fn scale_of(&self, name: &str) -> f64 {
        self.monitors
            .get(name)
            .and_then(|m| m.scale)
            .map_or(self.scale, clamp_scale)
    }

    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
        Some(base.join("nexus/shortcuts.toml"))
    }

    pub fn load() -> Self {
        let text = Self::path().and_then(|p| match std::fs::read_to_string(&p) {
            Ok(text) => Some(text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => {
                tracing::warn!("cannot read {}: {err}; using defaults", p.display());
                None
            }
        });
        Self::from_text(text.as_deref().unwrap_or(""))
    }

    pub fn from_text(text: &str) -> Self {
        let file: File = toml::from_str(text).unwrap_or_else(|err| {
            tracing::warn!("bad shortcuts.toml, using defaults: {err}");
            File::default()
        });
        let mut shortcuts = Table::default();
        for err in shortcuts.apply(file.bindings) {
            tracing::warn!("shortcuts.toml: {err}");
        }
        let corner = |name: &str| {
            if name == "none" {
                return None;
            }
            let action = Action::parse(name);
            if action.is_none() {
                tracing::warn!("shortcuts.toml: bad hot corner action {name:?}");
            }
            action
        };
        let h = &file.hot_corners;
        let env = |name: &str| std::env::var(name).ok();
        let scale = env("NEXUS_SCALE")
            .and_then(|v| v.parse().ok())
            .unwrap_or(file.display.scale);
        Self {
            motion: env("NEXUS_MOTION")
                .and_then(|v| Policy::parse(&v))
                .unwrap_or_default(),
            debug_frames: env("NEXUS_DEBUG_FRAMES").is_some_and(|v| v == "1"),
            slow: env("NEXUS_MOTION_SLOW")
                .and_then(|v| v.parse().ok())
                .map_or(1, |v: u32| v.clamp(1, 100)),
            test_input: env("NEXUS_TEST_INPUT").is_some_and(|v| v == "1"),
            outputs: env("NEXUS_OUTPUTS")
                .and_then(|v| v.parse().ok())
                .map_or(1, |v: u32| v.clamp(1, 4)),
            xwayland: env("NEXUS_XWAYLAND").is_none_or(|v| v != "0"),
            shortcuts,
            hot_corners: HotCorners {
                actions: [
                    corner(&h.top_left),
                    corner(&h.top_right),
                    corner(&h.bottom_left),
                    corner(&h.bottom_right),
                ],
                dwell: Duration::from_millis(h.dwell_ms.min(5000)),
            },
            keyboard: file.keyboard,
            scale: clamp_scale(scale),
            monitors: file.outputs,
            pointer: file.pointer,
            touchpad: file.touchpad,
            power: file.power,
        }
    }
}

/// Fractional scales come in 120ths.
fn clamp_scale(scale: f64) -> f64 {
    if scale.is_finite() {
        (scale.clamp(1.0, 3.0) * 120.0).round() / 120.0
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::parse_combo;

    #[test]
    fn bad_files_fall_back_and_good_lines_apply() {
        let c = Config::from_text("this is not toml [");
        assert_eq!(c.scale, 1.0);
        assert_eq!(c.hot_corners.actions[0], Some(Action::Overview));
        let c = Config::from_text(
            "[bindings]\n\"super+g\" = \"overview\"\n[hot_corners]\ntop_left = \"none\"\n\
             [keyboard]\nlayout = \"us,in\"\n[display]\nscale = 1.25\n",
        );
        assert_eq!(c.hot_corners.actions[0], None);
        assert_eq!(c.keyboard.layout, "us,in");
        assert_eq!(c.scale, 1.25);
        let (mods, key) = parse_combo("super+g").unwrap();
        assert_eq!(c.shortcuts.get(mods, key), Some(&Action::Overview));
    }

    #[test]
    fn monitor_and_input_settings() {
        let c = Config::from_text(
            "[outputs.\"eDP-1\"]\nmode = \"1920x1080@59.9\"\nscale = 1.5\nposition = [0, 0]\n\
             [touchpad]\nnatural_scroll = false\n[power]\nscreen_off_after_s = 0\n",
        );
        assert_eq!(
            c.monitors["eDP-1"].wanted_mode(),
            Some((1920, 1080, Some(60)))
        );
        assert_eq!(c.scale_of("eDP-1"), 1.5);
        assert_eq!(c.scale_of("HDMI-A-1"), 1.0);
        assert!(!c.touchpad.natural_scroll && c.touchpad.tap);
        assert_eq!(c.power.screen_off_after_s, 0);
        assert_eq!(Config::from_text("").power.screen_off_after_s, 600);
    }
}
