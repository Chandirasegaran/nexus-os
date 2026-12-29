//! `nexus-session`: starts the window manager, waits until it is ready, then
//! starts the shell and the user's autostart programs, and looks after them.
//!
//! * The shell is restarted with backoff; windows are not touched.
//! * A crashed window manager is started once more; after that the session
//!   ends and the login screen comes back.
//! * The window manager leaving cleanly, or SIGTERM, ends the session.
//!
//! `NEXUS_COMP` and `NEXUS_SHELL` name other programs, for tests.

use calloop::{
    EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
    channel::{Event as ChannelEvent, Sender},
    generic::Generic,
    signals::{Signal, Signals},
    timer::{TimeoutAction, Timer},
};
use nexus_session::{ManagedDaemon, RestartDecision, autostart, env::session_environment};
use rustix::process::{Pid, kill_process};
use std::{
    os::unix::{net::UnixDatagram, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::{Command, ExitCode, ExitStatus},
    time::{Duration, Instant},
};

/// Longest wait for the window manager to say it is ready.
const READY_LIMIT: Duration = Duration::from_secs(60);
/// Longest wait for programs to leave at sign-out.
const STOP_LIMIT: Duration = Duration::from_secs(4);
/// Longest wait of the person's programs for the tray.
const TRAY_LIMIT: Duration = Duration::from_secs(2);
/// A window manager that ran this long earns its restart again.
const COMP_STABLE: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Comp,
    Shell,
    /// The list of the programs with a tray icon.
    Tray,
    Other,
}

impl Role {
    /// The person's own programs give way when memory runs out; the parts of
    /// the desktop do not (docs/low-memory.md).
    fn gives_way(self) -> bool {
        self == Role::Other
    }
}

struct Running {
    pid: Pid,
    role: Role,
    started: Instant,
}

struct Session {
    handle: LoopHandle<'static, Session>,
    stop: LoopSignal,
    exits: Sender<(u32, ExitStatus)>,
    running: Vec<Running>,
    environment: Vec<(String, String)>,
    notify: PathBuf,
    comp: ManagedDaemon,
    shell: ManagedDaemon,
    /// The window manager has reported ready since it was last started.
    ready: bool,
    ready_timer: Option<RegistrationToken>,
    shell_timer: Option<RegistrationToken>,
    tray: ManagedDaemon,
    autostarted: bool,
    ending: Option<u8>,
}

fn log(message: impl std::fmt::Display) {
    eprintln!("nexus-session: {message}");
}

fn program(variable: &str, name: &str) -> String {
    std::env::var(variable).unwrap_or_else(|_| name.into())
}

impl Session {
    /// Start a program with the session's environment, its output going to the
    /// journal under its own name where there is one.
    fn start(&mut self, role: Role, command: &[String], notify: bool) -> Option<u32> {
        let (first, rest) = command.split_first()?;
        let name = Path::new(first).file_name()?.to_string_lossy().into_owned();
        let journal = Path::new("/run/systemd/journal/stdout").exists()
            && std::env::var("NEXUS_JOURNAL").as_deref() != Ok("0");
        let mut cmd = if journal {
            let mut cmd = Command::new("systemd-cat");
            // systemd-cat replaces itself with the program, so the process id
            // and exit status are the program's own.
            cmd.args(["-t", &name, "--", first]);
            cmd
        } else {
            Command::new(first)
        };
        cmd.args(rest)
            .envs(self.environment.iter().map(|(k, v)| (k, v)))
            .env_remove("NEXUS_NOTIFY_SOCKET");
        if notify {
            cmd.env("NEXUS_NOTIFY_SOCKET", &self.notify);
            // It chooses its own display; a stale one would confuse it.
            cmd.env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY");
        }
        nexus_session::hears_signals(&mut cmd);
        if role.gives_way() {
            nexus_ipc::expendable(&mut cmd);
        }
        match cmd.spawn() {
            Ok(mut child) => {
                let id = child.id();
                let pid = Pid::from_child(&child);
                let exits = self.exits.clone();
                std::thread::spawn(move || {
                    if let Ok(status) = child.wait() {
                        let _ = exits.send((id, status));
                    }
                });
                self.running.push(Running {
                    pid,
                    role,
                    started: Instant::now(),
                });
                Some(id)
            }
            Err(err) => {
                log(format!("cannot start {name}: {err}"));
                None
            }
        }
    }

    fn timer(
        &mut self,
        wait: Duration,
        f: impl Fn(&mut Session) + 'static,
    ) -> Option<RegistrationToken> {
        self.handle
            .insert_source(Timer::from_duration(wait), move |_, _, session| {
                f(session);
                TimeoutAction::Drop
            })
            .inspect_err(|err| log(format!("cannot set a timer: {err}")))
            .ok()
    }

