//! The desktop's own file window, through the portal.

use std::collections::HashMap;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

/// Ask for files (or a folder). Empty when the person said no; blocks.
pub fn open(title: &str, many: bool, folder: bool) -> zbus::Result<Vec<PathBuf>> {
    let bus = Connection::session()?;
    let token = format!("nexus{}", std::process::id());
    let me = bus
        .unique_name()
        .map(|n| n.trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    let handle = format!("/org/freedesktop/portal/desktop/request/{me}/{token}");
    // Listened for before asking, so that a quick answer is not lost.
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.portal.Request")?
        .member("Response")?
        .path(ObjectPath::try_from(handle.as_str())?)?
        .build();
    let mut answers = MessageIterator::for_match_rule(rule, &bus, Some(1))?;
    let options: HashMap<&str, Value<'_>> = HashMap::from([
        ("handle_token", Value::from(token.as_str())),
        ("multiple", Value::from(many)),
        ("directory", Value::from(folder)),
        ("modal", Value::from(true)),
    ]);
    bus.call_method(
        Some("org.freedesktop.portal.Desktop"),
        "/org/freedesktop/portal/desktop",
        Some("org.freedesktop.portal.FileChooser"),
        "OpenFile",
        &("", title, options),
    )?;
    let Some(answer) = answers.next() else {
        return Ok(Vec::new());
    };
    let body = answer?.body();
    let (code, mut results): (u32, HashMap<String, OwnedValue>) = body.deserialize()?;
    let uris: Vec<String> = match results.remove("uris") {
        Some(v) if code == 0 => v.try_into()?,
        _ => Vec::new(),
    };
    Ok(uris.iter().filter_map(|u| path(u)).collect())
}

/// The local file of a `file://` address.
fn path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?.as_bytes();
    let mut out = Vec::with_capacity(rest.len());
    let mut i = 0;
    while i < rest.len() {
        let hex = |at: usize| rest.get(at).and_then(|&b| (b as char).to_digit(16));
        match (rest[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    let p = PathBuf::from(std::ffi::OsString::from_vec(out));
    p.is_absolute().then_some(p)
}
