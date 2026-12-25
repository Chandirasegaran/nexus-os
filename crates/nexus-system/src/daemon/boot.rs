//! `org.nexusos.Boot1`, the boot menu's root service (docs/boot-menu.md), and
//! what `update-grub` runs through our `grub-mkconfig` once choices exist.
//!
//! It is a service of its own because it needs to write `/boot` and to look at
//! disks, which the other helper must not. Every method asks polkit; reading
//! the menu is free at the screen, everything else asks for a password.

use std::{
    io::{BufRead, BufReader},
    os::fd::AsRawFd,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use async_io::Timer;
use zbus::{Connection, fdo::Error, message::Header, object_server::SignalEmitter};

use super::{allowed, failed};
use crate::boot::{
    BUS_NAME, BUS_PATH, Entry, Found, probed,
    service::{self, Paths, Tools},
};

const LOOK: &str = "org.nexusos.system.boot.look";
const CHANGE: &str = "org.nexusos.system.boot.change";
const MKCONFIG: &str = "/usr/sbin/grub-mkconfig.debian";
const LOCK: &str = "/run/nexus-boot.lock";
const IDLE: Duration = Duration::from_secs(30);

/// A program by its full path, with an environment of our own.
fn command(program: &str) -> Command {
    let mut c = Command::new(program);
    c.env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .stdin(Stdio::null());
    c
}

fn output(mut c: Command) -> Result<String, String> {
    let name = c.get_program().to_string_lossy().into_owned();
    let out = c.output().map_err(|e| format!("{name}: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    eprintln!("{name}: {err}");
    let last = err.lines().rev().find(|l| !l.trim().is_empty());
    Err(format!("{name}: {}", last.unwrap_or("it failed").trim()))
}

/// The system's language, so that the menu keeps its words.
fn language() -> String {
    std::fs::read_to_string("/etc/default/locale")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("LANG="))
        .map(|v| v.trim_matches('"').to_owned())
        .filter(|v| {
            v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b))
        })
        .unwrap_or_else(|| "C.UTF-8".into())
}

/// The mount of `path`: (file system, source), from `/proc/self/mountinfo`.
fn mount_of<'a>(mountinfo: &'a str, path: &str) -> Option<(&'a str, &'a str)> {
    mountinfo.lines().rev().find_map(|line| {
        let (left, right) = line.split_once(" - ")?;
        let at = left.split(' ').nth(4)?;
        let mut right = right.split(' ');
        let (kind, source) = (right.next()?, right.next()?);
        (at == path).then_some((kind, source))
    })
}

/// GRUB writes its environment file only to a plain file system on a plain
/// partition: not through LVM, encryption, RAID or Btrfs.
fn grub_writes(mountinfo: &str, real: impl Fn(&str) -> String) -> bool {
    let Some((kind, source)) = mount_of(mountinfo, "/boot").or_else(|| mount_of(mountinfo, "/"))
    else {
        return false;
    };
    let device = real(source);
    let name = device.strip_prefix("/dev/").unwrap_or_default();
    matches!(kind, "ext2" | "ext3" | "ext4" | "vfat")
        && ["sd", "vd", "hd", "xvd", "nvme", "mmcblk"]
            .iter()
            .any(|p| name.starts_with(p))
}

fn real_device(source: &str) -> String {
    std::fs::canonicalize(source)
        .map_or_else(|_| source.to_owned(), |p| p.to_string_lossy().into_owned())
}

fn mountinfo() -> String {
    std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default()
}

struct Machine;

impl Tools for Machine {
    fn mkconfig(&self, out: &Path) -> Result<(), String> {
        let mut c = command(MKCONFIG);
        c.env("LANG", language()).arg("-o").arg(out);
        output(c).map(|_| ())
    }

    fn script_check(&self, file: &Path) -> Result<(), String> {
        let mut c = command("/usr/bin/grub-script-check");
        c.arg(file);
        output(c).map(|_| ())
    }

    fn writes(&self) -> bool {
        Path::new("/boot/grub/grubenv").is_file() && grub_writes(&mountinfo(), real_device)
    }

    fn uefi(&self) -> bool {
        Path::new("/sys/firmware/efi").is_dir()
    }

