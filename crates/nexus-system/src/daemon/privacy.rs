//! Taking the camera and the microphone away from every program, and giving
//! them back. Runs as root. See docs/system-helper.md for the limits.

use std::{
    collections::BTreeSet,
    fs,
    os::{fd::FromRawFd, fd::OwnedFd, unix::fs::PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use zbus::Connection;

use crate::privacy::{Device, STATE_DIR};

/// Where the kernel's trees are; tests use a copy.
#[derive(Debug, Clone)]
pub struct Roots {
    pub sys: PathBuf,
    pub dev: PathBuf,
    pub proc: PathBuf,
    pub state: PathBuf,
    /// Drivers taken off their devices, to put back. Gone after a restart,
    /// which puts them back by itself.
    pub unbound: PathBuf,
}

impl Default for Roots {
    fn default() -> Self {
        Self {
            sys: "/sys".into(),
            dev: "/dev".into(),
            proc: "/proc".into(),
            state: STATE_DIR.into(),
            unbound: "/run/nexus-system/unbound".into(),
        }
    }
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    all.sort();
    all
}

fn name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

/// Video-class USB interfaces (class 0e): the webcams.
pub fn usb_cameras(roots: &Roots) -> Vec<PathBuf> {
    entries(&roots.sys.join("bus/usb/devices"))
        .into_iter()
        .filter(|p| {
            fs::read_to_string(p.join("bInterfaceClass"))
                .is_ok_and(|c| c.trim().eq_ignore_ascii_case("0e"))
        })
        .collect()
}

/// The device nodes that give pictures.
pub fn video_nodes(roots: &Roots) -> Vec<PathBuf> {
    entries(&roots.dev)
        .into_iter()
        .filter(|p| {
            ["video", "media", "v4l-subdev"].iter().any(|prefix| {
                name(p)
                    .strip_prefix(prefix)
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
        })
        .collect()
}

/// The device nodes that record sound: `pcmC0D0c` and the like.
pub fn capture_nodes(roots: &Roots) -> Vec<PathBuf> {
    entries(&roots.dev.join("snd"))
        .into_iter()
        .filter(|p| name(p).starts_with("pcmC") && name(p).ends_with('c'))
        .collect()
}

/// Mode 000 also empties the mask of any access list given to the user.
fn set_mode(nodes: &[PathBuf], mode: u32) {
    for node in nodes {
        if let Err(e) = fs::set_permissions(node, fs::Permissions::from_mode(mode)) {
            eprintln!("nexus-system-helper: {}: {e}", node.display());
        }
    }
}

/// Programs with one of `nodes` open or mapped.
pub fn holders(roots: &Roots, nodes: &[PathBuf]) -> BTreeSet<i32> {
    let wanted: BTreeSet<&Path> = nodes.iter().map(PathBuf::as_path).collect();
    let me = std::process::id() as i32;
    entries(&roots.proc)
        .into_iter()
        .filter_map(|p| Some((name(&p).parse::<i32>().ok()?, p)))
        .filter(|(pid, _)| *pid > 1 && *pid != me)
        .filter(|(_, p)| {
            entries(&p.join("fd"))
                .iter()
                .any(|fd| fs::read_link(fd).is_ok_and(|to| wanted.contains(to.as_path())))
                || fs::read_to_string(p.join("maps")).is_ok_and(|maps| {
                    maps.lines().any(|line| {
                        line.split_whitespace()
                            .nth(5)
                            .is_some_and(|f| wanted.contains(Path::new(f)))
                    })
                })
        })
        .map(|(pid, _)| pid)
        .collect()
}

/// End the programs that still hold one of `nodes` after `grace`: the kernel
/// has no way to take an open device away from a program.
fn close_holders(roots: &Roots, nodes: &[PathBuf], grace: Duration) {
    let end = Instant::now() + grace;
    while !holders(roots, nodes).is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    for pid in holders(roots, nodes) {
        // SAFETY: a new descriptor that we own, or -1.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        if fd < 0 {
            continue;
        }
        // SAFETY: just opened.
        let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        // Looked at again now that the number cannot go to another program.
        if holders(roots, nodes).contains(&pid) {
            eprintln!(
                "nexus-system-helper: closing program {pid}, which held a switched-off device"
            );
            // SAFETY: a valid pidfd and no signal information.
            unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    std::os::fd::AsRawFd::as_raw_fd(&fd),
                    libc::SIGKILL,
                    std::ptr::null::<libc::siginfo_t>(),
                    0,
                );
            }
        }
    }
}

/// Take the driver off every camera that is not on USB.
fn unbind_cameras(roots: &Roots) {
    let mut done = fs::read_to_string(&roots.unbound).unwrap_or_default();
    for class in entries(&roots.sys.join("class/video4linux")) {
        let Ok(device) = fs::canonicalize(class.join("device")) else {
            continue;
        };
        let Ok(driver) = fs::canonicalize(device.join("driver")) else {
            continue;
        };
        if fs::write(driver.join("unbind"), name(&device)).is_ok() {
            done.push_str(&format!("{} {}\n", driver.display(), name(&device)));
        }
    }
    if let Some(dir) = roots.unbound.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(&roots.unbound, done);
}

fn trigger(subsystems: &[&str]) {
    let mut command = Command::new("/usr/bin/udevadm");
    // Settled: the rules have run when we go on.
    command
        .env_clear()
        .args(["trigger", "--action=change", "--settle"]);
    for s in subsystems {
        command.arg(format!("--subsystem-match={s}"));
    }
    if let Err(e) = command.status() {
        eprintln!("nexus-system-helper: udevadm: {e}");
    }
}

fn remember(roots: &Roots, device: Device, off: bool) -> Result<(), String> {
    let file = roots.state.join(device.file());
    let result = if off {
        fs::create_dir_all(&roots.state).and_then(|()| fs::write(&file, ""))
    } else {
        fs::remove_file(&file).or_else(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(e),
        })
    };
    result.map_err(|e| format!("cannot remember the switch: {e}"))
}

