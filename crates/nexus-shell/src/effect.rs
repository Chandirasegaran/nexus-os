//! What a click or a key can ask the shell to do.

use crate::{flyouts::Kind, session::Verb, sys};
use nexus_ipc::Request;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub enum Effect {
    /// Start an application by its desktop file id.
    Launch(String),
    /// A task bar button by app id, as if clicked in the bar.
    Task(String),
    /// Another window of a task bar program, as middle click does.
    TaskNew(String),
    Exec(Vec<String>),
    /// A command line typed by the user.
    Run(String),
    Ipc(Request),
    /// A window manager action by name.
    Action(String),
    Open(Kind),
    Cast(crate::cast::Act),
    Tray(crate::tray::Act),
    Close,
    Pin {
        id: String,
        taskbar: bool,
        on: bool,
    },
    Dark(bool),
    Dnd(bool),
    /// Network boost on or off, with the choice kept in the settings.
    Boost(bool),
    /// Use the connection with this UUID in Network boost, or leave it out.
    BoostUse(String, bool),
    /// Focus until this time, seconds since 1970; 0 ends it.
    Focus(i64),
    /// Hold back an app's messages during focus, or no longer.
    FocusHide(String),
    /// Another wallpaper picture on this screen.
    NextWallpaper(String),
    /// Take something off the list of recently used.
    Forget(nexus_config::used::Kind, String),
    /// Put text on the clipboard.
    Copy(String),
    /// Put a history entry on the clipboard and paste it.
    Paste(u64),
    PinClip(u64, bool),
    DeleteClip(u64),
    ClearClips,
    SkinTone(u8),
    City(Option<nexus_config::City>),
    Fahrenheit(bool),
    Align(nexus_config::Align),
    AutoHide(bool),
    /// Type text into the app that had the keyboard.
    Type(String),
    OpenPath(PathBuf),
    OpenUrl(String),
    Session(Verb),
    /// Do it without asking again.
    Confirmed(Verb),
    Dismiss(u32),
    ClearNotes,
    Invoke(u32, String),
    Chain(Vec<Effect>),
    /// A command for a system service.
    Sys(sys::Cmd),
    Airplane(bool),
    /// The night light tile: the other of what it is now.
    NightToggle,
    /// New night light settings.
    Night(nexus_config::NightLight),
    /// New hotspot settings; a running one is started again.
    Hotspot(nexus_system::hotspot::Settings),
    ForgetWifiFailure,
    PromptDone,
    Project(nexus_system::screens::Projection),
    Keep(bool),
    /// New order and sizes of the tiles; empty is the default.
    Tiles(Vec<nexus_config::Tile>),
    /// A screen's slider was moved; `None` is the built-in screen.
    Brightness {
        display: Option<u32>,
        percent: u8,
    },
    Together(bool),
    BatteryPercent(nexus_config::Percent),
    Osk(bool),
}

impl Effect {
    /// Whether doing this puts the open panel away first.
    pub fn closes_panel(&self) -> bool {
        matches!(
            self,
            Self::Launch(_)
                | Self::Task(_)
                | Self::TaskNew(_)
                | Self::Exec(_)
                | Self::Run(_)
                | Self::Action(_)
                | Self::OpenPath(_)
                | Self::OpenUrl(_)
                | Self::Session(_)
                | Self::Confirmed(_)
                | Self::Copy(_)
                | Self::Paste(_)
                | Self::Type(_)
                | Self::Osk(_)
        )
    }
}