    fn efibootmgr(&self, args: &[&str]) -> Result<String, String> {
        let mut c = command("/usr/bin/efibootmgr");
        c.args(args);
        output(c)
    }

    fn set_next(&self, key: &str) -> Result<(), String> {
        let mut c = command("/usr/bin/grub-editenv");
        c.args(["/boot/grub/grubenv", "set", &format!("next_entry={key}")]);
        output(c).map(|_| ())
    }

    fn large_font(&self, out: &Path) -> Result<(), String> {
        let font = [
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/nexusos/HankenGrotesk.ttf",
        ]
        .into_iter()
        .find(|f| Path::new(f).is_file())
        .ok_or("There is no font for large text")?;
        let mut c = command("/usr/bin/grub-mkfont");
        c.args(["-s", "32", "-n", "NexusLarge", "-o"])
            .arg(out)
            .arg(font);
        output(c).map(|_| ())
    }

    fn esp(&self) -> Option<String> {
        let info = mountinfo();
        let device = real_device(mount_of(&info, "/boot/efi")?.1);
        std::fs::read_dir("/dev/disk/by-partuuid")
            .ok()?
            .flatten()
            .find(|e| real_device(&e.path().to_string_lossy()) == device)
            .map(|e| e.file_name().to_string_lossy().into_owned())
    }
}

/// One menu is built at a time, whoever asks: a new kernel or the page.
fn locked<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let file = std::fs::File::create(LOCK).map_err(|e| format!("{LOCK}: {e}"))?;
    // SAFETY: a descriptor that is open for as long as `file` lives.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(format!("{LOCK}: {}", std::io::Error::last_os_error()));
    }
    work()
}

/// `update-grub` with choices: see [`service::update`].
pub fn update_menu() -> Result<(), String> {
    locked(|| service::update(&Paths::system(), &Machine))
}

/// Looks on all disks, telling of each system as it is found. Nothing is
/// written; `os-prober` mounts read only.
fn scan(tell: impl Fn(Found)) -> Result<Vec<Found>, String> {
    let known: Vec<Entry> = service::state(&Paths::system(), &Machine)?.entries;
    let mut child = command("/usr/bin/os-prober")
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("os-prober: {e}"))?;
    let out = child.stdout.take().ok_or("os-prober says nothing")?;
    let mut found: Vec<Found> = Vec::new();
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let Some((device, prefix, name, kind)) = probed(&line) else {
            continue;
        };
        let mut blkid = command("/usr/sbin/blkid");
        blkid.args(["-s", "UUID", "-o", "value", &device]);
        let uuid = output(blkid).unwrap_or_default();
        let key = format!("{prefix}{}", uuid.trim());
        if uuid.trim().is_empty() || !crate::boot::valid_key(&key) {
            continue;
        }
        let status = if known.iter().any(|e| e.key == key) {
            "here"
        } else {
            "new"
        };
        let one = Found {
            key,
            name,
            kind,
            status: status.into(),
        };
        tell(one.clone());
        found.push(one);
    }
    if !child.wait().map_err(|e| e.to_string())?.success() {
        return Err("The disks could not be looked through".into());
    }
    service::compare(&mut found, &known);
    Ok(found)
}

#[derive(Default)]
struct Shared {
    busy: AtomicUsize,
    last: std::sync::Mutex<Option<Instant>>,
}

struct Boot(Arc<Shared>);

struct Busy(Arc<Shared>);

impl Drop for Busy {
    fn drop(&mut self) {
        *self
            .0
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
        self.0.busy.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Runs `work` on a thread of its own, so that the bus is still answered.
async fn work<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, Error> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("nexus-boot".into())
        .spawn(move || {
            let _ = tx.try_send(job());
        })
        .map_err(|e| failed(e.to_string()))?;
    rx.recv()
        .await
        .map_err(|e| failed(e.to_string()))?
        .map_err(failed)
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|e| failed(e.to_string()))
}

impl Boot {
    async fn may(
        &self,
        conn: &Connection,
        header: &Header<'_>,
        action: &str,
    ) -> Result<Busy, Error> {
        self.0.busy.fetch_add(1, Ordering::SeqCst);
        let busy = Busy(self.0.clone());
        allowed(conn, header, action).await?;
        Ok(busy)
    }
}

