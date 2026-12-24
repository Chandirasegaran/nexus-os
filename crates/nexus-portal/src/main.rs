//! `xdg-desktop-portal-nexus`: the desktop's side of the portals for screen
//! sharing, screenshots, printing, the look settings and permission questions. The
//! frontend starts it on demand; it draws nothing itself.

mod access;
mod cast;
mod filechooser;
mod frontend;
mod print;
mod screencast;
mod screenshot;
mod settings;
mod shares;

use nexus_portal::{SHARES_NAME, SHARES_PATH};
use std::sync::Arc;

pub const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    pipewire::init();
    let shares = Arc::new(shares::Table::default());
    let conn = zbus::blocking::connection::Builder::session()?
        .serve_at(PORTAL_PATH, screencast::ScreenCast::new(shares.clone()))?
        .serve_at(PORTAL_PATH, screenshot::Screenshot)?
        .serve_at(PORTAL_PATH, settings::Settings)?
        .serve_at(PORTAL_PATH, access::Access)?
        .serve_at(PORTAL_PATH, filechooser::FileChooser)?
        .serve_at(PORTAL_PATH, print::Print::default())?
        .serve_at(SHARES_PATH, shares::Shares(shares.clone()))?
        .name(SHARES_NAME)?
        .build()?;
    shares.announce_on(&conn);
    settings::follow(&conn);
    // A frontend that restarts has forgotten its sessions.
    frontend::watch(&conn, move || shares.stop_all())?;
    loop {
        std::thread::park();
    }
}
