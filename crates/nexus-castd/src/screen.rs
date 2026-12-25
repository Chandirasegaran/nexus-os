//! The screen, through the desktop portal: its picker is where the person says
//! which screen or window, the same as for any screen share.

use nexus_castd::{Result, text};
use std::{
    collections::HashMap,
    os::fd::{AsRawFd, OwnedFd, RawFd},
};
use zbus::{
    MatchRule, blocking,
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SCREENCAST: &str = "org.freedesktop.portal.ScreenCast";

type Options<'a> = HashMap<&'a str, Value<'a>>;

/// The share; dropping it ends it.
pub struct Share {
    conn: blocking::Connection,
    session: String,
    fd: Option<OwnedFd>,
    pub node: u32,
}

impl Share {
    pub fn fd(&self) -> RawFd {
        self.fd.as_ref().map_or(-1, AsRawFd::as_raw_fd)
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let _ = self.conn.call_method(
            Some(PORTAL),
            self.session.as_str(),
            Some("org.freedesktop.portal.Session"),
            "Close",
            &(),
        );
    }
}

/// Call `method` and wait for its answer signal.
fn request<B>(
    conn: &blocking::Connection,
    token: &str,
    method: &str,
    body: &B,
) -> Result<HashMap<String, OwnedValue>>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let me = conn
        .unique_name()
        .ok_or("no bus name")?
        .trim_start_matches(':')
        .replace('.', "_");
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.portal.Request")
        .map_err(text)?
        .member("Response")
        .map_err(text)?
        .path(format!("{PATH}/request/{me}/{token}"))
        .map_err(text)?
        .build();
    let mut answer = blocking::MessageIterator::for_match_rule(rule, conn, None).map_err(text)?;
    conn.call_method(Some(PORTAL), PATH, Some(SCREENCAST), method, body)
        .map_err(text)?;
    let message = answer.next().ok_or("the portal is gone")?.map_err(text)?;
    let (code, results): (u32, HashMap<String, OwnedValue>) =
        message.body().deserialize().map_err(text)?;
    match code {
        0 => Ok(results),
        _ => Err("Nothing was chosen to show.".into()),
    }
}

/// Ask for a screen or window. Waits for the person.
pub fn choose() -> Result<Share> {
    let conn = blocking::Connection::session().map_err(text)?;
    let token = |n: u8| format!("nexuscast{n}");
    let options = |n: u8| -> Options<'static> {
        HashMap::from([("handle_token", Value::from(format!("nexuscast{n}")))])
    };
    let mut create = options(1);
    create.insert("session_handle_token", Value::from("nexuscast"));
    let results = request(&conn, &token(1), "CreateSession", &(create,))?;
    let session = results
        .get("session_handle")
        .and_then(|v| v.downcast_ref::<String>().ok())
        .ok_or("no session")?;
    let path = OwnedObjectPath::try_from(session.clone()).map_err(text)?;
    let mut share = Share {
        conn: conn.clone(),
        session,
        fd: None,
        node: 0,
    };
    let mut select = options(2);
    // Screens and windows; the pointer in the picture.
    select.insert("types", Value::from(3u32));
    select.insert("cursor_mode", Value::from(2u32));
    request(&conn, &token(2), "SelectSources", &(&path, select))?;
    let results = request(&conn, &token(3), "Start", &(&path, "", options(3)))?;
    let streams: Vec<(u32, HashMap<String, OwnedValue>)> = results
        .get("streams")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| v.try_into().ok())
        .ok_or("no picture")?;
    share.node = streams.first().ok_or("no picture")?.0;
    let fd: zbus::zvariant::OwnedFd = conn
        .call_method(
            Some(PORTAL),
            PATH,
            Some(SCREENCAST),
            "OpenPipeWireRemote",
            &(&path, Options::new()),
        )
        .map_err(text)?
        .body()
        .deserialize()
        .map_err(text)?;
    share.fd = Some(fd.into());
    Ok(share)
}
