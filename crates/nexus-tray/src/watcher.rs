//! `org.kde.StatusNotifierWatcher`: the list of the programs that have an icon.
//! It lives in the desktop session, so it is there before the first program and
//! stays when the shell is started again.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use zbus::{
    blocking::{Connection, connection},
    interface,
    message::Header,
    object_server::SignalEmitter,
};

pub const NAME: &str = "org.kde.StatusNotifierWatcher";
pub const PATH: &str = "/StatusNotifierWatcher";
/// Where an item is when its program only gives a bus name.
pub const ITEM_PATH: &str = "/StatusNotifierItem";
const MOST: usize = 64;
const MOST_EACH: usize = 32;

/// An item: the bus name and object path, and who registered it.
#[derive(Debug, Clone, PartialEq)]
pub struct Registered {
    pub service: String,
    pub path: String,
    pub sender: String,
}

/// The two spellings of registering: a bus name, or a path with the caller's
/// name. Some send both joined.
pub fn spelled(argument: &str, sender: &str) -> Option<Registered> {
    let (service, path) = match argument.find('/') {
        Some(0) => (sender, argument),
        Some(at) => argument.split_at(at),
        None => (argument, ITEM_PATH),
    };
    let service = if service.is_empty() { sender } else { service };
    zbus::names::BusName::try_from(service).ok()?;
    zbus::zvariant::ObjectPath::try_from(path).ok()?;
    if service.len() + path.len() > 512 {
        return None;
    }
    Some(Registered {
        service: service.to_owned(),
        path: path.to_owned(),
        sender: sender.to_owned(),
    })
}

/// The list as it is published: `service/path`.
#[derive(Debug, Default)]
pub struct List(BTreeMap<String, Registered>);

impl List {
    /// Whether it is new, and there was room.
    pub fn add(&mut self, item: Registered) -> Option<String> {
        let key = format!("{}{}", item.service, item.path);
        let each = self.0.values().filter(|r| r.sender == item.sender).count();
        if self.0.contains_key(&key) || self.0.len() >= MOST || each >= MOST_EACH {
            return None;
        }
        self.0.insert(key.clone(), item);
        Some(key)
    }

    /// Forget everything of a bus name that has left.
    pub fn left(&mut self, name: &str) -> Vec<String> {
        let gone: Vec<String> = self
            .0
            .iter()
            .filter(|(_, r)| r.sender == name || r.service == name)
            .map(|(k, _)| k.clone())
            .collect();
        for k in &gone {
            self.0.remove(k);
        }
        gone
    }

    pub fn keys(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }
}

struct Watcher {
    items: Arc<Mutex<List>>,
    enabled: Box<dyn Fn() -> bool + Send + Sync>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        let Some(sender) = header.sender() else {
            return;
        };
        let added =
            spelled(service, sender.as_str()).and_then(|item| self.items.lock().ok()?.add(item));
        if let Some(key) = added {
            let _ = Self::status_notifier_item_registered(&emitter, &key).await;
        }
    }

    async fn register_status_notifier_host(
        &self,
        _service: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        let _ = Self::status_notifier_host_registered(&emitter).await;
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().map(|i| i.keys()).unwrap_or_default()
    }

    /// Said from the start: a program that hears "no" looks once and never
    /// again, and the shell is only a moment behind.
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        (self.enabled)()
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(e: &SignalEmitter<'_>, item: &str)
    -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        e: &SignalEmitter<'_>,
        item: &str,
    ) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_host_registered(e: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_host_unregistered(e: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Take the watcher's name and serve it while the connection is kept.
/// `enabled` says whether the person wants the tray.
pub fn serve(enabled: impl Fn() -> bool + Send + Sync + 'static) -> zbus::Result<Connection> {
    let items = Arc::new(Mutex::new(List::default()));
    let connection = connection::Builder::session()?
        .serve_at(
            PATH,
            Watcher {
                items: items.clone(),
                enabled: Box::new(enabled),
            },
        )?
        .name(NAME)?
        .build()?;
    let bus = zbus::blocking::fdo::DBusProxy::new(&connection)?;
    let changes = bus.receive_name_owner_changed()?;
    let own = connection.clone();
    std::thread::Builder::new()
        .name("tray-watcher".into())
        .spawn(move || {
            for change in changes {
                let Ok(args) = change.args() else { continue };
                if args.new_owner().is_some() {
                    continue;
                }
                let gone = items
                    .lock()
                    .map(|mut i| i.left(args.name()))
                    .unwrap_or_default();
                for key in gone {
                    let _ = own.emit_signal(
                        None::<&str>,
                        PATH,
                        NAME,
                        "StatusNotifierItemUnregistered",
                        &(key.as_str(),),
                    );
                }
            }
        })
        .map_err(|e| zbus::Error::Failure(e.to_string()))?;
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_registering_is_understood() {
        let at = |a| spelled(a, ":1.7").map(|r| (r.service, r.path));
        assert_eq!(
            at("org.kde.StatusNotifierItem-5-1"),
            Some(("org.kde.StatusNotifierItem-5-1".into(), ITEM_PATH.into()))
        );
        assert_eq!(
            at("/org/ayatana/NotificationItem/x"),
            Some((":1.7".into(), "/org/ayatana/NotificationItem/x".into()))
        );
        assert_eq!(at(":1.9/Item"), Some((":1.9".into(), "/Item".into())));
        assert_eq!(at(""), Some((":1.7".into(), ITEM_PATH.into())));
        assert_eq!(at("no spaces here"), None);
        assert_eq!(at("/bad//path"), None);
    }

    #[test]
    fn the_list_is_limited_and_forgets_who_left() {
        let mut list = List::default();
        for i in 0..100 {
            list.add(spelled(&format!("/i{i}"), ":1.1").unwrap());
        }
        assert_eq!(list.keys().len(), MOST_EACH);
        assert!(list.add(spelled("/i0", ":1.1").unwrap()).is_none());
        list.add(spelled("org.x.Name", ":1.2").unwrap());
        assert_eq!(list.left("org.x.Name").len(), 1);
        assert_eq!(list.left(":1.1").len(), MOST_EACH);
        assert!(list.keys().is_empty());
    }
}
