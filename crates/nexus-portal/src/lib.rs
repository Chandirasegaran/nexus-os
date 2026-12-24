//! What the portal, its chooser window and the shell's marks share.

pub mod asker;
pub mod capture;
pub mod inuse;
pub mod picker;
pub mod printing;

use serde::{Deserialize, Serialize};

/// Bus name, path and interface under which the portal tells the shell what
/// is being shared, and takes "Stop sharing".
pub const SHARES_NAME: &str = "org.freedesktop.impl.portal.desktop.nexus";
pub const SHARES_PATH: &str = "/org/nexusos/Portal";
pub const SHARES_INTERFACE: &str = "org.nexusos.Portal";

/// The screen recorder while it records: its bus name, path and what stops it.
pub mod recorder {
    pub const NAME: &str = "org.nexusos.Snip.Recording";
    pub const PATH: &str = "/org/nexusos/Snip";
    /// Its line in the in-use marks.
    pub const KEY: &str = "recording";

    pub fn stop() -> zbus::Result<()> {
        zbus::blocking::Connection::session()?.call_method(
            Some(NAME),
            PATH,
            Some(NAME),
            "Stop",
            &(),
        )?;
        Ok(())
    }
}

/// One running share.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Share {
    pub id: u64,
    /// The program that asked, 0 when unknown.
    pub pid: u32,
    pub app_id: String,
    pub name: String,
    /// The screen's or window's name.
    pub target: String,
    pub window: bool,
    /// Seconds since 1970.
    pub since: u64,
}

/// Something that can be captured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Target {
    Screen {
        name: String,
    },
    /// `id` is the window's `ext-foreign-toplevel` identifier.
    Window {
        id: String,
        app_id: String,
        title: String,
    },
}

/// What the chooser window is asked to do, as one argument.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "kebab-case")]
pub enum Question {
    /// Which screen or window to share, or to take a picture of.
    Source {
        app_id: String,
        name: String,
        screens: bool,
        windows: bool,
        /// The program wants to be remembered; offer to.
        remember: bool,
        /// For a screenshot, not a share.
        picture: bool,
    },
    /// A yes or no.
    Permission {
        name: String,
        title: String,
        subtitle: String,
        body: String,
        grant: String,
        deny: String,
    },
}

/// What it answers, as one line on standard output. No line means "no".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "kebab-case")]
pub enum Answer {
    Source { target: Target, remember: bool },
    Yes,
}
