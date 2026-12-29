//! What of `/etc` stays as it is now when one goes back, and why.

use crate::{Result, at, remove_tree, tree};
use std::{fs, path::Path};

/// Paths below `/etc`. A folder stays whole. A name ending in `*` is every file
/// that starts so.
pub const NOW: &[(&str, &str)] = &[
    // Who may sign in: accounts made since stay, changed passwords stay new.
    ("passwd", "accounts"),
    ("passwd-", "accounts"),
    ("shadow", "passwords"),
    ("shadow-", "passwords"),
    ("group", "groups"),
    ("group-", "groups"),
    ("gshadow", "groups"),
    ("gshadow-", "groups"),
    ("subuid", "accounts"),
    ("subuid-", "accounts"),
    ("subgid", "accounts"),
    ("subgid-", "accounts"),
    ("sudoers", "who may administer"),
    ("sudoers.d", "who may administer"),
    // What this computer is and where its disks are.
    ("hostname", "the computer's name"),
    ("hosts", "the computer's name"),
    ("machine-id", "identity towards the network"),
    ("fstab", "disks"),
    ("crypttab", "encrypted disks"),
    ("adjtime", "the clock stays in local time"),
    ("default/grub", "start-up words the person added"),
    ("default/grub.d", "start-up words the person added"),
    // The person's choices.
    ("localtime", "time zone"),
    ("timezone", "time zone"),
    ("locale.conf", "language"),
    ("locale.gen", "language"),
    ("default/locale", "language"),
    ("default/keyboard", "keyboard"),
    ("vconsole.conf", "keyboard"),
    ("nexus", "our own settings pages"),
    ("NetworkManager/system-connections", "Wi-Fi and network connections"),
    ("wireguard", "network connections"),
    ("cups/printers.conf*", "printers"),
    ("cups/classes.conf*", "printers"),
    ("cups/ppd", "printers"),
    ("ssh/ssh_host_*", "others know this computer by these keys"),
    ("apt/sources.list", "sources the person added"),
    ("apt/sources.list.d", "sources the person added"),
    ("apt/keyrings", "their keys"),
    ("apt/trusted.gpg.d", "their keys"),
];

/// Make `into`, a copy of the old `/etc`, keep what the live one says now.
/// What is not there now is not there afterwards.
pub fn overlay(live: &Path, into: &Path) -> Result<()> {
    for (path, _) in NOW {
        if let Some(prefix) = path.strip_suffix('*') {
            let (dir, start) = prefix.rsplit_once('/').unwrap_or(("", prefix));
            for base in [into, live] {
                for name in starting(&base.join(dir), start)? {
                    one(live, into, &format!("{dir}/{name}"))?;
                }
            }
        } else {
            one(live, into, path)?;
        }
    }
    Ok(())
}

fn starting(dir: &Path, start: &str) -> Result<Vec<String>> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for e in entries {
        if let Some(n) = at(dir, e)?.file_name().to_str()
            && n.starts_with(start)
        {
            found.push(n.to_owned());
        }
    }
    Ok(found)
}

fn one(live: &Path, into: &Path, rel: &str) -> Result<()> {
    let target = into.join(rel);
    // A folder on the way that is a link would lead out of the copy.
    for above in Path::new(rel).ancestors().skip(1) {
        if !above.as_os_str().is_empty()
            && fs::symlink_metadata(into.join(above)).is_ok_and(|m| !m.is_dir())
        {
            at(&target, fs::remove_file(into.join(above)))?;
        }
    }
    match fs::symlink_metadata(&target) {
        Ok(m) if m.is_dir() => remove_tree(&target)?,
        Ok(_) => at(&target, fs::remove_file(&target))?,
        Err(_) => {}
    }
    let source = live.join(rel);
    if fs::symlink_metadata(&source).is_err() {
        return Ok(());
    }
    if let Some(parent) = target.parent() {
        at(parent, fs::create_dir_all(parent))?;
    }
    let mut walk = tree::Walk::new(tree::How::Copy, false, &[], 0);
    walk.copy(&source, &target, "etc", &mut Vec::new(), &mut |_, _| {})
}
