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
/// Which version that was, and when.
const TRIED: &str = "update-tried";
const DAY: u64 = 24 * 3600;

/// Whether `version` failed less than a day ago. It is not tried again every
/// hour of the night.
fn failed_lately(tried: &str, version: &str, time: u64) -> bool {
    tried
        .trim()
        .split_once(' ')
        .and_then(|(when, what)| Some((when.parse::<u64>().ok()?, what)))
        .is_some_and(|(when, what)| what == version && time >= when && time - when < DAY)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    Nothing,
    /// Everything that is offered: the person asked.
    All,
    /// What installs by itself: NexusOS, and these packages at these versions.
    Auto {
        system: bool,
        fixes: Vec<(String, String)>,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Now<'a> {
    pub hour: u8,
    pub time: u64,
    pub low_battery: bool,
    pub metered: bool,
    pub scheduled: bool,
    pub choices: &'a choices::Choices,
    /// Versions the person has undone: they do not come back by themselves.
    pub undone: &'a [(String, String)],
}

pub fn decide(now: Now<'_>, offer: &offer::Offer) -> Do {
    let c = now.choices;
    if c.active(now.hour) || now.low_battery || offer.is_empty() || offer.refused.is_some() {
        return Do::Nothing;
    }
    if now.scheduled {
        return Do::All;
    }
    if !c.auto_fixes || now.time < c.paused_until || (now.metered && c.avoid_metered) {
        return Do::Nothing;
    }
    let undone = |name: &str, version: &str| {
        now.undone
            .iter()
            .any(|(n, v)| n == name && v == version)
    };
    // A new version asks first, unless that was switched off too.
    let system = offer.system.as_ref().is_some_and(|s| {
        (is_fix(&offer.current, &s.version) || !c.ask_new_version)
            && !undone(super::PACKAGE, &s.version)
    });
    let fixes: Vec<_> = offer
        .fixes
        .iter()
        .filter(|(n, v)| !undone(n, v))
        .cloned()
        .collect();
    if system || !fixes.is_empty() {
        Do::Auto { system, fixes }
    } else {
        Do::Nothing
    }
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
        let mut undone = self.undone();
        // Somebody went back from this version: not again by itself.
        if let Some(left) = self.restore_left() {
            undone.push((super::PACKAGE.to_owned(), left));
        }
        let mut what = decide(
            Now {
                hour,
                time,
                low_battery: low_battery(),
                metered,
                scheduled,
                choices: &choices,
                undone: &undone,
            },
            &offer,
        );
        let version = offer.system.as_ref().map_or("", |s| s.version.as_str());
        // A new NexusOS by itself needs a place for its restore point. Without
        // one it waits, and everything else still installs.
        let waits = matches!(what, Do::Auto { system: true, .. }) && self.restore_full();
        if waits {
            write_atomic(&self.state.join(FAILED), crate::restore::TWO_KEPT.as_bytes())?;
            if let Do::Auto { system, .. } = &mut what {
                *system = false;
            }
        }
        let job = match &what {
            Do::Nothing => return Ok(what),
            Do::All => Job::Update(Vec::new()),
            Do::Auto { system, fixes } => {
                // Another program has apt: the next hour will do.
                if crate::work::apt_taken() {
                    return Ok(Do::Nothing);
                }
                let system = system.then_some(version);
                let chosen = self.without_others(system, fixes)?;
                if chosen.is_empty() {
                    return Ok(Do::Nothing);
                }
                Job::Fixes(chosen)
            }
        };
        // What this attempt is, so that the same one is not tried all night.
        let key = match &job {
            Job::Fixes(all) => all
                .iter()
                .map(|(n, v)| format!("{n}={v}"))
                .collect::<Vec<_>>()
                .join(","),
            _ => version.to_owned(),
        };
        let tried = self.state.join(TRIED);
        if !scheduled
            && failed_lately(&fs::read_to_string(&tried).unwrap_or_default(), &key, time)
        {
            return Ok(Do::Nothing);
        }
        // Never without a way back: `run` refuses when it cannot be kept.
        let done = self.run(&job, false, progress);
        let failed = self.state.join(FAILED);
        match &done {
            Ok(()) => {
                self.schedule(false)?;
                if !waits {
                    crate::work::remove_if_exists(&failed)?;
                }
                crate::work::remove_if_exists(&tried)?;
            }
            Err(e) => {
                write_atomic(&failed, why(e).as_bytes())?;
                write_atomic(&tried, format!("{time} {key}").as_bytes())?;
                // The person is told, and may choose "Tonight" again.
                self.schedule(false)?;
            }
        }
        done.map(|()| what)
    }
}

