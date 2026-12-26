//! A port opened through the system firewall for a program of NexusOS: casting,
//! to the one chosen device. The remote desktop server has rules of its own,
//! bound to the networks marked as private (`remote.rs`). Only the checks and the rule text are here; `daemon` applies them.

use std::net::IpAddr;

/// The programs that may ask. The helper compares the caller's executable.
pub const PROGRAMS: [&str; 1] = ["/usr/libexec/nexus-castd"];
/// Marks our rules in the system's table.
pub const TAG: &str = "nexus_port";
/// Ports open at one time, for all callers together.
pub const MOST: usize = 16;

const PRIVATE_V4: &str = "{ 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16 }";
const PRIVATE_V6: &str = "{ fc00::/7, fe80::/10 }";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Tcp,
    Udp,
}

impl Protocol {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

/// Who may come in: one address, or every private network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    One(IpAddr),
    Private,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Port {
    pub peer: Peer,
    pub protocol: Protocol,
    pub port: u16,
}

/// Whether `address` can only be on a network close by.
pub fn private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(a) => a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => v4.is_private() || v4.is_link_local(),
            None => a.is_unique_local() || a.is_unicast_link_local(),
        },
    }
}

/// `peer` is a private address or `private`; `protocol` is `tcp` or `udp`;
/// the port is not one reserved for system services.
pub fn parse(peer: &str, protocol: &str, port: u16) -> Result<Port, &'static str> {
    let peer = if peer == "private" {
        Peer::Private
    } else {
        let address: IpAddr = peer.parse().map_err(|_| "not an address")?;
        if !private(address) {
            return Err("only an address of a private network");
        }
        Peer::One(address.to_canonical())
    };
    let protocol = match protocol {
        "tcp" => Protocol::Tcp,
        "udp" => Protocol::Udp,
        _ => return Err("tcp or udp"),
    };
    if port < 1024 {
        return Err("ports from 1024 only");
    }
    Ok(Port {
        peer,
        protocol,
        port,
    })
}

/// The rules for `ports` in the system's table `table`. Everything in them is
/// written from parsed values, never from a caller's text.
pub fn rules<'a>(table: &str, ports: impl IntoIterator<Item = &'a Port>) -> String {
    let mut out = String::new();
    for port in ports {
        let from = match port.peer {
            Peer::One(IpAddr::V4(a)) => vec![format!("ip saddr {a}")],
            Peer::One(IpAddr::V6(a)) => vec![format!("ip6 saddr {a}")],
            Peer::Private => vec![
                format!("ip saddr {PRIVATE_V4}"),
                format!("ip6 saddr {PRIVATE_V6}"),
            ],
        };
        for from in from {
            out.push_str(&format!(
                "insert rule inet {table} input {from} {} dport {} accept comment \"{TAG}\"\n",
                port.protocol.name(),
                port.port
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_addresses_and_high_ports() {
        for good in [
            "192.168.1.7",
            "10.0.0.2",
            "169.254.3.4",
            "fd00::1",
            "private",
        ] {
            assert!(parse(good, "tcp", 8000).is_ok(), "{good}");
        }
        for bad in [
            "8.8.8.8",
            "127.0.0.1",
            "0.0.0.0",
            "2001:db8::1",
            "::ffff:8.8.8.8",
            "192.168.1.0/24",
            "any",
            "1.2.3.4; flush ruleset",
        ] {
            assert!(parse(bad, "tcp", 8000).is_err(), "{bad}");
        }
        assert!(parse("private", "sctp", 8000).is_err());
        assert!(parse("private", "tcp", 22).is_err());
    }

    #[test]
    fn rules_name_the_peer_the_protocol_and_the_port() {
        let one = parse("::ffff:192.168.1.7", "udp", 5004).unwrap();
        assert_eq!(
            rules("t", [&one]),
            "insert rule inet t input ip saddr 192.168.1.7 udp dport 5004 accept comment \"nexus_port\"\n"
        );
        let all = parse("private", "tcp", 3389).unwrap();
        assert_eq!(rules("t", [&all]).lines().count(), 2);
    }
}
