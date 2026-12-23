//! The system services behind quick settings and the status icons: one stream
//! of their updates, one place for the latest snapshots, and their commands.
//! Each service sleeps until something happens.

use iced::{
    futures::{Stream, StreamExt, stream::select_all},
    widget::image,
};
use nexus_system::{
    Handle, Secret, Update, audio, bluetooth, hotspot, media, network, power, sounds,
};
use std::{io::Write, os::unix::fs::OpenOptionsExt, sync::Arc, sync::OnceLock};

pub struct Services {
    pub network: Handle<network::State, network::Command, network::Event>,
    pub hotspot: Handle<hotspot::State, hotspot::Command, hotspot::Event>,
    pub bluetooth: Handle<bluetooth::State, bluetooth::Command, bluetooth::Event>,
    pub audio: Handle<audio::State, audio::Command, audio::Event>,
    pub media: Handle<media::State, media::Command, media::Event>,
    pub power: Handle<power::State, power::Command, power::Event>,
}

/// Started at the first use.
pub fn services() -> &'static Services {
    static SERVICES: OnceLock<Services> = OnceLock::new();
    SERVICES.get_or_init(|| Services {
        network: network::start(),
        hotspot: hotspot::start(),
        bluetooth: bluetooth::start(),
        audio: audio::start(),
        media: media::start(),
        power: power::start(),
    })
}

/// The one player of event sounds, following the services.
pub fn effects() -> &'static sounds::Effects {
    static EFFECTS: OnceLock<sounds::Effects> = OnceLock::new();
    EFFECTS.get_or_init(sounds::Effects::start)
}

pub fn follow_sounds() {
    let s = services();
    sounds::follow(
        effects(),
        sounds::Sources {
            power: Some(s.power.updates()),
            audio: Some(s.audio.updates()),
            bluetooth: Some(s.bluetooth.updates()),
            network: Some(s.network.updates()),
        },
        |_, outcome| {
            if matches!(outcome, sounds::Outcome::Flash) {
                crate::ext::send(crate::ext::Ext::Flash);
            }
        },
    );
}

#[derive(Debug, Clone)]
pub enum Msg {
    Network(Update<network::State, network::Event>),
    Hotspot(Update<hotspot::State, hotspot::Event>),
    Bluetooth(Update<bluetooth::State, bluetooth::Event>),
    Audio(Update<audio::State, audio::Event>),
    Media(Update<media::State, media::Event>),
    Power(Update<power::State, power::Event>),
}

pub fn stream() -> impl Stream<Item = Msg> {
    let s = services();
    select_all([
        s.network.updates().map(Msg::Network).boxed(),
        s.hotspot.updates().map(Msg::Hotspot).boxed(),
        s.bluetooth.updates().map(Msg::Bluetooth).boxed(),
        s.audio.updates().map(Msg::Audio).boxed(),
        s.media.updates().map(Msg::Media).boxed(),
        s.power.updates().map(Msg::Power).boxed(),
    ])
}

/// Something for a service to do.
#[derive(Debug, Clone)]
pub enum Cmd {
    Network(network::Command),
    Hotspot(hotspot::Command),
    Bluetooth(bluetooth::Command),
    Audio(audio::Command),
    Media(media::Command),
    Power(power::Command),
}

pub fn send(command: Cmd) {
    let s = services();
    match command {
        Cmd::Network(c) => s.network.send(c),
        Cmd::Hotspot(c) => s.hotspot.send(c),
        Cmd::Bluetooth(c) => s.bluetooth.send(c),
        Cmd::Audio(c) => s.audio.send(c),
        Cmd::Media(c) => s.media.send(c),
        Cmd::Power(c) => s.power.send(c),
    }
}

/// A Bluetooth pairing question waiting for an answer.
#[derive(Debug, Clone)]
pub struct Prompt {
    pub id: u64,
    pub address: String,
    pub question: bluetooth::Question,
}

/// The latest of everything, and what went wrong last.
#[derive(Default)]
pub struct Sys {
    pub network: Arc<network::State>,
    pub hotspot: Arc<hotspot::State>,
    pub bluetooth: Arc<bluetooth::State>,
    pub audio: Arc<audio::State>,
    pub media: Arc<media::State>,
    pub power: Arc<power::State>,
    /// (network name, why it did not connect).
    pub wifi_failure: Option<(String, network::Failure)>,
    pub hotspot_note: Option<String>,
    pub bluetooth_note: Option<String>,
    pub prompt: Option<Prompt>,
    /// The playing song's cover, decoded once, by the address of its bytes.
    pub cover: Option<(usize, image::Handle)>,
    /// Where the brightness keys are taking it, until the service says so.
    pub brightness_goal: Option<u8>,
    pub hotspot_settings: Option<hotspot::Settings>,
}

