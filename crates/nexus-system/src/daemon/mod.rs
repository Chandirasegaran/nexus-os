//! The root service `org.nexusos.System1` (docs/system-helper.md).
//!
//! Every method is checked by polkit for the caller, takes numbers only, and
//! asks the kernel and NetworkManager whether the hotspot really is ours. It
//! runs while rules of ours are loaded, and leaves 30 s after the last thing
//! it was asked otherwise.

pub mod boost;
pub mod boot;
pub mod firewall;
pub mod privacy;
pub mod remote;
pub mod wake;

use std::{
    collections::HashMap,
    os::fd::OwnedFd,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use async_io::{Async, Timer};
use async_lock::Mutex;
use futures_lite::{FutureExt, StreamExt};
use zbus::{
    Connection, MatchRule, fdo::Error, message::Header, message::Type,
    object_server::SignalEmitter, zvariant::OwnedObjectPath, zvariant::Value,
};

use crate::{
    charge,
    dbus::{self, get},
    helper::{AP_IFACE, BUS_NAME, BUS_PATH, PROFILE, TABLE, format_mac, running_access_point},
    keyboard,
    lights::{self, Light},
    netlink::{self, Nl80211},
    network::{NM, NM_PATH},
    ports::{self, Port},
    privacy::Device,
};

const BOOST: &str = "org.nexusos.system.boost";
const HOTSPOT: &str = "org.nexusos.system.hotspot";
const LOCAL: &str = "org.nexusos.system.hotspot.local-access";
const CHARGE: &str = "org.nexusos.system.charge-limit";
const KEYLIGHT: &str = "org.nexusos.system.keyboard-light";
const MUTELIGHT: &str = "org.nexusos.system.mute-light";
const OFF: &str = "org.nexusos.system.privacy.off";
const ON: &str = "org.nexusos.system.privacy.on";
const PORT: &str = "org.nexusos.system.open-port";
const WAKE: &str = "org.nexusos.system.wake";
/// Turning remote access on and widening it; asks for the password.
const REMOTE_ON: &str = "org.nexusos.system.remote-access";
/// Looking at it and taking it back; the person at the screen.
const REMOTE_OFF: &str = "org.nexusos.system.remote-off";

/// How long a hotspot whose program has gone waits for it to come back.
const ORPHAN: Duration = Duration::from_secs(30);
const IDLE: Duration = Duration::from_secs(30);
/// Between tries at closing a port whose rule would not go.
const RETRY: Duration = Duration::from_secs(5);

/// The hotspot whose rules are loaded.
#[derive(Debug, Clone, PartialEq)]
struct Up {
    index: u32,
    local: bool,
    upstream: u32,
    uid: u32,
    /// The bus name of the program that asked last.
    owner: String,
    orphaned: Option<Instant>,
}

struct Shared {
    up: Mutex<Option<Up>>,
    /// The opened ports, each with the bus name of the program that asked.
    ports: Mutex<Vec<(String, Port)>>,
    boost: Mutex<Option<boost::Active>>,
    remote: Mutex<remote::Open>,
    wake: Mutex<()>,
    busy: AtomicUsize,
    last: std::sync::Mutex<Instant>,
    /// Tells the main loop to look again.
    poke: async_channel::Sender<()>,
}

struct System(Arc<Shared>);

/// Counts a request while it runs, so that the service does not leave.
struct Busy(Arc<Shared>);

impl Drop for Busy {
    fn drop(&mut self) {
        *self
            .0
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Instant::now();
        self.0.busy.fetch_sub(1, Ordering::SeqCst);
        let _ = self.0.poke.try_send(());
    }
}

fn failed(e: impl Into<String>) -> Error {
    Error::Failed(e.into())
}

/// Ask polkit whether the program that sent `header` may do `action`.
async fn allowed(conn: &Connection, header: &Header<'_>, action: &str) -> Result<(), Error> {
    let denied = |e: String| Error::AccessDenied(format!("polkit: {e}"));
    let sender = header
        .sender()
        .ok_or_else(|| Error::AccessDenied("no sender".into()))?;
    let subject = (
        "system-bus-name",
        HashMap::from([("name", Value::from(sender.as_str()))]),
    );
    // Flag 1: a password may be asked for.
    let reply = conn
        .call_method(
            Some("org.freedesktop.PolicyKit1"),
            "/org/freedesktop/PolicyKit1/Authority",
            Some("org.freedesktop.PolicyKit1.Authority"),
            "CheckAuthorization",
            &(subject, action, HashMap::<&str, &str>::new(), 1u32, ""),
        )
        .await
        .map_err(|e| denied(e.to_string()))?;
    let (yes, _, _): (bool, bool, HashMap<String, String>) = reply
        .body()
        .deserialize()
        .map_err(|e| denied(e.to_string()))?;
    yes.then_some(())
        .ok_or_else(|| Error::AccessDenied("only for the person at this computer".into()))
}

async fn uid_of(conn: &Connection, header: &Header<'_>) -> Result<(u32, String), Error> {
    let sender = header
        .sender()
        .ok_or_else(|| Error::AccessDenied("no sender".into()))?;
    let uid = zbus::fdo::DBusProxy::new(conn)
        .await
        .map_err(|e| failed(e.to_string()))?
        .get_connection_unix_user(sender.clone().into())
        .await?;
    Ok((uid, sender.to_string()))
}

async fn props(conn: &Connection, path: &str, interface: &str) -> Option<dbus::Props> {
    dbus::get_all(conn, NM, path, interface).await
}

/// Whether NetworkManager runs our hotspot profile, as an access point that
/// shares a connection, on the interface called `name`.
async fn ours(conn: &Connection, name: &str) -> Option<bool> {
    let device: OwnedObjectPath = conn
        .call_method(Some(NM), NM_PATH, Some(NM), "GetDeviceByIpIface", &(name,))
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    let device = props(
        conn,
        device.as_str(),
        "org.freedesktop.NetworkManager.Device",
    )
    .await?;
    let active: OwnedObjectPath = get(&device, "ActiveConnection")?;
    let active = props(
        conn,
        active.as_str(),
        "org.freedesktop.NetworkManager.Connection.Active",
    )
    .await?;
    // 1 activating, 2 activated.
    if !matches!(get::<u32>(&active, "State")?, 1 | 2) {
        return Some(false);
    }
    let settings: OwnedObjectPath = get(&active, "Connection")?;
    let all: HashMap<String, dbus::Props> = conn
        .call_method(
            Some(NM),
            settings.as_str(),
            Some("org.freedesktop.NetworkManager.Settings.Connection"),
            "GetSettings",
            &(),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    let text = |group: &str, key: &str| all.get(group).and_then(|g| get::<String>(g, key));
    Some(
        text("connection", "id").as_deref() == Some(PROFILE)
            && text("802-11-wireless", "mode").as_deref() == Some("ap")
            && text("ipv4", "method").as_deref() == Some("shared"),
    )
}

/// The name of interface `index`, if it is our hotspot right now: an access
/// point on a channel for the kernel, and our profile for NetworkManager.
async fn hotspot_at(conn: &Connection, index: u32) -> Result<String, String> {
    let name = firewall::name_of(index)?;
    let refused = || format!("{name} is not a running hotspot");
    if running_access_point(&firewall::interfaces()?, &name) != Some(index) {
        return Err(refused());
    }
    if ours(conn, &name).await != Some(true) {
        return Err(refused());
    }
    Ok(name)
}

impl System {
    async fn mute_light(
        &self,
        light: Light,
        muted: bool,
        header: Header<'_>,
        conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, MUTELIGHT).await?;
        lights::set(Path::new("/sys"), Path::new(lights::HELD), light, muted);
        Ok(())
    }

    fn busy(&self) -> Busy {
        self.0.busy.fetch_add(1, Ordering::SeqCst);
        Busy(self.0.clone())
    }

    /// Turn remote access on for the caller; asks for the password once.
    async fn remote_start(
        &self,
        account: Option<(String, String)>,
        uuid: &str,
        header: &Header<'_>,
        conn: &Connection,
        emitter: &SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        let good = |(name, hash): &(String, String)| {
            crate::remote::good_name(name) && crate::remote::good_hash(hash)
        };
        if account.as_ref().is_some_and(|a| !good(a)) {
            return Err(Error::InvalidArgs("not a name and a hash".into()));
        }
        if !uuid.is_empty() && !crate::remote::good_uuid(uuid) {
            return Err(Error::InvalidArgs("not a connection".into()));
        }
        allowed(conn, header, REMOTE_ON).await?;
        let (uid, _) = uid_of(conn, header).await?;
        let mut record = remote::read(uid).unwrap_or_default();
        if let Some((name, hash)) = account {
            record.name = name;
            record.hash = hash;
        }
        if record.hash.is_empty() {
            return Err(failed("set a name and a password first"));
        }
        record.mark(uuid).map_err(failed)?;
        remote::write(uid, &record).map_err(failed)?;
        remote::switch(uid, true).map_err(failed)?;
        remote::sync(conn, &mut *self.0.remote.lock().await).await;
        Self::remote_changed(emitter).await.ok();
        Ok(())
    }

    async fn switch(
        &self,
        device: Device,
        off: bool,
        header: &Header<'_>,
        conn: &Connection,
        emitter: &SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, header, if off { OFF } else { ON }).await?;
        let done = privacy::in_thread(move || privacy::set(device, off))
            .await
            .map_err(failed);
        if device == Device::Location && off {
            privacy::stop_location(conn).await;
        }
        let _ = Self::privacy_changed(emitter).await;
        done
    }
}

