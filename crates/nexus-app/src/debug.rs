//! A socket the tests use to read the app's state. Off unless
//! `NEXUS_<SLUG>_DEBUG` names a path.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    path::PathBuf,
    sync::mpsc,
    time::Duration,
};

pub fn path(slug: &str) -> Option<PathBuf> {
    let name = format!("NEXUS_{}_DEBUG", slug.to_uppercase().replace('-', "_"));
    Some(std::env::var_os(name)?.into())
}

/// `ask` is given the command and where to put the answer.
pub fn serve(path: PathBuf, ask: impl Fn(String, mpsc::Sender<String>) + Send + 'static) {
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else {
        eprintln!("cannot listen on {}", path.display());
        return;
    };
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut line = String::new();
            if BufReader::new(&stream).read_line(&mut line).is_err() {
                continue;
            }
            let (tx, rx) = mpsc::channel();
            ask(line.trim().to_owned(), tx);
            if let Ok(answer) = rx.recv_timeout(Duration::from_secs(10)) {
                let _ = stream.write_all(answer.as_bytes());
                let _ = stream.write_all(b"\n");
            }
        }
    });
}

/// The memory this process is charged for, in kB.
pub fn pss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/smaps_rollup")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("Pss:"))
                .and_then(|l| l.split_whitespace().next()?.parse().ok())
        })
        .unwrap_or(0)
}
