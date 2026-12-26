//! Network boost: which connections can be used together, and the routing that
//! does it (docs/network-boost.md). Nothing here runs anything: the desktop
//! asks what is possible, the root helper (`daemon::boost`) carries it out.
//!
//! The main routing table is never touched. Ours are a few policy rules and
//! tables of our own, so removing them gives back exactly what was there.

use std::net::Ipv4Addr;

use zbus::zvariant::OwnedValue;

use crate::{
    dbus::{Objects, Props, get},
    helper::interface_name,
};

/// Our rules have the priorities `PRIORITY..=PRIORITY + 3`.
pub const PRIORITY: u32 = 30000;
/// The table that shares out new connections. A connection's own table is
/// `OWN_TABLES` + the interface index.
pub const TABLE: u32 = 21000;
pub const OWN_TABLES: u32 = 22000;
/// There while Boost is on; everyone may read it.
pub const MARK: &str = "/run/nexus-system/boost";

/// Never shared out: they go the way they went before (private networks,
/// link-local, carrier NAT, multicast).
const LOCAL: [&str; 6] = [
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "169.254.0.0/16",
    "100.64.0.0/10",
    "224.0.0.0/4",
];

const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const IP4: &str = "org.freedesktop.NetworkManager.IP4Config";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";

/// A connection that is up, has a gateway and is not metered.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub name: String,
    pub address: Ipv4Addr,
    pub prefix: u32,
    pub gateway: Ipv4Addr,
    /// NetworkManager reached the internet through it: no sign-in page, not
    /// only a local network.
    pub internet: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reading {
    pub links: Vec<Link>,
    /// Ethernet, Wi-Fi, Bluetooth and modem interfaces, connected or not.
    pub hardware: Vec<String>,
    pub vpn: bool,
}

impl Reading {
    /// The connections new traffic may be shared between. Two with the same
    /// gateway and subnet count once: most likely the same router, which gains
    /// nothing.
    pub fn spread(&self) -> Vec<&Link> {
        let mut out: Vec<&Link> = Vec::new();
        for link in self.links.iter().filter(|l| l.internet) {
            if !out
                .iter()
                .any(|o| (o.gateway, o.prefix) == (link.gateway, link.prefix))
            {
                out.push(link);
            }
        }
        out
    }

    pub fn available(&self) -> bool {
        !self.vpn && self.spread().len() >= 2
    }
}

/// From NetworkManager's `GetManagedObjects`.
pub fn read(objects: &Objects) -> Reading {
    let mut reading = Reading::default();
    for interfaces in objects.values() {
        if let Some(active) = interfaces.get(ACTIVE) {
            let kind: String = get(active, "Type").unwrap_or_default();
            if get::<bool>(active, "Vpn") == Some(true)
                || matches!(kind.as_str(), "vpn" | "wireguard")
            {
                reading.vpn = true;
            }
        }
        let Some(device) = interfaces.get(DEVICE) else {
            continue;
        };
        // Ethernet, Wi-Fi, Bluetooth, modem.
        if !matches!(get::<u32>(device, "DeviceType"), Some(1 | 2 | 5 | 8)) {
            continue;
        }
        // A modem's addresses are on another interface than the device's.
        let name: String = get::<String>(device, "IpInterface")
            .filter(|n| !n.is_empty())
            .or_else(|| get(device, "Interface"))
            .unwrap_or_default();
        if !interface_name(&name) {
            continue;
        }
        reading.hardware.push(name.clone());
        // 100 activated; 1 and 3 are metered, said or guessed.
        if get::<u32>(device, "State") != Some(100)
            || matches!(get::<u32>(device, "Metered"), Some(1 | 3))
        {
            continue;
        }
        let Some(config) = get::<zbus::zvariant::OwnedObjectPath>(device, "Ip4Config")
            .and_then(|p| objects.get(&p)?.get(IP4))
        else {
            continue;
        };
        let Some((address, prefix)) = first_address(config) else {
            continue;
        };
        let Some(gateway) =
            get::<String>(config, "Gateway").and_then(|g| g.parse::<Ipv4Addr>().ok())
        else {
            continue;
        };
        reading.links.push(Link {
            name,
            address,
            prefix,
            gateway,
            internet: get::<u32>(device, "Ip4Connectivity") == Some(4),
        });
    }
    reading.links.sort_by(|a, b| a.name.cmp(&b.name));
    reading.hardware.sort();
    reading
}

