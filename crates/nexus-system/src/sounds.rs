//! `nexus-sounds`: the event sounds. Themes follow the freedesktop sound theme
//! specification, a scheme says which sound each event plays, and playing goes
//! through PipeWire with the `event` role. Nothing runs while quiet.

use std::{
    collections::{BTreeMap, HashMap},
    ffi::CString,
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use pulseaudio::protocol::{self as pa, Command as Pa};
use serde::{Deserialize, Serialize};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error as Damage, formats::FormatOptions,
    io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};

use crate::{
    Update, audio, bluetooth, netlink, network, power,
    pulse::{Incoming, Pulse},
};

/// Longer files are cut here.
pub const LIMIT_SECONDS: u64 = 10;
/// Events closer together than this play one sound.
pub const BURST: Duration = Duration::from_millis(500);
const MAX_FILE: u64 = 20_000_000;

macro_rules! events {
    ($($variant:ident => $id:literal, $sound:literal, $on:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum Event { $($variant),* }

        impl Event {
            pub const ALL: &'static [Event] = &[$(Event::$variant),*];

            pub fn id(self) -> &'static str {
                match self { $(Event::$variant => $id),* }
            }

            /// Its name in the freedesktop sound naming specification.
            pub fn sound_name(self) -> &'static str {
                match self { $(Event::$variant => $sound),* }
            }

            pub fn on_by_default(self) -> bool {
                match self { $(Event::$variant => $on),* }
            }
        }
    };
}

events! {
    Startup => "startup", "system-ready", true;
    SignIn => "sign-in", "desktop-login", true;
    SignOut => "sign-out", "desktop-logout", true;
    Lock => "lock", "desktop-screen-lock", true;
    Unlock => "unlock", "desktop-screen-unlock", true;
    Notification => "notification", "message", true;
    Message => "message", "message-new-instant", true;
    Reminder => "reminder", "appointment-reminder", true;
    Alarm => "alarm", "alarm-clock-elapsed", true;
    Error => "error", "dialog-error", true;
    Warning => "warning", "dialog-warning", true;
    Question => "question", "dialog-question", true;
    DeviceAdded => "device-added", "device-added", true;
    DeviceRemoved => "device-removed", "device-removed", true;
    ChargerIn => "charger-in", "power-plug", true;
    ChargerOut => "charger-out", "power-unplug", true;
    BatteryLow => "battery-low", "battery-low", true;
    BatteryCritical => "battery-critical", "battery-caution", true;
    Screenshot => "screenshot", "screen-capture", true;
    RecordingStart => "recording-start", "device-added-media", true;
    RecordingStop => "recording-stop", "device-removed-media", true;
    VolumeChange => "volume-change", "audio-volume-change", true;
    TrashMove => "trash-move", "item-deleted", true;
    TrashEmpty => "trash-empty", "trash-empty", true;
    Complete => "complete", "complete", true;
    PrintDone => "print-done", "complete-media-burn", true;
    NetworkLost => "network-lost", "network-connectivity-lost", true;
    NetworkBack => "network-back", "network-connectivity-established", true;
    WindowOpen => "window-open", "window-new", false;
    WindowClose => "window-close", "window-close", false;
    WindowMinimize => "window-minimize", "window-minimized", false;
    WindowSnap => "window-snap", "window-unminimized", false;
    KeyPress => "key-press", "button-pressed", false;
}

impl Event {
    /// The display name of the event's own sound.
    pub fn default_label(self) -> &'static str {
        match self {
            Self::Startup => "Dawn",
            Self::Screenshot => "Click and bright note",
            _ => "Default",
        }
    }

    /// Other sounds made for this event, as (theme name, label), for Settings.
    pub fn extras(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Startup => &[
                ("startup-ring", "Ring"),
                ("startup-drop", "Drop"),
                ("startup-veena", "Veena"),
                ("startup-tap", "Tap"),
                ("startup-sunrise", "Sunrise"),
                ("startup-sparkle", "Sparkle"),
                ("startup-ring-in-glass", "Ring in glass"),
            ],
            Self::Screenshot => &[
                ("screen-capture-camera", "Camera"),
                ("screen-capture-snip", "Paper snip"),
                ("screen-capture-tap", "Wood tap"),
            ],
            _ => &[],
        }
    }

    /// Heard even with Do not disturb, a full-screen game or a recording.
    pub fn urgent(self) -> bool {
        matches!(self, Self::Alarm | Self::BatteryCritical)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Choice {
    /// The theme's sound for the event, also for events off by default.
    Theme,
    /// Another sound of the theme, such as one of [`Event::extras`].
    Sound(String),
    None,
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scheme {
    pub name: String,
    pub theme: String,
    /// 0 to 100, for effects only.
    pub volume: u8,
    pub muted: bool,
    /// Play on this output instead of the default one.
    pub output: Option<String>,
    /// Flash the screen instead of playing.
    pub flash: bool,
    pub startup_quiet_at_night: bool,
    pub events: BTreeMap<String, Choice>,
    /// Notification sound for one app, by its desktop entry.
    pub apps: BTreeMap<String, Choice>,
}

impl Default for Scheme {
    fn default() -> Self {
        Self {
            name: "NexusOS".into(),
            theme: "nexusos".into(),
            volume: 80,
            muted: false,
            output: None,
            flash: false,
            startup_quiet_at_night: true,
            events: BTreeMap::new(),
            apps: BTreeMap::new(),
        }
    }
}

impl Scheme {
    /// `NexusOS`, `Soft`, `Classic` and `No sounds`.
    pub fn built_in() -> Vec<Scheme> {
        let base = Self::default();
        vec![
            base.clone(),
            Self {
                name: "Soft".into(),
                volume: 40,
                ..base.clone()
            },
            Self {
                name: "Classic".into(),
                theme: "freedesktop".into(),
                ..base.clone()
            },
            Self {
                name: "No sounds".into(),
                muted: true,
                ..base
            },
        ]
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| format!("not a sound scheme: {}", e.message()))
    }

    pub fn to_text(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }
}

/// The session's state that decides whether to make noise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Context {
    pub do_not_disturb: bool,
    pub fullscreen_game: bool,
    pub recording: bool,
    /// Late evening or night, for the start-up sound.
    pub night: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Play { path: PathBuf, volume: u8 },
    Flash,
    Silent,
}

