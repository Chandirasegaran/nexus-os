//! The system services behind quick settings and the status icons: one stream
//! of their updates, one place for the latest snapshots, and their commands.
//! Each service sleeps until something happens.

use iced::{
    futures::{Stream, StreamExt, stream::select_all},
    widget::image,
};
use nexus_system::{
    Handle, Secret, Update, audio,
    battery_adv::Level,
    bluetooth, hotspot, media, network,
    power::{self, Charge},
    privacy, sounds,
};
use nexus_ui::status::Cell;
use std::{
    collections::HashMap, io::Write, os::unix::fs::OpenOptionsExt, sync::Arc, sync::OnceLock,
};

pub struct Services {
    pub network: Handle<network::State, network::Command, network::Event>,
    pub hotspot: Handle<hotspot::State, hotspot::Command, hotspot::Event>,
    pub bluetooth: Handle<bluetooth::State, bluetooth::Command, bluetooth::Event>,
    pub audio: Handle<audio::State, audio::Command, audio::Event>,
    pub media: Handle<media::State, media::Command, media::Event>,
    pub power: Handle<power::State, power::Command, power::Event>,
    pub privacy: Handle<privacy::State, privacy::Command, privacy::Event>,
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
        privacy: privacy::start(),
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
    Privacy(Update<privacy::State, privacy::Event>),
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
        s.privacy.updates().map(Msg::Privacy).boxed(),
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
    Privacy(privacy::Command),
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
        Cmd::Privacy(c) => s.privacy.send(c),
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
    pub privacy: Arc<privacy::State>,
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
    /// Outside monitors on their way to a value.
    monitor_goals: HashMap<u32, u8>,
    /// Sound devices whose low battery was told, and at which of the two levels.
    told_low: HashMap<String, u8>,
}

/// The headphones, earbuds or speaker that the top bar shows.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundDevice {
    pub name: String,
    pub kind: bluetooth::Kind,
    /// `None` when the device does not say: never a guess.
    pub level: Option<Level>,
    pub bluetooth: bool,
}

/// One screen whose brightness can be changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    /// `None` is the built-in one; otherwise ddcutil's number.
    pub display: Option<u32>,
    pub name: String,
    pub percent: u8,
    /// The connector, when known.
    pub output: Option<String>,
}

