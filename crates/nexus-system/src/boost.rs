//! Network boost: which connections can be used together, and the routing that
//! does it (docs/network-boost.md). Nothing here runs anything: the desktop
//! asks what is possible, the root helper (`daemon::boost`) carries it out.
//!
//! The main routing table is never touched. Ours are a few policy rules and
//! tables of our own, so removing them gives back exactly what was there.

use std::net::Ipv4Addr;

use serde::Serialize;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::{
    dbus::{Objects, Props, get},
    helper::{AP_IFACE, PROFILE, interface_name},
};

/// Our rules have the priorities `PRIORITY..=PRIORITY + 3`.
pub const PRIORITY: u32 = 30000;
/// The table that shares out new connections. A connection's own table is
/// `OWN_TABLES` + the interface index.
pub const TABLE: u32 = 21000;
pub const OWN_TABLES: u32 = 22000;
/// The most connections a caller may name as switched off.
pub const MOST: usize = 32;
/// There while Boost is on, one line for each connection it shares between;
/// everyone may read it.
pub const MARK: &str = "/run/nexus-system/boost";

/// Never shared out: they go the way they went before (private networks,
/// link-local, carrier NAT, multicast).
pub(crate) const LOCAL: [&str; 6] = [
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

const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Route {
    pub address: Ipv4Addr,
    pub prefix: u32,
    pub gateway: Ipv4Addr,
}

/// Why a connection that is up cannot be shared between.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Why {
    SignIn,
    NoInternet,
    /// Internet, but no IPv4 gateway to send to.
    NoRoute,
}

/// A connection that is up.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Line {
    /// NetworkManager's, of the connection. The choice is kept by it.
    pub uuid: String,
    pub interface: String,
    /// The name people know it by.
    pub title: String,
    /// May cost money: said or guessed by NetworkManager.
    pub metered: bool,
    /// Most likely a phone or a mobile network: checked less often, to
    /// spare its data and battery.
    pub phone: bool,
    /// NetworkManager's `Ip4Connectivity`: 2 a sign-in page, 4 the internet.
    pub connectivity: u32,
    pub route: Option<Route>,
}

impl Line {
    pub fn why(&self) -> Option<Why> {
        match (self.connectivity, self.route) {
            (2, _) => Some(Why::SignIn),
            (4, Some(_)) => None,
            (4, None) => Some(Why::NoRoute),
            _ => Some(Why::NoInternet),
        }
    }

    /// Whether this and `other` most likely end at the same router.
    fn same_router(&self, other: &Line) -> bool {
        let router = |l: &Line| l.route.map(|r| (r.gateway, r.prefix));
        router(self).is_some() && router(self) == router(other)
    }
}

/// What the person chose, by NetworkManager's UUIDs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choice {
    /// Switched off.
    pub off: Vec<String>,
    /// Metered connections that may be used all the same. Any other metered
    /// one is left out.
    pub metered: Vec<String>,
}

impl Choice {
    pub fn takes(&self, line: &Line) -> bool {
        !self.off.contains(&line.uuid) && (!line.metered || self.metered.contains(&line.uuid))
    }
}

/// Those with internet; two at one router count once, as that gains nothing.
fn distinct<'a>(lines: impl Iterator<Item = &'a Line>) -> Vec<&'a Line> {
    let mut out: Vec<&Line> = Vec::new();
    for line in lines {
        if line.why().is_none() && !out.iter().any(|o| o.same_router(line)) {
            out.push(line);
        }
    }
    out
}

/// The connections new traffic is shared between: those with internet that the
/// choice takes. Fewer than two means nothing is shared.
pub fn shared<'a>(lines: &'a [Line], choice: &Choice) -> Vec<&'a Line> {
    distinct(lines.iter().filter(|l| choice.takes(l)))
}

/// The row that stands for `line` when it is chosen but shares a router with
/// one listed before it.
pub fn twin<'a>(lines: &'a [Line], choice: &Choice, line: &Line) -> Option<&'a Line> {
    if !choice.takes(line) {
        return None;
    }
    shared(lines, choice)
        .into_iter()
        .find(|o| o.uuid != line.uuid && o.same_router(line))
}

