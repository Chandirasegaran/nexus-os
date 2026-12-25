//! Talking to `nexus-castd` (docs/casting.md). Nothing here starts it until
//! the Cast panel is opened; its signals cost nothing while it is not running.

use crate::ext::{self, Ext};
use std::{
    path::PathBuf,
    sync::{OnceLock, mpsc},
};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
};

const NAME: &str = "org.nexusos.Cast1";
const PATH: &str = "/org/nexusos/Cast1";
pub const PROGRAM: &str = "/usr/libexec/nexus-castd";

pub fn installed() -> bool {
    std::path::Path::new(PROGRAM).exists()
}

/// What the daemon last said.
#[derive(Debug, Clone, Default)]
pub struct View {
    /// (id, name, kind)
    pub devices: Vec<(String, String, String)>,
    /// Why some screens cannot be reached.
    pub note: String,
    /// "idle", "connecting", "casting" or "failed".
    pub state: String,
    pub id: String,
    pub name: String,
    pub trouble: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Screen(String),
    Sound(String),
    File(String, PathBuf),
    Stop,
}

enum Order {
    Open,
    Close,
    Do(Act),
}

/// One thread and one bus name, so that Open and Close arrive in order and
/// count as the same caller.
fn orders() -> &'static mpsc::Sender<Order> {
    static ORDERS: OnceLock<mpsc::Sender<Order>> = OnceLock::new();
    ORDERS.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let Ok(conn) = Connection::session() else {
                return;
            };
            for order in rx {
                let to = (Some(NAME), PATH, Some(NAME));
                let result = match &order {
                    Order::Open => conn.call_method(to.0, to.1, to.2, "Open", &()),
                    Order::Close => conn.call_method(to.0, to.1, to.2, "Close", &()),
                    Order::Do(Act::Stop) => conn.call_method(to.0, to.1, to.2, "Stop", &()),
                    Order::Do(Act::Screen(id)) => {
                        conn.call_method(to.0, to.1, to.2, "Screen", &(id,))
                    }
                    Order::Do(Act::Sound(id)) => {
                        conn.call_method(to.0, to.1, to.2, "Sound", &(id,))
                    }
                    Order::Do(Act::File(id, path)) => conn.call_method(
                        to.0,
                        to.1,
                        to.2,
                        "File",
                        &(id, path.to_string_lossy().as_ref()),
                    ),
                };
                if let Err(e) = result {
                    eprintln!("cast: {e}");
                    // Said in the panel: a click that does nothing tells nothing.
                    if !matches!(order, Order::Close) {
                        ext::send(Ext::Cast(View {
                            state: "failed".into(),
                            trouble: format!("Casting did not answer: {e}"),
                            ..View::default()
                        }));
                    }
                }
            }
        });
        tx
    })
}

pub fn open() {
    let _ = orders().send(Order::Open);
}

pub fn close() {
    let _ = orders().send(Order::Close);
}

pub fn act(act: Act) {
    let _ = orders().send(Order::Do(act));
}

fn view(conn: &Connection) -> zbus::Result<View> {
    let call = |method| conn.call_method(Some(NAME), PATH, Some(NAME), method, &());
    let (devices, note): (Vec<(String, String, String)>, String) =
        call("List")?.body().deserialize()?;
    let (state, id, name, trouble) = call("Status")?.body().deserialize()?;
    Ok(View {
        devices,
        note,
        state,
        id,
        name,
        trouble,
    })
}

fn listen() -> zbus::Result<()> {
    let conn = Connection::session()?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .path(PATH)?
        .interface(NAME)?
        .build();
    let signals = MessageIterator::for_match_rule(rule, &conn, Some(32))?;
    // Already running, when the shell was started again: asking starts nothing.
    let running: bool = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(NAME,),
        )?
        .body()
        .deserialize()?;
    if running && let Ok(view) = view(&conn) {
        ext::send(Ext::Cast(view));
    }
    for message in signals {
        let message = message?;
        // Only the daemon itself is believed.
        let owner: Option<String> = conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetNameOwner",
                &(NAME,),
            )
            .ok()
            .and_then(|r| r.body().deserialize().ok());
        let header = message.header();
        if owner.is_none() || header.sender().map(|s| s.as_str()) != owner.as_deref() {
            continue;
        }
        match header.member().map(|m| m.as_str()) {
            Some("Changed") => {
                if let Ok(view) = view(&conn) {
                    ext::send(Ext::Cast(view));
                }
            }
            Some("Offered") => {
                if let Ok(path) = message.body().deserialize::<String>() {
                    ext::send(Ext::CastOffer(path.into()));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn watch() {
    if installed() {
        std::thread::spawn(|| {
            if let Err(e) = listen() {
                eprintln!("cast: {e}");
            }
        });
    }
}
