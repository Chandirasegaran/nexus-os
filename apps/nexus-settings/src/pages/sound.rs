use super::{Fx, Msg, State as Shared};
use crate::rows::{Control, Group, Row, Value, group};
use iced::Task;
use nexus_system::{
    Handle, Update,
    audio::{self, Target},
    sounds::{self, Choice, Effects},
};

type Audio = Handle<audio::State, audio::Command, audio::Event>;

/// A system sound: what it is for, what can be chosen, what is.
type Sounding = (sounds::Event, Vec<(String, String)>, Choice);

#[derive(Default)]
pub struct State {
    audio: Option<Audio>,
    effects: Option<Effects>,
    /// Each event with its sounds: the theme's id and our name for it.
    events: Vec<Sounding>,
    level: u32,
}

/// Our name for a system event.
fn title(e: sounds::Event) -> String {
    let id = e.id().replace('-', " ");
    let mut chars = id.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

fn read_events(effects: &Effects) -> Vec<Sounding> {
    sounds::Event::ALL
        .iter()
        .map(|&e| {
            let variants = effects
                .variants(e)
                .into_iter()
                .map(|v| (v.id, v.name))
                .collect();
            (e, variants, effects.chosen(e))
        })
        .filter(|(_, v, _): &(_, Vec<(String, String)>, _)| !v.is_empty())
        .collect()
}

/// Listen to the sound service, without the microphone's level.
pub fn start(s: &mut Shared, fx: &mut Fx) {
    s.sound.audio.get_or_insert_with(|| {
        let handle = audio::start();
        fx.task(Task::run(handle.updates(), Msg::Audio));
        handle
    });
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
    let sound = &mut s.sound;
    let handle = sound.audio.get_or_insert_with(|| {
        let handle = audio::start();
        fx.task(Task::run(handle.updates(), Msg::Audio));
        handle
    });
    handle.send(audio::Command::Meter {
        on: true,
        input: true,
    });
    let effects = sound.effects.get_or_insert_with(Effects::start);
    sound.events = read_events(effects);
}

/// The microphone is only listened to while its level is on screen.
pub fn leave(s: &mut Shared) {
    if let Some(a) = &s.sound.audio {
        a.send(audio::Command::Meter {
            on: false,
            input: true,
        });
    }
    s.sound.level = 0;
}

pub fn update(s: &mut Shared, update: Update<audio::State, audio::Event>) {
    if let Update::Event(audio::Event::Level { peak }) = update {
        // Loudness is heard by ratio: the root spreads quiet sounds out.
        s.sound.level = (peak.clamp(0.0, 1.0).sqrt() * 100.0) as u32;
    }
}

fn device_rows(
    prefix: &str,
    name: &str,
    volume_name: &str,
    devices: &[audio::Device],
    volume_id: &str,
) -> Vec<Row> {
    let Some(at) = devices.iter().position(|d| d.default).or(Some(0)) else {
        return Vec::new();
    };
    let Some(d) = devices.get(at) else {
        return Vec::new();
    };
    vec![
        Row::list(
            prefix,
            name,
            devices
                .iter()
                .map(|d| match &d.detail {
                    Some(card) => format!("{} ({card})", d.description),
                    None => d.description.clone(),
                })
                .collect(),
            Some(at),
        ),
        Row::slider(volume_id, volume_name, d.volume.min(100), 0, 100, 5, " %").help(if d.muted {
            "Muted."
        } else {
            ""
        }),
        Row::toggle(format!("{prefix}-mute"), format!("Mute {prefix}"), d.muted),
    ]
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let sound = &s.sound;
    let Some(audio) = &sound.audio else {
        return Vec::new();
    };
    let state = audio.state();
    if !state.available {
        return vec![group(
            "",
            vec![Row::info(
                "output",
                "Sound",
                "The sound service is not running",
            )],
        )];
    }
    let mut output = device_rows(
        "output",
        "Output device",
        "Volume",
        &state.outputs,
        "volume",
    );
    if sound.effects.is_some() {
        output.push(Row::button("test", "Test sound", "Play"));
    }
    let mut input = device_rows(
        "input",
        "Input device",
        "Input volume",
        &state.inputs,
        "input-volume",
    );
    if !input.is_empty() {
        input.push(
            Row::new("meter", "Test your microphone", Control::Meter(sound.level))
                .help("Speak: the bar moves."),
        );
    }
    let apps = if state.apps.is_empty() {
        vec![Row::info(
            "app-volumes",
            "Volume of each app",
            "Nothing is playing",
        )]
    } else {
        state
            .apps
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let id = if i == 0 {
                    "app-volumes".to_owned()
                } else {
                    format!("app:{}", a.index)
                };
                Row::slider(&id, &a.name, a.volume.min(100), 0, 100, 5, " %")
            })
            .collect()
    };
    let mut system = Vec::new();
    for (e, variants, chosen) in &sound.events {
        let mut names: Vec<String> = variants.iter().map(|v| v.1.clone()).collect();
        let at = match chosen {
            Choice::Theme => variants
                .iter()
                .position(|v| v.0 == e.sound_name())
                .or(Some(0)),
            Choice::Sound(id) => variants.iter().position(|v| v.0 == *id),
            Choice::None => Some(names.len()),
            Choice::File(_) => None,
        };
        names.push("Off".into());
        let (id, name) = if *e == sounds::Event::Startup {
            ("startup-sound".to_owned(), "Start-up sound".to_owned())
        } else {
            (format!("event:{}", e.id()), title(*e))
        };
        system.push(Row::list(id, name, names, at));
    }
    if let Some(at) = system.iter().position(|r| r.id == "startup-sound") {
        let row = system.remove(at);
        system.insert(0, row);
    }
    if !system.is_empty() {
        system.insert(
            0,
            Row::slider(
                "system-sounds",
                "System sounds",
                u32::from(sounds::scheme().volume.min(100)),
                0,
                100,
                10,
                " %",
            )
            .help("How loud the desktop's own sounds are."),
        );
    }
    vec![
        group("Output", output),
        group("Input", input),
        group("Apps", apps),
        group("System sounds", system),
    ]
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    let Some(audio) = s.sound.audio.clone() else {
        return;
    };
    let state = audio.state();
    let default = |d: &[audio::Device]| {
        d.iter()
            .find(|d| d.default)
            .or_else(|| d.first())
            .map(|d| (d.name.clone(), d.muted))
    };
    let out = default(&state.outputs);
    let into = default(&state.inputs);
    match (id, value) {
        ("output", Value::Pick(i)) => {
            if let Some(d) = state.outputs.get(i) {
                audio.send(audio::Command::SetDefault {
                    target: Target::Output(d.name.clone()),
                });
            }
        }
        ("input", Value::Pick(i)) => {
            if let Some(d) = state.inputs.get(i) {
                audio.send(audio::Command::SetDefault {
                    target: Target::Input(d.name.clone()),
                });
            }
        }
        ("volume", Value::Number(v)) => {
            if let Some((name, _)) = out {
                audio.send(audio::Command::SetVolume {
                    target: Target::Output(name),
                    percent: v,
                });
            }
        }
        ("input-volume", Value::Number(v)) => {
            if let Some((name, _)) = into {
                audio.send(audio::Command::SetVolume {
                    target: Target::Input(name),
                    percent: v,
                });
            }
        }
        ("output-mute", _) => {
            if let Some((name, muted)) = out {
                audio.send(audio::Command::SetMute {
                    target: Target::Output(name),
                    muted: !muted,
                });
            }
        }
        ("input-mute", _) => {
            if let Some((name, muted)) = into {
                audio.send(audio::Command::SetMute {
                    target: Target::Input(name),
                    muted: !muted,
                });
            }
        }
        ("test", _) => {
            if let Some(effects) = &s.sound.effects {
                let e = sounds::Event::Notification;
                if effects.preview(e, e.sound_name()).is_none() {
                    fx.say("No sound theme is installed");
                }
            }
        }
        ("system-sounds", Value::Number(v)) => {
            let mut scheme = sounds::scheme();
            scheme.volume = v.min(100) as _;
            if let Err(e) = sounds::save_scheme(&scheme) {
                fx.say(format!("Not saved: {e}"));
            }
        }
        ("app-volumes", Value::Number(v)) => {
            if let Some(a) = state.apps.first() {
                audio.send(audio::Command::SetVolume {
                    target: Target::App(a.index),
                    percent: v,
                });
            }
        }
        (_, Value::Number(v)) => {
            if let Some(index) = id.strip_prefix("app:").and_then(|i| i.parse().ok()) {
                audio.send(audio::Command::SetVolume {
                    target: Target::App(index),
                    percent: v,
                });
            }
        }
        (_, Value::Pick(i)) => {
            let name = if id == "startup-sound" {
                "startup"
            } else {
                id.strip_prefix("event:").unwrap_or_default()
            };
            let Some(effects) = &s.sound.effects else {
                return;
            };
            if let Some((e, variants, _)) = s.sound.events.iter().find(|x| x.0.id() == name) {
                let choice = variants
                    .get(i)
                    .map_or(Choice::None, |v| Choice::Sound(v.0.clone()));
                if let Err(err) = effects.choose(*e, choice) {
                    fx.say(format!("Not saved: {err}"));
                }
                if let Some(v) = variants.get(i) {
                    effects.preview(*e, &v.0);
                }
            }
            s.sound.events = read_events(effects);
        }
        _ => {}
    }
}