    fn start_comp(&mut self) {
        self.ready = false;
        let command = [program("NEXUS_COMP", "nexus-comp")];
        if self.start(Role::Comp, &command, true).is_none() {
            self.end(1);
            return;
        }
        self.ready_timer = self.timer(READY_LIMIT, |session| {
            session.ready_timer = None;
            log("the window manager did not become ready");
            session.kill(Role::Comp, rustix::process::Signal::KILL);
        });
    }

    fn start_shell(&mut self) {
        self.shell_timer = None;
        let command = [program("NEXUS_SHELL", "nexus-shell")];
        if self.ending.is_none() && self.ready && self.start(Role::Shell, &command, false).is_none()
        {
            self.restart_shell();
        }
    }

    fn restart_shell(&mut self) {
        match self.shell.on_crash() {
            RestartDecision::RestartAfterMs(ms) => {
                self.shell_timer = self.timer(Duration::from_millis(ms), Session::start_shell);
            }
            RestartDecision::GiveUp => {
                log("the shell keeps failing; windows stay, without a task bar");
            }
        }
    }

    /// The window manager listens: hand out its address and start the rest.
    fn ready(&mut self, message: &str) {
        if self.ready || !message.lines().any(|l| l == "READY=1") {
            return;
        }
        self.ready = true;
        if let Some(timer) = self.ready_timer.take() {
            self.handle.remove(timer);
        }
        let names = ["WAYLAND_DISPLAY", "DISPLAY", "NEXUS_SOCKET"];
        self.environment
            .retain(|(k, _)| !names.contains(&k.as_str()));
        for (key, value) in message.lines().filter_map(|l| l.split_once('=')) {
            if names.contains(&key) {
                self.environment.push((key.into(), value.into()));
            }
        }
        log("window manager ready");
        self.publish_environment();
        self.start_shell();
        if !self.autostarted {
            // Many programs look for a tray once, at their start.
            self.start_tray();
            self.timer(TRAY_LIMIT, Session::autostart);
        }
    }

    fn start_tray(&mut self) {
        let command = [program("NEXUS_TRAY_WATCHER", "nexus-tray-watcher")];
        if self.ending.is_none() && self.start(Role::Tray, &command, true).is_none() {
            self.autostart();
        }
    }

    /// The person's own programs, once in a session.
    fn autostart(&mut self) {
        if !self.autostarted && self.ending.is_none() {
            self.autostarted = true;
            let dirs = autostart::dirs(|k| std::env::var(k).ok());
            for command in autostart::commands(&dirs) {
                self.start(Role::Other, &command, false);
            }
        }
    }

    /// Services started by systemd or D-Bus need the same environment.
    fn publish_environment(&mut self) {
        let pairs: Vec<String> = self
            .environment
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        for (program, first) in [
            ("dbus-update-activation-environment", "--systemd"),
            ("systemctl", "--user"),
        ] {
            let mut command = vec![program.to_owned(), first.to_owned()];
            if program == "systemctl" {
                command.push("set-environment".into());
            }
            command.extend(pairs.iter().cloned());
            self.start(Role::Other, &command, false);
        }
    }

    fn kill(&self, role: Role, signal: rustix::process::Signal) {
        for r in self.running.iter().filter(|r| r.role == role) {
            let _ = kill_process(r.pid, signal);
        }
    }

