//! Remote access to this computer (docs/remote-desktop.md): the rules for the
//! name and password, what the root helper keeps, the firewall rules and the
//! calls to the helper.
//!
//! The password itself is kept nowhere. Network Level Authentication (NTLM)
//! needs its MD4 ("NT") hash and nothing more. That hash is as good as the
//! password for signing in by RDP, so only root keeps it.

use std::io::Read;

use md4::{Digest, Md4};
use serde::{Deserialize, Serialize};

use crate::helper::{BUS_NAME, BUS_PATH, SYSTEM_TABLE, interface_name};

pub const PORT: u16 = 3389;
/// The only program that is given the account and the open port.
pub const PROGRAM: &str = "/usr/libexec/nexus-remoted";
/// Marks our rules in the system's table.
pub const TAG: &str = "nexus_remote";
pub const PASSWORD_LENGTH: std::ops::RangeInclusive<usize> = 10..=128;

const PRIVATE_V4: &str = "{ 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16 }";
const PRIVATE_V6: &str = "{ fc00::/7, fe80::/10 }";

/// What root keeps for one person, in `<uid>` of the state folder. Whether it
/// is on is a second file, `<uid>.on`, that the window manager may look at.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    /// The NT hash in hexadecimal.
    pub hash: String,
    /// The NetworkManager connections marked as private.
    #[serde(default)]
    pub private: Vec<String>,
}

impl Record {
    /// Mark a connection as private; an empty one is none.
    pub fn mark(&mut self, uuid: &str) -> Result<(), String> {
        if uuid.is_empty() || self.private.iter().any(|u| u == uuid) {
            return Ok(());
        }
        if self.private.len() >= 64 {
            return Err("too many networks".into());
        }
        self.private.push(uuid.to_owned());
        Ok(())
    }
}

/// What the person at the screen may see of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub on: bool,
    pub name: String,
    pub private: Vec<String>,
}

pub fn good_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

pub fn good_hash(hash: &str) -> bool {
    hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn good_uuid(uuid: &str) -> bool {
    uuid.len() == 36 && uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Why `password` will not do, if it will not.
pub fn refusal(password: &str) -> Option<&'static str> {
    let length = password.chars().count();
    if length < *PASSWORD_LENGTH.start() {
        Some("Use at least 10 characters")
    } else if length > *PASSWORD_LENGTH.end() {
        Some("Use at most 128 characters")
    } else if password.chars().any(char::is_control) {
        Some("Use only characters that can be typed")
    } else {
        None
    }
}

/// The NT hash of `password`, in hexadecimal.
pub fn nt_hash(password: &str) -> String {
    let mut wide: Vec<u8> = Vec::with_capacity(password.len() * 2);
    wide.extend(password.encode_utf16().flat_map(u16::to_le_bytes));
    let hash = Md4::digest(&wide);
    wide.fill(0);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// A password of 16 random letters and digits that cannot be mistaken for one
/// another, in groups of four: about 79 bits.
pub fn generate() -> std::io::Result<String> {
    const LETTERS: &[u8; 31] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut source = std::fs::File::open("/dev/urandom")?;
    let mut out = String::with_capacity(19);
    let mut byte = [0u8];
    while out.len() < 19 {
        if out.len() % 5 == 4 {
            out.push('-');
            continue;
        }
        source.read_exact(&mut byte)?;
        // 248 is the largest multiple of 31: every letter is as likely.
        if byte[0] < 248 {
            out.push(char::from(LETTERS[usize::from(byte[0] % 31)]));
        }
    }
    Ok(out)
}

/// The rules that let private addresses reach the port on `interfaces`, those
/// that carry a connection marked as private now.
pub fn rules<'a>(interfaces: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for name in interfaces.into_iter().filter(|n| interface_name(n)) {
        for from in [
            format!("ip saddr {PRIVATE_V4}"),
            format!("ip6 saddr {PRIVATE_V6}"),
        ] {
            out.push_str(&format!(
                "insert rule inet {SYSTEM_TABLE} input iifname \"{name}\" {from} tcp dport {PORT} accept comment \"{TAG}\"\n"
            ));
        }
    }
    out
}

