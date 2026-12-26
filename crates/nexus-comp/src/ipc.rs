//! The server side of `nexus-ipc`.

use crate::{state::Nexus, window::Place};
use nexus_ipc::{Event, MAX_LINE, OutputInfo, Rect, Reply, Request, Stats, TestInput, WindowInfo};
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic};
use smithay::wayland::xdg_activation::XdgActivationTokenData;
use std::{
    collections::HashMap,
    ffi::OsStr,
    io::{self, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_CLIENTS: usize = 32;

/// Marks the tokens given out here.
pub struct Passed;

struct Peer {
    stream: UnixStream,
    subscribed: bool,
    pid: i32,
}

pub struct Ipc {
    path: PathBuf,
    peers: HashMap<u64, Peer>,
    next: u64,
    published: (Vec<WindowInfo>, Vec<OutputInfo>),
    /// What subscribers were last told about the screen being locked or guarded.
    guarded: bool,
    /// Caps Lock and Num Lock as last seen.
    locks: (bool, bool),
    /// When the key for a picture at once was pressed, until it is used.
    snap_key: Option<Instant>,
}

/// How long after its key the Snipping Tool may take a picture unasked: time
/// for the program to start on a busy machine.
const SNAP_KEY: Duration = Duration::from_secs(3);

impl Ipc {
    pub fn new(
        handle: &LoopHandle<'static, Nexus>,
        display: &OsStr,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let path = nexus_ipc::socket_path(&display.to_string_lossy())
            .ok_or("XDG_RUNTIME_DIR is not set")?;
        // The Wayland socket name is ours, so any file here is a leftover.
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        handle.insert_source(
            Generic::new(listener, Interest::READ, Mode::Level),
            |_, listener, state: &mut Nexus| {
                while let Ok((stream, _)) = listener.accept() {
                    state.ipc_accept(stream);
                }
                Ok(PostAction::Continue)
            },
        )?;
        Ok(Self {
            path,
            peers: HashMap::new(),
            next: 0,
            published: Default::default(),
            guarded: false,
            locks: (false, false),
            snap_key: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn send(&mut self, id: u64, line: &[u8]) {
        let Some(peer) = self.peers.get_mut(&id) else {
            return;
        };
        // A reader too slow to keep its socket buffer open is dropped rather
        // than ever making the compositor wait.
        if peer.stream.write_all(line).is_err() {
            let _ = peer.stream.shutdown(std::net::Shutdown::Both);
            self.peers.remove(&id);
        }
    }

    pub(crate) fn broadcast(&mut self, event: &Event) {
        let Ok(mut line) = serde_json::to_vec(event) else {
            return;
        };
        line.push(b'\n');
        let ids: Vec<u64> = self
            .peers
            .iter()
            .filter(|(_, p)| p.subscribed)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.send(id, &line);
        }
    }

    /// One line to one connection.
    pub fn reply(&mut self, id: u64, reply: &Reply) {
        if let Ok(mut out) = serde_json::to_vec(reply) {
            out.push(b'\n');
            self.send(id, &out);
        }
    }

    /// Forward a shortcut to the shell.
    pub fn action(&mut self, name: &str) {
        self.action_on(name, None);
    }

    /// As [`Ipc::action`], naming the screen it is meant for.
    pub fn action_on(&mut self, name: &str, output: Option<String>) {
        self.broadcast(&Event::Action {
            name: name.into(),
            output,
        });
    }

    /// A key ran `action`: remember it if it is the one for a picture.
    pub fn key_ran(&mut self, action: &crate::shortcuts::Action) {
        if matches!(action, crate::shortcuts::Action::Shell(name) if name == "screenshot-screen") {
            self.snap_key = Some(Instant::now());
        }
    }

    /// Note what is switched on without saying so.
    pub fn locks_quietly(&mut self, caps: bool, num: bool) {
        self.locks = (caps, num);
    }

    /// Say which of Caps Lock and Num Lock was switched.
    pub fn locks(&mut self, caps: bool, num: bool) {
        let was = std::mem::replace(&mut self.locks, (caps, num));
        let (caps, num) = (
            (was.0 != caps).then_some(caps),
            (was.1 != num).then_some(num),
        );
        if caps.is_some() || num.is_some() {
            self.broadcast(&Event::Lock { caps, num });
        }
    }
}

impl Drop for Ipc {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The process at the other end, when it is the same user's.
fn own_process(stream: &UnixStream) -> Option<i32> {
    let c = rustix::net::sockopt::socket_peercred(stream).ok()?;
    (c.uid == rustix::process::getuid()).then(|| c.pid.as_raw_nonzero().get())
}

impl Nexus {
    fn ipc_accept(&mut self, stream: UnixStream) {
        let Some(pid) = own_process(&stream) else {
            return;
        };
        if self.ipc.peers.len() >= MAX_CLIENTS {
            return;
        }
        let (Ok(()), Ok(reader)) = (stream.set_nonblocking(true), stream.try_clone()) else {
            return;
        };
        self.ipc.next += 1;
        let id = self.ipc.next;
        self.ipc.peers.insert(
            id,
            Peer {
                stream,
                subscribed: false,
                pid,
            },
        );
        let mut buffer = Vec::new();
        let inserted = self.handle.insert_source(
            Generic::new(reader, Interest::READ, Mode::Level),
            move |_, stream, state: &mut Nexus| {
                let mut chunk = [0u8; 4096];
                let mut reader: &UnixStream = stream;
                match reader.read(&mut chunk) {
                    Ok(0) => {}
                    Ok(n) => {
                        buffer.extend_from_slice(&chunk[..n]);
                        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                            let line: Vec<u8> = buffer.drain(..=end).collect();
                            state.ipc_line(id, &line);
                        }
                        if buffer.len() <= MAX_LINE && state.ipc.peers.contains_key(&id) {
                            return Ok(PostAction::Continue);
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        return Ok(PostAction::Continue);
                    }
                    Err(_) => {}
                }
                state.ipc.peers.remove(&id);
                state.recording_gone(id);
                Ok(PostAction::Remove)
            },
        );
        if inserted.is_err() {
            self.ipc.peers.remove(&id);
        }
    }

    fn present(&mut self, pid: Option<i32>, title: &str) -> Reply {
        // The one on top last.
        let mine = self
            .windows
            .iter()
            .filter(|w| Some(w.pid(&self.display)) == pid);
        let found = mine
            .max_by_key(|w| w.title == title)
            .map(|w| w.id)
            .filter(|_| !self.locked);
        match found {
            Some(id) => {
                self.activate(id);
                Reply::Ok
            }
            None => Reply::Error {
                message: "no window to show".into(),
            },
        }
    }

    fn ipc_line(&mut self, id: u64, line: &[u8]) {
        let reply = match serde_json::from_slice::<Request>(line) {
            Ok(Request::Subscribe) => {
                if let Some(peer) = self.ipc.peers.get_mut(&id) {
                    peer.subscribed = true;
                }
                self.wellbeing_tell_again();
                Reply::Ok
            }
            Ok(Request::Present { title }) => {
                let pid = self.ipc.peers.get(&id).map(|p| p.pid);
                self.present(pid, &title)
            }
            Ok(Request::CaptureKeys { on }) => {
                let Some(pid) = self.ipc.peers.get(&id).map(|p| p.pid) else {
                    return;
                };
                if on {
                    match self.start_recording(id, pid) {
                        // Answered when the keys are pressed or the wait ends.
                        Ok(()) => return,
                        Err(reply) => reply,
                    }
                } else {
                    self.stop_recording(pid);
                    Reply::Ok
                }
            }
            Ok(request) => self.ipc_request(request),
            Err(err) => Reply::Error {
                message: err.to_string(),
            },
        };
        self.ipc.reply(id, &reply);
    }

    fn ipc_request(&mut self, request: Request) -> Reply {
        let unknown = |id: u64| Reply::Error {
            message: format!("no window {id}"),
        };
        // While locked, only what a lock screen may need: looking, the screens'
        // power and layout, night light and the settings file.
        // Test fingers stand for hardware, which a lock does not take away.
        let hardware = self.config.test_input
            && matches!(
                request,
                Request::Test {
                    input: TestInput::TouchDown { .. }
                        | TestInput::TouchMotion { .. }
                        | TestInput::TouchUp { .. }
                }
            );
        if self.guarded()
            && !hardware
            && !matches!(
                request,
                Request::Windows
                    | Request::Outputs
                    | Request::Stats
                    | Request::Subscribe
                    | Request::Screens { .. }
                    | Request::NightLight { .. }
                    // A change of screens nobody confirmed goes back; the lock
                    // covers whatever screens there are.
                    | Request::ConfigureOutputs { .. }
                    | Request::ReloadConfig
                    // None of these shows or does anything of the desktop.
                    | Request::Remote
                    | Request::RemoteStart
                    | Request::RemoteDisconnect
            )
        {
            return Reply::Error {
                message: "bad action, or the screen is locked".into(),
            };
        }
        match request {
            Request::Windows => Reply::Windows {
                windows: self.window_list(),
            },
            Request::Outputs => Reply::Outputs {
                outputs: self.output_list(),
            },
            Request::Stats => {
                let stats = Stats {
                    pointer: self.pointer_location().to_i32_round().into(),
                    frames: self.frames,
                    windows: self.windows.len(),
                    closing: self.closing.len(),
                    overview: self.overview_open(),
                    switcher: self.switcher.is_some(),
                    locked: self.locked,
                    show_desktop: !self.desktop_hidden.is_empty(),
                    layout: self.layout_name(),
                    xwayland_display: self.x_display,
                    night_light: self.night,
                    shift: self
                        .seat
                        .get_keyboard()
                        .is_some_and(|k| k.modifier_state().shift),
                    caps: self
                        .seat
                        .get_keyboard()
                        .is_some_and(|k| k.modifier_state().caps_lock),
                    num: self.num_lock(),
                    touch: self.has_touch(),
                };
                Reply::Stats { stats }
            }
            Request::ToggleJoin { output } => {
                match self.screens.iter().position(|s| s.name() == output) {
                    Some(si) => {
                        self.join_toggle(si);
                        Reply::Ok
                    }
                    None => Reply::Error {
                        message: "no such screen".into(),
                    },
                }
            }
            Request::Subscribe => Reply::Ok,
            Request::Remote => Reply::Remote {
                from: self.remote_from(),
            },
            Request::RemoteStart => {
                self.start_remote();
                Reply::Ok
            }
            Request::RemoteDisconnect => {
                self.remote_disconnect();
                Reply::Ok
            }
            Request::Screens { on } => {
                crate::backend::drm::set_screens(self, on);
                Reply::Ok
            }
            Request::Identify => {
                self.identify_screens();
                Reply::Ok
            }
            Request::ConfigureOutputs { outputs } => match self.configure_outputs(outputs) {
                Ok(()) => Reply::Ok,
                Err(message) => Reply::Error { message },
            },
            Request::NightLight { kelvin, grey } => {
                let kelvin = match kelvin {
                    0 | 6500.. => 0,
                    k => k.max(1000),
                };
                if self.night != kelvin || self.grey != grey {
                    self.night = kelvin;
                    self.grey = grey;
                    if !grey {
                        self.gfx.grey.clear();
                    }
                    self.schedule_redraw();
                }
                Reply::Ok
            }
            Request::TakeSnapKey => match self.ipc.snap_key.take() {
                Some(at) if at.elapsed() < SNAP_KEY && !self.guarded() => Reply::Ok,
                _ => Reply::Error {
                    message: "no key was pressed for a picture".into(),
                },
            },
            Request::LimitMore { app } => {
                self.wellbeing_more(&app);
                Reply::Ok
            }
            Request::LimitOff { app } => {
                self.wellbeing_off_today(&app);
                Reply::Ok
            }
            Request::LimitClose { id } => {
                self.wellbeing_close(id);
                Reply::Ok
            }
            Request::ReloadConfig => {
                self.reload_config();
                Reply::Ok
            }
            Request::Action { name } => match crate::shortcuts::Action::parse(&name) {
                Some(action) if !self.locked => {
                    self.run_action(&action);
                    Reply::Ok
                }
                _ => Reply::Error {
                    message: "bad action, or the screen is locked".into(),
                },
            },
            Request::SwitchWorkspace { index } => {
                let si = self.current_screen();
                self.switch_workspace(si, index);
                Reply::Ok
            }
            Request::Previews { items } => {
                self.previews = items.into_iter().take(12).collect();
                self.schedule_redraw();
                Reply::Ok
            }
            Request::SetIconRect { app_id, rect } => {
                if self.icon_rects.len() < 256 || self.icon_rects.contains_key(&app_id) {
                    self.icon_rects.insert(
                        app_id,
                        smithay::utils::Rectangle::new(
                            (rect.x, rect.y).into(),
                            (rect.w.clamp(1, 4096), rect.h.clamp(1, 4096)).into(),
                        ),
                    );
                }
                Reply::Ok
            }
            // Answered in `ipc_line`, which knows who asks.
            Request::Present { .. } | Request::CaptureKeys { .. } => Reply::Ok,
            Request::Pass => {
                let data = XdgActivationTokenData::default();
                data.user_data.insert_if_missing_threadsafe(|| Passed);
                let (token, _) = self.activation_state.create_external_token(data);
                Reply::Pass {
                    token: token.as_str().to_owned(),
                }
            }
            Request::Test { input } => {
                if !self.config.test_input {
                    return Reply::Error {
                        message: "test input is off".into(),
                    };
                }
                let time = self.now().as_millis() as u32;
                match input {
                    TestInput::SwipeBegin { fingers } => {
                        self.gesture_screen = None;
                        self.swipe_begin(fingers, time);
                    }
                    TestInput::SwipeUpdate { dx, dy } => self.swipe_update(dx, dy, time),
                    TestInput::SwipeEnd { cancelled } => self.swipe_end(cancelled, time),
                    TestInput::TouchDown { finger, x, y } => {
                        if !x.is_finite() || !y.is_finite() {
                            return Reply::Error {
                                message: "bad touch position".into(),
                            };
                        }
                        self.activity();
                        self.touch_down(Some(finger).into(), (x, y).into(), time);
                        self.touch_frame();
                    }
                    TestInput::TouchMotion { finger, x, y } => {
                        if !x.is_finite() || !y.is_finite() {
                            return Reply::Error {
                                message: "bad touch position".into(),
                            };
                        }
                        self.activity();
                        self.touch_motion(Some(finger).into(), (x, y).into(), time);
                        self.touch_frame();
                    }
                    TestInput::TouchUp { finger } => {
                        self.activity();
                        self.touch_up(Some(finger).into(), time);
                        self.touch_frame();
                    }
                }
                Reply::Ok
            }
            Request::Focus { id } if self.window(id).is_some() && !self.locked => {
                self.activate(id);
                Reply::Ok
            }
            Request::Close { id } if self.window(id).is_some() => {
                self.close_window(id);
                Reply::Ok
            }
            Request::Minimize { id } if self.window(id).is_some() => {
                self.set_minimized(id, true);
                Reply::Ok
            }
            Request::Restore { id } if self.window(id).is_some() => {
                self.set_minimized(id, false);
                self.focus(Some(id));
                Reply::Ok
            }
            Request::Maximize { id, on } if self.window(id).is_some() => {
                self.set_maximized(id, on);
                Reply::Ok
            }
            Request::Move { id, rect } if self.window(id).is_some() => {
                let floor = self.minimum_size();
                if let Some(w) = self.window_mut(id) {
                    let top = w.top();
                    let (min, max) = w.limits();
                    let size = (
                        crate::layout::clamp_len(rect.w, min.w.max(floor.w), max.w),
                        crate::layout::clamp_len(rect.h.saturating_sub(top), min.h.max(1), max.h),
                    );
                    w.floating = smithay::utils::Rectangle::new(
                        (
                            rect.x.clamp(-16_000, 16_000),
                            rect.y.clamp(-16_000, 16_000) + top,
                        )
                            .into(),
                        size.into(),
                    );
                    w.place = Place::Floating;
                }
                self.arrange(id, true);
                Reply::Ok
            }
            Request::MoveToWorkspace { id, index } if self.window(id).is_some() => {
                self.move_to_workspace(id, index);
                Reply::Ok
            }
            Request::Focus { id }
            | Request::Close { id }
            | Request::Minimize { id }
            | Request::Restore { id }
            | Request::Maximize { id, .. }
            | Request::Move { id, .. }
            | Request::MoveToWorkspace { id, .. } => unknown(id),
        }
    }

    fn window_list(&self) -> Vec<WindowInfo> {
        self.windows
            .iter()
            .filter(|w| w.mapped)
            .map(|w| {
                let r = w.outer();
                let screen = &self.screens[self.screen_index(&w.screen)];
                WindowInfo {
                    id: w.id,
                    title: w.title.clone(),
                    app_id: w.app_id.clone(),
                    output: w.screen.clone(),
                    workspace: screen.workspaces.index_of(w.workspace).unwrap_or(0),
                    rect: Rect {
                        x: r.loc.x,
                        y: r.loc.y,
                        w: r.size.w,
                        h: r.size.h,
                    },
                    state: match w.place {
                        _ if w.fullscreen => "fullscreen".into(),
                        Place::Floating => "floating".into(),
                        Place::Joined => "joined".into(),
                        Place::Maximized => "maximized".into(),
                        Place::Snapped(z) => format!("snapped-{}", z.name()),
                    },
                    focused: self.focused == Some(w.id),
                    minimized: w.minimized,
                    above: w.above,
                    x11: w.is_x11(),
                    decorated: w.decorated(),
                    pid: w.pid(&self.display),
                }
            })
            .collect()
    }

    fn output_list(&self) -> Vec<OutputInfo> {
        let rect = |r: crate::layout::Rect| Rect {
            x: r.loc.x,
            y: r.loc.y,
            w: r.size.w,
            h: r.size.h,
        };
        let monitors = crate::backend::monitors(self);
        let about = |name: &str| monitors.iter().find(|m| m.name == name).cloned();
        let mut list: Vec<OutputInfo> = self
            .screens
            .iter()
            .map(|s| {
                let name = s.name();
                let info = about(&name).unwrap_or_default();
                let hdr = self.hdr_info(&name, &info);
                OutputInfo {
                    rect: rect(s.rect()),
                    work_area: rect(s.work_area()),
                    scale: s.output.current_scale().fractional_scale(),
                    workspaces: s.workspaces.len(),
                    active_workspace: s.workspaces.active(),
                    joined: s.joins.contains_key(&s.workspaces.active_id()),
                    enabled: true,
                    make: info.make,
                    model: info.model,
                    serial: info.serial,
                    modes: info.modes,
                    mode: s.output.current_mode().map(|m| nexus_ipc::Mode {
                        width: m.size.w,
                        height: m.size.h,
                        refresh: m.refresh,
                    }),
                    mirror_of: None,
                    primary: self.wanted.get(&name).is_some_and(|w| w.primary),
                    transform: crate::monitors::transform_name(s.output.current_transform())
                        .to_owned(),
                    hdr,
                    name,
                }
            })
            .collect();
        // Monitors that are connected but off, or showing a copy.
        let names: Vec<String> = monitors.iter().map(|m| m.name.clone()).collect();
        let roles = crate::monitors::roles(&names, &self.wanted);
        for (info, role) in monitors.into_iter().zip(roles) {
            if list.iter().any(|o| o.name == info.name) {
                continue;
            }
            let mirror_of = match &role {
                crate::monitors::Role::Mirror(of) => Some(of.clone()),
                _ => None,
            };
            let transform = crate::monitors::transform_name(self.transform_of(&info.name)).to_owned();
            let hdr = self.hdr_info(&info.name, &info);
            list.push(OutputInfo {
                scale: self.scale_of(&info.name),
                enabled: role != crate::monitors::Role::Off,
                mirror_of,
                hdr,
                name: info.name,
                make: info.make,
                model: info.model,
                serial: info.serial,
                modes: info.modes,
                mode: info.mode,
                transform,
                ..OutputInfo::default()
            });
        }
        // The main screen first: the desktop puts its task bar on the first.
        list.sort_by_key(|o| !o.primary);
        list
    }

    fn hdr_info(&self, name: &str, monitor: &crate::monitors::Info) -> nexus_ipc::Hdr {
        nexus_ipc::Hdr {
            on: self.hdr.sdr(name).is_some(),
            sdr_nits: self
                .hdr_wanted(name)
                .or_else(|| self.wanted.get(name).and_then(|w| w.sdr_nits))
                .or_else(|| self.config.monitors.get(name).and_then(|c| c.sdr_nits))
                .unwrap_or(crate::hdr::color::SDR_NITS.2),
            reported: monitor.colour.pq,
            refusal: monitor.hdr_refusal.map(str::to_owned),
        }
    }

    /// Tell subscribers when windows or outputs have changed.
    pub fn publish(&mut self) {
        if !self.ipc.peers.values().any(|p| p.subscribed) {
            return;
        }
        let guarded = self.guarded();
        if guarded != self.ipc.guarded {
            self.ipc.guarded = guarded;
            self.ipc.broadcast(&Event::Guarded { on: guarded });
        }
        let now = (self.window_list(), self.output_list());
        if now.0 != self.ipc.published.0 {
            self.ipc.broadcast(&Event::Windows {
                windows: now.0.clone(),
            });
        }
        if now.1 != self.ipc.published.1 {
            self.ipc.broadcast(&Event::Outputs {
                outputs: now.1.clone(),
            });
        }
        self.ipc.published = now;
    }
}
