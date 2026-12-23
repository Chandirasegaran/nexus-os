//! The screen program itself.

pub mod boot;
pub mod password;
pub mod scene;
pub mod screen;
pub mod service;
pub mod shutdown;
mod systemd;
pub mod text;
pub mod vt;
pub mod words;

use std::io::Write;
use std::time::Duration;

/// CLOCK_MONOTONIC, the clock of page flip events and of systemd.
pub fn now() -> Duration {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: t is a valid timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// A line in the kernel log. Never give this a secret.
pub fn log(text: &str) {
    if let Ok(mut kmsg) = std::fs::OpenOptions::new().write(true).open("/dev/kmsg") {
        let _ = kmsg.write_all(format!("<6>nexus-splash: {text}\n").as_bytes());
    } else {
        eprintln!("nexus-splash: {text}");
    }
}

/// Whether the kernel command line has `word`.
pub fn cmdline_has(word: &str) -> bool {
    std::fs::read_to_string("/proc/cmdline")
        .is_ok_and(|c| c.split_ascii_whitespace().any(|w| w == word))
}

/// The system's language is Tamil.
pub fn tamil() -> bool {
    [
        "/etc/nexus/splash-lang",
        "/etc/locale.conf",
        "/etc/default/locale",
    ]
    .iter()
    .filter_map(|p| std::fs::read_to_string(p).ok())
    .find_map(|text| {
        text.lines().find_map(|l| {
            l.strip_prefix("LANG=")
                .map(|v| v.trim_matches('"').starts_with("ta"))
        })
    })
    .unwrap_or(false)
}

/// poll() on a few file descriptors; returns which are ready.
pub fn poll(fds: &[i32], timeout: Option<Duration>) -> Vec<bool> {
    let mut set: Vec<libc::pollfd> = fds
        .iter()
        .map(|&fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    let ts = timeout.map(|d| libc::timespec {
        tv_sec: d.as_secs() as libc::time_t,
        tv_nsec: libc::c_long::from(d.subsec_nanos()),
    });
    let ts = ts.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: the set and the timespec outlive the call.
    unsafe {
        libc::ppoll(
            set.as_mut_ptr(),
            set.len() as libc::nfds_t,
            ts,
            std::ptr::null(),
        )
    };
    set.iter().map(|p| p.revents != 0).collect()
}
