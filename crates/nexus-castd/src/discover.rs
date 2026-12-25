//! Finding devices, only while somebody looks at the list: Chromecast and
//! AirPlay through Avahi, DLNA televisions by asking the network (SSDP).

use crate::{Result, net, text, upnp};
use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use zbus::{MatchRule, blocking, message::Type, zvariant::OwnedObjectPath};

const MOST: usize = 64;
/// Off until shown to work: AirPlay speakers have no pretend receiver and have
/// not met a real one, so they are not looked for and never listed.
pub const AIRPLAY: bool = false;
const AVAHI: &str = "org.freedesktop.Avahi";
const BROWSER: &str = "org.freedesktop.Avahi.ServiceBrowser";
const GOOGLE: &str = "_googlecast._tcp";
const RAOP: &str = "_raop._tcp";
pub const SSDP: &str = "239.255.255.250:1900";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Chromecast,
    CastSpeaker,
    AirPlay,
    Dlna,
    Miracast,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Chromecast => "chromecast",
            Self::CastSpeaker => "speaker",
            Self::AirPlay => "airplay",
            Self::Dlna => "dlna",
            Self::Miracast => "miracast",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// Unset (port 0, address 0.0.0.0) for a Wi-Fi Direct screen.
    pub address: SocketAddr,
    pub renderer: Option<upnp::Renderer>,
    /// Wi-Fi Direct: NetworkManager's device and the screen's hardware address.
    pub direct: Option<(String, String)>,
}

#[derive(Default)]
pub struct Found(Mutex<BTreeMap<String, Device>>, Mutex<Vec<String>>);

impl Found {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Device>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// What keeps some devices from being found, in words for the list.
    pub fn troubles(&self) -> Vec<String> {
        self.1
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn trouble(&self, words: Option<String>) {
        let mut all = self
            .1
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match words {
            Some(words) => all.push(words),
            None => all.clear(),
        }
    }

    /// Whether the list changed.
    pub fn add(&self, device: Device) -> bool {
        let mut all = self.lock();
        if (all.len() >= MOST && !all.contains_key(&device.id))
            || all.get(&device.id) == Some(&device)
        {
            return false;
        }
        all.insert(device.id.clone(), device);
        true
    }

    pub fn remove(&self, id: &str) -> bool {
        self.lock().remove(id).is_some()
    }

    pub fn get(&self, id: &str) -> Option<Device> {
        self.lock().get(id).cloned()
    }

    pub fn all(&self) -> Vec<Device> {
        self.lock().values().cloned().collect()
    }
}

pub type Changed = Arc<dyn Fn() + Send + Sync>;

/// Looking goes on until this is dropped.
pub struct Discovery {
    pub found: Arc<Found>,
    stop: Arc<AtomicBool>,
    wake: Option<SocketAddr>,
    avahi: Option<blocking::Connection>,
}

impl Discovery {
    pub fn start(found: Arc<Found>, changed: Changed) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        found.trouble(None);
        let wake = ssdp(found.clone(), changed.clone(), stop.clone())
            .map_err(|e| {
                eprintln!("nexus-castd: DLNA search: {e}");
                found.trouble(Some("DLNA televisions cannot be looked for.".into()));
            })
            .ok();
        let avahi = avahi(found.clone(), changed)
            .map_err(|e| {
                eprintln!("nexus-castd: Avahi: {e}");
                found.trouble(Some(
                    "Chromecasts cannot be looked for: the network name service is not answering."
                        .into(),
                ));
            })
            .ok();
        Self {
            found,
            stop,
            wake,
            avahi,
        }
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let (Some(at), Ok(socket)) = (self.wake, UdpSocket::bind("127.0.0.1:0")) {
            let _ = socket.send_to(b"end", at);
        }
        // Ends the signals, and with them the thread; Avahi drops the browsers.
        if let Some(conn) = self.avahi.take() {
            let _ = conn.close();
        }
    }
}