/// Where sound themes live: `$XDG_DATA_HOME/sounds`, then `$XDG_DATA_DIRS`.
pub fn theme_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")));
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    home.into_iter()
        .chain(system.split(':').map(PathBuf::from))
        .map(|p| p.join("sounds"))
        .collect()
}

/// `Inherits` and the sub-directories of a theme's `index.theme`.
fn index(bases: &[PathBuf], theme: &str) -> Option<(Vec<String>, Vec<String>)> {
    let text = bases
        .iter()
        .find_map(|b| std::fs::read_to_string(b.join(theme).join("index.theme")).ok())?;
    let mut section = "";
    let (mut inherits, mut dirs) = (Vec::new(), Vec::new());
    let list = |v: &str| {
        v.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(".."))
            .map(String::from)
            .collect::<Vec<_>>()
    };
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[') {
            section = name.trim_end_matches(']');
        } else if section == "Sound Theme"
            && let Some((key, value)) = line.split_once('=')
        {
            match key.trim() {
                "Inherits" => inherits = list(value),
                "Directories" => dirs = list(value),
                _ => {}
            }
        }
    }
    Some((inherits, dirs))
}

/// The theme lookup of the specification: the theme and what it inherits,
/// then `freedesktop`; each time the name, then shorter forms of it. `None`
/// when not found or switched off with a `.disabled` file.
pub fn find(bases: &[PathBuf], theme: &str, name: &str, locale: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['/', '.']) {
        return None;
    }
    let mut themes = vec![theme.to_string()];
    let mut i = 0;
    while i < themes.len() && themes.len() < 16 {
        if let Some((inherits, _)) = index(bases, &themes[i]) {
            for parent in inherits {
                if !themes.contains(&parent) {
                    themes.push(parent);
                }
            }
        }
        i += 1;
    }
    if !themes.iter().any(|t| t == "freedesktop") {
        themes.push("freedesktop".into());
    }
    let locale = locale.split(['.', '@']).next().unwrap_or_default();
    let mut locales = vec![locale.to_string()];
    if let Some((language, _)) = locale.split_once('_') {
        locales.push(language.to_string());
    }
    locales.extend(["C".to_string(), String::new()]);
    for theme in themes {
        if theme.contains(['/', '.']) {
            continue;
        }
        let dirs = index(bases, &theme).map(|i| i.1).unwrap_or_default();
        let mut wanted = name;
        loop {
            for dir in dirs.iter().map(String::as_str).chain([""]) {
                for locale in &locales {
                    for base in bases {
                        let file = base.join(&theme).join(dir).join(locale).join(wanted);
                        if file.with_extension("disabled").is_file() {
                            return None;
                        }
                        for extension in ["oga", "ogg", "wav"] {
                            let file = file.with_extension(extension);
                            if file.is_file() {
                                return Some(file);
                            }
                        }
                    }
                }
            }
            match wanted.rsplit_once('-') {
                Some((shorter, _)) => wanted = shorter,
                None => break,
            }
        }
    }
    None
}

/// Volume keys held down click at most this often.
pub const VOLUME_STEP: Duration = Duration::from_millis(150);

/// Decides what each event does; remembers the last sound for bursts.
#[derive(Debug, Default)]
pub struct Policy {
    last: Option<Instant>,
    last_volume: Option<Instant>,
}

