//! `nexus-installer probe|plan|apply`. JSON in, JSON lines out. Needs root.

use nexus_installer::answers::{Answers, Secrets};
use nexus_installer::apply::{apply, preflight};
use nexus_installer::plan::{add_choices, plan, Plan, Refusal};
use nexus_installer::{probe, sys};
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::process::ExitCode;

const USAGE: &str = "usage: nexus-installer [--log FILE] probe
       nexus-installer [--log FILE] plan --answers FILE|-
       nexus-installer [--log FILE] apply --plan FILE --confirm TOKEN   (secrets as JSON on stdin)";

fn emit(value: &Value) {
    // The reader may be gone; the install goes on.
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn read_json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    let text = if path == "-" {
        sys::read_stdin()?.to_string()
    } else {
        std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?
    };
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

fn refusal(r: &Refusal) -> ExitCode {
    sys::log(&format!("refused ({}): {}", r.code, r.message));
    emit(&json!({ "error": r }));
    ExitCode::from(2)
}

fn command(args: &[String]) -> Result<ExitCode, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["probe"] => {
            let mut facts = probe::probe()?;
            add_choices(&mut facts);
            emit(&serde_json::to_value(facts).map_err(|e| e.to_string())?);
        }
        ["plan", "--answers", file] => {
            let answers: Answers = read_json(file)?;
            if let Err(message) = answers.check().and_then(|()| preflight(&answers)) {
                return Ok(refusal(&Refusal {
                    code: "answers",
                    message,
                }));
            }
            match plan(&probe::probe()?, &answers) {
                Ok(p) => emit(&serde_json::to_value(p).map_err(|e| e.to_string())?),
                Err(r) => return Ok(refusal(&r)),
            }
        }
        ["apply", "--plan", file, "--confirm", token] => {
            if *file == "-" {
                return Err("the plan must be a file; stdin carries the passwords".into());
            }
            let wanted: Plan = read_json(file)?;
            let secrets: Secrets = serde_json::from_str(&sys::read_stdin()?)
                // Never echo what was read.
                .map_err(|_| {
                    "stdin must be {\"password\": ..., \"passphrase\": ...}".to_string()
                })?;
            if *token != wanted.token {
                return Ok(refusal(&Refusal {
                    code: "confirm",
                    message: "The confirmation does not match the plan.".into(),
                }));
            }
            // Plan again from the disk as it is now. Nothing from the file is
            // trusted except the answers; the result must be identical.
            let facts = probe::probe()?;
            let fresh = match plan(&facts, &wanted.answers) {
                Ok(p) if p.token == wanted.token => p,
                Ok(_) => return Ok(refusal(&Refusal { code: "changed", message: "The disk changed since this plan was made. Make a new plan. Nothing was changed.".into() })),
                Err(r) => return Ok(refusal(&r)),
            };
            let progress = |step: &str, percent: u8, message: &str| {
                emit(
                    &json!({ "event": "progress", "step": step, "percent": percent, "message": message }),
                );
            };
            match apply(&fresh, &facts, &secrets, &progress) {
                Ok(warnings) => {
                    emit(&json!({ "event": "done", "warnings": warnings, "others": fresh.keeps }))
                }
                Err(f) => {
                    emit(
                        &json!({ "event": "error", "message": f.message, "disk_state": f.disk_state, "log": sys::log_path() }),
                    );
                    return Ok(ExitCode::FAILURE);
                }
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut log = "/var/log/nexus-installer.log".to_string();
    if args.first().is_some_and(|a| a == "--log") && args.len() > 1 {
        log = args.remove(1);
        args.remove(0);
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    if !status.lines().any(|l| l.starts_with("Uid:\t0\t0")) {
        eprintln!("nexus-installer must run as root in the NexusOS live system.\n{USAGE}");
        return ExitCode::FAILURE;
    }
    // A private mount namespace: whatever happens to us, no mounts stay behind.
    if std::env::var_os("NEXUS_INSTALLER_NS").is_none() {
        // Not "/proc/self/exe": that would name unshare itself.
        let me = std::env::current_exe().unwrap_or_else(|_| "/usr/bin/nexus-installer".into());
        let e = std::process::Command::new("unshare")
            .args(["--mount", "--propagation", "private"])
            .arg(me)
            .args(["--log", &log])
            .args(&args)
            .env("NEXUS_INSTALLER_NS", "1")
            .exec();
        eprintln!("cannot start unshare: {e}");
        return ExitCode::FAILURE;
    }
    if let Err(e) = sys::open_log(&log) {
        eprintln!("cannot open the log {log}: {e}");
        return ExitCode::FAILURE;
    }
    command(&args).unwrap_or_else(|message| {
        sys::log(&message);
        emit(&json!({ "event": "error", "message": message, "disk_state": "Nothing was changed.", "log": log }));
        ExitCode::FAILURE
    })
}
