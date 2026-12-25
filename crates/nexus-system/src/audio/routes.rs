//! Which places sound can go to, as GNOME shows them: the ports of every
//! card, in every profile, not only the sinks that happen to exist. Also which
//! one to use when something is plugged in or out. Pure; `audio` does the work.

use pulseaudio::protocol::port_info::PortType;

use super::{Kind, kind_of};

/// A port of a card, whatever its profile.
#[derive(Debug, Clone, PartialEq)]
pub struct CardPort {
    pub name: String,
    pub description: String,
    pub kind: PortType,
    pub input: bool,
    /// Not known to be unplugged.
    pub available: bool,
    pub priority: u32,
    pub profiles: Vec<String>,
    /// The screen at the other end, as its EDID names it.
    pub monitor: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    pub available: bool,
    pub priority: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Card {
    pub index: u32,
    pub name: String,
    pub description: String,
    /// `pci`, `usb`, `bluetooth`.
    pub bus: String,
    pub form: String,
    pub active: String,
    pub profiles: Vec<Profile>,
    pub ports: Vec<CardPort>,
}

/// A sink or a source that exists now.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Node {
    pub name: String,
    pub description: String,
    pub bus: String,
    pub form: String,
    pub card: Option<u32>,
    pub ports: Vec<(String, PortType)>,
    pub active_port: Option<String>,
    pub default: bool,
}

/// One line in the list of outputs or inputs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choice {
    /// Stays the same across profile changes and restarts.
    pub key: String,
    /// What it is called: the sink's name when it is the sink's current port,
    /// else the key.
    pub name: String,
    pub label: String,
    /// The card, only when two lines would read the same.
    pub detail: Option<String>,
    pub kind: Kind,
    pub card: Option<u32>,
    pub port: Option<String>,
    /// The sink or source that has the port now, as an index into the nodes.
    pub node: Option<usize>,
    /// The port is the node's current one.
    pub active: bool,
    pub default: bool,
    /// Plugged in, as far as anyone knows.
    pub available: bool,
}

fn usable(card: &Card, profile: &str) -> bool {
    profile != "off" && profile != "pro-audio" && card.profiles.iter().any(|p| p.name == profile)
}

/// The profile to switch `card` to so that `port` exists. The current one if it
/// has the port; else one that also keeps `keep`, the port of the other
/// direction in use now.
pub fn best_profile(card: &Card, port: &str, keep: Option<&str>) -> Option<String> {
    let find = |name: &str| card.ports.iter().find(|p| p.name == name);
    let wanted = find(port)?;
    let kept = keep.and_then(find);
    wanted
        .profiles
        .iter()
        .filter(|p| usable(card, p))
        .max_by_key(|p| {
            let profile = card.profiles.iter().find(|c| c.name == **p);
            (
                **p == card.active,
                kept.is_some_and(|k| k.profiles.contains(p)),
                profile.is_some_and(|c| c.available),
                profile.map_or(0, |c| c.priority),
            )
        })
        .cloned()
}

fn is_screen(kind: PortType, name: &str) -> bool {
    matches!(kind, PortType::Hdmi | PortType::Tv) || name.to_ascii_lowercase().contains("hdmi")
}

/// What a person calls this port.
fn label(card: &Card, port: &CardPort) -> String {
    if is_screen(port.kind, &port.name) {
        if let Some(monitor) = &port.monitor {
            return format!("HDMI: {monitor}");
        }
        let mut screens: Vec<&str> = card
            .ports
            .iter()
            .filter(|p| p.input == port.input && is_screen(p.kind, &p.name))
            .map(|p| p.name.as_str())
            .collect();
        screens.sort_unstable();
        return match screens.iter().position(|n| *n == port.name) {
            Some(at) if screens.len() > 1 => format!("HDMI {}", at + 1),
            _ => "HDMI".into(),
        };
    }
    match (port.kind, port.input) {
        (PortType::Speaker, false) => "Speaker".into(),
        (PortType::Headphones, false) => "Headphones".into(),
        (PortType::Headset | PortType::Handsfree, false) => "Headset".into(),
        (PortType::Headset | PortType::Handsfree, true) => "Headset microphone".into(),
        (PortType::Mic, true) => "Microphone".into(),
        (PortType::Line, false) => "Line out".into(),
        (PortType::Line, true) => "Line in".into(),
        (PortType::Spdif, _) => "Digital output".into(),
        _ => port.description.clone(),
    }
}

/// USB and Bluetooth devices are known by their own name.
fn external(card: &Card) -> bool {
    card.bus == "usb" || card.bus == "bluetooth"
}

