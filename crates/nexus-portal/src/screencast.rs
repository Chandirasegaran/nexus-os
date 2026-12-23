//! `org.freedesktop.impl.portal.ScreenCast`.

use crate::{
    cast,
    frontend::{self, CANCELLED, FAILED, OK, Options, Results, lock, value},
    shares::Table,
};
use nexus_portal::{Answer, Question, Share, Target, asker, capture};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use zbus::{
    ObjectServer,
    message::Header,
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedValue, Structure, Value},
};

const SCREEN: u32 = 1;
const WINDOW: u32 = 2;
const HIDDEN: u32 = 1;
const EMBEDDED: u32 = 2;

#[derive(Debug, Clone, Default)]
struct Wish {
    types: u32,
    cursor: u32,
    persist: u32,
    restore: Option<Target>,
}

type Wishes = Arc<Mutex<HashMap<String, Wish>>>;

pub struct ScreenCast {
    wishes: Wishes,
    shares: Arc<Table>,
}

impl ScreenCast {
    pub fn new(shares: Arc<Table>) -> Self {
        Self {
            wishes: Wishes::default(),
            shares,
        }
    }
}

/// `org.freedesktop.impl.portal.Session`.
struct Session {
    path: String,
    wishes: Wishes,
    shares: Arc<Table>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Session")]
impl Session {
    async fn close(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) {
        if !frontend::from_portal(bus, &header).await {
            return;
        }
        lock(&self.wishes).remove(&self.path);
        let (shares, path) = (self.shares.clone(), self.path.clone());
        blocking::unblock(move || shares.forget(&path)).await;
        if let Ok(path) = ObjectPath::try_from(self.path.as_str()) {
            // Removing ourselves waits for this method to finish.
            let _ = server.remove::<Session, _>(path).await;
        }
    }

