//! Speakers, microphones, app volumes and the peak meter, through
//! pipewire-pulse.

use std::{
    collections::BTreeSet,
    ffi::{CStr, CString},
    io,
    sync::Arc,
    time::{Duration, Instant},
};

use async_io::Timer;
use futures_lite::FutureExt;
use pulseaudio::protocol::{self as pa, Command as Pa};
use serde::{Deserialize, Serialize};

use crate::{
    Handle, Hub, lights,
    pulse::{self, Incoming, Pulse},
};

mod routes;

use routes::{Card, CardPort, Choice, Node, Profile};

/// How long we insist on our pick after a plug event, while the sound server
/// is still making up its own mind.
const SETTLE: Duration = Duration::from_secs(3);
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
    /// The card, only when two devices have the same description.
    pub detail: Option<String>,
}

impl Device {
    /// It plays right now. The others are in another profile of their card, or
    /// another port: choosing one switches first.
    pub fn ready(&self) -> bool {
        !self.name.starts_with("card:")
    }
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
    /// What the person picked, newest first.
    chosen_outputs: Vec<String>,
    chosen_inputs: Vec<String>,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            auto_switch: true,
            stay_off: BTreeSet::new(),
            chosen_outputs: Vec::new(),
            chosen_inputs: Vec::new(),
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

fn to_card(c: &pa::CardInfo) -> Card {
    let said = |key| prop(&c.props, key);
    Card {
        index: c.index,
        name: text(&c.name),
        description: said(pa::Prop::DeviceDescription).unwrap_or_else(|| text(&c.name)),
        bus: said(pa::Prop::DeviceBus).unwrap_or_default(),
        form: said(pa::Prop::DeviceFormFactor).unwrap_or_default(),
        active: c.active_profile.as_deref().map(text).unwrap_or_default(),
        profiles: c
            .profiles
            .iter()
            .map(|p| Profile {
                name: text(&p.name),
                // Old servers do not say; 0 is "no".
                available: p.available != 0,
                priority: p.priority,
            })
            .collect(),
        ports: c
            .ports
            .iter()
            .map(|p| CardPort {
                name: text(&p.name),
                description: p
                    .description
                    .as_ref()
                    .map_or_else(|| text(&p.name), |d| text(d)),
                kind: p.port_type,
                // The protocol's names are the wrong way round: 1 is what a
                // sink has.
                input: p.dir == pa::port_info::PortDirection::Output,
                available: p.available != pa::port_info::PortAvailable::No,
                priority: p.priority,
                profiles: p.profiles.iter().map(|n| text(n)).collect(),
                monitor: prop(&p.props, pa::Prop::DeviceProductName).filter(|m| !m.is_empty()),
            })
            .collect(),
    }
}

/// What a sink and a source have in common.
struct Raw<'a> {
    index: u32,
    name: &'a CString,
    description: Option<&'a CString>,
    props: &'a pa::Props,
    card: Option<u32>,
    ports: &'a [pa::port_info::PortInfo],
    active: usize,
    cvolume: &'a pa::ChannelVolume,
    muted: bool,
}

