//! MPRIS, for quick settings, the lock screen and the media keys.

use crate::hub::{self, Update};
use crate::player::{self, Cmd, Now, file_uri};
use crate::queue::Repeat;
use iced::futures::{StreamExt, executor::block_on};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, Value};

const PATH: &str = "/org/mpris/MediaPlayer2";
const NAME: &str = "org.mpris.MediaPlayer2.NexusMusic";

#[derive(Default, Clone)]
struct Seen {
    now: Arc<Now>,
    art: Option<String>,
}

type Shared = Arc<Mutex<Seen>>;

struct Root;

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        hub::send(Update::Raise);
    }
    fn quit(&self) {
        player::send(Cmd::Quit);
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &str {
        "Music"
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "org.nexusos.Music"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Player(Shared);

impl Player {
    fn now(&self) -> Arc<Now> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).now.clone()
    }
}

fn track_id(now: &Now) -> ObjectPath<'static> {
    let path = match now.queue.items.get(now.queue.at) {
        Some(_) => format!("/org/nexusos/Music/track/{}", now.queue.at),
        None => "/org/mpris/MediaPlayer2/TrackList/NoTrack".into(),
    };
    ObjectPath::try_from(path).unwrap_or_else(|_| ObjectPath::from_static_str_unchecked("/"))
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        player::send(Cmd::Next);
    }
    fn previous(&self) {
        player::send(Cmd::Prev);
    }
    fn pause(&self) {
        player::send(Cmd::Pause);
    }
    fn play_pause(&self) {
        player::send(Cmd::Toggle);
    }
    fn play(&self) {
        player::send(Cmd::Resume);
    }
    fn stop(&self) {
        player::send(Cmd::Stop);
    }
    fn seek(&self, offset: i64) {
        let ms = (offset / 1000).clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        player::send(Cmd::SeekBy(ms as i32));
    }
    fn set_position(&self, track: ObjectPath<'_>, position: i64) {
        if track == track_id(&self.now()) && position >= 0 {
            player::send(Cmd::Seek(u32::try_from(position / 1000).unwrap_or(u32::MAX)));
        }
    }
    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        let now = self.now();
        match (now.playing, now.track.is_some()) {
            (true, _) => "Playing",
            (false, true) => "Paused",
            _ => "Stopped",
        }
    }
    #[zbus(property)]
    fn loop_status(&self) -> &str {
        match self.now().queue.repeat {
            Repeat::Off => "None",
            Repeat::All => "Playlist",
            Repeat::One => "Track",
        }
    }
    #[zbus(property)]
    fn set_loop_status(&self, v: &str) {
        player::send(Cmd::Repeat(match v {
            "Playlist" => Repeat::All,
            "Track" => Repeat::One,
            _ => Repeat::Off,
        }));
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.now().speed
    }
    #[zbus(property)]
    fn set_rate(&self, v: f64) {
        player::send(Cmd::Speed(v));
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        0.5
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        2.0
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.now().queue.shuffle
    }
    #[zbus(property)]
    fn set_shuffle(&self, v: bool) {
        player::send(Cmd::Shuffle(v));
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Value<'static>> {
        let seen = self.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let mut map = HashMap::new();
        map.insert("mpris:trackid".into(), Value::from(track_id(&seen.now)));
        if let Some(t) = &seen.now.track {
            map.insert("xesam:title".into(), Value::from(t.title.clone()));
            map.insert("xesam:artist".into(), Value::from(vec![t.artist_name().to_owned()]));
            map.insert("xesam:album".into(), Value::from(t.album_name().to_owned()));
            map.insert("xesam:url".into(), Value::from(file_uri(&t.path)));
            let us = i64::from(seen.now.length_ms) * 1000;
            map.insert("mpris:length".into(), Value::from(us));
        }
        if let Some(art) = seen.art {
            map.insert("mpris:artUrl".into(), Value::from(art));
        }
        map
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        f64::from(self.now().volume) / 100.0
    }
    #[zbus(property)]
    fn set_volume(&self, v: f64) {
        if v.is_finite() {
            player::send(Cmd::Volume((v.clamp(0.0, 1.0) * 100.0).round() as u32));
        }
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        i64::from(self.now().position_ms) * 1000
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        !self.now().queue.items.is_empty()
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        !self.now().queue.items.is_empty()
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        !self.now().queue.items.is_empty()
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        !self.now().queue.items.is_empty()
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.now().track.is_some()
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

fn serve(shared: &Shared) -> zbus::Result<zbus::blocking::Connection> {
    let conn = zbus::blocking::connection::Builder::session()?
        .serve_at(PATH, Root)?
        .serve_at(PATH, Player(shared.clone()))?
        .build()?;
    // A second copy of the program gets a name of its own.
    if conn.request_name(NAME).is_err() {
        conn.request_name(format!("{NAME}.instance{}", std::process::id()))?;
    }
    Ok(conn)
}

fn tell(conn: &zbus::blocking::Connection, shared: &Shared, now: Arc<Now>) -> zbus::Result<()> {
    let iface = conn.object_server().interface::<_, Player>(PATH)?;
    let (old, song) = {
        let mut seen = shared.lock().unwrap_or_else(PoisonError::into_inner);
        let old = std::mem::replace(&mut seen.now, now.clone());
        let song = old.track.as_ref().map(|t| &t.path) != now.track.as_ref().map(|t| &t.path);
        (old, song)
    };
    if song {
        let art = now
            .track
            .as_ref()
            .and_then(|t| crate::cover::load(&t.path, t.mtime))
            .map(|c| file_uri(&c.file));
        shared.lock().unwrap_or_else(PoisonError::into_inner).art = art;
    }
    let player = iface.get();
    let emitter = iface.signal_emitter();
    block_on(async {
        if old.playing != now.playing || song {
            player.playback_status_changed(emitter).await?;
        }
        if song || old.length_ms != now.length_ms || old.queue.at != now.queue.at {
            player.metadata_changed(emitter).await?;
            player.can_seek_changed(emitter).await?;
        }
        if old.queue.items.is_empty() != now.queue.items.is_empty() {
            player.can_play_changed(emitter).await?;
            player.can_pause_changed(emitter).await?;
            player.can_go_next_changed(emitter).await?;
            player.can_go_previous_changed(emitter).await?;
        }
        if old.queue.shuffle != now.queue.shuffle {
            player.shuffle_changed(emitter).await?;
        }
        if old.queue.repeat != now.queue.repeat {
            player.loop_status_changed(emitter).await?;
        }
        if old.volume != now.volume {
            player.volume_changed(emitter).await?;
        }
        if old.speed != now.speed {
            player.rate_changed(emitter).await?;
        }
        if old.seeks != now.seeks {
            Player::seeked(emitter, i64::from(now.position_ms) * 1000).await?;
        }
        zbus::Result::Ok(())
    })
}

/// Serve on the session bus and follow the player. The listener given to the
/// hub does not count as a window.
pub fn start(mut updates: iced::futures::channel::mpsc::UnboundedReceiver<Update>) {
    std::thread::spawn(move || {
        let shared = Shared::default();
        let conn = match serve(&shared) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("music: no media controls: {e}");
                return;
            }
        };
        while let Some(u) = block_on(updates.next()) {
            if let Update::Now(now) = u
                && let Err(e) = tell(&conn, &shared, now)
            {
                eprintln!("music: media controls: {e}");
            }
        }
    });
}
