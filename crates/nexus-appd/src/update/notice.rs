//! Which notice to show, if any (docs/upgrades.md, "The notification"). Pure,
//! so that each kind is tested without a desktop.

use super::{newer, offer::Offer};
use serde::{Deserialize, Serialize};

const DAY: u64 = 24 * 3600;
/// With the switch on, fixes go in at night. A computer that is never on then
/// is told after this long.
const LONG: u64 = 2 * DAY;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Version { version: String, security: bool },
    /// This many of Debian's security fixes wait.
    Fixes(usize),
    Restart,
    Installed(String),
    Failed(String),
}

/// What has been said already.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Said {
    pub version: String,
    /// When, for this version, oldest first.
    pub times: Vec<u64>,
    /// The restart notice, for the start the computer had then.
    pub restart_boot: String,
    pub failed: String,
    /// Debian's security fixes: since when some have waited, and when that was
    /// last said.
    pub fixes_since: u64,
    pub fixes_at: u64,
    /// The NexusOS last seen running.
    pub running: String,
}

#[derive(Debug, Clone, Default)]
pub struct Facts<'a> {
    pub now: u64,
    pub offer: Option<&'a Offer>,
    pub restart_needed: bool,
    /// Identifies this start of the computer.
    pub boot: &'a str,
    pub failed: &'a str,
    /// Installed NexusOS.
    pub installed: &'a str,
    /// The package has been updated at least once on this computer.
    pub was_updated: bool,
    /// Notices were switched off; security still comes.
    pub off: bool,
    pub paused: bool,
    /// Updates install by themselves now: switched on and not paused.
    pub by_itself: bool,
}

/// Note since when security fixes have waited.
pub fn seen(said: &mut Said, f: &Facts<'_>) {
    match f.offer {
        Some(o) if o.security.is_empty() => said.fixes_since = 0,
        Some(_) if said.fixes_since == 0 => said.fixes_since = f.now,
        // Nothing known, or it waits already.
        _ => {}
    }
}

/// The one notice that is due now.
pub fn due(f: &Facts<'_>, said: &Said) -> Option<Kind> {
    let system = f.offer.and_then(|o| o.system.as_ref());
    if let Some(s) = system
        && s.security
    {
        let last = (said.version == s.version)
            .then(|| said.times.last())
            .flatten();
        // At once, and again each day until it is installed.
        if last.is_none_or(|t| f.now >= t + DAY) {
            return Some(Kind::Version {
                version: s.version.clone(),
                security: true,
            });
        }
    }
    let fixes = f.offer.map_or(0, |o| o.security.len());
    // At once when nothing will install them; at once a day, as above.
    let long = said.fixes_since != 0 && f.now >= said.fixes_since + LONG;
    if fixes > 0 && (!f.by_itself || long) && (said.fixes_at == 0 || f.now >= said.fixes_at + DAY) {
        return Some(Kind::Fixes(fixes));
    }
    if f.off {
        return None;
    }
    if f.was_updated && !f.installed.is_empty() && newer(f.installed, &said.running) {
        return Some(Kind::Installed(f.installed.to_owned()));
    }
    if f.restart_needed && said.restart_boot != f.boot {
        return Some(Kind::Restart);
    }
    if !f.failed.is_empty() && said.failed != f.failed {
        return Some(Kind::Failed(f.failed.to_owned()));
    }
    let s = system.filter(|s| !s.security)?;
    if f.paused {
        return None;
    }
    let shown = if said.version == s.version {
        said.times.as_slice()
    } else {
        &[]
    };
    // At once, and again every three days while it waits: a computer that is off
    // at night never installs by itself.
    shown.last().is_none_or(|t| f.now >= t + 3 * DAY).then(|| Kind::Version {
        version: s.version.clone(),
        security: false,
    })
}

