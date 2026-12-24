//! The music that plays, over MPRIS. Players are asked by their unique bus
//! name, which can never start a program, and only for what plays, pause, next
//! and previous. Nothing is loaded from the addresses they give: the picture is
//! the one the shell left as plain pixels.

use iced::{
    Subscription,
    futures::{SinkExt, StreamExt},
    stream,
    widget::image,
};
use nexus_auth::ui::{Media, plain};
use std::{collections::HashMap, io::Read, path::Path, time::Duration};
use zbus::{Connection, MatchRule, MessageStream, connection, message::Type, zvariant::OwnedValue};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// Side of the shell's picture.
const ART: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Now {
    /// The player's unique name.
    pub owner: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub previous: bool,
    pub next: bool,
    /// Names the track the shell's picture belongs to.
    pub track: u64,
}

/// FNV-1a over title, a zero and artist; the shell writes the same.
fn track(title: &str, artist: &str) -> u64 {
    title
        .bytes()
        .chain([0])
        .chain(artist.bytes())
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// The picture in `path`, if it is the plain pixels of `track` and nothing
/// else.
pub fn art(path: &Path, track: u64) -> Option<image::Handle> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let data = file.metadata().ok()?;
    let size = 8 + ART * ART * 4;
    // SAFETY: getuid cannot fail.
    if !data.is_file() || data.uid() != unsafe { libc::getuid() } || data.len() != size as u64 {
        return None;
    }
    let mut head = [0; 8];
    file.read_exact(&mut head).ok()?;
    if u64::from_le_bytes(head) != track {
        return None;
    }
    let mut pixels = vec![0; ART * ART * 4];
    file.read_exact(&mut pixels).ok()?;
    Some(image::Handle::from_rgba(ART as u32, ART as u32, pixels))
}

async fn connect() -> zbus::Result<Connection> {
    connection::Builder::session()?
        .method_timeout(Duration::from_secs(2))
        .build()
        .await
}

fn text(metadata: &HashMap<String, OwnedValue>, key: &str) -> String {
    metadata
        .get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| String::try_from(v).ok())
        .unwrap_or_default()
        .chars()
        .take(500)
        .collect()
}

fn flag(all: &HashMap<String, OwnedValue>, key: &str) -> bool {
    all.get(key).and_then(|v| bool::try_from(v).ok()).unwrap_or_default()
}

async fn player(c: &Connection, name: &str) -> Option<Now> {
    let owner: String = c
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &(name),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    let all: HashMap<String, OwnedValue> = c
        .call_method(
            Some(owner.as_str()),
            PATH,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(PLAYER),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    let status = text(&all, "PlaybackStatus");
    if status == "Stopped" || status.is_empty() {
        return None;
    }
    let metadata: HashMap<String, OwnedValue> = all
        .get("Metadata")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| v.try_into().ok())
        .unwrap_or_default();
    let title = text(&metadata, "xesam:title");
    let artist: String = metadata
        .get("xesam:artist")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .unwrap_or_default()
        .join(", ")
        .chars()
        .take(500)
        .collect();
    Some(Now {
        track: track(&title, &artist),
        title: plain(&title),
        artist: plain(&artist),
        playing: status == "Playing",
        previous: flag(&all, "CanGoPrevious"),
        next: flag(&all, "CanGoNext"),
        owner,
    })
}

/// The player to show: the one shown before while it plays, else one that
/// plays, else the one shown before, paused.
fn choose(mut all: Vec<Now>, before: Option<&str>) -> Option<Now> {
    let at = all
        .iter()
        .position(|p| p.playing && Some(p.owner.as_str()) == before)
        .or_else(|| all.iter().position(|p| p.playing))
        // A paused one only if it played while it was shown.
        .or_else(|| all.iter().position(|p| Some(p.owner.as_str()) == before))?;
    Some(all.swap_remove(at))
}

async fn read(c: &Connection, before: Option<&str>) -> Option<Now> {
    let names: Vec<String> = c
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "ListNames",
            &(),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    let mut all = Vec::new();
    for name in names.iter().filter(|n| n.starts_with(PREFIX)).take(8) {
        all.extend(player(c, name).await);
    }
    choose(all, before)
}

async fn signals() -> zbus::Result<MessageStream> {
    let c = connect().await?;
    let changed = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus.Properties")?
        .path(PATH)?
        .build();
    let owners = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg0ns("org.mpris.MediaPlayer2")?
        .build();
    let dbus = zbus::fdo::DBusProxy::new(&c).await?;
    dbus.add_match_rule(changed).await?;
    dbus.add_match_rule(owners).await?;
    Ok(MessageStream::from(c))
}

/// What plays, each time it changes.
pub fn watch() -> Subscription<Option<Now>> {
    Subscription::run(|| {
        stream::channel(4, async |mut out| {
            // Two connections: a flood of signals never holds up a question.
            if let (Ok(mut news), Ok(ask)) = (signals().await, connect().await) {
                let mut last: Option<Now> = None;
                loop {
                    let now = read(&ask, last.as_ref().map(|n| n.owner.as_str())).await;
                    if now != last {
                        last = now.clone();
                        let _ = out.send(now).await;
                    }
                    loop {
                        match news.next().await {
                            Some(Ok(m)) if m.message_type() == Type::Signal => break,
                            Some(_) => {}
                            None => std::future::pending::<()>().await,
                        }
                    }
                }
            }
            std::future::pending::<()>().await
        })
    })
}

/// Press a button of the card.
pub async fn send(owner: String, what: Media) {
    let method = match what {
        Media::Previous => "Previous",
        Media::PlayPause => "PlayPause",
        Media::Next => "Next",
    };
    // A unique name starts with a colon: nothing can be started by it.
    if !owner.starts_with(':') {
        return;
    }
    if let Ok(c) = connect().await {
        let _ = c.call_method(Some(owner.as_str()), PATH, Some(PLAYER), method, &()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(owner: &str, playing: bool) -> Now {
        Now {
            owner: owner.into(),
            title: String::new(),
            artist: String::new(),
            playing,
            previous: true,
            next: true,
            track: 0,
        }
    }

    #[test]
    fn a_paused_player_shows_only_after_it_played_here() {
        assert_eq!(choose(vec![now(":1", false)], None), None);
        assert_eq!(choose(vec![now(":1", false)], Some(":1")).unwrap().owner, ":1");
        let two = vec![now(":1", false), now(":2", true)];
        assert_eq!(choose(two, Some(":1")).unwrap().owner, ":2");
    }

    #[test]
    fn only_exact_plain_pixels_of_the_same_track_are_drawn() {
        let path = std::env::temp_dir().join(format!("nexus-art-{}", std::process::id()));
        let mut bytes = 7u64.to_le_bytes().to_vec();
        bytes.resize(8 + ART * ART * 4, 9);
        std::fs::write(&path, &bytes).unwrap();
        assert!(art(&path, 7).is_some());
        assert!(art(&path, 8).is_none(), "another track");
        bytes.push(0);
        std::fs::write(&path, &bytes).unwrap();
        assert!(art(&path, 7).is_none(), "another size");
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("/dev/zero", &path).unwrap();
        assert!(art(&path, 0).is_none());
        std::fs::remove_file(path).unwrap();
    }
}
