//! The little of netlink and nl80211 we need: what a Wi-Fi chip can do, a
//! second interface for the hotspot, who has joined it, and channel changes.

use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

const NETLINK_GENERIC: i32 = 16;
pub const NETLINK_UEVENT: i32 = 15;
const NLM_F_REQUEST: u16 = 1;
const NLM_F_ACK: u16 = 4;
const NLM_F_DUMP: u16 = 0x300;
const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const SOL_NETLINK: i32 = 270;
const NETLINK_ADD_MEMBERSHIP: i32 = 1;

pub const CMD_GET_WIPHY: u8 = 1;
pub const CMD_GET_INTERFACE: u8 = 5;
pub const CMD_NEW_INTERFACE: u8 = 7;
pub const CMD_DEL_INTERFACE: u8 = 8;
pub const CMD_GET_STATION: u8 = 17;
pub const CMD_NEW_STATION: u8 = 19;
pub const CMD_DEL_STATION: u8 = 20;

pub const ATTR_WIPHY: u16 = 1;
pub const ATTR_IFINDEX: u16 = 3;
pub const ATTR_IFNAME: u16 = 4;
pub const ATTR_IFTYPE: u16 = 5;
pub const ATTR_MAC: u16 = 6;
const ATTR_STA_INFO: u16 = 21;
const ATTR_SUPPORTED_IFTYPES: u16 = 32;
const ATTR_WIPHY_FREQ: u16 = 38;
const ATTR_COMBINATIONS: u16 = 120;
const ATTR_SPLIT_DUMP: u16 = 174;
pub const IFTYPE_STATION: u32 = 2;
pub const IFTYPE_AP: u32 = 3;

/// Attributes of one message: (type, payload).
pub fn attributes(mut data: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        if data.len() < 4 {
            return None;
        }
        let len = u16::from_ne_bytes([data[0], data[1]]) as usize;
        let kind = u16::from_ne_bytes([data[2], data[3]]) & 0x3fff;
        if len < 4 || len > data.len() {
            return None;
        }
        let payload = &data[4..len];
        data = &data[((len + 3) & !3).min(data.len())..];
        Some((kind, payload))
    })
}

pub fn attribute(data: &[u8], wanted: u16) -> Option<&[u8]> {
    attributes(data).find(|a| a.0 == wanted).map(|a| a.1)
}

fn u32_of(data: &[u8]) -> Option<u32> {
    Some(u32::from_ne_bytes(data.get(..4)?.try_into().ok()?))
}

fn u64_of(data: &[u8]) -> Option<u64> {
    Some(u64::from_ne_bytes(data.get(..8)?.try_into().ok()?))
}

pub fn put(out: &mut Vec<u8>, kind: u16, payload: &[u8]) {
    out.extend_from_slice(&((payload.len() + 4) as u16).to_ne_bytes());
    out.extend_from_slice(&kind.to_ne_bytes());
    out.extend_from_slice(payload);
    out.resize((out.len() + 3) & !3, 0);
}

/// A netlink socket. `groups` is the legacy multicast mask.
pub fn socket(protocol: i32, groups: u32, nonblocking: bool) -> io::Result<OwnedFd> {
    let flags =
        libc::SOCK_RAW | libc::SOCK_CLOEXEC | if nonblocking { libc::SOCK_NONBLOCK } else { 0 };
    // SAFETY: plain system calls on a descriptor we own from here on.
    unsafe {
        let fd = libc::socket(libc::AF_NETLINK, flags, protocol);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        let mut address: libc::sockaddr_nl = std::mem::zeroed();
        address.nl_family = libc::AF_NETLINK as u16;
        address.nl_groups = groups;
        if libc::bind(
            fd.as_raw_fd(),
            (&raw const address).cast(),
            size_of::<libc::sockaddr_nl>() as u32,
        ) < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(fd)
    }
}

pub fn receive(fd: &OwnedFd, buffer: &mut [u8]) -> io::Result<usize> {
    // SAFETY: the buffer is valid for its length.
    let n = unsafe { libc::recv(fd.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len(), 0) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(n as usize)
    }
}

/// The messages in one datagram: (type, payload after the netlink header).
fn messages(mut data: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let len = u32_of(data)? as usize;
        if len < 16 || len > data.len() {
            return None;
        }
        let kind = u16::from_ne_bytes([data[4], data[5]]);
        let payload = &data[16..len];
        data = &data[((len + 3) & !3).min(data.len())..];
        Some((kind, payload))
    })
}

