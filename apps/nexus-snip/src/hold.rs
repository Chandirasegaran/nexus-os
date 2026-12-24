//! `nexus-snip --hold`: what stays behind a snip. A clipboard lives only as
//! long as the program that owns it, so this one waits until something else is
//! copied, and hears a click on the notification.

use crate::wl::Result;
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::PathBuf,
    sync::Arc,
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1 as device, zwlr_data_control_manager_v1 as manager,
    zwlr_data_control_offer_v1 as offer, zwlr_data_control_source_v1 as source,
};

struct State {
    bytes: Arc<Vec<u8>>,
    replaced: bool,
}

/// Serve `bytes` as the clipboard until another program copies something.
fn clipboard(bytes: Vec<u8>, mimes: &[&str]) -> Result<()> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
    let manager: manager::ZwlrDataControlManagerV1 = globals.bind(&qh, 1..=2, ())?;
    let data = manager.get_data_device(&seat, &qh, ());
    let source = manager.create_data_source(&qh, ());
    for m in mimes {
        source.offer((*m).into());
    }
    data.set_selection(Some(&source));
    let mut state = State {
        bytes: Arc::new(bytes),
        replaced: false,
    };
    while !state.replaced {
        queue.blocking_dispatch(&mut state)?;
    }
    Ok(())
}

impl Dispatch<source::ZwlrDataControlSourceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &source::ZwlrDataControlSourceV1,
        event: source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { fd, .. } => {
                let bytes = state.bytes.clone();
                // A slow reader must not hold the others up.
                std::thread::spawn(move || {
                    let _ = std::fs::File::from(fd).write_all(&bytes);
                });
            }
            source::Event::Cancelled => state.replaced = true,
            _ => {}
        }
    }
}

impl Dispatch<device::ZwlrDataControlDeviceV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &device::ZwlrDataControlDeviceV1,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Offers of what is on the clipboard are of no interest here.
        if let device::Event::Selection { id: Some(o) }
        | device::Event::PrimarySelection { id: Some(o) } = event
        {
            o.destroy();
        }
    }

    event_created_child!(State, device::ZwlrDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (offer::ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore manager::ZwlrDataControlManagerV1);
delegate_noop!(State: ignore offer::ZwlrDataControlOfferV1);

const NOTES: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const SETTLE: u64 = 60;

/// Say a picture was taken, and open `file` in the editor when clicked.
fn notify(file: PathBuf, saved: bool) -> Result<()> {
    let conn = zbus::blocking::Connection::session()?;
    // Listen before asking, so that a quick click is not lost.
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(NOTES)?
        .build();
    let messages = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, None)?;
    let path = file.to_string_lossy().into_owned();
    let hints: HashMap<&str, zbus::zvariant::Value> = [
        ("image-path", path.as_str().into()),
        ("desktop-entry", "org.nexusos.Snip".into()),
    ]
    .into_iter()
    .collect();
    let body = if saved {
        "Copied and saved to Pictures. Click to mark it up."
    } else {
        "Copied. Click to mark it up."
    };
    let id: u32 = conn
        .call_method(
            Some(NOTES),
            PATH,
            Some(NOTES),
            "Notify",
            &(
                "Snipping Tool",
                0u32,
                "org.nexusos.Snip",
                "Screenshot taken",
                body,
                vec!["default", "Open"],
                hints,
                -1i32,
            ),
        )?
        .body()
        .deserialize()?;
    let _ = std::fs::write(crate::places::popup(), id.to_string());
    let gone = || {
        let popup = crate::places::popup();
        if std::fs::read_to_string(&popup).is_ok_and(|n| n == id.to_string()) {
            let _ = std::fs::remove_file(popup);
        }
    };
    for message in messages {
        let message = message?;
        let header = message.header();
        match header.member().map(|m| m.as_str()) {
            Some("ActionInvoked") => {
                let (got, action): (u32, String) = message.body().deserialize()?;
                if got == id && action == "default" {
                    gone();
                    std::process::Command::new(std::env::current_exe()?)
                        .arg("--open")
                        .arg(&file)
                        .spawn()?;
                    break;
                }
            }
            Some("NotificationClosed") => {
                let (got, reason): (u32, u32) = message.body().deserialize()?;
                if got == id {
                    gone();
                    // 1: it only left the screen and waits in the list.
                    if reason != 1 {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The picture or words are on standard input.
pub fn run(note: Option<PathBuf>, saved: bool, text: bool) -> Result<()> {
    let mut bytes = Vec::new();
    std::io::stdin().read_to_end(&mut bytes)?;
    let note = note.map(|file| {
        std::thread::spawn(move || {
            if let Err(err) = notify(file.clone(), saved) {
                eprintln!("nexus-snip: no notification: {err}");
            }
            // A picture nobody asked to keep goes with its notification.
            if !saved && file.starts_with(crate::places::runtime()) {
                let _ = std::fs::remove_file(file);
            }
        })
    });
    let mimes: &[&str] = if text {
        &["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]
    } else {
        &["image/png"]
    };
    clipboard(bytes, mimes)?;
    if let Some(n) = note {
        let _ = n.join();
    }
    Ok(())
}

/// Take our own popup off the screen, so that it is not in the next picture.
pub fn take_down() {
    let popup = crate::places::popup();
    let Some(id) = std::fs::read_to_string(&popup)
        .ok()
        .and_then(|n| n.parse::<u32>().ok())
    else {
        return;
    };
    let _ = std::fs::remove_file(popup);
    let closed = zbus::blocking::Connection::session()
        .and_then(|c| c.call_method(Some(NOTES), PATH, Some(NOTES), "CloseNotification", &id));
    if closed.is_ok() {
        // The shell takes it down on its own thread; give it a few frames.
        std::thread::sleep(std::time::Duration::from_millis(SETTLE));
    }
}