impl Sys {
    /// Take in one message. Returns the events the shell acts on itself.
    pub fn take(&mut self, msg: Msg) -> Option<Msg> {
        match msg {
            Msg::Network(Update::State(s)) => {
                if let Some((name, _)) = &self.wifi_failure
                    && s.networks
                        .iter()
                        .any(|n| n.ssid == *name && n.link == network::Link::Connected)
                {
                    self.wifi_failure = None;
                }
                self.network = s;
            }
            Msg::Network(Update::Event(e)) => match e {
                network::Event::ConnectFailed { name, failure } => {
                    self.wifi_failure = Some((name, failure));
                }
                network::Event::Connected { name }
                    if self.wifi_failure.as_ref().is_some_and(|f| f.0 == name) =>
                {
                    self.wifi_failure = None;
                }
                _ => {}
            },
            Msg::Hotspot(Update::State(s)) => {
                if s.on {
                    self.hotspot_note = None;
                }
                self.hotspot = s;
            }
            Msg::Hotspot(Update::Event(e)) => {
                self.hotspot_note = Some(match e {
                    hotspot::Event::Refused {
                        reason,
                        alternatives,
                    } => std::iter::once(reason)
                        .chain(alternatives)
                        .collect::<Vec<_>>()
                        .join(". "),
                    hotspot::Event::Failed { message } => message,
                    hotspot::Event::Moved { channel } => {
                        format!("Moved to channel {channel} with the network")
                    }
                    hotspot::Event::LimitReached => "The data limit was reached".into(),
                    hotspot::Event::AutoOff => "Turned off: nobody was joined".into(),
                });
            }
            Msg::Bluetooth(Update::State(s)) => self.bluetooth = s,
            Msg::Bluetooth(Update::Event(e)) => match e {
                bluetooth::Event::Prompt {
                    id,
                    address,
                    question,
                } => {
                    self.prompt = Some(Prompt {
                        id,
                        address,
                        question,
                    });
                    return Some(Msg::Bluetooth(Update::Event(bluetooth::Event::Prompt {
                        id,
                        address: String::new(),
                        question: bluetooth::Question::Authorize,
                    })));
                }
                bluetooth::Event::PromptGone => self.prompt = None,
                bluetooth::Event::Paired { .. } => {
                    self.prompt = None;
                    self.bluetooth_note = None;
                }
                bluetooth::Event::Failed { message, .. } => self.bluetooth_note = Some(message),
                bluetooth::Event::Connected { .. } => self.bluetooth_note = None,
            },
            Msg::Audio(Update::State(s)) => self.audio = s,
            Msg::Audio(Update::Event(_)) => {}
            Msg::Media(Update::State(s)) => {
                self.media = s;
                self.decode_cover();
            }
            Msg::Media(Update::Event(media::Event::Failed { message })) => {
                eprintln!("nexus-shell: media: {message}");
            }
            Msg::Power(Update::State(s)) => {
                self.brightness_goal = None;
                self.power = s;
            }
            Msg::Power(Update::Event(e)) => return Some(Msg::Power(Update::Event(e))),
        }
        None
    }

    fn decode_cover(&mut self) {
        let Some(cover) = self.media.active_player().and_then(|p| p.cover.as_ref()) else {
            self.cover = None;
            return;
        };
        let key = Arc::as_ptr(&cover.0) as usize;
        if self.cover.as_ref().is_some_and(|c| c.0 == key) {
            return;
        }
        // Small: only the card shows it.
        self.cover = ::image::load_from_memory(&cover.0).ok().map(|picture| {
            let small = picture.thumbnail(128, 128).into_rgba8();
            let (w, h) = small.dimensions();
            (key, image::Handle::from_rgba(w, h, small.into_raw()))
        });
    }

    /// The output device volume keys and the slider act on.
    pub fn speaker(&self) -> Option<&audio::Device> {
        self.audio.outputs.iter().find(|d| d.default)
    }

    pub fn microphone(&self) -> Option<&audio::Device> {
        self.audio.inputs.iter().find(|d| d.default)
    }

    pub fn airplane(&self) -> bool {
        if self.network.available {
            self.network.radios_off && !self.bluetooth.powered
        } else {
            self.bluetooth.available && !self.bluetooth.powered
        }
    }

    /// What the hotspot would be turned on with.
    pub fn hotspot_settings(&mut self) -> hotspot::Settings {
        self.hotspot_settings
            .get_or_insert_with(load_hotspot)
            .clone()
    }
}

fn hotspot_file() -> Option<std::path::PathBuf> {
    Some(nexus_system::state_dir()?.join("hotspot-name.json"))
}

/// A password that is easy to type on a phone: no look-alike characters.
fn random_password() -> String {
    const LETTERS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut bytes = [0u8; 12];
    let read = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes));
    if read.is_err() {
        // Without randomness there is no password; the user must type one.
        return String::new();
    }
    bytes
        .iter()
        .map(|b| char::from(LETTERS[usize::from(*b) % LETTERS.len()]))
        .collect()
}

fn load_hotspot() -> hotspot::Settings {
    let saved = hotspot_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok());
    saved.unwrap_or_else(|| {
        let host = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
        let host: String = host.trim().chars().take(20).collect();
        let settings = hotspot::Settings {
            ssid: if host.is_empty() {
                "NexusOS".into()
            } else {
                format!("{host} hotspot")
            },
            password: Secret(random_password()),
            protection: Default::default(),
            upstream: None,
            allow_local: false,
            limit_mb: None,
            auto_off_minutes: None,
        };
        save_hotspot(&settings);
        settings
    })
}

/// Kept for this user only: it holds the password.
pub fn save_hotspot(settings: &hotspot::Settings) {
    let Some(path) = hotspot_file() else { return };
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(serde_json::to_string(settings)?.as_bytes())?;
        std::fs::rename(tmp, &path)
    };
    if let Err(err) = write() {
        eprintln!("nexus-shell: cannot remember the hotspot: {err}");
    }
}
