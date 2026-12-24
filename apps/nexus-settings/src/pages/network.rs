//! Wi-Fi, cable, hotspot, VPN, proxy and addresses. Live state comes from the
//! desktop's own network service; what it cannot do goes through `nmcli`, so
//! NetworkManager still decides who may.

use super::{Fx, Msg, State as Shared, Then, system};
use crate::{
    rows::{Control, Group, Row, Value, group},
    sheet::{Field, Form, Sheet},
};
use iced::{Task, widget::image};
use nexus_system::{
    Handle, Secret, Update, hotspot,
    network::{self, Command, Event, Failure, Link, Security},
};

pub type Network = Handle<network::State, Command, Event>;
pub type Hotspot = Handle<hotspot::State, hotspot::Command, hotspot::Event>;

/// What `nmcli` and the proxy settings say.
#[derive(Debug, Clone, Default)]
pub struct Extra {
    /// The connection in use, by name, if there is one.
    pub active: Option<Active>,
    /// `none`, `manual` or `auto`.
    pub proxy: Option<String>,
    pub proxy_host: String,
    pub proxy_port: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Active {
    pub uuid: String,
    pub wifi: bool,
    /// Never, yes, or NetworkManager's guess.
    pub metered: bool,
    pub private_address: bool,
    pub manual: bool,
    pub address: String,
    pub gateway: String,
    pub dns: String,
}

#[derive(Default)]
pub struct State {
    pub network: Option<Network>,
    hotspot: Option<Hotspot>,
    pub extra: Option<Extra>,
}

const PROXY: &str = "org.gnome.system.proxy";

fn gsettings(args: &[&str]) -> Option<String> {
    let out = system::run("gsettings", args).ok()?;
    Some(out.trim().trim_matches('\'').to_owned())
}

fn nm(args: &[&str]) -> Result<String, String> {
    system::run("nmcli", args)
}

fn read() -> Extra {
    let mut extra = Extra {
        proxy: gsettings(&["get", PROXY, "mode"]),
        proxy_host: gsettings(&["get", &format!("{PROXY}.http"), "host"]).unwrap_or_default(),
        proxy_port: gsettings(&["get", &format!("{PROXY}.http"), "port"])
            .and_then(|p| p.parse().ok())
            .unwrap_or(0),
        ..Extra::default()
    };
    let list = nm(&[
        "-t",
        "-f",
        "UUID,TYPE,DEVICE",
        "connection",
        "show",
        "--active",
    ])
    .unwrap_or_default();
    let used = |kind: &str| {
        list.lines().find_map(|l| {
            let mut f = l.split(':');
            let uuid = f.next()?;
            (f.next()? == kind).then(|| uuid.to_owned())
        })
    };
    let wired = used("802-3-ethernet").map(|u| (u, false));
    let chosen = wired.or_else(|| used("802-11-wireless").map(|u| (u, true)));
    if let Some((uuid, wifi)) = chosen {
        extra.active = Some(active(uuid, wifi));
    }
    extra
}

fn active(uuid: String, wifi: bool) -> Active {
    let get = |field: &str| {
        nm(&["--escape", "no", "-g", field, "connection", "show", &uuid])
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let cloned = if wifi {
        get("802-11-wireless.cloned-mac-address")
    } else {
        String::new()
    };
    Active {
        wifi,
        metered: get("connection.metered") == "yes",
        private_address: cloned == "random" || cloned == "stable",
        manual: get("ipv4.method") == "manual",
        address: get("ipv4.addresses"),
        gateway: get("ipv4.gateway"),
        dns: get("ipv4.dns"),
        uuid,
    }
}

fn reread(said: Option<String>) -> Msg {
    Msg::Network2(Box::new(read()), said)
}

/// `nmcli` steps one after another, then the page again.
fn steps(fx: &mut Fx, steps: Vec<Vec<String>>, done: &'static str) {
    fx.task(system::later(move || {
        for step in steps {
            let args: Vec<&str> = step.iter().map(String::as_str).collect();
            if let Err(e) = nm(&args) {
                return reread(Some(e));
            }
        }
        reread(Some(done.to_owned()))
    }));
}

/// Change the connection in use and bring it up again with the change.
fn modify(fx: &mut Fx, uuid: &str, pairs: &[(&str, &str)]) {
    let mut change = vec!["connection".into(), "modify".into(), uuid.to_owned()];
    for (k, v) in pairs {
        change.push((*k).to_owned());
        change.push((*v).to_owned());
    }
    steps(
        fx,
        vec![
            change,
            vec!["connection".into(), "up".into(), uuid.to_owned()],
        ],
        "Changed",
    );
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
    let network = s.network.network.get_or_insert_with(|| {
        let handle = network::start();
        fx.task(Task::run(handle.updates(), Msg::Network));
        handle
    });
    network.send(Command::Scan);
    s.network.hotspot.get_or_insert_with(|| {
        let handle = hotspot::start();
        fx.task(Task::run(handle.updates(), Msg::Hotspot));
        handle
    });
    fx.task(system::later(|| reread(None)));
}

pub fn update(s: &mut Shared, update: Update<network::State, Event>, fx: &mut Fx) {
    match update {
        Update::State(_) => {}
        Update::Event(Event::ConnectFailed { name, failure }) => match failure {
            Failure::WrongPassword | Failure::PasswordNeeded => {
                let why = if failure == Failure::WrongPassword {
                    "That password was not accepted."
                } else {
                    ""
                };
                fx.sheet = Some(Sheet::Form(password(&name, why)));
            }
            other => fx.say(match other {
                Failure::OutOfRange => format!("{name} is out of range"),
                Failure::Timeout => format!("{name} did not answer"),
                Failure::NoAddress => format!("{name} gave no address"),
                _ => format!("Could not connect to {name}"),
            }),
        },
        Update::Event(Event::Connected { name }) => {
            fx.say(format!("Connected to {name}"));
            fx.task(system::later(|| reread(None)));
        }
        Update::Event(Event::Failed { what, message }) => fx.say(format!("{what}: {message}")),
        Update::Event(Event::Lost { .. } | Event::Portal { .. }) => {}
    }
    let _ = s;
}

pub fn hotspot_update(update: Update<hotspot::State, hotspot::Event>, fx: &mut Fx) {
    match update {
        Update::Event(hotspot::Event::Refused { reason, .. }) => fx.say(reason),
        Update::Event(hotspot::Event::Failed { message }) => fx.say(message),
        _ => {}
    }
}

fn password(ssid: &str, error: &str) -> Form {
    let mut form = Form::new(
        format!("Password for {ssid}"),
        "",
        "Connect",
        Then::WifiPassword(ssid.to_owned()),
    )
    .field(Field::secret("Password"));
    form.error = error.to_owned();
    form
}

fn security_name(s: Security) -> &'static str {
    match s {
        Security::Open => "open",
        Security::Owe => "private",
        Security::Wep => "WEP",
        Security::Wpa => "WPA2",
        Security::Wpa3 => "WPA3",
        Security::Enterprise => "work or school",
    }
}

fn signal(strength: u8) -> &'static str {
    match strength {
        67.. => "Strong signal",
        34.. => "Good signal",
        _ => "Weak signal",
    }
}

