//! Which programs use the camera, the microphone, the screen or the location.
//! Every source is told by events; nothing is asked on a timer.

mod camera;
mod casting;
mod location;
mod recording;
mod sharing;
mod streams;

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

/// Each source's uses, and who wants to hear of changes.
type State = (BTreeMap<(Kind, u8), Vec<Use>>, Listener);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Camera,
    Microphone,
    Screen,
    Location,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Camera => "Camera",
            Self::Microphone => "Microphone",
            Self::Screen => "Screen",
            Self::Location => "Location",
        }
    }
}

/// What can be done about one use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Action {
    /// End a screen share.
    StopSharing { share: u64 },
    /// Finish the screen recording.
    StopRecording,
    /// End a cast to a television or speaker.
    StopCasting,
    /// Silence this program's microphone, or let it hear again.
    Mute { node: u32, muted: bool },
    /// End the program.
    Close { pid: u32 },
    /// Refuse this program the location from now on.
    Refuse { app_id: String },
    /// End the connection of another computer.
    Disconnect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Use {
    pub kind: Kind,
    /// The same while the same use goes on.
    pub key: String,
    pub app_id: String,
    pub name: String,
    pub pid: u32,
    /// Seconds since 1970.
    pub since: u64,
    /// The screen or window shared.
    /// Or the camera or microphone, when it has a name.
    pub target: String,
    /// A microphone that is held open and hears nothing.
    #[serde(default)]
    pub muted: bool,
    pub actions: Vec<Action>,
}

/// A use that has ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Past {
    pub kind: Kind,
    pub name: String,
    pub app_id: String,
    pub ended: u64,
}

const KEPT: u64 = 24 * 60 * 60;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn history_file() -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join("in-use.json"))
}

/// What was used in the last day, newest first. Kept on this computer only.
pub fn history() -> Vec<Past> {
    let mut all: Vec<Past> = history_file()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let now = now();
    all.retain(|p| now.saturating_sub(p.ended) < KEPT);
    all
}

/// Put `ended` in front of `past`, one line per program and kind.
fn remember(past: &mut Vec<Past>, ended: &[Use], now: u64) {
    for u in ended {
        past.retain(|p| (p.kind, &p.name) != (u.kind, &u.name));
        past.insert(
            0,
            Past {
                kind: u.kind,
                name: u.name.clone(),
                app_id: u.app_id.clone(),
                ended: now,
            },
        );
    }
    past.truncate(20);
}

type Listener = Box<dyn Fn(Vec<Use>) + Send>;

/// Joins what the sources see.
pub struct Hub {
    state: Mutex<State>,
}

impl Hub {
    /// A source says what it sees of one kind now.
    fn set(&self, kind: Kind, uses: Vec<Use>) {
        self.put((kind, 0), uses);
    }

    /// Camera users that opened the device themselves, apart from PipeWire's.
    fn set_direct(&self, uses: Vec<Use>) {
        self.put((Kind::Camera, 1), uses);
    }

    fn put(&self, slot: (Kind, u8), mut uses: Vec<Use>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let before = state.0.get(&slot).cloned().unwrap_or_default();
        for u in &mut uses {
            if let Some(old) = before.iter().find(|o| o.key == u.key) {
                u.since = old.since;
            }
        }
        uses.sort_by(|a, b| (a.since, &a.key).cmp(&(b.since, &b.key)));
        if uses == before {
            return;
        }
        let ended: Vec<Use> = before
            .into_iter()
            .filter(|o| !uses.iter().any(|u| u.name == o.name))
            .collect();
        if !ended.is_empty()
            && let Some(file) = history_file()
        {
            let mut past = history();
            remember(&mut past, &ended, now());
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(bytes) = serde_json::to_vec(&past) {
                let _ = nexus_config::write_atomic(&file, &bytes);
            }
        }
        state.0.insert(slot, uses);
        let all = state.0.values().flatten().cloned().collect();
        (state.1)(all);
    }
}

/// Watch every source and call `changed` with the whole list whenever it
/// changes.
pub fn watch(changed: impl Fn(Vec<Use>) + Send + 'static) {
    let hub = Arc::new(Hub {
        state: Mutex::new((BTreeMap::new(), Box::new(changed))),
    });
    let spawn = |name: &str, run: fn(Arc<Hub>) -> crate::capture::Result<()>| {
        let (hub, what) = (hub.clone(), name.to_owned());
        let started = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                if let Err(err) = run(hub) {
                    eprintln!("in-use marks, {what}: {err}");
                }
            });
        if let Err(err) = started {
            eprintln!("in-use marks: {err}");
        }
    };
    spawn("inuse-streams", streams::run);
    spawn("inuse-camera", camera::run);
    spawn("inuse-sharing", sharing::run);
    spawn("inuse-recording", recording::run);
    spawn("inuse-location", location::run);
    spawn("inuse-casting", casting::run);
}

/// Do one of the things a use offers.
pub fn perform(action: &Action) {
    let result: crate::capture::Result<()> = match action {
        Action::StopSharing { share } => sharing::stop(*share),
        Action::StopRecording => crate::recorder::stop().map_err(Into::into),
        Action::StopCasting => casting::stop(),
        Action::Mute { node, muted } => std::process::Command::new("wpctl")
            .args([
                "set-mute",
                &node.to_string(),
                if *muted { "0" } else { "1" },
            ])
            .status()
            .map(drop)
            .map_err(Into::into),
        Action::Close { pid } => i32::try_from(*pid)
            .ok()
            .filter(|p| *p > 1)
            .and_then(rustix::process::Pid::from_raw)
            .ok_or_else(|| "no such program".into())
            .and_then(|pid| {
                rustix::process::kill_process(pid, rustix::process::Signal::TERM)
                    .map_err(Into::into)
            }),
        Action::Refuse { app_id } => location::refuse(app_id),
        Action::Disconnect => nexus_ipc::Client::connect()
            .and_then(|mut c| c.request(&nexus_ipc::Request::RemoteDisconnect))
            .map(drop)
            .map_err(Into::into),
    };
    if let Err(err) = result {
        eprintln!("in-use marks: {err}");
    }
}

/// The `exe` name of a process.
fn program(pid: u32) -> Option<String> {
    let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    let name = path.file_name()?.to_string_lossy();
    Some(name.trim_end_matches(" (deleted)").to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn use_of(name: &str, kind: Kind) -> Use {
        Use {
            kind,
            key: name.into(),
            app_id: String::new(),
            name: name.into(),
            pid: 1,
            since: 0,
            target: String::new(),
            muted: false,
            actions: Vec::new(),
        }
    }

    #[test]
    fn history_keeps_one_line_per_program_newest_first() {
        let mut past = Vec::new();
        remember(&mut past, &[use_of("a", Kind::Camera)], 1);
        remember(&mut past, &[use_of("b", Kind::Camera)], 2);
        remember(&mut past, &[use_of("a", Kind::Camera)], 3);
        let names: Vec<(&str, u64)> = past.iter().map(|p| (p.name.as_str(), p.ended)).collect();
        assert_eq!(names, [("a", 3), ("b", 2)]);
    }
}
