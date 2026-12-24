//! Text Editor.
#![forbid(unsafe_code)]

mod ui;

use iced::Size;
use nexus_app::Info;
use shell_core::icons::IconId;

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.TextEditor", "editor", "Text Editor");
    info.icon = Some(IconId::Editor);
    info.size = Size::new(780.0, 560.0);
    info.min_size = Size::new(420.0, 320.0);
    nexus_app::run::<ui::app::Editor>(info)
}
