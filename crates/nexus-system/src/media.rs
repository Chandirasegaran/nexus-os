//! MPRIS: every media player, the chosen one, its cover and its controls.

use std::{
    collections::HashMap,
    io::Read,
    process::Command as Process,
    sync::Arc,
    time::{Duration, Instant},
};

use async_executor::LocalExecutor;
use futures_lite::FutureExt;
use serde::{Deserialize, Serialize};
use zbus::{
    Connection, MatchRule,
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue},
};

use crate::{
    Handle, Hub,
    dbus::{self, Props, get},
    helper,
    network::forward_into,
};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// Largest cover picture we take, from disk or the network.
pub const MAX_COVER: u64 = 5_000_000;
const MAX_TEXT: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Playing,
    Paused,
    #[default]
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Repeat {
    #[default]
    Off,
    Track,
    Playlist,
}

/// The bytes of a PNG, JPEG or WebP picture.
#[derive(Clone, PartialEq)]
pub struct Cover(pub Arc<Vec<u8>>);

impl std::fmt::Debug for Cover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cover({} bytes)", self.0.len())
    }
}

impl Serialize for Cover {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(self.0.len() as u64)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Player {
    /// Its bus name, used in commands.
    pub id: String,
    pub identity: String,
    pub desktop_entry: Option<String>,
    pub status: Status,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: Option<Cover>,
    pub length_us: Option<i64>,
    /// Where it was when last read; see [`Player::position_now`].
    pub position_us: i64,
    #[serde(skip)]
    pub read_at: Option<Instant>,
    pub rate: f64,
    pub shuffle: Option<bool>,
    pub repeat: Option<Repeat>,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_seek: bool,
    /// For moving its sound to another output.
    pub pid: Option<u32>,
}

impl Player {
    /// The position now, without asking the player again.
    pub fn position_now(&self) -> i64 {
        let gone = match (self.status, self.read_at) {
            (Status::Playing, Some(at)) => (at.elapsed().as_micros() as f64 * self.rate) as i64,
            _ => 0,
        };
        let position = self.position_us.saturating_add(gone).max(0);
        self.length_us.map_or(position, |l| position.min(l))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct State {
    pub available: bool,
    pub players: Vec<Player>,
    /// The one the panel shows.
    pub active: Option<String>,
}

impl State {
    pub fn active_player(&self) -> Option<&Player> {
        let active = self.active.as_deref()?;
        self.players.iter().find(|p| p.id == active)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    Failed { message: String },
}

/// Commands without `id` go to the active player.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Command {
    Select {
        id: String,
    },
    PlayPause,
    Next,
    Previous,
    Seek {
        position_us: i64,
    },
    Shuffle {
        on: bool,
    },
    Repeat {
        mode: Repeat,
    },
    /// Read positions again, for example when the panel opens.
    Refresh,
}

/// The chosen player if it is still there, else one that plays, else the one
/// shown before, else the first.
pub fn choose(players: &[Player], chosen: Option<&str>, last: Option<&str>) -> Option<String> {
    let find = |id: Option<&str>| players.iter().find(|p| Some(p.id.as_str()) == id);
    find(chosen)
        .or_else(|| find(last).filter(|p| p.status == Status::Playing))
        .or_else(|| players.iter().find(|p| p.status == Status::Playing))
        .or_else(|| find(last))
        .or(players.first())
        .map(|p| p.id.clone())
}

/// `file:///a%20b` to a path.
pub fn file_path(url: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = rest.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(std::ffi::OsString::from_vec(out).into())
}

pub fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(&[0xff, 0xd8, 0xff])
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

async fn load_cover(url: String) -> Option<Cover> {
    let bytes = if let Some(path) = file_path(&url) {
        // Only a plain file of a sensible size: not a device or a pipe.
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_COVER {
            return None;
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .ok()?
            .take(MAX_COVER)
            .read_to_end(&mut bytes)
            .ok()?;
        bytes
    } else if url.starts_with("https://") || url.starts_with("http://") {
        let mut curl = Process::new("curl");
        curl.args([
            "--silent",
            "--fail",
            "--location",
            "--max-redirs",
            "3",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=http,https",
            "--max-time",
            "10",
            "--max-filesize",
        ])
        .arg(MAX_COVER.to_string())
        .arg("--")
        .arg(&url);
        let out = helper::run(curl, None).await.ok()?;
        if !out.status.success() || out.stdout.len() as u64 > MAX_COVER {
            return None;
        }
        out.stdout
    } else {
        return None;
    };
    is_picture(&bytes).then(|| Cover(Arc::new(bytes)))
}

fn clipped(text: String) -> String {
    text.chars().take(MAX_TEXT).collect()
}

/// (title, artist, album, art url, length, track id)
type Track = (
    String,
    String,
    String,
    Option<String>,
    Option<i64>,
    Option<OwnedObjectPath>,
);

fn track(metadata: &Props) -> Track {
    let text = |key| clipped(get::<String>(metadata, key).unwrap_or_default());
    (
        text("xesam:title"),
        clipped(
            get::<Vec<String>>(metadata, "xesam:artist")
                .unwrap_or_default()
                .join(", "),
        ),
        text("xesam:album"),
        get::<String>(metadata, "mpris:artUrl").filter(|u| u.len() < 4096),
        get::<i64>(metadata, "mpris:length")
            .or_else(|| get::<u64>(metadata, "mpris:length").and_then(|l| l.try_into().ok()))
            .filter(|l| *l > 0),
        get(metadata, "mpris:trackid"),
    )
}

enum Input {
    Command(Command),
    Changed,
    Cover(String, Option<Cover>),
}

struct Service<'a, 'e> {
    conn: Connection,
    hub: Arc<Hub<State, Event>>,
    executor: &'a LocalExecutor<'e>,
    queue: async_channel::Sender<Input>,
    /// By address of the picture; `None` while loading or when it failed.
    covers: HashMap<String, Option<Cover>>,
    tracks: HashMap<String, (Option<OwnedObjectPath>, Option<String>)>,
    chosen: Option<String>,
}

pub fn start() -> Handle<State, Command, Event> {
    crate::spawn("media", async |hub, commands, executor| {
        let conn = dbus::connect(false).await;
        let (queue, inputs) = async_channel::unbounded();
        let (dirty, changes) = dbus::Dirty::new();
        let players = MatchRule::builder()
            .msg_type(Type::Signal)
            .path(PATH)
            .map(|b| b.build());
        let owners = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")
            .and_then(|b| b.member("NameOwnerChanged"))
            .and_then(|b| b.arg0ns(ROOT))
            .map(|b| b.build());
        dbus::mark_on(&conn, executor, vec![players, owners], &dirty).await;
        forward_into(executor, commands, queue.clone(), Input::Command);
        forward_into(executor, changes, queue.clone(), |()| Input::Changed);
        let mut service = Service {
            conn,
            hub,
            executor,
            queue,
            covers: HashMap::new(),
            tracks: HashMap::new(),
            chosen: None,
        };
        service.refresh().await;
        while let Ok(input) = inputs.recv().await {
            match input {
                Input::Changed => {
                    async_io::Timer::after(Duration::from_millis(50)).await;
                    service.refresh().await;
                }
                Input::Command(command) => {
                    service.command(command).await;
                    service.refresh().await;
                }
                Input::Cover(url, cover) => {
                    if cover.is_some() {
                        service.covers.insert(url, cover);
                        service.refresh().await;
                    }
                }
            }
        }
    })
}

/// A player that does not answer must not stop the others.
async fn quickly<T>(work: impl Future<Output = Option<T>>) -> Option<T> {
    work.or(async {
        async_io::Timer::after(Duration::from_secs(1)).await;
        None
    })
    .await
}

impl Service<'_, '_> {
    async fn refresh(&mut self) {
        let names: Vec<String> = self
            .conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "ListNames",
                &(),
            )
            .await
            .ok()
            .and_then(|r| r.body().deserialize().ok())
            .unwrap_or_default();
        let mut players = Vec::new();
        let mut arts = Vec::new();
        self.tracks.clear();
        for id in names {
            if !id.starts_with(PREFIX) || id == format!("{PREFIX}playerctld") {
                continue;
            }
            let Some(p) = quickly(dbus::get_all(&self.conn, &id, PATH, PLAYER)).await else {
                continue;
            };
            let root = quickly(dbus::get_all(&self.conn, &id, PATH, ROOT))
                .await
                .unwrap_or_default();
            let pid = self
                .conn
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "GetConnectionUnixProcessID",
                    &(id.as_str(),),
                )
                .await
                .ok()
                .and_then(|r| r.body().deserialize().ok());
            let metadata: Props = p
                .get("Metadata")
                .and_then(|v| v.try_clone().ok())
                .and_then(|v| HashMap::<String, OwnedValue>::try_from(v).ok())
                .unwrap_or_default();
            let (title, artist, album, art, length_us, track_id) = track(&metadata);
            if let Some(art) = &art {
                arts.push(art.clone());
            }
            let cover = art
                .as_ref()
                .and_then(|a| self.covers.get(a).cloned().flatten());
            self.tracks.insert(id.clone(), (track_id, art));
            players.push(Player {
                identity: clipped(
                    get(&root, "Identity").unwrap_or_else(|| id[PREFIX.len()..].to_string()),
                ),
                desktop_entry: get(&root, "DesktopEntry"),
                status: match get::<String>(&p, "PlaybackStatus").as_deref() {
                    Some("Playing") => Status::Playing,
                    Some("Paused") => Status::Paused,
                    _ => Status::Stopped,
                },
                title,
                artist,
                album,
                cover,
                length_us,
                position_us: get(&p, "Position").unwrap_or(0),
                read_at: Some(Instant::now()),
                rate: get(&p, "Rate").unwrap_or(1.0),
                shuffle: get(&p, "Shuffle"),
                repeat: get::<String>(&p, "LoopStatus").map(|l| match l.as_str() {
                    "Track" => Repeat::Track,
                    "Playlist" => Repeat::Playlist,
                    _ => Repeat::Off,
                }),
                can_next: get(&p, "CanGoNext").unwrap_or(false),
                can_previous: get(&p, "CanGoPrevious").unwrap_or(false),
                can_seek: get(&p, "CanSeek").unwrap_or(false),
                pid,
                id,
            });
        }
        players.sort_by(|a, b| a.id.cmp(&b.id));
        // Keep only the pictures in use, and load the new ones.
        self.covers.retain(|url, _| arts.contains(url));
        for url in arts {
            if self.covers.contains_key(&url) {
                continue;
            }
            self.covers.insert(url.clone(), None);
            let queue = self.queue.clone();
            self.executor
                .spawn(async move {
                    let cover = load_cover(url.clone()).await;
                    let _ = queue.send(Input::Cover(url, cover)).await;
                })
                .detach();
        }
        let before = self.hub.state();
        let active = choose(&players, self.chosen.as_deref(), before.active.as_deref());
        // `read_at` differs every time; a paused player is not news.
        let same = before.available
            && before.active == active
            && before.players.len() == players.len()
            && before.players.iter().zip(&players).all(|(a, b)| {
                let mut b = b.clone();
                b.read_at = a.read_at;
                if a.status == Status::Playing
                    && (a.position_now() - b.position_us).abs() < 1_500_000
                {
                    b.position_us = a.position_us;
                }
                *a == b
            });
        if !same {
            self.hub.publish(State {
                available: true,
                players,
                active,
            });
        }
    }

    async fn command(&mut self, command: Command) {
        if let Command::Select { id } = command {
            self.chosen = Some(id);
            return;
        }
        let state = self.hub.state();
        let Some(player) = state.active_player() else {
            return;
        };
        let id = player.id.clone();
        let call = |method: &'static str| {
            let conn = self.conn.clone();
            let id = id.clone();
            async move {
                conn.call_method(Some(id.as_str()), PATH, Some(PLAYER), method, &())
                    .await
                    .map(|_| ())
            }
        };
        let result = match command {
            Command::PlayPause => call("PlayPause").await,
            Command::Next => call("Next").await,
            Command::Previous => call("Previous").await,
            Command::Seek { position_us } => {
                let position = position_us.clamp(0, player.length_us.unwrap_or(i64::MAX));
                match self.tracks.get(&id).and_then(|t| t.0.clone()) {
                    Some(track) => self
                        .conn
                        .call_method(
                            Some(id.as_str()),
                            PATH,
                            Some(PLAYER),
                            "SetPosition",
                            &(track, position),
                        )
                        .await
                        .map(|_| ()),
                    None => self
                        .conn
                        .call_method(
                            Some(id.as_str()),
                            PATH,
                            Some(PLAYER),
                            "Seek",
                            &(position - player.position_now(),),
                        )
                        .await
                        .map(|_| ()),
                }
            }
            Command::Shuffle { on } => {
                dbus::set(&self.conn, &id, PATH, PLAYER, "Shuffle", on.into()).await
            }
            Command::Repeat { mode } => {
                let value = match mode {
                    Repeat::Off => "None",
                    Repeat::Track => "Track",
                    Repeat::Playlist => "Playlist",
                };
                dbus::set(&self.conn, &id, PATH, PLAYER, "LoopStatus", value.into()).await
            }
            Command::Select { .. } | Command::Refresh => Ok(()),
        };
        if let Err(e) = result {
            self.hub.event(Event::Failed {
                message: dbus::reason(&e),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_player_is_shown() {
        let p = |id: &str, status| Player {
            id: id.into(),
            status,
            ..Player::default()
        };
        let players = [p("a", Status::Paused), p("b", Status::Playing)];
        assert_eq!(choose(&players, None, None).as_deref(), Some("b"));
        assert_eq!(choose(&players, Some("a"), None).as_deref(), Some("a"));
        assert_eq!(
            choose(&players, Some("gone"), Some("a")).as_deref(),
            Some("b")
        );
        let paused = [p("a", Status::Paused), p("b", Status::Paused)];
        assert_eq!(choose(&paused, None, Some("b")).as_deref(), Some("b"));
        assert_eq!(choose(&[], None, None), None);
    }

    #[test]
    fn cover_addresses_and_pictures() {
        assert_eq!(
            file_path("file:///tmp/a%20b.png").unwrap().to_str(),
            Some("/tmp/a b.png")
        );
        assert_eq!(file_path("file://elsewhere/x"), None);
        assert!(is_picture(b"\x89PNG\r\n\x1a\nrest"));
        assert!(!is_picture(b"<svg/>"));
    }

    #[test]
    fn position_runs_only_while_playing() {
        let mut p = Player {
            status: Status::Paused,
            position_us: 5,
            read_at: Some(Instant::now() - Duration::from_secs(2)),
            rate: 1.0,
            length_us: Some(1_000_000),
            ..Player::default()
        };
        assert_eq!(p.position_now(), 5);
        p.status = Status::Playing;
        assert_eq!(p.position_now(), 1_000_000, "not past the end");
    }
}
