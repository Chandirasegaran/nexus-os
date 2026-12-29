//! NetworkManager: Wi-Fi, Ethernet, VPN, tethering and whether the internet
//! is really reached.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::{Duration, Instant},
};

use async_executor::LocalExecutor;
use serde::{Deserialize, Serialize};
use zbus::{
    Connection,
    zvariant::{ObjectPath, OwnedObjectPath, Value},
};

use crate::{
    Handle, Hub, Secret,
    dbus::{self, Objects, Props, get},
};

pub(crate) const NM: &str = "org.freedesktop.NetworkManager";
pub(crate) const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
/// How long "connecting" may last before we give up.
pub const CONNECT_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Security {
    #[default]
    Open,
    /// Encrypted without a password.
    Owe,
    Wep,
    Wpa,
    Wpa3,
    Enterprise,
}

impl Security {
    pub fn needs_password(self) -> bool {
        matches!(self, Self::Wep | Self::Wpa | Self::Wpa3)
    }

    /// From an access point's `Flags`, `WpaFlags` and `RsnFlags`.
    pub fn from_flags(flags: u32, wpa: u32, rsn: u32) -> Self {
        let keys = wpa | rsn;
        if keys & (0x200 | 0x2000) != 0 {
            Self::Enterprise
        } else if keys & 0x100 != 0 {
            Self::Wpa
        } else if keys & 0x400 != 0 {
            Self::Wpa3
        } else if keys & (0x800 | 0x1000) != 0 {
            Self::Owe
        } else if flags & 1 != 0 {
            Self::Wep
        } else {
            Self::Open
        }
    }
}

