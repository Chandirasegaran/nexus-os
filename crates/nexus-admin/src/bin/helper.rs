//! `nexus-admin-helper`, run by `pkexec` only:
//! `write PATH SHA256` with the new content on standard input,
//! `signal TERM|KILL|STOP|CONT PID START...`, `renice NICE PID START...`.

use nexus_admin::{MOST_PROCESSES, Signal, ops};
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::process::ExitCode;

const BACKUPS: &str = "/var/backups/nexusos";

fn bad() -> io::Error {
    io::Error::other("Not understood.")
}

fn number<T: std::str::FromStr>(s: &OsString) -> io::Result<T> {
    s.to_str().and_then(|s| s.parse().ok()).ok_or_else(bad)
}

fn digest(s: &OsString) -> io::Result<Vec<u8>> {
    let s = s
        .to_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(bad)?;
    (0..32)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(|_| bad()))
        .collect()
}

/// Every pair is read before anything is done; all are tried.
fn each(args: &[OsString], act: impl Fn(i32, u64) -> io::Result<()>) -> io::Result<()> {
    if args.is_empty() || !args.len().is_multiple_of(2) || args.len() > 2 * MOST_PROCESSES {
        return Err(bad());
    }
    let pairs = args
        .chunks(2)
        .map(|c| Ok((number(&c[0])?, number(&c[1])?)))
        .collect::<io::Result<Vec<(i32, u64)>>>()?;
    let mut failed = Ok(());
    for (pid, start) in pairs {
        if let Err(e) = act(pid, start) {
            // Ended in the meantime is what was wanted.
            if e.raw_os_error() != Some(3) {
                failed = Err(e);
            }
        }
    }
    failed
}

fn run(args: &[OsString]) -> io::Result<()> {
    if !rustix::process::geteuid().is_root() {
        return Err(io::Error::other("Run through pkexec."));
    }
    let words: Vec<&str> = args.iter().map(|a| a.to_str().unwrap_or("")).collect();
    match (words.first().copied(), args.len()) {
        (Some("write"), 3) => {
            let old = digest(&args[2])?;
            let mut content = Vec::new();
            io::stdin().take(ops::MOST + 1).read_to_end(&mut content)?;
            ops::write(Path::new(&args[1]), &old, &content, 0, Path::new(BACKUPS))
        }
        (Some("signal"), _) => {
            let signal = Signal::parse(words.get(1).copied().unwrap_or("")).ok_or_else(bad)?;
            each(&args[2..], |pid, start| ops::signal(pid, start, signal))
        }
        (Some("renice"), _) => {
            let nice: i32 = number(args.get(1).ok_or_else(bad)?)?;
            each(&args[2..], |pid, start| ops::renice(pid, start, nice))
        }
        _ => Err(bad()),
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