fn camera_off(roots: &Roots) {
    // Webcams: the kernel disconnects the driver and keeps it off.
    for interface in usb_cameras(roots) {
        if let Err(e) = fs::write(interface.join("authorized"), "0") {
            eprintln!("nexus-system-helper: {}: {e}", interface.display());
        }
    }
    // Every other camera, and anything that stayed.
    set_mode(&video_nodes(roots), 0);
    unbind_cameras(roots);
    close_holders(roots, &video_nodes(roots), Duration::from_millis(200));
}

fn camera_on(roots: &Roots) {
    let cameras = usb_cameras(roots);
    for interface in &cameras {
        let _ = fs::write(interface.join("authorized"), "1");
    }
    for interface in &cameras {
        let _ = fs::write(roots.sys.join("bus/usb/drivers_probe"), name(interface));
    }
    let done = fs::read_to_string(&roots.unbound).unwrap_or_default();
    for line in done.lines() {
        if let Some((driver, device)) = line.split_once(' ') {
            let _ = fs::write(Path::new(driver).join("bind"), device);
        }
    }
    let _ = fs::remove_file(&roots.unbound);
    set_mode(&video_nodes(roots), 0o660);
    trigger(&["video4linux", "media"]);
}

fn microphone_off(roots: &Roots) {
    let nodes = capture_nodes(roots);
    set_mode(&nodes, 0);
    // The udev rule takes the user's access away on this event.
    trigger(&["sound"]);
    // Time for the sound server to let go by itself once it is muted.
    close_holders(roots, &nodes, Duration::from_millis(1500));
}

fn microphone_on(roots: &Roots) {
    set_mode(&capture_nodes(roots), 0o660);
    trigger(&["sound"]);
}

