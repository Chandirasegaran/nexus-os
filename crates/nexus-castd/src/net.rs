//! Addresses, random names and the firewall.

use crate::{Result, text};
use nexus_system::helper::{self, Action};
use std::{
    io::Read,
    net::{IpAddr, SocketAddr, UdpSocket},
};

pub use nexus_system::ports::private;

/// The address of this computer on the way to `peer`. Nothing is sent.
pub fn local_for(peer: IpAddr) -> Result<IpAddr> {
    let any: SocketAddr = match peer {
        IpAddr::V4(_) => "0.0.0.0:0".parse(),
        IpAddr::V6(_) => "[::]:0".parse(),
    }
    .map_err(text)?;
    let socket = UdpSocket::bind(any).map_err(text)?;
    socket.connect((peer, 9)).map_err(text)?;
    Ok(socket.local_addr().map_err(text)?.ip())
}

/// 128 random bits in hex.
pub fn token() -> Result<String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(text)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A port held open in the firewall until this is dropped. The helper also
/// closes it when this program leaves the bus.
pub struct Hole {
    peer: String,
    protocol: &'static str,
    port: u16,
}

impl Hole {
    /// `peer` is one address, or "private". Without the system helper (a system
    /// without our firewall) there is nothing to open.
    pub fn open(peer: &str, protocol: &'static str, port: u16) -> Result<Self> {
        let ask = Action::OpenPortFor {
            peer: peer.into(),
            protocol: protocol.into(),
            port,
        };
        match async_block(helper::ask(&ask)) {
            Ok(()) => {}
            Err(e) if missing(&e) => {}
            Err(e) => return Err(format!("The firewall stayed closed: {e}")),
        }
        Ok(Self {
            peer: peer.into(),
            protocol,
            port,
        })
    }
}

impl Drop for Hole {
    fn drop(&mut self) {
        let close = Action::ClosePortFor {
            peer: self.peer.clone(),
            protocol: self.protocol.into(),
            port: self.port,
        };
        let _ = async_block(helper::ask(&close));
    }
}

/// Whether the error says there is no helper on this system at all.
fn missing(error: &str) -> bool {
    [
        "ServiceUnknown",
        "was not provided",
        "No such file",
        "not activatable",
    ]
    .iter()
    .any(|m| error.contains(m))
}

fn async_block<T>(future: impl Future<Output = T>) -> T {
    zbus::block_on(future)
}
