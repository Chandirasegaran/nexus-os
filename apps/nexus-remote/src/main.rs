//! Remote desktop: see and use another computer over RDP. What connects is in
//! `engine`; a program that is not running costs nothing.
#![forbid(unsafe_code)]

mod app;
mod engine;
mod keyring;
mod rdpfile;
mod store;
mod surface;
mod view;

use iced::Size;
use nexus_app::Info;

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.RemoteDesktop", "remote", "Remote desktop");
    info.size = Size::new(960.0, 640.0);
    info.min_size = Size::new(420.0, 420.0);
    nexus_app::run::<app::Remote>(info)
}
