//! The locked state, and the programs the compositor starts itself.
//!
//! `nexus-comp` alone decides that the screen is locked: everything is covered
//! from that moment, whether or not a lock program ever draws. Privileges come
//! from the connection (a socket made here and handed to a child), never from a
//! program's name.

pub mod greeter;
pub mod input_guard;
pub mod logind;
pub mod prompt;

use crate::state::{ClientState, Nexus};
use smithay::{
    input::pointer::CursorImageStatus,
    reexports::{
        calloop::{
            channel,
            timer::{TimeoutAction, Timer},
        },
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::SERIAL_COUNTER,
};
use std::{
    io,
    os::fd::{AsRawFd, BorrowedFd},
    io::{BufRead, Read},
    os::unix::{net::UnixStream, process::CommandExt},
    process::{Command, Stdio},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

/// What a client may do beyond an ordinary program.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    Normal,
    /// The only one that may lock and unlock.
    Locker,
    /// The only one whose window becomes the secure prompt.
    Prompt,
    /// The login screen.
    Greeter,
}

/// How much of the lock is on a screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cover {
    /// The last frame may show the desktop.
    #[default]
    None,
    /// Plain colour, nothing of any program.
    Plain,
    /// The lock program's picture.
    Picture,
}

/// What a screen's frame holds: which lock it belongs to, and how much of it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Frame {
    pub epoch: u64,
    pub cover: Cover,
}

#[derive(Default)]
pub struct Guard {
    /// Counts the times the screen was locked.
    pub epoch: u64,
    /// The current lock program was told it holds the lock; only then may it
    /// unlock.
    pub confirmed: bool,
    /// The running lock program.
    child: Option<u32>,
    /// The password window, while the secure prompt is open.
    pub secure: Option<WlSurface>,
    failures: u32,
    /// What the lock program and the password window asked to have kept over a
    /// restart, such as the wrong passwords so far. Here, because either may be
    /// ended and started again at any time.
    kept_lock: String,
    kept_prompt: String,
    /// Waiting for the lock picture before the computer sleeps.
    sleeper: Option<mpsc::Sender<()>>,
}

/// Where a program that sees passwords is: beside this one, never somewhere
/// `PATH` or the user's start-up files point to. In a window, for the tests,
/// `variable` may name another.
pub fn own_program(nested: bool, variable: &str, name: &str) -> String {
    if nested && let Ok(other) = std::env::var(variable) {
        return other;
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(name).to_str()?.to_owned()))
        .unwrap_or_else(|| format!("/usr/bin/{name}"))
}

/// What a program of ours prints to have something kept.
const KEEP: &str = "NEXUS-KEEP ";
/// The longest line taken from one.
const KEEP_LIMIT: u64 = 16 << 10;

/// News from a program started with a private connection.
enum Child {
    Keep(String),
    Ended(bool),
}

/// Waits before the password window is started again: at once, then longer, and
/// after six quick ends once a minute, for as long as the session lasts.
pub fn prompter_delay(failures: u32) -> Duration {
    if failures < 6 {
        restart_delay(failures)
    } else {
        Duration::from_secs(60)
    }
}

/// Pass on what `out` says: lines to keep, and anything else to our own log.
fn hear(out: impl io::Read, mut keep: impl FnMut(String)) {
    let mut out = io::BufReader::new(out);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut out).take(KEEP_LIMIT).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&line);
        match text.strip_prefix(KEEP) {
            Some(kept) => keep(kept.trim_end_matches('\n').to_owned()),
            None => eprint!("{text}"),
        }
    }
}

/// Waits before the lock program is started again.
pub fn restart_delay(failures: u32) -> Duration {
    Duration::from_millis(match failures {
        0 => 0,
        n => (500u64 << (n - 1).min(10)).min(10_000),
    })
}

/// The live image's user has no password, so it could never unlock.
fn live_system() -> bool {
    std::env::var("USER").as_deref() == Ok("live")
        && std::fs::read_to_string("/proc/cmdline")
            .is_ok_and(|c| c.split_whitespace().any(|w| w == "boot=live"))
}

