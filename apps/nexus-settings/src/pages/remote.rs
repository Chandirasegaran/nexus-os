//! Remote desktop: letting another computer connect to this one
//! (docs/remote-desktop.md). The switch, the name and the password are the root
//! helper's to keep, and it asks for the account password before it lets more
//! in; who is connected is the window manager's.

use super::{Fx, Msg, State as Shared, Then, system};
use crate::{
    rows::{Control, Group, Row, Value, group},
    sheet::{Field, Form, Sheet, wipe},
};
use nexus_ipc::{Client, Event, Reply, Request};
use nexus_system::remote;
use std::{path::Path, time::Duration};

const PROGRAM: &str = "/usr/libexec/nexus-remoted";

/// What the page shows, read together.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub kept: remote::State,
    pub from: Option<String>,
    /// (connection id, name) of each network in use.
    pub networks: Vec<(String, String)>,
    pub computer: String,
    pub addresses: String,
    pub fingerprint: String,
    /// Why the helper could not be asked.
    pub error: Option<String>,
}

#[derive(Default)]
pub struct State {
    seen: Option<Seen>,
    following: bool,
}

impl Seen {
    /// The network to open when nobody could connect yet: the one in use, if
    /// none in use is private.
    fn to_open(&self) -> Option<&(String, String)> {
        let private = |n: &&(String, String)| self.kept.private.contains(&n.0);
        match self.networks.iter().find(private) {
            Some(_) => None,
            None => self.networks.first(),
        }
    }
}

/// `nmcli -t` puts a `\` before a `:` that is part of a name.
fn networks(list: &str) -> Vec<(String, String)> {
    list.lines()
        .filter_map(|line| {
            let (uuid, rest) = line.split_once(':')?;
            let (kind, name) = rest.split_once(':')?;
            // Not the loopback, and no bridges of containers.
            matches!(kind, "802-3-ethernet" | "802-11-wireless" | "wireguard").then(|| {
                (
                    uuid.to_owned(),
                    name.replace("\\:", ":").replace("\\\\", "\\"),
                )
            })
        })
        .collect()
}

fn fingerprint() -> String {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")));
    base.and_then(|b| std::fs::read_to_string(b.join("nexusos/remote/fingerprint")).ok())
        .unwrap_or_default()
}

fn read() -> Seen {
    let (kept, error) = match async_io::block_on(remote::state()) {
        Ok(kept) => (kept, None),
        Err(e) => (remote::State::default(), Some(e.to_string())),
    };
    let from = match Client::connect().and_then(|mut c| c.request(&Request::Remote)) {
        Ok(Reply::Remote { from }) => from,
        _ => None,
    };
    let list = system::run(
        "nmcli",
        &["-t", "-f", "UUID,TYPE,NAME", "connection", "show", "--active"],
    );
    Seen {
        kept,
        from,
        networks: networks(&list.unwrap_or_default()),
        computer: std::fs::read_to_string("/proc/sys/kernel/hostname")
            .unwrap_or_default()
            .trim()
            .to_owned(),
        addresses: system::run("hostname", &["-I"])
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(", "),
        fingerprint: fingerprint(),
        error,
    }
}

fn reread(said: Option<String>) -> Msg {
    Msg::Remote(Box::new(read()), said)
}

/// Read again whenever somebody connects or leaves.
fn follow(tx: &async_channel::Sender<Msg>) -> std::io::Result<()> {
    let mut client = Client::connect()?;
    client.send(&Request::Subscribe)?;
    while let Some(line) = client.line()? {
        if matches!(serde_json::from_str(&line), Ok(Event::Remote { .. }))
            && tx.send_blocking(reread(None)).is_err()
        {
            break;
        }
    }
    Ok(())
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
    if !Path::new(PROGRAM).exists() {
        return;
    }
    fx.task(system::later(|| reread(None)));
    if !std::mem::replace(&mut s.remote.following, true) {
        let (tx, rx) = async_channel::unbounded();
        std::thread::spawn(move || follow(&tx));
        fx.task(iced::Task::run(rx, |m| m));
    }
}

pub fn update(s: &mut Shared, seen: Seen) {
    s.remote.seen = Some(seen);
}

