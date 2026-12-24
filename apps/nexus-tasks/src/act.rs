//! Ending, pausing and reprioritising: directly for our own processes, through
//! the administrator's helper (one question each) for the others. Either way
//! the number and start time are checked and a pidfd is used.

pub use nexus_admin::Signal;
use std::io;

pub fn mine(uid: u32) -> bool {
    uid == rustix::process::getuid().as_raw()
}

fn words(e: io::Error) -> String {
    match e.raw_os_error() {
        Some(3) => "That process has ended.".into(),
        _ => e.to_string(),
    }
}

/// A process as it was seen.
#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub pid: i32,
    pub start: u64,
    pub uid: u32,
}

/// Our own directly, the others together with one question.
pub fn signal(targets: &[Target], signal: Signal) -> Result<(), String> {
    let mut others = Vec::new();
    let mut failed = Ok(());
    for t in targets {
        if !mine(t.uid) {
            others.push((t.pid, t.start));
        } else if let Err(e) = nexus_admin::ops::signal(t.pid, t.start, signal) {
            // With several, one that ended in the meantime is no failure.
            if targets.len() == 1 || e.raw_os_error() != Some(3) {
                failed = Err(words(e));
            }
        }
    }
    if !others.is_empty() {
        nexus_admin::signal(&others, signal)?;
    }
    failed
}

/// Raising our own nice value needs no one; lowering it does.
pub fn renice(targets: &[Target], nice: i32) -> Result<(), String> {
    let mut others = Vec::new();
    for t in targets {
        if !mine(t.uid) {
            others.push((t.pid, t.start));
            continue;
        }
        match nexus_admin::ops::renice(t.pid, t.start, nice) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => others.push((t.pid, t.start)),
            Err(e) if targets.len() > 1 && e.raw_os_error() == Some(3) => {}
            Err(e) => return Err(words(e)),
        }
    }
    if others.is_empty() {
        Ok(())
    } else {
        nexus_admin::renice(&others, nice)
    }
}

/// Whether the process seen before is still there.
pub fn alive(pid: i32, start: u64) -> bool {
    std::fs::read(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|b| crate::proc::parse_stat(&b))
        .is_some_and(|s| s.start == start && s.state != b'Z')
}
