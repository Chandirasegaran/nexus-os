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
    /// The kernel ended a program for lack of memory: the app, when it is
    /// clear which.
    Ended(Option<String>),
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

/// How long after memory was short, or a window was there, the two still belong
/// to the end of a program.
const LATELY: Duration = Duration::from_secs(30);

/// Notices that the kernel ended something. Anybody may read its count.
#[derive(Default)]
struct Kills {
    count: Option<u64>,
    short: Option<Instant>,
    /// Who had a window, and when it was last told.
    had: std::collections::HashMap<i32, (String, Instant)>,
    open: Vec<i32>,
}

impl Kills {
    fn windows(&mut self, now: Instant, windows: &[Window]) {
        self.open = windows.iter().map(|w| w.pid).collect();
        for w in windows.iter().filter(|w| w.pid > 1) {
            self.had.insert(w.pid, (w.app_id.clone(), now));
        }
    }

    /// `Some` when a program was ended: with its name if exactly one app that
    /// had a window is gone.
    fn look(
        &mut self,
        now: Instant,
        r: &Reading,
        alive: impl Fn(i32) -> bool,
    ) -> Option<Option<String>> {
        if r.available <= r.total / 100 * 15 {
            self.short = Some(now);
        }
        let before = self.count.replace(r.kills);
        let open = &self.open;
        self.had
            .retain(|pid, (_, seen)| open.contains(pid) || now - *seen < LATELY);
        // A program over a limit of its own group is counted too: only when
        // the whole computer was short is it news.
        if before.is_none_or(|b| r.kills <= b) || self.short.is_none_or(|s| now - s >= LATELY) {
            return None;
        }
        let mut gone: Vec<&String> = self
            .had
            .iter()
            .filter(|(pid, _)| !alive(**pid))
            .map(|(_, (app, _))| app)
            .collect();
        gone.dedup();
        let app = match gone[..] {
            [one] => Some(one.clone()),
            _ => None,
        };
        self.had.retain(|pid, _| alive(*pid));
        Some(app)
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
    let mut kills = Kills::default();
    loop {
        let now = Instant::now();
        if now >= next {
            let Some(r) = files.read() else {
                eprintln!("nexus-shell: cannot read {}", files.meminfo.display());
                return;
            };
            if let Some(app) = kills.look(now, &r, |pid| procs::read(pid).is_some()) {
                tell(Event::Ended(app));
            }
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
                    Command::Windows(list) => {
                        kills.windows(Instant::now(), &list);
                        windows = list;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::tests::window;

    fn r(available: u64, kills: u64) -> Reading {
        Reading {
            total: 100,
            available,
            kills,
            ..Reading::default()
        }
    }

    #[test]
    fn an_end_by_the_kernel_is_told_with_the_app_when_clear() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut k = Kills::default();
        k.windows(at(0), &[window(10, "ff"), window(20, "mail")]);
        assert_eq!(k.look(at(0), &r(50, 3), |_| true), None);
        assert_eq!(k.look(at(1), &r(5, 3), |_| true), None);
        // The window went before the count was read.
        k.windows(at(2), &[window(20, "mail")]);
        assert_eq!(
            k.look(at(3), &r(60, 4), |pid| pid != 10),
            Some(Some("ff".into()))
        );
        // Something without a window.
        assert_eq!(k.look(at(4), &r(60, 5), |_| true), Some(None));
        // Long after memory was short: a limit of one group, not ours to tell.
        assert_eq!(k.look(at(100), &r(60, 6), |_| true), None);
    }
}