/// What an animated icon shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Link {
    /// Radio off or cable out.
    #[default]
    Off,
    Disconnected,
    Connecting,
    /// Still trying after [`CONNECT_LIMIT`]: stop the animation.
    Stalled,
    Connected,
    /// Dropped without being asked.
    Lost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Internet {
    /// NetworkManager's connectivity check is off or has not run.
    #[default]
    Unknown,
    None,
    /// A sign-in page is in the way.
    Portal,
    /// Local network only.
    Limited,
    Online,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Network {
    pub ssid: String,
    pub security: Security,
    /// 0 to 100, of the strongest access point.
    pub strength: u8,
    /// MHz of that access point.
    pub frequency: u32,
    /// The saved profile's identifier.
    pub saved: Option<String>,
    pub in_range: bool,
    pub link: Link,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Tether {
    #[default]
    Usb,
    Bluetooth,
    Mobile,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Device {
    pub name: String,
    pub link: Link,
    /// Set when this is a phone or a modem rather than a cable.
    pub tether: Option<Tether>,
    pub connection: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Vpn {
    pub uuid: String,
    pub name: String,
    pub link: Link,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct State {
    pub available: bool,
    pub has_wifi: bool,
    pub wifi_enabled: bool,
    /// Every radio NetworkManager knows is off.
    pub radios_off: bool,
    pub scanning: bool,
    pub internet: Internet,
    /// Open this in a browser to reach a portal's sign-in page.
    pub check_uri: Option<String>,
    pub wifi_device: Option<String>,
    pub wifi_link: Link,
    /// The connected or connecting network first, then by strength.
    pub networks: Vec<Network>,
    pub wired: Vec<Device>,
    pub tethers: Vec<Device>,
    pub vpns: Vec<Vpn>,
    pub boost: Boost,
}

/// Network boost (docs/network-boost.md).
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Boost {
    /// Two or more connections could be used together right now.
    pub available: bool,
    pub on: bool,
    /// The UUIDs of the connections new traffic is shared between.
    pub used: Vec<String>,
    /// The connections that are up.
    pub lines: Vec<crate::boost::Line>,
    /// Why it was last refused.
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "kebab-case")]
pub enum Failure {
    WrongPassword,
    PasswordNeeded,
    OutOfRange,
    Timeout,
    /// The network gave no address.
    NoAddress,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    Connected { name: String },
    ConnectFailed { name: String, failure: Failure },
    Lost { device: String },
    Portal { uri: Option<String> },
    Failed { what: String, message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Command {
    Scan,
    /// Join a network. `password` may be left out when saved or open.
    Connect {
        ssid: String,
        #[serde(default)]
        password: Option<Secret>,
        #[serde(default)]
        hidden: bool,
        /// Only used for hidden networks.
        #[serde(default)]
        security: Option<Security>,
    },
    /// Disconnect a device, such as `wlan0`.
    Disconnect {
        device: String,
    },
    ConnectDevice {
        device: String,
    },
    Forget {
        ssid: String,
    },
    WifiEnable {
        on: bool,
    },
    /// Airplane mode's network half: Wi-Fi and mobile radios.
    Radios {
        on: bool,
    },
    VpnUp {
        uuid: String,
    },
    VpnDown {
        uuid: String,
    },
    CheckInternet,
    /// Network boost on or off, or a new choice while on. `off` names the
    /// connections to leave out, by UUID; `metered` the metered ones to use.
    Boost {
        on: bool,
        #[serde(default)]
        off: Vec<String>,
        #[serde(default)]
        metered: Vec<String>,
    },
}

/// NetworkManager's device state and why it changed.
pub fn link_of(state: u32) -> Link {
    match state {
        40..=90 => Link::Connecting,
        100 => Link::Connected,
        30 | 110 | 120 => Link::Disconnected,
        _ => Link::Off,
    }
}

/// Why an attempt ended, from the device's new state and reason. `None` while
/// it is still going.
pub fn failure_of(state: u32, reason: u32, gave_password: bool) -> Option<Failure> {
    let password = || {
        if gave_password {
            Failure::WrongPassword
        } else {
            Failure::PasswordNeeded
        }
    };
    match (state, reason) {
        // The handshake was refused and NetworkManager now asks for a secret.
        (60, 8) => Some(password()),
        (120, 7..=11) => Some(password()),
        (120, 53) => Some(Failure::OutOfRange),
        (120, 5 | 15..=17) => Some(Failure::NoAddress),
        (120, other) => Some(Failure::Other(format!("NetworkManager reason {other}"))),
        _ => None,
    }
}

#[derive(Debug, Clone, Default)]
struct Saved {
    path: String,
    uuid: String,
    id: String,
    kind: String,
    ssid: Option<String>,
    security: Security,
}

/// What a saved profile is protected with, for networks out of range.
fn saved_security(settings: &Settings) -> Security {
    let Some(security) = settings.get("802-11-wireless-security") else {
        return Security::Open;
    };
    match get::<String>(security, "key-mgmt").as_deref() {
        Some("sae") => Security::Wpa3,
        Some("owe") => Security::Owe,
        Some("none") => Security::Wep,
        Some(k) if k.starts_with("wpa-eap") => Security::Enterprise,
        _ => Security::Wpa,
    }
}

struct Attempt {
    serial: u64,
    name: String,
    device: String,
    gave_password: bool,
    /// The profile made for this attempt, deleted if it fails.
    created: Option<String>,
    /// Older profiles of the network, deleted if it succeeds.
    replaces: Vec<String>,
}

enum Input {
    Command(Command),
    Changed,
    Device {
        path: String,
        state: u32,
        reason: u32,
    },
    ProfileChanged(String),
    AttemptTimeout(u64),
    Stalled,
    ScanDone(u64),
}

struct Service<'a, 'e> {
    conn: Connection,
    hub: Arc<Hub<State, Event>>,
    executor: &'a LocalExecutor<'e>,
    queue: async_channel::Sender<Input>,
    profiles: HashMap<String, Saved>,
    objects: Objects,
    attempt: Option<Attempt>,
    serial: u64,
    /// Device path to the link last shown and when it began connecting.
    links: HashMap<String, (Link, Instant)>,
    /// Devices the user disconnected, so it is not "lost".
    asked: Vec<String>,
    scan: Option<u64>,
    boost_note: Option<String>,
}

pub fn start() -> Handle<State, Command, Event> {
    crate::spawn("network", async |hub, commands, executor| {
        let conn = dbus::connect(true).await;
        let (queue, inputs) = async_channel::unbounded();
        let (dirty, changes) = dbus::Dirty::new();
        dbus::mark_on(
            &conn,
            executor,
            vec![
                dbus::under(NM_PATH),
                dbus::manager_at("/org/freedesktop"),
                dbus::owner_of(NM),
            ],
            &dirty,
        )
        .await;
        // The helper says when Boost has switched itself off.
        let boost = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(crate::helper::BUS_NAME)
            .and_then(|b| b.member("BoostChanged"))
            .map(|b| b.build());
        dbus::mark_on(&conn, executor, vec![boost], &dirty).await;
        if let Ok(rule) = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(DEVICE)
            .and_then(|b| b.member("StateChanged"))
            && let Ok(stream) = dbus::signals(&conn, rule.build()).await
        {
            dbus::forward(executor, stream, queue.clone(), |m| {
                let (state, _old, reason): (u32, u32, u32) = m.body().deserialize().ok()?;
                let path = m.header().path()?.to_string();
                Some(Input::Device {
                    path,
                    state,
                    reason,
                })
            });
        }
        if let Ok(rule) = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(CONNECTION)
            .and_then(|b| b.member("Updated"))
            && let Ok(stream) = dbus::signals(&conn, rule.build()).await
        {
            dbus::forward(executor, stream, queue.clone(), |m| {
                Some(Input::ProfileChanged(m.header().path()?.to_string()))
            });
        }
        forward_into(executor, commands, queue.clone(), Input::Command);
        forward_into(executor, changes, queue.clone(), |()| Input::Changed);
        let mut service = Service {
            conn,
            hub,
            executor,
            queue,
            profiles: HashMap::new(),
            objects: Objects::new(),
            attempt: None,
            serial: 0,
            links: HashMap::new(),
            asked: Vec::new(),
            scan: None,
            boost_note: None,
        };
        service.refresh().await;
        while let Ok(input) = inputs.recv().await {
            match input {
                Input::Changed => {
                    // Let a burst of signals settle before re-reading.
                    async_io::Timer::after(Duration::from_millis(80)).await;
                    service.refresh().await;
                }
                Input::Command(command) => {
                    service.command(command).await;
                    service.refresh().await;
                }
                Input::Device {
                    path,
                    state,
                    reason,
                } => {
                    service.device_changed(&path, state, reason).await;
                }
                Input::ProfileChanged(path) => {
                    service.profiles.remove(&path);
                    service.refresh().await;
                }
                Input::AttemptTimeout(serial) => {
                    if service.attempt.as_ref().is_some_and(|a| a.serial == serial) {
                        service.fail(Failure::Timeout).await;
                        service.refresh().await;
                    }
                }
                Input::Stalled => service.publish(),
                Input::ScanDone(serial) => {
                    if service.scan == Some(serial) {
                        service.scan = None;
                        service.publish();
                    }
                }
            }
        }
    })
}

pub(crate) fn forward_into<T: 'static, I: 'static>(
    executor: &LocalExecutor<'_>,
    from: async_channel::Receiver<T>,
    to: async_channel::Sender<I>,
    wrap: impl Fn(T) -> I + 'static,
) {
    executor
        .spawn(async move {
            while let Ok(item) = from.recv().await {
                if to.send(wrap(item)).await.is_err() {
                    break;
                }
            }
        })
        .detach();
}

fn ssid_of(props: &Props) -> Option<String> {
    let bytes: Vec<u8> = get(props, "Ssid")?;
    (!bytes.is_empty()).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

type Settings = HashMap<String, Props>;

fn saved_from(path: &str, settings: &Settings) -> Option<Saved> {
    let connection = settings.get("connection")?;
    Some(Saved {
        path: path.to_string(),
        security: saved_security(settings),
        uuid: get(connection, "uuid")?,
        id: get(connection, "id")?,
        kind: get(connection, "type")?,
        ssid: settings.get("802-11-wireless").and_then(|w| {
            // Access point profiles (our hotspot) are not networks to join.
            (get::<String>(w, "mode").as_deref() != Some("ap")).then(|| {
                get::<Vec<u8>>(w, "ssid").map(|b| String::from_utf8_lossy(&b).into_owned())
            })?
        }),
    })
}

impl Service<'_, '_> {
    fn device_props(&self, path: &str) -> Option<&Props> {
        self.objects
            .get(&OwnedObjectPath::try_from(path).ok()?)?
            .get(DEVICE)
    }

    fn paths_with<'s>(&'s self, interface: &'s str) -> impl Iterator<Item = (&'s str, &'s Props)> {
        self.objects
            .iter()
            .filter_map(move |(path, i)| Some((path.as_str(), i.get(interface)?)))
    }

    fn find_device(&self, name: &str) -> Option<String> {
        self.paths_with(DEVICE)
            .find(|(_, p)| get::<String>(p, "Interface").as_deref() == Some(name))
            .map(|(path, _)| path.to_string())
    }

    /// The Wi-Fi station device: the first one that is not our hotspot.
    fn wifi(&self) -> Option<(String, String)> {
        let mut all: Vec<(String, String)> = self
            .paths_with(DEVICE)
            .filter(|(_, p)| get::<u32>(p, "DeviceType") == Some(2))
            .filter_map(|(path, p)| Some((get(p, "Interface")?, path.to_string())))
            .filter(|(name, _)| name != crate::hotspot::AP_IFACE)
            .collect();
        all.sort();
        all.into_iter().next().map(|(name, path)| (path, name))
    }

    /// Access points of the Wi-Fi device: (path, ssid, security, strength, MHz).
    fn access_points(&self, device: &str) -> Vec<(String, String, Security, u8, u32)> {
        let Some(list) = OwnedObjectPath::try_from(device)
            .ok()
            .and_then(|p| self.objects.get(&p)?.get(WIRELESS))
            .and_then(|w| get::<Vec<OwnedObjectPath>>(w, "AccessPoints"))
        else {
            return Vec::new();
        };
        list.iter()
            .filter_map(|path| {
                let ap = self.objects.get(path)?.get(AP)?;
                Some((
                    path.to_string(),
                    ssid_of(ap)?,
                    Security::from_flags(
                        get(ap, "Flags")?,
                        get(ap, "WpaFlags")?,
                        get(ap, "RsnFlags")?,
                    ),
                    get(ap, "Strength")?,
                    get(ap, "Frequency")?,
                ))
            })
            .collect()
    }

    async fn refresh(&mut self) {
        match dbus::managed_objects(&self.conn, NM, "/org/freedesktop").await {
            Some(objects) => self.objects = objects,
            None => {
                self.objects.clear();
                self.profiles.clear();
                self.links.clear();
                self.hub.publish(State::default());
                return;
            }
        }
        let profiles: Vec<String> = self
            .paths_with(CONNECTION)
            .map(|(path, _)| path.to_string())
            .collect();
        self.profiles.retain(|path, _| profiles.contains(path));
        for path in profiles {
            if self.profiles.contains_key(&path) {
                continue;
            }
            let reply = self
                .conn
                .call_method(
                    Some(NM),
                    path.as_str(),
                    Some(CONNECTION),
                    "GetSettings",
                    &(),
                )
                .await;
            if let Ok(settings) = reply.and_then(|r| r.body().deserialize::<Settings>())
                && let Some(saved) = saved_from(&path, &settings)
            {
                self.profiles.insert(path, saved);
            }
        }
        self.publish();
    }

    fn profiles_for(&self, ssid: &str) -> Vec<&Saved> {
        let mut found: Vec<&Saved> = self
            .profiles
            .values()
            .filter(|s| s.ssid.as_deref() == Some(ssid))
            .collect();
        found.sort_by(|a, b| a.path.cmp(&b.path));
        found
    }

    /// The device link with "lost" and "stalled" applied.
    fn link(&mut self, path: &str, state: u32) -> Link {
        let now = Instant::now();
        let raw = link_of(state);
        let (before, since) = self.links.get(path).copied().unwrap_or((Link::Off, now));
        let asked = self.asked.iter().any(|p| p == path);
        let link = match (before, raw) {
            (Link::Connected | Link::Lost, Link::Disconnected | Link::Off) if !asked => {
                if before == Link::Connected {
                    let device = self
                        .device_props(path)
                        .and_then(|p| get(p, "Interface"))
                        .unwrap_or_default();
                    self.hub.event(Event::Lost { device });
                }
                Link::Lost
            }
            (Link::Connecting | Link::Stalled, Link::Connecting) => {
                if now.duration_since(since) >= CONNECT_LIMIT {
                    Link::Stalled
                } else {
                    Link::Connecting
                }
            }
            _ => raw,
        };
        let since = if matches!(link, Link::Connecting | Link::Stalled) {
            if matches!(before, Link::Connecting | Link::Stalled) {
                since
            } else {
                let queue = self.queue.clone();
                self.executor
                    .spawn(async move {
                        async_io::Timer::after(CONNECT_LIMIT).await;
                        let _ = queue.send(Input::Stalled).await;
                    })
                    .detach();
                now
            }
        } else {
            now
        };
        if raw == Link::Connected {
            self.asked.retain(|p| p != path);
        }
        self.links.insert(path.to_string(), (link, since));
        link
    }

    fn publish(&mut self) {
        let Some(manager) = OwnedObjectPath::try_from(NM_PATH)
            .ok()
            .and_then(|p| self.objects.get(&p)?.get(NM))
        else {
            return;
        };
        let checked = get::<bool>(manager, "ConnectivityCheckEnabled").unwrap_or(false);
        let internet = match get::<u32>(manager, "Connectivity").unwrap_or(0) {
            1 => Internet::None,
            2 => Internet::Portal,
            3 => Internet::Limited,
            4 if checked => Internet::Online,
            _ => Internet::Unknown,
        };
        let wifi_on = get::<bool>(manager, "WirelessEnabled").unwrap_or(false);
        let wwan_on = get::<bool>(manager, "WwanEnabled").unwrap_or(false);
        let has_wwan = self
            .paths_with(DEVICE)
            .any(|(_, p)| get::<u32>(p, "DeviceType") == Some(8));
        let mut state = State {
            available: true,
            wifi_enabled: wifi_on,
            radios_off: !wifi_on && !(has_wwan && wwan_on),
            internet,
            check_uri: get::<String>(manager, "ConnectivityCheckUri").filter(|u| !u.is_empty()),
            scanning: self.scan.is_some(),
            ..State::default()
        };

        let devices: Vec<(String, u32, u32, String, String, Option<String>)> = self
            .paths_with(DEVICE)
            .filter(|(_, p)| get::<bool>(p, "Managed") != Some(false))
            .filter_map(|(path, p)| {
                let active = get::<OwnedObjectPath>(p, "ActiveConnection")
                    .and_then(|a| self.objects.get(&a)?.get(ACTIVE))
                    .and_then(|a| get::<String>(a, "Id"));
                Some((
                    path.to_string(),
                    get(p, "DeviceType")?,
                    get(p, "State")?,
                    get(p, "Interface")?,
                    get(p, "Driver").unwrap_or_default(),
                    active,
                ))
            })
            .collect();
        let wifi = self.wifi();
        state.has_wifi = wifi.is_some();
        for (path, kind, nm_state, name, driver, connection) in devices {
            let tether = match (kind, driver.as_str()) {
                (1, "rndis_host" | "cdc_ether" | "cdc_ncm" | "ipheth") => Some(Tether::Usb),
                (5, _) => Some(Tether::Bluetooth),
                (8, _) => Some(Tether::Mobile),
                _ => None,
            };
            if wifi.as_ref().is_some_and(|w| w.0 == path) {
                state.wifi_link = self.link(&path, nm_state);
                state.wifi_device = Some(name);
            } else if matches!(kind, 1 | 5 | 8) {
                let device = Device {
                    name,
                    link: self.link(&path, nm_state),
                    tether: tether.clone(),
                    connection,
                };
                if tether.is_some() {
                    state.tethers.push(device);
                } else if !device.name.starts_with("veth") {
                    state.wired.push(device);
                }
            }
        }
        state.wired.sort_by(|a, b| a.name.cmp(&b.name));
        state.tethers.sort_by(|a, b| a.name.cmp(&b.name));

        let mut networks: BTreeMap<(String, Security), Network> = BTreeMap::new();
        if let Some((device, _)) = &wifi {
            let current = self
                .objects
                .get(&OwnedObjectPath::try_from(device.as_str()).unwrap_or_default())
                .and_then(|i| get::<OwnedObjectPath>(i.get(WIRELESS)?, "ActiveAccessPoint"))
                .map(|p| p.to_string());
            for (path, ssid, security, strength, frequency) in self.access_points(device) {
                let active = current.as_deref() == Some(path.as_str());
                let saved = self.profiles_for(&ssid).first().map(|s| s.uuid.clone());
                let entry = networks
                    .entry((ssid.clone(), security))
                    .or_insert_with(|| Network {
                        ssid,
                        security,
                        saved,
                        in_range: true,
                        link: Link::Disconnected,
                        ..Network::default()
                    });
                if active {
                    entry.link = state.wifi_link;
                }
                if strength >= entry.strength {
                    entry.strength = strength;
                    entry.frequency = frequency;
                }
            }
        }
        for saved in self.profiles.values() {
            if let Some(ssid) = &saved.ssid
                && !networks.keys().any(|(s, _)| s == ssid)
            {
                networks.insert(
                    (ssid.clone(), Security::Open),
                    Network {
                        ssid: ssid.clone(),
                        saved: Some(saved.uuid.clone()),
                        security: saved.security,
                        link: Link::Off,
                        ..Network::default()
                    },
                );
            }
        }
        state.networks = networks.into_values().collect();
        state.networks.sort_by(|a, b| {
            let busy =
                |n: &Network| matches!(n.link, Link::Connected | Link::Connecting | Link::Stalled);
            (busy(b), b.in_range, b.strength)
                .cmp(&(busy(a), a.in_range, a.strength))
                .then_with(|| a.ssid.cmp(&b.ssid))
        });

        for saved in self.profiles.values() {
            if !matches!(saved.kind.as_str(), "vpn" | "wireguard") {
                continue;
            }
            let link = self
                .paths_with(ACTIVE)
                .find(|(_, a)| get::<String>(a, "Uuid").as_deref() == Some(&saved.uuid))
                .map_or(Link::Disconnected, |(_, a)| match get::<u32>(a, "State") {
                    Some(1) => Link::Connecting,
                    Some(2) => Link::Connected,
                    _ => Link::Disconnected,
                });
            state.vpns.push(Vpn {
                uuid: saved.uuid.clone(),
                name: saved.id.clone(),
                link,
            });
        }
        state.vpns.sort_by(|a, b| a.name.cmp(&b.name));

        let reading = crate::boost::read(&self.objects);
        let used = std::fs::read_to_string(crate::boost::MARK);
        state.boost = Boost {
            available: reading.available(),
            on: used.is_ok(),
            used: used
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect(),
            lines: reading.lines,
            note: self.boost_note.clone(),
        };

        let portal =
            state.internet == Internet::Portal && self.hub.state().internet != Internet::Portal;
        let uri = state.check_uri.clone();
        self.hub.publish(state);
        if portal {
            self.hub.event(Event::Portal { uri });
        }
    }

    async fn device_changed(&mut self, path: &str, state: u32, reason: u32) {
        let Some(attempt) = &self.attempt else { return };
        if attempt.device != path {
            return;
        }
        if state == 100 {
            let attempt = self.attempt.take().unwrap_or_else(|| unreachable!());
            for old in &attempt.replaces {
                self.delete(old).await;
            }
            self.hub.event(Event::Connected { name: attempt.name });
            self.refresh().await;
        } else if let Some(failure) = failure_of(state, reason, attempt.gave_password) {
            self.fail(failure).await;
            self.refresh().await;
        }
    }

    async fn fail(&mut self, failure: Failure) {
        let Some(attempt) = self.attempt.take() else {
            return;
        };
        self.disconnect(&attempt.device).await;
        if let Some(created) = &attempt.created {
            self.delete(created).await;
        }
        self.hub.event(Event::ConnectFailed {
            name: attempt.name,
            failure,
        });
    }

    async fn delete(&mut self, profile: &str) {
        let _ = self
            .conn
            .call_method(Some(NM), profile, Some(CONNECTION), "Delete", &())
            .await;
        self.profiles.remove(profile);
    }

    async fn disconnect(&mut self, device: &str) {
        self.asked.push(device.to_string());
        let _ = self
            .conn
            .call_method(Some(NM), device, Some(DEVICE), "Disconnect", &())
            .await;
    }

    fn report(&self, what: &str, result: zbus::Result<zbus::Message>) -> bool {
        match result {
            Ok(_) => true,
            Err(e) => {
                self.hub.event(Event::Failed {
                    what: what.to_string(),
                    message: dbus::reason(&e),
                });
                false
            }
        }
    }

    async fn activate(
        &self,
        profile: &str,
        device: &str,
        specific: &str,
    ) -> zbus::Result<zbus::Message> {
        let path = |s| {
            ObjectPath::try_from(s).unwrap_or_else(|_| ObjectPath::from_static_str_unchecked("/"))
        };
        self.conn
            .call_method(
                Some(NM),
                NM_PATH,
                Some(NM),
                "ActivateConnection",
                &(path(profile), path(device), path(specific)),
            )
            .await
    }

    async fn command(&mut self, command: Command) {
        match command {
            Command::Scan => self.scan().await,
            Command::Boost { on, off, metered } => {
                let action = crate::helper::Action::Boost { on, off, metered };
                let asked = crate::helper::ask(&action).await;
                self.boost_note = asked.err();
            }
            Command::Connect {
                ssid,
                password,
                hidden,
                security,
            } => {
                self.connect(ssid, password, hidden, security).await;
            }
            Command::Disconnect { device } => {
                if let Some(path) = self.find_device(&device) {
                    self.disconnect(&path).await;
                }
            }
            Command::ConnectDevice { device } => {
                if let Some(path) = self.find_device(&device) {
                    self.asked.retain(|p| *p != path);
                    let result = self.activate("/", &path, "/").await;
                    self.report("connect", result);
                }
            }
            Command::Forget { ssid } => {
                let paths: Vec<String> = self
                    .profiles_for(&ssid)
                    .iter()
                    .map(|s| s.path.clone())
                    .collect();
                for path in paths {
                    self.delete(&path).await;
                }
            }
            Command::WifiEnable { on } => self.enable("WirelessEnabled", on).await,
            Command::Radios { on } => {
                self.enable("WirelessEnabled", on).await;
                self.enable("WwanEnabled", on).await;
            }
            Command::VpnUp { uuid } => {
                if let Some(path) = self.profile_by_uuid(&uuid) {
                    let result = self.activate(&path, "/", "/").await;
                    self.report("vpn", result);
                }
            }
            Command::VpnDown { uuid } => {
                let active = self
                    .paths_with(ACTIVE)
                    .find(|(_, a)| get::<String>(a, "Uuid").as_deref() == Some(&uuid))
                    .map(|(path, _)| path.to_string());
                if let Some(active) = active.and_then(|a| OwnedObjectPath::try_from(a).ok()) {
                    let result = self
                        .conn
                        .call_method(
                            Some(NM),
                            NM_PATH,
                            Some(NM),
                            "DeactivateConnection",
                            &(active,),
                        )
                        .await;
                    self.report("vpn", result);
                }
            }
            Command::CheckInternet => {
                let conn = self.conn.clone();
                // The check can take seconds; the property signals the result.
                self.executor
                    .spawn(async move {
                        let _ = conn
                            .call_method(Some(NM), NM_PATH, Some(NM), "CheckConnectivity", &())
                            .await;
                    })
                    .detach();
            }
        }
    }

    fn profile_by_uuid(&self, uuid: &str) -> Option<String> {
        self.profiles
            .values()
            .find(|s| s.uuid == uuid)
            .map(|s| s.path.clone())
    }

    async fn enable(&mut self, property: &str, on: bool) {
        if !on {
            // Radios going off is not a lost connection.
            self.asked.extend(self.links.keys().cloned());
        }
        if let Err(e) = dbus::set(&self.conn, NM, NM_PATH, NM, property, Value::from(on)).await {
            self.hub.event(Event::Failed {
                what: "radio".into(),
                message: dbus::reason(&e),
            });
        }
    }

    async fn scan(&mut self) {
        let Some((device, _)) = self.wifi() else {
            return;
        };
        let options: HashMap<&str, Value<'_>> = HashMap::new();
        let result = self
            .conn
            .call_method(
                Some(NM),
                device.as_str(),
                Some(WIRELESS),
                "RequestScan",
                &(options,),
            )
            .await;
        // NetworkManager refuses a scan right after another; that is fine.
        if result.is_ok() {
            self.serial += 1;
            let serial = self.serial;
            self.scan = Some(serial);
            let queue = self.queue.clone();
            self.executor
                .spawn(async move {
                    async_io::Timer::after(Duration::from_secs(8)).await;
                    let _ = queue.send(Input::ScanDone(serial)).await;
                })
                .detach();
        }
    }

    async fn connect(
        &mut self,
        ssid: String,
        password: Option<Secret>,
        hidden: bool,
        security: Option<Security>,
    ) {
        let Some((device, _)) = self.wifi() else {
            self.hub.event(Event::Failed {
                what: "connect".into(),
                message: "no Wi-Fi device".into(),
            });
            return;
        };
        if self.attempt.is_some() {
            self.fail(Failure::Other("another connection was asked for".into()))
                .await;
        }
        let ap = self
            .access_points(&device)
            .into_iter()
            .filter(|a| a.1 == ssid)
            .max_by_key(|a| a.3);
        let saved: Vec<String> = self
            .profiles_for(&ssid)
            .iter()
            .map(|s| s.path.clone())
            .collect();
        let fail = |hub: &Hub<State, Event>, failure| {
            hub.event(Event::ConnectFailed {
                name: ssid.clone(),
                failure,
            });
        };
        if ap.is_none() && !hidden {
            fail(&self.hub, Failure::OutOfRange);
            return;
        }
        let security = ap
            .as_ref()
            .map(|a| a.2)
            .or(security)
            .unwrap_or(if password.is_some() {
                Security::Wpa
            } else {
                Security::Open
            });
        if password.is_none() && saved.is_empty() && security.needs_password() {
            fail(&self.hub, Failure::PasswordNeeded);
            return;
        }
        if security == Security::Enterprise && saved.is_empty() {
            fail(
                &self.hub,
                Failure::Other("enterprise networks need their settings first".into()),
            );
            return;
        }
        self.asked.retain(|p| *p != device);
        let specific = ap.as_ref().map_or("/", |a| a.0.as_str()).to_string();
        let mut created = None;
        let mut replaces = Vec::new();
        let result = if let (None, Some(profile)) = (&password, saved.first()) {
            self.activate(profile, &device, &specific).await
        } else {
            replaces = saved;
            let mut settings: HashMap<&str, HashMap<&str, Value<'_>>> = HashMap::new();
            settings.insert(
                "connection",
                HashMap::from([("id", Value::from(ssid.as_str()))]),
            );
            let mut wireless = HashMap::from([("ssid", Value::from(ssid.as_bytes().to_vec()))]);
            if hidden {
                wireless.insert("hidden", Value::from(true));
            }
            settings.insert("802-11-wireless", wireless);
            if let Some(password) = &password {
                let (mgmt, key) = match security {
                    Security::Wpa3 => ("sae", "psk"),
                    Security::Wep => ("none", "wep-key0"),
                    _ => ("wpa-psk", "psk"),
                };
                settings.insert(
                    "802-11-wireless-security",
                    HashMap::from([
                        ("key-mgmt", Value::from(mgmt)),
                        (key, Value::from(password.0.as_str())),
                    ]),
                );
            } else if security == Security::Owe {
                settings.insert(
                    "802-11-wireless-security",
                    HashMap::from([("key-mgmt", Value::from("owe"))]),
                );
            }
            let path = |s: &str| OwnedObjectPath::try_from(s).unwrap_or_default();
            let result = self
                .conn
                .call_method(
                    Some(NM),
                    NM_PATH,
                    Some(NM),
                    "AddAndActivateConnection",
                    &(settings, path(&device), path(&specific)),
                )
                .await;
            if let Ok(reply) = &result
                && let Ok((profile, _)) = reply
                    .body()
                    .deserialize::<(OwnedObjectPath, OwnedObjectPath)>()
            {
                created = Some(profile.to_string());
            }
            result
        };
        match result {
            Ok(_) => {
                self.serial += 1;
                let serial = self.serial;
                self.attempt = Some(Attempt {
                    serial,
                    name: ssid,
                    device,
                    gave_password: password.is_some(),
                    created,
                    replaces,
                });
                let queue = self.queue.clone();
                self.executor
                    .spawn(async move {
                        async_io::Timer::after(CONNECT_LIMIT).await;
                        let _ = queue.send(Input::AttemptTimeout(serial)).await;
                    })
                    .detach();
            }
            // NetworkManager refuses a password of the wrong shape at once.
            Err(e) => {
                let message = dbus::reason(&e);
                let failure = if message.contains("psk") || message.contains("wep-key") {
                    Failure::WrongPassword
                } else {
                    Failure::Other(message)
                };
                fail(&self.hub, failure);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_from_access_point_flags() {
        assert_eq!(Security::from_flags(0, 0, 0), Security::Open);
        assert_eq!(Security::from_flags(1, 0, 0), Security::Wep);
        assert_eq!(Security::from_flags(1, 0, 0x188), Security::Wpa);
        assert_eq!(Security::from_flags(1, 0, 0x400), Security::Wpa3);
        // A mixed WPA2/WPA3 network joins as WPA2.
        assert_eq!(Security::from_flags(1, 0, 0x500), Security::Wpa);
        assert_eq!(Security::from_flags(1, 0, 0x200), Security::Enterprise);
        assert_eq!(Security::from_flags(0, 0, 0x800), Security::Owe);
    }

    #[test]
    fn wrong_password_is_told_apart_from_out_of_range() {
        assert_eq!(failure_of(60, 8, true), Some(Failure::WrongPassword));
        assert_eq!(failure_of(120, 7, true), Some(Failure::WrongPassword));
        assert_eq!(failure_of(120, 7, false), Some(Failure::PasswordNeeded));
        assert_eq!(failure_of(120, 53, true), Some(Failure::OutOfRange));
        assert_eq!(failure_of(120, 17, true), Some(Failure::NoAddress));
        assert_eq!(failure_of(50, 0, true), None);
        assert_eq!(failure_of(60, 0, true), None);
    }

    #[test]
    fn device_states_map_to_icon_states() {
        assert_eq!(link_of(20), Link::Off);
        assert_eq!(link_of(30), Link::Disconnected);
        assert_eq!(link_of(70), Link::Connecting);
        assert_eq!(link_of(100), Link::Connected);
    }
}