impl Policy {
    pub fn decide(
        &mut self,
        event: Event,
        app: Option<&str>,
        scheme: &Scheme,
        context: Context,
        bases: &[PathBuf],
        now: Instant,
    ) -> Decision {
        let polite = context.do_not_disturb || context.fullscreen_game || context.recording;
        // Very low battery and alarms are heard even when effects are muted
        // for politeness, but not when the user muted them.
        if scheme.muted || (polite && !event.urgent()) {
            return Decision::Silent;
        }
        let choice = app
            .filter(|_| matches!(event, Event::Notification | Event::Message))
            .and_then(|a| scheme.apps.get(a))
            .or_else(|| scheme.events.get(event.id()));
        // A chosen file that has gone falls back to the default sound.
        let own = match choice {
            Some(Choice::None) => return Decision::Silent,
            Some(Choice::File(path)) => Some(path.clone()).filter(|p| p.is_file()),
            Some(Choice::Theme | Choice::Sound(_)) => None,
            None if event.on_by_default() => None,
            None => return Decision::Silent,
        };
        // The volume click answers a key, so it has a limit of its own and
        // neither waits for nor holds back other sounds.
        let (last, gap) = if event == Event::VolumeChange {
            (&mut self.last_volume, VOLUME_STEP)
        } else {
            (&mut self.last, BURST)
        };
        if !event.urgent() && last.is_some_and(|l| now.duration_since(l) < gap) {
            return Decision::Silent;
        }
        let locale = std::env::var("LANG").unwrap_or_default();
        let path = own.or_else(|| match choice {
            Some(Choice::Sound(name)) => exactly(bases, &scheme.theme, name, &locale),
            _ => None,
        });
        let Some(path) = path.or_else(|| find(bases, &scheme.theme, event.sound_name(), &locale))
        else {
            return Decision::Silent;
        };
        *last = Some(now);
        if scheme.flash {
            return Decision::Flash;
        }
        let mut volume = scheme.volume.min(100);
        if event == Event::Startup && context.night && scheme.startup_quiet_at_night {
            volume /= 3;
        }
        Decision::Play { path, volume }
    }
}

/// One sound Settings can offer for an event.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Variant {
    /// The theme name; store it as [`Choice::Sound`].
    pub id: String,
    pub name: String,
    pub file: PathBuf,
}

/// The theme's file of exactly this name: a missing extra must not fall back to
/// a more general sound, as the theme lookup would.
fn exactly(bases: &[PathBuf], theme: &str, name: &str, locale: &str) -> Option<PathBuf> {
    find(bases, theme, name, locale).filter(|p| p.file_stem().is_some_and(|s| s == name))
}

/// The event's own sound first, then its extras, as far as the theme has them.
pub fn variants(bases: &[PathBuf], theme: &str, event: Event) -> Vec<Variant> {
    std::iter::once((event.sound_name(), event.default_label()))
        .chain(event.extras().iter().copied())
        .filter_map(|(id, name)| {
            Some(Variant {
                id: id.into(),
                name: name.into(),
                file: exactly(bases, theme, id, "")?,
            })
        })
        .collect()
}

/// Decoded samples, interleaved, one or two channels.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub rate: u32,
    pub channels: u8,
    pub samples: Vec<f32>,
}

impl Sound {
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / f64::from(self.rate) / f64::from(self.channels)
    }

    /// The loudest sample, 1.0 being full scale.
    pub fn peak(&self) -> f32 {
        self.samples.iter().fold(0.0, |m, s| m.max(s.abs()))
    }
}

/// Read a WAV, OGG, FLAC or MP3 file, cut at [`LIMIT_SECONDS`].
pub fn decode(path: &Path) -> Result<Sound, String> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let damaged = |why: &str| format!("{name} cannot be played: {why}");
    let meta = std::fs::metadata(path).map_err(|e| damaged(&e.to_string()))?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(damaged("it is not a file of a sensible size"));
    }
    let file = File::open(path).map_err(|e| damaged(&e.to_string()))?;
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|_| damaged("unknown or damaged format"))?
        .format;
    let track = format
        .default_track()
        .ok_or_else(|| damaged("no sound in it"))?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|_| damaged("unsupported kind of sound"))?;
    let mut sound = Sound {
        rate: 0,
        channels: 0,
        samples: Vec::new(),
    };
    let mut limit = usize::MAX;
    while sound.samples.len() < limit {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Damage::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => return Err(damaged("the file is damaged")),
        };
        if packet.track_id() != id {
            continue;
        }
        let buffer = decoder
            .decode(&packet)
            .map_err(|_| damaged("the file is damaged"))?;
        let spec = *buffer.spec();
        let channels = spec.channels.count();
        if channels == 0 || spec.rate == 0 || spec.rate > 192_000 {
            return Err(damaged("unsupported kind of sound"));
        }
        if sound.rate == 0 {
            sound.rate = spec.rate;
            sound.channels = channels.min(2) as u8;
            limit = (u64::from(spec.rate) * LIMIT_SECONDS) as usize * usize::from(sound.channels);
        }
        let mut converted = SampleBuffer::<f32>::new(buffer.capacity() as u64, spec);
        converted.copy_interleaved_ref(buffer);
        for frame in converted.samples().chunks_exact(channels) {
            sound
                .samples
                .extend_from_slice(&frame[..usize::from(sound.channels)]);
        }
    }
    if sound.samples.is_empty() {
        return Err(damaged("there is no sound in it"));
    }
    sound.samples.truncate(limit);
    Ok(sound)
}

