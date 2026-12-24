//! What the user chose, and the checks on it. Secrets are never part of this.

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    EraseDisk,
    AlongsideWindows,
    AlongsideLinux,
    UseFreeSpace,
    Manual,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Manual {
    /// Partition to format as `/`.
    pub root: String,
    /// Existing EFI System Partition (UEFI). Never formatted.
    pub esp: Option<String>,
    /// Partition to format as `/boot`; required with encryption.
    pub boot: Option<String>,
    /// Partitions by hand, in the order the user made them. When there is any,
    /// the three names above are not used.
    pub changes: Vec<Change>,
}

/// What a partition is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Use {
    Root,
    Home,
    Boot,
    Swap,
    Data,
}

impl Use {
    /// Where it is mounted.
    pub fn path(self) -> &'static str {
        match self {
            Use::Root => "/",
            Use::Home => "/home",
            Use::Boot => "/boot",
            Use::Swap => "swap",
            Use::Data => "/data",
        }
    }
}

/// The file system to format with. `/boot` is always ext4, swap has none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fs {
    #[default]
    Ext4,
    Btrfs,
    Xfs,
}

impl Fs {
    pub fn name(self) -> &'static str {
        match self {
            Fs::Ext4 => "ext4",
            Fs::Btrfs => "btrfs",
            Fs::Xfs => "xfs",
        }
    }
}

/// An existing partition, exactly as it was when the user chose it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartRef {
    pub path: String,
    /// The partition's unique id (GPT), or "disk signature-number" (MBR).
    pub id: String,
    pub start: u64,
    pub sectors: u64,
}

/// One wish of the page "Partitions by hand". What is not named stays as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Change {
    Keep {
        part: PartRef,
    },
    /// `typed` is the partition's name, typed by the user.
    Delete {
        part: PartRef,
        #[serde(default)]
        typed: String,
    },
    /// A partition that stays: made smaller, formatted, used, or several.
    Set {
        part: PartRef,
        #[serde(default)]
        shrink_mib: Option<u64>,
        #[serde(default)]
        format: Option<Fs>,
        #[serde(default)]
        mount: Option<Use>,
        /// Needed to format something that holds anything.
        #[serde(default)]
        typed: String,
    },
    /// A new partition in free space.
    Create {
        start: u64,
        mib: u64,
        mount: Use,
        #[serde(default)]
        fs: Fs,
    },
}

