//! "Remember password": the desktop's keyring over the Secret Service, and
//! nowhere else. The entry is found by address and user name. Without a
//! keyring the box is not shown.
//!
//! The "plain" session is used: the words pass over the user's own session bus
//! only, which other users cannot read.

use std::collections::HashMap;
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

const SERVICE: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_IFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_IFACE: &str = "org.freedesktop.Secret.Item";
const PROMPT_IFACE: &str = "org.freedesktop.Secret.Prompt";
const SCHEMA: &str = "org.nexusos.RemoteDesktop";

/// Session, parameters, value, content type.
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// Which saved password: of this user on this computer.
#[derive(Debug, Clone)]
pub struct Key {
    pub host: String,
    pub port: u16,
    pub user: String,
}

impl Key {
    fn attributes(&self) -> HashMap<&'static str, String> {
        HashMap::from([
            ("xdg:schema", SCHEMA.to_owned()),
            ("host", self.host.clone()),
            ("port", self.port.to_string()),
            ("user", self.user.clone()),
        ])
    }
}

fn proxy<'a>(bus: &Connection, path: &'a str, iface: &'a str) -> zbus::Result<Proxy<'a>> {
    Proxy::new(bus, SERVICE, path.to_owned(), iface)
}

/// Whether a keyring answers, or would be started by asking.
pub fn available() -> bool {
    let ask = || -> zbus::Result<bool> {
        let bus = Connection::session()?;
        let dbus = zbus::blocking::fdo::DBusProxy::new(&bus)?;
        let name = SERVICE.try_into()?;
        Ok(dbus.name_has_owner(name)?
            || dbus
                .list_activatable_names()?
                .iter()
                .any(|n| n.as_str() == SERVICE))
    };
    ask().unwrap_or(false)
}

struct Keyring {
    bus: Connection,
    session: OwnedObjectPath,
}

impl Keyring {
    fn open() -> zbus::Result<Self> {
        let bus = Connection::session()?;
        let (_, session): (OwnedValue, OwnedObjectPath) =
            proxy(&bus, ROOT, SERVICE_IFACE)?.call("OpenSession", &("plain", Value::from("")))?;
        Ok(Self { bus, session })
    }

    fn search(&self, attributes: &HashMap<&str, String>) -> zbus::Result<Vec<OwnedObjectPath>> {
        let (mut open, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
            proxy(&self.bus, ROOT, SERVICE_IFACE)?.call("SearchItems", attributes)?;
        if open.is_empty() && !locked.is_empty() {
            self.unlock(&locked)?;
            open = locked;
        }
        Ok(open)
    }

    fn unlock(&self, paths: &[OwnedObjectPath]) -> zbus::Result<()> {
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            proxy(&self.bus, ROOT, SERVICE_IFACE)?.call("Unlock", &(paths,))?;
        self.prompt(&prompt)
    }

    /// The keyring's own question, when it has one; `/` is none.
    fn prompt(&self, path: &ObjectPath<'_>) -> zbus::Result<()> {
        if path.as_str() == "/" {
            return Ok(());
        }
        let prompt = proxy(&self.bus, path.as_str(), PROMPT_IFACE)?;
        let mut done = prompt.receive_signal("Completed")?;
        prompt.call::<_, _, ()>("Prompt", &("",))?;
        let answer = done
            .next()
            .ok_or(zbus::Error::Failure("no answer".into()))?;
        let (dismissed, _): (bool, OwnedValue) = answer.body().deserialize()?;
        if dismissed {
            return Err(zbus::Error::Failure("cancelled".into()));
        }
        Ok(())
    }
}

pub fn lookup(key: &Key) -> Option<String> {
    let find = || -> zbus::Result<Option<String>> {
        let ring = Keyring::open()?;
        let Some(item) = ring.search(&key.attributes())?.into_iter().next() else {
            return Ok(None);
        };
        let (_, _, value, _): Secret =
            proxy(&ring.bus, item.as_str(), ITEM_IFACE)?.call("GetSecret", &ring.session)?;
        Ok(String::from_utf8(value).ok())
    };
    find().ok().flatten()
}

pub fn store(key: &Key, password: &str) -> Result<(), String> {
    let put = || -> zbus::Result<()> {
        let ring = Keyring::open()?;
        let collection: OwnedObjectPath =
            proxy(&ring.bus, ROOT, SERVICE_IFACE)?.call("ReadAlias", &("default",))?;
        if collection.as_str() == "/" {
            return Err(zbus::Error::Failure("there is no default keyring".into()));
        }
        ring.unlock(std::slice::from_ref(&collection))?;
        let label = format!("Remote desktop: {} on {}", key.user, key.host);
        let attributes = key.attributes();
        let properties: HashMap<&str, Value<'_>> = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Value::from(label)),
            (
                "org.freedesktop.Secret.Item.Attributes",
                Value::from(attributes),
            ),
        ]);
        let secret = (
            &ring.session,
            Vec::<u8>::new(),
            password.as_bytes(),
            "text/plain; charset=utf8",
        );
        let (_, prompt): (OwnedObjectPath, OwnedObjectPath) =
            proxy(&ring.bus, collection.as_str(), COLLECTION_IFACE)?
                .call("CreateItem", &(properties, secret, true))?;
        ring.prompt(&prompt)
    };
    put().map_err(|e| format!("The password could not be remembered: {e}"))
}

