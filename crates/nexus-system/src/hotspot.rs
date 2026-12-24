//! Share the internet over Wi-Fi, also while Wi-Fi itself is connected: a
//! virtual access point on the same channel, run by NetworkManager.

use std::os::unix::fs::PermissionsExt;
use std::{
    collections::{BTreeMap, HashMap},
    os::fd::OwnedFd,
    time::{Duration, Instant},
};

use async_io::{Async, Timer};
use futures_lite::{FutureExt, StreamExt};
use serde::{Deserialize, Serialize};
use zbus::{
    Connection, MatchRule, MessageStream,
    message::Type,
    zvariant::{OwnedObjectPath, Value},
};

use crate::{
    Handle, Secret,
    dbus::{self, get},
    helper::{self, Action, PROFILE, format_mac, parse_mac},
    netlink::{self, Nl80211, station_and_ap},
    network::{NM, NM_PATH},
};

pub use crate::helper::AP_IFACE;

const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
/// How long the Wi-Fi may be gone before the hotspot gets out of its way.
const BLIP: Duration = Duration::from_secs(8);
const LOGIN: &str = "org.freedesktop.login1";
/// How often the data counters are read while somebody is joined.
const TICK: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Protection {
    #[default]
    Wpa2,
    Wpa3,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Settings {
    pub ssid: String,
    pub password: Secret,
    #[serde(default)]
    pub protection: Protection,
    /// Share only what leaves through this interface; `None` shares whatever
    /// this computer uses for the internet.
    #[serde(default)]
    pub upstream: Option<String>,
    /// Let joined devices reach this computer's own services.
    #[serde(default)]
    pub allow_local: bool,
    /// Do not announce the name; devices have to be told it.
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub limit_mb: Option<u64>,
    /// Turn off after this long with nobody joined.
    #[serde(default)]
    pub auto_off_minutes: Option<u32>,
}

impl Settings {
    pub fn problem(&self) -> Option<&'static str> {
        if !(1..=32).contains(&self.ssid.len()) {
            Some("the name needs 1 to 32 characters")
        } else if !(8..=63).contains(&self.password.0.len()) {
            Some("the password needs 8 to 63 characters")
        } else if self
            .upstream
            .as_deref()
            .is_some_and(|u| !helper::interface_name(u))
        {
            Some("that is not an interface")
        } else {
            None
        }
    }

    /// The text a phone's camera understands in a QR code.
    /// What a phone's camera reads to join.
    pub fn qr_text(&self) -> String {
        let escape = |s: &str| {
            let mut out = String::new();
            for c in s.chars() {
                if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                    out.push('\\');
                }
                out.push(c);
            }
            out
        };
        let kind = match self.protection {
            Protection::Wpa2 => "WPA",
            Protection::Wpa3 => "SAE",
        };
        format!(
            "WIFI:T:{kind};S:{};P:{};{};",
            escape(&self.ssid),
            escape(&self.password.0),
            if self.hidden { "H:true;" } else { "" }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Capability {
    #[default]
    Unknown,
    NoWifi,
    /// Can share while connected, on this many channels at once.
    Concurrent {
        channels: u32,
    },
    /// Can be a hotspot only while Wi-Fi is not connected.
    OneAtATime,
    /// A second Wi-Fi card can host while the first stays connected.
    SecondCard,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct ClientInfo {
    pub mac: String,
    pub ip: Option<String>,
    pub name: Option<String>,
    /// Bytes the device received and sent.
    pub received: u64,
    pub sent: u64,
    pub joined: bool,
    pub blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct State {
    pub available: bool,
    pub capability: Capability,
    pub starting: bool,
    pub on: bool,
    pub ssid: String,
    pub password: Secret,
    pub protection: Protection,
    /// For the QR code; holds the password.
    pub qr: Secret,
    pub channel: Option<u32>,
    pub frequency: Option<u32>,
    /// One radio does both jobs, so speed is about half.
    pub shares_radio: bool,
    /// There is an internet connection to share.
    pub online: bool,
    pub clients: Vec<ClientInfo>,
    pub used_bytes: u64,
    pub limit_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    Refused {
        reason: String,
        alternatives: Vec<String>,
    },
    Failed {
        message: String,
    },
    /// The connected network changed channel and the hotspot followed.
    Moved {
        channel: u32,
    },
    LimitReached,
    AutoOff,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Command {
    Start(Settings),
    Stop,
    Block {
        mac: String,
    },
    Unblock {
        mac: String,
    },
    /// Ask the chip again, for example when the panel opens.
    Refresh,
}

/// What is running, in the session's runtime directory (holds the password).
fn saved_file() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("nexus/hotspot.json"))
}

#[derive(Serialize, Deserialize)]
struct Saved {
    settings: Settings,
    blocked: Vec<[u8; 6]>,
    /// Bytes counted so far, so that a restart does not reset the data limit.
    #[serde(default)]
    used: u64,
}

/// Channel number and NetworkManager's band name for a frequency.
pub fn channel_of(mhz: u32) -> Option<(u32, &'static str)> {
    match mhz {
        2412..=2472 => Some(((mhz - 2407) / 5, "bg")),
        2484 => Some((14, "bg")),
        5160..=5885 => Some(((mhz - 5000) / 5, "a")),
        _ => None,
    }
}

/// One Wi-Fi station interface as the planner sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Radio {
    pub name: String,
    pub wiphy: u32,
    /// The channel of the network it is connected to.
    pub connected: Option<u32>,
    pub ap: bool,
    pub concurrent: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// A virtual interface beside `parent`, on its channel.
    Virtual { parent: String, frequency: u32 },
    /// Turn `device` itself into the access point.
    Direct { device: String },
    Refuse {
        reason: String,
        alternatives: Vec<String>,
    },
}

pub fn capability(radios: &[Radio]) -> Capability {
    let Some(first) = radios
        .iter()
        .find(|r| r.connected.is_some())
        .or(radios.first())
    else {
        return Capability::NoWifi;
    };
    if radios.iter().any(|r| r.wiphy != first.wiphy && r.ap) {
        Capability::SecondCard
    } else if let (true, Some(channels)) = (first.ap, first.concurrent) {
        Capability::Concurrent { channels }
    } else if first.ap {
        Capability::OneAtATime
    } else {
        Capability::Unsupported
    }
}

/// Where to put the hotspot. `other_upstream` says the user chose to share
/// something that is not this Wi-Fi.
pub fn plan(radios: &[Radio], other_upstream: bool) -> Plan {
    let refuse = |reason: &str, alternatives: &[&str]| Plan::Refuse {
        reason: reason.into(),
        alternatives: alternatives.iter().map(|s| s.to_string()).collect(),
    };
    if radios.is_empty() {
        return refuse(
            "This computer has no Wi-Fi.",
            &["Plug in a USB Wi-Fi stick."],
        );
    }
    let primary = radios.iter().find(|r| r.connected.is_some());
    let Some(primary) = primary else {
        return match radios.iter().find(|r| r.ap) {
            Some(r) => Plan::Direct {
                device: r.name.clone(),
            },
            None => refuse(
                "This Wi-Fi card cannot make a hotspot.",
                &["Use a USB Wi-Fi stick that can."],
            ),
        };
    };
    if let Some(second) = radios.iter().find(|r| r.wiphy != primary.wiphy && r.ap) {
        return Plan::Direct {
            device: second.name.clone(),
        };
    }
    if primary.ap && primary.concurrent.is_some() {
        let frequency = primary.connected.unwrap_or(0);
        return if channel_of(frequency).is_some() {
            Plan::Virtual {
                parent: primary.name.clone(),
                frequency,
            }
        } else {
            refuse(
                "The network is on a channel a hotspot cannot share (6 GHz).",
                &[
                    "Connect to the 2.4 or 5 GHz network instead.",
                    "Share Ethernet or phone tethering.",
                ],
            )
        };
    }
    if primary.ap && other_upstream {
        return Plan::Direct {
            device: primary.name.clone(),
        };
    }
    refuse(
        if primary.ap {
            "This Wi-Fi card cannot stay connected and be a hotspot at once."
        } else {
            "This Wi-Fi card cannot make a hotspot."
        },
        &[
            "Share Ethernet or phone tethering instead.",
            "Use a USB Wi-Fi stick as a second card.",
        ],
    )
}

pub fn radios(nl: &Nl80211) -> Vec<Radio> {
    let mut all = nl.interfaces().unwrap_or_default();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all.into_iter()
        .filter(|i| i.kind == netlink::IFTYPE_STATION && i.name != AP_IFACE)
        .map(|i| {
            let wiphy = nl.wiphy(i.wiphy).unwrap_or_default();
            Radio {
                name: i.name,
                wiphy: i.wiphy,
                connected: i.frequency,
                ap: wiphy.ap,
                concurrent: station_and_ap(&wiphy.combinations),
            }
        })
        .collect()
}

#[derive(Debug, Default)]
struct Counter {
    last: (u64, u64),
    total: (u64, u64),
}

impl Counter {
    fn add(&mut self, received: u64, sent: u64) {
        // A device that left and came back starts its counters again.
        let step = |now: u64, last: u64| if now >= last { now - last } else { now };
        self.total.0 += step(received, self.last.0);
        self.total.1 += step(sent, self.last.1);
        self.last = (received, sent);
    }
}

struct Running {
    settings: Settings,
    iface: String,
    /// Set for a virtual interface: the station whose channel we follow.
    parent: Option<String>,
    frequency: Option<u32>,
    active: OwnedObjectPath,
    counters: BTreeMap<[u8; 6], Counter>,
    joined: Vec<[u8; 6]>,
    empty_since: Instant,
    /// Bytes counted before this program took the hotspot over.
    used_before: u64,
    /// The last internet connection seen.
    online: bool,
    /// Since when the station we share the radio with has had no channel.
    lost: Option<Instant>,
    /// Holds back sleep until the hotspot is off.
    _awake: Option<zbus::zvariant::OwnedFd>,
}

impl Running {
    fn used(&self) -> u64 {
        self.used_before
            + self
                .counters
                .values()
                .map(|c| c.total.0 + c.total.1)
                .sum::<u64>()
    }
}

/// The hotspot to turn on again, after sleep or when the Wi-Fi moved.
struct Resume {
    settings: Settings,
    /// Wait for Wi-Fi to be connected again first.
    was_connected: bool,
    /// Try at this time at the latest; `None` while still asleep.
    at: Option<Instant>,
    tries: u8,
    /// Where it was, if the Wi-Fi does not come back: (station, channel's
    /// frequency).
    before: Option<(String, u32)>,
}

struct Service {
    /// NetworkManager is running.
    manager: bool,
    conn: Connection,
    hub: std::sync::Arc<crate::Hub<State, Event>>,
    nl: Option<Nl80211>,
    running: Option<Running>,
    blocked: Vec<[u8; 6]>,
    resume: Option<Resume>,
}

enum Input {
    Manager,
    Command(Command),
    Radio,
    Network,
    Tick,
    /// The computer is about to sleep (`true`) or has woken.
    Sleep(bool),
    Closed,
}

pub fn start() -> Handle<State, Command, Event> {
    crate::spawn("hotspot", async |hub, commands, executor| {
        let conn = dbus::connect(true).await;
        let nl = Nl80211::open().ok();
        let events: Option<Async<OwnedFd>> = nl
            .as_ref()
            .and_then(|n| n.events().ok())
            .and_then(|fd| Async::new(fd).ok());
        let (dirty, changes) = dbus::Dirty::new();
        dbus::mark_on(
            &conn,
            executor,
            vec![dbus::under(NM_PATH), dbus::owner_of(NM)],
            &dirty,
        )
        .await;
        // NetworkManager appearing and going matters with the hotspot off too.
        let (owner, owners) = dbus::Dirty::new();
        dbus::mark_on(&conn, executor, vec![dbus::owner_of(NM)], &owner).await;
        // logind tells before sleeping and after waking.
        let mut sleep = match MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(LOGIN)
            .and_then(|r| r.interface("org.freedesktop.login1.Manager"))
            .and_then(|r| r.member("PrepareForSleep"))
            .map(|r| r.build())
        {
            Ok(rule) => dbus::signals(&conn, rule).await.ok(),
            Err(_) => None,
        };
        let manager = running_on(&conn).await;
        let mut service = Service {
            manager,
            conn,
            hub,
            nl,
            running: None,
            blocked: Vec::new(),
            resume: None,
        };
        if service.manager {
            service.adopt().await;
        }
        service.publish(false);
        let mut buffer = vec![0; 8192];
        loop {
            let command = async { commands.recv().await.map_or(Input::Closed, Input::Command) };
            // Only while the hotspot is on: a weak signal alone makes the
            // chip report a lost beacon every second.
            let watching = service.running.is_some() || service.resume.is_some();
            let radio = async {
                match &events {
                    Some(fd) if watching => {
                        let _ = fd.read_with(|fd| netlink::receive(fd, &mut buffer)).await;
                        // What piled up meanwhile is one piece of news.
                        while netlink::receive(fd.get_ref(), &mut buffer).is_ok() {}
                        Input::Radio
                    }
                    _ => std::future::pending().await,
                }
            };
            // Only listened to while the hotspot is on.
            let network = async {
                if service.running.is_some() || service.resume.is_some() {
                    let _ = changes.recv().await;
                    Input::Network
                } else {
                    std::future::pending().await
                }
            };
            let tick = async {
                match service.next_tick() {
                    Some(at) => {
                        Timer::at(at).await;
                        Input::Tick
                    }
                    None => std::future::pending().await,
                }
            };
            let manager = async {
                let _ = owners.recv().await;
                Input::Manager
            };
            let slept = async {
                let Some(stream) = &mut sleep else {
                    return std::future::pending().await;
                };
                match stream.next().await {
                    Some(Ok(m)) => m.body().deserialize().map_or(Input::Radio, Input::Sleep),
                    _ => std::future::pending().await,
                }
            };
            match slept
                .or(command)
                .or(radio)
                .or(manager)
                .or(network)
                .or(tick)
                .await
            {
                Input::Command(c) => service.command(c).await,
                Input::Radio => {
                    service.follow().await;
                    service.count().await;
                }
                Input::Network => service.check().await,
                Input::Manager => {
                    service.manager = running_on(&service.conn).await;
                    if service.running.is_some() {
                        service.check().await;
                    }
                    service.publish(false);
                }
                Input::Tick => {
                    service.follow().await;
                    service.count().await;
                }
                Input::Sleep(true) => service.suspend().await,
                Input::Sleep(false) => service.wake(),
                Input::Closed => break,
            }
            service.resume_if_ready().await;
        }
    })
}

/// Whether NetworkManager is there to run a hotspot.
async fn running_on(conn: &zbus::Connection) -> bool {
    let reply = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(NM,),
        )
        .await;
    reply.is_ok_and(|r| r.body().deserialize().unwrap_or(false))
}

/// The neighbour table's address for a hardware address.
pub fn address_in(arp: &str, mac: [u8; 6], iface: &str) -> Option<String> {
    let mac = format_mac(mac);
    arp.lines().skip(1).find_map(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        (f.len() >= 6 && f[3].eq_ignore_ascii_case(&mac) && f[5] == iface).then(|| f[0].to_string())
    })
}

