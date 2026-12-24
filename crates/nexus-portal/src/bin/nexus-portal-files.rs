//! Separate file-picker window process (`nexus-portal-files`), spawned by
//! `nexus-portal` for `org.freedesktop.impl.portal.FileChooser`.

#[path = "picker/actions.rs"]
mod actions;
#[path = "picker/app.rs"]
mod app;
#[path = "picker/draw.rs"]
mod draw;
#[path = "picker/error.rs"]
mod error;
#[path = "picker/fileview.rs"]
mod fileview;
#[path = "picker/filter.rs"]
mod filter;
#[path = "picker/keys.rs"]
mod keys;
#[path = "picker/kinds.rs"]
mod kinds;
#[path = "picker/model.rs"]
mod model;
#[path = "picker/parent.rs"]
mod parent;
#[path = "picker/store.rs"]
mod store;
#[allow(dead_code)]
#[path = "../../../../apps/nexus-files/src/thumbs.rs"]
mod thumbs;
#[path = "picker/view.rs"]
mod view;
#[path = "picker/worker.rs"]
mod worker;

mod uri {
    pub fn of(path: &std::path::Path) -> String {
        nexus_portal::picker::file_uri_path(path)
    }
}

use app::{PickerApp, set_initial_request};
use iced::Size;
use nexus_app::Info;
use nexus_portal::picker::{MAX_IPC_BYTES, PickerRequest};
use shell_core::icons::IconId;
use std::io::{IsTerminal, Read};
use std::process::ExitCode;

fn read_request() -> Option<PickerRequest> {
    if std::io::stdin().is_terminal() {
        return None;
    }
    let mut buf = Vec::new();
    std::io::stdin()
        .take(MAX_IPC_BYTES as u64)
        .read_to_end(&mut buf)
        .ok()?;
    serde_json::from_slice(&buf).ok()
}

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if args.get(1).is_some_and(|a| a == "--thumbnail") {
        return thumbs::run_helper(&args[2..]);
    }
    let Some(req) = read_request() else {
        eprintln!("nexus-portal-files: expected a JSON request on standard input");
        return ExitCode::from(2);
    };
    set_initial_request(req);
    let mut info = Info::new("org.nexusos.portal.files", "portal-files", "Choose a file");
    info.icon = Some(IconId::Folder);
    info.size = Size::new(920.0, 620.0);
    info.min_size = Size::new(560.0, 420.0);
    nexus_app::run::<PickerApp>(info)
}