impl Change {
    pub fn part(&self) -> Option<&PartRef> {
        match self {
            Change::Keep { part } | Change::Delete { part, .. } | Change::Set { part, .. } => {
                Some(part)
            }
            Change::Create { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Keyboard {
    pub layout: String,
    pub variant: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Nvidia {
    #[default]
    Nouveau,
    Proprietary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answers {
    pub mode: Mode,
    pub disk: String,
    /// The partition room is taken from (alongside-linux, or one of several
    /// Windows).
    #[serde(default)]
    pub from: Option<String>,
    /// Space for NexusOS (alongside-windows, use-free-space).
    #[serde(default)]
    pub size_gib: Option<u64>,
    #[serde(default)]
    pub manual: Manual,
    #[serde(default)]
    pub encrypt: bool,
    pub full_name: String,
    pub username: String,
    pub hostname: String,
    pub locale: String,
    pub keyboard: Keyboard,
    pub timezone: String,
    #[serde(default)]
    pub nvidia: Nvidia,
    /// Show the time as 1:00 pm, not 13:00.
    #[serde(default)]
    pub clock_12h: bool,
    /// The user accepted Microsoft's licence for its core fonts.
    #[serde(default)]
    pub microsoft_fonts: bool,
}

/// Read from stdin by `apply` only.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Secrets {
    pub password: Zeroizing<String>,
    #[serde(default)]
    pub passphrase: Option<Zeroizing<String>>,
}

impl Secrets {
    pub fn check(&self, encrypt: bool) -> Result<(), String> {
        let fine = |s: &str| !s.contains(['\n', '\r', '\0']) && s.len() <= 512;
        if self.password.is_empty() || !fine(&self.password) {
            return Err("The password must not be empty or contain line breaks.".into());
        }
        match &self.passphrase {
            Some(p) if encrypt && (p.chars().count() < 8 || !fine(p)) => {
                Err("The disk passphrase needs at least 8 characters.".into())
            }
            None if encrypt => Err("Encryption was chosen but no passphrase was given.".into()),
            _ => Ok(()),
        }
    }
}

const RESERVED_USERS: &[&str] = &[
    "root", "live", "daemon", "bin", "sys", "sync", "games", "man", "lp", "mail", "news", "uucp",
    "proxy", "www-data", "backup", "list", "irc", "nobody", "sudo", "adm", "tty", "disk", "audio",
    "video", "users", "nogroup", "staff", "shadow", "utmp", "plugdev", "netdev", "admin",
];

fn chars(s: &str, extra: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || extra.as_bytes().contains(&b))
}

pub fn valid_username(s: &str) -> bool {
    s.len() <= 32
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && chars(s, "_-")
        && !s.bytes().any(|b| b.is_ascii_uppercase())
        && !RESERVED_USERS.contains(&s)
}

pub fn valid_hostname(s: &str) -> bool {
    (1..=63).contains(&s.len())
        && chars(s, "-")
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s != "localhost"
}

pub fn valid_full_name(s: &str) -> bool {
    s.len() <= 128 && !s.chars().any(|c| c.is_control() || c == ':' || c == ',')
}

/// Only UTF-8 locales, e.g. `en_US.UTF-8` or `sr_RS.UTF-8@latin`.
pub fn valid_locale(s: &str) -> bool {
    let (base, modifier) = s.split_once('@').unwrap_or((s, "x"));
    base.strip_suffix(".UTF-8").is_some_and(|l| {
        (2..=12).contains(&l.len()) && chars(l, "_") && chars(modifier, "") && !modifier.is_empty()
    })
}

pub fn valid_timezone(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && chars(s, "/_-+")
        && s.split('/').all(|p| !p.is_empty() && p != "..")
}

pub fn valid_keyboard(k: &Keyboard) -> bool {
    let ok = |s: &str| s.len() <= 64 && chars(s, ",_-()");
    !k.layout.is_empty() && ok(&k.layout) && ok(&k.variant)
}

/// Primary layouts that cannot type the Latin letters of a user name.
const NON_LATIN: &[&str] = &[
    "am", "ara", "bd", "bg", "by", "ge", "gr", "il", "in", "ir", "kh", "kz", "la", "lk", "mk",
    "mm", "mn", "np", "ru", "th", "ua",
];

/// Keyboard for the desktop and for the console. A lone non-Latin layout such
/// as `in`/`tamilnet` gets English as the second layout on the desktop. The
/// console and the disk passphrase prompt start with English, or the user could
/// not type the user name or passphrase there.
pub fn keyboards(k: &Keyboard) -> (Keyboard, Keyboard) {
    let pair = |layout: String, variant: String| Keyboard { layout, variant };
    let l = k.layout.as_str();
    if NON_LATIN.contains(&l) && !(l == "in" && k.variant == "eng") {
        (
            pair(format!("{l},us"), format!("{},", k.variant)),
            pair(format!("us,{l}"), format!(",{}", k.variant)),
        )
    } else {
        (k.clone(), k.clone())
    }
}

pub fn is_safe_dev_path(id: &str) -> bool {
    id.strip_prefix("/dev/").is_some_and(|rest| {
        !rest.is_empty() && !rest.ends_with('/') && !rest.contains("//") && chars(rest, "/_-")
    })
}

impl Answers {
    pub fn check(&self) -> Result<(), String> {
        let m = &self.manual;
        let paths = [
            Some(self.disk.as_str()),
            self.from.as_deref(),
            m.esp.as_deref(),
            m.boot.as_deref(),
        ];
        let root = (self.mode == Mode::Manual && m.changes.is_empty()).then_some(m.root.as_str());
        let named = m
            .changes
            .iter()
            .filter_map(|c| c.part())
            .map(|p| p.path.as_str());
        let bad = |what: &str| Err(format!("That {what} cannot be used."));
        if !paths
            .into_iter()
            .flatten()
            .chain(root)
            .chain(named)
            .all(is_safe_dev_path)
        {
            bad("disk or partition name")
        } else if m.changes.len() > 200 {
            bad("list of partition changes")
        } else if !valid_full_name(&self.full_name) {
            bad("full name (no ':' or ',')")
        } else if !valid_username(&self.username) {
            bad("user name (lower-case letters, digits, '-' and '_', starting with a letter)")
        } else if !valid_hostname(&self.hostname) {
            bad("computer name (letters, digits and '-')")
        } else if !valid_locale(&self.locale) {
            bad("language")
        } else if !valid_timezone(&self.timezone) {
            bad("time zone")
        } else if !valid_keyboard(&self.keyboard) {
            bad("keyboard layout")
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_and_host_names() {
        for good in ["asha", "a1", "jo-ann_2"] {
            assert!(valid_username(good), "{good}");
        }
        for bad in [
            "",
            "Root",
            "root",
            "live",
            "1abc",
            "a b",
            "a;b",
            "-a",
            "a:b",
            &"a".repeat(33),
        ] {
            assert!(!valid_username(bad), "{bad}");
        }
        for good in ["nexus", "My-PC", "7"] {
            assert!(valid_hostname(good), "{good}");
        }
        for bad in ["", "-a", "a-", "a.b", "a b", "localhost", &"a".repeat(64)] {
            assert!(!valid_hostname(bad), "{bad}");
        }
    }

    #[test]
    fn locale_zone_keyboard_and_paths() {
        assert!(valid_locale("en_US.UTF-8") && valid_locale("sr_RS.UTF-8@latin"));
        assert!(
            !valid_locale("en_US") && !valid_locale("x.UTF-8") && !valid_locale("en_US.UTF-8\n")
        );
        assert!(valid_timezone("Asia/Kolkata") && valid_timezone("Etc/GMT+5"));
        assert!(!valid_timezone("../etc/shadow") && !valid_timezone("/Asia"));
        assert!(!valid_full_name("a:b") && !valid_full_name("a\nb") && valid_full_name("Åsa R."));
        assert!(!valid_keyboard(&Keyboard {
            layout: "us\"".into(),
            variant: String::new()
        }));
        assert!(is_safe_dev_path("/dev/nvme0n1p1") && is_safe_dev_path("/dev/vda"));
        for bad in [
            "/dev/",
            "/dev/sda/",
            "/dev/sda;rm",
            "../etc/shadow",
            "/dev/../x",
        ] {
            assert!(!is_safe_dev_path(bad), "{bad}");
        }
    }

    #[test]
    fn tamil_keeps_english_at_hand() {
        let k = |l: &str, v: &str| Keyboard {
            layout: l.into(),
            variant: v.into(),
        };
        let (desktop, console) = keyboards(&k("in", "tamilnet"));
        assert_eq!(
            (desktop.layout.as_str(), desktop.variant.as_str()),
            ("in,us", "tamilnet,")
        );
        assert_eq!(
            (console.layout.as_str(), console.variant.as_str()),
            ("us,in", ",tamilnet")
        );
        for latin in [k("us", ""), k("in", "eng"), k("us,in", ",tamilnet")] {
            assert_eq!(keyboards(&latin).1.layout, latin.layout);
        }
        assert!(valid_locale("ta_IN.UTF-8"));
    }

    #[test]
    fn secrets_rules() {
        let s = |p: &str, d: Option<&str>| Secrets {
            password: Zeroizing::new(p.into()),
            passphrase: d.map(|d| Zeroizing::new(d.into())),
        };
        assert!(s("pw", None).check(false).is_ok());
        assert!(s("", None).check(false).is_err());
        assert!(s("a\nroot:x", None).check(false).is_err());
        assert!(s("pw", None).check(true).is_err());
        assert!(s("pw", Some("short")).check(true).is_err());
        assert!(s("pw", Some("long enough")).check(true).is_ok());
    }
}