/// Whether `text` has the form of a UUID.
fn uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// What a caller says is switched off, or nothing of it. The words are only
/// ever compared with NetworkManager's, never put into a command.
pub fn choice(off: Vec<String>) -> Result<Vec<String>, &'static str> {
    if off.len() > MOST {
        return Err("too many connections");
    }
    if !off.iter().all(|u| uuid(u)) {
        return Err("not a connection identifier");
    }
    Ok(off)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reading {
    pub lines: Vec<Line>,
    /// Ethernet, Wi-Fi, Bluetooth and modem interfaces, connected or not.
    pub hardware: Vec<String>,
    pub vpn: bool,
}

impl Reading {
    /// Whether there is anything to choose between. Metered connections
    /// count, so that the person can switch one on.
    pub fn available(&self) -> bool {
        !self.vpn && distinct(self.lines.iter()).len() >= 2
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
        // 100 activated.
        if get::<u32>(device, "State") != Some(100) || name == AP_IFACE {
            continue;
        }
        let Some(active) = get::<OwnedObjectPath>(device, "ActiveConnection")
            .and_then(|p| objects.get(&p)?.get(ACTIVE))
        else {
            continue;
        };
        let id: String = get(active, "Id").unwrap_or_default();
        let uuid: String = get(active, "Uuid").unwrap_or_default();
        // A card that runs our hotspot is no way to the internet.
        if id == PROFILE || uuid.is_empty() {
            continue;
        }
        let route = get::<OwnedObjectPath>(device, "Ip4Config")
            .and_then(|p| objects.get(&p)?.get(IP4))
            .and_then(|config| {
                let (address, prefix) = first_address(config)?;
                let gateway = get::<String>(config, "Gateway")?.parse().ok()?;
                Some(Route {
                    address,
                    prefix,
                    gateway,
                })
            });
        // 1 and 3 are metered, said or guessed.
        let metered = matches!(get::<u32>(device, "Metered"), Some(1 | 3));
        reading.lines.push(Line {
            title: title(objects, interfaces, device, id),
            uuid,
            interface: name,
            metered,
            phone: metered || phone(device, route),
            connectivity: get(device, "Ip4Connectivity").unwrap_or(0),
            route,
        });
    }
    reading.lines.sort_by(|a, b| a.interface.cmp(&b.interface));
    reading.hardware.sort();
    reading
}

/// The Wi-Fi network's name, "Ethernet", or what a phone or modem is called.
fn title(
    objects: &Objects,
    interfaces: &std::collections::HashMap<String, Props>,
    device: &Props,
    connection: String,
) -> String {
    let kind: u32 = get(device, "DeviceType").unwrap_or(0);
    if kind == 2 {
        let ssid = interfaces
            .get(WIRELESS)
            .and_then(|w| get::<OwnedObjectPath>(w, "ActiveAccessPoint"))
            .and_then(|p| get::<Vec<u8>>(objects.get(&p)?.get(AP)?, "Ssid"))
            .filter(|s| !s.is_empty());
        return ssid.map_or(connection, |s| String::from_utf8_lossy(&s).into_owned());
    }
    let usb = usb_network(device);
    match kind {
        1 if !usb => "Ethernet".into(),
        // NetworkManager's own name for a plugged in cable says nothing.
        1 if connection.starts_with("Wired connection") => "USB connection".into(),
        _ => connection,
    }
}

/// Phones on a cable, and some USB network adapters.
fn usb_network(device: &Props) -> bool {
    let driver: String = get(device, "Driver").unwrap_or_default();
    matches!(
        driver.as_str(),
        "rndis_host" | "cdc_ether" | "cdc_ncm" | "ipheth"
    )
}