/// The name a device gave when it asked for an address.
pub fn name_in(leases: &str, mac: [u8; 6]) -> Option<String> {
    let mac = format_mac(mac);
    leases.lines().find_map(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        (f.len() >= 4 && f[1].eq_ignore_ascii_case(&mac) && f[3] != "*").then(|| f[3].to_string())
    })
}

async fn within<T>(limit: Duration, work: impl Future<Output = Option<T>>) -> Option<T> {
    work.or(async {
        Timer::after(limit).await;
        None
    })
    .await
}

impl Service {
    fn next_tick(&self) -> Option<Instant> {
        if let Some(at) = self.resume.as_ref().and_then(|r| r.at) {
            return Some(at);
        }
        let running = self.running.as_ref()?;
        if let Some(lost) = running.lost {
            return Some(lost + BLIP);
        }
        if !running.joined.is_empty() {
            return Some(Instant::now() + TICK);
        }
        let minutes = running.settings.auto_off_minutes.filter(|m| *m > 0)?;
        Some(running.empty_since + Duration::from_secs(u64::from(minutes) * 60))
    }

    fn publish(&mut self, starting: bool) {
        let radios = self.nl.as_ref().map(radios).unwrap_or_default();
        let mut state = State {
            available: self.nl.is_some() && self.manager,
            capability: capability(&radios),
            starting: starting || self.resume.as_ref().is_some_and(|r| r.at.is_some()),
            ..State::default()
        };
        if let Some(r) = &self.running {
            state.on = true;
            state.ssid = r.settings.ssid.clone();
            state.password = r.settings.password.clone();
            state.protection = r.settings.protection;
            state.qr = Secret(r.settings.qr_text());
            state.frequency = r.frequency;
            state.channel = r.frequency.and_then(channel_of).map(|c| c.0);
            state.shares_radio = r.parent.is_some();
            state.online = r.online;
            state.used_bytes = r.used_before;
            state.limit_bytes = r.settings.limit_mb.map(|m| m * 1_000_000);
            let arp = std::fs::read_to_string("/proc/net/arp").unwrap_or_default();
            let leases = std::fs::read_to_string(format!(
                "/var/lib/NetworkManager/dnsmasq-{}.leases",
                r.iface
            ))
            .unwrap_or_default();
            let mut all: Vec<[u8; 6]> = r.counters.keys().copied().collect();
            all.extend(self.blocked.iter().filter(|m| !r.counters.contains_key(*m)));
            for mac in all {
                let (received, sent) = r.counters.get(&mac).map_or((0, 0), |c| c.total);
                state.used_bytes += received + sent;
                state.clients.push(ClientInfo {
                    mac: format_mac(mac),
                    ip: address_in(&arp, mac, &r.iface),
                    name: name_in(&leases, mac),
                    received,
                    sent,
                    joined: r.joined.contains(&mac),
                    blocked: self.blocked.contains(&mac),
                });
            }
        }
        self.hub.publish(state);
    }