#[zbus::interface(name = "org.nexusos.System1")]
impl System {
    /// A second interface for the hotspot beside station `parent`.
    async fn ap_add(
        &self,
        parent: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, HOTSPOT).await?;
        let (uid, _) = uid_of(conn, &header).await?;
        let up = self.0.up.lock().await;
        if up.as_ref().is_some_and(|u| u.uid != uid) {
            return Err(failed("another user's hotspot is on"));
        }
        firewall::add_ap(parent).map_err(failed)
    }

    async fn ap_del(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, HOTSPOT).await?;
        let _up = self.0.up.lock().await;
        firewall::remove_ap().map_err(failed)
    }

    /// Let joined devices through the firewall on the hotspot at `index`.
    /// `local` opens this computer to them; `upstream` is the only interface
    /// they may leave through, or 0 for any.
    async fn firewall_up(
        &self,
        index: u32,
        local: bool,
        upstream: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, HOTSPOT).await?;
        let (uid, owner) = uid_of(conn, &header).await?;
        let mut new = Up {
            index,
            local,
            upstream,
            uid,
            owner,
            orphaned: None,
        };
        // Taking up again what is loaded already needs no second password.
        let loaded = |up: &Option<Up>| {
            up.as_ref().is_some_and(|u| {
                (u.index, u.local, u.upstream, u.uid) == (index, local, upstream, uid)
            })
        };
        let mut asked = false;
        if local && !loaded(&*self.0.up.lock().await) {
            allowed(conn, &header, LOCAL).await?;
            asked = true;
        }
        let mut up = self.0.up.lock().await;
        // The rules may have gone since we looked.
        if local && !asked && !loaded(&up) {
            return Err(failed("the hotspot has just changed"));
        }
        if up.as_ref().is_some_and(|u| u.uid != uid) {
            return Err(failed("another user's hotspot is on"));
        }
        let name = hotspot_at(conn, index).await.map_err(failed)?;
        let upstream = match upstream {
            0 => None,
            n if n == index => return Err(failed("the hotspot cannot be its own upstream")),
            n => Some(firewall::name_of(n).map_err(failed)?),
        };
        firewall::load(&name, index, local, upstream.as_deref()).map_err(failed)?;
        // A program that left while we worked was reported gone before its
        // rules were there; one that leaves from here on is seen by the loop.
        new.orphaned = (!there(conn, &new.owner).await).then(Instant::now);
        *up = Some(new);
        Ok(())
    }

    async fn firewall_down(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, HOTSPOT).await?;
        let mut up = self.0.up.lock().await;
        firewall::remove().map_err(failed)?;
        *up = None;
        Ok(())
    }

    /// Cut a joined device off.
    async fn block(
        &self,
        mac: Vec<u8>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, HOTSPOT).await?;
        let mac: [u8; 6] = mac
            .try_into()
            .map_err(|_| Error::InvalidArgs("six bytes".into()))?;
        let up = self.0.up.lock().await;
        let up = up.as_ref().ok_or_else(|| failed("the hotspot is off"))?;
        firewall::nft(&format!(
            "add element inet {TABLE} blocked {{ {} }}\n",
            format_mac(mac)
        ))
        .map_err(failed)?;
        firewall::kick(up.index, mac).map_err(failed)
    }

    async fn unblock(
        &self,
        mac: Vec<u8>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, HOTSPOT).await?;
        let mac: [u8; 6] = mac
            .try_into()
            .map_err(|_| Error::InvalidArgs("six bytes".into()))?;
        let _up = self.0.up.lock().await;
        firewall::nft(&format!(
            "delete element inet {TABLE} blocked {{ {} }}\n",
            format_mac(mac)
        ))
        .map_err(failed)
    }

    async fn set_charge_limit(
        &self,
        percent: u8,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, CHARGE).await?;
        if percent != 80 && percent != 100 {
            return Err(Error::InvalidArgs("80 or 100".into()));
        }
        charge_limit(percent).map_err(failed)
    }

    /// Wake the computer from sleep at `at`, seconds since 1970, for the
    /// caller; it replaces the caller's earlier one, and 0 drops it.
    async fn set_wake(
        &self,
        at: u64,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| failed("the clock is wrong"))?
            .as_secs();
        wake::accept(at, now).map_err(|e| Error::InvalidArgs(e.into()))?;
        allowed(conn, &header, WAKE).await?;
        let (uid, _) = uid_of(conn, &header).await?;
        // One at a time, or two calls could each leave a wake.
        let _one = self.0.wake.lock().await;
        wake::set(conn, uid, at)
            .await
            .map_err(|e| failed(e.to_string()))
    }

    async fn set_keyboard_auto(
        &self,
        on: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, KEYLIGHT).await?;
        keyboard::set_auto(Path::new("/sys"), on).map_err(failed)
    }

    /// The light in the microphone's mute key: on means muted.
    async fn set_microphone_light(
        &self,
        muted: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        self.mute_light(Light::Microphone, muted, header, conn).await
    }

    async fn set_speaker_light(
        &self,
        muted: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        self.mute_light(Light::Speaker, muted, header, conn).await
    }

    async fn set_camera_off(
        &self,
        off: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        self.switch(Device::Camera, off, &header, conn, &emitter)
            .await
    }

    async fn set_microphone_off(
        &self,
        off: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        self.switch(Device::Microphone, off, &header, conn, &emitter)
            .await
    }

    async fn set_location_off(
        &self,
        off: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        self.switch(Device::Location, off, &header, conn, &emitter)
            .await
    }

    /// Let `peer` (a private address, or "private" for every private network)
    /// reach `port` of this computer. It stays open until `ClosePortFor` or
    /// until the caller leaves the bus. Only NexusOS's own programs may ask.
    async fn open_port_for(
        &self,
        peer: String,
        protocol: String,
        port: u16,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        let wanted =
            ports::parse(&peer, &protocol, port).map_err(|e| Error::InvalidArgs(e.into()))?;
        allowed(conn, &header, PORT).await?;
        let owner = our_program(conn, &header, &ports::PROGRAMS).await?;
        let mut open = self.0.ports.lock().await;
        let new = (owner, wanted);
        if open.contains(&new) {
            return Ok(());
        }
        if open.len() >= ports::MOST {
            return Err(failed("too many open ports"));
        }
        let mut next = open.clone();
        // Those still to be closed go with this load.
        next.retain(|o| !o.0.is_empty());
        next.push(new.clone());
        firewall::load_ports(owned(&next)).map_err(failed)?;
        *open = next;
        // As in `firewall_up`: it may have left while we worked. One that
        // leaves from here on is seen by the loop.
        if !there(conn, &new.0).await {
            forget(&mut open, |o| o.0 == new.0);
        }
        Ok(())
    }

    /// Close a port this caller opened.
    async fn close_port_for(
        &self,
        peer: String,
        protocol: String,
        port: u16,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        let wanted =
            ports::parse(&peer, &protocol, port).map_err(|e| Error::InvalidArgs(e.into()))?;
        let owner = header.sender().map(ToString::to_string).unwrap_or_default();
        let mut open = self.0.ports.lock().await;
        forget(&mut open, |o| o.0 == owner && o.1 == wanted);
        Ok(())
    }

    async fn remote_state(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(bool, String, Vec<String>), Error> {
        let _busy = self.busy();
        allowed(conn, &header, REMOTE_OFF).await?;
        let (uid, _) = uid_of(conn, &header).await?;
        let record = remote::read(uid).unwrap_or_default();
        Ok((remote::is_on(uid), record.name, record.private))
    }

    /// The name and NT hash, for the remote desktop server alone.
    async fn remote_account(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(String, String), Error> {
        let _busy = self.busy();
        allowed(conn, &header, REMOTE_OFF).await?;
        our_program(conn, &header, &[crate::remote::PROGRAM]).await?;
        let (uid, _) = uid_of(conn, &header).await?;
        let record = remote::read(uid).filter(|_| remote::is_on(uid));
        record
            .map(|r| (r.name, r.hash))
            .ok_or_else(|| failed("remote access is off"))
    }

    /// Keep a name and a password, and turn it on.
    async fn remote_set(
        &self,
        name: String,
        hash: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        self.remote_start(Some((name, hash)), "", &header, conn, &emitter)
            .await
    }

    /// Turn it on with what is kept.
    async fn remote_on(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        self.remote_start(None, "", &header, conn, &emitter).await
    }

    /// All that is needed to be reached, with one question: a new name and
    /// password (empty: those kept), and the network to mark as private (empty:
    /// none).
    async fn remote_allow(
        &self,
        name: String,
        hash: String,
        uuid: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let account = (!name.is_empty() || !hash.is_empty()).then_some((name, hash));
        self.remote_start(account, &uuid, &header, conn, &emitter)
            .await
    }

    async fn remote_off(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, REMOTE_OFF).await?;
        let (uid, _) = uid_of(conn, &header).await?;
        remote::switch(uid, false).map_err(failed)?;
        {
            let mut open = self.0.remote.lock().await;
            open.who.retain(|w| w.1 != uid);
            remote::sync(conn, &mut open).await;
        }
        Self::remote_changed(&emitter).await.ok();
        Ok(())
    }

    async fn remote_network(
        &self,
        uuid: String,
        private: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        if !crate::remote::good_uuid(&uuid) {
            return Err(Error::InvalidArgs("not a connection".into()));
        }
        allowed(conn, &header, if private { REMOTE_ON } else { REMOTE_OFF }).await?;
        let (uid, _) = uid_of(conn, &header).await?;
        let mut record = remote::read(uid).unwrap_or_default();
        if private {
            record.mark(&uuid).map_err(failed)?;
        } else {
            record.private.retain(|u| *u != uuid);
        }
        remote::write(uid, &record).map_err(failed)?;
        remote::sync(conn, &mut *self.0.remote.lock().await).await;
        Self::remote_changed(&emitter).await.ok();
        Ok(())
    }

    /// Open the port on the private networks until the caller leaves the bus.
    async fn remote_open(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, REMOTE_OFF).await?;
        let owner = our_program(conn, &header, &[crate::remote::PROGRAM]).await?;
        let (uid, _) = uid_of(conn, &header).await?;
        if !remote::is_on(uid) {
            return Err(failed("remote access is off"));
        }
        let mut open = self.0.remote.lock().await;
        if !open.who.iter().any(|w| w.0 == owner) {
            open.who.push((owner.clone(), uid));
        }
        remote::sync(conn, &mut open).await;
        // It may have left while we worked; the loop sees one that leaves later.
        if !there(conn, &owner).await {
            open.who.retain(|w| w.0 != owner);
            remote::sync(conn, &mut open).await;
        }
        if open.stale {
            return Err(failed("the firewall refused the rules"));
        }
        Ok(())
    }

    /// Network boost on or off (docs/network-boost.md). `off` names the
    /// connections to leave out, by NetworkManager's UUID. Kept for a desktop
    /// from before an update: metered connections are never used.
    async fn set_boost(
        &self,
        on: bool,
        off: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, BOOST).await?;
        self.boost(conn, on, off, Vec::new()).await?;
        let _ = Self::boost_changed(&emitter).await;
        Ok(())
    }

    /// The same, with `metered` naming the metered connections the person
    /// allowed.
    async fn set_boost_allowing(
        &self,
        on: bool,
        off: Vec<String>,
        metered: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _busy = self.busy();
        allowed(conn, &header, BOOST).await?;
        self.boost(conn, on, off, metered).await?;
        let _ = Self::boost_changed(&emitter).await;
        Ok(())
    }

    #[zbus(signal)]
    async fn boost_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn remote_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn privacy_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

