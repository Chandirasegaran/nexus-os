//! One wake of the computer from sleep for each user (docs/system-helper.md).
//!
//! It is a transient system timer with `WakeSystem=yes`, so systemd and the
//! kernel keep it, not this service. The kernel sets the hardware clock's alarm
//! by the time still to go, so a clock in local time, a new time zone or
//! daylight saving do not move it, and another program's `rtcwake` stays. A
//! switched-off computer is not woken: nothing is written to the hardware clock
//! before it sleeps.

use std::time::{SystemTime, UNIX_EPOCH};

use zbus::{
    Connection,
    zvariant::{OwnedObjectPath, Value},
};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
/// The furthest wake that is taken.
pub const FURTHEST: u64 = 8 * 24 * 60 * 60;

/// Whether `at` (seconds since 1970) may be asked for at `now`; 0 is "none".
pub fn accept(at: u64, now: u64) -> Result<(), &'static str> {
    if at == 0 {
        Ok(())
    } else if at <= now {
        Err("that time has passed")
    } else if at - now > FURTHEST {
        Err("that is more than 8 days away")
    } else {
        Ok(())
    }
}

/// The start of the names of `uid`'s units.
fn prefix(uid: u32) -> String {
    format!("nexus-wake-{uid}-")
}

/// The one of `units` that wakes `uid` at `at` already, and those to stop.
fn sort(units: &[(String, String)], uid: u32, at: u64) -> (Option<&str>, Vec<&str>) {
    let wanted = format!("{}{at}-", prefix(uid));
    let mut kept = None;
    let mut rest = Vec::new();
    for (name, state) in units {
        if !name.starts_with(&prefix(uid)) {
            continue;
        }
        if kept.is_none() && at != 0 && state == "active" && name.starts_with(&wanted) {
            kept = Some(name.as_str());
        } else {
            rest.push(name.as_str());
        }
    }
    (kept, rest)
}

type Listed = (
    String,
    String,
    String,
    String,
    String,
    String,
    OwnedObjectPath,
    u32,
    String,
    OwnedObjectPath,
);

async fn ours(conn: &Connection, uid: u32) -> zbus::Result<Vec<(String, String)>> {
    let pattern = format!("{}*.timer", prefix(uid));
    let units: Vec<Listed> = conn
        .call_method(
            Some(SYSTEMD),
            SYSTEMD_PATH,
            Some(MANAGER),
            "ListUnitsByPatterns",
            &(Vec::<&str>::new(), vec![pattern.as_str()]),
        )
        .await?
        .body()
        .deserialize()?;
    Ok(units.into_iter().map(|u| (u.0, u.3)).collect())
}

async fn start(conn: &Connection, uid: u32, at: u64) -> zbus::Result<()> {
    // A name of its own each time: a unit that is still being stopped keeps
    // its name for a moment.
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_nanos());
    let name = format!("{}{at}-{unique}", prefix(uid));
    let session = format!("user@{uid}.service");
    let timer: Vec<(&str, Value)> = vec![
        ("Description", Value::from("Wake the computer for an alarm")),
        ("OnCalendar", Value::from(format!("@{at}"))),
        ("WakeSystem", Value::from(true)),
        ("AccuracyUSec", Value::from(1_000_000u64)),
        ("RemainAfterElapse", Value::from(false)),
        // Signing out drops it.
        ("PartOf", Value::from(vec![session.as_str()])),
        ("After", Value::from(vec![session.as_str()])),
    ];
    let service: Vec<(&str, Value)> = vec![
        ("Type", Value::from("oneshot")),
        ("CollectMode", Value::from("inactive-or-failed")),
        (
            "ExecStart",
            Value::from(vec![("/bin/true", vec!["/bin/true"], false)]),
        ),
    ];
    let aux = vec![(format!("{name}.service"), service)];
    conn.call_method(
        Some(SYSTEMD),
        SYSTEMD_PATH,
        Some(MANAGER),
        "StartTransientUnit",
        &(format!("{name}.timer"), "fail", timer, aux),
    )
    .await?;
    Ok(())
}

/// Wake for `uid` at `at`, instead of what was asked before; 0 for no wake.
/// The new one is there before the old one goes.
pub async fn set(conn: &Connection, uid: u32, at: u64) -> zbus::Result<()> {
    let units = ours(conn, uid).await?;
    let (kept, old) = sort(&units, uid, at);
    if kept.is_none() && at != 0 {
        start(conn, uid, at).await?;
    }
    for name in old {
        let stopped = conn
            .call_method(
                Some(SYSTEMD),
                SYSTEMD_PATH,
                Some(MANAGER),
                "StopUnit",
                &(name, "replace"),
            )
            .await;
        // One that has just run is gone by itself.
        if let Err(e) = stopped
            && !e.to_string().contains("NoSuchUnit")
        {
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_near_future_is_taken() {
        let now = 1_800_000_000;
        assert_eq!(accept(0, now), Ok(()));
        assert_eq!(accept(now + 1, now), Ok(()));
        assert_eq!(accept(now + FURTHEST, now), Ok(()));
        for bad in [1, now - 1, now, now + FURTHEST + 1, u64::MAX] {
            assert!(accept(bad, now).is_err(), "{bad}");
        }
    }

    #[test]
    fn one_wake_for_each_user() {
        let units: Vec<(String, String)> = [
            ("nexus-wake-1000-500-1.timer", "active"),
            ("nexus-wake-1000-600-2.timer", "active"),
            ("nexus-wake-10001-600-3.timer", "active"),
            ("nexus-wake-1000-600-4.timer", "inactive"),
        ]
        .map(|(n, s)| (n.into(), s.into()))
        .into();
        let (kept, old) = sort(&units, 1000, 600);
        assert_eq!(kept, Some("nexus-wake-1000-600-2.timer"));
        assert_eq!(
            old,
            ["nexus-wake-1000-500-1.timer", "nexus-wake-1000-600-4.timer"]
        );
        // Alarm off: all of this user's go, nobody else's.
        let (kept, old) = sort(&units, 1000, 0);
        assert_eq!((kept, old.len()), (None, 3));
        assert_eq!(sort(&units, 1001, 0), (None, Vec::new()));
    }
}
