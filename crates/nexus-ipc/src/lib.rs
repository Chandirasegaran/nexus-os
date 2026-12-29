//! JSON lines over a Unix socket in `$XDG_RUNTIME_DIR`: one request per line,
//! one reply per line. After `Subscribe`, events arrive as further lines.

pub mod remote;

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
    /// The process it belongs to, 0 when unknown.
    #[serde(default)]
    pub pid: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Mode {
    pub width: i32,
    pub height: i32,
    /// Thousandths of a hertz.
    pub refresh: i32,
}

/// What `ConfigureOutputs` asks of one monitor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputSetting {
    pub name: String,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    #[serde(default)]
    pub mode: Option<Mode>,
    /// The connector this one shows a copy of.
    #[serde(default)]
    pub mirror_of: Option<String>,
    /// `"normal"`, `"90"`, `"180"`, or `"270"`.
    #[serde(default)]
    pub transform: Option<String>,
    /// The main screen: task bar and new windows go there first.
    #[serde(default)]
    pub primary: bool,
    /// Show this monitor in HDR. Left out: as it is now.
    #[serde(default)]
    pub hdr: Option<bool>,
    /// The nits of normal apps' white in HDR. Left out: as it is now.
    #[serde(default)]
    pub sdr_nits: Option<u32>,
}

/// What one monitor can do with HDR, and what it does.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hdr {
    pub on: bool,
    /// The monitor says it can show HDR; without that nothing is offered.
    #[serde(default)]
    pub reported: bool,
    /// The nits of normal apps' white while on.
    pub sdr_nits: u32,
    /// Why it cannot be turned on; `None` when it can.
    pub refusal: Option<String>,
}

fn yes() -> bool {
    true
}

fn normal() -> String {
    "normal".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputInfo {
    pub name: String,
    pub rect: Rect,
    pub work_area: Rect,
    pub scale: f64,
    pub workspaces: usize,
    pub active_workspace: usize,
    /// The windows of that workspace are joined.
    #[serde(default)]
    pub joined: bool,
    /// False for a connected monitor that is turned off. It and mirrors have
    /// an empty `rect` and no workspaces.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// From the monitor's own data, empty when it says nothing.
    #[serde(default)]
    pub make: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub serial: String,
    #[serde(default)]
    pub modes: Vec<Mode>,
    #[serde(default)]
    pub mode: Option<Mode>,
    #[serde(default)]
    pub mirror_of: Option<String>,
    /// `"normal"`, `"90"`, `"180"`, or `"270"`.
    #[serde(default = "normal")]
    pub transform: String,
    /// The main screen.
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub hdr: Hdr,
}

impl Default for OutputInfo {
    fn default() -> Self {
        Self {
            name: String::new(),
            rect: Rect::default(),
            work_area: Rect::default(),
            scale: 0.0,
            workspaces: 0,
            active_workspace: 0,
            joined: false,
            enabled: false,
            make: String::new(),
            model: String::new(),
            serial: String::new(),
            modes: Vec::new(),
            mode: None,
            mirror_of: None,
            transform: normal(),
            primary: false,
            hdr: Hdr::default(),
        }
    }
}

impl OutputInfo {
    /// A part of the desktop: lit, and not a copy of another.
    pub fn shows_desktop(&self) -> bool {
        self.enabled && self.mirror_of.is_none()
    }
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
    /// Colour temperature of the night light in kelvin, 0 when off.
    #[serde(default)]
    pub night_light: u32,
    /// Whether a Shift key is held, for clicks on panels without the keyboard.
    #[serde(default)]
    pub shift: bool,
    /// Whether Caps Lock is on, for password fields.
    #[serde(default)]
    pub caps: bool,
    /// Whether Num Lock is on.
    #[serde(default)]
    pub num: bool,
    /// Whether a touch screen is present.
    #[serde(default)]
    pub touch: bool,
    /// Where the pointer is, in desktop pixels.
    #[serde(default)]
    pub pointer: (i32, i32),
}

/// Synthetic input, accepted only when the compositor runs with
/// `NEXUS_TEST_INPUT=1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum TestInput {
    SwipeBegin { fingers: u32 },
    SwipeUpdate { dx: f64, dy: f64 },
    SwipeEnd { cancelled: bool },
    TouchDown { finger: u32, x: f64, y: f64 },
    TouchMotion { finger: u32, x: f64, y: f64 },
    TouchUp { finger: u32 },
}

