//! Task Manager.
#![forbid(unsafe_code)]

mod ui;

use iced::Size;
use nexus_app::Info;
use shell_core::icons::IconId;

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.TaskManager", "tasks", "Task Manager");
    info.icon = Some(IconId::Sysmon);
    info.size = Size::new(900.0, 600.0);
    info.min_size = Size::new(520.0, 360.0);
    nexus_app::run::<ui::app::Tasks>(info)
}