    #[zbus(signal)]
    async fn closed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

/// We end a session: say so and take it off the bus.
pub fn closed(conn: &zbus::blocking::Connection, path: &str) {
    let server = conn.object_server();
    if let Ok(iface) = server.interface::<_, Session>(path) {
        lock(&iface.get().wishes).remove(path);
        let _ = zbus::block_on(Session::closed(iface.signal_emitter()));
    }
    let _ = server.remove::<Session, _>(path);
}

/// Restore data is `("NexusOS", 1, <target as JSON>)`.
fn restore_of(v: &Value<'_>) -> Option<Target> {
    let s: &Structure<'_> = v.downcast_ref().ok()?;
    let fields = s.fields();
    let vendor: &str = fields.first()?.downcast_ref().ok()?;
    let version: u32 = fields.get(1)?.downcast_ref().ok()?;
    let data: &Value<'_> = fields.get(2)?.downcast_ref().ok()?;
    let json: &str = data.downcast_ref().ok()?;
    (vendor == "NexusOS" && version == 1)
        .then(|| serde_json::from_str(json).ok())
        .flatten()
}

/// The thing a remembered choice stands for, if it is there now. A window has
/// a new identifier every time, so it is found by program and title.
fn restored(client: &capture::Client, wanted: &Target) -> Option<Target> {
    match wanted {
        Target::Screen { name } => client
            .screens()
            .iter()
            .any(|s| s.name == *name)
            .then(|| wanted.clone()),
        Target::Window { app_id, title, .. } => client
            .windows()
            .into_iter()
            .find(|w| w.app_id == *app_id && w.title == *title)
            .map(|w| Target::Window {
                id: w.id,
                app_id: w.app_id,
                title: w.title,
            }),
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl ScreenCast {
    #[allow(clippy::too_many_arguments)] // the portal's own signature
    async fn create_session(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        _app_id: &str,
        _options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        let path = session_handle.to_string();
        let session = Session {
            path: path.clone(),
            wishes: self.wishes.clone(),
            shares: self.shares.clone(),
        };
        if !server.at(&session_handle, session).await.unwrap_or(false) {
            return (FAILED, Results::new());
        }
        lock(&self.wishes).insert(path, Wish::default());
        let mut results = Results::new();
        if let Some(id) = value(format!("nexus{}", self.shares.id())) {
            results.insert("session_id", id);
        }
        (OK, results)
    }

    async fn select_sources(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        _app_id: &str,
        options: Options<'_>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        let wish = Wish {
            types: frontend::option_u32(&options, "types").unwrap_or(SCREEN) & (SCREEN | WINDOW),
            cursor: frontend::option_u32(&options, "cursor_mode").unwrap_or(HIDDEN),
            persist: frontend::option_u32(&options, "persist_mode").unwrap_or(0),
            restore: options.get("restore_data").and_then(restore_of),
        };
        match lock(&self.wishes).get_mut(session_handle.as_str()) {
            Some(slot) => {
                *slot = wish;
                (OK, Results::new())
            }
            None => (FAILED, Results::new()),
        }
    }

    #[allow(clippy::too_many_arguments)] // the portal's own signature
    async fn start(
        &self,
        handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        app_id: &str,
        _parent_window: &str,
        _options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        let failed = (FAILED, Results::new());
        let path = session_handle.to_string();
        let Some(wish) = lock(&self.wishes).get(&path).cloned() else {
            return failed;
        };
        // The request's path names who called, the session's does too.
        let who = asker::identify(bus, app_id, handle.as_str()).await;
        let (screens, windows) = (wish.types & SCREEN != 0, wish.types & WINDOW != 0);

        let wanted = wish.restore.clone().filter(|_| wish.persist != 0);
        let remembered = blocking::unblock(move || {
            let wanted = wanted?;
            let allowed = match wanted {
                Target::Screen { .. } => screens,
                Target::Window { .. } => windows,
            };
            restored(&capture::Client::connect().ok()?, &wanted).filter(|_| allowed)
        })
        .await;
        let (target, remember) = match remembered {
            Some(target) => (target, true),
            None => {
                let question = Question::Source {
                    app_id: who.app_id.clone(),
                    name: who.name.clone(),
                    screens,
                    windows,
                    remember: wish.persist != 0,
                    picture: false,
                };
                let answer = frontend::with_request(server, &handle, async |asking| {
                    frontend::ask(&asking, &question).await
                })
                .await;
                match answer {
                    Some(Answer::Source { target, remember }) => (target, remember),
                    _ => return (CANCELLED, Results::new()),
                }
            }
        };
        // The program may have closed the session while the person chose.
        if !lock(&self.wishes).contains_key(&path) {
            return (CANCELLED, Results::new());
        }

        let id = self.shares.id();
        let shares = Arc::downgrade(&self.shares);
        let cursors = wish.cursor & EMBEDDED != 0;
        let started = {
            let target = target.clone();
            blocking::unblock(move || {
                cast::start(target, cursors, move || {
                    if let Some(shares) = shares.upgrade() {
                        shares.stop(id);
                    }
                })
            })
            .await
        };
        let (running, stream) = match started {
            Ok(x) => x,
            Err(err) => {
                eprintln!("cannot share: {err}");
                return failed;
            }
        };
        let window = matches!(target, Target::Window { .. });
        let share = Share {
            id,
            pid: who.pid,
            app_id: who.app_id,
            name: who.name,
            target: match &target {
                Target::Screen { name } => name.clone(),
                Target::Window { title, .. } => title.clone(),
            },
            window,
            since: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        };
        let shares = self.shares.clone();
        let session = path.clone();
        blocking::unblock(move || shares.add(share, session, running)).await;

        let mut info: HashMap<&str, Value<'_>> = HashMap::new();
        info.insert("size", Value::from((stream.width, stream.height)));
        info.insert(
            "source_type",
            Value::from(if window { WINDOW } else { SCREEN }),
        );
        if !window {
            info.insert("position", Value::from((stream.x, stream.y)));
        }
        let streams = vec![(stream.node, info)];
        let mut results = Results::new();
        if let Some(v) = owned(Value::from(streams)) {
            results.insert("streams", v);
        }
        if remember
            && wish.persist != 0
            && let Ok(json) = serde_json::to_string(&target)
            && let Some(data) = owned(Value::from((
                "NexusOS",
                1u32,
                Value::new(Value::from(json)),
            )))
            && let Some(mode) = value(wish.persist)
        {
            results.insert("restore_data", data);
            results.insert("persist_mode", mode);
        }
        (OK, results)
    }

    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        SCREEN | WINDOW
    }

    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        HIDDEN | EMBEDDED
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        4
    }
}

fn owned(v: Value<'_>) -> Option<OwnedValue> {
    v.try_to_owned().ok()
}