fn wifi_groups(s: &Shared, state: &network::State) -> Vec<Group> {
    let mut top = vec![
        Row::toggle("airplane", "Aeroplane mode", state.radios_off).help("Turns every radio off."),
    ];
    if !state.has_wifi {
        return vec![group("", top)];
    }
    top.push(Row::toggle("wifi", "Wi-Fi", state.wifi_enabled));
    let mut mine = Vec::new();
    let mut near = Vec::new();
    if state.wifi_enabled {
        let active = s.network.extra.as_ref().and_then(|e| e.active.as_ref());
        for n in &state.networks {
            let connected = n.link == Link::Connected;
            let busy = matches!(n.link, Link::Connecting | Link::Stalled);
            let mut help = if connected {
                "Connected".to_owned()
            } else if busy {
                "Connecting\u{2026}".to_owned()
            } else if !n.in_range {
                "Out of range".to_owned()
            } else {
                signal(n.strength).to_owned()
            };
            help.push_str(&format!(", {}", security_name(n.security)));
            let mut buttons = vec![if connected || busy {
                "Disconnect"
            } else {
                "Connect"
            }];
            if n.saved.is_some() {
                buttons.push("Forget");
            }
            if connected && n.saved.is_some() && active.is_some_and(|a| a.wifi) {
                buttons.push("Share");
            }
            let row = Row::new(
                format!("net:{}", n.ssid),
                n.ssid.clone(),
                Control::Buttons(buttons.into_iter().map(str::to_owned).collect()),
            )
            .help(help);
            if connected || n.saved.is_some() {
                mine.push(row);
            } else if near.len() < 15 {
                near.push(row);
            }
        }
    }
    let hidden =
        Row::button("wifi-hidden", "Join a hidden network", "Join").help(if state.scanning {
            "Looking\u{2026}"
        } else {
            ""
        });
    if state.wifi_enabled {
        near.push(hidden);
    }
    vec![
        group("", top),
        group("Known networks", mine),
        group("Other networks", near),
    ]
}