/// The list for one direction, from the cards and what exists now.
fn devices(
    cards: &[Card],
    raws: &[Raw<'_>],
    default: Option<&CString>,
    input: bool,
) -> (Vec<Device>, Vec<Choice>) {
    let nodes: Vec<Node> = raws
        .iter()
        .map(|r| Node {
            name: text(r.name),
            description: r.description.map_or_else(|| text(r.name), |d| text(d)),
            bus: prop(r.props, pa::Prop::DeviceBus).unwrap_or_default(),
            form: prop(r.props, pa::Prop::DeviceFormFactor).unwrap_or_default(),
            card: r.card,
            ports: r
                .ports
                .iter()
                .map(|p| (text(&p.name), p.port_type))
                .collect(),
            active_port: r.ports.get(r.active).map(|p| text(&p.name)),
            default: default == Some(r.name),
        })
        .collect();
    let choices = routes::list(cards, &nodes, input);
    let devices = choices
        .iter()
        .map(|c| {
            let raw = c.node.filter(|_| c.active).map(|i| &raws[i]);
            Device {
                index: raw.map_or(u32::MAX, |r| r.index),
                name: c.name.clone(),
                description: c.label.clone(),
                detail: c.detail.clone(),
                kind: c.kind,
                volume: raw.map_or(0, |r| percent(r.cvolume)),
                muted: raw.is_some_and(|r| r.muted),
                default: c.default,
                ports: c
                    .node
                    .map(|i| raws[i].ports)
                    .unwrap_or_default()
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
                active_port: c.port.clone().filter(|_| c.active),
            }
        })
        .collect();
    (devices, choices)
}

/// Also keeps each device's channel count for setting volumes.
struct Snapshot {
    state: State,
    channels: Vec<(Target, usize)>,
    cards: Vec<Card>,
    outputs: Vec<Choice>,
    inputs: Vec<Choice>,
    /// The names of the sinks and sources that exist, with their current ports.
    sinks: Vec<(String, Vec<String>, Option<u32>)>,
    sources: Vec<(String, Vec<String>, Option<u32>)>,
}

async fn snapshot(pulse: &mut Pulse) -> io::Result<Snapshot> {
    let server: pa::ServerInfo = pulse.request(&Pa::GetServerInfo).await?;
    let cards: pa::CardInfoList = pulse.request(&Pa::GetCardInfoList).await?;
    let sinks: pa::SinkInfoList = pulse.request(&Pa::GetSinkInfoList).await?;
    let sources: pa::SourceInfoList = pulse.request(&Pa::GetSourceInfoList).await?;
    let inputs: pa::SinkInputInfoList = pulse.request(&Pa::GetSinkInputInfoList).await?;
    let outputs: pa::SourceOutputInfoList = pulse.request(&Pa::GetSourceOutputInfoList).await?;
    let cards: Vec<Card> = cards.iter().map(to_card).collect();
    let mut channels = Vec::new();
    let mut state = State {
        available: true,
        ..State::default()
    };
    let raw_sinks: Vec<Raw<'_>> = sinks
        .iter()
        .map(|s| Raw {
            index: s.index,
            name: &s.name,
            description: s.description.as_ref(),
            props: &s.props,
            card: s.card_index,
            ports: &s.ports,
            active: s.active_port,
            cvolume: &s.cvolume,
            muted: s.muted,
        })
        .collect();
    let raw_sources: Vec<Raw<'_>> = sources
        .iter()
        .filter(|s| s.monitor_of_sink_index.is_none())
        .map(|s| Raw {
            index: s.index,
            name: &s.name,
            description: s.description.as_ref(),
            props: &s.props,
            card: s.card_index,
            ports: &s.ports,
            active: s.active_port,
            cvolume: &s.cvolume,
            muted: s.muted,
        })
        .collect();
    for s in &raw_sinks {
        channels.push((Target::Output(text(s.name)), s.cvolume.channels().len()));
    }
    for s in &raw_sources {
        channels.push((Target::Input(text(s.name)), s.cvolume.channels().len()));
    }
    let (out, out_choices) = devices(
        &cards,
        &raw_sinks,
        server.default_sink_name.as_ref(),
        false,
    );
    let (into, in_choices) = devices(
        &cards,
        &raw_sources,
        server.default_source_name.as_ref(),
        true,
    );
    state.outputs = out;
    state.inputs = into;
    for i in &inputs {
        if prop(&i.props, pa::Prop::MediaRole).as_deref() == Some("event") {
            continue;
        }
        let Some(output) = raw_sinks.iter().find(|o| o.index == i.sink_index) else {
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
            output: text(output.name),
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
    let exist = |raws: &[Raw<'_>]| {
        raws.iter()
            .map(|r| {
                (
                    text(r.name),
                    r.ports
                        .get(r.active)
                        .map(|p| text(&p.name))
                        .into_iter()
                        .collect(),
                    r.card,
                )
            })
            .collect()
    };
    let sinks = exist(&raw_sinks);
    let sources = exist(&raw_sources);
    Ok(Snapshot {
        state,
        channels,
        cards,
        outputs: out_choices,
        inputs: in_choices,
        sinks,
        sources,
    })
}

/// What we know about one direction between two looks at the sound server.
#[derive(Default)]
struct Side {
    choices: Vec<Choice>,
    /// Name of each sink or source, its current port and card.
    nodes: Vec<(String, Vec<String>, Option<u32>)>,
    /// Key of the one in use, and of those before it, newest first.
    current: Option<String>,
    recent: Vec<String>,
    /// Held against the server's own pick until then.
    intended: Option<(String, Instant)>,
    /// Waiting for the card's new profile to appear.
    pending: Option<(String, Instant)>,
}

impl Side {
    fn note(&mut self, key: Option<String>) {
        let Some(key) = key else { return };
        if self.current.as_ref() == Some(&key) {
            return;
        }
        if let Some(old) = self.current.replace(key) {
            self.recent.retain(|k| *k != old);
            self.recent.insert(0, old);
            self.recent.truncate(8);
        }
    }

    fn default_key(&self) -> Option<String> {
        self.choices
            .iter()
            .find(|c| c.default)
            .map(|c| c.key.clone())
    }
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
    lights: &'a lights::Follower,
    choices: Choices,
    channels: Vec<(Target, usize)>,
    meter: Option<Meter>,
    wanted_meter: Option<bool>,
    cards: Vec<Card>,
    output: Side,
    input: Side,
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
        let mut snap = snapshot(&mut self.pulse).await?;
        snap.state.auto_switch = self.choices.auto_switch;
        self.channels = snap.channels;
        self.cards = snap.cards;
        let before = std::mem::replace(&mut self.output.choices, snap.outputs);
        let before_in = std::mem::replace(&mut self.input.choices, snap.inputs);
        self.output.nodes = snap.sinks;
        self.input.nodes = snap.sources;
        if !self.first {
            let arrived: Vec<Choice> = self
                .output
                .choices
                .iter()
                .filter(|c| {
                    c.available
                        && c.kind.personal()
                        && !before.iter().any(|b| b.available && b.key == c.key)
                })
                .cloned()
                .collect();
            let mut taken = false;
            for c in arrived {
                let switch = self.choices.auto_switch && !self.choices.stay_off.contains(&c.key);
                if switch {
                    self.switched = Some(c.key.clone());
                    self.output.intended = Some((c.key.clone(), Instant::now() + SETTLE));
                    taken = true;
                }
                self.hub.event(Event::Headphones {
                    name: c.name,
                    description: c.label,
                    kind: c.kind,
                    switched: switch,
                });
            }
            if !taken
                && let Some(key) = routes::follow(
                    &before,
                    &self.output.choices,
                    self.output.current.as_deref(),
                    &self.choices.chosen_outputs,
                    &self.output.recent,
                )
            {
                self.output.intended = Some((key, Instant::now() + SETTLE));
            }
            if let Some(key) = routes::follow(
                &before_in,
                &self.input.choices,
                self.input.current.as_deref(),
                &self.choices.chosen_inputs,
                &self.input.recent,
            ) {
                self.input.intended = Some((key, Instant::now() + SETTLE));
            }
        }
        self.first = false;
        for input in [false, true] {
            if let Err(e) = self.settle(input, &snap.state.apps).await {
                self.failed(e);
            }
        }
        self.lights.hear(&snap.state);
        self.hub.publish(snap.state);
        self.follow_meter().await
    }

    fn side(&mut self, input: bool) -> &mut Side {
        if input {
            &mut self.input
        } else {
            &mut self.output
        }
    }

    /// Finish a switch that waited for a profile, and keep what we intended.
    async fn settle(&mut self, input: bool, apps: &[App]) -> io::Result<()> {
        let now = Instant::now();
        let side = self.side(input);
        if let Some((key, until)) = side.pending.clone() {
            let ready = side.choices.iter().any(|c| c.key == key && c.node.is_some());
            if ready {
                side.pending = None;
                return self.activate(input, &key, apps).await;
            }
            if now > until {
                side.pending = None;
                side.intended = None;
                return Err(io::Error::other("the device could not be switched on"));
            }
            return Ok(());
        }
        let in_use = side.default_key();
        match side.intended.clone() {
            Some((key, until)) if now <= until => {
                side.current = side.current.take().or_else(|| in_use.clone());
                let there = side.choices.iter().any(|c| c.key == key && c.available);
                if there && in_use.as_ref() != Some(&key) {
                    side.note(Some(key.clone()));
                    self.activate(input, &key, apps).await?;
                } else {
                    side.note(in_use.filter(|k| *k == key));
                }
            }
            _ => {
                side.intended = None;
                side.note(in_use);
            }
        }
        Ok(())
    }

    /// Make this the one that plays or records, switching its card's profile
    /// first if it is not there yet.
    async fn activate(&mut self, input: bool, key: &str, apps: &[App]) -> io::Result<()> {
        let side = if input { &self.input } else { &self.output };
        let Some(choice) = side.choices.iter().find(|c| c.key == key).cloned() else {
            return Ok(());
        };
        let Some(node) = choice.node.and_then(|i| side.nodes.get(i)).cloned() else {
            let Some(card) = choice
                .card
                .and_then(|at| self.cards.iter().find(|c| c.index == at))
            else {
                return Ok(());
            };
            let Some(port) = choice.port.as_deref() else {
                return Ok(());
            };
            // The port in use in the other direction, if it is on this card.
            let other = if input { &self.output } else { &self.input };
            let keep = other
                .choices
                .iter()
                .find(|c| c.default && c.card == choice.card)
                .and_then(|c| c.port.as_deref());
            let profile = routes::best_profile(card, port, keep)
                .ok_or_else(|| io::Error::other("no sound profile has this device"))?;
            let command = Pa::SetCardProfile(pa::SetCardProfileParams {
                card_index: Some(card.index),
                card_name: None,
                profile_name: cstring(&profile),
            });
            self.pulse.act(&command).await?;
            self.side(input).pending = Some((key.to_owned(), Instant::now() + SETTLE * 2));
            return Ok(());
        };
        let name = node.0;
        if let Some(port) = &choice.port
            && !node.1.contains(port)
        {
            let params = pa::SetPortParams {
                index: None,
                name: Some(cstring(&name)),
                port_name: cstring(port),
            };
            let command = if input {
                Pa::SetSourcePort(params)
            } else {
                Pa::SetSinkPort(params)
            };
            self.pulse.act(&command).await?;
        }
        if input {
            return self.pulse.act(&Pa::SetDefaultSource(cstring(&name))).await;
        }
        self.pulse.act(&Pa::SetDefaultSink(cstring(&name))).await?;
        // Apps already playing follow.
        for app in apps {
            if let Err(e) = self.move_app(app.index, &name).await {
                self.failed(e);
            }
        }
        Ok(())
    }

    /// The person picked a device.
    async fn choose(&mut self, input: bool, name: &str, apps: &[App]) -> io::Result<()> {
        let side = if input { &self.input } else { &self.output };
        let Some(key) = side
            .choices
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.key.clone())
        else {
            return Err(io::Error::other("that device is gone"));
        };
        if !input {
            if let Some(auto) = &self.switched
                && *auto != key
                && self.output.choices.iter().any(|c| c.key == *auto)
            {
                self.choices.stay_off.insert(auto.clone());
            }
            self.switched = None;
            self.choices.stay_off.remove(&key);
        }
        let chosen = if input {
            &mut self.choices.chosen_inputs
        } else {
            &mut self.choices.chosen_outputs
        };
        chosen.retain(|k| *k != key);
        chosen.insert(0, key.clone());
        chosen.truncate(20);
        self.choices.save();
        let side = self.side(input);
        side.intended = Some((key.clone(), Instant::now() + SETTLE));
        side.pending = None;
        side.note(Some(key.clone()));
        self.activate(input, &key, apps).await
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
                Target::Output(name) => self.choose(false, &name, &state.apps).await,
                Target::Input(name) => self.choose(true, &name, &state.apps).await,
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
        let lights = lights::Follower::start();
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
                        lights: &lights,
                        choices: Choices::load(),
                        channels: Vec::new(),
                        meter: None,
                        wanted_meter: None,
                        cards: Vec::new(),
                        output: Side::default(),
                        input: Side::default(),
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