/// Switch `device` off or on again, and remember it.
pub fn set(device: Device, off: bool) -> Result<(), String> {
    // One at a time: "off" and "on" mixed could leave a camera on that is
    // remembered as off.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let roots = Roots::default();
    // Remembered first when switching off, so that the udev rule already
    // refuses a device plugged in while we work.
    remember(&roots, device, off)?;
    match (device, off) {
        (Device::Camera, true) => camera_off(&roots),
        (Device::Camera, false) => camera_on(&roots),
        (Device::Microphone, true) => microphone_off(&roots),
        (Device::Microphone, false) => microphone_on(&roots),
        // GeoClue's unit looks at the file.
        (Device::Location, _) => {}
    }
    Ok(())
}

/// After a start, and for devices udev cannot switch off by itself.
pub fn apply() -> Result<(), String> {
    let roots = Roots::default();
    if roots.state.join(Device::Camera.file()).exists() {
        camera_off(&roots);
    }
    if roots.state.join(Device::Microphone.file()).exists() {
        microphone_off(&roots);
    }
    Ok(())
}

/// Stop GeoClue; its unit does not start while the switch is off.
pub async fn stop_location(conn: &Connection) {
    let _ = conn
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "StopUnit",
            &("geoclue.service", "replace"),
        )
        .await;
}

/// Run slow work without stopping the service.
pub async fn in_thread(
    work: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("nexus-switch".into())
        .spawn(move || {
            let _ = tx.try_send(work());
        })
        .map_err(|e| e.to_string())?;
    rx.recv().await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn tree(tag: &str) -> Roots {
        let root = std::env::temp_dir().join(format!("nexus-privacy-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let roots = Roots {
            sys: root.join("sys"),
            dev: root.join("dev"),
            proc: root.join("proc"),
            state: root.join("state"),
            unbound: root.join("run/unbound"),
        };
        fs::create_dir_all(roots.dev.join("snd")).unwrap();
        roots
    }

    #[test]
    fn finds_cameras_microphones_and_who_holds_them() {
        let roots = tree("find");
        for (interface, class) in [("1-5:1.0", "0e"), ("1-5:1.1", "0E"), ("1-6:1.0", "01")] {
            let dir = roots.sys.join("bus/usb/devices").join(interface);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("bInterfaceClass"), format!("{class}\n")).unwrap();
        }
        assert_eq!(usb_cameras(&roots).len(), 2);
        for node in ["video0", "media0", "v4l-subdev1", "videox", "null"] {
            fs::write(roots.dev.join(node), "").unwrap();
        }
        for node in ["pcmC0D0p", "pcmC0D0c", "pcmC1D6c", "controlC0"] {
            fs::write(roots.dev.join("snd").join(node), "").unwrap();
        }
        assert_eq!(video_nodes(&roots).len(), 3);
        let capture = capture_nodes(&roots);
        assert_eq!(capture.len(), 2, "playback stays: {capture:?}");

        for (pid, link) in [(100, "pcmC0D0c"), (101, "pcmC0D0p")] {
            let fds = roots.proc.join(pid.to_string()).join("fd");
            fs::create_dir_all(&fds).unwrap();
            symlink(roots.dev.join("snd").join(link), fds.join("3")).unwrap();
        }
        let mapped = roots.proc.join("102");
        fs::create_dir_all(&mapped).unwrap();
        fs::write(
            mapped.join("maps"),
            format!("7f00-7f01 rw-s 00000000 00:06 9 {}\n", capture[1].display()),
        )
        .unwrap();
        assert_eq!(holders(&roots, &capture), BTreeSet::from([100, 102]));
        let _ = fs::remove_dir_all(roots.dev.parent().unwrap());
    }

    #[test]
    fn switches_are_remembered() {
        let roots = tree("keep");
        remember(&roots, Device::Camera, true).unwrap();
        assert!(roots.state.join("camera-off").exists());
        remember(&roots, Device::Camera, false).unwrap();
        remember(&roots, Device::Camera, false).unwrap();
        assert!(!roots.state.join("camera-off").exists());
        let _ = fs::remove_dir_all(roots.dev.parent().unwrap());
    }
}