/// Play to the end on a connection to the sound server.
async fn play_on(
    pulse: &mut Pulse,
    sound: &Sound,
    volume: u8,
    output: Option<&str>,
    started: &mut Option<Instant>,
) -> std::io::Result<()> {
    let frame = 4 * usize::from(sound.channels);
    // Scale the samples: the stream's own volume would be remembered by the
    // session manager for all event sounds.
    let gain = f32::from(volume.min(100)) / 100.0;
    let gain = gain * gain * gain;
    let data: Vec<u8> = sound
        .samples
        .iter()
        .flat_map(|s| (s * gain).to_le_bytes())
        .collect();
    let mut props = pa::Props::new();
    props.set(pa::Prop::MediaRole, c"event");
    props.set(pa::Prop::MediaName, c"NexusOS sound");
    let params = pa::PlaybackStreamParams {
        sample_spec: pa::SampleSpec {
            format: pa::SampleFormat::Float32Le,
            channels: sound.channels,
            sample_rate: sound.rate,
        },
        channel_map: if sound.channels == 2 {
            pa::ChannelMap::stereo()
        } else {
            pa::ChannelMap::mono()
        },
        sink_name: output.and_then(|o| CString::new(o).ok()),
        buffer_attr: pa::stream::BufferAttr {
            max_length: u32::MAX,
            // A tenth of a second in the server, starting at once.
            target_length: (sound.rate / 10) * frame as u32,
            pre_buffering: 0,
            minimum_request_length: u32::MAX,
            ..Default::default()
        },
        props,
        ..Default::default()
    };
    let reply: pa::CreatePlaybackStreamReply =
        pulse.request(&Pa::CreatePlaybackStream(params)).await?;
    let mut wanted = reply.requested_bytes as usize;
    let mut sent = 0;
    loop {
        let n = wanted.min(data.len() - sent) / frame * frame;
        for chunk in data[sent..sent + n].chunks(16 * 1024 / frame * frame) {
            pulse.write(reply.channel, chunk)?;
            started.get_or_insert_with(Instant::now);
        }
        sent += n;
        if sent >= data.len() {
            break;
        }
        match pulse.next().await? {
            Incoming::Wanted { channel, bytes } if channel == reply.channel => {
                wanted = bytes as usize
            }
            _ => wanted = 0,
        }
    }
    pulse.act(&Pa::DrainPlaybackStream(reply.channel)).await?;
    pulse.act(&Pa::DeletePlaybackStream(reply.channel)).await
}

/// Why a sound did not play.
pub type Problem = String;

/// How a sound went: the time from the request until its first samples were
/// handed to the sound server.
pub type Played = Result<Duration, Problem>;

enum Order {
    Play {
        path: PathBuf,
        volume: u8,
        output: Option<String>,
        asked: Instant,
        done: async_channel::Sender<Played>,
    },
}

/// The player: a thread that connects when asked and lets go when quiet.
#[derive(Clone)]
pub struct Player(mpsc::Sender<Order>);

/// How long the connection is kept for the next sound.
const LINGER: Duration = Duration::from_secs(5);

impl Player {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel::<Order>();
        let spawned = std::thread::Builder::new()
            .name("nexus-sounds".into())
            .stack_size(512 * 1024)
            .spawn(move || run(rx));
        if let Err(e) = spawned {
            eprintln!("nexus-system: cannot start the sound thread: {e}");
        }
        Self(tx)
    }

    /// Never blocks. The receiver gets one result when the sound has ended.
    pub fn play(
        &self,
        path: PathBuf,
        volume: u8,
        output: Option<String>,
    ) -> async_channel::Receiver<Played> {
        let (done, result) = async_channel::bounded(1);
        let asked = Instant::now();
        let _ = self.0.send(Order::Play {
            path,
            volume,
            output,
            asked,
            done,
        });
        result
    }
}

fn run(orders: mpsc::Receiver<Order>) {
    let mut pulse: Option<Pulse> = None;
    let mut cache: HashMap<PathBuf, (std::time::SystemTime, Arc<Sound>)> = HashMap::new();
    let mut queued = std::collections::VecDeque::new();
    loop {
        let order = if let Some(order) = queued.pop_front() {
            order
        } else if pulse.is_some() {
            match orders.recv_timeout(LINGER) {
                Ok(order) => order,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    pulse = None;
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match orders.recv() {
                Ok(order) => order,
                Err(_) => return,
            }
        };
        queued.extend(orders.try_iter());
        let Order::Play {
            path,
            volume,
            output,
            asked,
            done,
        } = order;
        // A newer request for the same sound replaces one still waiting.
        if queued.iter().any(|Order::Play { path: p, .. }| *p == path) {
            let _ = done.try_send(Ok(asked.elapsed()));
            continue;
        }
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let cached = cache
            .get(&path)
            .filter(|c| Some(c.0) == modified)
            .map(|c| c.1.clone());
        let sound = match cached {
            Some(sound) => Ok(sound),
            None => decode(&path).map(Arc::new),
        };
        let mut started = None;
        let result = sound.and_then(|sound| {
            // Only short sounds are worth keeping.
            if let Some(modified) = modified
                && sound.samples.len() < 200_000
                && cache.len() < 32
            {
                cache.insert(path.clone(), (modified, sound.clone()));
            }
            async_io::block_on(async {
                // A kept connection may have died with the server: try twice.
                for attempt in 0..2 {
                    if pulse.is_none() {
                        pulse = Some(
                            Pulse::connect("NexusOS sounds")
                                .await
                                .map_err(|e| format!("no sound server: {e}"))?,
                        );
                    }
                    let Some(connection) = pulse.as_mut() else {
                        break;
                    };
                    match play_on(connection, &sound, volume, output.as_deref(), &mut started).await
                    {
                        Ok(()) => return Ok(()),
                        Err(e) => {
                            pulse = None;
                            if attempt == 1 {
                                return Err(e.to_string());
                            }
                        }
                    }
                }
                Ok(())
            })
        });
        let latency = started.unwrap_or_else(Instant::now).duration_since(asked);
        let _ = done.try_send(result.map(|()| latency));
    }
}

/// `$XDG_CONFIG_HOME/nexus/sounds.toml`: the chosen scheme.
pub fn scheme_path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))
        .map(|p| p.join("nexus/sounds.toml"))
}