/// The `LOCATION` of an answer to our search.
pub fn location(answer: &str) -> Option<&str> {
    let mut lines = answer.split("\r\n");
    if !lines.next()?.starts_with("HTTP/1.1 200") {
        return None;
    }
    lines.find_map(|l| {
        let (key, value) = l.split_once(':')?;
        key.eq_ignore_ascii_case("location").then(|| value.trim())
    })
}

/// Returns the address that wakes the thread.
fn ssdp(found: Arc<Found>, changed: Changed, stop: Arc<AtomicBool>) -> Result<SocketAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(text)?;
    let port = socket.local_addr().map_err(text)?.port();
    let search = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {SSDP}\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {}\r\n\r\n",
        upnp::RENDERER
    );
    std::thread::Builder::new()
        .name("cast-ssdp".into())
        .spawn(move || {
            // Televisions answer from their own address, which the firewall
            // would not take for an answer to a question to all.
            let hole = net::Hole::open("private", "udp", port).map_err(|e| {
                eprintln!("nexus-castd: {e}");
                found.trouble(Some(e));
                changed();
            });
            let mut again = Instant::now();
            let mut asked = Vec::<(IpAddr, String)>::new();
            let mut buffer = [0; 2048];
            while !stop.load(Ordering::SeqCst) {
                let now = Instant::now();
                if now >= again {
                    let _ = socket.send_to(search.as_bytes(), SSDP);
                    again = now + Duration::from_secs(10);
                }
                let wait = again
                    .saturating_duration_since(now)
                    .max(Duration::from_millis(1));
                let _ = socket.set_read_timeout(Some(wait));
                let Ok((length, from)) = socket.recv_from(&mut buffer) else {
                    continue;
                };
                let answer = String::from_utf8_lossy(&buffer[..length]);
                let Some(at) = location(&answer) else {
                    continue;
                };
                let key = (from.ip(), at.to_string());
                if !net::private(from.ip()) || asked.len() >= MOST || asked.contains(&key) {
                    continue;
                }
                asked.push(key);
                let Some(renderer) = upnp::describe(at, from.ip()) else {
                    continue;
                };
                let device = Device {
                    id: format!("dlna:{}{}", renderer.address, renderer.control),
                    name: renderer.name.clone(),
                    kind: Kind::Dlna,
                    address: renderer.address,
                    renderer: Some(renderer),
                    direct: None,
                };
                if !stop.load(Ordering::SeqCst) && found.add(device) {
                    changed();
                }
            }
            drop(hole);
        })
        .map_err(text)?;
    Ok(([127, 0, 0, 1], port).into())
}

/// A `key=value` of the service's text records.
pub fn record<'a>(records: &'a [Vec<u8>], key: &str) -> Option<&'a str> {
    records.iter().find_map(|r| {
        std::str::from_utf8(r)
            .ok()?
            .strip_prefix(key)?
            .strip_prefix('=')
    })
}

/// The device a resolved service stands for.
pub fn service(kind: &str, name: &str, address: SocketAddr, txt: &[Vec<u8>]) -> Option<Device> {
    if !net::private(address.ip()) || address.port() == 0 {
        return None;
    }
    let (kind, shown) = if kind == GOOGLE {
        // Bit 0 of `ca`: it has a picture.
        let picture = record(txt, "ca")
            .and_then(|c| c.parse::<u64>().ok())
            .is_none_or(|c| c & 1 != 0);
        let kind = if picture {
            Kind::Chromecast
        } else {
            Kind::CastSpeaker
        };
        (kind, record(txt, "fn").unwrap_or(name))
    } else {
        // "hardware@Name"
        (Kind::AirPlay, name.split_once('@').map_or(name, |(_, n)| n))
    };
    let shown = upnp::shown(shown);
    (!shown.is_empty()).then(|| Device {
        id: format!("{}:{name}", kind.name()),
        name: shown,
        kind,
        address,
        renderer: None,
        direct: None,
    })
}