fn hotspot_rows(s: &Shared) -> Vec<Row> {
    let Some(state) = s.network.hotspot.as_ref().map(|h| h.state()) else {
        return Vec::new();
    };
    if !state.available || state.capability == hotspot::Capability::NoWifi {
        return Vec::new();
    }
    if state.capability == hotspot::Capability::Unsupported {
        return vec![Row::info(
            "hotspot",
            "Mobile hotspot",
            "This Wi-Fi card cannot make one",
        )];
    }
    let help = if state.on {
        let devices = state.clients.iter().filter(|c| c.joined).count();
        format!("{}, {devices} connected", state.ssid)
    } else if state.starting {
        "Starting\u{2026}".into()
    } else {
        "Shares this computer's internet.".into()
    };
    vec![
        Row::toggle("hotspot", "Mobile hotspot", state.on).help(help),
        Row::button("hotspot-setup", "Hotspot name and password", "Set up"),
    ]
}

fn vpn_rows(state: &network::State) -> Vec<Row> {
    let mut rows: Vec<Row> = state
        .vpns
        .iter()
        .map(|v| {
            let on = v.link == Link::Connected;
            Row::new(
                format!("vpn:{}", v.uuid),
                v.name.clone(),
                Control::Buttons(vec![
                    if on { "Disconnect" } else { "Connect" }.into(),
                    "Remove".into(),
                ]),
            )
            .help(if on { "Connected" } else { "" })
        })
        .collect();
    rows.push(
        Row::button("vpn", "VPN", "Import a file").help("WireGuard (.conf) or OpenVPN (.ovpn)."),
    );
    rows
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let Some(state) = s.network.network.as_ref().map(|n| n.state()) else {
        return Vec::new();
    };
    if !state.available {
        return vec![group(
            "",
            vec![Row::info(
                "wifi",
                "Network",
                "NetworkManager is not running",
            )],
        )];
    }
    let mut out = wifi_groups(s, &state);
    let wired = state
        .wired
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let id = if i == 0 {
                "ethernet".to_owned()
            } else {
                format!("ethernet:{}", d.name)
            };
            let words = match d.link {
                Link::Connected => "Connected",
                Link::Connecting | Link::Stalled => "Connecting\u{2026}",
                Link::Off => "No cable",
                _ => "Not connected",
            };
            Row::info(id, format!("Ethernet ({})", d.name), words)
        })
        .collect();
    out.push(group("Cable", wired));
    let extra = s.network.extra.clone().unwrap_or_default();
    if let Some(a) = &extra.active {
        let mut rows = vec![
            Row::new(
                "ip",
                "IP address and DNS",
                Control::Buttons(vec!["Change".into()]),
            )
            .help(if a.manual {
                format!("Set by hand: {}", a.address)
            } else {
                "Given by the network.".into()
            }),
            Row::toggle("metered", "Metered connection", a.metered)
                .help("Programs hold back large downloads."),
        ];
        if a.wifi {
            rows.push(
                Row::toggle(
                    "private-address",
                    "Private Wi-Fi address",
                    a.private_address,
                )
                .help("Shows the network a made-up hardware address."),
            );
        }
        out.push(group("This connection", rows));
    }
    out.push(group("Hotspot", hotspot_rows(s)));
    out.push(group("VPN", vpn_rows(&state)));
    if let Some(mode) = &extra.proxy {
        let at = ["none", "manual", "auto"].iter().position(|m| m == mode);
        let mut rows = vec![Row::choice(
            "proxy",
            "Proxy",
            &["None", "By hand", "Automatic"],
            at.unwrap_or(0),
        )];
        if mode == "manual" {
            rows.push(
                Row::button("proxy-server", "Proxy server", "Change")
                    .help(format!("{}:{}", extra.proxy_host, extra.proxy_port)),
            );
        }
        out.push(group("Proxy", rows));
    }
    out
}

