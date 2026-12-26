//! TESTS ONLY: `nexus-faced`'s server with the stand-in camera and model. See
//! `lib.rs`. polkit and `nexus-authd` are asked by the shipped code.

use face_standin::{Given, MARKER, Scenes};
use nexus_faced::{
    Models,
    model,
    engine::Limits,
    server::{self, Service},
    store::Store,
    system::{Authd, Polkit},
};
use std::{
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::Path,
};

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
    // To measure the real models against the made-up camera.
    let models: Box<dyn Models> = match std::env::var_os("NEXUS_FACE_REAL") {
        Some(folder) => Box::new(model::Folder::new(
            folder.into(),
            0,
            [model::DETECTOR, model::RECOGNISER],
            Box::new(model::Tract),
        )),
        None => Box::new(Given::new()),
    };
    server::run(
        Service {
            store: Store(dir.join("state")),
            marker: dir.join("camera"),
            passwd: "/etc/passwd".into(),
            cameras: Box::new(cameras),
            models,
            authority: Box::new(Polkit),
            passwords: Box::new(Authd),
            limits: Limits::default(),
            camera: Default::default(),
            records: Default::default(),
            trying: Default::default(),
            last: Default::default(),
        },
        listener,
        None,
    )?;
    Ok(())
}
