//! NexusOS Archives: inspect, search, unpack, pack, convert, test, and repair archives.
#![forbid(unsafe_code)]

mod actions;
mod actions_input;
mod actions_jobs;
mod app;
mod chooser;
mod model;
mod profiles;
mod queue;
mod view;
mod view_browse;
mod view_create;
mod view_queue;
mod view_sheets;
mod view_tools;
mod worker;

use app::Archives;
use iced::Size;
use nexus_app::Info;
use shell_core::icons::IconId;

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.Archive", "archive", "Archives");
    info.icon = Some(IconId::Archive);
    info.size = Size::new(1000.0, 700.0);
    info.min_size = Size::new(560.0, 420.0);
    nexus_app::run::<Archives>(info)
}
