//! Win+P and the Screens tile: the four projections, layouts remembered for
//! each set of monitors, and the 15 second undo. A pure model: the caller
//! sends the settings to the compositor.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

/// How long a change waits to be confirmed.
pub const UNDO: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Mode {
    pub width: i32,
    pub height: i32,
    /// Thousandths of a hertz.
    pub refresh: i32,
}

fn normal() -> String {
    "normal".into()
}

/// A connected monitor, enabled or not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    /// Connector, such as `eDP-1`.
    pub name: String,
    /// Make, model and serial from the EDID, when known.
    #[serde(default)]
    pub identity: String,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    #[serde(default)]
    pub mode: Option<Mode>,
    #[serde(default)]
    pub modes: Vec<Mode>,
    /// The connector it shows a copy of.
    #[serde(default)]
    pub mirror_of: Option<String>,
    /// `"normal"`, `"90"`, `"180"`, or `"270"`.
    #[serde(default = "normal")]
    pub transform: String,
    #[serde(default)]
    pub primary: bool,
    /// In HDR, with normal apps' white at `sdr_nits`.
    #[serde(default)]
    pub hdr: bool,
    #[serde(default)]
    pub sdr_nits: Option<u32>,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            name: String::new(),
            identity: String::new(),
            enabled: false,
            x: 0,
            y: 0,
            scale: 0.0,
            mode: None,
            modes: Vec::new(),
            mirror_of: None,
            transform: normal(),
            primary: false,
            hdr: false,
            sdr_nits: None,
        }
    }
}

impl Monitor {
    pub fn internal(&self) -> bool {
        ["eDP", "LVDS", "DSI"]
            .iter()
            .any(|p| self.name.starts_with(p))
    }

    /// Width in desktop coordinates.
    fn width(&self) -> i32 {
        let pixels = self
            .mode
            .or_else(|| self.modes.first().copied())
            .map_or(0, |m| {
                if matches!(self.transform.as_str(), "90" | "270") {
                    m.height
                } else {
                    m.width
                }
            });
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        (f64::from(pixels) / scale).round() as i32
    }

