//! `nexus-restore boot --root DIR [--back N]`: what the start-up file runs, and
//! nothing else. It is small because it is in the start-up file of every
//! restore point. Everything else is `nexus-appd`'s (see docs/upgrades.md).
#![forbid(unsafe_code)]

use nexus_restore::{Root, flip, flip::Outcome, parse_id};
use std::{path::Path, process::ExitCode};

fn run(args: &[&str]) -> Result<Outcome, String> {
    let (root, asked) = match args {
        ["boot", "--root", root] => (root, None),
        ["boot", "--root", root, "--back", id] => {
            (root, Some(parse_id(id).ok_or("that is no restore point")?))
        }
        _ => return Err("usage: nexus-restore boot --root DIR [--back N]".into()),
    };
    let root = Root::new(Path::new(root)).map_err(|e| e.to_string())?;
    let mut shown = ("", u32::MAX);
    let done = flip::boot(
        &root,
        asked,
        &mut |percent, what| {
            let what = match what {
                "verify" => "Looking at the restore point",
                "exchange" => "Changing the system",
                _ => return,
            };
            // A line every ten percent: the console may be a slow one.
            if shown != (what, percent / 10) {
                shown = (what, percent / 10);
                println!("{what}: {percent} %");
            }
        },
        &mut || Ok(()),
    )
    .map_err(|e| e.to_string());
    // Also when nothing was left to do: a power cut may have come just before.
    let running = rustix::system::uname().release().to_string_lossy().into_owned();
    if let Err(e) = flip::lend_modules(&root, &running) {
        eprintln!("nexus-restore: {e}");
    }
    done
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(Outcome::Nothing) => ExitCode::SUCCESS,
        Ok(_) => {
            println!("Done. Your files were not changed.");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("nexus-restore: {e}");
            ExitCode::FAILURE
        }
    }
}
