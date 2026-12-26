//! Programs that open the camera's device file themselves. Watched with
//! inotify on the devices; when one is opened or closed, the user's own
//! processes are looked through for who holds it.

use super::{Action, Hub, Kind, Use, now, program};
use crate::{asker, capture::Result};
use rustix::fs::inotify::{self, WatchFlags};
use std::{
    mem::MaybeUninit,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

/// PipeWire's own programs hold cameras for others; those are seen as streams.
const BROKERS: [&str; 3] = ["pipewire", "wireplumber", "pipewire-media-session"];

fn devices(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .and_then(|n| n.strip_prefix("video"))
                .is_some_and(|n| n.parse::<u32>().is_ok())
        })
        .map(|e| e.path())
        .collect()
}

/// Processes with one of `devices` open.
fn holders(devices: &[PathBuf]) -> Vec<u32> {
    let Ok(all) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    all.flatten()
        .filter_map(|p| p.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read_dir(format!("/proc/{pid}/fd")).is_ok_and(|fds| {
                fds.flatten()
                    .any(|fd| std::fs::read_link(fd.path()).is_ok_and(|to| devices.contains(&to)))
            })
        })
        .collect()
}

/// Face unlock takes its pictures as a user of its own, whose files are not
/// ours to look through: it says here for whom it does.
fn face_unlock(marker: &Path) -> Option<Use> {
    let uid: u32 = std::fs::read_to_string(marker).ok()?.trim().parse().ok()?;
    (uid == rustix::process::getuid().as_raw()).then(|| Use {
        kind: Kind::Camera,
        key: "face-unlock".into(),
        app_id: String::new(),
        name: "Face unlock".into(),
        pid: 0,
        since: now(),
        target: String::new(),
        muted: false,
        actions: Vec::new(),
    })
}

fn publish(hub: &Hub, devices: &[PathBuf], marker: &Path) {
    let mut uses = holders(devices)
        .into_iter()
        .filter(|&pid| program(pid).is_none_or(|p| !BROKERS.contains(&p.as_str())))
        .map(|pid| {
            let asker = asker::named(pid, "");
            Use {
                kind: Kind::Camera,
                key: format!("device-{pid}"),
                app_id: asker.app_id,
                name: asker.name,
                pid,
                since: now(),
                target: String::new(),
                muted: false,
                actions: vec![Action::Close { pid }],
            }
        })
        .collect::<Vec<_>>();
    uses.extend(face_unlock(marker));
    hub.set_direct(uses);
}

pub fn run(hub: Arc<Hub>) -> Result<()> {
    let test = std::env::var_os("NEXUS_VIDEO_DIR").map(PathBuf::from);
    let marker = test
        .as_ref()
        .map_or_else(|| "/run/nexus-faced/camera".into(), |d| d.join("camera"));
    let dir = test.unwrap_or_else(|| "/dev".into());
    let fd = nexus_config::notifier()?;
    // Only arrivals and departures on the folder: everything opens /dev/null.
    inotify::add_watch(&fd, &dir, WatchFlags::CREATE | WatchFlags::DELETE)?;
    let watch = || {
        let found = devices(&dir);
        for device in &found {
            // Adding the same watch again changes nothing.
            let _ = inotify::add_watch(
                &fd,
                device,
                WatchFlags::OPEN | WatchFlags::CLOSE_WRITE | WatchFlags::CLOSE_NOWRITE,
            );
        }
        found
    };
    let mut found = watch();
    publish(&hub, &found, &marker);
    let mut buffer = [MaybeUninit::uninit(); 4096];
    let mut reader = inotify::Reader::new(&fd, &mut buffer);
    loop {
        let event = reader.next()?;
        let arrival = event
            .events()
            .intersects(inotify::ReadFlags::CREATE | inotify::ReadFlags::DELETE);
        let ours = !arrival
            || event
                .file_name()
                .is_some_and(|n| n.to_bytes().starts_with(b"video"));
        if !ours {
            continue;
        }
        // Programs open and close several times while they look around.
        std::thread::sleep(Duration::from_millis(150));
        while !reader.is_buffer_empty() {
            reader.next()?;
        }
        found = watch();
        publish(&hub, &found, &marker);
    }
}