/// The outputs, or with `input` the inputs.
pub fn list(cards: &[Card], nodes: &[Node], input: bool) -> Vec<Choice> {
    let mut out: Vec<Choice> = Vec::new();
    // What the port itself says, for two lines that would read the same.
    let mut said: Vec<String> = Vec::new();
    let mut covered = vec![false; nodes.len()];
    let mut order: Vec<&Card> = cards.iter().collect();
    order.sort_by_key(|c| c.index);
    for card in order {
        let mut ports: Vec<&CardPort> = card.ports.iter().filter(|p| p.input == input).collect();
        ports.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.name.cmp(&b.name))
        });
        let visible = ports.iter().filter(|p| p.available).count();
        for port in ports {
            let node = nodes.iter().position(|n| {
                n.card == Some(card.index) && n.ports.iter().any(|p| p.0 == port.name)
            });
            let active =
                node.is_some_and(|i| nodes[i].active_port.as_deref() == Some(port.name.as_str()));
            let default = active && node.is_some_and(|i| nodes[i].default);
            if let Some(i) = node {
                covered[i] = true;
            }
            // The one in use stays listed even when unplugged, so that there is
            // always a volume to set.
            if !port.available && !default {
                continue;
            }
            if node.is_none() && best_profile(card, &port.name, None).is_none() {
                continue;
            }
            let mut key = format!("card:{}|{}", card.name, port.name);
            // Which screen it is decides what was chosen for it.
            if let Some(monitor) = &port.monitor {
                key = format!("{key}|{monitor}");
            }
            let mut text = label(card, port);
            if external(card) {
                text = if visible > 1 {
                    format!("{} ({text})", card.description)
                } else {
                    card.description.clone()
                };
            }
            let node_name = node.map(|i| nodes[i].name.as_str());
            let mut kind = kind_of(
                &card.form,
                &card.bus,
                port.kind,
                node_name.unwrap_or(&port.name),
            );
            if is_screen(port.kind, &port.name) {
                kind = Kind::Tv;
            }
            if input && !matches!(kind, Kind::Headset | Kind::Bluetooth) {
                kind = Kind::Microphone;
            }
            said.push(port.description.clone());
            out.push(Choice {
                name: match node_name {
                    Some(n) if active => n.to_owned(),
                    _ => key.clone(),
                },
                key,
                label: text,
                detail: None,
                kind,
                card: Some(card.index),
                port: Some(port.name.clone()),
                node,
                active,
                default,
                available: port.available,
            });
        }
    }
    // Sinks and sources without card ports: virtual, network, pro audio.
    for (i, node) in nodes.iter().enumerate() {
        if covered[i] {
            continue;
        }
        let port = node.active_port.as_deref();
        let port_type = port
            .and_then(|a| node.ports.iter().find(|p| p.0 == a))
            .map_or(PortType::Unknown, |p| p.1);
        let mut kind = kind_of(&node.form, &node.bus, port_type, &node.name);
        if input && !matches!(kind, Kind::Headset | Kind::Bluetooth) {
            kind = Kind::Microphone;
        }
        said.push(node.description.clone());
        out.push(Choice {
            key: node.name.clone(),
            name: node.name.clone(),
            label: node.description.clone(),
            detail: None,
            kind,
            card: node.card,
            port: None,
            node: Some(i),
            active: true,
            default: node.default,
            available: true,
        });
    }
    tell_apart(cards, &mut out, &said);
    out
}

fn twins(choices: &[Choice], i: usize) -> Vec<usize> {
    (0..choices.len())
        .filter(|&j| choices[j].label == choices[i].label)
        .collect()
}

/// Two lines must not read the same: the port's own words on one card, the
/// card's name as a second line across cards.
fn tell_apart(cards: &[Card], choices: &mut [Choice], said: &[String]) {
    for i in 0..choices.len() {
        let same = twins(choices, i);
        if same.len() > 1
            && same.iter().all(|&j| choices[j].card == choices[i].card)
            && same
                .iter()
                .all(|&j| same.iter().all(|&k| j == k || said[j] != said[k]))
        {
            for j in same {
                choices[j].label = said[j].clone();
            }
        }
    }
    let labels: Vec<String> = choices.iter().map(|c| c.label.clone()).collect();
    for (i, c) in choices.iter_mut().enumerate() {
        if labels.iter().filter(|l| **l == labels[i]).count() > 1 {
            c.detail = c
                .card
                .and_then(|at| cards.iter().find(|card| card.index == at))
                .map(|card| card.description.clone());
        }
    }
}

