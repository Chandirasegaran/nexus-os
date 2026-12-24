//! What the window asks of the live desktop: the keyboard, no sleep and no
//! lock while installing, the log, the restart.

use nexus_config::toml::{Table, Value};
use nexus_installer::answers::{Keyboard, keyboards};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The chosen layout in this session, so that passwords are typed as later.
pub fn keyboard(layout: &str, variant: &str) {
    let (desktop, _) = keyboards(&Keyboard {
        layout: layout.into(),
        variant: variant.into(),
    });
    let _ = nexus_config::edit(|t| {
        let section = t
            .entry("keyboard")
            .or_insert_with(|| Value::Table(Table::new()));
        if let Some(k) = section.as_table_mut() {
            k.insert("layout".into(), desktop.layout.into());
            k.insert("variant".into(), desktop.variant.into());
        }
    });
}

/// Held while installing. The computer does not sleep, lock, blank or turn off.
pub struct Awake {
    inhibit: Option<Child>,
    /// The `[power]` settings as they were.
    power: Option<Option<Value>>,
}

impl Awake {
    pub fn new() -> Self {
        let inhibit = Command::new("systemd-inhibit")
            .args([
                "--what=sleep:shutdown:idle:handle-lid-switch:handle-power-key",
                "--mode=block",
                "--who=NexusOS",
                "--why=NexusOS is being installed",
                "cat",
            ])
            // `cat` ends when the pipe closes, also if this program dies.
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
        let mut before = None;
        let changed = nexus_config::edit(|t| {
            before = t.get("power").cloned();
            let mut power = before
                .as_ref()
                .and_then(|p| p.as_table().cloned())
                .unwrap_or_default();
            power.insert("screen_off_after_s".into(), Value::Integer(0));
            power.insert("lock_after_s".into(), Value::Integer(0));
            t.insert("power".into(), Value::Table(power));
        });
        Self {
            inhibit,
            power: changed.is_ok().then_some(before),
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        if let Some(mut child) = self.inhibit.take() {
            drop(child.stdin.take());
            let _ = child.wait();
        }
        if let Some(before) = self.power.take() {
            let _ = nexus_config::edit(|t| {
                match before {
                    Some(v) => t.insert("power".into(), v),
                    None => t.remove("power"),
                };
            });
        }
    }
}

pub fn log_file() -> PathBuf {
    std::env::var_os("NEXUS_SETUP_LOG")
        .map_or_else(|| "/var/log/nexus-installer.log".into(), PathBuf::from)
}

/// The end of the log, for the screen.
pub fn log_tail(lines: usize) -> String {
    let text = std::fs::read(log_file()).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Copies the log to a plugged-in drive, or to the home folder.
pub fn save_log() -> Result<PathBuf, String> {
    let user = std::env::var("USER").unwrap_or_default();
    let drives = std::fs::read_dir(Path::new("/media").join(user))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    for dir in drives.chain(home) {
        let to = dir.join("nexusos-installer.log");
        if std::fs::copy(log_file(), &to).is_ok() {
            // Written out before the drive is pulled.
            let _ = Command::new("sync").arg(&to).status();
            return Ok(to);
        }
    }
    Err(format!(
        "The log could not be copied. It is at {}.",
        log_file().display()
    ))
}

pub fn restart() {
    let _ = Command::new("systemctl").arg("reboot").spawn();
}
