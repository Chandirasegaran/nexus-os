//! Everything that happens outside iced's own events, on one channel.

use crate::clipboard::Entry;
use iced::futures::{SinkExt, Stream, StreamExt, channel::mpsc};
use nexus_notifications as notes;
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone)]
pub enum Ext {
    Compositor(nexus_ipc::Event),
    Notice(notes::Request),
    /// The notification service is ours.
    NotifyReady(notes::Server),
    /// Another program put this on the clipboard.
    Copied(Entry),
    SettingsChanged,
    /// The accent that suits the wallpaper just drawn, if it has one.
    Tone(Option<shell_core::theme::Color>),
    /// A calendar file was written or removed.
    AgendaChanged,
    /// The file index changed, or finished its first reading.
    IndexChanged,
    /// A toast's time is up.
    Expire(u32),
    /// Something of ours went wrong, or needs saying.
    /// This computer can do face unlock and it is not set up.
    OfferFace,
    Say {
        title: String,
        body: String,
    },
    /// Memory is filling up, or is well again.
    Memory(nexus_memory::Event),
    /// Who would be cut off by ending the session: (verb, blockers).
    Blockers(crate::session::Verb, Vec<String>),
    Cities(Result<Vec<nexus_config::City>, String>),
    /// The weather service has run.
    Weather,
    /// The pointer has rested on a task button.
    Hover(u64),
    /// The preview or the shown auto-hidden bar may close now.
    Unhover(u64),
    OsdTimeout(u64),
    /// The leaving notice has faded away.
    OsdGone(u64),
    /// A panel that was leaving has left.
    PanelGone(u64),
    /// A tile has been held this long.
    LongPress(u64),
    /// A tile has been held at the edge of its page.
    EdgeHold(u64),
    /// The workspace maps shown after a switch have had their time.
    MapsTimeout(u64),
    /// Focus was to run until this time.
    FocusEnd(i64),
    /// Flash the screen in place of a sound.
    Flash,
    FlashDone(u64),
    /// What uses the camera, microphone, screen or location now.
    InUse(Vec<nexus_portal::inuse::Use>),
    /// The top bar's place for the pill: (output, distance from the right).
    MarkSlot(String, i32),
    /// The pill has been named long enough.
    MarkShrink(u64),
    /// A second of a screen recording has passed.
    MarkTick(u64),
    /// A second of the "keep this layout?" countdown has passed.
    Countdown(u64),
    /// What the cast daemon says now.
    Cast(crate::cast::View),
    /// From the programs with an icon in the bar.
    Tray(nexus_tray::Event),
    /// Files asks where to play this.
    CastOffer(std::path::PathBuf),
    /// Initial keyboard layout name reported by the compositor.
    Layout(String),
}

type Sender = mpsc::UnboundedSender<Ext>;

struct Channel {
    tx: Sender,
    rx: Mutex<Option<mpsc::UnboundedReceiver<Ext>>>,
}

fn channel() -> &'static Channel {
    static CHANNEL: OnceLock<Channel> = OnceLock::new();
    CHANNEL.get_or_init(|| {
        let (tx, rx) = mpsc::unbounded();
        Channel {
            tx,
            rx: Mutex::new(Some(rx)),
        }
    })
}

/// From any thread.
pub fn send(event: Ext) {
    let _ = channel().tx.unbounded_send(event);
}

/// Send `event` after a while. One sleeping thread per call, so only for
/// things a person is waiting on.
pub fn after(ms: u64, event: Ext) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        send(event);
    });
}

/// The subscription. It can be taken once.
pub fn stream() -> impl Stream<Item = Ext> {
    iced::stream::channel(64, async |mut out| {
        let rx = channel().rx.lock().ok().and_then(|mut r| r.take());
        let Some(mut rx) = rx else { return };
        while let Some(event) = rx.next().await {
            if out.send(event).await.is_err() {
                break;
            }
        }
    })
}