fn context_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("nexus/sound-context.toml"))
}

/// The shell's Do not disturb and the like, for every program that plays.
pub fn set_context(context: Context) -> std::io::Result<()> {
    let text = toml::to_string(&context).map_err(std::io::Error::other)?;
    match context_path() {
        Some(path) => crate::save(&path, &text),
        None => Ok(()),
    }
}

pub fn context() -> Context {
    context_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn scheme() -> Scheme {
    scheme_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| Scheme::parse(&t).ok())
        .unwrap_or_default()
}

pub fn save_scheme(scheme: &Scheme) -> std::io::Result<()> {
    match scheme_path() {
        Some(path) => crate::save(&path, &scheme.to_text()),
        None => Ok(()),
    }
}

/// What [`Effects::play`] did.
#[derive(Debug)]
pub enum Outcome {
    /// Playing this file; the receiver reports when it has ended.
    Playing(PathBuf, async_channel::Receiver<Played>),
    Flash,
    Silent,
}

/// The one call other programs need: `Effects::start().play(Event::TrashMove)`.
/// It reads the chosen scheme and the shell's context, applies the rules and
/// plays. Cheap to clone; its thread only sleeps when there is nothing to play.
/// A program that exits at once should wait on the receiver first.
#[derive(Clone)]
pub struct Effects {
    player: Player,
    policy: Arc<std::sync::Mutex<Policy>>,
    bases: Arc<Vec<PathBuf>>,
}

impl Effects {
    pub fn start() -> Self {
        let mut bases = theme_dirs();
        // For tests and running from the source tree.
        if let Some(dir) = std::env::var_os("NEXUS_SOUNDS") {
            bases.insert(0, dir.into());
        }
        Self {
            player: Player::start(),
            policy: Default::default(),
            bases: Arc::new(bases),
        }
    }

    /// What Settings can offer for this event, its default first.
    pub fn variants(&self, event: Event) -> Vec<Variant> {
        variants(&self.bases, &scheme().theme, event)
    }

    /// What is chosen for this event now.
    pub fn chosen(&self, event: Event) -> Choice {
        let fallback = if event.on_by_default() {
            Choice::Theme
        } else {
            Choice::None
        };
        scheme().events.get(event.id()).cloned().unwrap_or(fallback)
    }

    /// Keep a variant ([`Choice::Sound`]), an own file or silence in the user's
    /// scheme. Every program reads it at its next sound.
    pub fn choose(&self, event: Event, choice: Choice) -> std::io::Result<()> {
        let mut scheme = scheme();
        let choice = match choice {
            Choice::Sound(id) if id == event.sound_name() => Choice::Theme,
            other => other,
        };
        scheme.events.insert(event.id().into(), choice);
        save_scheme(&scheme)
    }

    /// Let the user hear a variant, whatever is chosen or muted: they asked.
    pub fn preview(&self, event: Event, id: &str) -> Option<async_channel::Receiver<Played>> {
        let variant = self.variants(event).into_iter().find(|v| v.id == id)?;
        let scheme = scheme();
        Some(
            self.player
                .play(variant.file, scheme.volume.min(100), scheme.output),
        )
    }

    pub fn play(&self, event: Event) -> Outcome {
        self.cue(&event.into(), None)
    }

    /// A notification from the app with this desktop entry.
    pub fn notify(&self, app: &str) -> Outcome {
        self.cue(&Event::Notification.into(), Some(app))
    }

    pub fn cue(&self, cue: &Cue, app: Option<&str>) -> Outcome {
        let scheme = scheme();
        let decision = self
            .policy
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .decide(
                cue.event,
                app,
                &scheme,
                context(),
                &self.bases,
                Instant::now(),
            );
        match decision {
            Decision::Play { path, volume } => {
                // The volume click belongs on the output that changed.
                let output = cue.output.clone().or(scheme.output);
                let done = self.player.play(path.clone(), volume, output);
                Outcome::Playing(path, done)
            }
            Decision::Flash => Outcome::Flash,
            Decision::Silent => Outcome::Silent,
        }
    }
}

/// A sound a system event asks for.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cue {
    pub event: Event,
    pub output: Option<String>,
}

impl From<Event> for Cue {
    fn from(event: Event) -> Self {
        Self {
            event,
            output: None,
        }
    }
}

/// Turns what the services report into cues.
#[derive(Debug, Default)]
pub struct Triggers {
    /// A connection was lost, so the next one is "back".
    network_lost: bool,
}

impl Triggers {
    pub fn power(&mut self, event: &power::Event) -> Option<Cue> {
        match event {
            power::Event::ChargerIn => Some(Event::ChargerIn.into()),
            power::Event::ChargerOut => Some(Event::ChargerOut.into()),
            power::Event::Warning {
                level: power::Warning::Low,
                ..
            } => Some(Event::BatteryLow.into()),
            power::Event::Warning { .. } => Some(Event::BatteryCritical.into()),
            _ => None,
        }
    }

