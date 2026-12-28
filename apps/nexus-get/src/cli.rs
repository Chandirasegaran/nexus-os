//! The command line, for other programs of NexusOS and for tests.

use std::{
    io::{IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use nexus_get::{Download, Options, Request, State, Status};

const USAGE: &str = "usage: nexus-get URL [-o PATH]
Downloads one file, over every network that Network boost shares.
PATH is a folder or the file's name; a file that is there is never replaced.";

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

fn parse(args: &[String]) -> Option<Request> {
    let (mut url, mut to) = (None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-o" => to = Some(PathBuf::from(args.next()?)),
            a if !a.starts_with('-') && url.is_none() => url = Some(a.to_owned()),
            _ => return None,
        }
    }
    let mut request = Request::new(url?, ".".into());
    if let Some(to) = to {
        if to.is_dir() {
            request.folder = to;
        } else {
            request.name = Some(to.file_name()?.to_str()?.to_owned());
            if let Some(folder) = to.parent().filter(|p| !p.as_os_str().is_empty()) {
                request.folder = folder.to_owned();
            }
        }
    }
    Some(request)
}

fn line(status: &Status) -> String {
    let percent = status.percent().map_or_else(
        || format!("{} MB", status.done / 1_000_000),
        |p| format!("{p} %"),
    );
    format!(
        "{percent}  {:.1} MB/s  {}",
        status.speed as f64 / 1e6,
        status.carried.join(", ")
    )
}

/// Ctrl+C removes what was written.
fn watch_for_interrupt() {
    extern "C" fn interrupted(_: libc::c_int) {
        INTERRUPTED.store(true, Ordering::SeqCst);
    }
    nexus_get::on_interrupt(interrupted);
}

pub fn run(args: &[String]) -> ExitCode {
    let Some(request) = parse(args) else {
        let help = args.iter().any(|a| a == "-h" || a == "--help");
        eprintln!("{USAGE}");
        return ExitCode::from(if help { 0 } else { 2 });
    };
    watch_for_interrupt();
    let download = Download::start(
        request,
        Options::default(),
        nexus_get::lines::system(),
        |_| {},
    );
    let terminal = std::io::stderr().is_terminal();
    let mut tenth = 0;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        if INTERRUPTED.load(Ordering::SeqCst) {
            download.cancel();
        }
        let status = download.status();
        if terminal && status.state == State::Running {
            eprint!("\r{}\x1b[K", line(&status));
            let _ = std::io::stderr().flush();
        } else if status.percent().is_some_and(|p| p / 10 > tenth) {
            tenth = status.percent().unwrap_or(0) / 10;
            eprintln!("{}", line(&status));
        }
        if !status.state.is_over() {
            continue;
        }
        if terminal {
            eprintln!();
        }
        return match status.state {
            State::Done => {
                if let Some(path) = status.path {
                    println!("{}", path.display());
                }
                ExitCode::SUCCESS
            }
            State::Failed(t) | State::Refused(t) => {
                eprintln!("nexus-get: {}", t.words());
                ExitCode::FAILURE
            }
            _ => ExitCode::from(130),
        };
    }
}
