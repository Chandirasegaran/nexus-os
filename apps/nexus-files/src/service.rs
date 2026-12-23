//! `org.freedesktop.FileManager1`: "show this in the folder" from browsers and
//! other programs. A small process of its own that D-Bus starts when asked; it
//! hands each request to the file manager and leaves when nobody asks again.

use std::process::{Command, ExitCode};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

struct FileManager(Sender<Vec<String>>);

/// Only local files: a remote address from a web page is not followed.
fn local(uris: &[String]) -> Vec<String> {
    uris.iter()
        .filter_map(|u| crate::uri::path(u.as_bytes()))
        .filter_map(|p| p.into_os_string().into_string().ok())
        .take(20)
        .collect()
}

pub fn arguments(flag: Option<&str>, uris: &[String]) -> Option<Vec<String>> {
    let paths = local(uris);
    if paths.is_empty() {
        return None;
    }
    let mut args = vec!["--new-window".to_owned()];
    args.extend(flag.map(str::to_owned));
    args.extend(paths);
    Some(args)
}

impl FileManager {
    fn ask(&self, flag: Option<&str>, uris: &[String]) {
        if let Some(args) = arguments(flag, uris) {
            let _ = self.0.send(args);
        }
    }
}

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    fn show_folders(&self, uris: Vec<String>, _startup_id: String) {
        self.ask(None, &uris);
    }

    fn show_items(&self, uris: Vec<String>, _startup_id: String) {
        self.ask(Some("--select"), &uris);
    }

    fn show_item_properties(&self, uris: Vec<String>, _startup_id: String) {
        self.ask(Some("--properties"), &uris);
    }
}

pub fn run() -> ExitCode {
    let (tx, rx) = channel();
    let served = zbus::blocking::connection::Builder::session()
        .and_then(|b| b.serve_at("/org/freedesktop/FileManager1", FileManager(tx)))
        .and_then(|b| b.name("org.freedesktop.FileManager1"))
        .and_then(zbus::blocking::connection::Builder::build);
    let Ok(_connection) = served else {
        return ExitCode::FAILURE;
    };
    let Ok(program) = std::env::current_exe() else {
        return ExitCode::FAILURE;
    };
    while let Ok(args) = rx.recv_timeout(Duration::from_secs(30)) {
        if let Ok(mut child) = Command::new(&program).args(args).spawn() {
            std::thread::spawn(move || child.wait());
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_local_files() {
        let uris = ["file:///tmp/a%20b".to_owned(), "http://x/y".to_owned()];
        assert_eq!(
            super::arguments(Some("--select"), &uris).unwrap(),
            ["--new-window", "--select", "/tmp/a b"]
        );
        assert_eq!(super::arguments(None, &["smb://h/x".to_owned()]), None);
    }
}
