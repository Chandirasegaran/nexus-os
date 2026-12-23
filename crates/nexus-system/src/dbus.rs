//! Small helpers over zbus. A service re-reads its whole state when anything
//! under its paths signals, which also covers the program restarting.

use std::collections::HashMap;

use futures_lite::StreamExt;
use zbus::{
    Connection, MatchRule, MessageStream,
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue},
};

pub type Props = HashMap<String, OwnedValue>;
pub type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

/// A property as `T`, or `None` when absent or of another type.
pub fn get<T>(props: &Props, key: &str) -> Option<T>
where
    T: TryFrom<OwnedValue>,
{
    T::try_from(props.get(key)?.try_clone().ok()?).ok()
}

/// A connection to the system or session bus, retried with growing pauses.
pub async fn connect(system: bool) -> Connection {
    let mut pause = 1;
    loop {
        let result = if system {
            Connection::system().await
        } else {
            Connection::session().await
        };
        match result {
            Ok(c) => return c,
            Err(e) => {
                if pause == 1 {
                    eprintln!("nexus-system: no D-Bus: {e}");
                }
                async_io::Timer::after(std::time::Duration::from_secs(pause)).await;
                pause = (pause * 2).min(64);
            }
        }
    }
}

/// Signals matching `rule` as a stream.
pub async fn signals(conn: &Connection, rule: MatchRule<'_>) -> zbus::Result<MessageStream> {
    MessageStream::for_match_rule(rule, conn, Some(256)).await
}

/// Every signal under `namespace`.
pub fn under(namespace: &'static str) -> zbus::Result<MatchRule<'static>> {
    Ok(MatchRule::builder()
        .msg_type(Type::Signal)
        .path_namespace(namespace)?
        .build())
}

/// The object manager's added and removed signals at `path`.
pub fn manager_at(path: &'static str) -> zbus::Result<MatchRule<'static>> {
    Ok(MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus.ObjectManager")?
        .path(path)?
        .build())
}

/// `NameOwnerChanged` for one well-known name.
pub fn owner_of(name: &'static str) -> zbus::Result<MatchRule<'static>> {
    Ok(MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .add_arg(name)?
        .build())
}

/// Forward a signal stream into a service's queue. The stream is always
/// drained, so a busy service can never stall the connection.
pub fn forward<T: 'static>(
    executor: &async_executor::LocalExecutor<'_>,
    mut stream: MessageStream,
    queue: async_channel::Sender<T>,
    make: impl Fn(&zbus::Message) -> Option<T> + 'static,
) {
    executor
        .spawn(async move {
            while let Some(message) = stream.next().await {
                if let Ok(message) = message
                    && let Some(item) = make(&message)
                    && queue.send(item).await.is_err()
                {
                    break;
                }
            }
        })
        .detach();
}

/// A "something changed" mark: many signals in a row become one re-read.
#[derive(Clone)]
pub struct Dirty(async_channel::Sender<()>);

impl Dirty {
    pub fn new() -> (Self, async_channel::Receiver<()>) {
        let (tx, rx) = async_channel::bounded(1);
        (Self(tx), rx)
    }

    pub fn mark(&self) {
        let _ = self.0.try_send(());
    }
}

/// Whether a signal tells of new state. Others (test mocks send one for every
/// call made to them) must not start a re-read, or reading would never stop.
fn tells_of_change(member: &str) -> bool {
    ["Changed", "Added", "Removed"]
        .iter()
        .any(|e| member.ends_with(e))
        || matches!(member, "Seeked" | "NewConnection")
}

/// Watch `rules` and mark `dirty` for each signal of a change.
pub async fn mark_on(
    conn: &Connection,
    executor: &async_executor::LocalExecutor<'_>,
    rules: Vec<zbus::Result<MatchRule<'static>>>,
    dirty: &Dirty,
) {
    for rule in rules {
        let stream = match rule {
            Ok(rule) => signals(conn, rule).await,
            Err(e) => Err(e),
        };
        match stream {
            Ok(mut stream) => {
                let dirty = dirty.clone();
                executor
                    .spawn(async move {
                        while let Some(message) = stream.next().await {
                            let changed = message.is_ok_and(|m| {
                                m.header().member().is_some_and(|m| tells_of_change(m))
                            });
                            if changed {
                                dirty.mark();
                            }
                        }
                    })
                    .detach();
            }
            Err(e) => eprintln!("nexus-system: cannot watch signals: {e}"),
        }
    }
}

/// `GetManagedObjects`; `None` when the program is not running.
pub async fn managed_objects(conn: &Connection, name: &str, path: &str) -> Option<Objects> {
    let reply = conn
        .call_method(
            Some(name),
            path,
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
        .ok()?;
    reply.body().deserialize().ok()
}

/// All properties of one interface.
pub async fn get_all(conn: &Connection, name: &str, path: &str, interface: &str) -> Option<Props> {
    let reply = conn
        .call_method(
            Some(name),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(interface,),
        )
        .await
        .ok()?;
    reply.body().deserialize().ok()
}

pub async fn set<'v>(
    conn: &Connection,
    name: &str,
    path: &str,
    interface: &str,
    property: &str,
    value: zbus::zvariant::Value<'v>,
) -> zbus::Result<()> {
    conn.call_method(
        Some(name),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &(interface, property, value),
    )
    .await
    .map(|_| ())
}

/// The short name of an error: `org.bluez.Error.Failed: text` becomes `text`.
pub fn reason(error: &zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(name, text, _) => text.clone().unwrap_or_else(|| name.to_string()),
        other => other.to_string(),
    }
}