/// A laptop's own panel.
pub fn internal(output: &str) -> bool {
    ["eDP", "LVDS", "DSI"].iter().any(|p| output.starts_with(p))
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
            Msg::Audio(Update::State(s)) => {
                self.audio = s;
                self.mute_switched_off();
            }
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
                self.monitor_goals.retain(|display, goal| {
                    s.external
                        .iter()
                        .any(|m| m.display == *display && m.percent != Some(*goal))
                });
                self.power = s;
            }
            Msg::Power(Update::Event(e)) => return Some(Msg::Power(Update::Event(e))),
            Msg::Privacy(Update::State(s)) => {
                let back = self.privacy.microphone_off && !s.microphone_off;
                self.privacy = s;
                self.mute_switched_off();
                if back && let Some(mic) = self.microphone() {
                    send(Cmd::Audio(audio::Command::SetMute {
                        target: audio::Target::Input(mic.name.clone()),
                        muted: false,
                    }));
                }
            }
            Msg::Privacy(Update::Event(e)) => return Some(Msg::Privacy(Update::Event(e))),
        }
        None
    }

    /// With microphone access off, every input of the sound server is muted
    /// too: a Bluetooth headset's is no device the helper can take away.
    fn mute_switched_off(&self) {
        if !self.privacy.microphone_off {
            return;
        }
        for input in self.audio.inputs.iter().filter(|d| !d.muted) {
            send(Cmd::Audio(audio::Command::SetMute {
                target: audio::Target::Input(input.name.clone()),
                muted: true,
            }));
        }
    }

    fn decode_cover(&mut self) {
        lock_picture(self.media.active_player());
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

    /// The Bluetooth device behind a sound output or input, by the address in
    /// its name (`bluez_output.AA_BB_CC_DD_EE_FF.1`).
    pub fn behind(&self, sound: &str) -> Option<&bluetooth::Device> {
        if !sound.starts_with("bluez_") {
            return None;
        }
        let sound = sound.replace('_', ":").to_ascii_uppercase();
        self.bluetooth
            .devices
            .iter()
            .find(|d| d.connected && !d.address.is_empty() && sound.contains(&d.address))
    }

    /// Every connected sound device, the one that plays first.
    pub fn sound_devices(&self) -> Vec<SoundDevice> {
        let playing = self
            .speaker()
            .and_then(|s| self.behind(&s.name))
            .map(|d| d.address.as_str());
        let mut wireless: Vec<_> = self
            .bluetooth
            .devices
            .iter()
            .filter(|d| d.connected && d.kind.plays_sound())
            .collect();
        wireless.sort_by_key(|d| Some(d.address.as_str()) != playing);
        let mut out: Vec<_> = wireless
            .into_iter()
            .map(|d| SoundDevice {
                name: d.name.clone(),
                kind: d.kind,
                level: d.level(),
                bluetooth: true,
            })
            .collect();
        let others = self.power.peripherals.iter().filter_map(|p| {
            Some(SoundDevice {
                name: p.name.clone(),
                kind: p.sound?,
                level: Some(Level {
                    percent: p.percent,
                    charging: p.charging,
                }),
                bluetooth: false,
            })
        });
        let at = usize::from(playing.is_some());
        out.splice(at..at, others);
        out
    }

    pub fn sound_device(&self) -> Option<SoundDevice> {
        self.sound_devices().into_iter().next()
    }

    /// Sound devices that just came to 20 % or 10 %: (name, percent), once each.
    pub fn newly_low(&mut self) -> Vec<(String, u8)> {
        let devices = self.sound_devices();
        self.told_low
            .retain(|name, _| devices.iter().any(|d| d.name == *name));
        let mut out = Vec::new();
        for d in devices {
            let Some(level) = d.level else { continue };
            let step = match level.percent {
                _ if level.charging => 100,
                0..=10 => 10,
                11..=20 => 20,
                // A level that wavers around 20 % is not told again.
                21..=25 => continue,
                _ => 100,
            };
            if step == 100 {
                self.told_low.remove(&d.name);
            } else if self.told_low.get(&d.name).is_none_or(|told| step < *told) {
                self.told_low.insert(d.name.clone(), step);
                out.push((d.name, level.percent));
            }
        }
        out
    }

    pub fn microphone(&self) -> Option<&audio::Device> {
        self.audio.inputs.iter().find(|d| d.default)
    }

    /// Every screen with a slider: the built-in one first. Two monitors of
    /// the same name get a number.
    pub fn screens(&self) -> Vec<Screen> {
        let mut out = Vec::new();
        if let Some(percent) = self.power.brightness {
            out.push(Screen {
                display: None,
                name: "Built-in screen".into(),
                percent: self.brightness_goal.unwrap_or(percent),
                output: None,
            });
        }
        let external = &self.power.external;
        for (i, m) in external.iter().enumerate() {
            let Some(percent) = m.percent else { continue };
            let name = if external.iter().filter(|o| o.name == m.name).count() > 1 {
                let n = external[..i].iter().filter(|o| o.name == m.name).count() + 1;
                format!("{} {n}", m.name)
            } else {
                m.name.clone()
            };
            out.push(Screen {
                display: Some(m.display),
                name,
                percent: self
                    .monitor_goals
                    .get(&m.display)
                    .copied()
                    .unwrap_or(percent),
                output: m.output.clone(),
            });
        }
        out
    }

    /// Set one screen; with `together` the others move by as much.
    pub fn dim(&mut self, display: Option<u32>, percent: u8, together: bool) {
        let screens = self.screens();
        let Some(moved) = screens.iter().find(|s| s.display == display) else {
            return;
        };
        let step = i16::from(percent) - i16::from(moved.percent);
        for screen in &screens {
            if screen.display != display && !together {
                continue;
            }
            // The built-in one never goes black.
            let low = i16::from(screen.display.is_none());
            let next = if screen.display == display {
                i16::from(percent)
            } else {
                i16::from(screen.percent) + step
            }
            .clamp(low, 100) as u8;
            if next == screen.percent {
                continue;
            }
            match screen.display {
                None => {
                    self.brightness_goal = Some(next);
                    send(Cmd::Power(power::Command::SetBrightness { percent: next }));
                }
                Some(display) => {
                    self.monitor_goals.insert(display, next);
                    send(Cmd::Power(power::Command::SetMonitorBrightness {
                        display,
                        percent: next,
                    }));
                }
            }
        }
    }

    /// The battery's percent and what colour and mark it gets.
    pub fn battery(&self) -> Option<(u8, Cell)> {
        let b = self.power.battery.as_ref()?;
        let charging = b.charge == Charge::Charging;
        let held = self.held(b);
        let profile = self.power.profile.as_deref();
        Some((
            b.percent,
            Cell::of(
                charging,
                held.is_some(),
                b.percent,
                profile == Some("power-saver"),
                profile == Some("performance"),
            ),
        ))
    }

    /// The limit, while the charger is in and the battery stays at it.
    pub fn held(&self, b: &power::Battery) -> Option<u8> {
        let limit = b.charge_limit.filter(|l| *l < 100)?;
        let there = b.charge == Charge::Holding || b.percent >= limit;
        (!self.power.on_battery && b.charge != Charge::Charging && there).then_some(limit)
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
            hidden: false,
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

/// Leave the music's picture for the lock screen, as plain pixels, so that it
/// never has to open a picture of another program's choosing: 8 bytes naming
/// the track, then 256 by 256 RGBA, readable by this user only.
fn lock_picture(player: Option<&media::Player>) {
    static LAST: std::sync::Mutex<Option<(usize, u64)>> = std::sync::Mutex::new(None);
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let path = std::path::Path::new(&dir).join("nexus-cover");
    let now = player.and_then(|p| {
        let cover = p.cover.as_ref()?;
        // FNV-1a over title, a zero and artist; the lock screen reckons the same.
        let track = p
            .title
            .bytes()
            .chain([0])
            .chain(p.artist.bytes())
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
            });
        Some((cover, (Arc::as_ptr(&cover.0) as usize, track)))
    });
    let Ok(mut last) = LAST.lock() else {
        return;
    };
    if *last == now.as_ref().map(|n| n.1) && last.is_some() {
        return;
    }
    *last = now.as_ref().map(|n| n.1);
    let pixels = now.and_then(|(cover, (_, track))| {
        let picture = ::image::load_from_memory(&cover.0).ok()?;
        let square = picture.resize_to_fill(256, 256, ::image::imageops::FilterType::Triangle);
        let mut bytes = track.to_le_bytes().to_vec();
        bytes.extend_from_slice(&square.into_rgba8());
        Some(bytes)
    });
    match pixels {
        Some(bytes) => {
            let _ = nexus_config::write_atomic(&path, &bytes);
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bluetooth::Kind;

    fn device(address: &str, kind: Kind, battery: Option<u8>) -> bluetooth::Device {
        bluetooth::Device {
            address: address.into(),
            name: address.into(),
            kind,
            connected: true,
            battery,
            ..Default::default()
        }
    }

    fn with(devices: Vec<bluetooth::Device>, output: &str) -> Sys {
        Sys {
            bluetooth: Arc::new(bluetooth::State {
                available: true,
                powered: true,
                devices,
                ..Default::default()
            }),
            audio: Arc::new(audio::State {
                outputs: vec![audio::Device {
                    name: output.into(),
                    default: true,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn the_device_that_plays_shows_and_nothing_is_guessed() {
        let two = || {
            vec![
                device("AA:BB:CC:00:11:22", Kind::Headset, Some(70)),
                device("AA:BB:CC:00:11:33", Kind::Speaker, None),
                device("AA:BB:CC:00:11:44", Kind::Mouse, Some(50)),
            ]
        };
        let sys = with(two(), "bluez_output.AA_BB_CC_00_11_33.1");
        assert_eq!(sys.sound_devices().len(), 2, "a mouse plays nothing");
        let shown = sys.sound_device().unwrap();
        assert_eq!((shown.kind, shown.level), (Kind::Speaker, None));
        let mut sys = with(two(), "alsa_output.pci");
        assert_eq!(sys.sound_device().unwrap().kind, Kind::Headset);
        // A USB headset is no Bluetooth device.
        sys.bluetooth = Arc::default();
        assert_eq!(sys.sound_device(), None);
        sys.power = Arc::new(power::State {
            peripherals: vec![power::Peripheral {
                name: "USB".into(),
                percent: 40,
                charging: true,
                sound: Some(Kind::Headset),
            }],
            ..Default::default()
        });
        let shown = sys.sound_device().unwrap();
        assert!(!shown.bluetooth && shown.level.unwrap().charging);
    }

    #[test]
    fn low_is_told_once_at_twenty_and_once_at_ten() {
        let mut sys = Sys::default();
        let mut told = Vec::new();
        for percent in [30, 20, 21, 19, 11, 10, 9, 15, 5, 80, 18] {
            let d = device("AA:BB:CC:00:11:22", Kind::Earbuds, Some(percent));
            sys.bluetooth = with(vec![d], "").bluetooth;
            told.extend(sys.newly_low().into_iter().map(|(_, p)| p));
        }
        assert_eq!(told, [20, 10, 18]);
    }
}
