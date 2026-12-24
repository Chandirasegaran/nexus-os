//! The parts of the system, which cannot be removed here.

use crate::Plan;

/// More names come from this file; the image build adds the packages that hold
/// the libraries of our own programs.
pub const LIST: &str = "/usr/share/nexusos/protected-packages";

/// `*` at the end stands for anything.
const BUILT_IN: &[&str] = &[
    "nexus*",
    "linux-image-amd64",
    "linux-base",
    "grub*",
    "shim*",
    "initramfs-tools*",
    "cryptsetup*",
    "systemd",
    "systemd-sysv",
    "systemd-boot*",
    "libsystemd0",
    "libpam-systemd",
    "udev",
    "dbus",
    "dbus-daemon",
    "dbus-user-session",
    "libc6",
    "apt",
    "dpkg",
    "dpkg-repack",
    "bash",
    "coreutils",
    "login",
    "passwd",
    "sudo",
    "polkitd",
    "pkexec",
    "greetd",
    "network-manager",
    "wpasupplicant",
    "firmware-*",
    "xwayland",
    "pipewire",
    "wireplumber",
    // Loaded while running, so no program lists them as its libraries.
    "libgl1*",
    "libegl*",
    "libglx*",
    "libgbm1",
    "mesa-*",
    "libvulkan1",
    "xkb-data",
    "seatd",
    "bubblewrap",
];

pub struct Protected(Vec<String>);

impl Protected {
    /// `essential`: packages dpkg itself marks Essential or required.
    pub fn new(listed: &str, essential: impl IntoIterator<Item = String>) -> Self {
        let mut all: Vec<String> = BUILT_IN.iter().map(|s| (*s).to_owned()).collect();
        all.extend(
            listed
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_owned),
        );
        all.extend(essential);
        Self(all)
    }

    pub fn holds(&self, name: &str) -> bool {
        let name = name.split(':').next().unwrap_or(name);
        self.0.iter().any(|p| match p.strip_suffix('*') {
            Some(start) => name.starts_with(start),
            None => p == name,
        })
    }

    /// Why this plan must not be done: it takes a part of the system away and
    /// does not put it back.
    pub fn refusal(&self, plan: &Plan, asked: &[String]) -> Option<String> {
        let taken: Vec<&str> = plan
            .remove
            .iter()
            .map(|c| c.name.as_str())
            .filter(|n| self.holds(n))
            .collect();
        let first = taken.first()?;
        Some(if asked.iter().any(|a| self.holds(a)) {
            format!("{first} is a part of NexusOS and cannot be removed.")
        } else {
            let more = match taken.len() {
                1 => String::new(),
                n => format!(" and {} more", n - 1),
            };
            format!("This would also remove {first}{more}, which NexusOS needs.")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Change;

    #[test]
    fn system_parts_stay() {
        let p = Protected::new("# comment\nlibwayland-server0\n", ["base-files".to_owned()]);
        for yes in [
            "nexus-comp",
            "libc6:amd64",
            "grub-efi-amd64",
            "base-files",
            "libwayland-server0",
        ] {
            assert!(p.holds(yes), "{yes}");
        }
        for no in ["firefox-esr", "libc6-dev-foo", "vlc"] {
            assert!(!p.holds(no), "{no}");
        }
        let plan = Plan {
            remove: vec![Change {
                name: "greetd".into(),
                ..Change::default()
            }],
            ..Plan::default()
        };
        assert!(
            p.refusal(&plan, &["vlc".into()])
                .unwrap()
                .contains("also remove greetd")
        );
        assert!(
            p.refusal(&plan, &["greetd".into()])
                .unwrap()
                .starts_with("greetd is a part")
        );
        assert_eq!(p.refusal(&Plan::default(), &[]), None);
    }
}
