//! BlueZ: power, discovery, pairing with questions for the user, connections
//! and battery levels (BlueZ and UPower).

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_executor::LocalExecutor;
use serde::{Deserialize, Serialize};
use zbus::{
    Connection, DBusError, interface,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    Handle, Hub, Secret,
    battery_adv::{self, Level, Parts},
    dbus::{self, Objects, Props, get},
    network::forward_into,
};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const UPOWER: &str = "org.freedesktop.UPower";
const AGENT_PATH: &str = "/org/nexus/system/agent";
/// Discovery stops by itself after this long.
pub const DISCOVERY: Duration = Duration::from_secs(30);
/// An Apple broadcast must be at least this strong to be taken as ours.
const NEAR: i16 = -60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    #[default]
    Other,
    Headphones,
    Headset,
    Earbuds,
    Speaker,
    Keyboard,
    Mouse,
    Gamepad,
    Tablet,
    Phone,
    Computer,
    Display,
    Camera,
    Printer,
}

pub fn kind_of(icon: &str) -> Kind {
    match icon {
        "audio-headphones" => Kind::Headphones,
        "audio-headset" => Kind::Headset,
        "audio-card" => Kind::Speaker,
        "input-keyboard" => Kind::Keyboard,
        "input-mouse" => Kind::Mouse,
        "input-gaming" => Kind::Gamepad,
        "input-tablet" => Kind::Tablet,
        "phone" => Kind::Phone,
        "computer" => Kind::Computer,
        "video-display" => Kind::Display,
        "printer" => Kind::Printer,
        i if i.starts_with("camera") => Kind::Camera,
        _ => Kind::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Device {
    pub address: String,
    pub name: String,
    pub kind: Kind,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    /// One level, when the device reports it.
    pub battery: Option<u8>,
    /// Left, right and case, when the device broadcasts them.
    pub parts: Option<Parts>,
    pub rssi: Option<i16>,
}

impl Device {
    /// The one level to show: of two earbuds the lower one. `None` when the
    /// device does not say.
    pub fn level(&self) -> Option<Level> {
        self.parts
            .and_then(|p| p.left.into_iter().chain(p.right).min_by_key(|l| l.percent))
            .or_else(|| {
                self.battery.map(|percent| Level {
                    percent,
                    charging: false,
                })
            })
    }

    /// Left, right and case when the device tells; else one level; never a guess.
    pub fn battery_words(&self) -> Option<String> {
        if let Some(parts) = self.parts.filter(|p| !p.is_empty()) {
            let words: Vec<String> = [("L", parts.left), ("R", parts.right), ("Case", parts.case)]
                .into_iter()
                .filter_map(|(name, level)| {
                    let l = level?;
                    let bolt = if l.charging { " charging" } else { "" };
                    Some(format!("{name} {}%{bolt}", l.percent))
                })
                .collect();
            return Some(words.join(" · "));
        }
        self.battery.map(|b| format!("Battery {b}%"))
    }
}

impl Kind {
    pub fn plays_sound(self) -> bool {
        matches!(
            self,
            Kind::Headphones | Kind::Headset | Kind::Earbuds | Kind::Speaker
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct State {
    /// BlueZ is running and there is an adapter.
    pub available: bool,
    pub powered: bool,
    pub discovering: bool,
    /// Connected first, then paired, then what is nearby.
    pub devices: Vec<Device>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Question {
    /// Do both screens show this number?
    Confirm {
        passkey: u32,
    },
    /// Type the code the device asks for.
    Pin,
    Passkey,
    /// Type this on the device (a keyboard); no answer needed.
    Show {
        code: String,
    },
    Authorize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    Prompt {
        id: u64,
        address: String,
        question: Question,
    },
    /// Close the prompt; BlueZ gave up or finished.
    PromptGone,
    Paired {
        address: String,
    },
    Connected {
        address: String,
        name: String,
        kind: Kind,
        battery: Option<u8>,
    },
    Failed {
        address: Option<String>,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Command {
    Power {
        on: bool,
    },
    /// Look for devices; stops by itself after [`DISCOVERY`].
    Discover {
        on: bool,
    },
    Pair {
        address: String,
    },
    Connect {
        address: String,
    },
    Disconnect {
        address: String,
    },
    Remove {
        address: String,
    },
    Answer {
        id: u64,
        accept: bool,
        #[serde(default)]
        code: Option<Secret>,
    },
}

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
    Canceled(String),
}

type Waiting = Arc<Mutex<HashMap<u64, async_channel::Sender<(bool, Option<Secret>)>>>>;

struct Agent {
    hub: Arc<Hub<State, Event>>,
    waiting: Waiting,
    next: std::sync::atomic::AtomicU64,
}

fn address_of(path: &str) -> String {
    path.rsplit_once("dev_")
        .map_or_else(String::new, |(_, a)| a.replace('_', ":"))
}

impl Agent {
    fn id(&self) -> u64 {
        self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
    }

    async fn ask(
        &self,
        device: &ObjectPath<'_>,
        question: Question,
    ) -> Result<Option<Secret>, AgentError> {
        let id = self.id();
        let (tx, rx) = async_channel::bounded(1);
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        self.hub.event(Event::Prompt {
            id,
            address: address_of(device.as_str()),
            question,
        });
        let answer = rx.recv().await;
        self.hub.event(Event::PromptGone);
        match answer {
            Ok((true, code)) => Ok(code),
            Ok((false, _)) => Err(AgentError::Rejected("refused by the user".into())),
            Err(_) => Err(AgentError::Canceled("canceled".into())),
        }
    }

    fn show(&self, device: &ObjectPath<'_>, code: String) {
        self.hub.event(Event::Prompt {
            id: self.id(),
            address: address_of(device.as_str()),
            question: Question::Show { code },
        });
    }

    fn drop_all(&self) {
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

#[interface(name = "org.bluez.Agent1")]
impl Agent {
    async fn release(&self) {
        self.drop_all();
    }

    async fn request_pin_code(&self, device: ObjectPath<'_>) -> Result<String, AgentError> {
        let code = self.ask(&device, Question::Pin).await?;
        code.map(|c| c.0)
            .filter(|c| (1..=16).contains(&c.len()))
            .ok_or_else(|| AgentError::Rejected("no code".into()))
    }

    async fn display_pin_code(
        &self,
        device: ObjectPath<'_>,
        pincode: String,
    ) -> Result<(), AgentError> {
        self.show(&device, pincode);
        Ok(())
    }

    async fn request_passkey(&self, device: ObjectPath<'_>) -> Result<u32, AgentError> {
        let code = self.ask(&device, Question::Passkey).await?;
        code.and_then(|c| c.0.parse().ok())
            .filter(|c| *c <= 999_999)
            .ok_or_else(|| AgentError::Rejected("no code".into()))
    }

    async fn display_passkey(&self, device: ObjectPath<'_>, passkey: u32, entered: u16) {
        if entered == 0 {
            self.show(&device, format!("{passkey:06}"));
        }
    }

    async fn request_confirmation(
        &self,
        device: ObjectPath<'_>,
        passkey: u32,
    ) -> Result<(), AgentError> {
        self.ask(&device, Question::Confirm { passkey })
            .await
            .map(|_| ())
    }

    async fn request_authorization(&self, device: ObjectPath<'_>) -> Result<(), AgentError> {
        self.ask(&device, Question::Authorize).await.map(|_| ())
    }

    async fn authorize_service(
        &self,
        device: ObjectPath<'_>,
        _uuid: String,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), AgentError> {
        // A device the user has paired may use its services.
        let props = dbus::get_all(conn, BLUEZ, device.as_str(), DEVICE).await;
        if props.is_some_and(|p| get::<bool>(&p, "Paired") == Some(true)) {
            Ok(())
        } else {
            self.ask(&device, Question::Authorize).await.map(|_| ())
        }
    }

    async fn cancel(&self) {
        self.drop_all();
        self.hub.event(Event::PromptGone);
    }
}

enum Input {
    Command(Command),
    Changed,
    Owner,
    DiscoveryOver(u64),
}

struct Service<'a, 'e> {
    conn: Connection,
    hub: Arc<Hub<State, Event>>,
    executor: &'a LocalExecutor<'e>,
    queue: async_channel::Sender<Input>,
    waiting: Waiting,
    objects: Objects,
    adapter: Option<String>,
    parts: HashMap<String, Parts>,
    /// The connected devices at the last look.
    connected: Option<Vec<String>>,
    discovery: u64,
}

pub fn start() -> Handle<State, Command, Event> {
    crate::spawn(
        "bluetooth",
        async |hub: Arc<Hub<State, Event>>, commands, executor| {
            let conn = dbus::connect(true).await;
            let (queue, inputs) = async_channel::unbounded();
            let (dirty, changes) = dbus::Dirty::new();
            dbus::mark_on(
                &conn,
                executor,
                vec![
                    dbus::under("/org/bluez"),
                    dbus::manager_at("/"),
                    dbus::under("/org/freedesktop/UPower"),
                ],
                &dirty,
            )
            .await;
            if let Ok(rule) = dbus::owner_of(BLUEZ)
                && let Ok(stream) = dbus::signals(&conn, rule).await
            {
                dbus::forward(executor, stream, queue.clone(), |_| Some(Input::Owner));
            }
            let waiting = Waiting::default();
            let agent = Agent {
                hub: hub.clone(),
                waiting: waiting.clone(),
                next: Default::default(),
            };
            if let Err(e) = conn.object_server().at(AGENT_PATH, agent).await {
                eprintln!("nexus-system: no pairing agent: {e}");
            }
            forward_into(executor, commands, queue.clone(), Input::Command);
            forward_into(executor, changes, queue.clone(), |()| Input::Changed);
            let mut service = Service {
                conn,
                hub,
                executor,
                queue,
                waiting,
                objects: Objects::new(),
                adapter: None,
                parts: HashMap::new(),
                connected: None,
                discovery: 0,
            };
            service.register().await;
            service.refresh().await;
            while let Ok(input) = inputs.recv().await {
                match input {
                    Input::Changed => {
                        async_io::Timer::after(Duration::from_millis(150)).await;
                        service.refresh().await;
                    }
                    Input::Owner => {
                        service.register().await;
                        service.refresh().await;
                    }
                    Input::Command(command) => {
                        service.command(command).await;
                        service.refresh().await;
                    }
                    Input::DiscoveryOver(serial) => {
                        if service.discovery == serial {
                            service.discover(false).await;
                            service.refresh().await;
                        }
                    }
                }
            }
        },
    )
}

/// Broadcast parts for each connected device, never from a stranger's device
/// that merely looks alike.
pub fn parts_for(objects: &Objects) -> HashMap<String, Parts> {
    let devices: Vec<&Props> = objects.values().filter_map(|i| i.get(DEVICE)).collect();
    let apple_of = |p: &Props| -> Option<(u16, Parts)> {
        let data = get::<HashMap<u16, OwnedValue>>(p, "ManufacturerData")?;
        let bytes: Vec<u8> = data
            .get(&battery_adv::APPLE)?
            .try_clone()
            .ok()?
            .try_into()
            .ok()?;
        battery_adv::apple(&bytes)
    };
    let product_of = |p: &Props| {
        get::<String>(p, "Modalias")
            .and_then(|m| battery_adv::modalias(&m))
            .filter(|m| m.0 == battery_adv::APPLE_VENDOR)
            .map(|m| m.1)
    };
    let connected: Vec<&&Props> = devices
        .iter()
        .filter(|p| get::<bool>(p, "Connected") == Some(true))
        .collect();
    let mut out = HashMap::new();
    for device in &connected {
        let Some(address) = get::<String>(device, "Address") else {
            continue;
        };
        // Fast Pair: BlueZ puts a bonded device's broadcasts on its own entry.
        let fast = get::<HashMap<String, OwnedValue>>(device, "ServiceData")
            .and_then(|d| {
                d.get(battery_adv::FAST_PAIR_UUID)?
                    .try_clone()
                    .ok()
                    .and_then(|v| Vec::<u8>::try_from(v).ok())
            })
            .and_then(|b| battery_adv::fast_pair(&b));
        if let Some(parts) = fast {
            out.insert(address, parts);
            continue;
        }
        // Apple: broadcasts come from changing addresses, so take one only when
        // one device of that model is connected, it is near, and every near
        // broadcast of that model agrees.
        let Some(product) = product_of(device) else {
            continue;
        };
        if connected
            .iter()
            .filter(|p| product_of(p) == Some(product))
            .count()
            != 1
        {
            continue;
        }
        let mut seen: Vec<Parts> = devices
            .iter()
            .filter(|p| get::<i16>(p, "RSSI").is_some_and(|r| r >= NEAR))
            .filter_map(|p| apple_of(p))
            .filter(|(model, parts)| *model == product && !parts.is_empty())
            .map(|(_, parts)| parts)
            .collect();
        seen.dedup();
        if let [parts] = seen[..] {
            out.insert(address, parts);
        }
    }
    out
}

impl Service<'_, '_> {
    async fn register(&mut self) {
        let path = ObjectPath::from_static_str_unchecked(AGENT_PATH);
        let registered = self
            .conn
            .call_method(
                Some(BLUEZ),
                "/org/bluez",
                Some("org.bluez.AgentManager1"),
                "RegisterAgent",
                &(&path, "KeyboardDisplay"),
            )
            .await;
        if registered.is_ok() {
            let _ = self
                .conn
                .call_method(
                    Some(BLUEZ),
                    "/org/bluez",
                    Some("org.bluez.AgentManager1"),
                    "RequestDefaultAgent",
                    &(&path,),
                )
                .await;
        }
    }

    /// Levels UPower knows, by address.
    async fn upower(&self) -> HashMap<String, u8> {
        let mut out = HashMap::new();
        let paths = self
            .conn
            .call_method(
                Some(UPOWER),
                "/org/freedesktop/UPower",
                Some(UPOWER),
                "EnumerateDevices",
                &(),
            )
            .await
            .ok()
            .and_then(|r| r.body().deserialize::<Vec<OwnedObjectPath>>().ok())
            .unwrap_or_default();
        for path in paths {
            let Some(p) = dbus::get_all(
                &self.conn,
                UPOWER,
                path.as_str(),
                "org.freedesktop.UPower.Device",
            )
            .await
            else {
                continue;
            };
            // Level "unknown" (battery level property 0 or 1) must not become a number.
            let (Some(serial), Some(percent)) =
                (get::<String>(&p, "Serial"), get::<f64>(&p, "Percentage"))
            else {
                continue;
            };
            if get::<u32>(&p, "BatteryLevel").is_none_or(|l| l <= 1) && percent > 0.0 {
                out.insert(
                    serial.to_ascii_uppercase(),
                    percent.round().min(100.0) as u8,
                );
            }
        }
        out
    }

    async fn refresh(&mut self) {
        let Some(objects) = dbus::managed_objects(&self.conn, BLUEZ, "/").await else {
            self.objects.clear();
            self.adapter = None;
            self.parts.clear();
            self.connected = None;
            self.hub.publish(State::default());
            return;
        };
        self.objects = objects;
        let mut adapters: Vec<(String, &Props)> = self
            .objects
            .iter()
            .filter_map(|(path, i)| Some((path.to_string(), i.get(ADAPTER)?)))
            .collect();
        adapters.sort_by(|a, b| a.0.cmp(&b.0));
        let Some((adapter, props)) = adapters.into_iter().next() else {
            self.adapter = None;
            self.hub.publish(State::default());
            return;
        };
        let mut state = State {
            available: true,
            powered: get(props, "Powered").unwrap_or(false),
            discovering: get(props, "Discovering").unwrap_or(false),
            devices: Vec::new(),
        };
        self.adapter = Some(adapter);
        let upower = self.upower().await;
        self.parts.extend(parts_for(&self.objects));
        let mut connected = Vec::new();
        for interfaces in self.objects.values() {
            let Some(p) = interfaces.get(DEVICE) else {
                continue;
            };
            let Some(address) = get::<String>(p, "Address") else {
                continue;
            };
            let paired = get(p, "Paired").unwrap_or(false);
            let name = get::<String>(p, "Name").map(|n| get(p, "Alias").unwrap_or(n));
            // Unnamed strangers are noise.
            let Some(name) = name.or_else(|| paired.then(|| address.clone())) else {
                continue;
            };
            let is_connected = get(p, "Connected").unwrap_or(false);
            if is_connected {
                connected.push(address.clone());
            } else {
                self.parts.remove(&address);
            }
            let parts = self.parts.get(&address).copied();
            let mut kind = kind_of(&get::<String>(p, "Icon").unwrap_or_default());
            if parts.is_some_and(|p| p.left.is_some() || p.right.is_some()) {
                kind = Kind::Earbuds;
            }
            state.devices.push(Device {
                battery: is_connected
                    .then(|| {
                        interfaces
                            .get(BATTERY)
                            .and_then(|b| get::<u8>(b, "Percentage"))
                            .or_else(|| upower.get(&address).copied())
                    })
                    .flatten(),
                paired,
                trusted: get(p, "Trusted").unwrap_or(false),
                connected: is_connected,
                parts,
                rssi: get(p, "RSSI"),
                kind,
                name,
                address,
            });
        }
        state.devices.sort_by(|a, b| {
            (b.connected, b.paired, b.rssi.unwrap_or(i16::MIN))
                .cmp(&(a.connected, a.paired, a.rssi.unwrap_or(i16::MIN)))
                .then_with(|| a.name.cmp(&b.name))
        });
        let arrived: Vec<Device> = match &self.connected {
            Some(before) => state
                .devices
                .iter()
                .filter(|d| d.connected && !before.contains(&d.address))
                .cloned()
                .collect(),
            None => Vec::new(),
        };
        self.connected = Some(connected);
        self.hub.publish(state);
        for d in arrived {
            self.hub.event(Event::Connected {
                address: d.address,
                name: d.name,
                kind: d.kind,
                battery: d.battery,
            });
        }
    }

    fn path_of(&self, address: &str) -> Option<String> {
        self.objects
            .iter()
            .find(|(_, i)| {
                i.get(DEVICE)
                    .and_then(|p| get::<String>(p, "Address"))
                    .is_some_and(|a| a.eq_ignore_ascii_case(address))
            })
            .map(|(path, _)| path.to_string())
    }

    /// Run a slow device method beside the service, so prompts and state keep
    /// flowing, and report how it went.
    fn device_call(&self, address: String, method: &'static str, then_connect: bool) {
        let Some(path) = self.path_of(&address) else {
            self.hub.event(Event::Failed {
                address: Some(address),
                message: "that device is not known".into(),
            });
            return;
        };
        let conn = self.conn.clone();
        let hub = self.hub.clone();
        self.executor
            .spawn(async move {
                let call = |m: &'static str| {
                    let conn = conn.clone();
                    let path = path.clone();
                    async move {
                        conn.call_method(Some(BLUEZ), path.as_str(), Some(DEVICE), m, &())
                            .await
                            .map(|_| ())
                    }
                };
                let mut result = call(method).await;
                if result.is_ok() && then_connect {
                    let _ =
                        dbus::set(&conn, BLUEZ, &path, DEVICE, "Trusted", Value::from(true)).await;
                    hub.event(Event::Paired {
                        address: address.clone(),
                    });
                    result = call("Connect").await;
                }
                if let Err(e) = result {
                    hub.event(Event::Failed {
                        address: Some(address),
                        message: dbus::reason(&e),
                    });
                }
            })
            .detach();
    }

    async fn adapter_call(&self, method: &str) {
        let Some(adapter) = &self.adapter else { return };
        let result = self
            .conn
            .call_method(Some(BLUEZ), adapter.as_str(), Some(ADAPTER), method, &())
            .await;
        // Stopping what already stopped is not worth telling anyone.
        if let Err(e) = result
            && method != "StopDiscovery"
        {
            self.hub.event(Event::Failed {
                address: None,
                message: dbus::reason(&e),
            });
        }
    }

    async fn discover(&mut self, on: bool) {
        self.discovery += 1;
        if !on {
            self.adapter_call("StopDiscovery").await;
            return;
        }
        self.adapter_call("StartDiscovery").await;
        let serial = self.discovery;
        let queue = self.queue.clone();
        self.executor
            .spawn(async move {
                async_io::Timer::after(DISCOVERY).await;
                let _ = queue.send(Input::DiscoveryOver(serial)).await;
            })
            .detach();
    }

    async fn command(&mut self, command: Command) {
        match command {
            Command::Power { on } => {
                if let Some(adapter) = &self.adapter
                    && let Err(e) = dbus::set(
                        &self.conn,
                        BLUEZ,
                        adapter,
                        ADAPTER,
                        "Powered",
                        Value::from(on),
                    )
                    .await
                {
                    self.hub.event(Event::Failed {
                        address: None,
                        message: dbus::reason(&e),
                    });
                }
            }
            Command::Discover { on } => self.discover(on).await,
            Command::Pair { address } => self.device_call(address, "Pair", true),
            Command::Connect { address } => self.device_call(address, "Connect", false),
            Command::Disconnect { address } => self.device_call(address, "Disconnect", false),
            Command::Remove { address } => {
                if let (Some(adapter), Some(path)) = (&self.adapter, self.path_of(&address))
                    && let Ok(path) = ObjectPath::try_from(path.as_str())
                {
                    let result = self
                        .conn
                        .call_method(
                            Some(BLUEZ),
                            adapter.as_str(),
                            Some(ADAPTER),
                            "RemoveDevice",
                            &(path,),
                        )
                        .await;
                    if let Err(e) = result {
                        self.hub.event(Event::Failed {
                            address: Some(address),
                            message: dbus::reason(&e),
                        });
                    }
                }
            }
            Command::Answer { id, accept, code } => {
                let waiting = self
                    .waiting
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                if let Some(answer) = waiting {
                    let _ = answer.try_send((accept, code));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_from_object_path() {
        assert_eq!(
            address_of("/org/bluez/hci0/dev_AA_BB_CC_00_11_22"),
            "AA:BB:CC:00:11:22"
        );
    }

    fn value<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
        OwnedValue::try_from(v.into()).unwrap()
    }

    fn device(
        address: &str,
        connected: bool,
        rssi: i16,
        advert: Option<u8>,
    ) -> (OwnedObjectPath, HashMap<String, Props>) {
        let mut p = Props::new();
        p.insert("Address".into(), value(address));
        p.insert("Connected".into(), value(connected));
        p.insert("RSSI".into(), value(rssi));
        if connected {
            p.insert("Modalias".into(), value("bluetooth:v004Cp2014d0001"));
        }
        if let Some(battery) = advert {
            let mut bytes = vec![0x07, 0x19, 0x01, 0x14, 0x20, 0x20, battery, 0x0f];
            bytes.resize(27, 0);
            let data: HashMap<u16, Value<'_>> = HashMap::from([(0x004c, Value::from(bytes))]);
            p.insert("ManufacturerData".into(), value(data));
        }
        let path =
            OwnedObjectPath::try_from(format!("/org/bluez/hci0/dev_{}", address.replace(':', "_")))
                .unwrap();
        (path, HashMap::from([(DEVICE.to_string(), p)]))
    }

    #[test]
    fn earphone_broadcasts_are_only_taken_when_unambiguous() {
        let mine = device("AA:AA:AA:AA:AA:AA", true, -40, None);
        let near = device("11:11:11:11:11:11", false, -45, Some(0x55));
        let far = device("22:22:22:22:22:22", false, -80, Some(0x11));
        let other = device("33:33:33:33:33:33", false, -50, Some(0x99));
        let one: Objects = [mine.clone(), near.clone(), far].into_iter().collect();
        assert!(parts_for(&one).contains_key("AA:AA:AA:AA:AA:AA"));
        let two: Objects = [mine, near, other].into_iter().collect();
        assert!(
            parts_for(&two).is_empty(),
            "two near pairs disagree: say nothing"
        );
    }
}
