//! The engine, run as a program of its own (through `pkexec`): JSON in, JSON
//! lines out. `NEXUS_SETUP_ENGINE` names another command, for the tests.

use nexus_installer::answers::Answers;
use nexus_installer::plan::{Plan, Why};
use nexus_installer::probe::Probe;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};

fn command() -> Command {
    let set = std::env::var("NEXUS_SETUP_ENGINE").unwrap_or_default();
    let mut words: Vec<&str> = set.split_whitespace().collect();
    if words.is_empty() {
        words = vec!["pkexec", "/usr/bin/nexus-installer"];
    }
    let mut c = Command::new(words[0]);
    c.args(&words[1..]);
    c
}

/// Runs the engine once and returns its last line of JSON.
fn ask(args: &[&str], input: Option<&[u8]>) -> Result<Value, String> {
    let mut child = command()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("The installer could not be started: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.unwrap_or_default());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok())
        .ok_or_else(|| {
            let why = String::from_utf8_lossy(&out.stderr);
            format!(
                "The installer stopped without an answer. {}",
                why.lines().last().unwrap_or("")
            )
        })
}

/// A reply that is an error of the engine, in its words.
fn failed(v: &Value) -> Option<Why> {
    if let Some(e) = v.get("error") {
        return serde_json::from_value(e.clone()).ok();
    }
    (v["event"] == "error").then(|| Why {
        code: "error".into(),
        message: v["message"].as_str().unwrap_or("Unknown error").into(),
    })
}

pub fn probe() -> Result<Probe, String> {
    let v = ask(&["probe"], None)?;
    if let Some(e) = failed(&v) {
        return Err(e.message);
    }
    serde_json::from_value(v).map_err(|e| format!("The installer's answer was not understood: {e}"))
}

pub fn plan(answers: &Answers) -> Result<Plan, Why> {
    let fail = |message: String| Why {
        code: "engine".into(),
        message,
    };
    let text = serde_json::to_vec(answers).map_err(|e| fail(e.to_string()))?;
    let v = ask(&["plan", "--answers", "-"], Some(&text)).map_err(fail)?;
    if let Some(e) = failed(&v) {
        return Err(e);
    }
    serde_json::from_value(v).map_err(|e| fail(e.to_string()))
}

/// What happens while the engine works.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Progress {
        step: String,
        percent: u8,
        message: String,
    },
    Done {
        warnings: Vec<String>,
        others: Vec<String>,
    },
    Failed {
        message: String,
        disk_state: String,
    },
}

pub fn event(line: &str) -> Option<Event> {
    let v: Value = serde_json::from_str(line).ok()?;
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let list = |k: &str| {
        v[k].as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    };
    if let Some(e) = v.get("error") {
        return Some(Event::Failed {
            message: e["message"].as_str().unwrap_or("Unknown error").into(),
            disk_state: "Nothing was changed.".into(),
        });
    }
    Some(match v["event"].as_str()? {
        "progress" => Event::Progress {
            step: text("step"),
            percent: v["percent"].as_u64().unwrap_or(0).min(100) as u8,
            message: text("message"),
        },
        "done" => Event::Done {
            warnings: list("warnings"),
            others: list("others"),
        },
        "error" => Event::Failed {
            message: text("message"),
            disk_state: text("disk_state"),
        },
        _ => return None,
    })
}

/// Starts the install; events arrive on the channel, the last one `Done` or
/// `Failed`. The passwords go through the engine's stdin only.
pub fn apply(
    plan: &Plan,
    password: &str,
    passphrase: Option<&str>,
) -> async_channel::Receiver<Event> {
    let (tx, rx) = async_channel::unbounded();
    let dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
    let file = std::path::Path::new(&dir).join("nexus-setup-plan.json");
    let written = serde_json::to_vec(plan)
        .map_err(|e| e.to_string())
        .and_then(|b| nexus_config::write_atomic(&file, &b).map_err(|e| e.to_string()));
    let secrets = json!({ "password": password, "passphrase": passphrase }).to_string();
    let token = plan.token.clone();
    std::thread::spawn(move || {
        let lost = |message: String| Event::Failed {
            message,
            disk_state: "It is not known how far the installer got. Read its log before \
                         restarting; your other systems can be started from the computer's \
                         own boot menu."
                .into(),
        };
        let started = written.and_then(|()| {
            command()
                .args(["apply", "--plan"])
                .arg(&file)
                .args(["--confirm", &token])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())
        });
        let mut child = match started {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send_blocking(Event::Failed {
                    message: format!("The installer could not be started: {e}"),
                    disk_state: "Nothing was changed.".into(),
                });
                return;
            }
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(secrets.as_bytes());
        }
        let errors = child.stderr.take().map(|mut s| {
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = s.read_to_string(&mut text);
                text
            })
        });
        let mut ended = false;
        if let Some(out) = child.stdout.take() {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(e) = event(&line) {
                    ended |= !matches!(e, Event::Progress { .. });
                    let _ = tx.send_blocking(e);
                }
            }
        }
        let status = child
            .wait()
            .map_or_else(|e| e.to_string(), |s| s.to_string());
        let why = errors.and_then(|t| t.join().ok()).unwrap_or_default();
        if !ended {
            let _ = tx.send_blocking(lost(format!(
                "The installer stopped unexpectedly ({status}). {}",
                why.lines().last().unwrap_or("")
            )));
        }
        let _ = std::fs::remove_file(&file);
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_engines_lines() {
        assert_eq!(
            event(r#"{"event":"progress","step":"copy","percent":40,"message":"Copying"}"#),
            Some(Event::Progress {
                step: "copy".into(),
                percent: 40,
                message: "Copying".into()
            })
        );
        assert!(matches!(
            event(r#"{"event":"done","warnings":["w"],"others":["Windows 11"]}"#),
            Some(Event::Done { others, .. }) if others == ["Windows 11"]
        ));
        assert!(matches!(
            event(r#"{"error":{"code":"changed","message":"The disk changed."}}"#),
            Some(Event::Failed { disk_state, .. }) if disk_state == "Nothing was changed."
        ));
        assert_eq!(event("not json"), None);
    }
}
