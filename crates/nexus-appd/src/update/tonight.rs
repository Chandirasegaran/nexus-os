//! What installs without somebody pressing a button: what was set for
//! "Tonight", and fixes when the person wants them by themselves. Looked at
//! every hour by `nexus-update-tonight.timer`.

use super::{check, choices, is_fix, offer, state_dir};
use crate::{
    Result,
    work::{Job, Work},
    write_atomic,
};
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

/// Set while the person asked for "Tonight".
pub const FLAG: &str = "tonight";
/// What went wrong with the last install nobody was watching.
pub const FAILED: &str = "update-failed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    Nothing,
    /// Everything that is offered: the person asked.
    All,
    /// NexusOS alone: it installs by itself.
    System,
}

#[derive(Debug, Clone, Copy)]
pub struct Now<'a> {
    pub hour: u8,
    pub time: u64,
    pub low_battery: bool,
    pub metered: bool,
    pub scheduled: bool,
    pub choices: &'a choices::Choices,
}

pub fn decide(now: Now<'_>, offer: &offer::Offer) -> Do {
    let c = now.choices;
    if c.active(now.hour) || now.low_battery || offer.is_empty() || offer.refused.is_some() {
        return Do::Nothing;
    }
    if now.scheduled {
        return Do::All;
    }
    if now.metered && c.avoid_metered {
        return Do::Nothing;
    }
    let Some(system) = &offer.system else {
        return Do::Nothing;
    };
    let paused = now.time < c.paused_until;
    let by_itself = if system.security {
        c.auto_fixes
    } else if paused {
        false
    } else if is_fix(&offer.current, &system.version) {
        c.auto_fixes
    } else {
        !c.ask_new_version
    };
    if by_itself { Do::System } else { Do::Nothing }
}

/// The hour of the day where the computer is.
pub fn hour() -> u8 {
    crate::apt::read("/usr/bin/date", &["+%H"])
        .ok()
        .and_then(|h| h.trim().parse().ok())
        .unwrap_or(12)
}

/// Running on a battery that is below 40 %.
pub fn low_battery() -> bool {
    let Ok(dir) = fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    dir.flatten().any(|e| {
        let read = |f: &str| {
            fs::read_to_string(e.path().join(f))
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        // Batteries of mice and pads say "Device".
        read("type") == "Battery"
            && read("scope") != "Device"
            && read("status") == "Discharging"
            && read("capacity").parse::<u8>().is_ok_and(|p| p < 40)
    })
}

/// NetworkManager's mark for a connection that costs by the byte.
pub fn metered() -> bool {
    let value = (|| {
        let bus = zbus::blocking::Connection::system().ok()?;
        let proxy = zbus::blocking::Proxy::new(
            &bus,
            "org.freedesktop.NetworkManager",
            "/org/freedesktop/NetworkManager",
            "org.freedesktop.NetworkManager",
        )
        .ok()?;
        proxy.get_property::<u32>("Metered").ok()
    })();
    // 1 is yes, 3 is a guessed yes.
    matches!(value, Some(1 | 3))
}

impl Work {
    pub fn schedule(&self, on: bool) -> Result<()> {
        self.prepare()?;
        let flag = self.state.join(FLAG);
        if on {
            write_atomic(&flag, b"")?;
        } else {
            crate::work::remove_if_exists(&flag)?;
        }
        Ok(())
    }

    /// The hourly look. Returns what it did.
    pub fn tonight(&self, progress: &mut dyn FnMut(u32, &str)) -> Result<Do> {
        let choices = choices::load();
        let hour = hour();
        if choices.active(hour) {
            return Ok(Do::Nothing);
        }
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let scheduled = state_dir().join(FLAG).exists();
        let metered = metered();
        // The list may be a day old on a computer that was off.
        if time.saturating_sub(check::last().when) > 12 * 3600 && !(metered && choices.avoid_metered)
        {
            self.check(false)?;
        }
        let offer = offer::offer().map_err(crate::Error::Message)?;
        let what = decide(
            Now {
                hour,
                time,
                low_battery: low_battery(),
                metered,
                scheduled,
                choices: &choices,
            },
            &offer,
        );
        let job = match what {
            Do::Nothing => return Ok(what),
            Do::All => Job::Update(Vec::new()),
            Do::System => Job::Update(vec![super::PACKAGE.into()]),
        };
        let done = self.run(&job, false, progress);
        let failed = self.state.join(FAILED);
        match &done {
            Ok(()) => {
                self.schedule(false)?;
                crate::work::remove_if_exists(&failed)?;
            }
            Err(e) => write_atomic(&failed, e.to_string().as_bytes())?,
        }
        done.map(|()| what)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::offer::{Offer, System};

    fn offer(version: &str, security: bool) -> Offer {
        Offer {
            current: "0.1.1".into(),
            system: Some(System {
                version: version.into(),
                security,
                bytes: 1,
            }),
            ..Offer::default()
        }
    }

    #[test]
    fn what_installs_by_itself() {
        let c = choices::Choices::default();
        let now = Now {
            hour: 2,
            time: 100,
            low_battery: false,
            metered: false,
            scheduled: false,
            choices: &c,
        };
        assert_eq!(decide(now, &offer("0.1.2", false)), Do::System);
        assert_eq!(decide(now, &offer("0.2.0", false)), Do::Nothing);
        assert_eq!(decide(Now { hour: 12, ..now }, &offer("0.1.2", false)), Do::Nothing);
        assert_eq!(decide(Now { low_battery: true, ..now }, &offer("0.1.2", false)), Do::Nothing);
        assert_eq!(decide(Now { metered: true, ..now }, &offer("0.1.2", false)), Do::Nothing);
        assert_eq!(decide(Now { scheduled: true, ..now }, &offer("0.2.0", false)), Do::All);
        let paused = choices::Choices {
            paused_until: 200,
            ..c.clone()
        };
        let p = Now { choices: &paused, ..now };
        assert_eq!(decide(p, &offer("0.1.2", false)), Do::Nothing);
        assert_eq!(decide(p, &offer("0.1.2", true)), Do::System);
        let off = choices::Choices {
            auto_fixes: false,
            ask_new_version: false,
            ..c
        };
        let o = Now { choices: &off, ..now };
        assert_eq!(decide(o, &offer("0.1.2", true)), Do::Nothing);
        assert_eq!(decide(o, &offer("0.2.0", false)), Do::System);
    }
}