/// The code a phone reads to join, dark on white with its quiet edge.
fn qr(text: &str) -> Option<image::Handle> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let width = code.width();
    let colours = code.to_colors();
    let cell = 6;
    let side = (width + 8) * cell;
    let mut pixels = vec![255u8; side * side * 4];
    for (i, dot) in colours.iter().enumerate() {
        if *dot != qrcode::Color::Dark {
            continue;
        }
        let (x, y) = ((i % width + 4) * cell, (i / width + 4) * cell);
        for row in y..y + cell {
            for p in pixels[(row * side + x) * 4..(row * side + x + cell) * 4].chunks_mut(4) {
                p[..3].fill(0);
            }
        }
    }
    Some(image::Handle::from_rgba(side as u32, side as u32, pixels))
}

fn share(ssid: &str, uuid: &str, secured: bool) -> Task<Msg> {
    let (ssid, uuid) = (ssid.to_owned(), uuid.to_owned());
    system::later(move || {
        let key = if secured {
            nm(&[
                "--escape",
                "no",
                "-s",
                "-g",
                "802-11-wireless-security.psk",
                "connection",
                "show",
                &uuid,
            ])
        } else {
            Ok(String::new())
        };
        Msg::Share(ssid, key.map(|k| Secret(k.trim_end_matches('\n').to_owned())))
    })
}