/// A window and the place its small picture goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    pub id: u64,
    pub rect: Rect,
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
    /// Bring the asking program's own window forward: the one with this title,
    /// or else the one used last.
    Present {
        title: String,
    },
    /// Hand the next key combination to the asking program instead of acting
    /// on it: only while its Settings window has the keyboard and nothing is
    /// locked, for 10 seconds at most. Answered when it ends, with
    /// [`Reply::Keys`]. `on: false` ends it early.
    CaptureKeys {
        on: bool,
    },
    /// A token that lets the program about to be started come forward once.
    Pass,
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
    /// Draw these windows small and live over the asking shell's preview
    /// surface, at places inside it. An empty list ends it.
    Previews {
        items: Vec<Preview>,
    },
    SetIconRect {
        app_id: String,
        rect: Rect,
    },
    /// Run a shortcut action by name, as if its keys had been pressed.
    Action {
        name: String,
    },
    ReloadConfig,
    /// Join the windows of the workspace a screen shows, or separate them.
    ToggleJoin {
        output: String,
    },
    /// Set which monitors are lit, where, and which copy another. Applied as a
    /// whole or not at all; at least one monitor must stay lit.
    ConfigureOutputs {
        outputs: Vec<OutputSetting>,
    },
    /// Show each screen's number large on it for a few seconds.
    Identify,
    /// Warm the screens' colours to this temperature; 0 turns it off.
    NightLight {
        kelvin: u32,
        /// Show the screens in grey.
        #[serde(default)]
        grey: bool,
    },
    /// Turn the screens off, or on again. Any input also turns them on.
    Screens {
        on: bool,
    },
    /// Whether a person just pressed the key for a picture at once. True once
    /// for each press, and only for a moment after it.
    TakeSnapKey,
    /// Who is connected from another computer: [`Reply::Remote`].
    Remote,
    /// Start the remote desktop service; it leaves at once when it is off.
    RemoteStart,
    /// End the remote connection. Allowed to anyone: it only takes away.
    RemoteDisconnect,
    Test {
        input: TestInput,
    },
    /// Five more minutes for an app that has reached its limit for today.
    LimitMore {
        app: String,
    },
    /// No limit for this app until tomorrow.
    LimitOff {
        app: String,
    },
    /// Ask a window to close, as its own close button does, and keep the
    /// limit page away long enough to answer a question about saving.
    LimitClose {
        id: u64,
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
    Pass { token: String },
    /// The combination pressed, such as `super+shift+s`; none when the wait
    /// ended without one.
    Keys { combo: Option<String> },
    Remote { from: Option<String> },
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
    /// Something the window manager has to say, such as where a gap between
    /// joined windows went. `brief` ones are shown small and pass quickly.
    Notice {
        title: String,
        body: String,
        #[serde(default)]
        brief: bool,
    },
    /// A shortcut meant for the shell, such as `start` or `clipboard-history`.
    Action {
        name: String,
        /// The screen under the pointer, for keys that act on one screen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<String>,
    },
    /// Caps Lock or Num Lock was switched; only the one that changed is given.
    Lock {
        caps: Option<bool>,
        num: Option<bool>,
    },
    /// The screen was locked or unlocked, or the password window opened or closed.
    Guarded {
        on: bool,
    },
    /// Somebody connected from another computer, or left.
    Remote {
        from: Option<String>,
    },
    /// The window whose app has reached its limit and has the focus, or none.
    Limit {
        window: Option<u64>,
        app: String,
    },
    /// Time to look away, or to stand up.
    Break {
        stand: bool,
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

/// Bring one of this program's windows forward. A window cannot do that itself
/// on Wayland. Does not wait.
pub fn present(title: String) {
    std::thread::spawn(move || {
        // Under another window manager there is nobody to ask.
        let _ = Client::connect().and_then(|mut c| c.request(&Request::Present { title }));
    });
}

/// Give `command` leave to bring a window forward: with one already open it
/// could only wait behind the others.
pub fn pass_to(command: &mut std::process::Command) {
    let token = Client::connect().and_then(|mut c| {
        c.reader
            .get_ref()
            .set_read_timeout(Some(std::time::Duration::from_millis(300)))?;
        c.request(&Request::Pass)
    });
    for name in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
        match &token {
            Ok(Reply::Pass { token }) => command.env(name, token),
            // Not our own one, which is used up.
            _ => command.env_remove(name),
        };
    }
}

/// Where a program the person starts stands in the kernel's out-of-memory order,
/// from -1000 to 1000. The desktop stays at 0, so this one goes first.
pub const EXPENDABLE: &str = "200";

/// Let `command`, and all it starts, be ended before the desktop when memory
/// runs out (docs/low-memory.md). Raising the number needs no rights; if the
/// write fails, the program starts all the same.
pub fn expendable(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    let write = || {
        // SAFETY: open, write and close are async-signal-safe, the path and the
        // bytes are constants, and nothing is allocated between fork and exec.
        #[allow(unsafe_code)]
        unsafe {
            let fd = libc::open(
                c"/proc/self/oom_score_adj".as_ptr(),
                libc::O_WRONLY | libc::O_CLOEXEC,
            );
            if fd >= 0 {
                libc::write(fd, EXPENDABLE.as_ptr().cast(), EXPENDABLE.len());
                libc::close(fd);
            }
        }
        Ok(())
    };
    // SAFETY: the closure above keeps to async-signal-safe calls.
    #[allow(unsafe_code)]
    unsafe {
        command.pre_exec(write);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_the_person_starts_is_ended_before_the_desktop() {
        let adj = |mut command: std::process::Command| {
            let out = command.arg("/proc/self/oom_score_adj").output().unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        // As this process is: what the shell and the window manager keep.
        let own = adj(std::process::Command::new("cat"));
        assert_ne!(own, EXPENDABLE, "the test cannot tell the two apart");
        let mut started = std::process::Command::new("cat");
        expendable(&mut started);
        assert_eq!(adj(started), EXPENDABLE);
    }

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
            Request::Test {
                input: TestInput::TouchDown {
                    finger: 0,
                    x: 100.0,
                    y: 200.0,
                },
            },
            Request::ConfigureOutputs {
                outputs: vec![OutputSetting {
                    name: "eDP-1".into(),
                    enabled: true,
                    x: 0,
                    y: 0,
                    scale: 1.0,
                    mode: None,
                    mirror_of: None,
                    transform: Some("90".into()),
                    primary: false,
                    hdr: None,
                    sdr_nits: None,
                }],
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
                name: "start".into(),
                output: None,
            })
            .unwrap(),
            r#"{"event":"action","name":"start"}"#
        );
        assert_eq!(
            serde_json::to_string(&Event::Guarded { on: true }).unwrap(),
            r#"{"event":"guarded","on":true}"#
        );
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"nope"}"#).is_err());
    }
}
