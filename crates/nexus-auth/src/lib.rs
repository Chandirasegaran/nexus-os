//! What the lock screen, the login screen and the password window share.
//!
//! PAM decides whether a password is right, in a child process. Passwords are
//! held only in [`secret::Secret`].

pub mod look;
pub mod pam;
pub mod secret;
pub mod user;
pub mod wait;

#[cfg(feature = "ui")]
pub mod ui;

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
