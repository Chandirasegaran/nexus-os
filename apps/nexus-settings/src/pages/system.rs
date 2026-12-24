//! Services of the system, spoken to from threads of their own so that the
//! window never waits for them.

use super::Msg;
use iced::Task;
use zbus::blocking::Connection;

/// Run `work` elsewhere and take its answer as a message.
pub fn later(work: impl FnOnce() -> Msg + Send + 'static) -> Task<Msg> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(work());
    });
    Task::run(rx, |m| m)
}

pub fn bus() -> zbus::Result<Connection> {
    Connection::system()
}

/// The words of a refusal, short enough to show.
pub fn why(e: &zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, words, _) => {
            if name.as_str().contains("NotAuthorized") || name.as_str().contains("AccessDenied") {
                "Not allowed: the password was refused or not given".into()
            } else {
                words.clone().unwrap_or_else(|| name.to_string())
            }
        }
        other => other.to_string(),
    }
}

/// The output of a program, or why it failed.
pub fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new(program)
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().last().unwrap_or("it failed").trim().to_owned())
    }
}
