//! The firewall and the virtual interface of the hotspot.

use std::{
    io::Write,
    process::{Command, Stdio},
};

use crate::{
    helper::{
        AP_IFACE, SYSTEM_TABLE, TABLE, allow_in_system_firewall, interface_name,
        remove_from_system_firewall, remove_tagged, ruleset,
    },
    netlink::{self, Nl80211},
    ports::{self, Port},
};

fn nft_command() -> Command {
    let mut command = Command::new("/usr/sbin/nft");
    command.env_clear();
    command
}

pub fn nft(input: &str) -> Result<(), String> {
    let mut child = nft_command()
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("nft: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| "nft refused the rules".into())
}

/// The distribution's table with rule handles, if it is loaded.
fn system_table() -> Option<String> {
    let out = nft_command()
        .args(["-a", "list", "table", "inet", SYSTEM_TABLE])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The commands removing all our rules; safe to repeat.
fn removal() -> String {
    let mut commands = format!("table inet {TABLE}\ndelete table inet {TABLE}\n");
    if let Some(table) = system_table() {
        commands.push_str(&remove_from_system_firewall(&table));
    }
    commands
}

pub fn remove() -> Result<(), String> {
    nft(&removal())
}

/// Replace the rules of the opened ports by those for `ports`.
pub fn load_ports<'a>(ports: impl IntoIterator<Item = &'a Port>) -> Result<(), String> {
    load_tagged(ports::TAG, &ports::rules(SYSTEM_TABLE, ports))
}

/// Replace the rules marked `tag` in the system's table by `rules`, in one
/// transaction. Without the system's firewall nothing is closed, so there is
/// nothing to open; any other trouble is an error, so that a rule which may
/// still be there is not forgotten.
pub fn load_tagged(tag: &str, rules: &str) -> Result<(), String> {
    let listed = nft_command()
        .args(["-a", "list", "table", "inet", SYSTEM_TABLE])
        .output();
    let listed = match listed {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("nft: {e}")),
    };
    if !listed.status.success() {
        let why = String::from_utf8_lossy(&listed.stderr);
        return if why.contains("No such file or directory") {
            Ok(())
        } else {
            Err(format!("nft: {}", why.trim()))
        };
    }
    let mut commands = remove_tagged(&String::from_utf8_lossy(&listed.stdout), tag);
    commands.push_str(rules);
    if commands.is_empty() {
        return Ok(());
    }
    nft(&commands)
}

/// Replace whatever of ours is there by the rules for one access point.
pub fn load(iface: &str, index: u32, local: bool, upstream: Option<&str>) -> Result<(), String> {
    let mut rules = removal();
    rules.push_str(&ruleset(iface, local, upstream));
    if system_table().is_some() {
        rules.push_str(&allow_in_system_firewall(iface, index));
    }
    // One transaction: the restrictions and the way through together.
    nft(&rules)
}

/// The kernel's name for interface `index`, if it can be put into a rule.
pub fn name_of(index: u32) -> Result<String, String> {
    let mut buffer = [0u8; libc::IF_NAMESIZE];
    // SAFETY: the buffer has the size the call asks for.
    let found = unsafe { libc::if_indextoname(index, buffer.as_mut_ptr().cast()) };
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(0);
    let name = String::from_utf8_lossy(&buffer[..end]).into_owned();
    (!found.is_null() && interface_name(&name))
        .then_some(name)
        .ok_or_else(|| format!("there is no interface {index}"))
}

fn open() -> Result<Nl80211, String> {
    Nl80211::open().map_err(|e| format!("no Wi-Fi support: {e}"))
}

pub fn interfaces() -> Result<Vec<netlink::Interface>, String> {
    open()?
        .interfaces()
        .map_err(|e| format!("cannot list interfaces: {e}"))
}

pub fn remove_ap() -> Result<(), String> {
    let nl = open()?;
    let Some(ap) = nl.interface(AP_IFACE) else {
        return Ok(());
    };
    let mut attrs = Vec::new();
    netlink::put(&mut attrs, netlink::ATTR_IFINDEX, &ap.index.to_ne_bytes());
    nl.change(netlink::CMD_DEL_INTERFACE, &attrs)
        .map_err(|e| format!("cannot remove {AP_IFACE}: {e}"))
}

/// A second interface on the chip of station `parent`.
pub fn add_ap(parent: u32) -> Result<(), String> {
    let parent = interfaces()?
        .into_iter()
        .find(|i| i.index == parent && i.kind == netlink::IFTYPE_STATION && i.name != AP_IFACE)
        .ok_or("that is not a Wi-Fi interface")?;
    remove_ap()?;
    // The same address with the "locally administered" bit, and a different
    // last byte so the two never collide.
    let mut mac = parent.mac;
    mac[0] = (mac[0] | 2) & !1;
    mac[5] ^= 0x01;
    let mut attrs = Vec::new();
    netlink::put(&mut attrs, netlink::ATTR_WIPHY, &parent.wiphy.to_ne_bytes());
    netlink::put(
        &mut attrs,
        netlink::ATTR_IFNAME,
        format!("{AP_IFACE}\0").as_bytes(),
    );
    netlink::put(
        &mut attrs,
        netlink::ATTR_IFTYPE,
        &netlink::IFTYPE_AP.to_ne_bytes(),
    );
    netlink::put(&mut attrs, netlink::ATTR_MAC, &mac);
    open()?
        .change(netlink::CMD_NEW_INTERFACE, &attrs)
        .map_err(|e| format!("the chip refused a second interface: {e}"))
}

pub fn kick(index: u32, mac: [u8; 6]) -> Result<(), String> {
    let mut attrs = Vec::new();
    netlink::put(&mut attrs, netlink::ATTR_IFINDEX, &index.to_ne_bytes());
    netlink::put(&mut attrs, netlink::ATTR_MAC, &mac);
    // Gone already is as good as removed.
    let _ = open()?.change(netlink::CMD_DEL_STATION, &attrs);
    Ok(())
}