    fn failed(&self, message: impl Into<String>) {
        self.hub.event(Event::Failed {
            message: message.into(),
        });
    }

    async fn command(&mut self, command: Command) {
        match command {
            Command::Start(settings) => {
                self.resume = None;
                if let Some(problem) = settings.problem() {
                    self.failed(problem);
                    return;
                }
                if self.running.is_some() {
                    self.stop().await;
                }
                self.publish(true);
                if let Err(e) = self.begin(settings, None).await {
                    self.failed(e);
                    self.cleanup().await;
                }
            }
            Command::Stop => {
                self.resume = None;
                self.stop().await;
            }
            Command::Block { mac } => self.block(&mac, true).await,
            Command::Unblock { mac } => self.block(&mac, false).await,
            // The panel opens: the chip is asked again by `publish`.
            Command::Refresh => {}
        }
        self.publish(false);
    }

    async fn block(&mut self, mac: &str, on: bool) {
        let Some(mac) = parse_mac(&mac.to_ascii_lowercase()) else {
            self.failed("that is not a device address");
            return;
        };
        if self.running.is_none() {
            return;
        }
        let action = if on {
            Action::Block { mac }
        } else {
            Action::Unblock { mac }
        };
        match helper::ask(&action).await {
            Ok(()) => {
                self.blocked.retain(|m| *m != mac);
                if on {
                    self.blocked.push(mac);
                }
                if let Some(r) = &self.running {
                    self.remember(&r.settings);
                }
            }
            Err(e) => self.failed(e),
        }
    }

