//! The session bus side: `org.nexusos.Cast1`, and a media player entry while
//! casting, so that the media keys work.

use crate::{
    direct,
    session::{self, Handle, Order, What},
    testing,
};
use nexus_castd::{
    Result,
    discover::{Device, Discovery, Found, Kind},
    text,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, mpsc},
    time::Duration,
};
use zbus::{
    MatchRule, blocking,
    fdo::Error,
    message::{Header, Type},
    zvariant::Value,
};

pub const NAME: &str = "org.nexusos.Cast1";
pub const PATH: &str = "/org/nexusos/Cast1";
const PLAYER_NAME: &str = "org.mpris.MediaPlayer2.nexuscast";
const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
/// Who may start a cast. Starting one is the person's yes, so only the parts of
/// the desktop where the person clicks.
const CALLERS: [&str; 2] = ["/usr/bin/nexus-shell", "/usr/bin/nexus-files"];
/// Settings may look for devices too, and nothing more.
const SETTINGS: &str = "/usr/bin/nexus-settings";
const IDLE: Duration = Duration::from_secs(60);
/// Off until shown to work on a real Wi-Fi card: no screens are looked for over
/// Wi-Fi Direct, so none is listed. The talk with the screen is tested.
const MIRACAST: bool = false;
/// Whether the desktop's own screen is offered. Seen to arrive through the
/// portal and PipeWire at a pretend Chromecast (25 December).
const SCREEN: bool = true;

#[derive(Default, Clone)]
struct Status {
    /// "idle", "connecting", "casting" or "failed".
    state: &'static str,
    id: String,
    name: String,
    note: String,
}

#[derive(Default)]
struct State {
    watchers: HashSet<String>,
    discovery: Option<Discovery>,
    direct: Option<String>,
    cast: Option<(u64, Handle)>,
    number: u64,
    status: Status,
    paused: bool,
}

struct Shared {
    state: Mutex<State>,
    found: Arc<Found>,
    /// Something changed: tell the bus, and look whether we are still needed.
    changed: mpsc::Sender<()>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn changed(&self) {
        let _ = self.changed.send(());
    }

    fn devices(&self) -> Vec<Device> {
        let direct = self.lock().direct.clone();
        let mut all = self.found.all();
        if let Some(path) = direct {
            all.extend(direct::screens(&path));
        }
        // The tests' pretend Miracast screen, on the network instead of Wi-Fi.
        if testing()
            && let Some(at) = std::env::var("NEXUS_CAST_SINK")
                .ok()
                .and_then(|a| a.parse::<std::net::IpAddr>().ok())
        {
            all.push(Device {
                id: "miracast:test".into(),
                name: "Pretend screen".into(),
                kind: Kind::Miracast,
                address: (at, 0).into(),
                renderer: None,
                direct: None,
            });
        }
        all
    }

    fn start(self: &Arc<Self>, id: &str, what: What) -> Result<()> {
        let device = self
            .devices()
            .into_iter()
            .find(|d| d.id == id)
            .ok_or("That device is gone.")?;
        let (handle, orders) = session::channel()?;
        let number = {
            let mut state = self.lock();
            // One cast at a time: the old one ends.
            if let Some((_, old)) = state.cast.take() {
                old.tell(Order::Stop);
            }
            state.number += 1;
            state.cast = Some((state.number, handle));
            state.paused = false;
            state.status = Status {
                state: "connecting",
                id: device.id.clone(),
                name: device.name.clone(),
                note: String::new(),
            };
            state.number
        };
        self.changed();
        let shared = self.clone();
        std::thread::Builder::new()
            .name("cast-session".into())
            .spawn(move || {
                let casting = |note: &str| {
                    let mut state = shared.lock();
                    if state.cast.as_ref().is_some_and(|c| c.0 == number) {
                        state.status.state = "casting";
                        state.status.note = note.into();
                        drop(state);
                        shared.changed();
                    }
                };
                let result = session::run(&device, what, orders, &casting);
                let mut state = shared.lock();
                if state.cast.as_ref().is_some_and(|c| c.0 == number) {
                    state.cast = None;
                    state.status.state = "idle";
                    state.status.note.clear();
                    // An empty error: stopped while connecting.
                    if let Err(e) = result
                        && !e.is_empty()
                    {
                        eprintln!("nexus-castd: {e}");
                        state.status.state = "failed";
                        state.status.note = e;
                    }
                    drop(state);
                    shared.changed();
                }
            })
            .map_err(text)?;
        Ok(())
    }

    fn tell(&self, order: Order) {
        let mut state = self.lock();
        if order == Order::PlayPause {
            state.paused = !state.paused;
        }
        if let Some((_, cast)) = &state.cast {
            cast.tell(order);
        }
        if order == Order::Stop {
            state.cast = None;
            state.status = Status::default();
        }
        drop(state);
        self.changed();
    }
}

