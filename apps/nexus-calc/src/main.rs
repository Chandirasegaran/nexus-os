//! Calculator: wires the window runtime to the app state.
#![forbid(unsafe_code)]

mod app;
mod keys;
mod view;
mod worker;

use app::Calculator;
use iced::Size;
use nexus_app::Info;
use shell_core::icons::IconId;

fn main() -> std::process::ExitCode {
    // The software renderer: a calculator has no use for the graphics chip.
    let mut info = Info::new("org.nexusos.Calculator", "calculator", "Calculator");
    info.icon = Some(IconId::Calculator);
    info.size = Size::new(680.0, 600.0);
    info.min_size = Size::new(340.0, 480.0);
    nexus_app::run::<Calculator>(info)
}
