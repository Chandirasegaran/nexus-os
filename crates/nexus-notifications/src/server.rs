use crate::{Image, Note, Urgency};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};
use zbus::{blocking::Connection, interface, zvariant::OwnedValue};

const PATH: &str = "/org/freedesktop/Notifications";
const NAME: &str = "org.freedesktop.Notifications";
/// Limits on what a sender may hand us.
const TEXT: usize = 2000;
const SIDE: i32 = 1024;

/// What a sender asked for.
#[derive(Debug, Clone)]
pub enum Request {
    Notify(Box<Note>),
    Close(u32),
}

struct Interface {
    next: AtomicU32,
    requests: Box<dyn Fn(Request) + Send + Sync>,
}

fn clip(s: &str) -> String {
    s.chars().take(TEXT).collect()
}

/// Senders may use a little markup even though we do not ask for it.
pub fn plain(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let known = [
            "<b>", "</b>", "<i>", "</i>", "<u>", "</u>", "</a>", "<br>", "<br/>",
        ];
        if let Some(tag) = known.iter().find(|t| tail.starts_with(**t)) {
            if tag.starts_with("<br") {
                out.push('\n');
            }
            rest = &tail[tag.len()..];
        } else if (tail.starts_with("<a ") || tail.starts_with("<img "))
            && let Some(end) = tail.find('>')
        {
            rest = &tail[end + 1..];
        } else {
            out.push('<');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

type RawImage = (i32, i32, i32, bool, i32, i32, Vec<u8>);

fn image(value: &OwnedValue) -> Option<Image> {
    let (w, h, stride, alpha, bits, channels, data): RawImage =
        value.try_clone().ok()?.try_into().ok()?;
    decode(w, h, stride, alpha, bits, channels, &data)
}

fn decode(
    w: i32,
    h: i32,
    stride: i32,
    alpha: bool,
    bits: i32,
    channels: i32,
    data: &[u8],
) -> Option<Image> {
    let wanted = if alpha { 4 } else { 3 };
    if !(1..=SIDE).contains(&w) || !(1..=SIDE).contains(&h) || bits != 8 || channels != wanted {
        return None;
    }
    let (w, h, n) = (w as usize, h as usize, channels as usize);
    let stride = usize::try_from(stride).ok().filter(|s| *s >= w * n)?;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = data.get(y * stride..y * stride + w * n)?;
        for px in row.chunks_exact(n) {
            rgba.extend_from_slice(&px[..3]);
            rgba.push(if alpha { px[3] } else { 255 });
        }
    }
    Some(Image {
        width: w as u32,
        height: h as u32,
        rgba: Arc::new(rgba),
    })
}

fn string(hints: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let v = hints.get(key)?.try_clone().ok()?;
    String::try_from(v).ok()
}

#[interface(name = "org.freedesktop.Notifications")]
impl Interface {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let id = if replaces_id == 0 {
            self.next.fetch_add(1, Ordering::Relaxed)
        } else {
            replaces_id
        };
        let mut note = Note::new(id, &clip(app_name), &clip(summary), &clip(&plain(body)));
        note.icon = clip(app_icon);
        note.desktop_entry = string(&hints, "desktop-entry").unwrap_or_default();
        note.actions = actions
            .as_chunks::<2>()
            .0
            .iter()
            .take(5)
            .map(|p| (clip(&p[0]), clip(&p[1])))
            .collect();
        note.urgency = match hints.get("urgency").and_then(|v| u8::try_from(v).ok()) {
            Some(0) => Urgency::Low,
            Some(2) => Urgency::Critical,
            _ => Urgency::Normal,
        };
        note.silent = hints
            .get("suppress-sound")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false);
        note.transient = hints
            .get("transient")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false);
        note.image = ["image-data", "image_data", "icon_data"]
            .iter()
            .find_map(|k| hints.get(*k))
            .and_then(image);
        note.image_path = string(&hints, "image-path")
            .or_else(|| string(&hints, "image_path"))
            .map(|p| p.strip_prefix("file://").unwrap_or(&p).to_owned());
        // Critical ones stay until the user closes them.
        note.timeout_ms = match (note.urgency, expire_timeout) {
            (Urgency::Critical, _) | (_, 0) => None,
            // The user's own choice of how long.
            (_, t) if t < 0 => Some(crate::USERS_TIMEOUT),
            (_, t) => Some((t as u32).clamp(1000, 30_000)),
        };
        (self.requests)(Request::Notify(Box::new(note)));
        id
    }

    fn close_notification(&self, id: u32) {
        (self.requests)(Request::Close(id));
    }

    fn get_capabilities(&self) -> Vec<&str> {
        vec!["actions", "body", "icon-static", "persistence"]
    }

    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("nexus-shell", "NexusOS", env!("CARGO_PKG_VERSION"), "1.2")
    }
}

/// The running server; dropping it gives up the name.
#[derive(Debug, Clone)]
pub struct Server {
    connection: Connection,
}

impl Server {
    fn signal<B: serde_body::Body>(&self, name: &str, body: &B) {
        let _ = self
            .connection
            .emit_signal(None::<&str>, PATH, NAME, name, body);
    }

    /// Reason 1: it expired, 2: the user dismissed it, 3: the sender closed it.
    pub fn closed(&self, id: u32, reason: u32) {
        self.signal("NotificationClosed", &(id, reason));
    }

    pub fn invoked(&self, id: u32, action: &str) {
        self.signal("ActionInvoked", &(id, action));
    }
}

mod serde_body {
    use zbus::{export::serde::Serialize, zvariant::DynamicType};

    pub trait Body: Serialize + DynamicType {}
    impl<T: Serialize + DynamicType> Body for T {}
}

/// Take the name on the session bus. Requests arrive on a bus thread.
pub fn serve(requests: impl Fn(Request) + Send + Sync + 'static) -> zbus::Result<Server> {
    let interface = Interface {
        next: AtomicU32::new(1),
        requests: Box::new(requests),
    };
    let connection = zbus::blocking::connection::Builder::session()?
        .serve_at(PATH, interface)?
        .name(NAME)?
        .build()?;
    Ok(Server { connection })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_removed_but_other_text_kept() {
        assert_eq!(plain("<b>a</b> &amp; 1 < 2<br/>x"), "a & 1 < 2\nx");
        assert_eq!(plain("<a href=\"x\">link</a>"), "link");
    }

    #[test]
    fn pictures_are_checked() {
        let img = decode(2, 1, 8, false, 8, 3, &[1, 2, 3, 4, 5, 6, 0, 0]).unwrap();
        assert_eq!(*img.rgba, [1, 2, 3, 255, 4, 5, 6, 255]);
        assert!(
            decode(2, 2, 6, false, 8, 3, &[0; 6]).is_none(),
            "short data"
        );
        assert!(decode(5000, 1, 15000, false, 8, 3, &[0; 6]).is_none());
        assert!(decode(1, 1, 3, true, 8, 3, &[0; 3]).is_none());
    }
}