#[zbus::interface(name = "org.nexusos.Boot1")]
impl Boot {
    /// The menu and the choices, as JSON ([`crate::boot::State`]).
    async fn state(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<String, Error> {
        let _busy = self.may(conn, &header, LOOK).await?;
        let state = work(|| service::state(&Paths::system(), &Machine)).await?;
        json(&state)
    }

    /// Look for systems on all disks: [`Self::found`] for each as it turns up,
    /// and all of them, as JSON, at the end.
    async fn scan(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<String, Error> {
        let _busy = self.may(conn, &header, CHANGE).await?;
        let (tx, rx) = async_channel::unbounded::<Found>();
        let done = work(move || {
            scan(|f| {
                let _ = tx.try_send(f);
            })
        });
        let tell = async {
            while let Ok(f) = rx.recv().await {
                if let Ok(text) = serde_json::to_string(&f) {
                    let _ = Self::found(&emitter, &text).await;
                }
            }
        };
        let (done, ()) = futures_lite::future::zip(done, tell).await;
        json(&done?)
    }

    async fn apply(
        &self,
        choices: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        // Refused before a password is asked for.
        crate::boot::Choices::read(&choices).map_err(Error::InvalidArgs)?;
        let _busy = self.may(conn, &header, CHANGE).await?;
        work(move || locked(|| service::apply(&Paths::system(), &Machine, &choices))).await
    }

    /// Returns "firmware" when the caller is to ask logind for the firmware's
    /// settings, else nothing. The caller restarts.
    async fn restart_into(
        &self,
        key: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<String, Error> {
        if !crate::boot::valid_key(&key) {
            return Err(Error::InvalidArgs("no such entry".into()));
        }
        let _busy = self.may(conn, &header, CHANGE).await?;
        work(move || {
            locked(|| service::restart_into(&Paths::system(), &Machine, &key)).map(str::to_owned)
        })
        .await
    }

    async fn put_first(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.may(conn, &header, CHANGE).await?;
        work(|| service::put_first(&Machine)).await
    }

    async fn restore(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _busy = self.may(conn, &header, CHANGE).await?;
        work(|| locked(|| service::restore(&Paths::system(), &Machine))).await
    }

    #[zbus(signal)]
    async fn found(emitter: &SignalEmitter<'_>, system: &str) -> zbus::Result<()>;
}

async fn run() -> zbus::Result<()> {
    let shared = Arc::new(Shared::default());
    let conn = Connection::system().await?;
    conn.object_server()
        .at(BUS_PATH, Boot(shared.clone()))
        .await?;
    conn.request_name(BUS_NAME).await?;
    let started = Instant::now();
    loop {
        Timer::after(IDLE).await;
        let last = shared
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .unwrap_or(started);
        if shared.busy.load(Ordering::SeqCst) == 0 && last.elapsed() >= IDLE {
            let _ = conn.release_name(BUS_NAME).await;
            return Ok(());
        }
    }
}

pub fn serve() -> Result<(), String> {
    async_io::block_on(run()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grub_writes_only_to_a_plain_partition() {
        let info = |boot_kind: &str, source: &str| {
            format!(
                "25 1 8:2 / / rw - btrfs /dev/sda2 rw\n30 25 8:3 / /boot rw shared:1 - {boot_kind} {source} rw\n"
            )
        };
        let same = |s: &str| s.to_owned();
        assert!(grub_writes(&info("ext4", "/dev/nvme0n1p2"), same));
        assert!(grub_writes(&info("ext2", "/dev/vda2"), same));
        assert!(!grub_writes(&info("btrfs", "/dev/sda3"), same));
        assert!(!grub_writes(&info("ext4", "/dev/mapper/vg-boot"), |_| {
            "/dev/dm-1".into()
        }));
        assert!(!grub_writes(&info("ext4", "/dev/md0"), same));
        // No separate /boot: the root's own.
        assert!(grub_writes("25 1 8:2 / / rw - ext4 /dev/sda2 rw\n", same));
        assert!(!grub_writes("", same));
        assert_eq!(mount_of(&info("ext4", "x"), "/boot"), Some(("ext4", "x")));
    }
}
