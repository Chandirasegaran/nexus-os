//! The few steps that need root. They are done by `nexus-system-helper`, a
//! system service D-Bus starts when asked (see `daemon` and
//! `docs/system-helper.md`). Nothing of the caller's is put into a command:
//! it names interfaces by their index, and the service checks each of them.

use crate::netlink;
use std::{
    io,
    process::{Command, Output, Stdio},
};

/// The only interface the helper creates, fills rules for or removes.
pub const AP_IFACE: &str = "nxap0";
pub const HELPER: &str = "/usr/libexec/nexus-system-helper";
pub const BUS_NAME: &str = "org.nexusos.System1";
pub const BUS_PATH: &str = "/org/nexusos/System1";
/// NetworkManager's name for the profile of our hotspot.
pub const PROFILE: &str = "NexusOS Hotspot";
pub const TABLE: &str = "nexus_hotspot";
/// The table of the distribution's default firewall.
pub const SYSTEM_TABLE: &str = "nexus_filter";

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    ApAdd {
        parent: String,
    },
    ApDel,
    FirewallUp {
        /// The interface the hotspot is on.
        iface: String,
        allow_local: bool,
        upstream: Option<String>,
    },
    FirewallDown,
    Block {
        mac: [u8; 6],
    },
    Unblock {
        mac: [u8; 6],
    },
    KeyboardAuto {
        on: bool,
    },
    /// The light in a mute key.
    MuteLight {
        light: crate::lights::Light,
        muted: bool,
    },
    ChargeLimit {
        percent: u8,
    },
    /// Network boost on or off, leaving out the connections with these UUIDs,
    /// and using the metered ones only if named in `metered`.
    Boost {
        on: bool,
        off: Vec<String>,
        metered: Vec<String>,
    },
    /// Let `peer` (an address, or "private") reach `port` here, until
    /// [`Action::ClosePortFor`] or until this program leaves the bus.
    OpenPortFor {
        peer: String,
        /// "tcp" or "udp".
        protocol: String,
        port: u16,
    },
    ClosePortFor {
        peer: String,
        protocol: String,
        port: u16,
    },
}

pub fn parse_mac(text: &str) -> Option<[u8; 6]> {
    let mut mac = [0; 6];
    let mut parts = text.split(':');
    for byte in &mut mac {
        let part = parts.next()?;
        if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        *byte = u8::from_str_radix(part, 16).ok()?;
    }
    parts.next().is_none().then_some(mac)
}

pub fn format_mac(mac: [u8; 6]) -> String {
    mac.map(|b| format!("{b:02x}")).join(":")
}

/// An interface name that is safe inside a command line and an nft rule.
pub fn interface_name(name: &str) -> bool {
    (1..=15).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
        && !name.starts_with(['-', '.'])
}

/// The rules for joined devices: they get an address, names and the internet,
/// and nothing else of this computer unless `allow_local`.
pub fn ruleset(iface: &str, allow_local: bool, upstream: Option<&str>) -> String {
    let input = if allow_local {
        String::new()
    } else {
        format!(
            "        ct state established,related accept
        udp dport {{ 53, 67, 547 }} accept
        tcp dport 53 accept
        meta l4proto {{ icmp, ipv6-icmp }} accept
        iifname \"{iface}\" drop
"
        )
    };
    let only = upstream.map_or(String::new(), |u| {
        format!("        iifname \"{iface}\" oifname != \"{u}\" drop\n")
    });
    // Declaring before deleting makes the whole file apply at once, whether
    // or not the table was there.
    format!(
        "table inet {TABLE}
delete table inet {TABLE}
table inet {TABLE} {{
    set blocked {{ type ether_addr; }}
    chain input {{
        type filter hook input priority -10; policy accept;
        iifname != \"{iface}\" accept
        ether saddr @blocked drop
{input}    }}
    chain forward {{
        type filter hook forward priority -10; policy accept;
        iifname \"{iface}\" ether saddr @blocked drop
{only}    }}
}}
"
    )
}

/// The distribution's own firewall (`config/security/nftables.conf`) refuses
/// everything coming in and all forwarding. A drop there is final, so the
/// hotspot's interface has to be let through it; [`ruleset`] still decides
/// what joined devices may do.
///
/// The rules name the interface by index too: an index is never used again, so
/// an interface that later gets the same name is not let in by them.
pub fn allow_in_system_firewall(iface: &str, index: u32) -> String {
    let tag = format!("comment \"{TABLE}\"");
    let from = format!("meta iif {index} iifname \"{iface}\"");
    let to = format!("meta oif {index} oifname \"{iface}\"");
    format!(
        "insert rule inet {SYSTEM_TABLE} input {from} accept {tag}
insert rule inet {SYSTEM_TABLE} forward {from} accept {tag}
insert rule inet {SYSTEM_TABLE} forward {to} ct state established,related accept {tag}
"
    )
}

