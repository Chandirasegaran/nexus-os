//! `nexus-get URL [-o PATH]` downloads on the command line, `nexus-get
//! --firefox` is what our Firefox add-on talks to, and `nexus-get` alone is the
//! window with the downloads handed over.
#![forbid(unsafe_code)]

mod app;
mod cli;

use std::process::ExitCode;

use iced::Size;
use nexus_app::Info;
use nexus_get::host::Host;
use shell_core::icons::IconId;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--firefox") {
        let Some(host) = Host::system() else {
            eprintln!("nexus-get: no runtime folder");
            return ExitCode::FAILURE;
        };
        host.run(std::io::stdin().lock(), std::io::stdout());
        return ExitCode::SUCCESS;
    }
    if args
        .iter()
        .any(|a| !a.starts_with('-') || matches!(a.as_str(), "-o" | "-h" | "--help"))
    {
        return cli::run(&args);
    }
    let mut info = Info::new("org.nexusos.Get", "get", "Downloads");
    info.icon = Some(IconId::Downloads);
    info.size = Size::new(520.0, 420.0);
    info.min_size = Size::new(360.0, 280.0);
    nexus_app::run::<app::Get>(info)
}