    pub fn audio(&mut self, event: &audio::Event) -> Option<Cue> {
        match event {
            audio::Event::Stepped { output, .. } => Some(Cue {
                event: Event::VolumeChange,
                output: Some(output.clone()),
            }),
            _ => None,
        }
    }

    pub fn bluetooth(&mut self, event: &bluetooth::Event) -> Option<Cue> {
        matches!(event, bluetooth::Event::Connected { .. }).then(|| Event::DeviceAdded.into())
    }

    pub fn network(&mut self, update: &Update<network::State, network::Event>) -> Option<Cue> {
        match update {
            Update::Event(network::Event::Lost { .. }) if !self.network_lost => {
                self.network_lost = true;
                Some(Event::NetworkLost.into())
            }
            Update::State(state) if self.network_lost => {
                let up = |l: network::Link| l == network::Link::Connected;
                let back = up(state.wifi_link)
                    || state.wired.iter().chain(&state.tethers).any(|d| up(d.link));
                back.then(|| {
                    self.network_lost = false;
                    Event::NetworkBack.into()
                })
            }
            _ => None,
        }
    }
}

/// A kernel event for a whole USB device plugged in or out. Its interfaces
/// send events of their own, which are not counted.
pub fn device_cue(datagram: &[u8]) -> Option<Cue> {
    let has = |field: &str| datagram.split(|b| *b == 0).any(|f| f == field.as_bytes());
    if !has("SUBSYSTEM=usb") || !has("DEVTYPE=usb_device") {
        None
    } else if has("ACTION=add") {
        Some(Event::DeviceAdded.into())
    } else {
        has("ACTION=remove").then(|| Event::DeviceRemoved.into())
    }
}