pub fn shared(ssid: &str, key: Result<Secret, String>, fx: &mut Fx) {
    match key {
        Ok(key) => {
            let settings = hotspot::Settings {
                ssid: ssid.to_owned(),
                password: key,
                ..hotspot::Settings::default()
            };
            let text = if settings.password.0.is_empty() {
                let mut name = String::new();
                for c in ssid.chars() {
                    if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                        name.push('\\');
                    }
                    name.push(c);
                }
                format!("WIFI:T:nopass;S:{name};;")
            } else {
                settings.qr_text()
            };
            match qr(&text) {
                Some(picture) => {
                    fx.sheet = Some(Sheet::Picture {
                        title: format!("Join {ssid}"),
                        body: "Point a phone's camera at it.".into(),
                        picture,
                    });
                }
                None => fx.say("The code could not be made"),
            }
        }
        Err(e) => fx.say(e),
    }
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    let Some(net) = s.network.network.clone() else {
        return;
    };
    let state = net.state();
    let extra = s.network.extra.clone().unwrap_or_default();
    if let Some(ssid) = id.strip_prefix("net:") {
        let Some(n) = state.networks.iter().find(|n| n.ssid == ssid) else {
            return;
        };
        let Value::Press(at) = value else { return };
        let connected = matches!(n.link, Link::Connected | Link::Connecting | Link::Stalled);
        match at {
            0 if connected => {
                if let Some(device) = state.wifi_device.clone() {
                    net.send(Command::Disconnect { device });
                }
            }
            0 => {
                let open = matches!(n.security, Security::Open | Security::Owe);
                if n.saved.is_some() || open {
                    net.send(Command::Connect {
                        ssid: n.ssid.clone(),
                        password: None,
                        hidden: false,
                        security: None,
                    });
                } else if n.security == Security::Enterprise {
                    fx.say("Work and school networks cannot be set up here yet");
                } else {
                    fx.sheet = Some(Sheet::Form(password(&n.ssid, "")));
                }
            }
            1 if n.saved.is_some() => {
                fx.sheet = Some(Sheet::Form(Form::new(
                    format!("Forget {}?", n.ssid),
                    "Its password has to be typed again next time.",
                    "Forget",
                    Then::WifiForget(n.ssid.clone()),
                )));
            }
            _ => {
                if let Some(uuid) = &n.saved {
                    let open = matches!(n.security, Security::Open | Security::Owe);
                    fx.task(share(&n.ssid, uuid, !open));
                }
            }
        }
        return;
    }
    if let Some(uuid) = id.strip_prefix("vpn:") {
        let uuid = uuid.to_owned();
        let Some(v) = state.vpns.iter().find(|v| v.uuid == uuid) else {
            return;
        };
        match value {
            Value::Press(0) if v.link == Link::Connected => net.send(Command::VpnDown { uuid }),
            Value::Press(0) => net.send(Command::VpnUp { uuid }),
            Value::Press(1) => {
                fx.sheet = Some(Sheet::Form(Form::new(
                    format!("Remove {}?", v.name),
                    "The connection and its keys are deleted.",
                    "Remove",
                    Then::VpnRemove(uuid),
                )));
            }
            _ => {}
        }
        return;
    }
    match (id, value) {
        ("airplane", _) => net.send(Command::Radios {
            on: state.radios_off,
        }),
        ("wifi", _) => net.send(Command::WifiEnable {
            on: !state.wifi_enabled,
        }),
        ("wifi-hidden", _) => {
            fx.sheet = Some(Sheet::Form(
                Form::new(
                    "Join a hidden network",
                    "Leave the password empty for an open one.",
                    "Connect",
                    Then::WifiHidden,
                )
                .field(Field::new("Network name", ""))
                .field(Field::secret("Password")),
            ));
        }
        ("ip", _) => {
            if let Some(a) = &extra.active {
                let manual = |v: &str| {
                    if a.manual {
                        v.to_owned()
                    } else {
                        String::new()
                    }
                };
                fx.sheet = Some(Sheet::Form(
                    Form::new(
                        "IP address and DNS",
                        "Leave all empty to take what the network gives.",
                        "Save",
                        Then::Address(a.uuid.clone()),
                    )
                    .field(Field::new(
                        "Address, as 192.168.1.20/24",
                        manual(&a.address),
                    ))
                    .field(Field::new("Router", manual(&a.gateway)))
                    .field(Field::new("DNS servers", a.dns.clone())),
                ));
            }
        }
        ("metered", _) => {
            if let Some(a) = &extra.active {
                let v = if a.metered { "no" } else { "yes" };
                steps(
                    fx,
                    vec![
                        ["connection", "modify", &a.uuid, "connection.metered", v]
                            .map(str::to_owned)
                            .to_vec(),
                    ],
                    "Changed",
                );
            }
        }
        ("private-address", _) => {
            if let Some(a) = &extra.active {
                let v = if a.private_address {
                    "permanent"
                } else {
                    "stable"
                };
                modify(fx, &a.uuid, &[("802-11-wireless.cloned-mac-address", v)]);
            }
        }
        ("hotspot", _) => {
            let Some(h) = s.network.hotspot.clone() else {
                return;
            };
            let now = h.state();
            if now.on || now.starting {
                h.send(hotspot::Command::Stop);
            } else {
                fx.sheet = Some(Sheet::Form(hotspot_form(&now)));
            }
        }
        ("hotspot-setup", _) => {
            if let Some(h) = &s.network.hotspot {
                fx.sheet = Some(Sheet::Form(hotspot_form(&h.state())));
            }
        }
        ("vpn", _) => {
            fx.sheet = Some(Sheet::Form(
                Form::new(
                    "Import a VPN",
                    "The file your provider or office gave you.",
                    "Import",
                    Then::VpnImport,
                )
                .field(Field::new("File", "~/Downloads/")),
            ));
        }
        ("proxy", Value::Pick(i)) => {
            let mode = ["none", "manual", "auto"][i.min(2)];
            fx.task(system::later(move || {
                let said = system::run("gsettings", &["set", PROXY, "mode", mode]).err();
                reread(said)
            }));
        }
        ("proxy-server", _) => {
            fx.sheet = Some(Sheet::Form(
                Form::new("Proxy server", "Used for web pages.", "Save", Then::Proxy)
                    .field(Field::new("Server", extra.proxy_host.clone()))
                    .field(Field::new("Port", extra.proxy_port.to_string())),
            ));
        }
        _ => {}
    }
}