async fn call<B>(method: &str, body: &B) -> zbus::Result<zbus::Message>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    zbus::Connection::system()
        .await?
        .call_method(Some(BUS_NAME), BUS_PATH, Some(BUS_NAME), method, body)
        .await
}

pub async fn state() -> zbus::Result<State> {
    let (on, name, private) = call("RemoteState", &()).await?.body().deserialize()?;
    Ok(State { on, name, private })
}

/// The name and the NT hash; only [`PROGRAM`] is given them.
pub async fn account() -> zbus::Result<(String, String)> {
    call("RemoteAccount", &()).await?.body().deserialize()
}

/// Asks once for the account password, then turns it on: with this name and
/// hash, or with those kept when both are empty, and with the connection `uuid`
/// marked as private unless that is empty.
pub async fn allow(name: &str, hash: &str, uuid: &str) -> zbus::Result<()> {
    call("RemoteAllow", &(name, hash, uuid)).await.map(drop)
}

pub async fn off() -> zbus::Result<()> {
    call("RemoteOff", &()).await.map(drop)
}

/// Marking a network as private asks for the password; taking it back does not.
pub async fn mark(uuid: &str, private: bool) -> zbus::Result<()> {
    call("RemoteNetwork", &(uuid, private)).await.map(drop)
}

/// Open the port for as long as `conn` is on the bus.
pub async fn open(conn: &zbus::Connection) -> zbus::Result<()> {
    conn.call_method(Some(BUS_NAME), BUS_PATH, Some(BUS_NAME), "RemoteOpen", &())
        .await
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_the_one_every_client_computes() {
        assert_eq!(nt_hash("password"), "8846f7eaee8fb117ad06bdd830b7586c");
        assert!(good_hash(&nt_hash("தமிழ் கடவுச்சொல்")));
    }

    #[test]
    fn a_network_is_marked_once_and_not_without_end() {
        let mut r = Record::default();
        r.mark("").unwrap();
        r.mark("a").unwrap();
        r.mark("a").unwrap();
        assert_eq!(r.private, ["a"]);
        r.private = vec![String::new(); 64];
        assert!(r.mark("b").is_err());
    }

    #[test]
    fn short_long_and_strange_passwords_are_refused() {
        assert!(refusal("123456789").is_some());
        assert!(refusal("1234567890").is_none());
        assert!(refusal(&"x".repeat(129)).is_some());
        assert!(refusal("twelve chars\n").is_some());
    }

    #[test]
    fn generated_ones_are_long_enough_and_differ() {
        let (a, b) = (generate().unwrap(), generate().unwrap());
        assert!(a.len() == 19 && refusal(&a).is_none() && a != b, "{a} {b}");
    }

    #[test]
    fn names_hashes_and_connections_are_checked() {
        assert!(good_name("asha.k-2"));
        for bad in ["", "a b", "a\\b", "a@b", &"x".repeat(33)] {
            assert!(!good_name(bad), "{bad}");
        }
        assert!(!good_hash("8846f7eaee8fb117ad06bdd830b7586"));
        assert!(good_uuid("12345678-90ab-cdef-1234-567890abcdef"));
        assert!(!good_uuid("../../../../../../../../etc/shadow12"));
    }

    #[test]
    fn rules_name_the_interface_and_only_private_senders() {
        let text = rules(["wlan0", "bad\"; flush ruleset"]);
        assert_eq!(text.lines().count(), 2);
        assert!(
            text.lines()
                .all(|l| l.contains("iifname \"wlan0\"") && l.contains("saddr {"))
        );
        assert!(rules([]).is_empty());
    }
}