/// Note that `kind` was shown.
pub fn record(said: &mut Said, kind: &Kind, f: &Facts<'_>) {
    match kind {
        Kind::Version { version, .. } => {
            if said.version != *version {
                said.version.clone_from(version);
                said.times.clear();
            }
            said.times.push(f.now);
            let extra = said.times.len().saturating_sub(4);
            said.times.drain(..extra);
        }
        Kind::Fixes(_) => said.fixes_at = f.now,
        Kind::Restart => f.boot.clone_into(&mut said.restart_boot),
        Kind::Installed(v) => said.running.clone_from(v),
        Kind::Failed(why) => said.failed.clone_from(why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::offer::System;

    fn offer(security: bool) -> Offer {
        Offer {
            current: "0.1.1".into(),
            system: Some(System {
                version: "0.1.2".into(),
                security,
                bytes: 1,
            }),
            ..Offer::default()
        }
    }

    fn times(f: &mut Facts<'_>, at: &[u64]) -> Vec<bool> {
        let mut said = Said::default();
        at.iter()
            .map(|t| {
                f.now = *t;
                let kind = due(f, &said);
                if let Some(k) = &kind {
                    record(&mut said, k, f);
                }
                kind.is_some()
            })
            .collect()
    }

    #[test]
    fn a_version_every_three_days_a_security_fix_daily() {
        let normal = offer(false);
        let mut f = Facts {
            offer: Some(&normal),
            ..Facts::default()
        };
        assert_eq!(
            times(&mut f, &[0, DAY, 3 * DAY, 4 * DAY, 6 * DAY]),
            [true, false, true, false, true]
        );
        let secure = offer(true);
        f.offer = Some(&secure);
        f.off = true;
        f.paused = true;
        assert_eq!(times(&mut f, &[0, 100, DAY, 2 * DAY]), [true, false, true, true]);
    }

    fn waiting(security: &[&str]) -> Offer {
        Offer {
            security: security.iter().map(|s| (*s).to_owned()).collect(),
            ..Offer::default()
        }
    }

    #[test]
    fn debians_security_fixes_are_said_when_nothing_installs_them() {
        let secure = waiting(&["openssl", "libc6"]);
        // Switched off (or paused), also with notices off: at once, then daily.
        let mut f = Facts {
            offer: Some(&secure),
            off: true,
            paused: true,
            ..Facts::default()
        };
        assert_eq!(times(&mut f, &[10, 100, DAY + 10, 2 * DAY + 10]), [true, false, true, true]);
        assert_eq!(due(&f, &Said::default()), Some(Kind::Fixes(2)));
        let none = waiting(&[]);
        f.offer = Some(&none);
        assert_eq!(due(&f, &Said::default()), None);
    }

    #[test]
    fn with_the_switch_on_only_when_they_keep_waiting() {
        let secure = waiting(&["openssl"]);
        let mut f = Facts {
            offer: Some(&secure),
            by_itself: true,
            ..Facts::default()
        };
        let mut said = Said::default();
        let at = |now, said: &mut Said, f: &mut Facts<'_>| {
            f.now = now;
            seen(said, f);
            due(f, said).is_some()
        };
        assert!(!at(10, &mut said, &mut f));
        assert!(!at(DAY, &mut said, &mut f));
        assert!(at(2 * DAY + 10, &mut said, &mut f));
        // Installed: the count starts again with the next ones.
        let none = waiting(&[]);
        f.offer = Some(&none);
        assert!(!at(3 * DAY, &mut said, &mut f));
        f.offer = Some(&secure);
        assert!(!at(4 * DAY, &mut said, &mut f));
    }

    #[test]
    fn off_and_paused_hold_the_others() {
        let normal = offer(false);
        let mut f = Facts {
            offer: Some(&normal),
            restart_needed: true,
            boot: "a",
            off: true,
            ..Facts::default()
        };
        assert_eq!(due(&f, &Said::default()), None);
        f.off = false;
        assert_eq!(due(&f, &Said::default()), Some(Kind::Restart));
        let mut said = Said::default();
        record(&mut said, &Kind::Restart, &f);
        // Once for each start; then the version, unless paused.
        assert!(matches!(due(&f, &said), Some(Kind::Version { .. })));
        f.paused = true;
        assert_eq!(due(&f, &said), None);
    }

    #[test]
    fn installed_is_said_once_after_an_update_only() {
        let mut f = Facts {
            installed: "0.1.1",
            was_updated: false,
            ..Facts::default()
        };
        assert_eq!(due(&f, &Said::default()), None);
        f.was_updated = true;
        let kind = due(&f, &Said::default()).unwrap();
        assert_eq!(kind, Kind::Installed("0.1.1".into()));
        let mut said = Said::default();
        record(&mut said, &kind, &f);
        assert_eq!(due(&f, &said), None);
    }
}