type Resolved = (
    i32,
    i32,
    String,
    String,
    String,
    String,
    i32,
    String,
    u16,
    Vec<Vec<u8>>,
    u32,
);

fn avahi(found: Arc<Found>, changed: Changed) -> zbus::Result<blocking::Connection> {
    let conn = blocking::Connection::system()?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(BROWSER)?
        .build();
    let signals = blocking::MessageIterator::for_match_rule(rule, &conn, Some(64))?;
    let mut browsers = Vec::new();
    for kind in [GOOGLE, RAOP].into_iter().filter(|k| AIRPLAY || *k != RAOP) {
        // Interface and protocol: any, IPv4. Prepared first, started after,
        // so that no signal comes before we know the path.
        let path: OwnedObjectPath = conn
            .call_method(
                Some(AVAHI),
                "/",
                Some("org.freedesktop.Avahi.Server2"),
                "ServiceBrowserPrepare",
                &(-1i32, 0i32, kind, "local", 0u32),
            )?
            .body()
            .deserialize()?;
        conn.call_method(Some(AVAHI), path.as_str(), Some(BROWSER), "Start", &())?;
        browsers.push(path);
    }
    let resolver = conn.clone();
    std::thread::Builder::new()
        .name("cast-avahi".into())
        .spawn(move || {
            // Service name to device, to take it away again.
            let mut known = BTreeMap::<(String, String), String>::new();
            for message in signals {
                let Ok(message) = message else { return };
                let header = message.header();
                let member = header.member().map(|m| m.as_str());
                if !matches!(member, Some("ItemNew" | "ItemRemove")) {
                    continue;
                }
                let Ok((interface, protocol, name, kind, domain, _)) = message
                    .body()
                    .deserialize::<(i32, i32, String, String, String, u32)>()
                else {
                    continue;
                };
                let key = (kind.clone(), name.clone());
                if member == Some("ItemRemove") {
                    if let Some(id) = known.remove(&key)
                        && found.remove(&id)
                    {
                        changed();
                    }
                    continue;
                }
                let answer: Option<Resolved> = resolver
                    .call_method(
                        Some(AVAHI),
                        "/",
                        Some("org.freedesktop.Avahi.Server"),
                        "ResolveService",
                        &(interface, protocol, &name, &kind, &domain, 0i32, 0u32),
                    )
                    .ok()
                    .and_then(|r| r.body().deserialize().ok());
                let Some(r) = answer else { continue };
                let device =
                    r.7.parse::<IpAddr>()
                        .ok()
                        .and_then(|ip| service(&kind, &name, SocketAddr::new(ip, r.8), &r.9));
                if let Some(device) = device
                    && known.len() < MOST
                {
                    known.insert(key, device.id.clone());
                    if found.add(device) {
                        changed();
                    }
                }
            }
        })?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_and_services() {
        let answer = "HTTP/1.1 200 OK\r\nST: x\r\nLocation: http://192.168.1.4:80/d.xml\r\n\r\n";
        assert_eq!(location(answer), Some("http://192.168.1.4:80/d.xml"));
        assert_eq!(location("NOTIFY * HTTP/1.1\r\nLocation: x\r\n\r\n"), None);
        let at = "192.168.1.4:8009".parse().unwrap();
        let txt = vec![b"fn=Living room".to_vec(), b"ca=4101".to_vec()];
        let tv = service(GOOGLE, "Chromecast-abc", at, &txt).unwrap();
        assert_eq!(
            (tv.name.as_str(), tv.kind),
            ("Living room", Kind::Chromecast)
        );
        let txt = vec![b"ca=4".to_vec()];
        assert_eq!(
            service(GOOGLE, "x", at, &txt).unwrap().kind,
            Kind::CastSpeaker
        );
        assert_eq!(
            service(RAOP, "A1B2@Kitchen", at, &[]).unwrap().name,
            "Kitchen"
        );
        let outside = "8.8.8.8:8009".parse().unwrap();
        assert_eq!(service(GOOGLE, "x", outside, &[]), None);
    }
}
