//! Files: the NexusOS file manager.
#![forbid(unsafe_code)]

mod actions;
mod app;
mod bars;
mod cast;
mod computer;
mod properties;
mod disks;
mod dnd;
mod draw;
mod fileview;
mod geometry;
mod keys;
mod load;
mod open;
mod service;
mod sheets;
mod sidebar;
mod store;
mod tab;
mod thumbs;
mod types;
mod uri;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--thumbnail") {
        return thumbs::run_helper(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "--dbus-service") {
        return service::run();
    }
    let mut info = nexus_app::Info::new("org.nexusos.Files", "files", "Files");
    info.icon = Some(shell_core::icons::IconId::Files);
    info.size = iced::Size::new(960.0, 620.0);
    info.min_size = iced::Size::new(420.0, 360.0);
    nexus_app::run::<app::Files>(info)
}
