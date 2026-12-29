//! Stopping a program and letting it go on. What is stopped is written down,
//! and a small process of its own waits for this one to end: however the shell
//! ends, no program stays paused.

use crate::procs;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use std::{
    io::Write,
    path::PathBuf,
    process::{Child, Command, Stdio},
};

/// Reads the list of what is stopped, a line at each change. When the pipe
/// closes, the shell is gone: everything on the last line goes on, after a look
/// that the number still belongs to the same process.
const GUARD: &str = r#"
last=
while read -r line; do last=$line; done
for one in $last; do
    pid=${one%:*}
    stat=$(cat "/proc/$pid/stat" 2>/dev/null) || continue
    set -- ${stat##*) }
    [ "${20}" = "${one#*:}" ] && kill -CONT "$pid"
done
"#;

/// Send `signal` to the process that has `pid` and started at `start`, and to
/// no other that got the number since.
fn signal(pid: i32, start: u64, signal: Signal) -> bool {
    let Some(id) = Pid::from_raw(pid) else {
        return false;
    };
    // Holds on to the process, so that the check below stays true.
    let Ok(held) = pidfd_open(id, PidfdFlags::empty()) else {
        return false;
    };
    procs::read(pid).is_some_and(|p| p.start == start) && pidfd_send_signal(&held, signal).is_ok()
}

fn line(list: &[(i32, u64)]) -> String {
    let words: Vec<String> = list.iter().map(|(p, s)| format!("{p}:{s}")).collect();
    words.join(" ")
}

fn parse(line: &str) -> Vec<(i32, u64)> {
    line.split_whitespace()
        .filter_map(|w| w.split_once(':'))
        .filter_map(|(p, s)| Some((p.parse().ok()?, s.parse().ok()?)))
        .collect()
}

pub struct Pauser {
    record: PathBuf,
    guard: Option<Child>,
    stopped: Vec<(i32, u64)>,
}

impl Pauser {
    /// `dir` is the person's runtime folder. Whatever an earlier shell left
    /// stopped goes on first.
    pub fn new(dir: PathBuf) -> Self {
        let record = dir.join("nexus-paused");
        if let Ok(left) = std::fs::read_to_string(&record) {
            for (pid, start) in parse(&left).into_iter().rev() {
                signal(pid, start, Signal::CONT);
            }
            let _ = std::fs::remove_file(&record);
        }
        Self {
            record,
            guard: None,
            stopped: Vec::new(),
        }
    }

    /// Say what is stopped, to the file and to the guard.
    fn tell(&mut self, list: &[(i32, u64)]) -> std::io::Result<()> {
        use std::os::unix::process::CommandExt;
        if self
            .guard
            .as_mut()
            .is_none_or(|g| g.try_wait().ok().flatten().is_some())
        {
            self.guard = Some(
                Command::new("sh")
                    .args(["-c", GUARD])
                    .stdin(Stdio::piped())
                    // Not ended by a signal meant for the shell's group.
                    .process_group(0)
                    .spawn()?,
            );
        }
        let pipe = self.guard.as_mut().and_then(|g| g.stdin.as_mut());
        let pipe = pipe.ok_or(std::io::ErrorKind::BrokenPipe)?;
        writeln!(pipe, "{}", line(list))?;
        std::fs::write(&self.record, line(list))
    }

    /// Stop these, parents first. Nothing is stopped if it cannot be written
    /// down first.
    pub fn stop(&mut self, list: &[(i32, u64)]) -> std::io::Result<()> {
        let mut all = self.stopped.clone();
        all.extend(list.iter().filter(|p| !self.stopped.contains(p)));
        self.tell(&all)?;
        for &(pid, start) in list {
            signal(pid, start, Signal::STOP);
        }
        self.stopped = all;
        Ok(())
    }

    /// Let all go on, deepest first, so that a shell sees its job running.
    pub fn resume(&mut self) {
        if self.stopped.is_empty() {
            return;
        }
        for &(pid, start) in self.stopped.iter().rev() {
            signal(pid, start, Signal::CONT);
        }
        self.stopped.clear();
        let _ = self.tell(&[]);
        // Nothing left to watch over: the guard ends with its pipe.
        if let Some(mut guard) = self.guard.take() {
            drop(guard.stdin.take());
            let _ = guard.wait();
        }
        let _ = std::fs::remove_file(&self.record);
    }

    /// Whether `pid` of those stopped is still there and still stopped.
    pub fn holds(&self, pid: i32) -> bool {
        self.stopped.iter().any(|&(p, start)| {
            p == pid && procs::read(p).is_some_and(|now| now.start == start && now.state == 'T')
        })
    }
}

impl Drop for Pauser {
    fn drop(&mut self) {
        self.resume();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn state(pid: i32) -> char {
        std::thread::sleep(Duration::from_millis(100));
        procs::read(pid).unwrap().state
    }

    fn sleeper() -> (Child, i32, u64) {
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let start = procs::read(pid).unwrap().start;
        (child, pid, start)
    }

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nexus-pause-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn stops_and_lets_go_on_and_never_another_with_the_same_number() {
        let dir = dir("stop");
        let (mut child, pid, start) = sleeper();
        let mut pauser = Pauser::new(dir.clone());
        // A number that now belongs to another process is not signalled.
        pauser.stop(&[(pid, start + 1)]).unwrap();
        assert_eq!(state(pid), 'S');
        pauser.resume();
        pauser.stop(&[(pid, start)]).unwrap();
        assert_eq!(state(pid), 'T');
        assert!(pauser.holds(pid));
        assert_eq!(
            std::fs::read_to_string(dir.join("nexus-paused")).unwrap(),
            format!("{pid}:{start}")
        );
        pauser.resume();
        assert_eq!(state(pid), 'S');
        assert!(!pauser.holds(pid) && !dir.join("nexus-paused").exists());
        child.kill().unwrap();
        child.wait().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_was_left_stopped_goes_on_at_the_next_start() {
        let dir = dir("left");
        let (mut child, pid, start) = sleeper();
        let (mut other, other_pid, other_start) = sleeper();
        assert!(signal(pid, start, Signal::STOP));
        assert!(signal(other_pid, other_start, Signal::STOP));
        // The second entry's number was used again since.
        std::fs::write(
            dir.join("nexus-paused"),
            format!("{pid}:{start} {other_pid}:{}", other_start + 1),
        )
        .unwrap();
        let _pauser = Pauser::new(dir.clone());
        assert_eq!(state(pid), 'S');
        assert_eq!(state(other_pid), 'T');
        for c in [&mut child, &mut other] {
            c.kill().unwrap();
            c.wait().unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The pipe closing is what the guard sees when the shell is killed.
    #[test]
    fn the_guard_lets_go_on_when_the_shell_is_gone() {
        let dir = dir("guard");
        let (mut child, pid, start) = sleeper();
        let mut pauser = Pauser::new(dir.clone());
        pauser.stop(&[(pid, start)]).unwrap();
        assert_eq!(state(pid), 'T');
        let mut guard = pauser.guard.take().unwrap();
        // As if this process had died: the pipe closes, nothing else is done.
        std::mem::forget(pauser);
        drop(guard.stdin.take());
        guard.wait().unwrap();
        assert_eq!(state(pid), 'S');
        child.kill().unwrap();
        child.wait().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
