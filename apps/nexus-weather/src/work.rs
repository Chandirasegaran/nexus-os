//! What must not run on the window's thread: each piece on a thread of its
//! own, its result sent back as a message.

use crate::app::Msg;
use iced::{Task, futures::channel::oneshot};
use std::{
    process::{Command, Stdio},
    time::Duration,
};

/// The service decides whether anything is asked; this only gives it the chance.
const AGAIN: Duration = Duration::from_secs(5 * 60);

pub fn away<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    then: impl Fn(T) -> Msg + Send + 'static,
) -> Task<Msg> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        // Nobody waits any more once the window has closed.
        let _ = tx.send(work());
    });
    Task::future(rx).then(move |r| match r {
        Ok(v) => Task::done(then(v)),
        // The thread died; there is nothing to report.
        Err(oneshot::Canceled) => Task::none(),
    })
}

/// Let the service fetch what is due, then read its cache again.
pub fn service() -> Task<Msg> {
    away(nexus_forecast::ask, |()| Msg::Read)
}

pub fn later() -> Task<Msg> {
    away(|| std::thread::sleep(AGAIN), |()| Msg::Again)
}

/// Whether the desktop is saving battery; a computer that cannot say is not.
pub fn saver() -> Task<Msg> {
    away(
        || {
            Command::new("busctl")
                .args([
                    "--system",
                    "--timeout=2",
                    "get-property",
                    "net.hadess.PowerProfiles",
                    "/net/hadess/PowerProfiles",
                    "net.hadess.PowerProfiles",
                    "ActiveProfile",
                ])
                .stderr(Stdio::null())
                .output()
                .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("power-saver"))
        },
        Msg::Saver,
    )
}
