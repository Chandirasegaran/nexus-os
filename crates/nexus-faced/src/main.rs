//! `nexus-faced`: face unlock. systemd starts it on the first connection, as a
//! user of its own, fenced in by its unit. It takes no arguments.

use nexus_faced::{
    engine::Limits,
    server::{self, Service},
    store::Store,
    system::{Authd, Polkit},
    v4l2,
};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    nexus_auth::private_memory();
    let listener = server::inherited().ok_or("started without a socket")?;
    let service = Service {
        store: Store("/var/lib/nexus-faced".into()),
        marker: "/run/nexus-faced/camera".into(),
        passwd: "/etc/passwd".into(),
        cameras: Box::new(v4l2::System::default()),
        models: nexus_faced::installed_models(),
        authority: Box::new(Polkit),
        passwords: Box::new(Authd),
        limits: Limits::default(),
        camera: Default::default(),
        records: Default::default(),
        trying: Default::default(),
        last: Default::default(),
    };
    // Longer than "Try it now" is good for.
    server::run(service, listener, Some(Duration::from_secs(180)))?;
    Ok(())
}