fn rows(installed: bool, seen: Option<&Seen>) -> Vec<Group> {
    const NAME: &str = "Remote desktop";
    let only = |row: Row| vec![group(NAME, vec![row])];
    if !installed {
        return only(Row::info("remote-state", NAME, "Not installed"));
    }
    let Some(seen) = seen else {
        return only(Row::info("remote-state", NAME, "\u{2026}"));
    };
    if let Some(why) = &seen.error {
        return only(Row::info("remote-state", "Cannot be changed now", "").help(why.clone()));
    }
    let on = seen.kept.on;
    let mut top = vec![
        Row::toggle("remote-on", "Let others connect to this computer", on)
            .help("They see this screen and use it as you do. The network in use becomes a private one: others on it can connect."),
        Row::button("remote-account", "Name and password", "Change")
            .help("Of their own, for connecting from another computer."),
        Row::button("remote-generate", "Password made for you", "Make one")
            .help("Long and random, shown once."),
    ];
    if let Some((_, name)) = seen.to_open().filter(|_| on) {
        top.insert(
            1,
            Row::button("remote-open", "Nobody can connect yet", "Allow")
                .help(format!("\u{201c}{name}\u{201d} is not marked as private.")),
        );
    }
    // One plain sentence about the internet.
    top.push(Row::info("remote-vpn", "Over the internet", "Use a VPN")
        .help("Do not open a port on your router for this."));
    let mut groups = vec![group(NAME, top)];
    if !on {
        return groups;
    }
    let mut reach = vec![
        Row::info("remote-name", "Computer name", seen.computer.clone()),
        Row::info("remote-address", "Address", seen.addresses.clone()),
        Row::info("remote-user", "User name", seen.kept.name.clone()),
    ];
    if !seen.fingerprint.is_empty() {
        reach.push(Row::new(
            "remote-print",
            "Certificate",
            Control::Note(format!(
                "Certificate fingerprint, to compare when first connecting: {}",
                seen.fingerprint
            )),
        ));
    }
    groups.push(group("To connect", reach));
    let mut private: Vec<Row> = seen
        .networks
        .iter()
        .map(|(uuid, name)| {
            Row::toggle(
                format!("remote-net:{uuid}"),
                name.clone(),
                seen.kept.private.contains(uuid),
            )
            .help("A private network: others on it can connect.")
        })
        .collect();
    if private.is_empty() {
        private.push(Row::info("remote-nonet", "No network", "Connect to one first"));
    }
    groups.push(group("Private networks", private));
    let who = match &seen.from {
        Some(from) => Row::button("remote-who", from.clone(), "Disconnect").help("Connected now"),
        None => Row::info("remote-who", "Nobody is connected", ""),
    };
    groups.push(group("Who is connected", vec![who]));
    groups
}

pub fn groups(s: &Shared) -> Vec<Group> {
    rows(Path::new(PROGRAM).exists(), s.remote.seen.as_ref())
}

fn form(login: &str, password: &str) -> Sheet {
    let name = Field::new("User name", login);
    let form = if password.is_empty() {
        Form::new(
            "Name and password for connecting",
            "At least 10 characters, and not your PIN. Saving asks for your own password and lets others on this network connect.",
            "Save",
            Then::RemoteAccount,
        )
        .field(name)
        .field(Field::secret("Password"))
        .field(Field::secret("Password again"))
    } else {
        // Shown, to be written down.
        Form::new(
            "Your new password",
            "Write it down now: it is not shown again. Saving asks for your own password and lets others on this network connect.",
            "Save",
            Then::RemoteAccount,
        )
        .field(name)
        .field(Field::new("Password", password))
    };
    Sheet::Form(form)
}

