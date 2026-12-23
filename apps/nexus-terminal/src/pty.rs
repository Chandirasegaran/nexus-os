//! A pseudo-terminal and the program on the other end.

use rustix::{
    fs::{Mode, OFlags},
    pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt},
    termios::{Winsize, tcgetpgrp, tcsetwinsize},
};
use std::{
    fs::File,
    io,
    os::{fd::AsFd, unix::process::CommandExt},
    path::Path,
    process::{Child, Command, Stdio},
};

pub struct Spawn<'a> {
    /// Program and arguments; never passed through a shell.
    pub argv: &'a [String],
    /// Start as a login shell (a leading "-" in the program's name).
    pub login: bool,
    pub cwd: Option<&'a Path>,
    pub cols: u16,
    pub rows: u16,
}

pub fn open(spawn: &Spawn<'_>) -> io::Result<(File, Child)> {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
    grantpt(&master)?;
    unlockpt(&master)?;
    let name = ptsname(&master, Vec::new())?;
    let slave = File::from(rustix::fs::open(
        &*name,
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let master = File::from(master);
    resize(&master, spawn.cols, spawn.rows, 0, 0)?;

    let program = spawn
        .argv
        .first()
        .ok_or_else(|| io::Error::other("no program to run"))?;
    let mut cmd = Command::new(program);
    cmd.args(&spawn.argv[1..])
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave))
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("TERM_PROGRAM", "nexus-terminal")
        .env_remove("COLUMNS")
        .env_remove("LINES")
        .env_remove("NEXUS_TERMINAL_DEBUG");
    if spawn.login {
        let base = Path::new(program)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        cmd.arg0(format!("-{base}"));
    }
    if let Some(dir) = spawn.cwd.filter(|d| d.is_dir()) {
        cmd.current_dir(dir).env("PWD", dir);
    } else if let Some(home) = std::env::var_os("HOME") {
        cmd.current_dir(&home).env("PWD", &home);
    }
    // SAFETY: only async-signal-safe system calls between fork and exec.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(|| {
            rustix::process::setsid()?;
            rustix::process::ioctl_tiocsctty(rustix::stdio::stdin())?;
            Ok(())
        });
    }
    let child = cmd.spawn()?;
    Ok((master, child))
}

pub fn resize(master: &impl AsFd, cols: u16, rows: u16, width: u16, height: u16) -> io::Result<()> {
    tcsetwinsize(
        master,
        Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: width,
            ws_ypixel: height,
        },
    )?;
    Ok(())
}

/// The process group in front on the terminal.
pub fn foreground(master: &impl AsFd) -> Option<u32> {
    tcgetpgrp(master)
        .ok()
        .map(|p| p.as_raw_nonzero().get() as u32)
}

/// The user's login shell: from the password file, then `$SHELL`.
pub fn login_shell() -> String {
    let uid = rustix::process::getuid().as_raw().to_string();
    let from_passwd = std::fs::read_to_string("/etc/passwd")
        .ok()
        .and_then(|text| {
            text.lines().find_map(|l| {
                let f: Vec<&str> = l.split(':').collect();
                (f.len() == 7 && f[2] == uid).then(|| f[6].to_string())
            })
        });
    from_passwd
        .into_iter()
        .chain(std::env::var("SHELL").ok())
        .chain(["/usr/bin/zsh".into()])
        .find(|s| !s.is_empty() && !s.ends_with("nologin") && Path::new(s).exists())
        .unwrap_or_else(|| "/bin/sh".into())
}
