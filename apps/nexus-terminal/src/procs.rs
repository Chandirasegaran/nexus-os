//! What is running in a terminal, read from `/proc`.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// The shell itself is waiting.
    #[default]
    Shell,
    Command,
    /// Running as administrator.
    Root,
    Ssh,
    Container,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Running {
    pub kind: Kind,
    /// Name of the program in front, empty for the shell.
    pub name: String,
    pub pid: u32,
}

pub fn classify(argv: &[String], comm: &str, uid: u32, own_uid: u32) -> Kind {
    let base = |s: &str| {
        s.rsplit('/')
            .next()
            .unwrap_or(s)
            .trim_start_matches('-')
            .to_string()
    };
    let first = argv.first().map(|a| base(a)).unwrap_or_default();
    let names = [comm, first.as_str()];
    let is = |list: &[&str]| names.iter().any(|n| list.contains(n));
    let sub = argv.get(1).map(String::as_str);
    if is(&["ssh", "mosh-client", "sftp", "scp"]) {
        Kind::Ssh
    } else if is(&["docker", "podman"]) && matches!(sub, Some("exec" | "run" | "attach"))
        || is(&["distrobox", "distrobox-enter", "toolbox"])
    {
        Kind::Container
    } else if is(&["sudo", "su", "doas", "pkexec"]) || (uid == 0 && own_uid != 0) {
        Kind::Root
    } else {
        Kind::Command
    }
}

fn uid_of(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status.lines().find(|l| l.starts_with("Uid:"))?;
    // The effective user.
    line.split_whitespace().nth(2)?.parse().ok()
}

/// The program in front, given the terminal's foreground process group and the
/// shell that was started in it.
pub fn inspect(pgrp: u32, shell: u32) -> Running {
    let comm = std::fs::read_to_string(format!("/proc/{pgrp}/comm"))
        .unwrap_or_default()
        .trim()
        .to_string();
    let argv: Vec<String> = std::fs::read(format!("/proc/{pgrp}/cmdline"))
        .unwrap_or_default()
        .split(|&b| b == 0)
        .filter(|a| !a.is_empty())
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    let own = rustix::process::getuid().as_raw();
    let uid = uid_of(pgrp).unwrap_or(own);
    let mut kind = classify(&argv, &comm, uid, own);
    if pgrp == shell && !matches!(kind, Kind::Ssh | Kind::Container) {
        // A profile may run a program directly instead of a shell.
        let name = comm.trim_start_matches('-');
        if kind == Kind::Command && (name.ends_with("sh") || name.is_empty()) {
            kind = Kind::Shell;
        }
    }
    Running {
        kind,
        name: if kind == Kind::Shell {
            String::new()
        } else {
            crate::filter::clean(&comm)
        },
        pid: pgrp,
    }
}

pub fn cwd_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .filter(|p| Path::is_dir(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    #[test]
    fn kinds() {
        let k = |a: &str, uid| classify(&argv(a), "", uid, 1000);
        assert_eq!(k("vim x", 1000), Kind::Command);
        assert_eq!(k("sudo apt update", 0), Kind::Root);
        assert_eq!(k("apt update", 0), Kind::Root);
        assert_eq!(k("/usr/bin/ssh host", 1000), Kind::Ssh);
        assert_eq!(k("docker exec -it a sh", 1000), Kind::Container);
        assert_eq!(k("docker ps", 1000), Kind::Command);
        assert_eq!(k("distrobox enter a", 1000), Kind::Container);
    }
}