/// Commands removing what [`allow_in_system_firewall`] added, from the output
/// of `nft -a list table` for the system's table.
pub fn remove_from_system_firewall(listing: &str) -> String {
    remove_tagged(listing, TABLE)
}

/// The same for the rules whose comment is `tag`.
pub fn remove_tagged(listing: &str, tag: &str) -> String {
    let tag = format!("comment \"{tag}\"");
    let mut chain = "";
    let mut commands = String::new();
    for line in listing.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("chain ") {
            chain = rest.split_whitespace().next().unwrap_or_default();
        } else if line.contains(&tag)
            && let Some((_, handle)) = line.rsplit_once("# handle ")
            && let Ok(handle) = handle.trim().parse::<u32>()
        {
            commands.push_str(&format!(
                "delete rule inet {SYSTEM_TABLE} {chain} handle {handle}\n"
            ));
        }
    }
    commands
}

/// The index of `name`, if it is one of this machine's interfaces and is an
/// access point on a channel right now. Only such an interface may be opened.
pub fn running_access_point(interfaces: &[netlink::Interface], name: &str) -> Option<u32> {
    interfaces
        .iter()
        .find(|i| i.name == name && i.kind == netlink::IFTYPE_AP && i.frequency.is_some())
        .map(|i| i.index)
}

/// Run a program without blocking the service.
pub async fn run(mut command: Command, input: Option<Vec<u8>>) -> std::io::Result<Output> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("nexus-exec".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            let result = (|| {
                command
                    .stdin(if input.is_some() {
                        Stdio::piped()
                    } else {
                        Stdio::null()
                    })
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                let mut child = command.spawn()?;
                if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
                    std::io::Write::write_all(&mut stdin, &input)?;
                }
                child.wait_with_output()
            })();
            let _ = tx.try_send(result);
        })?;
    rx.recv().await.map_err(std::io::Error::other)?
}

fn index_of(name: &str) -> Result<u32, String> {
    let c = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
    // SAFETY: a valid C string.
    match unsafe { libc::if_nametoindex(c.as_ptr()) } {
        0 => Err(format!(
            "{name} is not there: {}",
            io::Error::last_os_error()
        )),
        index => Ok(index),
    }
}

/// The connection this program asks over, kept for as long as it runs: the
/// service ends the hotspot of a program that has left the bus.
async fn bus() -> zbus::Result<zbus::Connection> {
    static BUS: std::sync::OnceLock<zbus::Connection> = std::sync::OnceLock::new();
    if let Some(conn) = BUS.get() {
        return Ok(conn.clone());
    }
    let conn = zbus::Connection::system().await?;
    Ok(BUS.get_or_init(|| conn).clone())
}

/// Ask the helper service to do `action`. It may ask for a password first.
pub async fn ask(action: &Action) -> Result<(), String> {
    let text = |e: zbus::Error| crate::dbus::reason(&e);
    let conn = bus().await.map_err(text)?;
    let call = |method: &'static str| {
        let conn = &conn;
        move |body: Body| async move {
            let to = (Some(BUS_NAME), BUS_PATH, Some(BUS_NAME), method);
            match body {
                Body::Nothing => conn.call_method(to.0, to.1, to.2, to.3, &()).await,
                Body::Index(i) => conn.call_method(to.0, to.1, to.2, to.3, &(i,)).await,
                Body::Up(i, open, up) => {
                    conn.call_method(to.0, to.1, to.2, to.3, &(i, open, up))
                        .await
                }
                Body::Mac(mac) => {
                    conn.call_method(to.0, to.1, to.2, to.3, &(mac.to_vec(),))
                        .await
                }
                Body::Byte(b) => conn.call_method(to.0, to.1, to.2, to.3, &(b,)).await,
                Body::Flag(b) => conn.call_method(to.0, to.1, to.2, to.3, &(b,)).await,
                Body::Choice(on, off) => {
                    conn.call_method(to.0, to.1, to.2, to.3, &(on, off)).await
                }
                Body::Allowing(on, off, metered) => {
                    conn.call_method(to.0, to.1, to.2, to.3, &(on, off, metered))
                        .await
                }
                Body::Port(peer, protocol, port) => {
                    conn.call_method(to.0, to.1, to.2, to.3, &(peer, protocol, port))
                        .await
                }
            }
            .map(|_| ())
        }
    };
    let result = match action {
        Action::ApAdd { parent } => call("ApAdd")(Body::Index(index_of(parent)?)).await,
        Action::ApDel => call("ApDel")(Body::Nothing).await,
        Action::FirewallUp {
            iface,
            allow_local,
            upstream,
        } => {
            // An upstream that is gone must not turn into "share anything".
            let upstream = upstream.as_deref().map(index_of).transpose()?.unwrap_or(0);
            call("FirewallUp")(Body::Up(index_of(iface)?, *allow_local, upstream)).await
        }
        Action::FirewallDown => call("FirewallDown")(Body::Nothing).await,
        Action::Block { mac } => call("Block")(Body::Mac(*mac)).await,
        Action::Unblock { mac } => call("Unblock")(Body::Mac(*mac)).await,
        Action::ChargeLimit { percent } => call("SetChargeLimit")(Body::Byte(*percent)).await,
        Action::KeyboardAuto { on } => call("SetKeyboardAuto")(Body::Flag(*on)).await,
        // Switching off also works with a helper from before an update, which
        // stays for as long as it has rules loaded.
        Action::Boost { on: false, off, .. } => {
            call("SetBoost")(Body::Choice(false, off.clone())).await
        }
        Action::Boost { on, off, metered } => {
            call("SetBoostAllowing")(Body::Allowing(*on, off.clone(), metered.clone())).await
        }
        Action::MuteLight { light, muted } => {
            let method = match light {
                crate::lights::Light::Microphone => "SetMicrophoneLight",
                crate::lights::Light::Speaker => "SetSpeakerLight",
            };
            call(method)(Body::Flag(*muted)).await
        }
        Action::OpenPortFor {
            peer,
            protocol,
            port,
        } => call("OpenPortFor")(Body::Port(peer.clone(), protocol.clone(), *port)).await,
        Action::ClosePortFor {
            peer,
            protocol,
            port,
        } => call("ClosePortFor")(Body::Port(peer.clone(), protocol.clone(), *port)).await,
    };
    result.map_err(text)
}

