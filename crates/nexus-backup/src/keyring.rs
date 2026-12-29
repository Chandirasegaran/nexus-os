//! The backup's password, kept in the desktop's keyring over the Secret
//! Service and nowhere else.
//!
//! The "plain" session is used: the words pass over the user's own session bus
//! only, which other users cannot read.

use crate::Secrets;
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
const SCHEMA: &str = "org.nexusos.Backup";

/// Session, parameters, value, content type.
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

fn proxy<'a>(bus: &Connection, path: &'a str, iface: &'a str) -> zbus::Result<Proxy<'a>> {
    Proxy::new(bus, SERVICE, path.to_owned(), iface)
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

    fn search(
        &self,
        attributes: &HashMap<&str, String>,
        ask: bool,
    ) -> zbus::Result<Vec<OwnedObjectPath>> {
        let (mut open, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
            proxy(&self.bus, ROOT, SERVICE_IFACE)?.call("SearchItems", attributes)?;
        if open.is_empty() && !locked.is_empty() && ask {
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

fn attributes(repo: &str) -> HashMap<&'static str, String> {
    HashMap::from([
        ("xdg:schema", SCHEMA.to_owned()),
        ("repository", repo.to_owned()),
    ])
}

/// The session's keyring.
pub struct Desktop {
    /// Whether a locked keyring may show its question: not from a timer.
    pub ask: bool,
}

impl Secrets for Desktop {
    fn get(&self, repo: &str) -> Option<String> {
        let find = || -> zbus::Result<Option<String>> {
            let ring = Keyring::open()?;
            let Some(item) = ring.search(&attributes(repo), self.ask)?.into_iter().next() else {
                return Ok(None);
            };
            let (_, _, value, _): Secret =
                proxy(&ring.bus, item.as_str(), ITEM_IFACE)?.call("GetSecret", &ring.session)?;
            Ok(String::from_utf8(value).ok())
        };
        find().ok().flatten()
    }

    fn set(&self, repo: &str, password: &str) -> Result<(), String> {
        let put = || -> zbus::Result<()> {
            let ring = Keyring::open()?;
            let collection: OwnedObjectPath =
                proxy(&ring.bus, ROOT, SERVICE_IFACE)?.call("ReadAlias", &("default",))?;
            if collection.as_str() == "/" {
                return Err(zbus::Error::Failure("there is no default keyring".into()));
            }
            ring.unlock(std::slice::from_ref(&collection))?;
            let properties: HashMap<&str, Value<'_>> = HashMap::from([
                (
                    "org.freedesktop.Secret.Item.Label",
                    Value::from("Backup password"),
                ),
                (
                    "org.freedesktop.Secret.Item.Attributes",
                    Value::from(attributes(repo)),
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
        put().map_err(|e| format!("The password could not be kept in the keyring: {e}"))
    }
}