impl Nexus {
    /// Start `program` with a private connection that has `role`. `done` runs
    /// when it has ended, with how long it ran.
    pub fn spawn_private(
        &mut self,
        program: &str,
        role: Role,
        done: impl FnOnce(&mut Nexus, Duration, bool) + 'static,
    ) -> io::Result<u32> {
        let (ours, theirs) = UnixStream::pair()?;
        let kept = match role {
            Role::Locker => self.guard.kept_lock.clone(),
            Role::Prompt => self.guard.kept_prompt.clone(),
            Role::Normal | Role::Greeter => String::new(),
        };
        self.display.insert_client(
            ours,
            Arc::new(ClientState {
                role,
                ..Default::default()
            }),
        )?;
        let fd = theirs.as_raw_fd();
        let mut cmd = Command::new(program);
        cmd.env("WAYLAND_SOCKET", fd.to_string())
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env("NEXUS_KEPT", kept)
            .stdout(Stdio::piped())
            .env(nexus_ipc::SOCKET_ENV, self.ipc.path())
            .env_remove(crate::NOTIFY_ENV)
            .env_remove("LD_PRELOAD")
            .env_remove("LD_AUDIT")
            .env_remove("LD_LIBRARY_PATH")
            .env_remove("DISPLAY");
        // SAFETY: only an async-signal-safe fcntl between fork and exec, on a
        // descriptor that stays open until after `spawn`.
        unsafe {
            cmd.pre_exec(move || {
                let fd = BorrowedFd::borrow_raw(fd);
                rustix::io::fcntl_setfd(fd, rustix::io::FdFlags::empty()).map_err(Into::into)
            });
        }
        crate::state::hears_signals(&mut cmd);
        let mut child = cmd.spawn()?;
        let id = child.id();
        let (send, receive) = channel::channel::<Child>();
        let started = Instant::now();
        let mut done = Some(done);
        self.handle
            .insert_source(receive, move |event, _, state: &mut Nexus| match event {
                channel::Event::Msg(Child::Keep(kept)) => match role {
                    Role::Locker => state.guard.kept_lock = kept,
                    Role::Prompt => state.guard.kept_prompt = kept,
                    Role::Normal | Role::Greeter => {}
                },
                channel::Event::Msg(Child::Ended(success)) => {
                    if let Some(done) = done.take() {
                        done(state, started.elapsed(), success);
                    }
                }
                channel::Event::Closed => {}
            })
            .map_err(|e| io::Error::other(e.to_string()))?;
        let (heard, all_heard) = mpsc::channel::<()>();
        if let Some(out) = child.stdout.take() {
            let send = send.clone();
            std::thread::spawn(move || {
                hear(out, |kept| {
                    let _ = send.send(Child::Keep(kept));
                });
                drop(heard);
            });
        }
        std::thread::spawn(move || {
            let success = wait_or_kill(id);
            drop(child);
            // Its last words come before its end.
            let _ = all_heard.recv_timeout(Duration::from_millis(500));
            let _ = send.send(Child::Ended(success));
        });
        Ok(id)
    }

    /// Cover every screen now and start the lock program.
    pub fn lock_now(&mut self) {
        // The login screen is already as locked as it can be.
        if self.greeter {
            return;
        }
        if live_system() {
            self.spawn(&[
                "notify-send".into(),
                "The screen is not locked".into(),
                "The live system has no password. Install NexusOS to lock it.".into(),
            ]);
            return;
        }
        self.enter_locked();
        self.start_locker();
    }

    /// Lock, and report on `shown` once every screen shows the lock picture.
    pub fn lock_for_sleep(&mut self, shown: mpsc::Sender<()>) {
        if live_system() {
            let _ = shown.send(());
            return;
        }
        self.guard.sleeper = Some(shown);
        self.lock_now();
    }

