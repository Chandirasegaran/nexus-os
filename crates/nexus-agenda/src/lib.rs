//! Calendar files, repeat rules and alarms, for the Calendar, the Clock, the
//! top bar and the reminder service.
#![forbid(unsafe_code)]

pub mod clock;
pub mod due;
pub mod event;
pub mod ics;
pub mod quick;
pub mod rrule;
pub mod store;

use chrono_tz::Tz;
use std::{
    io,
    path::{Path, PathBuf},
};

/// The computer's zone: `TZ` when it names one, else the system's.
pub fn local_tz() -> Tz {
    std::env::var("TZ")
        .ok()
        .and_then(|t| t.trim_start_matches(':').parse().ok())
        .or_else(|| iana_time_zone::get_timezone().ok()?.parse().ok())
        .unwrap_or(Tz::UTC)
}

/// `[calendar]` in the settings file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prefs {
    pub week_start: chrono::Weekday,
    pub week_numbers: bool,
}

impl Prefs {
    pub fn of(table: &nexus_config::toml::Table) -> Self {
        let section = table.get("calendar").and_then(|v| v.as_table());
        let day = section
            .and_then(|s| s.get("week_start"))
            .and_then(|v| v.as_str());
        Self {
            week_start: match day {
                Some("sunday") => chrono::Weekday::Sun,
                Some("saturday") => chrono::Weekday::Sat,
                _ => chrono::Weekday::Mon,
            },
            week_numbers: section
                .and_then(|s| s.get("week_numbers"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        }
    }

    pub fn save(self) -> io::Result<()> {
        let day = match self.week_start {
            chrono::Weekday::Sun => "sunday",
            chrono::Weekday::Sat => "saturday",
            _ => "monday",
        };
        nexus_config::edit(|t| {
            let mut section = nexus_config::toml::Table::new();
            section.insert("week_start".into(), day.into());
            section.insert("week_numbers".into(), self.week_numbers.into());
            t.insert("calendar".into(), section.into());
        })
    }
}

/// Tell `changed` when something in these folders, or one folder below, is
/// written or removed. Sleeps on inotify; nothing polls.
pub fn watch(dirs: Vec<PathBuf>, mut changed: impl FnMut() + Send + 'static) -> io::Result<()> {
    use rustix::fs::inotify::{self, WatchFlags};
    for dir in &dirs {
        std::fs::create_dir_all(dir)?;
    }
    let fd = nexus_config::notifier()?;
    let add = move |fd: &std::os::fd::OwnedFd| {
        let flags = WatchFlags::CLOSE_WRITE
            | WatchFlags::MOVED_TO
            | WatchFlags::MOVED_FROM
            | WatchFlags::CREATE
            | WatchFlags::DELETE;
        for dir in &dirs {
            let _ = inotify::add_watch(fd, dir, flags);
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    let _ = inotify::add_watch(fd, entry.path(), flags);
                }
            }
        }
    };
    add(&fd);
    std::thread::Builder::new()
        .name("agenda-watch".into())
        .spawn(move || {
            let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
            let mut reader = inotify::Reader::new(&fd, &mut buffer);
            loop {
                let mut hit = false;
                loop {
                    match reader.next() {
                        // A file being written beside is not news yet.
                        Ok(event) => {
                            hit |= event
                                .file_name()
                                .is_none_or(|n| !n.to_bytes().ends_with(b".tmp"));
                        }
                        Err(rustix::io::Errno::INTR) => continue,
                        Err(_) => return,
                    }
                    if reader.is_buffer_empty() {
                        break;
                    }
                }
                if hit {
                    add(&fd);
                    changed();
                }
            }
        })?;
    Ok(())
}

/// Sleep until the wall clock reaches `at`, also across a suspend.
pub fn wait_until(at: chrono::DateTime<chrono::Utc>) {
    use rustix::time::{Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec};
    let spec = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec {
            tv_sec: at.timestamp().max(1),
            tv_nsec: at.timestamp_subsec_nanos().min(999_999_999).into(),
        },
    };
    let done = rustix::time::timerfd_create(TimerfdClockId::Realtime, TimerfdFlags::CLOEXEC)
        .and_then(|fd| {
            rustix::time::timerfd_settime(&fd, TimerfdTimerFlags::ABSTIME, &spec)?;
            rustix::io::read(&fd, &mut [0u8; 8])
        });
    if done.is_err() {
        let left = (at - chrono::Utc::now()).to_std().unwrap_or_default();
        std::thread::sleep(left);
    }
}

/// Let the reminder service look again. It does nothing where there is no
/// systemd, and is not waited for.
pub fn poke() {
    let child = std::process::Command::new("systemctl")
        .args(["--user", "start", "--no-block", "nexus-remind.service"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        std::thread::spawn(move || child.wait());
    }
}

/// Whether this computer can wake itself from sleep: a hardware clock with an
/// alarm that is let wake it. `sys` is `/sys`.
pub fn can_wake(sys: &Path) -> bool {
    std::fs::read_dir(sys.join("class/rtc"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|rtc| {
            let rtc = rtc.path();
            // The kernel makes `wakealarm` only for a clock that can; it can
            // still be switched off.
            rtc.join("wakealarm").exists()
                && std::fs::read_to_string(rtc.join("device/power/wakeup"))
                    .map_or(true, |s| s.trim() != "disabled")
        })
}

#[test]
fn a_computer_without_a_wake_alarm_is_told_apart() {
    let sys = test_dir("wake");
    assert!(!can_wake(&sys));
    let rtc = sys.join("class/rtc/rtc0");
    std::fs::create_dir_all(rtc.join("device/power")).unwrap();
    assert!(!can_wake(&sys));
    std::fs::write(rtc.join("wakealarm"), "").unwrap();
    assert!(can_wake(&sys));
    std::fs::write(rtc.join("device/power/wakeup"), "disabled\n").unwrap();
    assert!(!can_wake(&sys));
    std::fs::write(rtc.join("device/power/wakeup"), "enabled\n").unwrap();
    assert!(can_wake(&sys));
}

pub fn is_ics(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ics") || e.eq_ignore_ascii_case("ical"))
}

#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agenda-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("test folder");
    dir
}
