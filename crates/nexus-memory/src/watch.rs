//! The thread that looks. It sleeps until the kernel says tasks wait for memory
//! (a pressure trigger), the shell has something to say, or the next look is
//! due.

use crate::{
    limits::{Limits, Step},
    procs::{self, Usage, Window},
    reading::{self, Reading},
};
use rustix::event::{PollFd, PollFlags, Timespec};
use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

/// Tasks waiting for memory 150 ms within 2 s. Somebody without rights may only
/// ask for windows that are a multiple of 2 s.
const TRIGGER: &str = "some 150000 2000000\0";
/// How long it looks often after the kernel woke it.
const HURRY: Duration = Duration::from_secs(10);

/// Where to read. The tests point at files they write.
#[derive(Debug, Clone)]
pub struct Files {
    meminfo: PathBuf,
    pressure: PathBuf,
    vmstat: PathBuf,
    /// The pressure file is a plain one: nothing to sleep on.
    stand_in: bool,
}

impl Files {
    /// The kernel's, or those named by `NEXUS_MEMINFO`, `NEXUS_PRESSURE` and
    /// `NEXUS_VMSTAT`.
    pub fn from_env() -> Self {
        let named = |name, else_| {
            std::env::var_os(name).map_or_else(|| PathBuf::from(else_), PathBuf::from)
        };
        Self {
            meminfo: named("NEXUS_MEMINFO", "/proc/meminfo"),
            pressure: named("NEXUS_PRESSURE", "/proc/pressure/memory"),
            vmstat: named("NEXUS_VMSTAT", "/proc/vmstat"),
            stand_in: std::env::var_os("NEXUS_MEMINFO").is_some(),
        }
    }

    fn read(&self) -> Option<Reading> {
        let text = |p| std::fs::read_to_string(p).unwrap_or_default();
        reading::parse(
            &text(&self.meminfo),
            &text(&self.pressure),
            &text(&self.vmstat),
        )
    }
}

/// What the shell says.
#[derive(Debug)]
pub enum Command {
    Windows(Vec<Window>),
}

/// What the shell is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Memory is almost full; the apps that take the most come first.
    Warning(Vec<Usage>),
    /// All is well again.
    Fine,
}

pub struct Watcher {
    commands: mpsc::Sender<Command>,
    wake: std::io::PipeWriter,
}

impl Watcher {
    pub fn start(files: Files, tell: impl FnMut(Event) + Send + 'static) -> std::io::Result<Self> {
        let (commands, heard) = mpsc::channel();
        let (woken, wake) = std::io::pipe()?;
        std::thread::Builder::new()
            .name("memory-watch".into())
            .spawn(move || watch(&files, &heard, woken, tell))?;
        Ok(Self { commands, wake })
    }

    pub fn send(&self, command: Command) {
        if self.commands.send(command).is_ok() {
            let _ = (&self.wake).write(&[0]);
        }
    }
}

fn trigger(files: &Files) -> Option<std::fs::File> {
    if files.stand_in {
        return None;
    }
    let mut file = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&files.pressure)
        .ok()?;
    // A kernel without pressure figures: the looks at intervals remain.
    file.write_all(TRIGGER.as_bytes()).ok()?;
    Some(file)
}

fn watch(
    files: &Files,
    commands: &mpsc::Receiver<Command>,
    mut woken: std::io::PipeReader,
    mut tell: impl FnMut(Event),
) {
    let mut pressure = trigger(files);
    let mut limits = Limits::default();
    let mut windows = Vec::new();
    let start = Instant::now();
    let mut next = start;
    let mut hurry_until = start;
    loop {
        let now = Instant::now();
        if now >= next {
            let Some(r) = files.read() else {
                eprintln!("nexus-shell: cannot read {}", files.meminfo.display());
                return;
            };
            match limits.step((now - start).as_secs_f64(), &r) {
                Step::Warn => tell(Event::Warning(procs::usage(&procs::all(), &windows))),
                Step::Fine => tell(Event::Fine),
                Step::Nothing => {}
            }
            let mut wait = limits.wait(&r);
            if files.stand_in || now < hurry_until {
                wait = wait.min(1.0);
            }
            next = now + Duration::from_secs_f64(wait);
        }
        let left = next.saturating_duration_since(Instant::now());
        let timeout = Timespec {
            tv_sec: left.as_secs() as i64,
            tv_nsec: left.subsec_nanos().into(),
        };
        let mut fds = vec![PollFd::new(&woken, PollFlags::IN)];
        if let Some(file) = &pressure {
            fds.push(PollFd::new(file, PollFlags::PRI));
        }
        if let Err(err) = rustix::event::poll(&mut fds, Some(&timeout))
            && err != rustix::io::Errno::INTR
        {
            eprintln!("nexus-shell: no warning when memory runs out: {err}");
            return;
        }
        let spoken = !fds[0].revents().is_empty();
        let pushed = fds
            .get(1)
            .map(PollFd::revents)
            .unwrap_or(PollFlags::empty());
        drop(fds);
        if pushed.contains(PollFlags::ERR) {
            pressure = None;
        } else if pushed.contains(PollFlags::PRI) {
            let now = Instant::now();
            // Look at once, unless it looked a moment ago.
            if now >= hurry_until {
                next = now;
            }
            hurry_until = now + HURRY;
        }
        if spoken {
            let mut bytes = [0; 64];
            if !matches!(woken.read(&mut bytes), Ok(n) if n > 0) {
                return;
            }
            while let Ok(command) = commands.try_recv() {
                match command {
                    Command::Windows(list) => windows = list,
                }
            }
        }
    }
}
