//! Music: the local audio player of NexusOS.
#![forbid(unsafe_code)]

mod actions;
mod app;
mod keys;
mod msg;
mod view;
mod worker;

use app::MusicApp;
use iced::Size;
use iced::futures::StreamExt;
use iced::futures::executor::block_on;
use nexus_app::Info;
use nexus_music::hub::{self, Update};
use nexus_music::player::{self, Cmd};
use nexus_music::{mpris, outputs, service};
use shell_core::icons::IconId;

/// Another program's "raise" opens a window again when none is left.
fn watch_raise() {
    let mut updates = hub::follow();
    if let Err(e) = std::thread::Builder::new()
        .name("music-raise".into())
        .spawn(move || {
            while let Some(u) = block_on(updates.next()) {
                if matches!(u, Update::Raise) {
                    nexus_app::open(Vec::new());
                }
            }
        })
    {
        eprintln!("music: raise watcher not started: {e}");
    }
}

/// Library, player and media controls. Started by the first window, so that a
/// second start which only hands over its files never touches them.
pub fn services() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        service::start();
        player::start(nexus_app::quit);
        mpris::start(hub::follow());
        outputs::watch(|| player::send(Cmd::Pause));
        watch_raise();
    });
}

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.Music", "music", "Music");
    info.icon = Some(IconId::Music);
    info.size = Size::new(1000.0, 700.0);
    info.min_size = Size::new(400.0, 192.0);

    let code = nexus_app::run::<MusicApp>(info);
    // The place in the song is written down before the program ends.
    player::finish();
    code
}
