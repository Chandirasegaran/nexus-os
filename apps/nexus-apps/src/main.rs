//! NexusOS Apps: wiring for the app window and sandboxed archive unpacker.
#![forbid(unsafe_code)]

mod actions;
mod app;
mod chooser;
mod form;
mod view;
mod worker;

use iced::Size;
use nexus_app::Info;
use nexus_apps::unpack;
use shell_core::icons::IconId;
use std::process::ExitCode;

fn main() -> ExitCode {
    // Inside the sandbox: unpack one archive and leave.
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if let [word, archive, into] = args.as_slice()
        && word == "--unpack"
    {
        return match unpack::unpack_here(archive.as_ref(), into.as_ref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    // At sign-in: programs installed by an earlier version get their names,
    // icons and window ids, without a window.
    if args.first().is_some_and(|w| w == "--repair") {
        nexus_apps::user::Home::from_system().repair(true);
        return ExitCode::SUCCESS;
    }
    let mut info = Info::new("org.nexusos.Apps", "apps", "Apps");
    info.icon = Some(IconId::Apps);
    info.size = Size::new(760.0, 620.0);
    info.min_size = Size::new(420.0, 420.0);
    nexus_app::run::<app::Apps>(info)
}