/// Play what `next` asks for on a thread that sleeps until then.
fn follow_one<T: 'static>(
    name: &str,
    effects: &Effects,
    heard: impl Fn(&Cue, Outcome) + Send + 'static,
    mut next: impl FnMut() -> Option<T> + Send + 'static,
    mut cue: impl FnMut(&T) -> Option<Cue> + Send + 'static,
) {
    let effects = effects.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("nexus-cue-{name}"))
        .stack_size(128 * 1024)
        .spawn(move || {
            while let Some(item) = next() {
                if let Some(cue) = cue(&item) {
                    heard(&cue, effects.cue(&cue, None));
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("nexus-system: cannot follow {name}: {e}");
    }
}

/// The streams of the services whose events make sounds.
#[derive(Default)]
pub struct Sources {
    pub power: Option<async_channel::Receiver<Update<power::State, power::Event>>>,
    pub audio: Option<async_channel::Receiver<Update<audio::State, audio::Event>>>,
    pub bluetooth: Option<async_channel::Receiver<Update<bluetooth::State, bluetooth::Event>>>,
    pub network: Option<async_channel::Receiver<Update<network::State, network::Event>>>,
}

/// Play the sounds of device, power, volume, Bluetooth and network events. Run
/// it once, in the shell. `heard` is told every cue, for the screen flash.
pub fn follow(
    effects: &Effects,
    sources: Sources,
    heard: impl Fn(&Cue, Outcome) + Clone + Send + 'static,
) {
    let mut triggers = Triggers::default();
    if let Some(rx) = sources.power {
        let cue = move |u: &Update<_, _>| match u {
            Update::Event(e) => triggers.power(e),
            Update::State(_) => None,
        };
        follow_one(
            "power",
            effects,
            heard.clone(),
            move || rx.recv_blocking().ok(),
            cue,
        );
    }
    if let Some(rx) = sources.audio {
        let mut triggers = Triggers::default();
        let cue = move |u: &Update<_, _>| match u {
            Update::Event(e) => triggers.audio(e),
            Update::State(_) => None,
        };
        follow_one(
            "audio",
            effects,
            heard.clone(),
            move || rx.recv_blocking().ok(),
            cue,
        );
    }
    if let Some(rx) = sources.bluetooth {
        let mut triggers = Triggers::default();
        let cue = move |u: &Update<_, _>| match u {
            Update::Event(e) => triggers.bluetooth(e),
            Update::State(_) => None,
        };
        follow_one(
            "bluetooth",
            effects,
            heard.clone(),
            move || rx.recv_blocking().ok(),
            cue,
        );
    }
    if let Some(rx) = sources.network {
        let mut triggers = Triggers::default();
        let cue = move |u: &Update<_, _>| triggers.network(u);
        follow_one(
            "network",
            effects,
            heard.clone(),
            move || rx.recv_blocking().ok(),
            cue,
        );
    }
    match netlink::socket(netlink::NETLINK_UEVENT, 1, false) {
        Ok(socket) => {
            let mut buffer = vec![0; 8192];
            let next = move || loop {
                match netlink::receive(&socket, &mut buffer) {
                    Ok(n) => break Some(buffer[..n].to_vec()),
                    Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => {}
                    Err(_) => break None,
                }
            };
            follow_one("devices", effects, heard, next, |data: &Vec<u8>| {
                device_cue(data)
            });
        }
        Err(e) => eprintln!("nexus-system: no device events: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets() -> Vec<PathBuf> {
        vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/sounds")]
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nexus-sound-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wav(seconds: u32) -> Vec<u8> {
        let data = vec![0u8; 8000 * 2 * seconds as usize];
        let mut out = b"RIFF".to_vec();
        out.extend((36 + data.len() as u32).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(8000u32.to_le_bytes());
        out.extend(16000u32.to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    #[test]
    fn every_event_on_by_default_has_a_good_sound() {
        let mut policy = Policy::default();
        let mut now = Instant::now();
        for event in Event::ALL {
            now += BURST;
            let decision = policy.decide(
                *event,
                None,
                &Scheme::default(),
                Context::default(),
                &assets(),
                now,
            );
            let Decision::Play { path, .. } = decision else {
                assert!(!event.on_by_default(), "{} has no sound", event.id());
                continue;
            };
            let sound = decode(&path).unwrap();
            // The start-up sound is a short piece of music; the rest are effects.
            let longest = if *event == Event::Startup { 5.0 } else { 3.0 };
            assert!(sound.seconds() <= longest, "{}", path.display());
            assert!(sound.peak() > 0.05, "{} is silent", path.display());
            assert!(
                sound.peak() < 0.8,
                "{} could clip: {}",
                path.display(),
                sound.peak()
            );
            let size = std::fs::metadata(&path).unwrap().len();
            assert!(size < 200_000, "{} is {size} bytes", path.display());
        }
    }

    #[test]
    fn long_files_are_cut_and_damaged_ones_refused() {
        let dir = scratch("decode");
        std::fs::write(dir.join("long.wav"), wav(12)).unwrap();
        assert!((decode(&dir.join("long.wav")).unwrap().seconds() - 10.0).abs() < 0.001);
        std::fs::write(dir.join("bad.ogg"), b"OggS not really").unwrap();
        let message = decode(&dir.join("bad.ogg")).unwrap_err();
        assert!(message.contains("bad.ogg cannot be played"), "{message}");
        assert!(decode(Path::new("/dev/zero")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn lookup_follows_the_specification() {
        let dir = scratch("theme");
        let write = |p: &str, t: &str| {
            let p = dir.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        write(
            "child/index.theme",
            "[Sound Theme]\nName=c\nInherits=parent\nDirectories=stereo\n",
        );
        write(
            "parent/index.theme",
            "[Sound Theme]\nName=p\nDirectories=stereo\n",
        );
        write("parent/stereo/dialog-error.oga", "x");
        write("parent/stereo/dialog.wav", "x");
        write("child/stereo/bell.disabled", "");
        write("freedesktop/stereo.ignored", "");
        write("freedesktop/message.ogg", "x");
        write("parent/stereo/bell.wav", "x");
        let bases = vec![dir.clone()];
        let find = |name| {
            find(&bases, "child", name, "en_IN.UTF-8")
                .map(|p| p.strip_prefix(&dir).unwrap().to_path_buf())
        };
        assert_eq!(
            find("dialog-error").unwrap().to_str(),
            Some("parent/stereo/dialog-error.oga")
        );
        assert_eq!(
            find("dialog-question").unwrap().to_str(),
            Some("parent/stereo/dialog.wav")
        );
        assert_eq!(
            find("message-new-instant").unwrap().to_str(),
            Some("freedesktop/message.ogg")
        );
        assert_eq!(find("bell"), None, "switched off");
        assert_eq!(find("../x"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn polite_and_one_sound_for_a_burst() {
        let scheme = Scheme::default();
        let mut policy = Policy::default();
        let now = Instant::now();
        let mut decide =
            |event, context, at| policy.decide(event, None, &scheme, context, &assets(), at);
        let quiet = Context {
            do_not_disturb: true,
            ..Context::default()
        };
        assert_eq!(decide(Event::Notification, quiet, now), Decision::Silent);
        assert!(matches!(
            decide(Event::Alarm, quiet, now),
            Decision::Play { .. }
        ));
        let normal = Context::default();
        let later = now + Duration::from_secs(2);
        assert!(matches!(
            decide(Event::Notification, normal, later),
            Decision::Play { .. }
        ));
        for i in 1..20 {
            assert_eq!(
                decide(
                    Event::Notification,
                    normal,
                    later + Duration::from_millis(i)
                ),
                Decision::Silent
            );
        }
        assert!(matches!(
            decide(Event::BatteryCritical, quiet, later),
            Decision::Play { .. }
        ));
        assert_eq!(
            decide(Event::WindowOpen, normal, later + BURST),
            Decision::Silent,
            "off at first"
        );
    }

    #[test]
    fn volume_keys_held_click_at_a_limited_rate() {
        let scheme = Scheme::default();
        let mut policy = Policy::default();
        let start = Instant::now();
        // A key repeating every 30 ms for 900 ms.
        let played = (0..30)
            .filter(|i| {
                let at = start + Duration::from_millis(30 * i);
                policy.decide(
                    Event::VolumeChange,
                    None,
                    &scheme,
                    Context::default(),
                    &assets(),
                    at,
                ) != Decision::Silent
            })
            .count();
        assert_eq!(played, 6);
        // It does not hold back another sound.
        let now = start + Duration::from_millis(900);
        let other = policy.decide(
            Event::DeviceAdded,
            None,
            &scheme,
            Context::default(),
            &assets(),
            now,
        );
        assert_ne!(other, Decision::Silent);
    }

    #[test]
    fn one_cue_for_each_usb_device_not_each_interface() {
        let event = |action: &str, devtype: &str| {
            format!("{action}@/devices/u\0ACTION={action}\0SUBSYSTEM=usb\0DEVTYPE={devtype}\0")
        };
        // A stick: the device, then its interface.
        let cues: Vec<Cue> = [
            event("add", "usb_device"),
            event("add", "usb_interface"),
            event("bind", "usb_device"),
        ]
        .iter()
        .filter_map(|d| device_cue(d.as_bytes()))
        .collect();
        assert_eq!(cues, [Cue::from(Event::DeviceAdded)]);
        assert_eq!(
            device_cue(event("remove", "usb_device").as_bytes()),
            Some(Event::DeviceRemoved.into())
        );
        assert_eq!(device_cue(b"add@/x\0ACTION=add\0SUBSYSTEM=block\0"), None);
    }

    #[test]
    fn network_back_only_after_a_loss() {
        let connected = || {
            Update::State(Arc::new(network::State {
                wifi_link: network::Link::Connected,
                ..Default::default()
            }))
        };
        let lost = Update::Event(network::Event::Lost {
            device: "wlan0".into(),
        });
        let mut t = Triggers::default();
        assert_eq!(t.network(&connected()), None, "not at login");
        assert_eq!(t.network(&lost), Some(Event::NetworkLost.into()));
        assert_eq!(t.network(&lost), None);
        assert_eq!(t.network(&connected()), Some(Event::NetworkBack.into()));
        assert_eq!(t.network(&connected()), None);
    }

    #[test]
    fn extra_sounds_can_be_listed_and_chosen() {
        let list = variants(&assets(), "nexusos", Event::Screenshot);
        let names: Vec<&str> = list.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(
            names,
            ["Click and bright note", "Camera", "Paper snip", "Wood tap"]
        );
        for variant in &list {
            let sound = decode(&variant.file).unwrap();
            assert!(sound.seconds() < 0.5 && sound.peak() < 0.4 && sound.peak() > 0.3);
        }
        let mut scheme = Scheme::default();
        let choice = Choice::Sound("screen-capture-tap".into());
        scheme.events.insert("screenshot".into(), choice);
        assert_eq!(Scheme::parse(&scheme.to_text()).unwrap(), scheme);
        let decision = Policy::default().decide(
            Event::Screenshot,
            None,
            &scheme,
            Context::default(),
            &assets(),
            Instant::now(),
        );
        assert!(
            matches!(decision, Decision::Play { path, .. } if path.ends_with("screen-capture-tap.wav"))
        );
    }

    #[test]
    fn every_start_up_sound_can_be_chosen_and_a_missing_one_falls_back() {
        let list = variants(&assets(), "nexusos", Event::Startup);
        let names: Vec<&str> = list.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Dawn",
                "Ring",
                "Drop",
                "Veena",
                "Tap",
                "Sunrise",
                "Sparkle",
                "Ring in glass"
            ]
        );
        assert_eq!(list[0].id, "system-ready");
        let played = |choice: Choice| {
            let mut scheme = Scheme::default();
            scheme.events.insert("startup".into(), choice);
            let scheme = Scheme::parse(&scheme.to_text()).unwrap();
            let context = Context::default();
            let now = Instant::now();
            match Policy::default().decide(Event::Startup, None, &scheme, context, &assets(), now) {
                Decision::Play { path, .. } => Some(path),
                _ => None,
            }
        };
        for variant in &list {
            assert_eq!(
                played(Choice::Sound(variant.id.clone())),
                Some(variant.file.clone())
            );
            let sound = decode(&variant.file).unwrap();
            assert_eq!((sound.rate, sound.channels), (48000, 2));
            let (long, peak) = (sound.seconds(), sound.peak());
            assert!(
                long > 1.0 && long < 5.0 && peak > 0.3 && peak < 0.7,
                "{}: {long} {peak}",
                variant.id
            );
        }
        let dawn = Some(list[0].file.clone());
        assert_eq!(played(Choice::Sound("startup-gone".into())), dawn);
        assert_eq!(played(Choice::File("/nowhere/mine.ogg".into())), dawn);
        assert_eq!(played(Choice::None), None);
    }

    #[test]
    fn choices_flash_and_the_night() {
        // Any file that exists serves as the app's own sound.
        let own = assets()[0].join("nexusos/stereo/window-new.wav");
        let mut scheme = Scheme::default();
        scheme.events.insert("error".into(), Choice::None);
        scheme.apps.insert("mail".into(), Choice::File(own.clone()));
        let now = Instant::now();
        let decide = |event, app, scheme: &Scheme, context| {
            Policy::default().decide(event, app, scheme, context, &assets(), now)
        };
        let normal = Context::default();
        assert_eq!(
            decide(Event::Error, None, &scheme, normal),
            Decision::Silent
        );
        assert_eq!(
            decide(Event::Notification, Some("mail"), &scheme, normal),
            Decision::Play {
                path: own,
                volume: 80
            }
        );
        let night = Context {
            night: true,
            ..normal
        };
        assert!(matches!(
            decide(Event::Startup, None, &scheme, night),
            Decision::Play { volume: 26, .. }
        ));
        let text = scheme.to_text();
        assert_eq!(Scheme::parse(&text).unwrap(), scheme);
        assert!(Scheme::parse("volume = \"loud\"").is_err());
        scheme.flash = true;
        assert_eq!(
            decide(Event::Warning, None, &scheme, normal),
            Decision::Flash
        );
    }
}