/// What the notice and the page say after an install nobody was watching.
fn why(e: &crate::Error) -> String {
    match e {
        crate::Error::NoRoomForUndo => {
            "There is too little space to keep a way back, so nothing was installed.".to_owned()
        }
        e => e.to_string(),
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
    fn a_failed_version_is_left_alone_for_a_day() {
        let tried = "1000 0.1.2";
        assert!(failed_lately(tried, "0.1.2", 1000 + 3600));
        assert!(!failed_lately(tried, "0.1.2", 1000 + DAY));
        assert!(!failed_lately(tried, "0.1.3", 1000 + 3600));
        // A clock set back must not hold it for ever.
        assert!(!failed_lately(tried, "0.1.2", 10));
        assert!(!failed_lately("", "0.1.2", 10) && !failed_lately("x y", "y", 10));
    }

    fn names(all: &[(&str, &str)]) -> Vec<(String, String)> {
        all.iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn auto(system: bool, fixes: &[(&str, &str)]) -> Do {
        Do::Auto {
            system,
            fixes: names(fixes),
        }
    }

    fn on() -> choices::Choices {
        choices::Choices {
            auto_fixes: true,
            ..choices::Choices::default()
        }
    }

    fn night(choices: &choices::Choices) -> Now<'_> {
        Now {
            hour: 2,
            time: 100,
            low_battery: false,
            metered: false,
            scheduled: false,
            choices,
            undone: &[],
        }
    }

    /// A NexusOS version, a security fix and Firefox wait.
    fn everything(version: &str, security: bool) -> Offer {
        Offer {
            fixes: names(&[("openssl", "2"), ("firefox", "9")]),
            security: vec!["openssl".into()],
            ..offer(version, security)
        }
    }

    const FIXES: &[(&str, &str)] = &[("openssl", "2"), ("firefox", "9")];

    #[test]
    fn switched_off_nothing_installs_by_itself() {
        for ask_new_version in [true, false] {
            let c = choices::Choices {
                ask_new_version,
                ..choices::Choices::default()
            };
            for version in ["0.1.2", "0.2.0"] {
                for security in [true, false] {
                    assert_eq!(decide(night(&c), &everything(version, security)), Do::Nothing);
                }
            }
        }
        // What the person asked for tonight is not "by itself".
        let c = choices::Choices::default();
        let asked = Now {
            scheduled: true,
            ..night(&c)
        };
        assert_eq!(decide(asked, &offer("0.2.0", false)), Do::All);
    }

    #[test]
    fn switched_on_it_installs_what_the_switch_covers() {
        let c = on();
        let o = everything("0.1.2", false);
        assert_eq!(decide(night(&c), &o), auto(true, FIXES));
        // A new version asks first, a security mark does not change that.
        assert_eq!(decide(night(&c), &everything("0.2.0", true)), auto(false, FIXES));
        assert_eq!(decide(night(&c), &offer("0.2.0", true)), Do::Nothing);
        let sure = choices::Choices {
            ask_new_version: false,
            ..on()
        };
        assert_eq!(decide(night(&sure), &offer("0.2.0", false)), auto(true, &[]));
        // Ordinary updates from Debian wait for the person.
        let ordinary = Offer {
            others: vec![crate::Change::default()],
            ..Offer::default()
        };
        assert_eq!(decide(night(&c), &ordinary), Do::Nothing);
    }

    #[test]
    fn a_pause_holds_security_too() {
        let c = choices::Choices {
            paused_until: 200,
            ..on()
        };
        assert_eq!(decide(night(&c), &everything("0.1.2", true)), Do::Nothing);
        let after = Now {
            time: 200,
            ..night(&c)
        };
        assert_eq!(decide(after, &everything("0.1.2", true)), auto(true, FIXES));
    }

    #[test]
    fn hours_battery_metered_and_refusals() {
        let c = on();
        let now = night(&c);
        let o = everything("0.1.2", true);
        for held in [
            Now { hour: 12, ..now },
            Now { low_battery: true, ..now },
            Now { metered: true, ..now },
        ] {
            assert_eq!(decide(held, &o), Do::Nothing, "{held:?}");
        }
        let anyway = choices::Choices {
            avoid_metered: false,
            ..on()
        };
        let metered = Now {
            metered: true,
            ..night(&anyway)
        };
        assert_eq!(decide(metered, &o), auto(true, FIXES));
        let refused = Offer {
            refused: Some("no".into()),
            ..o
        };
        assert_eq!(decide(now, &refused), Do::Nothing);
    }

    #[test]
    fn what_was_undone_does_not_come_back_by_itself() {
        let c = on();
        let undone = names(&[("openssl", "2"), ("nexusos", "0.1.2")]);
        let now = Now {
            undone: &undone,
            ..night(&c)
        };
        assert_eq!(
            decide(now, &everything("0.1.2", true)),
            auto(false, &[("firefox", "9")])
        );
        // A newer version does.
        assert_eq!(decide(now, &offer("0.1.3", false)), auto(true, &[]));
    }

    #[test]
    fn no_room_is_said_in_plain_words() {
        assert!(why(&crate::Error::NoRoomForUndo).contains("too little space to keep a way back"));
    }
}