impl System {
    /// What both ways of asking for Boost do, after polkit has said yes.
    async fn boost(
        &self,
        conn: &Connection,
        on: bool,
        off: Vec<String>,
        metered: Vec<String>,
    ) -> Result<(), Error> {
        let invalid = |e: &str| Error::InvalidArgs(e.into());
        let choice = crate::boost::Choice {
            off: crate::boost::choice(off).map_err(invalid)?,
            metered: crate::boost::choice(metered).map_err(invalid)?,
        };
        let mut active = self.0.boost.lock().await;
        if !on {
            if let Some(active) = active.as_mut() {
                active.stop();
            }
        } else if let Some(running) = active.as_mut().filter(|a| a.on()) {
            if !running.choose(conn, choice).await {
                *active = None;
            }
        } else {
            *active = Some(boost::Active::start(conn, choice).await.map_err(failed)?);
        }
        Ok(())
    }
}

async fn there(conn: &Connection, name: &str) -> bool {
    match zbus::fdo::DBusProxy::new(conn).await {
        Ok(bus) => match name.try_into() {
            Ok(name) => bus.name_has_owner(name).await.unwrap_or(false),
            Err(_) => false,
        },
        Err(_) => false,
    }
}

/// The caller's bus name, if its program is one of `programs`.
async fn our_program(
    conn: &Connection,
    header: &Header<'_>,
    programs: &[&str],
) -> Result<String, Error> {
    let refused = || Error::AccessDenied("only for NexusOS's own programs".into());
    let sender = header.sender().ok_or_else(refused)?;
    let pid = zbus::fdo::DBusProxy::new(conn)
        .await
        .map_err(|e| failed(e.to_string()))?
        .get_connection_unix_process_id(sender.clone().into())
        .await?;
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).map_err(|_| refused())?;
    // Still on the bus, so the number was still its own when we looked.
    if !programs.iter().any(|p| exe.as_os_str() == *p) || !there(conn, sender).await {
        return Err(refused());
    }
    Ok(sender.to_string())
}

