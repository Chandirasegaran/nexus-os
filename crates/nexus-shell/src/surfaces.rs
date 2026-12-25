//! The shell's layer surfaces and where each one sits.

use iced_layershell::reexport::{
    Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    TopBar,
    TaskBar,
    /// The full free area of a screen, holding the open panel.
    Overlay,
    Toasts,
    Osd,
    Preview,
    Flash,
    Mark,
    Keyboard,
}

pub const TOP_BAR: u32 = 40;
pub const TOAST_WIDTH: u32 = 344;

fn on(output: Option<&str>) -> OutputOption {
    match output {
        Some(name) if !name.is_empty() => OutputOption::OutputName(name.to_owned()),
        _ => OutputOption::Active,
    }
}

/// The wanted monitor, told twice. The toolkit only knows a monitor's name a
/// moment after it appears, and until then asks for none, which would put a
/// new screen's bars on the one in use. The compositor reads it from here.
fn named(namespace: &str, output: Option<&str>) -> String {
    match output {
        Some(name) if !name.is_empty() => format!("{namespace}@{name}"),
        _ => namespace.to_owned(),
    }
}

fn base(role: Role, output: Option<&str>) -> NewLayerShellSettings {
    let namespace = match role {
        Role::TopBar => "nexus-topbar",
        Role::TaskBar => "nexus-taskbar",
        Role::Overlay => "nexus-flyout",
        Role::Toasts => "nexus-toasts",
        Role::Osd => "nexus-osd",
        Role::Preview => "nexus-preview",
        Role::Flash => "nexus-flash",
        Role::Mark => "nexus-mark",
        Role::Keyboard => "nexus-keyboard",
    };
    NewLayerShellSettings {
        size: None,
        layer: Layer::Overlay,
        anchor: Anchor::empty(),
        exclusive_zone: Some(0),
        margin: None,
        keyboard_interactivity: KeyboardInteractivity::None,
        output_option: on(output),
        events_transparent: false,
        namespace: Some(named(namespace, output)),
    }
}

pub fn top_bar(output: &str) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, TOP_BAR)),
        layer: Layer::Top,
        anchor: Anchor::Top | Anchor::Left | Anchor::Right,
        exclusive_zone: Some(TOP_BAR as i32),
        ..base(Role::TopBar, Some(output))
    }
}

/// `shown` is its height now; an auto-hidden bar is a thin strip that
/// reserves no room.
pub fn task_bar(output: &str, shown: u32, reserve: u32) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, shown)),
        layer: Layer::Top,
        anchor: Anchor::Bottom | Anchor::Left | Anchor::Right,
        exclusive_zone: Some(reserve as i32),
        ..base(Role::TaskBar, Some(output))
    }
}

pub fn overlay(output: Option<&str>) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, 0)),
        anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
        keyboard_interactivity: KeyboardInteractivity::Exclusive,
        ..base(Role::Overlay, output)
    }
}

pub fn toasts(height: u32) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((TOAST_WIDTH, height)),
        anchor: Anchor::Bottom | Anchor::Right,
        margin: Some((0, 12, 12, 0)),
        ..base(Role::Toasts, None)
    }
}

/// A notice: at the top for the charger, at the bottom for the rest.
pub fn osd(top: bool) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((crate::notice::WIDTH, crate::notice::HEIGHT)),
        anchor: if top { Anchor::Top } else { Anchor::Bottom },
        events_transparent: true,
        ..base(Role::Osd, None)
    }
}

/// Over everything for a moment, for people who do not hear the sounds.
pub fn flash() -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, 0)),
        anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
        events_transparent: true,
        ..base(Role::Flash, None)
    }
}

/// The in-use pill or dot: `margin` is from the top and the right.
pub fn mark(output: &str, size: (u32, u32), margin: (i32, i32)) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some(size),
        anchor: Anchor::Top | Anchor::Right,
        margin: Some((margin.0, margin.1, 0, 0)),
        exclusive_zone: Some(-1),
        ..base(Role::Mark, Some(output))
    }
}

/// The list behind the pill: the whole screen, so that a click beside it
/// closes it.
pub fn mark_list(output: &str) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, 0)),
        anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
        exclusive_zone: Some(-1),
        keyboard_interactivity: KeyboardInteractivity::Exclusive,
        ..base(Role::Mark, Some(output))
    }
}

pub fn preview(output: &str, left: i32, width: u32, height: u32) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((width, height)),
        anchor: Anchor::Bottom | Anchor::Left,
        margin: Some((0, 0, 8, left)),
        ..base(Role::Preview, Some(output))
    }
}

/// On-screen keyboard along the bottom of `output`, reserving its height and
/// never taking keyboard focus.
pub fn keyboard(output: &str, height: u32) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, height)),
        layer: Layer::Top,
        anchor: Anchor::Bottom | Anchor::Left | Anchor::Right,
        exclusive_zone: Some(height as i32),
        ..base(Role::Keyboard, Some(output))
    }
}

/// The page over an app past its limit, on the app's window.
pub fn limit(
    output: &str,
    size: (u32, u32),
    at: (i32, i32),
    layer: Layer,
) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some(size),
        layer,
        anchor: Anchor::Top | Anchor::Left,
        margin: Some((at.1, 0, 0, at.0)),
        exclusive_zone: Some(-1),
        keyboard_interactivity: KeyboardInteractivity::Exclusive,
        namespace: Some(named("nexus-limit", Some(output))),
        // The role only fills in what is not said here.
        ..base(Role::Overlay, Some(output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_for_a_screen_says_which() {
        let namespace = |s: NewLayerShellSettings| s.namespace.unwrap();
        assert_eq!(namespace(top_bar("HDMI-A-1")), "nexus-topbar@HDMI-A-1");
        assert_eq!(namespace(task_bar("eDP-1", 48, 48)), "nexus-taskbar@eDP-1");
        assert_eq!(namespace(osd(true)), "nexus-osd");
    }
}
