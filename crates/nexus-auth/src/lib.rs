//! What the lock screen, the login screen and the password window share.
//!
//! PAM decides whether a password is right, in a child process. Passwords are
//! held only in [`secret::Secret`].

pub mod face;
pub mod look;
pub mod pam;
pub mod pin;
pub mod secret;
pub mod user;
pub mod wait;

#[cfg(feature = "ui")]
pub mod ui;

/// What `nexus-comp` kept for us from before a restart.
pub fn kept() -> String {
    std::env::var("NEXUS_KEPT").unwrap_or_default()
}

/// Ask `nexus-comp` to keep one line over restarts of this program.
pub fn keep(line: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "NEXUS-KEEP {line}");
    let _ = out.flush();
}

/// Keep this process's memory out of core files and away from debuggers.
pub fn private_memory() {
    // SAFETY: both calls take plain numbers.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &none);
    }
}