/// Ask the helper, then show how things are.
fn ask<F>(fx: &mut Fx, done: &'static str, call: F)
where
    F: FnOnce() -> Result<(), String> + Send + 'static,
{
    fx.task(system::later(move || {
        let said = match call() {
            Ok(()) => done.to_owned(),
            Err(why) => why,
        };
        // It starts when it is on, and leaves by itself when it is not.
        let _ = Client::connect().and_then(|mut c| c.request(&Request::RemoteStart));
        // The certificate of the first time takes a moment.
        std::thread::sleep(Duration::from_secs(2));
        reread(Some(said))
    }));
}

fn helper(call: impl Future<Output = zbus::Result<()>>) -> Result<(), String> {
    async_io::block_on(call).map_err(|_| "Not changed".to_owned())
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    let Some(seen) = &s.remote.seen else {
        return;
    };
    let kept = seen.kept.clone();
    let open = seen.to_open().map(|n| n.0.clone()).unwrap_or_default();
    let login = super::accounts::me().login;
    let name = if kept.name.is_empty() { &login } else { &kept.name };
    match id {
        "remote-on" if kept.on => ask(fx, "Off", || helper(remote::off())),
        // Without a name and a password there is nothing to turn on yet.
        "remote-on" if kept.name.is_empty() => fx.sheet = Some(form(name, "")),
        "remote-on" | "remote-open" => {
            ask(fx, "On", move || helper(remote::allow("", "", &open)));
        }
        "remote-account" => fx.sheet = Some(form(name, "")),
        "remote-generate" => match remote::generate() {
            Ok(password) => fx.sheet = Some(form(name, &password)),
            Err(e) => fx.say(format!("No password made: {e}")),
        },
        "remote-who" if value == Value::Press(0) => {
            let _ = Client::connect().and_then(|mut c| c.request(&Request::RemoteDisconnect));
        }
        _ => {
            if let Some(uuid) = id.strip_prefix("remote-net:") {
                let (uuid, private) = (uuid.to_owned(), !kept.private.iter().any(|u| u == uuid));
                ask(fx, "Changed", move || helper(remote::mark(&uuid, private)));
            }
        }
    }
}

/// Whether `password` is the PIN. Without the PIN service there is none.
fn is_pin(login: &str, password: &str) -> bool {
    use nexus_auth::pin;
    let words: [&[u8]; 3] = [b"same", login.as_bytes(), password.as_bytes()];
    matches!(
        pin::ask(Path::new(pin::SOCKET), &words),
        Ok(pin::Reply::Ok)
    )
}

pub fn submit(s: &Shared, values: &[String], fx: &mut Fx) -> Result<(), String> {
    let open = s.remote.seen.as_ref().and_then(Seen::to_open);
    let open = open.map(|n| n.0.clone()).unwrap_or_default();
    let value = |i: usize| values.get(i).map_or("", String::as_str);
    let name = value(0).trim().to_owned();
    if !remote::good_name(&name) {
        return Err("For the name use up to 32 letters, digits, dots and dashes.".into());
    }
    if let Some(why) = remote::refusal(value(1)) {
        return Err(why.into());
    }
    // A password made for the person has no second field.
    if values.len() > 2 && value(1) != value(2) {
        return Err("The two passwords differ.".into());
    }
    let mut password = value(1).to_owned();
    ask(fx, "Saved", move || {
        let login = super::accounts::me().login;
        let pin = is_pin(&login, &password);
        let hash = remote::nt_hash(&password);
        wipe(&mut password);
        if pin {
            return Err("Not saved: choose a password that is not your PIN".into());
        }
        helper(remote::allow(&name, &hash, &open))
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_networks_with_their_names() {
        let list = "u1:802-11-wireless:Cafe\\: upstairs\nu2:loopback:lo\nu3:bridge:docker0\n";
        assert_eq!(networks(list), [("u1".into(), "Cafe: upstairs".into())]);
    }

    #[test]
    fn the_network_in_use_is_opened_unless_one_already_is() {
        let mut seen = Seen {
            networks: vec![("a".into(), "Home".into()), ("b".into(), "Cable".into())],
            ..Seen::default()
        };
        assert_eq!(seen.to_open().map(|n| &n.0[..]), Some("a"));
        // It is said in plain words when it is on and nobody can come in.
        let words = |s: &Seen| format!("{:?}", rows(true, Some(s)));
        assert!(!words(&seen).contains("remote-open"));
        seen.kept.on = true;
        assert!(words(&seen).contains("remote-open"));
        seen.kept.private = vec!["old".into(), "b".into()];
        assert_eq!(seen.to_open(), None);
        assert!(!words(&seen).contains("remote-open"));
    }

    #[test]
    fn nothing_to_switch_without_the_program_or_the_helper() {
        let words = |g: Vec<Group>| format!("{g:?}");
        assert!(!words(rows(false, None)).contains("remote-on"));
        let failed = Seen {
            error: Some("no helper".into()),
            ..Seen::default()
        };
        assert!(!words(rows(true, Some(&failed))).contains("remote-on"));
        let off = words(rows(true, Some(&Seen::default())));
        assert!(off.contains("remote-on") && !off.contains("remote-who"));
    }
}