    /// `before` puts it beside that station on that frequency although the
    /// station is not connected.
    async fn begin(
        &mut self,
        settings: Settings,
        before: Option<(String, u32)>,
    ) -> Result<(), String> {
        if self.wifi_off().await {
            return Err("Wi-Fi is off (aeroplane mode?). Switch it on first.".into());
        }
        let nl = self.nl.as_ref().ok_or("no Wi-Fi support in this kernel")?;
        let radios = radios(nl);
        let other = settings
            .upstream
            .as_ref()
            .is_some_and(|u| !radios.iter().any(|r| r.name == *u));
        let planned = match before {
            Some((parent, frequency)) if radios.iter().all(|r| r.connected.is_none()) => {
                Plan::Virtual { parent, frequency }
            }
            _ => plan(&radios, other),
        };
        let (iface, parent, frequency) = match planned {
            Plan::Refuse {
                reason,
                alternatives,
            } => {
                self.hub.event(Event::Refused {
                    reason: reason.clone(),
                    alternatives,
                });
                return Err(reason);
            }
            Plan::Direct { device } => (device, None, None),
            Plan::Virtual { parent, frequency } => {
                helper::ask(&Action::ApAdd {
                    parent: parent.clone(),
                })
                .await?;
                (AP_IFACE.to_string(), Some(parent), Some(frequency))
            }
        };
        // The helper only opens a running access point. Until then the system
        // firewall keeps early joiners out.
        let active = self.activate(&settings, &iface, frequency).await?;
        self.remember(&settings);
        if let Err(e) = self.shield(&settings, &iface).await {
            let _ = self.deactivate(&active).await;
            return Err(e);
        }
        self.running = Some(Running {
            settings,
            iface,
            parent,
            frequency,
            active,
            counters: BTreeMap::new(),
            joined: Vec::new(),
            empty_since: Instant::now(),
            used_before: 0,
            online: false,
            lost: None,
            _awake: None,
        });
        self.settle().await;
        if let Some(r) = &mut self.running
            && r.frequency.is_none()
        {
            r.frequency = self
                .nl
                .as_ref()
                .and_then(|n| n.interface(&r.iface)?.frequency);
        }
        Ok(())
    }

