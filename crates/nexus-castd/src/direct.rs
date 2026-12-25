//! Wi-Fi Direct through NetworkManager: the screens it sees, and the link to
//! one of them. Only a real Wi-Fi card can show that this works.

use nexus_castd::{
    Result,
    discover::{Device, Kind},
    text, upnp, wfd,
};
use std::{collections::HashMap, net::IpAddr, time::Duration};
use zbus::{
    blocking,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const NM: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
const P2P: &str = "org.freedesktop.NetworkManager.Device.WifiP2P";
const PEER: &str = "org.freedesktop.NetworkManager.WifiP2PPeer";
/// NetworkManager's number for a Wi-Fi Direct device.
const TYPE_P2P: u32 = 30;
pub const NONE: &str = "This Wi-Fi cannot reach Miracast screens";

fn property<T: TryFrom<OwnedValue>>(
    conn: &blocking::Connection,
    path: &str,
    interface: &str,
    name: &str,
) -> Option<T> {
    let value: OwnedValue = conn
        .call_method(
            Some(NM),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(interface, name),
        )
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    value.try_into().ok()
}

fn device(conn: &blocking::Connection) -> Option<OwnedObjectPath> {
    let all: Vec<OwnedObjectPath> = conn
        .call_method(Some(NM), PATH, Some(NM), "GetDevices", &())
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    all.into_iter().find(|d| {
        property::<u32>(
            conn,
            d.as_str(),
            "org.freedesktop.NetworkManager.Device",
            "DeviceType",
        ) == Some(TYPE_P2P)
    })
}

/// Look for screens. `None`: this computer cannot.
pub fn find() -> Option<OwnedObjectPath> {
    let conn = blocking::Connection::system().ok()?;
    let device = device(&conn)?;
    let _ = conn.call_method(
        Some(NM),
        device.as_str(),
        Some(P2P),
        "StartFind",
        &(HashMap::<&str, Value>::new(),),
    );
    Some(device)
}

pub fn stop_find(path: &str) {
    if let Ok(conn) = blocking::Connection::system() {
        let _ = conn.call_method(Some(NM), path, Some(P2P), "StopFind", &());
    }
}

/// The screens seen so far.
pub fn screens(path: &str) -> Vec<Device> {
    let Ok(conn) = blocking::Connection::system() else {
        return Vec::new();
    };
    let peers: Vec<OwnedObjectPath> = property(&conn, path, P2P, "Peers").unwrap_or_default();
    peers
        .iter()
        .take(32)
        .filter_map(|peer| {
            let get = |name| property::<String>(&conn, peer.as_str(), PEER, name);
            // Without Wi-Fi Display information it is no screen.
            let display: Vec<u8> = property(&conn, peer.as_str(), PEER, "WfdIEs")?;
            if display.is_empty() {
                return None;
            }
            let address = get("HwAddress")?;
            let name = upnp::shown(&get("Name")?);
            (!name.is_empty()).then(|| Device {
                id: format!("miracast:{address}"),
                name,
                kind: Kind::Miracast,
                address: ([0, 0, 0, 0], 0).into(),
                renderer: None,
                direct: Some((path.to_string(), address)),
            })
        })
        .collect()
}

/// The link to one screen; dropping it ends it.
pub struct Link {
    conn: blocking::Connection,
    active: OwnedObjectPath,
    pub local: IpAddr,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.conn.call_method(
            Some(NM),
            PATH,
            Some(NM),
            "DeactivateConnection",
            &(&self.active,),
        );
    }
}

/// What we say about ourselves: a source, ready, RTSP on [`wfd::PORT`].
fn our_information() -> Vec<u8> {
    let [a, b] = wfd::PORT.to_be_bytes();
    vec![0x00, 0x00, 0x06, 0x00, 0x90, a, b, 0x00, 0xc8]
}

pub fn connect(device: &str, address: &str) -> Result<Link> {
    let conn = blocking::Connection::system().map_err(text)?;
    let settings: HashMap<&str, HashMap<&str, Value>> = HashMap::from([
        (
            "connection",
            HashMap::from([
                ("type", Value::from("wifi-p2p")),
                ("id", Value::from("NexusOS screen")),
                ("autoconnect", Value::from(false)),
            ]),
        ),
        (
            "wifi-p2p",
            HashMap::from([
                ("peer", Value::from(address)),
                ("wfd-ies", Value::from(our_information())),
            ]),
        ),
        ("ipv4", HashMap::from([("method", Value::from("auto"))])),
        ("ipv6", HashMap::from([("method", Value::from("ignore"))])),
    ]);
    let path = OwnedObjectPath::try_from(device.to_string()).map_err(text)?;
    let any = OwnedObjectPath::try_from("/".to_string()).map_err(text)?;
    // Kept in memory only: nothing is saved.
    let options = HashMap::from([("persist", Value::from("volatile"))]);
    let (_, active, _): (
        OwnedObjectPath,
        OwnedObjectPath,
        HashMap<String, OwnedValue>,
    ) = conn
        .call_method(
            Some(NM),
            PATH,
            Some(NM),
            "AddAndActivateConnection2",
            &(settings, &path, &any, options),
        )
        .map_err(|e| format!("The screen did not answer: {e}"))?
        .body()
        .deserialize()
        .map_err(text)?;
    let mut link = Link {
        conn: conn.clone(),
        active,
        local: IpAddr::from([0, 0, 0, 0]),
    };
    // Pairing may need a nod on the screen.
    for _ in 0..300 {
        let state: Option<u32> = property(
            &conn,
            link.active.as_str(),
            "org.freedesktop.NetworkManager.Connection.Active",
            "State",
        );
        match state {
            Some(2) => break,
            Some(1) => std::thread::sleep(Duration::from_millis(200)),
            _ => return Err("The screen did not accept the connection.".into()),
        }
    }
    let ip4: OwnedObjectPath = property(
        &conn,
        link.active.as_str(),
        "org.freedesktop.NetworkManager.Connection.Active",
        "Ip4Config",
    )
    .ok_or("no address")?;
    let all: Vec<HashMap<String, OwnedValue>> = property(
        &conn,
        ip4.as_str(),
        "org.freedesktop.NetworkManager.IP4Config",
        "AddressData",
    )
    .ok_or("no address")?;
    link.local = all
        .first()
        .and_then(|a| a.get("address"))
        .and_then(|v| v.downcast_ref::<String>().ok())
        .and_then(|a| a.parse().ok())
        .ok_or("no address")?;
    Ok(link)
}