/// Close the ports `gone` names. An entry stays, without an owner, until its
/// rule is really gone; the main loop tries again.
fn forget(open: &mut Vec<(String, Port)>, gone: impl Fn(&(String, Port)) -> bool) {
    for entry in open.iter_mut() {
        if gone(entry) {
            entry.0.clear();
        }
    }
    if !closing(open) {
        return;
    }
    match firewall::load_ports(owned(open)) {
        Ok(()) => open.retain(|o| !o.0.is_empty()),
        Err(e) => eprintln!("nexus-system-helper: {e}"),
    }
}

fn closing(open: &[(String, Port)]) -> bool {
    open.iter().any(|o| o.0.is_empty())
}

fn owned(open: &[(String, Port)]) -> impl Iterator<Item = &Port> {
    open.iter().filter(|o| !o.0.is_empty()).map(|(_, p)| p)
}

/// Remove every rule of ours.
pub fn clean() -> Result<(), String> {
    lights::give_back(Path::new("/sys"), Path::new(lights::HELD));
    let ports = firewall::load_ports([]);
    let remote = firewall::load_tagged(crate::remote::TAG, "");
    let boost = boost::clean();
    firewall::remove().and(ports).and(remote).and(boost)
}

fn charge_limit(percent: u8) -> Result<(), String> {
    charge::write(Path::new("/sys"), percent)?;
    charge::save(Path::new(charge::SAVED), percent)
}

