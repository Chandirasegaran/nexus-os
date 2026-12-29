//! Live data and actions behind quick settings, status icons, screens and
//! laptop features.
//!
//! Every service runs on a thread of its own and sleeps until something
//! happens. `start()` returns a [`Handle`]: [`Handle::state`] is the latest
//! snapshot, [`Handle::updates`] a stream of snapshots and one-off events, and
//! [`Handle::send`] takes a command. A service whose program is missing or
//! restarting reports `available: false`; nothing blocks and nothing panics.

pub mod audio;
pub mod battery_adv;
pub mod boot;
pub mod bluetooth;
pub mod boost;
pub mod boost_speed;
pub mod charge;
pub mod daemon;
pub mod dbus;
pub mod helper;
pub mod hotspot;
pub mod keyboard;
pub mod lights;
pub mod media;
pub mod netlink;
pub mod network;
pub mod ports;
pub mod power;
pub mod privacy;
pub mod pulse;
pub mod remote;
pub mod screens;
pub mod sounds;
pub mod uevent;

use std::{
    fmt,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};

/// One message of a service's stream.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Update<S, E> {
    /// The whole state, sent when it changes.
    State(Arc<S>),
    /// Something that happened once: a failure, a warning, a question.
    Event(E),
}

struct Shared<S, E> {
    state: Arc<S>,
    listeners: Vec<async_channel::Sender<Update<S, E>>>,
}

/// The publishing side of a service.
pub struct Hub<S, E>(Mutex<Shared<S, E>>);

impl<S: PartialEq + Default, E: Clone> Default for Hub<S, E> {
    fn default() -> Self {
        Self(Mutex::new(Shared {
            state: Arc::new(S::default()),
            listeners: Vec::new(),
        }))
    }
}

impl<S: PartialEq, E: Clone> Hub<S, E> {
    fn lock(&self) -> std::sync::MutexGuard<'_, Shared<S, E>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn state(&self) -> Arc<S> {
        self.lock().state.clone()
    }

    /// Tell listeners, but only if something changed. Returns whether it did.
    pub fn publish(&self, state: S) -> bool {
        let mut shared = self.lock();
        if *shared.state == state {
            return false;
        }
        let state = Arc::new(state);
        shared.state = state.clone();
        shared
            .listeners
            .retain(|l| l.try_send(Update::State(state.clone())).is_ok());
        true
    }

    pub fn event(&self, event: E) {
        self.lock()
            .listeners
            .retain(|l| l.try_send(Update::Event(event.clone())).is_ok());
    }

    /// A new listener; its first message is the current state.
    pub fn listen(&self) -> async_channel::Receiver<Update<S, E>> {
        let (tx, rx) = async_channel::unbounded();
        let mut shared = self.lock();
        let _ = tx.try_send(Update::State(shared.state.clone()));
        shared.listeners.push(tx);
        rx
    }
}

/// The shell's side of a service. Cheap to clone.
pub struct Handle<S, C, E> {
    pub(crate) hub: Arc<Hub<S, E>>,
    pub(crate) commands: async_channel::Sender<C>,
}

impl<S, C, E> Clone for Handle<S, C, E> {
    fn clone(&self) -> Self {
        Self {
            hub: self.hub.clone(),
            commands: self.commands.clone(),
        }
    }
}

impl<S: PartialEq, C, E: Clone> Handle<S, C, E> {
    /// The latest snapshot.
    pub fn state(&self) -> Arc<S> {
        self.hub.state()
    }

    /// Snapshots and events from now on, starting with the current state.
    /// The receiver is a `futures::Stream`, ready for an iced subscription.
    pub fn updates(&self) -> async_channel::Receiver<Update<S, E>> {
        self.hub.listen()
    }

    /// Never blocks. Results arrive as state changes and events.
    pub fn send(&self, command: C) {
        let _ = self.commands.try_send(command);
    }
}

/// Start a service thread running `run` on a local executor.
pub(crate) fn spawn<S, C, E, F>(name: &str, run: F) -> Handle<S, C, E>
where
    S: PartialEq + Default + Send + Sync + 'static,
    C: Send + 'static,
    E: Clone + Send + 'static,
    F: AsyncFnOnce(Arc<Hub<S, E>>, async_channel::Receiver<C>, &async_executor::LocalExecutor<'_>)
        + Send
        + 'static,
{
    let hub = Arc::new(Hub::default());
    let (tx, rx) = async_channel::unbounded();
    let theirs = hub.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("nexus-{name}"))
        .stack_size(512 * 1024)
        .spawn(move || {
            let executor = async_executor::LocalExecutor::new();
            async_io::block_on(executor.run(run(theirs, rx, &executor)));
        });
    if let Err(e) = spawned {
        eprintln!("nexus-system: cannot start the {name} thread: {e}");
    }
    Handle { hub, commands: tx }
}

/// A password or PIN: never printed.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// `$XDG_STATE_HOME/nexus`, where layouts and choices are remembered.
pub fn state_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))
        .map(|p| p.join("nexus"))
}

/// Write a small file so that a crash leaves the old or the new one, never half.
pub(crate) fn save(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}

/// Airplane mode: every radio off, and Bluetooth back on afterwards only if it
/// was on before.
pub fn set_airplane(
    network: &Handle<network::State, network::Command, network::Event>,
    bluetooth: &Handle<bluetooth::State, bluetooth::Command, bluetooth::Event>,
    on: bool,
) {
    let marker = state_dir().map(|d| d.join("airplane-had-bluetooth"));
    network.send(network::Command::Radios { on: !on });
    if on {
        if bluetooth.state().powered {
            if let Some(marker) = &marker
                && let Err(e) = save(marker, "")
            {
                eprintln!("nexus-system: cannot remember Bluetooth: {e}");
            }
            bluetooth.send(bluetooth::Command::Power { on: false });
        }
    } else if marker.is_some_and(|m| std::fs::remove_file(m).is_ok()) {
        bluetooth.send(bluetooth::Command::Power { on: true });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hub_only_tells_changes_and_starts_with_the_state() {
        let hub: Hub<u32, &str> = Hub::default();
        let rx = hub.listen();
        assert_eq!(rx.try_recv().unwrap(), Update::State(Arc::new(0)));
        assert!(!hub.publish(0));
        assert!(hub.publish(1));
        hub.event("hi");
        assert_eq!(rx.try_recv().unwrap(), Update::State(Arc::new(1)));
        assert_eq!(rx.try_recv().unwrap(), Update::Event("hi"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn secrets_are_not_printed() {
        assert_eq!(format!("{:?}", Secret("hunter22".into())), "Secret(***)");
    }
}
