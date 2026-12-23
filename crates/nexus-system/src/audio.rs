//! Speakers, microphones, app volumes and the peak meter, through
//! pipewire-pulse.

use std::{
    collections::BTreeSet,
    ffi::{CStr, CString},
    io,
    sync::Arc,
    time::Duration,
};

use async_io::Timer;
use futures_lite::FutureExt;
use pulseaudio::protocol::{self as pa, Command as Pa};
use serde::{Deserialize, Serialize};

use crate::{
    Handle, Hub,
    pulse::{self, Incoming, Pulse},
};

/// The largest volume offered, as in other desktops' "over-amplification".
pub const MAX_PERCENT: u32 = 150;
const OUR_METER: &str = "nexus-peak-meter";

/// Which picture to show for a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    #[default]
    Speaker,
    Headphones,
    Headset,
    Tv,
    Usb,
    Bluetooth,
    Microphone,
}

impl Kind {
    pub fn personal(self) -> bool {
        matches!(self, Self::Headphones | Self::Headset | Self::Bluetooth)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Port {
    pub name: String,
    pub description: String,
    pub available: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Device {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub kind: Kind,
    /// 0 to [`MAX_PERCENT`].
    pub volume: u32,
    pub muted: bool,
    pub default: bool,
    pub ports: Vec<Port>,
    pub active_port: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct App {
    pub index: u32,
    pub name: String,
    pub title: String,
    pub icon: Option<String>,
    pub pid: Option<u32>,
    pub volume: u32,
    pub muted: bool,
    /// Name of the output it plays on.
    pub output: String,
    /// Not paused.
    pub playing: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct State {
    pub available: bool,
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    pub apps: Vec<App>,
    /// Some program is listening to a microphone.
    pub recording: bool,
    /// Switch to headphones when they connect.
    pub auto_switch: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    /// Headphones or a headset appeared.
    Headphones {
        name: String,
        description: String,
        kind: Kind,
        switched: bool,
    },
    /// A volume key changed the loudness of this output.
    Stepped {
        output: String,
        percent: u32,
    },
    /// 0.0 to 1.0, while the meter is on.
    Level {
        peak: f32,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Target {
    Output(String),
    Input(String),
    App(u32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Command {
    SetVolume {
        target: Target,
        percent: u32,
    },
    SetMute {
        target: Target,
        muted: bool,
    },
    /// Volume keys: change the default output or input by `delta` percent.
    Step {
        input: bool,
        delta: i32,
    },
    ToggleMute {
        input: bool,
    },
    /// Choose the output or input; remembered for that device.
    SetDefault {
        target: Target,
    },
    SetPort {
        target: Target,
        port: String,
    },
    MoveApp {
        app: u32,
        output: String,
    },
    /// Move everything a process (or its children) plays, for a music player.
    MoveProcess {
        pid: u32,
        output: String,
    },
    AutoSwitch {
        on: bool,
    },
    /// The peak meter runs only while asked.
    Meter {
        on: bool,
        input: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Choices {
    auto_switch: bool,
    /// Devices the user switched away from: do not switch to them again.
    stay_off: BTreeSet<String>,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            auto_switch: true,
            stay_off: BTreeSet::new(),
        }
    }
}

impl Choices {
    fn load() -> Self {
        crate::state_dir()
            .and_then(|d| std::fs::read_to_string(d.join("sound.json")).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        if let Some(dir) = crate::state_dir()
            && let Ok(text) = serde_json::to_string(self)
            && let Err(e) = crate::save(&dir.join("sound.json"), &text)
        {
            eprintln!("nexus-system: cannot remember sound choices: {e}");
        }
    }
}

pub fn kind_of(form: &str, bus: &str, port: pa::port_info::PortType, name: &str) -> Kind {
    use pa::port_info::PortType as P;
    match (form, port) {
        ("headphone", _) | (_, P::Headphones) => Kind::Headphones,
        ("headset" | "hands-free", _) | (_, P::Headset | P::Handsfree) => Kind::Headset,
        ("tv", _) | (_, P::Hdmi | P::Tv) => Kind::Tv,
        _ if name.contains("hdmi") => Kind::Tv,
        _ if bus == "bluetooth" || name.starts_with("bluez_") => Kind::Bluetooth,
        _ if bus == "usb" => Kind::Usb,
        ("microphone" | "webcam", _) | (_, P::Mic) => Kind::Microphone,
        _ => Kind::Speaker,
    }
}

pub fn percent(volume: &pa::ChannelVolume) -> u32 {
    let channels = volume.channels();
    if channels.is_empty() {
        return 0;
    }
    let sum: u64 = channels.iter().map(|v| u64::from(v.as_u32())).sum();
    let norm = u64::from(pa::Volume::NORM.as_u32());
    ((sum / channels.len() as u64 * 100 + norm / 2) / norm) as u32
}

pub fn volume(percent: u32, channels: usize) -> pa::ChannelVolume {
    let norm = u64::from(pa::Volume::NORM.as_u32());
    let raw = (norm * u64::from(percent.min(MAX_PERCENT)) + 50) / 100;
    let mut out = pa::ChannelVolume::empty();
    for _ in 0..channels.max(1) {
        out.push(pa::Volume::from_u32_clamped(raw as u32));
    }
    out
}

/// Whether `pid` is `ancestor` or was started by it.
pub fn descends(pid: u32, ancestor: u32, parent: impl Fn(u32) -> Option<u32>) -> bool {
    let mut current = pid;
    for _ in 0..32 {
        if current == ancestor {
            return true;
        }
        match parent(current) {
            Some(next) if next > 1 => current = next,
            _ => return false,
        }
    }
    false
}

fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

fn prop(props: &pa::Props, key: pa::Prop) -> Option<String> {
    let bytes = props.get(key)?;
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    Some(String::from_utf8_lossy(bytes).into_owned())
}

fn text(s: &CStr) -> String {
    s.to_string_lossy().into_owned()
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

#[allow(clippy::too_many_arguments)] // one field of the reply each
fn device(
    index: u32,
    name: &CStr,
    description: Option<&CString>,
    props: &pa::Props,
    ports: &[pa::port_info::PortInfo],
    active: usize,
    cvolume: &pa::ChannelVolume,
    muted: bool,
    input: bool,
) -> Device {
    let name = text(name);
    let port = ports.get(active);
    let mut kind = kind_of(
        &prop(props, pa::Prop::DeviceFormFactor).unwrap_or_default(),
        &prop(props, pa::Prop::DeviceBus).unwrap_or_default(),
        port.map_or(pa::port_info::PortType::Unknown, |p| p.port_type),
        &name,
    );
    if input && !matches!(kind, Kind::Headset | Kind::Bluetooth) {
        kind = Kind::Microphone;
    }
    Device {
        index,
        description: description.map_or_else(|| name.clone(), |d| text(d)),
        kind,
        volume: percent(cvolume),
        muted,
        default: false,
        ports: ports
            .iter()
            .map(|p| Port {
                name: text(&p.name),
                description: p
                    .description
                    .as_ref()
                    .map_or_else(|| text(&p.name), |d| text(d)),
                available: p.available != pa::port_info::PortAvailable::No,
            })
            .collect(),
        active_port: port.map(|p| text(&p.name)),
        name,
    }
}

/// Also keeps each device's channel count for setting volumes.
struct Snapshot {
    state: State,
    channels: Vec<(Target, usize)>,
}

async fn snapshot(pulse: &mut Pulse) -> io::Result<Snapshot> {
    let server: pa::ServerInfo = pulse.request(&Pa::GetServerInfo).await?;
    let sinks: pa::SinkInfoList = pulse.request(&Pa::GetSinkInfoList).await?;
    let sources: pa::SourceInfoList = pulse.request(&Pa::GetSourceInfoList).await?;
    let inputs: pa::SinkInputInfoList = pulse.request(&Pa::GetSinkInputInfoList).await?;
    let outputs: pa::SourceOutputInfoList = pulse.request(&Pa::GetSourceOutputInfoList).await?;
    let mut channels = Vec::new();
    let mut state = State {
        available: true,
        ..State::default()
    };
    for s in &sinks {
        let mut d = device(
            s.index,
            &s.name,
            s.description.as_ref(),
            &s.props,
            &s.ports,
            s.active_port,
            &s.cvolume,
            s.muted,
            false,
        );
        d.default = server.default_sink_name.as_ref() == Some(&s.name);
        channels.push((Target::Output(d.name.clone()), s.cvolume.channels().len()));
        state.outputs.push(d);
    }
    for s in sources.iter().filter(|s| s.monitor_of_sink_index.is_none()) {
        let mut d = device(
            s.index,
            &s.name,
            s.description.as_ref(),
            &s.props,
            &s.ports,
            s.active_port,
            &s.cvolume,
            s.muted,
            true,
        );
        d.default = server.default_source_name.as_ref() == Some(&s.name);
        channels.push((Target::Input(d.name.clone()), s.cvolume.channels().len()));
        state.inputs.push(d);
    }
    for i in &inputs {
        if prop(&i.props, pa::Prop::MediaRole).as_deref() == Some("event") {
            continue;
        }
        let Some(output) = state.outputs.iter().find(|o| o.index == i.sink_index) else {
            continue;
        };
        channels.push((Target::App(i.index), i.cvolume.channels().len()));
        state.apps.push(App {
            index: i.index,
            name: prop(&i.props, pa::Prop::ApplicationName).unwrap_or_else(|| text(&i.name)),
            title: prop(&i.props, pa::Prop::MediaName).unwrap_or_default(),
            icon: prop(&i.props, pa::Prop::ApplicationIconName),
            pid: prop(&i.props, pa::Prop::ApplicationProcessId).and_then(|p| p.parse().ok()),
            volume: percent(&i.cvolume),
            muted: i.muted,
            output: output.name.clone(),
            playing: !i.corked,
        });
    }
    // Our own meter is not "recording".
    state.recording = outputs.iter().any(|o| {
        prop(&o.props, pa::Prop::MediaName).as_deref() != Some(OUR_METER)
            && !sources
                .iter()
                .any(|s| s.index == o.source_index && s.monitor_of_sink_index.is_some())
    });
    Ok(Snapshot { state, channels })
}

struct Meter {
    channel: u32,
    stream: u32,
    input: bool,
    device: String,
}

struct Session<'a> {
    pulse: Pulse,
    hub: &'a Hub<State, Event>,
    choices: Choices,
    channels: Vec<(Target, usize)>,
    meter: Option<Meter>,
    wanted_meter: Option<bool>,
    /// The device we switched to by ourselves.
    switched: Option<String>,
    first: bool,
}

impl Session<'_> {
    fn failed(&self, e: impl std::fmt::Display) {
        self.hub.event(Event::Failed {
            message: e.to_string(),
        });
    }

    async fn refresh(&mut self) -> io::Result<()> {
        let before = self.hub.state();
        let mut snap = snapshot(&mut self.pulse).await?;
        snap.state.auto_switch = self.choices.auto_switch;
        self.channels = snap.channels;
        if !self.first {
            let arrived: Vec<Device> = snap
                .state
                .outputs
                .iter()
                .filter(|d| {
                    d.kind.personal()
                        && !before
                            .outputs
                            .iter()
                            .any(|b| b.name == d.name && b.kind == d.kind)
                })
                .cloned()
                .collect();
            for d in arrived {
                let switch = self.choices.auto_switch && !self.choices.stay_off.contains(&d.name);
                if switch && !d.default {
                    self.pulse
                        .act(&Pa::SetDefaultSink(cstring(&d.name)))
                        .await?;
                    self.switched = Some(d.name.clone());
                    for o in &mut snap.state.outputs {
                        o.default = o.name == d.name;
                    }
                }
                self.hub.event(Event::Headphones {
                    name: d.name,
                    description: d.description,
                    kind: d.kind,
                    switched: switch,
                });
            }
        }
        self.first = false;
        self.hub.publish(snap.state);
        self.follow_meter().await
    }

    /// Start, stop or move the meter to match what was asked.
    async fn follow_meter(&mut self) -> io::Result<()> {
        let state = self.hub.state();
        let wanted = self.wanted_meter.and_then(|input| {
            let list = if input { &state.inputs } else { &state.outputs };
            let device = list.iter().find(|d| d.default)?;
            Some((input, device.name.clone()))
        });
        if self.meter.as_ref().map(|m| (m.input, m.device.clone())) == wanted {
            return Ok(());
        }
        if let Some(meter) = self.meter.take() {
            self.pulse
                .act(&Pa::DeleteRecordStream(meter.stream))
                .await?;
        }
        let Some((input, device)) = wanted else {
            return Ok(());
        };
        let source = if input {
            device.clone()
        } else {
            // An output is heard through its monitor.
            format!("{device}.monitor")
        };
        let mut props = pa::Props::new();
        props.set(pa::Prop::MediaName, cstring(OUR_METER));
        let params = pa::RecordStreamParams {
            sample_spec: pa::SampleSpec {
                format: pa::SampleFormat::Float32Le,
                channels: 1,
                sample_rate: 25,
            },
            channel_map: pa::ChannelMap::mono(),
            source_name: Some(cstring(&source)),
            buffer_attr: pa::stream::BufferAttr {
                max_length: u32::MAX,
                fragment_size: 4,
                ..Default::default()
            },
            flags: pa::stream::StreamFlags {
                peak_detect: true,
                adjust_latency: true,
                ..Default::default()
            },
            props,
            ..Default::default()
        };
        let reply: pa::CreateRecordStreamReply =
            self.pulse.request(&Pa::CreateRecordStream(params)).await?;
        self.meter = Some(Meter {
            channel: reply.channel,
            stream: reply.stream_index,
            input,
            device,
        });
        Ok(())
    }

    fn channel_count(&self, target: &Target) -> usize {
        self.channels
            .iter()
            .find(|c| c.0 == *target)
            .map_or(2, |c| c.1)
    }

    async fn set_volume(&mut self, target: Target, percent: u32) -> io::Result<()> {
        let volume = volume(percent, self.channel_count(&target));
        let command = match target {
            Target::Output(name) => Pa::SetSinkVolume(pa::SetDeviceVolumeParams {
                device_index: None,
                device_name: Some(cstring(&name)),
                volume,
            }),
            Target::Input(name) => Pa::SetSourceVolume(pa::SetDeviceVolumeParams {
                device_index: None,
                device_name: Some(cstring(&name)),
                volume,
            }),
            Target::App(index) => {
                Pa::SetSinkInputVolume(pa::SetStreamVolumeParams { index, volume })
            }
        };
        self.pulse.act(&command).await
    }

    async fn set_mute(&mut self, target: Target, mute: bool) -> io::Result<()> {
        let device = |name: &str| pa::SetDeviceMuteParams {
            device_index: None,
            device_name: Some(cstring(name)),
            mute,
        };
        let command = match &target {
            Target::Output(name) => Pa::SetSinkMute(device(name)),
            Target::Input(name) => Pa::SetSourceMute(device(name)),
            Target::App(index) => Pa::SetSinkInputMute(pa::SetStreamMuteParams {
                index: *index,
                mute,
            }),
        };
        self.pulse.act(&command).await
    }

    async fn move_app(&mut self, app: u32, output: &str) -> io::Result<()> {
        self.pulse
            .act(&Pa::MoveSinkInput(pa::MoveStreamParams {
                index: Some(app),
                device_index: None,
                device_name: Some(cstring(output)),
            }))
            .await
    }

    async fn command(&mut self, command: Command) -> io::Result<()> {
        let state = self.hub.state();
        let default = |input: bool| {
            let list = if input { &state.inputs } else { &state.outputs };
            list.iter().find(|d| d.default).cloned()
        };
        let target = |input: bool, name: String| {
            if input {
                Target::Input(name)
            } else {
                Target::Output(name)
            }
        };
        match command {
            Command::SetVolume { target, percent } => self.set_volume(target, percent).await,
            Command::SetMute { target, muted } => self.set_mute(target, muted).await,
            Command::Step { input, delta } => match default(input) {
                Some(d) => {
                    let next =
                        (d.volume as i64 + i64::from(delta)).clamp(0, 100.max(d.volume.into()));
                    let t = target(input, d.name.clone());
                    let muted = d.muted && delta <= 0;
                    if d.muted && delta > 0 {
                        self.set_mute(t.clone(), false).await?;
                    }
                    self.set_volume(t, next as u32).await?;
                    if !input && !muted {
                        self.hub.event(Event::Stepped {
                            output: d.name,
                            percent: next as u32,
                        });
                    }
                    Ok(())
                }
                None => Ok(()),
            },
            Command::ToggleMute { input } => match default(input) {
                Some(d) => self.set_mute(target(input, d.name), !d.muted).await,
                None => Ok(()),
            },
            Command::SetDefault { target } => match target {
                Target::Output(name) => {
                    if let Some(auto) = &self.switched
                        && *auto != name
                        && state.outputs.iter().any(|o| o.name == *auto)
                    {
                        self.choices.stay_off.insert(auto.clone());
                    }
                    self.switched = None;
                    self.choices.stay_off.remove(&name);
                    self.choices.save();
                    self.pulse.act(&Pa::SetDefaultSink(cstring(&name))).await?;
                    // Apps already playing follow the choice.
                    for app in &state.apps {
                        if let Err(e) = self.move_app(app.index, &name).await {
                            self.failed(e);
                        }
                    }
                    Ok(())
                }
                Target::Input(name) => self.pulse.act(&Pa::SetDefaultSource(cstring(&name))).await,
                Target::App(_) => Ok(()),
            },
            Command::SetPort { target, port } => {
                let params = |name: &str| pa::SetPortParams {
                    index: None,
                    name: Some(cstring(name)),
                    port_name: cstring(&port),
                };
                match &target {
                    Target::Output(name) => self.pulse.act(&Pa::SetSinkPort(params(name))).await,
                    Target::Input(name) => self.pulse.act(&Pa::SetSourcePort(params(name))).await,
                    Target::App(_) => Ok(()),
                }
            }
            Command::MoveApp { app, output } => self.move_app(app, &output).await,
            Command::MoveProcess { pid, output } => {
                for app in &state.apps {
                    if app.pid.is_some_and(|p| descends(p, pid, parent_of)) {
                        self.move_app(app.index, &output).await?;
                    }
                }
                Ok(())
            }
            Command::AutoSwitch { on } => {
                self.choices.auto_switch = on;
                self.choices.save();
                Ok(())
            }
            Command::Meter { on, input } => {
                self.wanted_meter = on.then_some(input);
                Ok(())
            }
        }
    }

    async fn serve(&mut self, commands: &async_channel::Receiver<Command>) -> io::Result<()> {
        let mask = pa::SubscriptionMask::SINK
            | pa::SubscriptionMask::SOURCE
            | pa::SubscriptionMask::SINK_INPUT
            | pa::SubscriptionMask::SOURCE_OUTPUT
            | pa::SubscriptionMask::SERVER
            | pa::SubscriptionMask::CARD;
        self.pulse.act(&Pa::Subscribe(mask)).await?;
        self.refresh().await?;
        enum Next {
            Command(Option<Command>),
            Server(io::Result<Incoming>),
        }
        loop {
            let pulse = &mut self.pulse;
            let next = async { Next::Command(commands.recv().await.ok()) }
                .or(async { Next::Server(pulse.next().await) })
                .await;
            let mut changed = false;
            match next {
                Next::Command(None) => return Ok(()),
                Next::Command(Some(command)) => {
                    if let Err(e) = self.command(command).await {
                        self.failed(e);
                    }
                    changed = true;
                }
                Next::Server(message) => match message? {
                    Incoming::Changed(_) => changed = true,
                    Incoming::Samples { channel, data }
                        if self.meter.as_ref().is_some_and(|m| m.channel == channel) =>
                    {
                        let peak = data
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|b| f32::from_le_bytes(*b).abs())
                            .fold(0.0f32, f32::max);
                        self.hub.event(Event::Level {
                            peak: peak.min(1.0),
                        });
                    }
                    _ => {}
                },
            }
            if changed {
                // One re-read for a burst.
                Timer::after(Duration::from_millis(30)).await;
                while self.pulse.try_next().is_some() {}
                self.refresh().await?;
            }
        }
    }
}

pub fn start() -> Handle<State, Command, Event> {
    crate::spawn("audio", async |hub: Arc<Hub<State, Event>>, commands, _| {
        let mut pause = 1;
        loop {
            if let Some(path) = pulse::socket_path() {
                pulse::wait_for(&path).await;
            }
            match Pulse::connect("NexusOS").await {
                Ok(pulse) => {
                    pause = 1;
                    let mut session = Session {
                        pulse,
                        hub: &hub,
                        choices: Choices::load(),
                        channels: Vec::new(),
                        meter: None,
                        wanted_meter: None,
                        switched: None,
                        first: true,
                    };
                    match session.serve(&commands).await {
                        Ok(()) => return,
                        Err(e) => eprintln!("nexus-system: sound server lost: {e}"),
                    }
                }
                Err(e) if pause == 1 => eprintln!("nexus-system: no sound server: {e}"),
                Err(_) => {}
            }
            hub.publish(State::default());
            if commands.is_closed() {
                return;
            }
            // Commands cannot be carried out now; drop them.
            while commands.try_recv().is_ok() {}
            Timer::after(Duration::from_secs(pause)).await;
            pause = (pause * 2).min(60);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa::port_info::PortType;

    #[test]
    fn volumes_round_trip_in_percent() {
        for p in [0, 1, 33, 50, 100, 150] {
            assert_eq!(percent(&volume(p, 2)), p);
        }
        assert_eq!(percent(&volume(400, 2)), MAX_PERCENT);
    }

    #[test]
    fn picture_for_a_device() {
        assert_eq!(
            kind_of("", "pci", PortType::Speaker, "alsa_output.x"),
            Kind::Speaker
        );
        assert_eq!(
            kind_of("", "pci", PortType::Headphones, "alsa_output.x"),
            Kind::Headphones
        );
        assert_eq!(
            kind_of("headset", "bluetooth", PortType::Unknown, "bluez_output.x"),
            Kind::Headset
        );
        assert_eq!(
            kind_of("", "bluetooth", PortType::Unknown, "bluez_output.x"),
            Kind::Bluetooth
        );
        assert_eq!(
            kind_of("", "pci", PortType::Unknown, "alsa_output.hdmi-stereo"),
            Kind::Tv
        );
        assert_eq!(
            kind_of("", "usb", PortType::Unknown, "alsa_output.usb"),
            Kind::Usb
        );
    }

    #[test]
    fn a_players_children_count_as_the_player() {
        let parent = |p: u32| match p {
            30 => Some(20),
            20 => Some(10),
            _ => Some(1),
        };
        assert!(descends(30, 10, parent));
        assert!(descends(10, 10, parent));
        assert!(!descends(10, 30, parent));
    }
}
