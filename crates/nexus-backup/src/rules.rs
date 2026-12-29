//! When a backup is due, which older versions go, and when to say something.

use crate::config::{Keep, Kind, Plan, State};

pub const HOUR: u64 = 3600;
pub const DAY: u64 = 24 * HOUR;
/// Checked after this many backups, or this long.
const CHECK_RUNS: u32 = 10;
const CHECK_AGE: u64 = 30 * DAY;

/// Whether the timer should make a backup now. `appeared`: the disk was not
/// there when last looked.
pub fn due(plan: Plan, last_ok: u64, now: u64, there: bool, appeared: bool) -> bool {
    // A clock that was set back must not stop backups for good.
    let age = if last_ok > now + DAY {
        u64::MAX
    } else {
        now.saturating_sub(last_ok)
    };
    // An hour early is better than a day late with an hourly timer.
    there
        && match plan {
            Plan::Daily => age >= DAY - HOUR,
            Plan::Weekly => age >= 7 * DAY - HOUR,
            Plan::Connect => age >= DAY - HOUR || (appeared && age >= HOUR),
            Plan::Manual => false,
        }
}

pub fn check_due(state: &State, now: u64) -> bool {
    state.damaged
        || state.since_check >= CHECK_RUNS
        || (state.since_check > 0 && now.saturating_sub(state.last_check) >= CHECK_AGE)
}

/// What `restic forget` is told. Nothing at all for `All`: then it is not run.
pub fn keep_args(keep: Keep) -> Option<Vec<&'static str>> {
    let older: &[&str] = match keep {
        Keep::All => return None,
        Keep::Month => &["--keep-within-daily", "1m"],
        Keep::HalfYear => &["--keep-within-daily", "30d", "--keep-within-monthly", "6m"],
        Keep::Year => &["--keep-within-daily", "30d", "--keep-within-monthly", "1y"],
    };
    // Never fewer than the newest one, and all of the last day.
    let mut args = vec!["--keep-last", "1", "--keep-within", "1d"];
    args.extend(older);
    Some(args)
}

/// How long without a backup before it is said.
pub fn overdue_after(plan: Plan) -> u64 {
    match plan {
        Plan::Weekly => 21 * DAY,
        _ => 14 * DAY,
    }
}

/// A problem the person can do something about.
fn actionable(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Full | Kind::Disk | Kind::NoPassword | Kind::Password | Kind::Gone | Kind::NotAllowed
    )
}

/// The notice to show now, if any: its key, title and words. At most one a
/// week for the same thing.
pub fn notice(state: &State, plan: Plan, since: u64, now: u64) -> Option<(String, String, String)> {
    let worked = if state.last_ok > 0 {
        state.last_ok
    } else {
        since
    };
    let found = if state.damaged {
        Some((
            "damaged".to_owned(),
            "Your backup is damaged".to_owned(),
            "Some of it can no longer be read. Make a new backup on another disk.".to_owned(),
        ))
    } else if let Some(p) = state.problem.as_ref().filter(|p| actionable(p.kind)) {
        Some((
            format!("{:?}", p.kind),
            "The backup did not work".to_owned(),
            p.words.clone(),
        ))
    } else if worked > 0 && now.saturating_sub(worked) > overdue_after(plan) {
        let days = (now - worked) / DAY;
        Some((
            "overdue".to_owned(),
            "Your files are not backed up".to_owned(),
            if state.last_ok > 0 {
                format!("The last backup was {days} days ago.")
            } else {
                "No backup has been made yet.".to_owned()
            },
        ))
    } else {
        None
    };
    found.filter(|(key, ..)| {
        *key != state.noticed || now.saturating_sub(state.noticed_at) >= 7 * DAY
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Problem;

    #[test]
    fn due_by_the_plan_and_only_with_the_disk() {
        let now = 1000 * DAY;
        assert!(due(Plan::Daily, 0, now, true, false));
        assert!(!due(Plan::Daily, 0, now, false, true));
        assert!(!due(Plan::Daily, now - 22 * HOUR, now, true, false));
        assert!(due(Plan::Daily, now - 23 * HOUR, now, true, false));
        assert!(!due(Plan::Weekly, now - 6 * DAY, now, true, true));
        assert!(due(Plan::Weekly, now - 7 * DAY, now, true, false));
        assert!(due(Plan::Connect, now - 2 * HOUR, now, true, true));
        assert!(!due(Plan::Connect, now - 2 * HOUR, now, true, false));
        assert!(!due(Plan::Connect, now - 60, now, true, true));
        assert!(!due(Plan::Manual, 0, now, true, true));
        // The clock went back a year.
        assert!(due(Plan::Daily, now + 365 * DAY, now, true, false));
    }

    #[test]
    fn keeping_all_removes_nothing() {
        assert_eq!(keep_args(Keep::All), None);
        assert_eq!(Keep::default(), Keep::All);
        for keep in [Keep::Month, Keep::HalfYear, Keep::Year] {
            let args = keep_args(keep).unwrap();
            assert_eq!(args[..4], ["--keep-last", "1", "--keep-within", "1d"]);
        }
    }

    #[test]
    fn a_check_now_and_then() {
        let mut s = State::default();
        assert!(!check_due(&s, 100 * DAY));
        s.since_check = 1;
        assert!(check_due(&s, 100 * DAY));
        s.last_check = 90 * DAY;
        assert!(!check_due(&s, 100 * DAY));
        s.since_check = 10;
        assert!(check_due(&s, 100 * DAY));
    }

    #[test]
    fn notices_are_few() {
        let now = 1000 * DAY;
        let mut s = State {
            last_ok: now - 13 * DAY,
            ..State::default()
        };
        assert_eq!(notice(&s, Plan::Daily, 0, now), None);
        s.last_ok = now - 15 * DAY;
        assert_eq!(notice(&s, Plan::Daily, 0, now).unwrap().0, "overdue");
        // Weekly plans are given three weeks.
        assert_eq!(notice(&s, Plan::Weekly, 0, now), None);
        s.noticed = "overdue".into();
        s.noticed_at = now - 6 * DAY;
        assert_eq!(notice(&s, Plan::Daily, 0, now), None);
        s.noticed_at = now - 7 * DAY;
        assert!(notice(&s, Plan::Daily, 0, now).is_some());
        // A full disk is said at once; a disk that is away is not.
        let mut s = State {
            last_ok: now - DAY,
            problem: Some(Problem::new(Kind::Away)),
            ..State::default()
        };
        assert_eq!(notice(&s, Plan::Daily, 0, now), None);
        s.problem = Some(Problem::new(Kind::Full));
        assert_eq!(notice(&s, Plan::Daily, 0, now).unwrap().0, "Full");
    }
}
