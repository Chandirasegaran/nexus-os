//! The few steps that need root, done by `nexus-system-helper` through polkit.
//! Every argument is checked here, on both sides.

use crate::netlink;
use std::process::{Command, Output, Stdio};

/// The only interface the helper creates, fills rules for or removes.
pub const AP_IFACE: &str = "nxap0";
pub const HELPER: &str = "/usr/libexec/nexus-system-helper";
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
    ChargeLimit {
        percent: u8,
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

impl Action {
    pub fn parse(args: &[String]) -> Option<Self> {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let name = |s: &str| interface_name(s).then(|| s.to_string());
        Some(match *args.as_slice() {
            ["ap-add", parent] if parent != AP_IFACE => Self::ApAdd {
                parent: name(parent)?,
            },
            ["ap-del"] => Self::ApDel,
            ["firewall-up", local @ ("closed" | "open"), iface] => Self::FirewallUp {
                iface: name(iface)?,
                allow_local: local == "open",
                upstream: None,
            },
            ["firewall-up", local @ ("closed" | "open"), iface, upstream] if upstream != iface => {
                Self::FirewallUp {
                    iface: name(iface)?,
                    allow_local: local == "open",
                    upstream: Some(name(upstream)?),
                }
            }
            ["firewall-down"] => Self::FirewallDown,
            ["block", mac] => Self::Block {
                mac: parse_mac(mac)?,
            },
            ["unblock", mac] => Self::Unblock {
                mac: parse_mac(mac)?,
            },
            ["charge-limit", percent] => Self::ChargeLimit {
                percent: percent.parse().ok().filter(|p| (20..=100).contains(p))?,
            },
            _ => return None,
        })
    }

    pub fn args(&self) -> Vec<String> {
        match self {
            Self::ApAdd { parent } => vec!["ap-add".into(), parent.clone()],
            Self::ApDel => vec!["ap-del".into()],
            Self::FirewallUp {
                iface,
                allow_local,
                upstream,
            } => {
                let mut args = vec![
                    "firewall-up".to_string(),
                    if *allow_local { "open" } else { "closed" }.to_string(),
                    iface.clone(),
                ];
                args.extend(upstream.clone());
                args
            }
            Self::FirewallDown => vec!["firewall-down".into()],
            Self::Block { mac } => vec!["block".into(), format_mac(*mac)],
            Self::Unblock { mac } => vec!["unblock".into(), format_mac(*mac)],
            Self::ChargeLimit { percent } => vec!["charge-limit".into(), percent.to_string()],
        }
    }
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
pub fn allow_in_system_firewall(iface: &str) -> String {
    let tag = format!("comment \"{TABLE}\"");
    format!(
        "insert rule inet {SYSTEM_TABLE} input iifname \"{iface}\" accept {tag}
insert rule inet {SYSTEM_TABLE} forward iifname \"{iface}\" accept {tag}
insert rule inet {SYSTEM_TABLE} forward oifname \"{iface}\" ct state established,related accept {tag}
"
    )
}

/// Commands removing what [`allow_in_system_firewall`] added, from the output
/// of `nft -a list table` for the system's table.
pub fn remove_from_system_firewall(listing: &str) -> String {
    let tag = format!("comment \"{TABLE}\"");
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

/// Ask the helper to do `action`, through pkexec unless we are already root.
pub async fn ask(action: &Action) -> Result<(), String> {
    let helper = std::env::var("NEXUS_SYSTEM_HELPER").unwrap_or_else(|_| HELPER.to_string());
    // SAFETY: always succeeds.
    let mut command = if unsafe { libc::geteuid() } == 0 {
        Command::new(&helper)
    } else {
        let mut c = Command::new("pkexec");
        c.arg(HELPER);
        c
    };
    command.args(action.args());
    match run(command, None).await {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        Err(e) => Err(format!("cannot start the helper: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Option<Action> {
        Action::parse(&line.split(' ').map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn only_well_formed_arguments_pass() {
        for good in [
            "ap-add wlan0",
            "ap-del",
            "firewall-up closed nxap0",
            "firewall-up open wlan0 eth0",
            "block aa:bb:cc:00:11:22",
            "charge-limit 80",
        ] {
            let action = parse(good).unwrap();
            assert_eq!(Action::parse(&action.args()), Some(action), "{good}");
        }
        for bad in [
            "ap-add nxap0",
            "ap-add wlan0;reboot",
            "ap-add ../x",
            "ap-add -h",
            "firewall-up closed",
            "firewall-up closed \"x",
            "firewall-up closed wlan0 wlan0",
            "firewall-up maybe",
            "block aa:bb:cc:00:11",
            "block aa:bb:cc:00:11:22:33",
            "block +a:bb:cc:00:11:22",
            "charge-limit 0",
            "charge-limit 101",
            "shell",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn our_rules_in_the_system_firewall_are_found_again() {
        let added = allow_in_system_firewall("nxap0");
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