fn first_address(config: &Props) -> Option<(Ipv4Addr, u32)> {
    let all: Vec<std::collections::HashMap<String, OwnedValue>> = get(config, "AddressData")?;
    let first = all.first()?;
    Some((
        get::<String>(first, "address")?.parse().ok()?,
        get(first, "prefix")?,
    ))
}

/// What has to be in the kernel.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    /// Arguments of `ip -4 route replace`.
    pub routes: Vec<String>,
    /// Priority and the rest of the rule, as `ip rule` prints it.
    pub rules: Vec<(u32, String)>,
}

/// `links` are connections with their interface index. New connections are
/// shared between those in `spread`; with fewer than two nothing is shared,
/// and only the connections already running keep their way.
pub fn plan(links: &[(u32, &Link)], spread: &[&Link]) -> Plan {
    let mut plan = Plan::default();
    if links.is_empty() {
        return plan;
    }
    // Every route the main table has stays first, except its default route.
    plan.rules
        .push((PRIORITY, "from all lookup main suppress_prefixlength 0".into()));
    for net in LOCAL {
        plan.rules
            .push((PRIORITY + 1, format!("from all to {net} lookup main")));
    }
    // A connection that has its address stays on its line.
    for (index, link) in links {
        let table = OWN_TABLES + index;
        plan.routes.push(format!(
            "default via {} dev {} onlink table {table}",
            link.gateway, link.name
        ));
        plan.rules
            .push((PRIORITY + 2, format!("from {} lookup {table}", link.address)));
    }
    if spread.len() >= 2 {
        let hops: String = spread
            .iter()
            .map(|l| format!(" nexthop via {} dev {} onlink", l.gateway, l.name))
            .collect();
        plan.routes.push(format!("default table {TABLE}{hops}"));
        // Only what this computer itself starts: not the hotspot's devices,
        // containers or virtual machines, whose address translation must not
        // move from one line to another.
        plan.rules
            .push((PRIORITY + 3, format!("from all iif lo lookup {TABLE}")));
    }
    plan
}

/// The lines of `ip -4 rule show` as priority and rule.
pub fn rules(listing: &str) -> impl Iterator<Item = (u32, &str)> {
    listing.lines().filter_map(|line| {
        let (priority, rule) = line.split_once(':')?;
        Some((priority.trim().parse().ok()?, rule.trim()))
    })
}

pub fn ours(priority: u32) -> bool {
    (PRIORITY..=PRIORITY + 3).contains(&priority)
}