    fn exited(&mut self, id: u32, status: ExitStatus) {
        let Some(i) = self
            .running
            .iter()
            .position(|r| r.pid.as_raw_nonzero().get() as u32 == id)
        else {
            return;
        };
        let gone = self.running.remove(i);
        let uptime = gone.started.elapsed();
        let how = status
            .code()
            .map(|c| format!("status {c}"))
            .unwrap_or_else(|| format!("signal {}", status.signal().unwrap_or(0)));
        if self.ending.is_some() {
            if self.running.is_empty() {
                self.stop.stop();
            }
            return;
        }
        match gone.role {
            Role::Other => {}
            Role::Tray => {
                log(format!("the tray list stopped ({how})"));
                self.tray.on_stable_uptime(uptime.as_secs());
                if let RestartDecision::RestartAfterMs(ms) = self.tray.on_crash() {
                    self.timer(Duration::from_millis(ms), Session::start_tray);
                }
            }
            Role::Shell => {
                log(format!("the shell stopped ({how})"));
                self.shell.on_stable_uptime(uptime.as_secs());
                // It left with the window manager: that restart brings it back.
                if self.running.iter().any(|r| r.role == Role::Comp) && self.ready {
                    self.restart_shell();
                }
            }
            Role::Comp => {
                if let Some(timer) = self.ready_timer.take() {
                    self.handle.remove(timer);
                }
                if status.success() {
                    log("signed out");
                    self.end(0);
                    return;
                }
                log(format!("the window manager stopped ({how})"));
                if uptime >= COMP_STABLE {
                    self.comp.on_stable_uptime(uptime.as_secs());
                }
                match self.comp.on_crash() {
                    RestartDecision::RestartAfterMs(ms) => {
                        self.ready = false;
                        if let Some(timer) = self.shell_timer.take() {
                            self.handle.remove(timer);
                        }
                        self.kill(Role::Shell, rustix::process::Signal::TERM);
                        self.shell = ManagedDaemon::new("nexus-shell");
                        self.timer(Duration::from_millis(ms), Session::start_comp);
                    }
                    RestartDecision::GiveUp => {
                        log("the window manager failed again; returning to login");
                        self.end(1);
                    }
                }
            }
        }
    }

    /// Ask everything to leave, then leave.
    fn end(&mut self, code: u8) {
        if self.ending.is_some() {
            return;
        }
        self.ending = Some(code);
        for role in [Role::Shell, Role::Other, Role::Tray, Role::Comp] {
            self.kill(role, rustix::process::Signal::TERM);
        }
        if self.running.is_empty() {
            self.stop.stop();
        } else {
            self.timer(STOP_LIMIT, |session| {
                for r in &session.running {
                    let _ = kill_process(r.pid, rustix::process::Signal::KILL);
                }
                session.stop.stop();
            });
        }
    }
}

/// Leave the colours and wallpaper where the login screen may read them.
fn publish_look() {
    use nexus_auth::look::{Look, SHARED};
    let shared = Path::new(SHARED);
    if shared.is_dir()
        && let Err(err) = Look::own().publish(shared, rustix::process::getuid().as_raw())
    {
        log(format!("the login screen keeps its old look: {err}"));
    }
}

fn run() -> Result<u8, Box<dyn std::error::Error>> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    let notify = Path::new(&runtime).join(format!("nexus-session-{}.notify", std::process::id()));
    let _ = std::fs::remove_file(&notify);
    let socket = UnixDatagram::bind(&notify)?;
    socket.set_nonblocking(true)?;

    publish_look();
    let mut event_loop: EventLoop<'static, Session> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    let (exits, exit_events) = calloop::channel::channel();
    handle.insert_source(exit_events, |event, _, session: &mut Session| {
        if let ChannelEvent::Msg((id, status)) = event {
            session.exited(id, status);
        }
    })?;
    handle.insert_source(
        Signals::new(&[Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP])?,
        |_, _, session| session.end(0),
    )?;
    handle.insert_source(
        Generic::new(socket, Interest::READ, Mode::Level),
        |_, socket, session: &mut Session| {
            let mut buffer = [0; 4096];
            while let Ok(n) = socket.recv(&mut buffer) {
                let message = String::from_utf8_lossy(&buffer[..n]);
                if message.lines().any(|l| l == "TRAY=1") {
                    session.autostart();
                }
                session.ready(&message);
            }
            Ok(PostAction::Continue)
        },
    )?;

    let keyboard = std::fs::read_to_string("/etc/default/keyboard").unwrap_or_default();
    let mut comp = ManagedDaemon::new("nexus-comp");
    comp.max_restarts = 1;
    let mut session = Session {
        handle,
        stop: event_loop.get_signal(),
        exits,
        running: Vec::new(),
        environment: session_environment(|k| std::env::var(k).ok(), &keyboard),
        notify: notify.clone(),
        comp,
        shell: ManagedDaemon::new("nexus-shell"),
        ready: false,
        ready_timer: None,
        shell_timer: None,
        tray: ManagedDaemon::new("nexus-tray-watcher"),
        autostarted: false,
        ending: None,
    };
    session.start_comp();
    if session.ending.is_none() || !session.running.is_empty() {
        event_loop.run(None, &mut session, |_| {})?;
    }
    let _ = std::fs::remove_file(&notify);
    // Again, for anything changed while signed in.
    publish_look();
    Ok(session.ending.unwrap_or(1))
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            log(err);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_and_the_window_manager_do_not_give_way() {
        assert!(Role::Other.gives_way());
        for part in [Role::Comp, Role::Shell, Role::Tray] {
            assert!(!part.gives_way(), "{part:?}");
        }
    }
}