    pub fn enter_locked(&mut self) {
        if self.locked {
            self.schedule_redraw();
            return;
        }
        tracing::info!("locked");
        self.end_recording(None);
        self.locked = true;
        self.guard.epoch += 1;
        self.guard.confirmed = false;
        self.guard.failures = 0;
        // Nothing that was going on may carry on, and nothing a program drew
        // may stay on top.
        self.release_input();
        self.overview.set(0.0);
        self.gestures = Default::default();
        self.gesture_screen = None;
        self.touch.reset();
        self.dnd_icon = None;
        self.cursor.status = CursorImageStatus::default_named();
        for screen in &mut self.screens {
            screen.lock_surface = None;
        }
        let serial = SERIAL_COUNTER.next_serial();
        let time = self.now().as_millis() as u32;
        if let Some(touch) = self.seat.get_touch() {
            touch.cancel(self);
        }
        self.pointer_touch = None;
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.unset_grab(self, serial, time);
            // Moves the pointer's focus off whatever it was on.
            let at = pointer.current_location();
            self.pointer_moved(at, time);
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.unset_grab(self);
            keyboard.set_focus(self, None, serial);
        }
        self.schedule_redraw();
    }

    /// The current lock program asked to unlock.
    pub fn leave_locked(&mut self) {
        if !self.guard.confirmed {
            tracing::warn!("unlock from a lock that was never confirmed: ignored");
            return;
        }
        tracing::info!("unlocked");
        self.locked = false;
        self.guard.kept_lock.clear();
        self.guard.confirmed = false;
        self.guard.failures = 0;
        self.guard.sleeper = None;
        // It exits by itself; nothing more is expected of it.
        self.guard.child = None;
        for screen in &mut self.screens {
            screen.lock_surface = None;
        }
        self.focus_top();
        self.focus_prompt();
        self.schedule_redraw();
    }

    fn start_locker(&mut self) {
        if !self.locked || self.guard.child.is_some() {
            return;
        }
        let program = own_program(self.nested, "NEXUS_LOCKER", "nexus-lock");
        let epoch = self.guard.epoch;
        let started = self.spawn_private(&program, Role::Locker, move |state, ran, _| {
            state.locker_ended(epoch, ran);
        });
        match started {
            Ok(id) => {
                self.guard.child = Some(id);
                // One that never takes the lock is replaced.
                self.after(Duration::from_secs(10), move |state| {
                    if state.locked && !state.guard.confirmed && state.guard.child == Some(id) {
                        tracing::warn!("the lock program did not lock");
                        kill(id);
                    }
                });
            }
            Err(err) => {
                tracing::error!("cannot start {program}: {err}");
                self.locker_ended(epoch, Duration::ZERO);
            }
        }
    }

    fn locker_ended(&mut self, epoch: u64, ran: Duration) {
        // A program from an earlier lock has nothing to do with this one.
        if !self.locked || epoch != self.guard.epoch {
            return;
        }
        tracing::warn!("the lock program ended while locked");
        self.guard.child = None;
        self.guard.confirmed = false;
        self.locker = None;
        for screen in &mut self.screens {
            screen.lock_surface = None;
        }
        if ran > Duration::from_secs(30) {
            self.guard.failures = 0;
        }
        let mut wait = restart_delay(self.guard.failures);
        // The tests end it a hundred times in a row.
        if self.config.test_input {
            wait = wait.min(Duration::from_millis(100));
        }
        self.guard.failures += 1;
        self.after(wait, |state| state.start_locker());
        self.schedule_redraw();
    }

    pub(crate) fn after(&mut self, wait: Duration, f: impl Fn(&mut Nexus) + 'static) {
        if let Err(err) = self
            .handle
            .insert_source(Timer::from_duration(wait), move |_, _, state| {
                f(state);
                TimeoutAction::Drop
            })
        {
            tracing::error!("cannot set a timer: {err}");
        }
    }

    /// What a frame of screen `si` drawn now holds.
    pub fn lock_frame(&self, si: usize) -> Frame {
        let cover = if !self.locked {
            Cover::None
        } else if self.screens.get(si).is_some_and(|s| {
            s.lock_surface.as_ref().is_some_and(|l| {
                smithay::backend::renderer::utils::with_renderer_surface_state(
                    l.wl_surface(),
                    |s| s.buffer().is_some(),
                )
                .unwrap_or(false)
            })
        }) {
            Cover::Picture
        } else {
            Cover::Plain
        };
        Frame {
            epoch: self.guard.epoch,
            cover,
        }
    }

    /// The least any screen shows is now `shown`.
    pub fn lock_shown(&mut self, shown: Cover) {
        if !self.locked {
            return;
        }
        if shown >= Cover::Plain
            && let Some(locker) = self.locker.take()
        {
            locker.lock();
            self.guard.confirmed = true;
        }
        if shown >= Cover::Picture
            && let Some(sleeper) = self.guard.sleeper.take()
        {
            let _ = sleeper.send(());
        }
    }
}

fn kill(id: u32) {
    if let Some(pid) = rustix::process::Pid::from_raw(id as i32) {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
    }
}

/// Wait for the child to end, and say whether it ended well. A stopped one
/// would leave a screen nobody can use, so it is killed.
pub(crate) fn wait_or_kill(id: u32) -> bool {
    use rustix::process::{Pid, WaitOptions, waitpid};
    let Some(pid) = Pid::from_raw(id as i32) else {
        return false;
    };
    loop {
        match waitpid(Some(pid), WaitOptions::UNTRACED) {
            Ok(Some((_, status))) if status.stopped() => kill(id),
            Err(rustix::io::Errno::INTR) | Ok(None) => {}
            Ok(Some((_, status))) => return status.exit_status() == Some(0),
            Err(_) => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_restart_is_at_once_and_the_wait_stays_bounded() {
        assert_eq!(restart_delay(0), Duration::ZERO);
        assert_eq!(restart_delay(1), Duration::from_millis(500));
        assert_eq!(restart_delay(3), Duration::from_secs(2));
        assert_eq!(restart_delay(u32::MAX), Duration::from_secs(10));
    }

    #[test]
    fn the_password_window_is_tried_for_ever() {
        assert_eq!(prompter_delay(0), Duration::ZERO);
        assert_eq!(prompter_delay(5), restart_delay(5));
        for n in [6, 7, 1000, u32::MAX] {
            assert_eq!(prompter_delay(n), Duration::from_secs(60));
        }
    }

    #[test]
    fn only_marked_lines_are_kept() {
        let mut kept = Vec::new();
        let long = "x".repeat(40_000);
        hear(format!("hello\nNEXUS-KEEP 3\n{long}\nNEXUS-KEEP 4").as_bytes(), |k| kept.push(k));
        assert_eq!(kept, ["3", "4"]);
    }

    #[test]
    fn a_screen_counts_only_as_covered_as_its_least_covered_part() {
        assert!(Cover::None < Cover::Plain && Cover::Plain < Cover::Picture);
    }
}
