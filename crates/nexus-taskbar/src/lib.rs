//! Windows 11-style taskbar state engine for NexusOS.

use shell_core::config::TaskbarAlign;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flyout {
    Start,
    Search,
    TaskView,
    Widgets,
    TrayOverflow,
    ControlCenter,
    Notifications,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowEntry {
    pub id: u64,
    pub app_id: String,
    pub title: String,
    pub minimized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppClickAction {
    Launch(String),
    Focus(u64),
    Minimize(u64),
    Restore(u64),
}

pub struct TaskbarState {
    pub align: TaskbarAlign,
    pub pinned: Vec<String>,
    pub windows: Vec<WindowEntry>,
    pub focused_window: Option<u64>,
    pub open_flyout: Option<Flyout>,
    restore_after_desktop: Vec<u64>,
}

impl Default for TaskbarState {
    fn default() -> Self {
        Self {
            align: TaskbarAlign::Center,
            pinned: vec![
                "nexus-files".into(),
                "nexus-terminal".into(),
                "org.nexusos.Settings".into(),
                "nexus-notes".into(),
                "nexus-taskman".into(),
                "nexus-calc".into(),
            ],
            windows: Vec::new(),
            focused_window: None,
            open_flyout: None,
            restore_after_desktop: Vec::new(),
        }
    }
}

impl TaskbarState {
    pub fn toggle_align(&mut self) {
        self.align = match self.align {
            TaskbarAlign::Center => TaskbarAlign::Left,
            TaskbarAlign::Left => TaskbarAlign::Center,
        };
    }

    pub fn toggle_flyout(&mut self, flyout: Flyout) {
        self.open_flyout = if self.open_flyout == Some(flyout) {
            None
        } else {
            Some(flyout)
        };
    }

    pub fn close_flyouts(&mut self) {
        self.open_flyout = None;
    }

    pub fn pin_app(&mut self, app_id: impl Into<String>) -> bool {
        let id = app_id.into();
        if id.trim().is_empty() || self.pinned.contains(&id) {
            return false;
        }
        self.pinned.push(id);
        true
    }

    pub fn unpin_app(&mut self, app_id: &str) -> bool {
        let before = self.pinned.len();
        self.pinned.retain(|p| p != app_id);
        self.pinned.len() < before
    }

    pub fn register_window(
        &mut self,
        id: u64,
        app_id: impl Into<String>,
        title: impl Into<String>,
    ) {
        if self.windows.iter().any(|w| w.id == id) {
            return;
        }
        self.windows.push(WindowEntry {
            id,
            app_id: app_id.into(),
            title: title.into(),
            minimized: false,
        });
        self.focused_window = Some(id);
        self.restore_after_desktop.clear();
    }

    pub fn close_window(&mut self, id: u64) -> bool {
        let before = self.windows.len();
        self.windows.retain(|w| w.id != id);
        self.restore_after_desktop.retain(|w| *w != id);
        if self.focused_window == Some(id) {
            self.focused_window = self
                .windows
                .iter()
                .rev()
                .find(|w| !w.minimized)
                .map(|w| w.id);
        }
        self.windows.len() < before
    }

    pub fn click_app(&mut self, app_id: &str) -> AppClickAction {
        self.close_flyouts();
        let matching: Vec<u64> = self
            .windows
            .iter()
            .filter(|w| w.app_id == app_id)
            .map(|w| w.id)
            .collect();

        let Some(&last_id) = matching.last() else {
            return AppClickAction::Launch(app_id.to_string());
        };

        let target_id = if let Some(fid) = self.focused_window {
            if matching.contains(&fid) {
                fid
            } else {
                last_id
            }
        } else {
            last_id
        };

        let w = self.windows.iter_mut().find(|w| w.id == target_id).unwrap();
        if w.minimized {
            w.minimized = false;
            self.focused_window = Some(target_id);
            AppClickAction::Restore(target_id)
        } else if self.focused_window == Some(target_id) {
            w.minimized = true;
            self.focused_window = self
                .windows
                .iter()
                .rev()
                .find(|w| !w.minimized)
                .map(|w| w.id);
            AppClickAction::Minimize(target_id)
        } else {
            self.focused_window = Some(target_id);
            AppClickAction::Focus(target_id)
        }
    }

    /// Windows-style Show Desktop sliver: minimizes visible windows, or restores the exact set minimized.
    pub fn toggle_show_desktop(&mut self) {
        self.close_flyouts();
        let any_visible = self.windows.iter().any(|w| !w.minimized);
        if any_visible {
            self.restore_after_desktop = self
                .windows
                .iter()
                .filter(|w| !w.minimized)
                .map(|w| w.id)
                .collect();
            for w in &mut self.windows {
                w.minimized = true;
            }
            self.focused_window = None;
        } else {
            let restore = std::mem::take(&mut self.restore_after_desktop);
            for w in &mut self.windows {
                if restore.contains(&w.id) || restore.is_empty() {
                    w.minimized = false;
                }
            }
            self.focused_window = self
                .windows
                .iter()
                .rev()
                .find(|w| !w.minimized)
                .map(|w| w.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flyouts_are_mutually_exclusive_and_toggle() {
        let mut tb = TaskbarState::default();
        tb.toggle_flyout(Flyout::Start);
        assert_eq!(tb.open_flyout, Some(Flyout::Start));
        tb.toggle_flyout(Flyout::ControlCenter);
        assert_eq!(tb.open_flyout, Some(Flyout::ControlCenter));
        tb.toggle_flyout(Flyout::ControlCenter);
        assert_eq!(tb.open_flyout, None);
    }

    #[test]
    fn click_app_lifecycle_launch_minimize_restore_focus() {
        let mut tb = TaskbarState::default();
        assert_eq!(
            tb.click_app("nexus-files"),
            AppClickAction::Launch("nexus-files".into())
        );

        tb.register_window(1, "nexus-files", "Home");
        assert_eq!(tb.click_app("nexus-files"), AppClickAction::Minimize(1));
        assert_eq!(tb.focused_window, None);
        assert_eq!(tb.click_app("nexus-files"), AppClickAction::Restore(1));
        assert_eq!(tb.focused_window, Some(1));

        tb.register_window(2, "nexus-terminal", "zsh");
        assert_eq!(tb.focused_window, Some(2));
        assert_eq!(tb.click_app("nexus-files"), AppClickAction::Focus(1));
    }

    #[test]
    fn show_desktop_remembers_previously_minimized_windows() {
        let mut tb = TaskbarState::default();
        tb.register_window(1, "nexus-files", "Home");
        tb.register_window(2, "nexus-calc", "Calc");
        tb.windows[0].minimized = true; // window 1 was already minimized

        tb.toggle_show_desktop();
        assert!(tb.windows.iter().all(|w| w.minimized));

        tb.toggle_show_desktop();
        assert!(tb.windows[0].minimized); // stays minimized
        assert!(!tb.windows[1].minimized); // restored
    }

    #[test]
    fn pin_and_unpin_edge_cases() {
        let mut tb = TaskbarState::default();
        assert!(!tb.pin_app("   "));
        assert!(!tb.pin_app("nexus-files")); // duplicate
        assert!(tb.pin_app("nexus-photos"));
        assert!(tb.unpin_app("nexus-photos"));
        assert!(!tb.unpin_app("nonexistent"));
    }

    #[test]
    fn close_nonexistent_and_focused_window() {
        let mut tb = TaskbarState::default();
        assert!(!tb.close_window(99));
        tb.register_window(1, "nexus-files", "A");
        tb.register_window(2, "nexus-notes", "B");
        assert!(tb.close_window(2));
        assert_eq!(tb.focused_window, Some(1));
    }
}