/// A phone on a cable, Bluetooth, a modem, or the addresses an iPhone's
/// hotspot gives out (172.20.10.0/28), over Wi-Fi too.
fn phone(device: &Props, route: Option<Route>) -> bool {
    let kind: u32 = get(device, "DeviceType").unwrap_or(0);
    let iphone = route.is_some_and(|r| {
        r.prefix == 28
            && u32::from(r.address) & 0xffff_fff0 == u32::from(Ipv4Addr::new(172, 20, 10, 0))
    });
    matches!(kind, 5 | 8) || (kind == 1 && usb_network(device)) || iphone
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

impl Plan {
    /// Whether new connections are shared.
    pub fn spreads(&self) -> bool {
        self.rules.iter().any(|r| r.0 == PRIORITY + 3)
    }
}

/// `links` are connections with their interface index. New connections are
/// shared between those in `spread`, each by its weight; with fewer than two
/// nothing is shared, and only the connections already running keep their way.
/// With `around`, a line is left out because it stopped answering: then even a
/// single one takes the new connections, as the main table's default may be
/// the silent line.
pub fn plan(links: &[(u32, &Line)], spread: &[(&Line, u32)], around: bool) -> Plan {
    let mut plan = Plan::default();
    let links: Vec<(u32, &Line, Route)> = links
        .iter()
        .filter_map(|(i, l)| Some((*i, *l, l.route?)))
        .collect();
    if links.is_empty() {
        return plan;
    }
    // Every route the main table has stays first, except its default route.
    plan.rules
        .push((PRIORITY, "from all lookup main suppress_prefixlength 0".into()));
    // A connection that has its address stays on its line.
    for (index, line, route) in links {
        let table = OWN_TABLES + index;
        plan.routes.push(format!(
            "default via {} dev {} onlink table {table}",
            route.gateway, line.interface
        ));
        plan.rules
            .push((PRIORITY + 1, format!("from {} lookup {table}", route.address)));
    }
    // Only now: a connection that has a line's address, also a reply to a
    // private one behind that line's router, has already been taken there.
    for net in LOCAL {
        plan.rules
            .push((PRIORITY + 2, format!("from all to {net} lookup main")));
    }
    if spread.len() >= 2 || (around && !spread.is_empty()) {
        let hops: String = spread
            .iter()
            .filter_map(|(l, weight)| Some((l, l.route?, weight)))
            .map(|(l, r, weight)| {
                format!(
                    " nexthop via {} dev {} weight {weight} onlink",
                    r.gateway, l.interface
                )
            })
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
    use zbus::zvariant::{ObjectPath, Value};

    const A: &str = "aaaaaaaa-0000-0000-0000-000000000001";
    const B: &str = "bbbbbbbb-0000-0000-0000-000000000002";
    const C: &str = "cccccccc-0000-0000-0000-000000000003";

    fn line(uuid: &str, name: &str, third: u8) -> Line {
        Line {
            uuid: uuid.into(),
            interface: name.into(),
            title: name.into(),
            metered: false,
            phone: false,
            connectivity: 4,
            route: Some(Route {
                address: Ipv4Addr::new(192, 168, third, 50),
                prefix: 24,
                gateway: Ipv4Addr::new(192, 168, third, 1),
            }),
        }
    }

    fn three() -> Vec<Line> {
        vec![line(A, "eth0", 1), line(B, "wlan0", 2), line(C, "usb0", 3)]
    }

    fn choose(off: &[&str], metered: &[&str]) -> Choice {
        let owned = |u: &[&str]| u.iter().map(|u| (*u).to_owned()).collect();
        Choice {
            off: owned(off),
            metered: owned(metered),
        }
    }

    fn names(lines: &[Line], off: &[&str]) -> Vec<String> {
        chosen(lines, &choose(off, &[]))
    }

    fn chosen(lines: &[Line], choice: &Choice) -> Vec<String> {
        shared(lines, choice)
            .iter()
            .map(|l| l.interface.clone())
            .collect()
    }

    #[test]
    fn the_choice_leaves_out_what_is_switched_off() {
        let lines = three();
        assert_eq!(names(&lines, &[]), ["eth0", "wlan0", "usb0"], "none chosen off");
        assert_eq!(names(&lines, &[B]), ["eth0", "usb0"], "one off");
        assert!(names(&lines, &[A, B, C]).is_empty(), "all off");
        let unknown = "dddddddd-0000-0000-0000-000000000004";
        assert_eq!(names(&lines, &[unknown]).len(), 3);
        // Unplugged and back: the same connection is still off.
        assert_eq!(names(&[lines[0].clone(), lines[2].clone()], &[B]), ["eth0", "usb0"]);
        assert_eq!(names(&lines, &[B]), ["eth0", "usb0"]);
    }

    #[test]
    fn a_metered_line_is_left_out_until_allowed() {
        let mut lines = three();
        assert_eq!(names(&lines, &[]).len(), 3);
        // Becomes metered while in use: out, unless the person allowed it.
        lines[2].metered = true;
        assert_eq!(names(&lines, &[]), ["eth0", "wlan0"]);
        assert_eq!(chosen(&lines, &choose(&[], &[C])), ["eth0", "wlan0", "usb0"]);
        assert_eq!(chosen(&lines, &choose(&[C], &[C])), ["eth0", "wlan0"], "off wins");
        assert_eq!(chosen(&lines, &choose(&[], &[A])), ["eth0", "wlan0"], "another's");
        // Ethernet and a metered phone: there is something to choose.
        let two = Reading {
            lines: vec![lines[0].clone(), lines[2].clone()],
            ..Reading::default()
        };
        assert!(two.available());
        assert_eq!(names(&two.lines, &[]), ["eth0"]);
    }

    #[test]
    fn a_metered_line_does_not_hide_its_twin() {
        let mut lines = [line(A, "eth0", 1), line(B, "wlan0", 1)];
        lines[0].metered = true;
        assert_eq!(names(&lines, &[]), ["wlan0"]);
        assert!(twin(&lines, &Choice::default(), &lines[0]).is_none());
        assert!(twin(&lines, &Choice::default(), &lines[1]).is_none());
    }

    #[test]
    fn one_without_internet_says_why() {
        let mut lines = three();
        lines[0].connectivity = 2;
        lines[1].connectivity = 3;
        assert_eq!(lines[0].why(), Some(Why::SignIn));
        assert_eq!(lines[1].why(), Some(Why::NoInternet));
        assert_eq!(names(&lines, &[]), ["usb0"]);
        lines[2].route = None;
        assert_eq!(lines[2].why(), Some(Why::NoRoute));
    }

    #[test]
    fn one_router_twice_is_one_line() {
        let lines = [line(A, "eth0", 1), line(B, "wlan0", 1)];
        assert_eq!(names(&lines, &[]), ["eth0"]);
        assert_eq!(names(&lines, &[A]), ["wlan0"], "the other stands in");
        let all = Choice::default();
        assert_eq!(twin(&lines, &all, &lines[1]).map(|l| l.uuid.as_str()), Some(A));
        assert!(twin(&lines, &all, &lines[0]).is_none());
    }

    #[test]
    fn a_bad_choice_is_refused_whole() {
        assert_eq!(choice(vec![A.into()]), Ok(vec![A.into()]));
        for bad in [
            "",
            "eth0",
            "aaaaaaaa-0000-0000-0000-00000000000g",
            "aaaaaaaa 0000 0000 0000 000000000001",
            "aaaaaaaa-0000-0000-0000-000000000001; rm",
        ] {
            assert!(choice(vec![A.into(), bad.into()]).is_err(), "{bad}");
        }
        assert!(choice(vec![A.into(); MOST]).is_ok());
        assert!(choice(vec![A.into(); MOST + 1]).is_err());
    }

    fn add(objects: &mut Objects, path: &str, interface: &str, props: Vec<(&str, Value)>) {
        let props = props
            .into_iter()
            .map(|(k, v)| (k.to_owned(), OwnedValue::try_from(v).unwrap()))
            .collect();
        objects
            .entry(OwnedObjectPath::try_from(path).unwrap())
            .or_default()
            .insert(interface.into(), props);
    }

    fn path(text: &str) -> Value<'static> {
        ObjectPath::try_from(text.to_owned()).unwrap().into()
    }

    fn device(objects: &mut Objects, n: u8, kind: u32, driver: &str, id: &str, metered: u32) {
        let (at, config, active) = (format!("/dev/{n}"), format!("/ip/{n}"), format!("/act/{n}"));
        add(
            objects,
            &at,
            DEVICE,
            vec![
                ("DeviceType", kind.into()),
                ("State", 100u32.into()),
                ("Interface", format!("eth{n}").into()),
                ("Driver", driver.to_owned().into()),
                ("Metered", metered.into()),
                ("Ip4Connectivity", 4u32.into()),
                ("Ip4Config", path(&config)),
                ("ActiveConnection", path(&active)),
            ],
        );
        add(
            objects,
            &active,
            ACTIVE,
            vec![
                ("Id", id.to_owned().into()),
                ("Uuid", format!("uuid-{n}").into()),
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
    fn connections_are_named_as_people_know_them() {
        let mut objects = Objects::new();
        device(&mut objects, 1, 1, "e1000e", "Wired connection 1", 2);
        device(&mut objects, 2, 2, "iwlwifi", "Home 1", 4);
        device(&mut objects, 3, 1, "rndis_host", "Wired connection 2", 3);
        device(&mut objects, 4, 8, "qmi_wwan", "My provider", 1);
        device(&mut objects, 5, 14, "bridge", "br", 2); // not a network card
        device(&mut objects, 6, 2, "iwlwifi", PROFILE, 2);
        add(
            &mut objects,
            "/dev/2",
            WIRELESS,
            vec![("ActiveAccessPoint", path("/ap/1"))],
        );
        add(&mut objects, "/ap/1", AP, vec![("Ssid", b"Attic".to_vec().into())]);
        let reading = read(&objects);
        let seen: Vec<(&str, bool)> = reading
            .lines
            .iter()
            .map(|l| (l.title.as_str(), l.metered))
            .collect();
        assert_eq!(
            seen,
            [
                ("Ethernet", false),
                ("Attic", false),
                ("USB connection", true),
                ("My provider", true),
            ]
        );
        assert!(reading.available());
        let phones: Vec<bool> = reading.lines.iter().map(|l| l.phone).collect();
        assert_eq!(phones, [false, false, true, true]);

        add(
            &mut objects,
            "/act/9",
            ACTIVE,
            vec![("Type", "wireguard".into())],
        );
        assert!(!read(&objects).available(), "never beside a VPN");
    }

    #[test]
    fn phones_are_told_from_other_lines() {
        let mut objects = Objects::new();
        // A USB driver, Bluetooth and a modem, none of them said to be metered;
        // a metered Wi-Fi; a plain one.
        device(&mut objects, 1, 1, "cdc_ncm", "a", 2);
        device(&mut objects, 2, 5, "", "b", 2);
        device(&mut objects, 3, 8, "qmi_wwan", "c", 2);
        device(&mut objects, 4, 2, "iwlwifi", "d", 1);
        device(&mut objects, 5, 2, "iwlwifi", "e", 2);
        let phones: Vec<bool> = read(&objects).lines.iter().map(|l| l.phone).collect();
        assert_eq!(phones, [true, true, true, true, false]);

        let route = |address: [u8; 4], prefix| {
            Some(Route {
                address: address.into(),
                prefix,
                gateway: Ipv4Addr::new(172, 20, 10, 1),
            })
        };
        let wifi = HashMap::from([("DeviceType".to_owned(), OwnedValue::from(2u32))]);
        assert!(phone(&wifi, route([172, 20, 10, 2], 28)), "an iPhone's hotspot");
        assert!(!phone(&wifi, route([172, 20, 10, 2], 24)));
        assert!(!phone(&wifi, route([172, 20, 10, 18], 28)));
    }

    #[test]
    fn the_plan_shares_only_new_traffic_of_this_computer() {
        let (a, b) = (line(A, "eth0", 1), line(B, "wlan0", 2));
        let full = plan(&[(2, &a), (3, &b)], &[(&a, 16), (&b, 10)], false);
        assert_eq!(
            full.routes,
            [
                "default via 192.168.1.1 dev eth0 onlink table 22002",
                "default via 192.168.2.1 dev wlan0 onlink table 22003",
                "default table 21000 nexthop via 192.168.1.1 dev eth0 weight 16 onlink \
                 nexthop via 192.168.2.1 dev wlan0 weight 10 onlink",
            ]
        );
        assert!(full.rules.contains(&(30001, "from 192.168.2.50 lookup 22003".into())));
        assert!(full.rules.contains(&(30003, "from all iif lo lookup 21000".into())));
        assert!(full.rules.iter().all(|r| ours(r.0)));
        assert!(full.routes.iter().all(|r| r.contains("table")), "main stays");
        let at = |what: &str| full.rules.iter().find(|r| r.1.contains(what)).map(|r| r.0);
        assert!(at("from 192.168.2.50") < at("to 10.0.0.0/8"), "a reply keeps its line");

        // Switched off, or one line chosen: what runs keeps its way, nothing
        // new is shared.
        for spread in [vec![], vec![(&a, 16)]] {
            let after = plan(&[(2, &a), (3, &b)], &spread, false);
            assert!(after.rules.iter().all(|r| r.0 != 30003));
            assert!(after.rules.iter().any(|r| r.0 == 30001));
        }
        // The other line stopped answering: this one takes the new ones, and
        // the silent one keeps its own table and rule.
        let around = plan(&[(2, &a), (3, &b)], &[(&b, 16)], true);
        assert!(around.spreads());
        assert!(around.routes.contains(
            &"default table 21000 nexthop via 192.168.2.1 dev wlan0 weight 16 onlink".into()
        ));
        assert!(around.rules.contains(&(30001, "from 192.168.1.50 lookup 22002".into())));
        assert!(!plan(&[(2, &a), (3, &b)], &[], true).spreads(), "both silent");
        assert_eq!(plan(&[], &[], false), Plan::default());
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
