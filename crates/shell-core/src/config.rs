//! Shared user configuration for NexusOS desktop components.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarAlign {
    Center,
    Left,
}

#[derive(Debug, Clone)]
pub struct NexusConfig {
    pub taskbar_align: TaskbarAlign,
    pub animations_enabled: bool,
    pub default_session: &'static str,
}

impl Default for NexusConfig {
    fn default() -> Self {
        Self {
            taskbar_align: TaskbarAlign::Center,
            animations_enabled: true,
            default_session: "nexus-comp",
        }
    }
}