/// Whether somebody else steers traffic too: a policy rule that is neither the
/// kernel's nor ours, or a default route through something that is no network
/// card. That is a VPN or the like, and Boost stays out of its way.
pub fn steered(rule_listing: &str, default_routes: &str, hardware: &[String]) -> bool {
    let foreign = rules(rule_listing).any(|(p, _)| !matches!(p, 0 | 32766 | 32767) && !ours(p));
    let mut words = default_routes.split_whitespace();
    let mut tunnel = false;
    while let Some(word) = words.next() {
        if word == "dev" {
            tunnel |= words.next().is_none_or(|d| !hardware.iter().any(|h| h == d));
        }
    }
    foreign || tunnel
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedObjectPath, Value};

    fn link(name: &str, third: u8, internet: bool) -> Link {
        Link {
            name: name.into(),
            address: Ipv4Addr::new(192, 168, third, 50),
            prefix: 24,
            gateway: Ipv4Addr::new(192, 168, third, 1),
            internet,
        }
    }

    fn value(v: Value) -> OwnedValue {
        v.try_into().unwrap()
    }

    fn add(objects: &mut Objects, path: &str, interface: &str, props: Vec<(&str, Value)>) {
        let props = props
            .into_iter()
            .map(|(k, v)| (k.to_owned(), value(v)))
            .collect();
        objects
            .entry(OwnedObjectPath::try_from(path).unwrap())
            .or_default()
            .insert(interface.into(), props);
    }

    fn device(objects: &mut Objects, n: u8, kind: u32, metered: u32, internet: u32) {
        let config = format!("/ip/{n}");
        add(
            objects,
            &format!("/dev/{n}"),
            DEVICE,
            vec![
                ("DeviceType", kind.into()),
                ("State", 100u32.into()),
                ("Interface", format!("eth{n}").into()),
                ("Metered", metered.into()),
                ("Ip4Connectivity", internet.into()),
                (
                    "Ip4Config",
                    zbus::zvariant::ObjectPath::try_from(config.as_str())
                        .unwrap()
                        .into(),
                ),
            ],
        );
        let address: HashMap<String, Value> = HashMap::from([
            ("address".into(), format!("10.0.{n}.2").into()),
            ("prefix".into(), 24u32.into()),
        ]);
        add(
            objects,
            &config,
            IP4,
            vec![
                ("Gateway", format!("10.0.{n}.1").into()),
                ("AddressData", vec![address].into()),
            ],
        );
    }

    #[test]
    fn metered_offline_and_signed_out_lines_are_left_out() {
        let mut objects = Objects::new();
        device(&mut objects, 1, 1, 2, 4);
        device(&mut objects, 2, 2, 4, 4);
        device(&mut objects, 3, 1, 1, 4); // metered
        device(&mut objects, 4, 1, 3, 4); // guessed metered
        device(&mut objects, 5, 1, 2, 2); // sign-in page
        device(&mut objects, 6, 14, 2, 4); // not a network card
        let reading = read(&objects);
        let names: Vec<&str> = reading.spread().iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["eth1", "eth2"]);
        assert_eq!(reading.links.len(), 3, "the portal keeps what runs on it");
        assert!(reading.available());

        add(
            &mut objects,
            "/active/1",
            ACTIVE,
            vec![("Type", "wireguard".into())],
        );
        assert!(!read(&objects).available(), "never beside a VPN");
    }

    #[test]
    fn one_router_twice_is_one_line() {
        let reading = Reading {
            links: vec![link("eth0", 1, true), link("wlan0", 1, true)],
            ..Reading::default()
        };
        assert!(!reading.available());
        let reading = Reading {
            links: vec![link("eth0", 1, true), link("wlan0", 2, false)],
            ..Reading::default()
        };
        assert!(!reading.available(), "one of them has no internet");
    }

    #[test]
    fn the_plan_shares_only_new_traffic_of_this_computer() {
        let (a, b) = (link("eth0", 1, true), link("wlan0", 2, true));
        let full = plan(&[(2, &a), (3, &b)], &[&a, &b]);
        assert_eq!(
            full.routes,
            [
                "default via 192.168.1.1 dev eth0 onlink table 22002",
                "default via 192.168.2.1 dev wlan0 onlink table 22003",
                "default table 21000 nexthop via 192.168.1.1 dev eth0 onlink \
                 nexthop via 192.168.2.1 dev wlan0 onlink",
            ]
        );
        assert!(full.rules.contains(&(30002, "from 192.168.2.50 lookup 22003".into())));
        assert!(full.rules.contains(&(30003, "from all iif lo lookup 21000".into())));
        assert!(full.rules.iter().all(|r| ours(r.0)));
        assert!(full.routes.iter().all(|r| r.contains("table")), "main stays");

        // Switched off: what runs keeps its line, nothing new is shared.
        let after = plan(&[(2, &a), (3, &b)], &[]);
        assert!(after.rules.iter().all(|r| r.0 != 30003));
        assert!(after.rules.iter().any(|r| r.0 == 30002));
        assert_eq!(plan(&[], &[]), Plan::default());
    }

    #[test]
    fn another_hand_on_the_routes_is_seen() {
        let hardware = ["eth0".to_owned(), "wlan0".to_owned()];
        let plain = "0:\tfrom all lookup local\n30000:\tfrom all lookup main suppress_prefixlength 0\n\
                     32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
        let routes = "default via 192.168.1.1 dev eth0 proto dhcp metric 100\n\
                      default via 192.168.2.1 dev wlan0 proto dhcp metric 600\n";
        assert!(!steered(plain, routes, &hardware));
        // wg-quick and Tailscale.
        for rule in ["32764:\tfrom all lookup main suppress_prefixlength 0", "5270:\tfrom all lookup 52"] {
            assert!(steered(&format!("{plain}{rule}\n"), routes, &hardware), "{rule}");
        }
        // OpenVPN started by hand.
        assert!(steered(plain, "default via 10.8.0.1 dev tun0\n", &hardware));
    }
}