enum Body {
    Nothing,
    Index(u32),
    Up(u32, bool, u32),
    Mac([u8; 6]),
    Byte(u8),
    Flag(bool),
    Choice(bool, Vec<String>),
    Allowing(bool, Vec<String>, Vec<String>),
    Port(String, String, u16),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_addresses_and_names_are_checked() {
        assert_eq!(
            parse_mac("aa:bb:cc:00:11:22"),
            Some([0xaa, 0xbb, 0xcc, 0, 0x11, 0x22])
        );
        for bad in [
            "aa:bb:cc:00:11",
            "aa:bb:cc:00:11:22:33",
            "+a:bb:cc:00:11:22",
        ] {
            assert_eq!(parse_mac(bad), None, "{bad}");
        }
        for bad in [
            "",
            "a b",
            "a;b",
            "../x",
            "-h",
            "x\"y",
            "a{b}",
            "0123456789abcdef",
        ] {
            assert!(!interface_name(bad), "{bad}");
        }
        assert!(interface_name("wlan0") && interface_name("enx0a1b2c.5"));
    }

    #[test]
    fn our_rules_in_the_system_firewall_are_found_again() {
        let added = allow_in_system_firewall("nxap0", 7);
        assert_eq!(added.lines().count(), 3);
        let listing = "table inet nexus_filter { # handle 1
    chain input { # handle 1
        type filter hook input priority filter; policy drop;
        iifname \"nxap0\" accept comment \"nexus_hotspot\" # handle 9
        iif \"lo\" accept # handle 3
    }
    chain forward { # handle 2
        iifname \"nxap0\" accept comment \"nexus_hotspot\" # handle 10
    }
}";
        assert_eq!(
            remove_from_system_firewall(listing),
            "delete rule inet nexus_filter input handle 9\n\
             delete rule inet nexus_filter forward handle 10\n"
        );
    }

    #[test]
    fn only_a_running_access_point_is_opened() {
        let interface = |index, name: &str, kind, frequency| netlink::Interface {
            index,
            name: name.into(),
            wiphy: 0,
            kind,
            mac: [0; 6],
            frequency,
        };
        let all = [
            // The normal Wi-Fi card, joined to a network.
            interface(3, "wlan0", netlink::IFTYPE_STATION, Some(2437)),
            // Created but not started, or already stopped.
            interface(4, "nxap1", netlink::IFTYPE_AP, None),
            interface(5, "nxap0", netlink::IFTYPE_AP, Some(2437)),
        ];
        assert_eq!(running_access_point(&all, "wlan0"), None);
        assert_eq!(running_access_point(&all, "nxap1"), None);
        assert_eq!(running_access_point(&all, "eth0"), None);
        assert_eq!(running_access_point(&all, "nxap0"), Some(5));
    }

    #[test]
    fn joined_devices_are_shut_out_by_default() {
        let rules = ruleset("nxap0", false, None);
        assert!(rules.contains("iifname \"nxap0\" drop"));
        assert!(rules.contains("delete table inet nexus_hotspot"));
        assert!(!ruleset("nxap0", true, None).contains("udp dport"));
        // A card used directly is shut out the same way.
        assert!(ruleset("wlan0", false, None).contains("iifname \"wlan0\" drop"));
        assert!(ruleset("nxap0", false, Some("eth0")).contains("oifname != \"eth0\" drop"));
    }
}