    /// Load the firewall rules for the running access point, and the blocks.
    async fn shield(&self, settings: &Settings, iface: &str) -> Result<(), String> {
        helper::ask(&Action::FirewallUp {
            iface: iface.to_string(),
            allow_local: settings.allow_local,
            upstream: settings.upstream.clone(),
        })
        .await?;
        for mac in self.blocked.clone() {
            let _ = helper::ask(&Action::Block { mac }).await;
        }
        Ok(())
    }

    /// Note what is being shared, for the next start of the shell.
    fn remember(&self, settings: &Settings) {
        let Some(file) = saved_file() else { return };
        let saved = Saved {
            settings: settings.clone(),
            blocked: self.blocked.clone(),
            used: self.running.as_ref().map_or(0, Running::used),
        };
        let written = serde_json::to_string(&saved)
            .map_err(std::io::Error::other)
            .and_then(|text| crate::save(&file, &text))
            .and_then(|()| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)));
        if let Err(e) = written {
            eprintln!("nexus-system: cannot remember the hotspot: {e}");
        }
    }

    /// Take over a hotspot that kept running while this program restarted.
    async fn adopt(&mut self) {
        let saved: Option<Saved> = saved_file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str(&t).ok());
        let found = self.our_active_connection().await;
        let (Some(saved), Some((active, iface))) = (saved, found.clone()) else {
            // One we cannot describe is stopped; leftovers are removed.
            if let Some((active, _)) = found {
                let _ = self.deactivate(&active).await;
            }
            self.cleanup().await;
            return;
        };
        let interfaces = self
            .nl
            .as_ref()
            .and_then(|n| n.interfaces().ok())
            .unwrap_or_default();
        let ours = interfaces.iter().find(|i| i.name == iface);
        let parent = ours.filter(|_| iface == AP_IFACE).and_then(|ap| {
            interfaces
                .iter()
                .find(|i| i.wiphy == ap.wiphy && i.kind == netlink::IFTYPE_STATION)
                .map(|i| i.name.clone())
        });
        let frequency = ours.and_then(|i| i.frequency);
        self.blocked = saved.blocked;
        if let Err(e) = self.shield(&saved.settings, &iface).await {
            self.failed(e);
            let _ = self.deactivate(&active).await;
            self.cleanup().await;
            return;
        }
        self.running = Some(Running {
            settings: saved.settings,
            iface,
            parent,
            frequency,
            active,
            counters: BTreeMap::new(),
            joined: Vec::new(),
            empty_since: Instant::now(),
            used_before: saved.used,
            online: false,
            lost: None,
            _awake: None,
        });
        self.settle().await;
        self.count().await;
    }

    /// NetworkManager's active connection of our profile, and its interface.
    async fn our_active_connection(&self) -> Option<(OwnedObjectPath, String)> {
        let manager = dbus::get_all(&self.conn, NM, NM_PATH, NM).await?;
        for active in get::<Vec<OwnedObjectPath>>(&manager, "ActiveConnections")? {
            let interface = "org.freedesktop.NetworkManager.Connection.Active";
            let Some(props) = dbus::get_all(&self.conn, NM, active.as_str(), interface).await
            else {
                continue;
            };
            if get::<String>(&props, "Id").as_deref() != Some(PROFILE) {
                continue;
            }
            let device = get::<Vec<OwnedObjectPath>>(&props, "Devices")?
                .into_iter()
                .next()?;
            let props = dbus::get_all(&self.conn, NM, device.as_str(), DEVICE).await?;
            return Some((active, get::<String>(&props, "Interface")?));
        }
        None
    }

    /// NetworkManager's object for `iface`, once it is ready to be used.
    async fn device(&self, iface: &str, signals: &mut MessageStream) -> Option<OwnedObjectPath> {
        within(Duration::from_secs(15), async {
            loop {
                let path = self
                    .conn
                    .call_method(Some(NM), NM_PATH, Some(NM), "GetDeviceByIpIface", &(iface,))
                    .await
                    .ok()
                    .and_then(|r| r.body().deserialize::<OwnedObjectPath>().ok());
                if let Some(path) = path {
                    let props = dbus::get_all(&self.conn, NM, path.as_str(), DEVICE).await?;
                    if get::<u32>(&props, "State").is_some_and(|s| s >= 30) {
                        return Some(path);
                    }
                    if get::<bool>(&props, "Managed") == Some(false) {
                        let _ = dbus::set(
                            &self.conn,
                            NM,
                            path.as_str(),
                            DEVICE,
                            "Managed",
                            true.into(),
                        )
                        .await;
                    }
                }
                signals.next().await?.ok()?;
            }
        })
        .await
    }

    async fn activate(
        &self,
        settings: &Settings,
        iface: &str,
        frequency: Option<u32>,
    ) -> Result<OwnedObjectPath, String> {
        let text = |e: zbus::Error| dbus::reason(&e);
        let rule = dbus::under(NM_PATH).map_err(text)?;
        let mut signals = dbus::signals(&self.conn, rule).await.map_err(text)?;
        let device = self
            .device(iface, &mut signals)
            .await
            .ok_or_else(|| format!("NetworkManager did not take {iface}"))?;
        // Never let a saved network connect on the hotspot's interface.
        if iface == AP_IFACE {
            let _ = dbus::set(
                &self.conn,
                NM,
                device.as_str(),
                DEVICE,
                "Autoconnect",
                false.into(),
            )
            .await;
        }
        let mut wireless = HashMap::from([
            ("ssid", Value::from(settings.ssid.as_bytes().to_vec())),
            ("mode", Value::from("ap")),
            // The D-Bus name of this property; "cloned-mac-address" wants bytes there.
            ("assigned-mac-address", Value::from("preserve")),
            ("hidden", Value::from(settings.hidden)),
        ]);
        if let Some((channel, band)) = frequency.and_then(channel_of) {
            wireless.insert("band", Value::from(band));
            wireless.insert("channel", Value::from(channel));
        }
        let mgmt = match settings.protection {
            Protection::Wpa2 => "wpa-psk",
            Protection::Wpa3 => "sae",
        };
        let security = HashMap::from([
            ("key-mgmt", Value::from(mgmt)),
            ("psk", Value::from(settings.password.0.as_str())),
            ("proto", Value::from(vec!["rsn"])),
            ("pairwise", Value::from(vec!["ccmp"])),
            ("group", Value::from(vec!["ccmp"])),
        ]);
        let profile: HashMap<&str, HashMap<&str, Value<'_>>> = HashMap::from([
            (
                "connection",
                HashMap::from([
                    ("id", Value::from(PROFILE)),
                    ("type", Value::from("802-11-wireless")),
                    ("interface-name", Value::from(iface)),
                    ("autoconnect", Value::from(false)),
                ]),
            ),
            ("802-11-wireless", wireless),
            ("802-11-wireless-security", security),
            ("ipv4", HashMap::from([("method", Value::from("shared"))])),
            ("ipv6", HashMap::from([("method", Value::from("ignore"))])),
        ]);
        let options = HashMap::from([("persist", Value::from("volatile"))]);
        let specific = OwnedObjectPath::default();
        let reply = self
            .conn
            .call_method(
                Some(NM),
                NM_PATH,
                Some(NM),
                "AddAndActivateConnection2",
                &(profile, &device, &specific, options),
            )
            .await
            .map_err(text)?;
        let (_, active, _): (
            OwnedObjectPath,
            OwnedObjectPath,
            HashMap<String, zbus::zvariant::OwnedValue>,
        ) = reply.body().deserialize().map_err(text)?;
        let up = within(Duration::from_secs(30), async {
            loop {
                let props = dbus::get_all(&self.conn, NM, device.as_str(), DEVICE).await?;
                match get::<u32>(&props, "State")? {
                    100 => return Some(true),
                    120 => return Some(false),
                    // Back to disconnected: the activation was given up.
                    30 if dbus::get_all(
                        &self.conn,
                        NM,
                        active.as_str(),
                        "org.freedesktop.NetworkManager.Connection.Active",
                    )
                    .await
                    .is_none_or(|p| p.is_empty()) =>
                    {
                        return Some(false);
                    }
                    _ => {}
                }
                signals.next().await?.ok()?;
            }
        })
        .await;
        match up {
            Some(true) => Ok(active),
            _ => {
                let hint = if frequency.is_some_and(|f| (5260..=5720).contains(&f)) {
                    " (this 5 GHz channel may not allow hotspots)"
                } else {
                    ""
                };
                let _ = self.deactivate(&active).await;
                Err(format!("the hotspot did not start{hint}"))
            }
        }
    }

    async fn deactivate(&self, active: &OwnedObjectPath) -> zbus::Result<()> {
        self.conn
            .call_method(
                Some(NM),
                NM_PATH,
                Some(NM),
                "DeactivateConnection",
                &(active,),
            )
            .await
            .map(|_| ())
    }

    /// Remove the virtual interface and the rules; safe to repeat.
    async fn cleanup(&mut self) {
        let exists = self
            .nl
            .as_ref()
            .is_some_and(|n| n.interface(AP_IFACE).is_some());
        if exists && let Err(e) = helper::ask(&Action::ApDel).await {
            self.failed(e);
        }
        // The saved file outlives a crash, also when a card was used directly.
        let saved = saved_file().filter(|f| f.exists());
        if exists || saved.is_some() {
            match helper::ask(&Action::FirewallDown).await {
                Ok(()) => {
                    if let Some(file) = saved {
                        let _ = std::fs::remove_file(file);
                    }
                }
                Err(e) => self.failed(e),
            }
        }
    }

    async fn stop(&mut self) {
        if let Some(running) = self.running.take() {
            let _ = self.deactivate(&running.active).await;
        }
        self.cleanup().await;
    }

    /// NetworkManager changed: did our connection survive?
    async fn check(&mut self) {
        if self.running.is_none() {
            return;
        }
        let online = self.online().await;
        let Some(running) = &mut self.running else {
            return;
        };
        if running.online != online {
            running.online = online;
            self.publish(false);
        }
        let Some(running) = &self.running else { return };
        let alive = dbus::get_all(
            &self.conn,
            NM,
            running.active.as_str(),
            "org.freedesktop.NetworkManager.Connection.Active",
        )
        .await
        .is_some_and(|p| get::<u32>(&p, "State").is_some_and(|s| s <= 2));
        if !alive {
            self.running = None;
            self.cleanup().await;
            self.failed(if self.wifi_off().await {
                "Wi-Fi was switched off, so the hotspot is off"
            } else {
                "the hotspot stopped"
            });
            self.publish(false);
        }
    }

    async fn wifi_off(&self) -> bool {
        let manager = dbus::get_all(&self.conn, NM, NM_PATH, NM).await;
        manager.is_some_and(|p| get::<bool>(&p, "WirelessEnabled") == Some(false))
    }

    /// Whether there is an internet connection to hand on.
    async fn online(&self) -> bool {
        let Some(manager) = dbus::get_all(&self.conn, NM, NM_PATH, NM).await else {
            return false;
        };
        let primary = get::<OwnedObjectPath>(&manager, "PrimaryConnection");
        // Connectivity 1 is "none"; unknown counts as there.
        primary.is_some_and(|p| p.as_str() != "/")
            && get::<u32>(&manager, "Connectivity") != Some(1)
    }

    /// What a hotspot that has just come up needs: the state of the
    /// internet, and logind's word to wait for us before sleeping.
    async fn settle(&mut self) {
        let online = self.online().await;
        let awake = self
            .conn
            .call_method(
                Some(LOGIN),
                "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"),
                "Inhibit",
                &("sleep", "NexusOS", "Turning the hotspot off", "delay"),
            )
            .await
            .ok()
            .and_then(|r| r.body().deserialize::<zbus::zvariant::OwnedFd>().ok());
        if let Some(r) = &mut self.running {
            r.online = online;
            r._awake = awake;
        }
    }

    async fn suspend(&mut self) {
        let Some(running) = &self.running else { return };
        self.resume = Some(Resume {
            settings: running.settings.clone(),
            was_connected: running.parent.is_some(),
            at: None,
            tries: 0,
            before: None,
        });
        // Dropping the inhibitor lets the computer sleep.
        self.stop().await;
        self.publish(false);
    }

    fn wake(&mut self) {
        if let Some(resume) = &mut self.resume {
            resume.at = Some(Instant::now() + Duration::from_secs(30));
        }
    }

    /// After sleep: once Wi-Fi is connected again, or after half a minute.
    async fn resume_if_ready(&mut self) {
        let Some(resume) = &self.resume else { return };
        let Some(at) = resume.at else { return };
        let connected = self
            .nl
            .as_ref()
            .is_some_and(|nl| radios(nl).iter().any(|r| r.connected.is_some()));
        let due = Instant::now() >= at;
        // The first try waits for the connection; later ones for the time.
        if !(due || resume.was_connected && resume.tries == 0 && connected) {
            return;
        }
        let Some(mut resume) = self.resume.take() else {
            return;
        };
        self.publish(true);
        let settings = resume.settings.clone();
        if let Err(e) = self.begin(settings, resume.before.clone()).await {
            self.cleanup().await;
            resume.tries += 1;
            if resume.tries < 3 {
                resume.at = Some(Instant::now() + Duration::from_secs(10));
                self.resume = Some(resume);
            } else {
                self.failed(format!("The hotspot could not be turned on again: {e}"));
            }
        } else if let Some((_, old)) = resume.before
            && let Some(running) = &self.running
            && let Some(now) = running.frequency
            && now != old
            && let Some((channel, _)) = channel_of(now)
        {
            self.hub.event(Event::Moved { channel });
        }
        self.publish(false);
    }

    /// The station beside a one-channel hotspot has lost its network. If the
    /// network moved to another channel, the hotspot is what keeps the station
    /// from following: after a moment it steps aside until the station is back.
    async fn make_way(&mut self) {
        let Some(running) = &mut self.running else {
            return;
        };
        let since = *running.lost.get_or_insert_with(Instant::now);
        if since.elapsed() < BLIP {
            return;
        }
        let (Some(parent), Some(frequency)) = (running.parent.clone(), running.frequency) else {
            return;
        };
        self.resume = Some(Resume {
            settings: running.settings.clone(),
            was_connected: true,
            at: Some(Instant::now() + Duration::from_secs(30)),
            tries: 0,
            before: Some((parent, frequency)),
        });
        self.stop().await;
        self.publish(true);
    }

    /// Move to the channel the connected network is on now.
    async fn follow(&mut self) {
        let Some(running) = &self.running else {
            self.publish(false);
            return;
        };
        let (Some(parent), Some(nl)) = (&running.parent, &self.nl) else {
            return;
        };
        let Some(now) = nl.interface(parent).and_then(|i| i.frequency) else {
            self.make_way().await;
            return;
        };
        if let Some(r) = &mut self.running {
            r.lost = None;
        }
        let Some(running) = &self.running else { return };
        if Some(now) == running.frequency {
            return;
        }
        let Some((channel, _)) = channel_of(now) else {
            return;
        };
        let settings = running.settings.clone();
        let iface = running.iface.clone();
        let old = running.active.clone();
        let _ = self.deactivate(&old).await;
        match self.activate(&settings, &iface, Some(now)).await {
            Ok(active) => {
                if let Some(r) = &mut self.running {
                    r.active = active;
                    r.frequency = Some(now);
                }
                // The rules went away with the old channel's access point.
                if let Err(e) = self.shield(&settings, &iface).await {
                    self.failed(e);
                    self.stop().await;
                } else {
                    self.hub.event(Event::Moved { channel });
                }
            }
            Err(e) => {
                self.running = None;
                self.cleanup().await;
                self.failed(e);
            }
        }
        self.publish(false);
    }

    async fn count(&mut self) {
        let Some(nl) = &self.nl else { return };
        let Some(running) = &mut self.running else {
            return;
        };
        let Some(interface) = nl.interface(&running.iface) else {
            return;
        };
        let Ok(stations) = nl.stations(interface.index) else {
            return;
        };
        let had = !running.joined.is_empty();
        running.joined = stations.iter().map(|s| s.mac).collect();
        if had && running.joined.is_empty() {
            running.empty_since = Instant::now();
        }
        for station in stations {
            running
                .counters
                .entry(station.mac)
                .or_default()
                .add(station.rx, station.tx);
        }
        let used = running.used();
        let over = running
            .settings
            .limit_mb
            .is_some_and(|m| used >= m * 1_000_000);
        let idle = running.joined.is_empty()
            && running.settings.auto_off_minutes.is_some_and(|m| {
                m > 0 && running.empty_since.elapsed() >= Duration::from_secs(u64::from(m) * 60)
            });
        let keep = running.settings.limit_mb.map(|_| running.settings.clone());
        if !(over || idle)
            && let Some(settings) = keep
        {
            self.remember(&settings);
        }
        if over || idle {
            self.stop().await;
            self.hub.event(if over {
                Event::LimitReached
            } else {
                Event::AutoOff
            });
        }
        self.publish(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn radio(
        name: &str,
        wiphy: u32,
        connected: Option<u32>,
        ap: bool,
        concurrent: Option<u32>,
    ) -> Radio {
        Radio {
            name: name.into(),
            wiphy,
            connected,
            ap,
            concurrent,
        }
    }

    #[test]
    fn plans_for_each_kind_of_chip() {
        let both = radio("wlan0", 0, Some(2437), true, Some(1));
        assert_eq!(
            plan(std::slice::from_ref(&both), false),
            Plan::Virtual {
                parent: "wlan0".into(),
                frequency: 2437
            }
        );
        assert_eq!(capability(&[both]), Capability::Concurrent { channels: 1 });
        let one = radio("wlan0", 0, Some(2437), true, None);
        assert!(matches!(
            plan(std::slice::from_ref(&one), false),
            Plan::Refuse { .. }
        ));
        assert_eq!(
            plan(std::slice::from_ref(&one), true),
            Plan::Direct {
                device: "wlan0".into()
            }
        );
        let stick = radio("wlan1", 1, None, true, None);
        assert_eq!(
            plan(&[one.clone(), stick.clone()], false),
            Plan::Direct {
                device: "wlan1".into()
            }
        );
        assert_eq!(capability(&[one, stick]), Capability::SecondCard);
        let six = radio("wlan0", 0, Some(5975), true, Some(1));
        assert!(matches!(plan(&[six], false), Plan::Refuse { .. }));
        assert_eq!(capability(&[]), Capability::NoWifi);
    }

    #[test]
    fn channels() {
        assert_eq!(channel_of(2412), Some((1, "bg")));
        assert_eq!(channel_of(2437), Some((6, "bg")));
        assert_eq!(channel_of(5180), Some((36, "a")));
        assert_eq!(channel_of(5975), None);
    }

    #[test]
    fn settings_are_checked_and_the_qr_text_escaped() {
        let settings = Settings {
            ssid: "My;Net".into(),
            password: Secret("pa:ss\\word".into()),
            ..Settings::default()
        };
        assert_eq!(settings.problem(), None);
        assert_eq!(settings.qr_text(), r"WIFI:T:WPA;S:My\;Net;P:pa\:ss\\word;;");
        let short = Settings {
            password: Secret("short".into()),
            ..settings
        };
        assert!(short.problem().is_some());
    }

    #[test]
    fn counters_survive_a_reconnect() {
        let mut c = Counter::default();
        c.add(100, 10);
        c.add(150, 20);
        c.add(5, 1);
        assert_eq!(c.total, (155, 21));
    }

    #[test]
    fn reads_the_neighbour_table_and_leases() {
        let mac = [0xaa, 0xbb, 0xcc, 0, 0x11, 0x22];
        let arp = "IP address HW type Flags HW address Mask Device\n10.42.0.7 0x1 0x2 aa:bb:cc:00:11:22 * nxap0\n";
        assert_eq!(address_in(arp, mac, "nxap0").as_deref(), Some("10.42.0.7"));
        assert_eq!(address_in(arp, mac, "eth0"), None);
        let lease = "1700 aa:bb:cc:00:11:22 10.42.0.7 phone 01:aa\n";
        assert_eq!(name_in(lease, mac).as_deref(), Some("phone"));
    }
}
