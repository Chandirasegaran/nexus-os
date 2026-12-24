//! The few things the Text Editor and the Task Manager do as the
//! administrator. Each is one run of `nexus-admin-helper` through `pkexec`, with
//! fixed arguments that the helper checks again; polkit asks once for each.
//! Nothing here goes through a shell.
#![forbid(unsafe_code)]

pub mod ops;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub const HELPER: &str = "/usr/libexec/nexusos/nexus-admin-helper";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Term,
    Kill,
    Stop,
    Cont,
}

impl Signal {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Term => "TERM",
            Self::Kill => "KILL",
            Self::Stop => "STOP",
            Self::Cont => "CONT",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Term, Self::Kill, Self::Stop, Self::Cont]
            .into_iter()
            .find(|x| x.name() == s)
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn run(args: &[&std::ffi::OsStr], input: Option<&[u8]>) -> Result<(), String> {
    let mut child = Command::new("pkexec")
        // The session's own agent asks; never a prompt on a terminal.
        .arg("--disable-internal-agent")
        .arg(HELPER)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("The administrator's helper did not start: {e}"))?;
    if let (Some(bytes), Some(mut pipe)) = (input, child.stdin.take()) {
        // A helper that stopped early says why below.
        let _ = pipe.write_all(bytes);
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(126) => Err("Cancelled.".into()),
        Some(127) => Err("The administrator's password was not accepted.".into()),
        _ => {
            let said = String::from_utf8_lossy(&out.stderr);
            Err(said
                .lines()
                .last()
                .filter(|l| !l.is_empty())
                .unwrap_or("The administrator's helper failed.")
                .to_owned())
        }
    }
}

/// Replace the content of one of root's files, if it still holds what was read.
pub fn write(path: &Path, old_sha256: &[u8; 32], content: &[u8]) -> Result<(), String> {
    let old = hex(old_sha256);
    run(
        &["write".as_ref(), path.as_os_str(), old.as_ref()],
        Some(content),
    )
}

/// The most processes one question covers.
pub const MOST_PROCESSES: usize = 256;

fn for_processes(verb: &str, how: &str, targets: &[(i32, u64)]) -> Result<(), String> {
    if targets.is_empty() || targets.len() > MOST_PROCESSES {
        return Err("Too many processes at once.".into());
    }
    let mut words = vec![verb.to_owned(), how.to_owned()];
    for (pid, start) in targets {
        words.push(pid.to_string());
        words.push(start.to_string());
    }
    let words: Vec<&std::ffi::OsStr> = words.iter().map(AsRef::as_ref).collect();
    run(&words, None)
}

/// Signal the processes that have these numbers and started at these ticks.
pub fn signal(targets: &[(i32, u64)], signal: Signal) -> Result<(), String> {
    for_processes("signal", signal.name(), targets)
}

/// Set the priority of those processes.
pub fn renice(targets: &[(i32, u64)], nice: i32) -> Result<(), String> {
    for_processes("renice", &nice.to_string(), targets)
}
