//! `nexus-system-demo [service ...]`: state and events as JSON lines on
//! standard output, commands as JSON lines on standard input, for tests.
//! `{"svc":"network","cmd":"scan"}`; `{"cmd":"quit"}` ends it.

use std::io::{BufRead, Write};

use nexus_system::{
    Handle, Update, audio, bluetooth, hotspot, media, network, power, screens, sounds,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

fn print(value: Value) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{value}").and_then(|_| out.flush()).is_err() {
        std::process::exit(0);
    }
}

type Send = Box<dyn Fn(Value)>;

fn attach<S, C, E>(name: &'static str, handle: Handle<S, C, E>) -> Send
where
    S: PartialEq + Serialize + std::marker::Send + Sync + 'static,
    C: DeserializeOwned + 'static,
    E: Clone + Serialize + std::marker::Send + 'static,
{
    let updates = handle.updates();
    std::thread::spawn(move || {
        while let Ok(update) = updates.recv_blocking() {
            print(match update {
                Update::State(state) => json!({ "svc": name, "state": state }),
                Update::Event(event) => json!({ "svc": name, "event": event }),
            });
        }
    });
    Box::new(move |value| match serde_json::from_value::<C>(value) {
        Ok(command) => handle.send(command),
        Err(e) => print(json!({ "svc": name, "error": e.to_string() })),
    })
}

struct Sounds(sounds::Effects);

fn report(cue: &sounds::Cue, outcome: sounds::Outcome) {
    match outcome {
        sounds::Outcome::Playing(path, done) => {
            print(
                json!({ "svc": "sounds", "cue": cue.event, "output": cue.output, "playing": path }),
            );
            let event = cue.event;
            std::thread::spawn(move || match done.recv_blocking() {
                Ok(Ok(latency)) => print(json!({
                    "svc": "sounds",
                    "played": event,
                    "start_ms": latency.as_micros() as f64 / 1000.0,
                })),
                Ok(Err(e)) => print(json!({ "svc": "sounds", "error": e })),
                Err(_) => {}
            });
        }
        other => print(json!({
            "svc": "sounds",
            "cue": cue.event,
            "decision": format!("{other:?}"),
        })),
    }
}

impl Sounds {
    fn command(&self, value: &Value) {
        if let Some(dnd) = value["dnd"].as_bool() {
            let context = sounds::Context {
                do_not_disturb: dnd,
                ..Default::default()
            };
            if let Err(e) = sounds::set_context(context) {
                print(json!({ "svc": "sounds", "error": e.to_string() }));
            }
        }
        let Ok(event) = serde_json::from_value::<sounds::Event>(value["event"].clone()) else {
            print(json!({ "svc": "sounds", "error": "unknown event" }));
            return;
        };
        match value["cmd"].as_str().unwrap_or_default() {
            "variants" => print(json!({
                "svc": "sounds",
                "variants": self.0.variants(event),
                "chosen": self.0.chosen(event),
            })),
            "choose" => {
                let choice = if let Some(id) = value["variant"].as_str() {
                    sounds::Choice::Sound(id.into())
                } else if let Some(file) = value["file"].as_str() {
                    sounds::Choice::File(file.into())
                } else {
                    sounds::Choice::None
                };
                match self.0.choose(event, choice) {
                    Ok(()) => print(json!({ "svc": "sounds", "chosen": self.0.chosen(event) })),
                    Err(e) => print(json!({ "svc": "sounds", "error": e.to_string() })),
                }
            }
            "preview" => {
                let id = value["variant"].as_str().unwrap_or_default();
                match self.0.preview(event, id) {
                    Some(done) => {
                        let ended = done.recv_blocking().map(|r| r.map(|_| ()));
                        print(
                            json!({ "svc": "sounds", "previewed": id, "ok": matches!(ended, Ok(Ok(()))) }),
                        );
                    }
                    None => print(json!({ "svc": "sounds", "error": "no such sound" })),
                }
            }
            _ => {
                let asked = std::time::Instant::now();
                let outcome = self.0.play(event);
                let call_ms = asked.elapsed().as_micros() as f64 / 1000.0;
                print(json!({ "svc": "sounds", "asked": event, "call_ms": call_ms }));
                report(&event.into(), outcome);
            }
        }
    }
}

fn screens_command(value: &Value) {
    let monitors: Vec<screens::Monitor> =
        serde_json::from_value(value["monitors"].clone()).unwrap_or_default();
    match serde_json::from_value::<screens::Projection>(value["projection"].clone()) {
        Ok(projection) => print(json!({
            "svc": "screens",
            "layout": screens::arrange(&monitors, projection),
            "now": screens::projection_of(&monitors),
        })),
        Err(e) => print(json!({ "svc": "screens", "error": e.to_string() })),
    }
}

fn main() {
    let mut wanted: Vec<String> = std::env::args().skip(1).collect();
    if wanted.is_empty() {
        wanted = [
            "network",
            "hotspot",
            "bluetooth",
            "audio",
            "media",
            "power",
            "sounds",
        ]
        .map(String::from)
        .to_vec();
    }
    let mut services: Vec<(String, Send)> = Vec::new();
    let mut sound = None;
    let mut sources = sounds::Sources::default();
    let mut radios = (None, None);
    for name in &wanted {
        let send = match name.as_str() {
            "network" => {
                let handle = network::start();
                sources.network = Some(handle.updates());
                radios.0 = Some(handle.clone());
                attach::<network::State, network::Command, _>("network", handle)
            }
            "hotspot" => attach::<hotspot::State, hotspot::Command, _>("hotspot", hotspot::start()),
            "bluetooth" => {
                let handle = bluetooth::start();
                sources.bluetooth = Some(handle.updates());
                radios.1 = Some(handle.clone());
                attach::<bluetooth::State, bluetooth::Command, _>("bluetooth", handle)
            }
            "audio" => {
                let handle = audio::start();
                sources.audio = Some(handle.updates());
                attach::<audio::State, audio::Command, _>("audio", handle)
            }
            "media" => attach::<media::State, media::Command, _>("media", media::start()),
            "power" => {
                let handle = power::start();
                sources.power = Some(handle.updates());
                attach::<power::State, power::Command, _>("power", handle)
            }
            "sounds" => {
                sound = Some(Sounds(sounds::Effects::start()));
                continue;
            }
            other => {
                eprintln!("unknown service {other}");
                continue;
            }
        };
        services.push((name.clone(), send));
    }
    if let Some(Sounds(effects)) = &sound {
        sounds::follow(effects, sources, report);
    }
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                print(json!({ "error": e.to_string() }));
                continue;
            }
        };
        if value["cmd"] == "quit" {
            break;
        }
        let svc = value["svc"].as_str().unwrap_or_default().to_string();
        match svc.as_str() {
            "sounds" => {
                if let Some(s) = &sound {
                    s.command(&value);
                }
            }
            "screens" => screens_command(&value),
            "airplane" => match &radios {
                (Some(network), Some(bluetooth)) => {
                    nexus_system::set_airplane(network, bluetooth, value["on"] == true);
                }
                _ => print(json!({ "error": "airplane needs network and bluetooth" })),
            },
            _ => match services.iter().find(|s| s.0 == svc) {
                Some((_, send)) => send(value),
                None => print(json!({ "error": format!("no service {svc}") })),
            },
        }
    }
}
