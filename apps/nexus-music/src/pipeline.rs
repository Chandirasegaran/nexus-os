//! The parts GStreamer is put together from.

use crate::player::Cmd;
use gst::prelude::*;
use gstreamer as gst;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, mpsc};

pub fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The chain the sound goes through, with the parts that are changed later.
pub fn filter(level: bool) -> Option<(gst::Element, Option<gst::Element>, Option<gst::Element>)> {
    let gain = if level {
        "rgvolume name=gain album-mode=false ! rglimiter ! audioconvert ! "
    } else {
        ""
    };
    let line = format!(
        "audioconvert ! scaletempo ! audioconvert ! {gain}equalizer-10bands name=eq ! audioconvert"
    );
    let bin = gst::parse::bin_from_description(&line, true).ok()?;
    let (eq, gain) = (bin.by_name("eq"), bin.by_name("gain"));
    Some((bin.upcast(), eq, gain))
}

pub fn connect_gapless(
    pipe: &gst::Element,
    next: &Arc<Mutex<Option<String>>>,
    taken: &Arc<Mutex<bool>>,
) {
    let (n, t) = (next.clone(), taken.clone());
    pipe.connect("about-to-finish", false, move |args| {
        let pipe = args[0].get::<gst::Element>().ok()?;
        if let Some(uri) = n.lock().unwrap_or_else(PoisonError::into_inner).take() {
            *t.lock().unwrap_or_else(PoisonError::into_inner) = true;
            pipe.set_property("uri", uri);
        }
        None
    });
}

pub fn connect_bus(pipe: &gst::Element, send: &mpsc::Sender<Cmd>) -> Result<(), String> {
    let bus = pipe.bus().ok_or("no bus")?;
    let send = Mutex::new(send.clone());
    bus.set_sync_handler(move |_, m| {
        use gst::MessageType as T;
        if matches!(
            m.type_(),
            T::Error | T::Eos | T::StreamStart | T::AsyncDone | T::DurationChanged
        ) {
            // Receiver only closes during shutdown.
            let _ = send
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .send(Cmd::Bus(m.clone()));
        }
        gst::BusSyncReply::Drop
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_escaped() {
        assert_eq!(file_uri(Path::new("/a b/#1%.ogg")), "file:///a%20b/%231%25.ogg");
    }
}