/// After a start: the limit the person chose.
pub fn restore_charge() -> Result<(), String> {
    charge::restore(Path::new("/sys"), Path::new(charge::SAVED))
}

enum Wake {
    Poke,
    Network,
    Gone(String),
    Sleep,
    Time,
}

/// Whether the rules may stay; `false` once the hotspot behind them is gone or
/// its program has stayed away, which also ends the hotspot.
async fn still_wanted(conn: &Connection, shared: &Shared) {
    let mut up = shared.up.lock().await;
    let Some(state) = up.as_ref() else { return };
    let orphaned = state.orphaned.is_some_and(|t| t.elapsed() >= ORPHAN);
    let alive = hotspot_at(conn, state.index).await.is_ok();
    if alive && !orphaned {
        return;
    }
    if orphaned && alive {
        stop_hotspot(conn, state.index).await;
    }
    if let Err(e) = firewall::remove() {
        eprintln!("nexus-system-helper: {e}");
        return;
    }
    *up = None;
}

/// End a hotspot nobody looks after any more.
async fn stop_hotspot(conn: &Connection, index: u32) {
    let Ok(name) = firewall::name_of(index) else {
        return;
    };
    let device: Option<OwnedObjectPath> = conn
        .call_method(Some(NM), NM_PATH, Some(NM), "GetDeviceByIpIface", &(&name,))
        .await
        .ok()
        .and_then(|r| r.body().deserialize().ok());
    if let Some(device) = device {
        let _ = conn
            .call_method(
                Some(NM),
                device.as_str(),
                Some("org.freedesktop.NetworkManager.Device"),
                "Disconnect",
                &(),
            )
            .await;
    }
    if name == AP_IFACE {
        let _ = firewall::remove_ap();
    }
}