    fn key(&self) -> &str {
        if self.identity.is_empty() {
            &self.name
        } else {
            &self.identity
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Projection {
    ThisOnly,
    Duplicate,
    Extend,
    SecondOnly,
}

/// What the compositor should make one output do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    pub name: String,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub mode: Option<Mode>,
    pub mirror_of: Option<String>,
    #[serde(default = "normal")]
    pub transform: String,
    /// The main screen.
    #[serde(default)]
    pub primary: bool,
    /// Left out, as in layouts kept before HDR: leave it as it is.
    #[serde(default)]
    pub hdr: Option<bool>,
    #[serde(default)]
    pub sdr_nits: Option<u32>,
}

pub type Layout = Vec<Setting>;

/// The settings the monitors have now.
pub fn current(monitors: &[Monitor]) -> Layout {
    monitors
        .iter()
        .map(|m| Setting {
            name: m.name.clone(),
            enabled: m.enabled,
            x: m.x,
            y: m.y,
            scale: m.scale,
            mode: m.mode,
            mirror_of: m.mirror_of.clone(),
            transform: m.transform.clone(),
            primary: m.primary,
            hdr: Some(m.hdr),
            sdr_nits: m.sdr_nits,
        })
        .collect()
}

/// "This" screen: the built-in one, else the first by name.
fn primary(monitors: &[Monitor]) -> Option<&Monitor> {
    monitors
        .iter()
        .min_by(|a, b| (!a.internal(), &a.name).cmp(&(!b.internal(), &b.name)))
}

/// The layout for a projection. With one monitor, every choice keeps it on.
pub fn arrange(monitors: &[Monitor], projection: Projection) -> Layout {
    let Some(first) = primary(monitors) else {
        return Vec::new();
    };
    let single = monitors.len() < 2;
    let mut ordered: Vec<&Monitor> = monitors.iter().collect();
    ordered.sort_by(|a, b| {
        (a.name != first.name, a.x, &a.name).cmp(&(b.name != first.name, b.x, &b.name))
    });
    let mut x = 0;
    let mut out: Layout = ordered
        .into_iter()
        .map(|m| {
            let is_first = m.name == first.name;
            let enabled = single
                || match projection {
                    Projection::ThisOnly => is_first,
                    Projection::SecondOnly => !is_first,
                    Projection::Duplicate | Projection::Extend => true,
                };
            let mirror_of =
                (projection == Projection::Duplicate && !is_first).then(|| first.name.clone());
            let position = if enabled && mirror_of.is_none() {
                let here = x;
                x += m.width();
                here
            } else {
                0
            };
            Setting {
                name: m.name.clone(),
                enabled,
                x: position,
                y: 0,
                scale: m.scale,
                mode: m.mode.or_else(|| m.modes.first().copied()),
                mirror_of,
                transform: m.transform.clone(),
                primary: m.primary && enabled,
                hdr: Some(m.hdr),
                sdr_nits: m.sdr_nits,
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Which of the four the monitors show now.
pub fn projection_of(monitors: &[Monitor]) -> Option<Projection> {
    let first = primary(monitors)?;
    if monitors.len() < 2 {
        return Some(Projection::ThisOnly);
    }
    let on = monitors.iter().filter(|m| m.enabled).count();
    if monitors.iter().any(|m| m.enabled && m.mirror_of.is_some()) {
        Some(Projection::Duplicate)
    } else if on == monitors.len() {
        Some(Projection::Extend)
    } else if on == 1 && first.enabled {
        Some(Projection::ThisOnly)
    } else if !first.enabled && on == monitors.len() - 1 {
        Some(Projection::SecondOnly)
    } else {
        None
    }
}

/// The same monitors, whatever port order: a docking station's desk layout
/// comes back.
pub fn set_key(monitors: &[Monitor]) -> String {
    let mut keys: Vec<String> = monitors
        .iter()
        .map(|m| format!("{}={}", m.name, m.key()))
        .collect();
    keys.sort();
    keys.join("|")
}

/// Confirmed layouts, one for each set of monitors.
#[derive(Debug, Default)]
pub struct Store {
    path: Option<PathBuf>,
    layouts: BTreeMap<String, Layout>,
}

impl Store {
    pub fn load(path: Option<PathBuf>) -> Self {
        let path = path.or_else(|| crate::state_dir().map(|d| d.join("screens.json")));
        let layouts = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self { path, layouts }
    }

    pub fn get(&self, monitors: &[Monitor]) -> Option<&Layout> {
        let layout = self.layouts.get(&set_key(monitors))?;
        // Never restore a layout that would leave every screen dark.
        layout.iter().any(|s| s.enabled).then_some(layout)
    }

    pub fn put(&mut self, monitors: &[Monitor], layout: Layout) -> std::io::Result<()> {
        self.layouts.insert(set_key(monitors), layout);
        match &self.path {
            Some(path) => crate::save(path, &serde_json::to_string_pretty(&self.layouts)?),
            None => Ok(()),
        }
    }
}

/// A change waiting to be kept.
#[derive(Debug, Default)]
pub struct Undo {
    pending: Option<(Layout, Layout, Instant)>,
}

impl Undo {
    /// Remember how things were; returns the layout to send. A second change
    /// before confirming still goes back to the original.
    pub fn apply(&mut self, monitors: &[Monitor], wanted: Layout, now: Instant) -> Layout {
        let previous = match self.pending.take() {
            Some((previous, ..)) => previous,
            None => current(monitors),
        };
        self.pending = Some((previous, wanted.clone(), now + UNDO));
        wanted
    }

    /// When to call [`Undo::expire`].
    pub fn deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|p| p.2)
    }

    /// Keep the change: returns the layout to store.
    pub fn confirm(&mut self) -> Option<Layout> {
        self.pending.take().map(|p| p.1)
    }

    /// Go back now: returns the layout to send.
    pub fn revert(&mut self) -> Option<Layout> {
        self.pending.take().map(|p| p.0)
    }

    pub fn expire(&mut self, now: Instant) -> Option<Layout> {
        if self.deadline()? <= now {
            self.revert()
        } else {
            None
        }
    }
}

/// What today's compositor reports: every listed output is enabled, with no
/// modes or identity. See the crate report for the messages it needs.
pub fn from_outputs(outputs: &[nexus_ipc::OutputInfo]) -> Vec<Monitor> {
    outputs
        .iter()
        .map(|o| Monitor {
            name: o.name.clone(),
            enabled: true,
            x: o.rect.x,
            y: o.rect.y,
            scale: o.scale,
            mode: Some(Mode {
                width: (f64::from(o.rect.w) * o.scale).round() as i32,
                height: (f64::from(o.rect.h) * o.scale).round() as i32,
                refresh: 0,
            }),
            transform: o.transform.clone(),
            primary: o.primary,
            hdr: o.hdr.on,
            sdr_nits: (o.hdr.sdr_nits > 0).then_some(o.hdr.sdr_nits),
            ..Monitor::default()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, x: i32, width: i32, scale: f64) -> Monitor {
        Monitor {
            name: name.into(),
            enabled: true,
            x,
            scale,
            mode: Some(Mode {
                width,
                height: 1080,
                refresh: 60000,
            }),
            ..Monitor::default()
        }
    }

    fn pair() -> Vec<Monitor> {
        // The external one listed first: "this" screen is still the laptop's.
        vec![
            monitor("DP-1", 0, 2560, 1.0),
            monitor("eDP-1", 2560, 1920, 1.25),
        ]
    }

    fn of<'a>(layout: &'a Layout, name: &str) -> &'a Setting {
        layout.iter().find(|s| s.name == name).unwrap()
    }

    #[test]
    fn the_four_choices() {
        let m = pair();
        let this = arrange(&m, Projection::ThisOnly);
        assert!(of(&this, "eDP-1").enabled && !of(&this, "DP-1").enabled);
        let second = arrange(&m, Projection::SecondOnly);
        assert!(!of(&second, "eDP-1").enabled && of(&second, "DP-1").enabled);
        assert_eq!(of(&second, "DP-1").x, 0);
        let extend = arrange(&m, Projection::Extend);
        assert_eq!((of(&extend, "eDP-1").x, of(&extend, "DP-1").x), (0, 1536));
        let copy = arrange(&m, Projection::Duplicate);
        assert_eq!(of(&copy, "DP-1").mirror_of.as_deref(), Some("eDP-1"));
        assert_eq!(of(&copy, "eDP-1").mirror_of, None);
    }

    #[test]
    fn a_single_screen_is_never_turned_off() {
        let one = vec![monitor("eDP-1", 0, 1920, 1.0)];
        assert!(arrange(&one, Projection::SecondOnly)[0].enabled);
    }

    #[test]
    fn the_choice_shown_matches_the_screens() {
        let mut m = pair();
        assert_eq!(projection_of(&m), Some(Projection::Extend));
        m[0].enabled = false;
        assert_eq!(projection_of(&m), Some(Projection::ThisOnly));
    }

    #[test]
    fn unconfirmed_changes_go_back_after_15_seconds() {
        let m = pair();
        let start = Instant::now();
        let mut undo = Undo::default();
        undo.apply(&m, arrange(&m, Projection::ThisOnly), start);
        undo.apply(&m, arrange(&m, Projection::SecondOnly), start);
        assert_eq!(undo.expire(start + Duration::from_secs(14)), None);
        assert_eq!(
            undo.expire(start + Duration::from_secs(15)),
            Some(current(&m))
        );
        assert_eq!(undo.expire(start + Duration::from_secs(16)), None);
        undo.apply(&m, arrange(&m, Projection::ThisOnly), start);
        assert_eq!(undo.confirm(), Some(arrange(&m, Projection::ThisOnly)));
        assert_eq!(undo.deadline(), None);
    }

    #[test]
    fn layouts_are_remembered_for_each_set() {
        let path = std::env::temp_dir().join(format!("nexus-screens-{}.json", std::process::id()));
        let m = pair();
        let mut store = Store::load(Some(path.clone()));
        store.put(&m, arrange(&m, Projection::Duplicate)).unwrap();
        let again = Store::load(Some(path.clone()));
        assert_eq!(again.get(&m), Some(&arrange(&m, Projection::Duplicate)));
        assert_eq!(again.get(&m[..1]), None);
        let mut swapped = m.clone();
        swapped.reverse();
        assert!(again.get(&swapped).is_some());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rotated_monitor_swaps_width_when_extending() {
        let mut m = pair();
        m[1].transform = "90".into();
        let extend = arrange(&m, Projection::Extend);
        // eDP-1 is 1920x1080 at 1.25 scale, rotated 90 -> width is 1080 / 1.25 = 864.
        assert_eq!((of(&extend, "eDP-1").x, of(&extend, "DP-1").x), (0, 864));
        assert_eq!(of(&extend, "eDP-1").transform, "90");
    }
}
