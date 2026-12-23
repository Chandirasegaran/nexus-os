//! JSON lines over a Unix socket in `$XDG_RUNTIME_DIR`: one request per line,
//! one reply per line. After `Subscribe`, events arrive as further lines.

use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
};

/// Environment variable naming the socket, set for programs the compositor starts.
pub const SOCKET_ENV: &str = "NEXUS_SOCKET";
/// Longest line either side accepts.
pub const MAX_LINE: usize = 256 * 1024;

/// Where the compositor for Wayland display `display` listens.
pub fn socket_path(display: &str) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(dir).join(format!("nexus-{display}.sock")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub title: String,
    pub app_id: String,
    pub output: String,
    /// Index of its workspace on that output, from 0.
    pub workspace: usize,
    /// The window including our title bar.
    pub rect: Rect,
    /// `floating`, `snapped-*`, `maximized` or `fullscreen`.
    pub state: String,
    pub focused: bool,
    pub minimized: bool,
    pub above: bool,
    pub x11: bool,
    /// Whether we draw its title bar.
    pub decorated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputInfo {
    pub name: String,
    pub rect: Rect,
    pub work_area: Rect,
    pub scale: f64,
    pub workspaces: usize,
    pub active_workspace: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub frames: u64,
    pub windows: usize,
    pub closing: usize,
    pub overview: bool,
    pub switcher: bool,
    pub locked: bool,
    pub show_desktop: bool,
    pub layout: String,
    pub xwayland_display: Option<u32>,
}

/// Synthetic input, accepted only when the compositor runs with
/// `NEXUS_TEST_INPUT=1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum TestInput {
    SwipeBegin { fingers: u32 },
    SwipeUpdate { dx: f64, dy: f64 },
    SwipeEnd { cancelled: bool },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Request {
    Windows,
    Outputs,
    Stats,
    /// Receive `Event` lines from now on.
    Subscribe,
    Focus {
        id: u64,
    },
    Close {
        id: u64,
    },
    Minimize {
        id: u64,
    },
    Restore {
        id: u64,
    },
    Maximize {
        id: u64,
        on: bool,
    },
    /// Move and size a window (outer rectangle).
    Move {
        id: u64,
        rect: Rect,
    },
    MoveToWorkspace {
        id: u64,
        index: usize,
    },
    SwitchWorkspace {
        index: usize,
    },
    /// Where a minimized window of `app_id` should travel to.
    SetIconRect {
        app_id: String,
        rect: Rect,
    },
    /// Run a shortcut action by name, as if its keys had been pressed.
    Action {
        name: String,
    },
    ReloadConfig,
    /// Turn the screens off, or on again. Any input also turns them on.
    Screens {
        on: bool,
    },
    Test {
        input: TestInput,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "kebab-case")]
pub enum Reply {
    Ok,
    Error { message: String },
    Windows { windows: Vec<WindowInfo> },
    Outputs { outputs: Vec<OutputInfo> },
    Stats { stats: Stats },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum Event {
    Windows {
        windows: Vec<WindowInfo>,
    },
    Outputs {
        outputs: Vec<OutputInfo>,
    },
    /// A window is being dragged by its title, or has been let go.
    Drag {
        on: bool,
    },
    /// A shortcut meant for the shell, such as `start` or `clipboard-history`.
    Action {
        name: String,
    },
}

/// A blocking client connection.
pub struct Client {
    reader: BufReader<UnixStream>,
}

impl Client {
    /// Connect using `$NEXUS_SOCKET`, or the socket of `$WAYLAND_DISPLAY`.
    pub fn connect() -> io::Result<Self> {
        let path = std::env::var_os(SOCKET_ENV)
            .map(PathBuf::from)
            .or_else(|| socket_path(&std::env::var("WAYLAND_DISPLAY").ok()?))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no compositor socket"))?;
        Ok(Self {
            reader: BufReader::new(UnixStream::connect(path)?),
        })
    }

    pub fn send(&mut self, request: &Request) -> io::Result<()> {
        let mut line = serde_json::to_vec(request)?;
        line.push(b'\n');
        self.reader.get_mut().write_all(&line)
    }

    /// The next line, or `None` when the compositor closes the connection.
    pub fn line(&mut self) -> io::Result<Option<String>> {
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        line.truncate(line.trim_end().len());
        Ok(Some(line))
    }

    pub fn request(&mut self, request: &Request) -> io::Result<Reply> {
        self.send(request)?;
        let line = self
            .line()?
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        Ok(serde_json::from_str(&line)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip_as_single_lines() {
        for request in [
            Request::Windows,
            Request::Maximize { id: 3, on: true },
            Request::SetIconRect {
                app_id: "a\nb".into(),
                rect: Rect {
                    x: 1,
                    y: 2,
                    w: 3,
                    h: 4,
                },
            },
            Request::Test {
                input: TestInput::SwipeUpdate { dx: 1.5, dy: -2.0 },
            },
        ] {
            let line = serde_json::to_string(&request).unwrap();
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), request);
        }
    }

    #[test]
    fn wire_names_are_stable() {
        assert_eq!(
            serde_json::to_string(&Request::SwitchWorkspace { index: 2 }).unwrap(),
            r#"{"cmd":"switch-workspace","index":2}"#
        );
        assert_eq!(
            serde_json::to_string(&Event::Action {
                name: "start".into()
            })
            .unwrap(),
            r#"{"event":"action","name":"start"}"#
        );
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"nope"}"#).is_err());
    }
}