/// Remove what is kept for this key; with an empty user, for every user of the
/// computer.
pub fn forget(key: &Key) {
    let drop = || -> zbus::Result<()> {
        let ring = Keyring::open()?;
        let mut attributes = key.attributes();
        if key.user.is_empty() {
            attributes.remove("user");
        }
        for item in ring.search(&attributes)? {
            let prompt: OwnedObjectPath =
                proxy(&ring.bus, item.as_str(), ITEM_IFACE)?.call("Delete", &())?;
            ring.prompt(&prompt)?;
        }
        Ok(())
    };
    // Nothing kept, or no keyring: nothing to do.
    let _ = drop();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use zbus::{fdo, interface};

    type Items = Arc<Mutex<Vec<(HashMap<String, String>, Vec<u8>, bool)>>>;

    fn path(s: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(s.to_owned()).unwrap()
    }

    struct Service(Items);
    #[interface(name = "org.freedesktop.Secret.Service")]
    impl Service {
        fn open_session(
            &self,
            algorithm: &str,
            _input: Value<'_>,
        ) -> (OwnedValue, OwnedObjectPath) {
            assert_eq!(algorithm, "plain");
            (
                Value::from("").try_to_owned().unwrap(),
                path("/org/freedesktop/secrets/session/1"),
            )
        }
        fn search_items(
            &self,
            want: HashMap<String, String>,
        ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
            let found = self
                .0
                .lock()
                .unwrap()
                .iter()
                .enumerate()
                .filter(|(_, (has, _, live))| {
                    *live && want.iter().all(|(k, v)| has.get(k) == Some(v))
                })
                .map(|(i, _)| path(&format!("/org/freedesktop/secrets/item/{i}")))
                .collect();
            (found, Vec::new())
        }
        fn unlock(&self, objects: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
            (objects, path("/"))
        }
        fn read_alias(&self, _name: &str) -> OwnedObjectPath {
            path("/org/freedesktop/secrets/collection/c")
        }
    }

    struct Collection(Items);
    #[interface(name = "org.freedesktop.Secret.Collection")]
    impl Collection {
        async fn create_item(
            &self,
            properties: HashMap<String, OwnedValue>,
            secret: (OwnedObjectPath, Vec<u8>, Vec<u8>, String),
            replace: bool,
            #[zbus(object_server)] server: &zbus::ObjectServer,
        ) -> fdo::Result<(OwnedObjectPath, OwnedObjectPath)> {
            assert!(replace);
            let attributes: HashMap<String, String> =
                properties["org.freedesktop.Secret.Item.Attributes"]
                    .try_clone()
                    .unwrap()
                    .try_into()
                    .unwrap();
            let at = {
                let mut items = self.0.lock().unwrap();
                for item in items.iter_mut().filter(|i| i.0 == attributes) {
                    item.2 = false;
                }
                items.push((attributes, secret.2, true));
                items.len() - 1
            };
            let item = path(&format!("/org/freedesktop/secrets/item/{at}"));
            server.at(item.clone(), Item(self.0.clone(), at)).await?;
            Ok((item, path("/")))
        }
    }

    struct Item(Items, usize);
    #[interface(name = "org.freedesktop.Secret.Item")]
    impl Item {
        fn get_secret(&self, session: OwnedObjectPath) -> (Secret,) {
            let value = self.0.lock().unwrap()[self.1].1.clone();
            ((session, Vec::new(), value, "text/plain".into()),)
        }
        fn delete(&self) -> OwnedObjectPath {
            self.0.lock().unwrap()[self.1].2 = false;
            path("/")
        }
    }

    /// Against a stand-in keyring, on a session bus of the test's own:
    /// `dbus-run-session -- TEST --ignored keyring`.
    #[test]
    #[ignore = "needs a session bus of its own"]
    fn keyring_round_trip() {
        let items = Items::default();
        let _server = zbus::blocking::connection::Builder::session()
            .unwrap()
            .name(SERVICE)
            .unwrap()
            .serve_at(ROOT, Service(items.clone()))
            .unwrap()
            .serve_at(
                "/org/freedesktop/secrets/collection/c",
                Collection(items.clone()),
            )
            .unwrap()
            .build()
            .unwrap();
        assert!(available());
        let key = |user: &str| Key {
            host: "pc".into(),
            port: 3389,
            user: user.into(),
        };
        assert_eq!(lookup(&key("ana")), None);
        store(&key("ana"), "first").unwrap();
        store(&key("ana"), "second").unwrap();
        store(&key("ben"), "other").unwrap();
        assert_eq!(lookup(&key("ana")).as_deref(), Some("second"));
        forget(&key("ana"));
        assert_eq!(lookup(&key("ana")), None);
        assert_eq!(lookup(&key("ben")).as_deref(), Some("other"));
        forget(&key(""));
        assert_eq!(lookup(&key("ben")), None);
    }
}