fn hotspot_form(now: &hotspot::State) -> Form {
    let name = if now.ssid.is_empty() {
        "nexus".to_owned()
    } else {
        now.ssid.clone()
    };
    let mut password = Field::secret("Password, 8 characters or more");
    password.value = now.password.0.clone();
    Form::new(
        "Mobile hotspot",
        "Others join with this name and password.",
        "Turn on",
        Then::Hotspot,
    )
    .field(Field::new("Name", name))
    .field(password)
    .field(Field::new("Data limit in MB, empty for none", ""))
}

/// `a.b.c.d/n`.
fn address(text: &str) -> bool {
    text.split_once('/').is_some_and(|(a, n)| {
        a.parse::<std::net::Ipv4Addr>().is_ok() && n.parse::<u8>().is_ok_and(|n| n <= 32)
    })
}

fn servers(text: &str) -> Option<Vec<String>> {
    text.split([',', ' ', ';'])
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<std::net::Ipv4Addr>().ok().map(|a| a.to_string()))
        .collect()
}

pub fn submit(s: &mut Shared, then: &Then, values: &[String], fx: &mut Fx) -> Result<(), String> {
    let value = |i: usize| values.get(i).map_or("", |v| v.trim()).to_owned();
    let secret = |i: usize| values.get(i).cloned().unwrap_or_default();
    match then {
        Then::WifiPassword(ssid) => {
            if secret(0).len() < 8 {
                return Err("A password has at least 8 characters.".into());
            }
            if let Some(net) = &s.network.network {
                net.send(Command::Connect {
                    ssid: ssid.clone(),
                    password: Some(Secret(secret(0))),
                    hidden: false,
                    security: None,
                });
            }
        }
        Then::WifiHidden => {
            if value(0).is_empty() || value(0).len() > 32 {
                return Err("The name has 1 to 32 characters.".into());
            }
            let key = secret(1);
            if !key.is_empty() && key.len() < 8 {
                return Err("A password has at least 8 characters.".into());
            }
            if let Some(net) = &s.network.network {
                net.send(Command::Connect {
                    ssid: value(0),
                    password: (!key.is_empty()).then(|| Secret(key.clone())),
                    hidden: true,
                    security: Some(if key.is_empty() {
                        Security::Open
                    } else {
                        Security::Wpa
                    }),
                });
            }
        }
        Then::WifiForget(ssid) => {
            if let Some(net) = &s.network.network {
                net.send(Command::Forget { ssid: ssid.clone() });
            }
        }
        Then::Address(uuid) => {
            let (ip, router) = (value(0), value(1));
            let dns = servers(&value(2)).ok_or("DNS servers are numbers, as 1.1.1.1.")?;
            let dns = dns.join(",");
            if ip.is_empty() {
                if !router.is_empty() {
                    return Err("Give an address for the router to go with.".into());
                }
                let own = if dns.is_empty() { "no" } else { "yes" };
                modify(
                    fx,
                    uuid,
                    &[
                        ("ipv4.method", "auto"),
                        ("ipv4.addresses", ""),
                        ("ipv4.gateway", ""),
                        ("ipv4.dns", &dns),
                        ("ipv4.ignore-auto-dns", own),
                    ],
                );
            } else {
                if !address(&ip) {
                    return Err("The address is written like 192.168.1.20/24.".into());
                }
                if !router.is_empty() && router.parse::<std::net::Ipv4Addr>().is_err() {
                    return Err("The router is an address, as 192.168.1.1.".into());
                }
                modify(
                    fx,
                    uuid,
                    &[
                        ("ipv4.method", "manual"),
                        ("ipv4.addresses", &ip),
                        ("ipv4.gateway", &router),
                        ("ipv4.dns", &dns),
                    ],
                );
            }
        }
        Then::Hotspot => {
            let limit = match value(2).as_str() {
                "" => None,
                n => Some(n.parse().map_err(|_| "The limit is a number of MB.")?),
            };
            let settings = hotspot::Settings {
                ssid: value(0),
                password: Secret(secret(1)),
                limit_mb: limit,
                ..hotspot::Settings::default()
            };
            if let Some(why) = settings.problem() {
                return Err(format!("{why}."));
            }
            if let Some(h) = &s.network.hotspot {
                h.send(hotspot::Command::Start(settings));
            }
        }
        Then::VpnImport => {
            let typed = value(0);
            let path = match (typed.strip_prefix("~/"), std::env::var("HOME")) {
                (Some(rest), Ok(home)) => format!("{home}/{rest}"),
                _ => typed,
            };
            if !std::path::Path::new(&path).is_file() {
                return Err("No such file.".into());
            }
            let kind = if path.ends_with(".conf") {
                "wireguard"
            } else if path.ends_with(".ovpn") {
                "openvpn"
            } else {
                return Err("A WireGuard .conf or an OpenVPN .ovpn file.".into());
            };
            steps(
                fx,
                vec![
                    ["connection", "import", "type", kind, "file", &path]
                        .map(str::to_owned)
                        .to_vec(),
                ],
                "VPN imported",
            );
        }
        Then::VpnRemove(uuid) => steps(
            fx,
            vec![vec!["connection".into(), "delete".into(), uuid.clone()]],
            "Removed",
        ),
        Then::Proxy => {
            let host = value(0);
            let port: u16 = value(1).parse().map_err(|_| "The port is a number.")?;
            if host.is_empty() || host.contains(char::is_whitespace) {
                return Err("Give the server's name or address.".into());
            }
            fx.task(system::later(move || {
                let port = port.to_string();
                let mut said = None;
                for kind in ["http", "https"] {
                    let schema = format!("{PROXY}.{kind}");
                    for (key, v) in [("host", &host), ("port", &port)] {
                        if let Err(e) = system::run("gsettings", &["set", &schema, key, v]) {
                            said = Some(e);
                        }
                    }
                }
                reread(said)
            }));
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_checked() {
        assert!(address("192.168.1.20/24") && !address("192.168.1.20") && !address("a/24"));
        assert_eq!(servers("1.1.1.1, 9.9.9.9").map(|s| s.len()), Some(2));
        assert_eq!(servers("x"), None);
        assert!(qr("WIFI:T:WPA;S:a;P:b;;").is_some());
    }
}
