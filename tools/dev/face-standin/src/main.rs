//! TESTS ONLY: `nexus-faced`'s server with the stand-in camera and model. See
//! `lib.rs`. The password is checked by the real polkit and `nexus-authd`.

use face_standin::{MARKER, Scenes, StandIn};
use nexus_auth::pin::{self, Reply};
use nexus_faced::{
    engine::Limits,
    server::{self, Authority, Passwords, Service},
    store::Store,
};
use std::{
    os::{fd::AsFd, unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}}},
    path::{Path, PathBuf},
    time::Duration,
};

/// The same question `nexus-faced` asks, through `pkcheck`, so that the real
/// password window answers it.
struct Pkcheck;

impl Authority for Pkcheck {
    fn allows(&self, peer: &UnixStream, _uid: u32, action: &str, gone: &dyn Fn() -> bool) -> bool {
        let Some(fd) = server::peer_pidfd(peer) else {
            return false;
        };
        let info = std::fs::read_to_string(format!(
            "/proc/self/fdinfo/{}",
            std::os::fd::AsRawFd::as_raw_fd(&fd.as_fd())
        ))
        .unwrap_or_default();
        let Some(pid) = info.lines().find_map(|l| l.strip_prefix("Pid:")?.trim().parse::<u32>().ok())
        else {
            return false;
        };
        let child = std::process::Command::new("pkcheck")
            .args(["--action-id", action, "--process", &pid.to_string(), "--allow-user-interaction"])
            .spawn();
        let Ok(mut child) = child else {
            return false;
        };
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status.success() && !gone(),
                Ok(None) if !gone() => std::thread::sleep(Duration::from_millis(100)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            }
        }
    }
}

struct Authd(PathBuf);

impl Passwords for Authd {
    fn used(&self, name: &str) -> Option<u64> {
        match pin::ask(&self.0, &[b"since", name.as_bytes()]) {
            Ok(Reply::Used(stamp)) => Some(stamp),
            _ => None,
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    eprintln!("{MARKER}: a made-up camera and model, for tests");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [socket, dir] = &args[..] else {
        return Err("usage: face-standin SOCKET FOLDER (holds scene, state, video0, camera)".into());
    };
    let dir = Path::new(dir);
    std::fs::create_dir_all(dir.join("state"))?;
    std::fs::write(dir.join("video0"), "")?;
    std::fs::set_permissions(dir.join("video0"), std::fs::Permissions::from_mode(0o666))?;
    let _ = std::fs::remove_file(socket);
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o666))?;
    let mut cameras = Scenes::new(dir.join("scene"));
    cameras.device = Some(dir.join("video0"));
    server::run(
        Service {
            store: Store(dir.join("state")),
            marker: dir.join("camera"),
            passwd: "/etc/passwd".into(),
            cameras: Box::new(cameras),
            model: Some(Box::new(StandIn)),
            authority: Box::new(Pkcheck),
            passwords: Box::new(Authd(pin::SOCKET.into())),
            limits: Limits::default(),
            camera: Default::default(),
            records: Default::default(),
            trying: Default::default(),
        },
        listener,
        None,
    )?;
    Ok(())
}