/// What to use now that the list changed, or `None` to leave it to the sound
/// server. `current` is what was in use before the change; `chosen` what the
/// person picked, newest first; `recent` what was in use before, newest first.
pub fn follow(
    before: &[Choice],
    after: &[Choice],
    current: Option<&str>,
    chosen: &[String],
    recent: &[String],
) -> Option<String> {
    let there = |key: &str| after.iter().any(|c| c.key == key && c.available);
    let current = current?;
    if !there(current) {
        // Unplugged: back to the one before.
        return recent
            .iter()
            .chain(chosen)
            .find(|k| *k != current && there(k))
            .cloned();
    }
    let arrived: Vec<&Choice> = after
        .iter()
        .filter(|c| c.available && !c.kind.personal())
        .filter(|c| !before.iter().any(|b| b.available && b.key == c.key))
        .collect();
    if arrived.is_empty() {
        return None;
    }
    let rank = |key: &str| chosen.iter().position(|k| k == key).unwrap_or(usize::MAX);
    // Something new takes over only if the person chose it over what plays now.
    let best = arrived.iter().min_by_key(|c| rank(&c.key))?;
    if rank(&best.key) < rank(current) {
        Some(best.key.clone())
    } else {
        Some(current.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(name: &str, kind: PortType, available: bool, profiles: &[&str]) -> CardPort {
        CardPort {
            name: name.into(),
            description: name.into(),
            kind,
            input: matches!(kind, PortType::Mic),
            available,
            priority: 100,
            profiles: profiles.iter().map(|p| (*p).to_owned()).collect(),
            monitor: None,
        }
    }

    fn profile(name: &str, priority: u32) -> Profile {
        Profile {
            name: name.into(),
            available: true,
            priority,
        }
    }

    fn node(name: &str, card: u32, ports: &[(&str, PortType)], default: bool) -> Node {
        Node {
            name: name.into(),
            description: "Built-in Audio Analog Stereo".into(),
            card: Some(card),
            ports: ports.iter().map(|p| (p.0.to_owned(), p.1)).collect(),
            active_port: ports.first().map(|p| p.0.to_owned()),
            default,
            ..Node::default()
        }
    }

    /// The i3-3220: classic HDA, HDMI on the same card but in another profile.
    fn i3() -> (Card, Vec<Node>) {
        let analog = "output:analog-stereo+input:analog-stereo";
        let hdmi = "output:hdmi-stereo+input:analog-stereo";
        let card = Card {
            index: 0,
            name: "alsa_card.pci-0000_00_1b.0".into(),
            description: "Built-in Audio".into(),
            bus: "pci".into(),
            active: analog.into(),
            profiles: vec![
                profile("off", 0),
                profile(analog, 6565),
                profile(hdmi, 5965),
                profile("output:hdmi-stereo", 5900),
                profile("pro-audio", 1),
            ],
            ports: vec![
                port("analog-output-lineout", PortType::Line, false, &[analog]),
                port(
                    "hdmi-output-0",
                    PortType::Hdmi,
                    true,
                    &[hdmi, "output:hdmi-stereo"],
                ),
                port("analog-input-rear-mic", PortType::Mic, true, &[analog, hdmi]),
            ],
            ..Card::default()
        };
        let nodes = vec![node(
            "alsa_output.analog-stereo",
            0,
            &[("analog-output-lineout", PortType::Line)],
            true,
        )];
        (card, nodes)
    }

    /// Meteor Lake with UCM: speaker and headphones are different profiles,
    /// three HDMI sinks are in both.
    fn meteor(headphones: bool, screen: bool) -> (Card, Vec<Node>) {
        let spk = "HiFi (HDMI1, HDMI2, HDMI3, Mic1, Speaker)";
        let head = "HiFi (HDMI1, HDMI2, HDMI3, Headphones, Mic1)";
        let mut ports = vec![
            port("[Out] Speaker", PortType::Speaker, true, &[spk]),
            port("[Out] Headphones", PortType::Headphones, headphones, &[head]),
            port("[In] Mic1", PortType::Mic, true, &[spk, head]),
        ];
        let mut nodes = vec![node(
            "alsa_output.Speaker",
            0,
            &[("[Out] Speaker", PortType::Speaker)],
            true,
        )];
        for i in 1..=3 {
            let name = format!("[Out] HDMI{i}");
            let mut p = port(&name, PortType::Hdmi, screen && i == 1, &[spk, head]);
            if screen && i == 1 {
                p.monitor = Some("SONY TV".into());
            }
            ports.push(p);
            nodes.push(node(
                &format!("alsa_output.HDMI{i}"),
                0,
                &[(name.as_str(), PortType::Hdmi)],
                false,
            ));
        }
        let card = Card {
            index: 0,
            name: "alsa_card.sof".into(),
            description: "Meteor Lake-P HD Audio Controller".into(),
            bus: "pci".into(),
            active: spk.into(),
            profiles: vec![profile(spk, 8000), profile(head, 8100)],
            ports,
            ..Card::default()
        };
        (card, nodes)
    }

    fn labels(list: &[Choice]) -> Vec<&str> {
        list.iter().map(|c| c.label.as_str()).collect()
    }

    fn keys(list: &[Choice]) -> Vec<String> {
        list.iter().map(|c| c.key.clone()).collect()
    }

    #[test]
    fn hdmi_in_another_profile_is_offered() {
        let (card, nodes) = i3();
        let out = list(std::slice::from_ref(&card), &nodes, false);
        // The unplugged line out stays only because it is in use.
        assert_eq!(labels(&out), ["Line out", "HDMI"]);
        assert_eq!(out[1].node, None);
        assert_eq!(out[0].name, "alsa_output.analog-stereo");
        assert!(out[0].default && !out[0].available);
        // The microphone stays when switching to it.
        assert_eq!(
            best_profile(&card, "hdmi-output-0", Some("analog-input-rear-mic")).as_deref(),
            Some("output:hdmi-stereo+input:analog-stereo")
        );
        assert_eq!(best_profile(&card, "no-such-port", None), None);
    }

    #[test]
    fn a_screen_is_named_and_the_speaker_stays() {
        let (card, nodes) = meteor(false, true);
        let out = list(std::slice::from_ref(&card), &nodes, false);
        assert_eq!(labels(&out), ["HDMI: SONY TV", "Speaker"]);
        assert!(out.iter().all(|c| c.detail.is_none()));
        assert_eq!(out[1].name, "alsa_output.Speaker");

        let (card, nodes) = meteor(true, false);
        let out = list(std::slice::from_ref(&card), &nodes, false);
        assert_eq!(labels(&out), ["Headphones", "Speaker"]);
        assert_eq!(out[0].node, None);
    }

    #[test]
    fn screens_without_a_name_are_numbered() {
        let (mut card, nodes) = meteor(false, false);
        for p in &mut card.ports {
            p.available = true;
        }
        let out = list(&[card], &nodes, false);
        for n in ["HDMI 1", "HDMI 2", "HDMI 3"] {
            assert!(labels(&out).contains(&n), "{:?}", labels(&out));
        }
    }

    #[test]
    fn two_cards_with_a_speaker_each_say_which() {
        let (card, nodes) = meteor(false, false);
        let mut other = card.clone();
        other.index = 1;
        other.name = "alsa_card.other".into();
        other.description = "Dock Audio".into();
        let out = list(&[card, other], &nodes, false);
        let speakers: Vec<_> = out.iter().filter(|c| c.label == "Speaker").collect();
        assert_eq!(speakers.len(), 2);
        assert_eq!(speakers[1].detail.as_deref(), Some("Dock Audio"));
    }

    #[test]
    fn a_screen_takes_the_sound_only_if_it_was_chosen() {
        let outputs = |screen, headphones| {
            let (card, nodes) = meteor(headphones, screen);
            list(&[card], &nodes, false)
        };
        let alone = outputs(false, false);
        let with_tv = outputs(true, false);
        let speaker = alone[0].key.clone();
        let tv = with_tv
            .iter()
            .find(|c| c.label == "HDMI: SONY TV")
            .unwrap()
            .key
            .clone();
        // Never chosen: the speaker keeps playing.
        assert_eq!(
            follow(&alone, &with_tv, Some(&speaker), &[], &[]),
            Some(speaker.clone())
        );
        // Chosen for this television before: it plays there again.
        assert_eq!(
            follow(
                &alone,
                &with_tv,
                Some(&speaker),
                std::slice::from_ref(&tv),
                &[]
            ),
            Some(tv.clone())
        );
        // The speaker chosen after it: stays.
        let chosen = [speaker.clone(), tv.clone()];
        assert_eq!(
            follow(&alone, &with_tv, Some(&speaker), &chosen, &[]),
            Some(speaker.clone())
        );
        // Unplugged while playing there: back to what played before.
        assert_eq!(
            follow(
                &with_tv,
                &alone,
                Some(&tv),
                std::slice::from_ref(&tv),
                std::slice::from_ref(&speaker)
            ),
            Some(speaker.clone())
        );
        // Nothing changed: nothing to do.
        assert_eq!(keys(&alone), keys(&outputs(false, false)));
        assert_eq!(follow(&alone, &alone, Some(&speaker), &[], &[]), None);
    }
}