async fn readable(socket: &Option<Async<OwnedFd>>, buffer: &mut [u8]) -> Wake {
    match socket {
        Some(socket) => {
            let _ = socket.read_with(|fd| netlink::receive(fd, buffer)).await;
            // Only that something happened matters.
            while netlink::receive(socket.get_ref(), buffer).is_ok() {}
            Wake::Network
        }
        None => std::future::pending().await,
    }
}

async fn run() -> zbus::Result<()> {
    let (poke, pokes) = async_channel::bounded(1);
    let shared = Arc::new(Shared {
        up: Mutex::new(None),
        ports: Mutex::new(Vec::new()),
        boost: Mutex::new(None),
        remote: Mutex::new(remote::Open::default()),
        wake: Mutex::new(()),
        busy: AtomicUsize::new(0),
        last: std::sync::Mutex::new(Instant::now()),
        poke,
    });
    let conn = Connection::system().await?;
    conn.object_server()
        .at(BUS_PATH, System(shared.clone()))
        .await?;
    // Watched before anything is served, so that nothing falls between.
    let nm = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(NM)?
        .build();
    let mut nm = dbus::signals(&conn, nm).await?;
    let names = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .build();
    let mut names = dbus::signals(&conn, names).await?;
    let sleep = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.login1")?
        .member("PrepareForSleep")?
        .build();
    let mut sleep = dbus::signals(&conn, sleep).await?;
    let radio = Nl80211::open()
        .and_then(|n| n.events())
        .ok()
        .and_then(|fd| Async::new(fd).ok());
    // RTMGRP_LINK on NETLINK_ROUTE.
    let links = netlink::socket(0, 1, true)
        .ok()
        .and_then(|fd| Async::new(fd).ok());
    conn.request_name(BUS_NAME).await?;
    let mut one = vec![0; 8192];
    let mut two = vec![0; 8192];
    loop {
        let deadline = {
            let (open, retry) = {
                let ports = shared.ports.lock().await;
                let remote = shared.remote.lock().await;
                let retry = (closing(&ports) || remote.stale).then(|| Instant::now() + RETRY);
                let open = !ports.is_empty() || !remote.who.is_empty() || remote.stale;
                (open, retry)
            };
            let up = shared.up.lock().await;
            let other = match up.as_ref() {
                Some(up) => up.orphaned.map(|t| t + ORPHAN),
                // A light taken from the kernel is kept: leaving would give it back.
                None => (!open
                    && shared.busy.load(Ordering::SeqCst) == 0
                    && !lights::holding(Path::new(lights::HELD)))
                .then(|| {
                    *shared
                        .last
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        + IDLE
                }),
            };
            let boost = shared.boost.lock().await.as_ref().map(|b| b.next);
            // While Boost has rules the service stays.
            let other = if boost.is_some() && up.is_none() {
                None
            } else {
                other
            };
            other.into_iter().chain(retry).chain(boost).min()
        };
        let time = async {
            match deadline {
                Some(at) => {
                    Timer::at(at).await;
                    Wake::Time
                }
                None => std::future::pending().await,
            }
        };
        let poked = async {
            let _ = pokes.recv().await;
            Wake::Poke
        };
        let manager = async {
            let _ = nm.next().await;
            Wake::Network
        };
        let gone = async {
            loop {
                let Some(Ok(message)) = names.next().await else {
                    return std::future::pending().await;
                };
                if let Ok((name, _, new)) = message.body().deserialize::<(String, String, String)>()
                    && new.is_empty()
                    && name.starts_with(':')
                {
                    return Wake::Gone(name);
                }
            }
        };
        let slept = async {
            let _ = sleep.next().await;
            Wake::Sleep
        };
        let wake = time
            .or(slept)
            .or(poked)
            .or(manager)
            .or(gone)
            .or(readable(&radio, &mut one))
            .or(readable(&links, &mut two))
            .await;
        match wake {
            Wake::Poke => {}
            // Nothing of Boost is carried through sleep: the lines may be
            // others when the computer wakes.
            Wake::Sleep => {
                if shared.boost.lock().await.take().is_some() {
                    if let Err(e) = boost::clean() {
                        eprintln!("nexus-system-helper: {e}");
                    }
                    if let Ok(emitter) = SignalEmitter::new(&conn, BUS_PATH) {
                        let _ = System::boost_changed(&emitter).await;
                    }
                }
            }
            Wake::Network => {
                still_wanted(&conn, &shared).await;
                let mut remote = shared.remote.lock().await;
                if !remote.who.is_empty() {
                    remote::sync(&conn, &mut remote).await;
                }
            }
            Wake::Gone(name) => {
                {
                    let mut remote = shared.remote.lock().await;
                    if remote.who.iter().any(|w| w.0 == name) {
                        remote.who.retain(|w| w.0 != name);
                        remote::sync(&conn, &mut remote).await;
                    }
                }
                forget(&mut *shared.ports.lock().await, |o| o.0 == name);
                let mut up = shared.up.lock().await;
                if let Some(up) = up.as_mut().filter(|u| u.owner == name) {
                    up.orphaned = Some(Instant::now());
                }
            }
            Wake::Time => {
                let mut active = shared.boost.lock().await;
                if let Some(state) = active.as_mut().filter(|b| b.next <= Instant::now()) {
                    let was = state.shown();
                    let stays = state.tick(&conn).await;
                    let now = stays.then(|| state.shown()).flatten();
                    if !stays {
                        *active = None;
                    }
                    if was != now
                        && let Ok(emitter) = SignalEmitter::new(&conn, BUS_PATH)
                    {
                        let _ = System::boost_changed(&emitter).await;
                    }
                }
                let boosting = active.is_some();
                drop(active);
                forget(&mut *shared.ports.lock().await, |_| false);
                {
                    let mut remote = shared.remote.lock().await;
                    if remote.stale {
                        remote::sync(&conn, &mut remote).await;
                    }
                }
                if shared.up.lock().await.is_some() {
                    still_wanted(&conn, &shared).await;
                } else if shared.busy.load(Ordering::SeqCst) == 0
                    && shared.ports.lock().await.is_empty()
                    && shared.remote.lock().await.who.is_empty()
                    && !lights::holding(Path::new(lights::HELD))
                    && !boosting
                    && shared
                        .last
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .elapsed()
                        >= IDLE
                {
                    let _ = conn.release_name(BUS_NAME).await;
                    return Ok(());
                }
            }
        }
    }
}

pub fn serve() -> Result<(), String> {
    // Whatever a service that died before this one left is stale.
    if let Err(e) = clean() {
        eprintln!("nexus-system-helper: {e}");
    }
    async_io::block_on(run()).map_err(|e| e.to_string())
}