/// The program behind `header` must be one of [`CALLERS`].
///
/// Asked without blocking: the answer arrives on the connection whose method we
/// are in, so waiting for it in place would hang every call for good.
async fn ours(
    conn: &zbus::Connection,
    header: &Header<'_>,
    looking: bool,
) -> std::result::Result<String, Error> {
    let refused = || Error::AccessDenied("only the desktop may cast".into());
    let sender = header.sender().ok_or_else(refused)?.to_string();
    let pid: u32 = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixProcessID",
            &(&sender,),
        )
        .await
        .and_then(|r| r.body().deserialize())
        .map_err(|_| refused())?;
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).map_err(|_| refused())?;
    // The tests are not the desktop; they still come this way.
    (testing()
        || CALLERS.iter().any(|c| exe.as_os_str() == *c)
        || looking && exe.as_os_str() == SETTINGS)
        .then_some(sender)
        .ok_or_else(refused)
}

struct Cast(Arc<Shared>);

#[zbus::interface(name = "org.nexusos.Cast1")]
impl Cast {
    /// Look for devices until `Close`, or until the caller leaves.
    async fn open(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> std::result::Result<(), Error> {
        let sender = ours(conn, &header, true).await?;
        let mut state = self.0.lock();
        state.watchers.insert(sender);
        if state.discovery.is_none() {
            let changed = self.0.changed.clone();
            state.discovery = Some(Discovery::start(
                self.0.found.clone(),
                Arc::new(move || {
                    let _ = changed.send(());
                }),
            ));
            state.direct = MIRACAST.then(direct::find).flatten().map(|p| p.to_string());
        }
        drop(state);
        self.0.changed();
        Ok(())
    }

    fn close(&self, #[zbus(header)] header: Header<'_>) {
        if let Some(sender) = header.sender() {
            forget(&self.0, sender.as_str());
        }
    }

    /// (id, name, kind), and a note about what cannot be reached.
    fn list(&self) -> (Vec<(String, String, String)>, String) {
        let note = {
            let state = self.0.lock();
            let mut note = if state.discovery.is_some() {
                self.0.found.troubles()
            } else {
                Vec::new()
            };
            if MIRACAST && state.discovery.is_some() && state.direct.is_none() {
                note.push(direct::NONE.into());
            }
            note.join(" ")
        };
        let mut all: Vec<_> = self
            .0
            .devices()
            .into_iter()
            .map(|d| {
                // Without the screen a Chromecast takes files, as a DLNA TV does.
                let kind = match d.kind {
                    Kind::Chromecast if !SCREEN && !testing() => Kind::Dlna,
                    kind => kind,
                };
                (d.id, d.name, kind.name().to_string())
            })
            .collect();
        all.sort_by_key(|d| d.1.to_lowercase());
        (all, note)
    }

    /// (state, id, name, note)
    fn status(&self) -> (String, String, String, String) {
        let s = self.0.lock().status.clone();
        let state = if s.state.is_empty() { "idle" } else { s.state };
        (state.into(), s.id, s.name, s.note)
    }

    /// Show a screen or window on `id`; the portal asks which.
    async fn screen(
        &self,
        id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> std::result::Result<(), Error> {
        ours(conn, &header, false).await?;
        if !SCREEN && !testing() {
            return Err(Error::Failed("Showing the screen is not ready.".into()));
        }
        self.0.start(id, What::Screen).map_err(Error::Failed)
    }

    async fn sound(
        &self,
        id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> std::result::Result<(), Error> {
        ours(conn, &header, false).await?;
        self.0.start(id, What::Sound).map_err(Error::Failed)
    }

    async fn file(
        &self,
        id: &str,
        path: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> std::result::Result<(), Error> {
        ours(conn, &header, false).await?;
        let path = PathBuf::from(path);
        if !path.is_absolute() || !path.is_file() {
            return Err(Error::InvalidArgs("a file".into()));
        }
        self.0.start(id, What::File(path)).map_err(Error::Failed)
    }

    /// Files asks where to play `path`: the desktop opens its list.
    async fn offer(
        &self,
        path: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> std::result::Result<(), Error> {
        ours(conn, &header, false).await?;
        if !std::path::Path::new(path).is_absolute() || !std::path::Path::new(path).is_file() {
            return Err(Error::InvalidArgs("a file".into()));
        }
        Self::offered(&emitter, path)
            .await
            .map_err(|e| Error::Failed(e.to_string()))
    }

    #[zbus(signal)]
    async fn offered(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        path: &str,
    ) -> zbus::Result<()>;

    async fn play_pause(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> std::result::Result<(), Error> {
        ours(conn, &header, false).await?;
        self.0.tell(Order::PlayPause);
        Ok(())
    }

    /// Anybody may end a cast.
    fn stop(&self) {
        self.0.tell(Order::Stop);
    }

    #[zbus(signal)]
    async fn changed(emitter: &zbus::object_server::SignalEmitter<'_>) -> zbus::Result<()>;
}

struct Root;

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn identity(&self) -> &str {
        "Cast"
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
}

struct Player(Arc<Shared>);

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play_pause(&self) {
        self.0.tell(Order::PlayPause);
    }
    fn play(&self) {
        if self.0.lock().paused {
            self.0.tell(Order::PlayPause);
        }
    }
    fn pause(&self) {
        if !self.0.lock().paused {
            self.0.tell(Order::PlayPause);
        }
    }
    fn stop(&self) {
        self.0.tell(Order::Stop);
    }
    fn next(&self) {}
    fn previous(&self) {}

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        if self.0.lock().paused {
            "Paused"
        } else {
            "Playing"
        }
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<&str, Value<'_>> {
        let name = self.0.lock().status.name.clone();
        HashMap::from([("xesam:title", Value::from(format!("Casting to {name}")))])
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        false
    }
}

fn forget(shared: &Shared, name: &str) {
    let mut state = shared.lock();
    if !state.watchers.remove(name) || !state.watchers.is_empty() {
        return;
    }
    let discovery = state.discovery.take();
    let direct = state.direct.take();
    drop(state);
    drop(discovery);
    if let Some(path) = direct {
        direct::stop_find(&path);
    }
    for device in shared.found.all() {
        shared.found.remove(&device.id);
    }
    shared.changed();
}

/// Tell the list when a Wi-Fi Direct screen comes or goes.
fn watch_screens(changed: mpsc::Sender<()>) -> zbus::Result<()> {
    let system = blocking::Connection::system()?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.NetworkManager.Device.WifiP2P")?
        .build();
    let signals = blocking::MessageIterator::for_match_rule(rule, &system, None)?;
    std::thread::spawn(move || {
        for _ in signals {
            let _ = changed.send(());
        }
    });
    Ok(())
}

pub fn serve() -> Result<()> {
    let (changed, changes) = mpsc::channel();
    let shared = Arc::new(Shared {
        state: Mutex::new(State::default()),
        found: Arc::default(),
        changed: changed.clone(),
    });
    let conn = blocking::connection::Builder::session()
        .map_err(text)?
        .serve_at(PATH, Cast(shared.clone()))
        .map_err(text)?
        .name(NAME)
        .map_err(text)?
        .build()
        .map_err(text)?;
    if let Err(e) = watch_screens(changed) {
        eprintln!("nexus-castd: {e}");
    }
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")
        .map_err(text)?
        .member("NameOwnerChanged")
        .map_err(text)?
        .build();
    let names = blocking::MessageIterator::for_match_rule(rule, &conn, None).map_err(text)?;
    let watched = shared.clone();
    std::thread::spawn(move || {
        for message in names.flatten() {
            if let Ok((name, _, new)) = message.body().deserialize::<(String, String, String)>()
                && new.is_empty()
            {
                forget(&watched, &name);
            }
        }
    });

    let mut player = false;
    loop {
        let (busy, casting) = {
            let state = shared.lock();
            (
                !state.watchers.is_empty() || state.cast.is_some(),
                state.status.state == "casting",
            )
        };
        // The media player entry is there exactly while casting.
        if casting != player {
            player = casting;
            let server = conn.object_server();
            if casting {
                let _ = server.at(PLAYER_PATH, Root);
                let _ = server.at(PLAYER_PATH, Player(shared.clone()));
                let _ = conn.request_name(PLAYER_NAME);
            } else {
                let _ = conn.release_name(PLAYER_NAME);
                let _ = server.remove::<Player, _>(PLAYER_PATH);
                let _ = server.remove::<Root, _>(PLAYER_PATH);
            }
        } else if casting
            && let Ok(entry) = conn.object_server().interface::<_, Player>(PLAYER_PATH)
        {
            let _ = zbus::block_on(entry.get().playback_status_changed(entry.signal_emitter()));
        }
        let _ = conn.emit_signal(None::<()>, PATH, NAME, "Changed", &());
        let next = if busy {
            changes.recv().map_err(text)
        } else {
            match changes.recv_timeout(IDLE) {
                Ok(()) => Ok(()),
                Err(_) => return Ok(()),
            }
        };
        next?;
        // Several changes at once make one signal.
        while changes.try_recv().is_ok() {}
    }
}
