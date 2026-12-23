//! The shares that are running: what the shell's mark lists, and the "Stop
//! sharing" it can press.

use crate::{cast::Cast, frontend::lock};
use nexus_portal::{SHARES_PATH, Share};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
};

struct Entry {
    share: Share,
    /// The portal session it belongs to.
    session: String,
    cast: Cast,
}

#[derive(Default)]
pub struct Table {
    entries: Mutex<BTreeMap<u64, Entry>>,
    next: Mutex<u64>,
    conn: OnceLock<zbus::blocking::Connection>,
}

impl Table {
    pub fn announce_on(&self, conn: &zbus::blocking::Connection) {
        let _ = self.conn.set(conn.clone());
    }

    pub fn id(&self) -> u64 {
        let mut next = lock(&self.next);
        *next += 1;
        *next
    }

    pub fn add(&self, share: Share, session: String, cast: Cast) {
        let id = share.id;
        let mut entries = lock(&self.entries);
        entries.insert(
            share.id,
            Entry {
                share,
                session,
                cast,
            },
        );
        // Its window may have closed while it was being set up.
        let ended = entries.get(&id).is_some_and(|e| e.cast.ended());
        drop(entries);
        if ended {
            self.stop(id);
        } else {
            self.changed();
        }
    }

    pub fn json(&self) -> String {
        let all: Vec<Share> = lock(&self.entries)
            .values()
            .map(|e| e.share.clone())
            .collect();
        serde_json::to_string(&all).unwrap_or_else(|_| "[]".into())
    }

    fn changed(&self) {
        let Some(conn) = self.conn.get() else { return };
        let Ok(iface) = conn.object_server().interface::<_, Shares>(SHARES_PATH) else {
            return;
        };
        let json = self.json();
        let _ = zbus::block_on(Shares::changed(iface.signal_emitter(), &json));
    }

    /// End one share and tell the program that its session is over.
    pub fn stop(&self, id: u64) {
        let Some(entry) = lock(&self.entries).remove(&id) else {
            return;
        };
        if let Some(conn) = self.conn.get() {
            crate::screencast::closed(conn, &entry.session);
        }
        drop(entry);
        self.changed();
    }

    /// The program closed the session itself.
    pub fn forget(&self, session: &str) {
        let gone: Vec<Entry> = {
            let mut entries = lock(&self.entries);
            let ids: Vec<u64> = entries
                .iter()
                .filter(|e| e.1.session == session)
                .map(|e| *e.0)
                .collect();
            ids.iter().filter_map(|id| entries.remove(id)).collect()
        };
        if !gone.is_empty() {
            drop(gone);
            self.changed();
        }
    }

    pub fn stop_all(&self) {
        let ids: Vec<u64> = lock(&self.entries).keys().copied().collect();
        for id in ids {
            self.stop(id);
        }
    }
}

/// `org.nexusos.Portal`, for the shell. Any program of this user can read it
/// and can stop a share; neither gives it anything to see.
pub struct Shares(pub Arc<Table>);

#[zbus::interface(name = "org.nexusos.Portal")]
impl Shares {
    async fn list(&self) -> String {
        self.0.json()
    }

    async fn stop(&self, id: u64) {
        let table = self.0.clone();
        blocking::unblock(move || table.stop(id)).await;
    }

    #[zbus(signal)]
    async fn changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        json: &str,
    ) -> zbus::Result<()>;
}
