//! Settings: a few switches from the environment, the rest from the shared
//! `$XDG_CONFIG_HOME/nexus/settings.toml` (see `nexus-config`). The older
//! `shortcuts.toml` is still read when `settings.toml` has none of our
//! sections. A bad file is reported and the defaults stay.

use crate::shortcuts::{Action, Table};
use nexus_motion::{Policy, Spec};
use serde::Deserialize;
use shell_core::theme::{Appearance, Color, Theme};
use std::{collections::BTreeMap, time::Duration};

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
    windows: Windows,
    gestures: Gestures,
}

/// Arranging windows.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Windows {
    /// Dragging to an edge or corner snaps.
    pub snap: bool,
    /// Space around snapped windows.
    pub gap: i32,
    /// New workspaces start with their windows joined.
    pub join: bool,
}

impl Default for Windows {
    fn default() -> Self {
        Self {
            snap: true,
            gap: crate::layout::GAP,
            join: false,
        }
    }
}

/// Which three and four finger swipes are ours.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Gestures {
    pub workspaces: bool,
    pub overview: bool,
    pub desktop: bool,
}

impl Default for Gestures {
    fn default() -> Self {
        Self {
            workspaces: true,
            overview: true,
            desktop: true,
        }
    }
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
    /// `"normal"`, `"90"`, `"180"`, or `"270"`.
    pub transform: Option<String>,
    /// Show it in HDR, if it can.
    pub hdr: bool,
    /// The nits of normal apps' white in HDR, 80 to 480.
    pub sdr_nits: Option<u32>,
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
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pointer {
    /// -1 (slowest) to 1 (fastest).
    pub speed: f64,
    /// Move the same distance whatever the speed of the hand.
    pub flat: bool,
    pub natural_scroll: bool,
    pub left_handed: bool,
    /// Height of the arrow in pixels.
    pub size: Option<u32>,
    /// Ctrl pressed twice shows where the pointer is.
    pub find_pointer: bool,
}

impl Default for Pointer {
    fn default() -> Self {
        Self {
            speed: 0.0,
            flat: false,
            natural_scroll: false,
            left_handed: false,
            size: None,
            find_pointer: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Touchpad {
    pub speed: f64,
    /// How far two fingers scroll: 1 is what the touchpad says.
    pub scroll_speed: f64,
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
            scroll_speed: 1.0,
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
    /// Dim the screens after this many seconds without input; 0 never.
    pub dim_after_s: u64,
    /// Lock this many seconds after the screens dim (after the last input when
    /// they never dim); 0 never.
    pub lock_after_s: u64,
}

impl Default for Power {
    fn default() -> Self {
        Self {
            screen_off_after_s: 600,
            dim_after_s: 300,
            lock_after_s: 300,
        }
    }
}

/// What being idle for a while means now, and when to look again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Idle {
    pub dim: bool,
    pub lock: bool,
    pub off: bool,
    pub next: Duration,
}

impl Power {
    pub fn after(&self, idle: Duration) -> Idle {
        let dim = Duration::from_secs(self.dim_after_s);
        let off = Duration::from_secs(self.screen_off_after_s);
        let lock = match self.lock_after_s {
            0 => Duration::ZERO,
            after => Duration::from_secs(self.dim_after_s.saturating_add(after)),
        };
        // Look again in a minute when nothing is due sooner.
        let mut next = Duration::from_secs(60);
        let mut due = |at: Duration| {
            if at.is_zero() {
                return false;
            }
            if idle < at {
                next = next.min(at - idle);
            }
            idle >= at
        };
        let (dim, lock, off) = (due(dim), due(lock), due(off));
        Idle {
            dim,
            lock,
            off,
            next: next.max(Duration::from_secs(1)),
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
    /// Repeats a second of a held key, and how long it is held first, in ms.
    pub repeat_rate: Option<i32>,
    pub repeat_delay: Option<i32>,
    /// Switch Num Lock on at start; on when not said.
    pub num_lock: Option<bool>,
}

impl Keyboard {
    pub fn num_lock_at_start(&self) -> bool {
        self.num_lock.unwrap_or(true)
    }

    /// Delay in ms and repeats a second.
    pub fn repeat(&self) -> (i32, i32) {
        (
            self.repeat_delay.unwrap_or(300).clamp(100, 2000),
            self.repeat_rate.unwrap_or(30).clamp(1, 100),
        )
    }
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
    /// The theme chosen in the shared settings.
    pub theme: Theme,
    /// `NEXUS_DEBUG_FRAMES=1` logs rendered frames once a second.
    pub debug_frames: bool,
    /// `NEXUS_MOTION_SLOW=10` makes window motion ten times longer, to look at it.
    pub slow: u32,
    /// `NEXUS_TEST_INPUT=1` lets IPC inject gestures.
    pub test_input: bool,
    /// `NEXUS_TEST_CAPTURE=1` lets every program copy the screen.
    pub test_capture: bool,
    /// `NEXUS_TEST_HDR=1` (nested only, with test input) lets the nested
    /// monitors claim HDR and starts them in it; `=off` only claims it.
    pub test_hdr: Option<bool>,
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
    pub windows: Windows,
    pub gestures: Gestures,
    pub touch: nexus_config::Touch,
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

    /// The rotation of the monitor called `name`.
    pub fn transform_of(&self, name: &str) -> smithay::utils::Transform {
        self.monitors
            .get(name)
            .and_then(|m| m.transform.as_deref())
            .and_then(crate::monitors::parse_transform)
            .unwrap_or(smithay::utils::Transform::Normal)
    }

    pub fn load() -> Self {
        let shared = nexus_config::load();
        for warning in &shared.warnings {
            tracing::warn!("{warning}");
        }
        let mine = own_sections(&shared.table);
        let text = if mine.is_empty() {
            legacy()
        } else {
            nexus_config::toml::to_string(&mine).ok()
        };
        let mut config = Self::from_text(text.as_deref().unwrap_or(""));
        if shared.settings.appearance.reduce_motion && std::env::var_os("NEXUS_MOTION").is_none() {
            config.motion = Policy::FadesOnly;
        }
        let look = &shared.settings.appearance;
        config.theme = Theme::with_accent(
            if look.dark {
                Appearance::Dark
            } else {
                Appearance::Light
            },
            Color::rgb(look.accent_rgb()),
        );
        config.touch = shared.settings.touch;
        config
    }

    pub fn from_text(text: &str) -> Self {
        let file: File = toml::from_str(text).unwrap_or_else(|err| {
            tracing::warn!("bad settings, using defaults: {err}");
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
        for (name, out) in &file.outputs {
            if let Some(t) = &out.transform
                && crate::monitors::parse_transform(t).is_none()
            {
                tracing::warn!("outputs.{name}: bad transform {t:?}");
            }
        }
        let h = &file.hot_corners;
        let env = |name: &str| std::env::var(name).ok();
        let scale = env("NEXUS_SCALE")
            .and_then(|v| v.parse().ok())
            .unwrap_or(file.display.scale);
        Self {
            motion: env("NEXUS_MOTION")
                .and_then(|v| Policy::parse(&v))
                .unwrap_or_default(),
            theme: Theme::LIGHT,
            debug_frames: env("NEXUS_DEBUG_FRAMES").is_some_and(|v| v == "1"),
            slow: env("NEXUS_MOTION_SLOW")
                .and_then(|v| v.parse().ok())
                .map_or(1, |v: u32| v.clamp(1, 100)),
            test_input: env("NEXUS_TEST_INPUT").is_some_and(|v| v == "1"),
            test_capture: env("NEXUS_TEST_CAPTURE").is_some_and(|v| v == "1"),
            test_hdr: env("NEXUS_TEST_HDR").map(|v| v != "off"),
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
            windows: {
                crate::layout::set_gap(file.windows.gap);
                file.windows
            },
            gestures: file.gestures,
            touch: nexus_config::Touch::default(),
        }
    }
}

/// The sections of the shared file that are the compositor's.
const SECTIONS: [&str; 10] = [
    "bindings",
    "hot_corners",
    "keyboard",
    "display",
    "outputs",
    "pointer",
    "touchpad",
    "power",
    "windows",
    "gestures",
];

fn own_sections(table: &nexus_config::toml::Table) -> nexus_config::toml::Table {
    table
        .iter()
        .filter(|(k, _)| SECTIONS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// `shortcuts.toml`, from before there was one settings file.
fn legacy() -> Option<String> {
    let path = nexus_config::config_dir()?.join("shortcuts.toml");
    match std::fs::read_to_string(&path) {
        Ok(text) => match text.parse::<nexus_config::toml::Table>() {
            Ok(_) => Some(text),
            Err(err) => {
                tracing::warn!("bad shortcuts.toml, using defaults: {err}");
                None
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            tracing::warn!("cannot read {}: {err}; using defaults", path.display());
            None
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
            "[outputs.\"eDP-1\"]\nmode = \"1920x1080@59.9\"\nscale = 1.5\nposition = [0, 0]\ntransform = \"90\"\n\
             [touchpad]\nnatural_scroll = false\nscroll_speed = 0.5\n[power]\nscreen_off_after_s = 0\n",
        );
        assert_eq!(
            c.monitors["eDP-1"].wanted_mode(),
            Some((1920, 1080, Some(60)))
        );
        assert_eq!(c.scale_of("eDP-1"), 1.5);
        assert_eq!(c.scale_of("HDMI-A-1"), 1.0);
        assert_eq!(c.transform_of("eDP-1"), smithay::utils::Transform::_90);
        assert_eq!(c.transform_of("HDMI-A-1"), smithay::utils::Transform::Normal);
        assert!(!c.touchpad.natural_scroll && c.touchpad.tap);
        assert_eq!(c.touchpad.scroll_speed, 0.5);
        assert_eq!(c.power.screen_off_after_s, 0);
        // Dimmed after five minutes, locked five after that.
        let power = Config::from_text("").power;
        let at = |s| power.after(Duration::from_secs(s));
        assert_eq!((at(299).dim, at(299).next), (false, Duration::from_secs(1)));
        assert!(at(300).dim && !at(300).lock);
        assert!(at(600).lock && at(600).off);
        let power = Config::from_text("[power]\ndim_after_s = 0\nlock_after_s = 60\n").power;
        let idle = power.after(Duration::from_secs(60));
        assert!(!idle.dim && idle.lock);
        assert_eq!(Config::from_text("").power.screen_off_after_s, 600);
    }
}