fn send(fd: &OwnedFd, kind: u16, flags: u16, command: u8, attrs: &[u8]) -> io::Result<()> {
    let mut message = Vec::with_capacity(20 + attrs.len());
    message.extend_from_slice(&((20 + attrs.len()) as u32).to_ne_bytes());
    message.extend_from_slice(&kind.to_ne_bytes());
    message.extend_from_slice(&flags.to_ne_bytes());
    message.extend_from_slice(&[0; 8]);
    message.extend_from_slice(&[command, 1, 0, 0]);
    message.extend_from_slice(attrs);
    // SAFETY: the message is valid for its length; address zero is the kernel.
    let n = unsafe { libc::send(fd.as_raw_fd(), message.as_ptr().cast(), message.len(), 0) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Send and collect the reply payloads (after the generic netlink header).
fn request(
    fd: &OwnedFd,
    kind: u16,
    flags: u16,
    command: u8,
    attrs: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    send(fd, kind, NLM_F_REQUEST | flags, command, attrs)?;
    let mut replies = Vec::new();
    let mut buffer = vec![0; 32 * 1024];
    loop {
        let n = receive(fd, &mut buffer)?;
        for (kind, payload) in messages(&buffer[..n]) {
            match kind {
                NLMSG_DONE => return Ok(replies),
                NLMSG_ERROR => {
                    let code = u32_of(payload).unwrap_or(0) as i32;
                    return if code == 0 {
                        Ok(replies)
                    } else {
                        Err(io::Error::from_raw_os_error(-code))
                    };
                }
                _ => {
                    if payload.len() >= 4 {
                        replies.push(payload[4..].to_vec());
                    }
                    if flags & (NLM_F_DUMP | NLM_F_ACK) == 0 {
                        return Ok(replies);
                    }
                }
            }
        }
    }
}

/// One set of interfaces a chip can run at once.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Combination {
    /// (most of these, interface types)
    pub limits: Vec<(u32, Vec<u32>)>,
    pub max_interfaces: u32,
    pub channels: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wiphy {
    pub ap: bool,
    pub combinations: Vec<Combination>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    pub index: u32,
    pub name: String,
    pub wiphy: u32,
    pub kind: u32,
    pub mac: [u8; 6],
    /// MHz, when on a channel.
    pub frequency: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    pub mac: [u8; 6],
    /// From the station's side: what it received and sent.
    pub rx: u64,
    pub tx: u64,
}

/// Channels available when a station and an access point run together, or
/// `None` when the chip cannot do both.
pub fn station_and_ap(combinations: &[Combination]) -> Option<u32> {
    let fits = |c: &Combination| {
        c.max_interfaces >= 2
            && c.limits.iter().enumerate().any(|(i, (max_a, a))| {
                *max_a >= 1
                    && a.contains(&IFTYPE_STATION)
                    && c.limits.iter().enumerate().any(|(j, (max_b, b))| {
                        b.contains(&IFTYPE_AP) && *max_b >= if i == j { 2 } else { 1 }
                    })
            })
    };
    combinations
        .iter()
        .filter(|c| fits(c))
        .map(|c| c.channels)
        .max()
}

fn combination(data: &[u8]) -> Combination {
    let mut out = Combination::default();
    for (kind, payload) in attributes(data) {
        match kind {
            1 => {
                for (_, limit) in attributes(payload) {
                    let max = attribute(limit, 1).and_then(u32_of).unwrap_or(0);
                    let types = attribute(limit, 2)
                        .map(|t| attributes(t).map(|a| u32::from(a.0)).collect())
                        .unwrap_or_default();
                    out.limits.push((max, types));
                }
            }
            2 => out.max_interfaces = u32_of(payload).unwrap_or(0),
            4 => out.channels = u32_of(payload).unwrap_or(0),
            _ => {}
        }
    }
    out
}

fn mac_of(data: &[u8]) -> [u8; 6] {
    data.try_into().unwrap_or_default()
}

pub struct Nl80211 {
    fd: OwnedFd,
    family: u16,
    mlme: Option<u32>,
}

impl Nl80211 {
    /// Fails on a kernel without Wi-Fi support.
    pub fn open() -> io::Result<Self> {
        let fd = socket(NETLINK_GENERIC, 0, false)?;
        let mut attrs = Vec::new();
        put(&mut attrs, 2, b"nl80211\0");
        // GENL_ID_CTRL, CTRL_CMD_GETFAMILY
        let reply = request(&fd, 16, NLM_F_ACK, 3, &attrs)?;
        let data = reply.first().ok_or(io::ErrorKind::NotFound)?;
        let family = attribute(data, 1)
            .and_then(|f| Some(u16::from_ne_bytes(f.get(..2)?.try_into().ok()?)))
            .ok_or(io::ErrorKind::NotFound)?;
        let mlme = attribute(data, 7).and_then(|groups| {
            attributes(groups)
                .find(|(_, g)| attribute(g, 1) == Some(b"mlme\0"))
                .and_then(|(_, g)| attribute(g, 2).and_then(u32_of))
        });
        Ok(Self { fd, family, mlme })
    }

    pub fn interfaces(&self) -> io::Result<Vec<Interface>> {
        let replies = request(&self.fd, self.family, NLM_F_DUMP, CMD_GET_INTERFACE, &[])?;
        Ok(replies
            .iter()
            .filter_map(|data| {
                let name = attribute(data, ATTR_IFNAME)?;
                Some(Interface {
                    index: attribute(data, ATTR_IFINDEX).and_then(u32_of)?,
                    name: String::from_utf8_lossy(name.strip_suffix(&[0]).unwrap_or(name)).into(),
                    wiphy: attribute(data, ATTR_WIPHY).and_then(u32_of)?,
                    kind: attribute(data, ATTR_IFTYPE).and_then(u32_of)?,
                    mac: attribute(data, ATTR_MAC).map(mac_of).unwrap_or_default(),
                    frequency: attribute(data, ATTR_WIPHY_FREQ).and_then(u32_of),
                })
            })
            .collect())
    }

    pub fn interface(&self, name: &str) -> Option<Interface> {
        self.interfaces().ok()?.into_iter().find(|i| i.name == name)
    }

    pub fn wiphy(&self, index: u32) -> io::Result<Wiphy> {
        let mut attrs = Vec::new();
        put(&mut attrs, ATTR_WIPHY, &index.to_ne_bytes());
        put(&mut attrs, ATTR_SPLIT_DUMP, &[]);
        let replies = request(&self.fd, self.family, NLM_F_DUMP, CMD_GET_WIPHY, &attrs)?;
        let mut wiphy = Wiphy::default();
        for data in replies {
            if attribute(&data, ATTR_WIPHY).and_then(u32_of) != Some(index) {
                continue;
            }
            if let Some(types) = attribute(&data, ATTR_SUPPORTED_IFTYPES) {
                wiphy.ap |= attributes(types).any(|a| u32::from(a.0) == IFTYPE_AP);
            }
            if let Some(list) = attribute(&data, ATTR_COMBINATIONS) {
                wiphy
                    .combinations
                    .extend(attributes(list).map(|(_, c)| combination(c)));
            }
        }
        Ok(wiphy)
    }

    pub fn stations(&self, ifindex: u32) -> io::Result<Vec<Station>> {
        let mut attrs = Vec::new();
        put(&mut attrs, ATTR_IFINDEX, &ifindex.to_ne_bytes());
        let replies = request(&self.fd, self.family, NLM_F_DUMP, CMD_GET_STATION, &attrs)?;
        Ok(replies
            .iter()
            .filter_map(|data| {
                let info = attribute(data, ATTR_STA_INFO)?;
                let bytes = |wide: u16, narrow: u16| {
                    attribute(info, wide)
                        .and_then(u64_of)
                        .or_else(|| attribute(info, narrow).and_then(u32_of).map(u64::from))
                        .unwrap_or(0)
                };
                Some(Station {
                    mac: mac_of(attribute(data, ATTR_MAC)?),
                    // The kernel counts from our side.
                    rx: bytes(24, 3),
                    tx: bytes(23, 2),
                })
            })
            .collect())
    }

    /// Run a command that changes something; needs `CAP_NET_ADMIN`.
    pub fn change(&self, command: u8, attrs: &[u8]) -> io::Result<()> {
        request(&self.fd, self.family, NLM_F_ACK, command, attrs).map(|_| ())
    }

    /// A socket that becomes readable when stations or channels change.
    pub fn events(&self) -> io::Result<OwnedFd> {
        let group = self.mlme.ok_or(io::ErrorKind::NotFound)?;
        let fd = socket(NETLINK_GENERIC, 0, true)?;
        // SAFETY: a valid descriptor and a four byte option.
        let result = unsafe {
            libc::setsockopt(
                fd.as_raw_fd(),
                SOL_NETLINK,
                NETLINK_ADD_MEMBERSHIP,
                (&raw const group).cast(),
                4,
            )
        };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(fd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(limits: &[(u32, &[u32])], max: u32, channels: u32) -> Combination {
        Combination {
            limits: limits.iter().map(|(n, t)| (*n, t.to_vec())).collect(),
            max_interfaces: max,
            channels,
        }
    }

    #[test]
    fn attributes_round_trip_with_padding() {
        let mut out = Vec::new();
        put(&mut out, 4, b"wlan0\0");
        put(&mut out, 3, &7u32.to_ne_bytes());
        let all: Vec<_> = attributes(&out).collect();
        assert_eq!(all.len(), 2);
        assert_eq!(attribute(&out, 3).and_then(u32_of), Some(7));
        assert_eq!(attributes(&[9, 0, 1, 0]).count(), 0, "truncated");
    }

    #[test]
    fn which_chips_can_share_while_connected() {
        // Intel: one station, one AP or P2P, on one channel.
        let intel = combo(&[(1, &[2]), (1, &[3, 9])], 3, 1);
        assert_eq!(station_and_ap(&[intel]), Some(1));
        // Both from one pool needs room for two.
        assert_eq!(station_and_ap(&[combo(&[(2, &[2, 3])], 2, 1)]), Some(1));
        assert_eq!(station_and_ap(&[combo(&[(1, &[2, 3])], 2, 1)]), None);
        assert_eq!(station_and_ap(&[combo(&[(1, &[2])], 1, 1)]), None);
        assert_eq!(station_and_ap(&[]), None);
    }
}
