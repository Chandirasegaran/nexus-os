//! `nexus-system-helper`: the only part of nexus-system that runs as root.
//! It takes one checked action and does nothing else.

use std::{
    io::Write,
    os::fd::AsRawFd,
    process::{Command, ExitCode, Stdio},
};

use nexus_system::{
    helper::{
        AP_IFACE, Action, SYSTEM_TABLE, TABLE, allow_in_system_firewall, format_mac,
        remove_from_system_firewall, ruleset, running_access_point,
    },
    netlink::{self, Nl80211},
};

fn nft(input: &str) -> Result<(), String> {
    let mut child = Command::new("/usr/sbin/nft")
        .args(["-f", "-"])
        .env_clear()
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
    let out = Command::new("/usr/sbin/nft")
        .args(["-a", "list", "table", "inet", SYSTEM_TABLE])
        .env_clear()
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

const WATCHER: &str = "nexus-hotspot-watch";

fn stop_watcher() {
    let _ = Command::new("/usr/bin/systemctl")
        .args(["stop", &format!("{WATCHER}.service")])
        .env_clear()
        .stderr(Stdio::null())
        .status();
}

/// As a unit of its own, so that it outlives whoever asked: a crash of the
/// shell or a logout must not leave the rules behind.
fn start_watcher(index: u32) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let status = Command::new("/usr/bin/systemd-run")
        .args(["--quiet", "--collect", &format!("--unit={WATCHER}")])
        .arg(me)
        .args(["watch", &index.to_string()])
        .env_clear()
        .status()
        .map_err(|e| format!("systemd-run: {e}"))?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| "cannot watch the hotspot".into())
}

/// Sleep until interface `index` stops being an access point (deleted, taken
/// down, or back to joining networks), then remove the rules.
fn watch(index: u32) -> Result<(), String> {
    let nl = open()?;
    let text = |e: std::io::Error| format!("cannot watch: {e}");
    let radio = nl.events().map_err(text)?;
    // RTMGRP_LINK on NETLINK_ROUTE.
    let links = netlink::socket(0, 1, true).map_err(text)?;
    let mut buffer = vec![0; 8192];
    // Subscribed before the first look, so nothing falls between.
    loop {
        let up = nl
            .interfaces()
            .map_err(text)?
            .iter()
            .any(|i| i.index == index && i.kind == netlink::IFTYPE_AP && i.frequency.is_some());
        if !up {
            return nft(&removal());
        }
        let mut fds = [&radio, &links].map(|fd| libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        // SAFETY: two valid entries.
        unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        for fd in [&radio, &links] {
            // Only that something happened matters; lost messages included.
            while netlink::receive(fd, &mut buffer).is_ok() {}
        }
    }
}

fn open() -> Result<Nl80211, String> {
    Nl80211::open().map_err(|e| format!("no Wi-Fi support: {e}"))
}

fn remove_ap(nl: &Nl80211) -> Result<(), String> {
    let Some(ap) = nl.interface(AP_IFACE) else {
        return Ok(());
    };
    let mut attrs = Vec::new();
    netlink::put(&mut attrs, netlink::ATTR_IFINDEX, &ap.index.to_ne_bytes());
    nl.change(netlink::CMD_DEL_INTERFACE, &attrs)
        .map_err(|e| format!("cannot remove {AP_IFACE}: {e}"))
}

fn act(action: Action) -> Result<(), String> {
    match action {
        Action::ApAdd { parent } => {
            let nl = open()?;
            remove_ap(&nl)?;
            let parent = nl
                .interface(&parent)
                .ok_or_else(|| format!("{parent} is not a Wi-Fi interface"))?;
            // The same address with the "locally administered" bit, and a
            // different last byte so the two never collide.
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
            nl.change(netlink::CMD_NEW_INTERFACE, &attrs)
                .map_err(|e| format!("the chip refused a second interface: {e}"))
        }
        Action::ApDel => remove_ap(&open()?),
        Action::FirewallUp {
            iface,
            allow_local,
            upstream,
        } => {
            // Rules that open this computer are only for an interface of this
            // machine that is being an access point right now.
            let interfaces = open()?
                .interfaces()
                .map_err(|e| format!("cannot list interfaces: {e}"))?;
            let ap = running_access_point(&interfaces, &iface)
                .ok_or_else(|| format!("{iface} is not a running hotspot"))?;
            stop_watcher();
            let mut rules = removal();
            rules.push_str(&ruleset(&iface, allow_local, upstream.as_deref()));
            if system_table().is_some() {
                rules.push_str(&allow_in_system_firewall(&iface));
            }
            // One transaction: the restrictions and the way through together.
            nft(&rules)?;
            // Nothing may stay open without somebody to close it again.
            start_watcher(ap).inspect_err(|_| {
                let _ = nft(&removal());
            })
        }
        Action::FirewallDown => {
            stop_watcher();
            nft(&removal())
        }
        Action::Block { mac } => {
            nft(&format!(
                "add element inet {TABLE} blocked {{ {} }}\n",
                format_mac(mac)
            ))?;
            let nl = open()?;
            if let Some(ap) = nl.interface(AP_IFACE) {
                let mut attrs = Vec::new();
                netlink::put(&mut attrs, netlink::ATTR_IFINDEX, &ap.index.to_ne_bytes());
                netlink::put(&mut attrs, netlink::ATTR_MAC, &mac);
                // Gone already is as good as removed.
                let _ = nl.change(netlink::CMD_DEL_STATION, &attrs);
            }
            Ok(())
        }
        Action::Unblock { mac } => nft(&format!(
            "delete element inet {TABLE} blocked {{ {} }}\n",
            format_mac(mac)
        )),
        Action::ChargeLimit { percent } => {
            let mut done = false;
            for entry in std::fs::read_dir("/sys/class/power_supply").map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let file = entry.path().join("charge_control_end_threshold");
                if entry.file_name().to_string_lossy().starts_with("BAT") && file.exists() {
                    std::fs::write(file, percent.to_string()).map_err(|e| e.to_string())?;
                    done = true;
                }
            }
            done.then_some(())
                .ok_or_else(|| "this battery has no charge limit".into())
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [verb, index] = args.as_slice()
        && verb == "watch"
        && let Ok(index) = index.parse()
    {
        return match watch(index) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let Some(action) = Action::parse(&args) else {
        eprintln!("nexus-system-helper: not an allowed action");
        return ExitCode::from(2);
    };
    match act(action) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
