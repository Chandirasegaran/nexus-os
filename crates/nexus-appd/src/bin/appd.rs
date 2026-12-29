//! `nexus-appd`. Without arguments: the D-Bus service, as root. The words below
//! are for root too (the boot units and the tests); `plan` needs no root.
//!   repair | undo [--boot] | boot-good | status | plan JOB
//!   run JOB [--without-undo] | refresh | inspect FILE
//!   check | download | tonight | schedule | choices JSON | offer
//!   after-going-back | restore-make | restore-go N back|forward | restore-remove N

use nexus_appd::{service, work};
use std::process::ExitCode;

fn print(value: &impl serde::Serialize) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string(value).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn job(text: &str) -> Result<work::Job, String> {
    serde_json::from_str(text).map_err(|_| "not a job".to_owned())
}

fn run(args: &[&str]) -> Result<(), String> {
    let w = work::Work::default();
    let mut say = |percent: u32, words: &str| println!("{percent:3}% {words}");
    if let ["plan", what] = args {
        return print(&w.plan(&job(what)?).map_err(|e| e.to_string())?);
    }
    if args == ["offer"] {
        return print(&nexus_appd::update::offer::offer()?);
    }
    if !rustix::process::geteuid().is_root() {
        return Err("only for root".into());
    }
    // A job must not be cut off by a stop: caught, and left alone, until done.
    let _stop = match args {
        [] | ["status"] => None,
        _ => Some(service::hold_stop()?),
    };
    match args {
        [] => service::serve(),
        ["repair"] => w
            .repair(&mut say)
            .map(|words| println!("{words}"))
            .map_err(|e| e.to_string()),
        ["undo"] => w.take_back(&mut say).map_err(|e| e.to_string()),
        // From the boot menu: finish what is unfinished, then go back.
        ["undo", "--boot"] => {
            println!("Undoing the last update. Do not switch the computer off.");
            let r = w.take_back(&mut say).map_err(|e| e.to_string());
            match &r {
                Ok(()) => println!("Done. Restarting."),
                Err(e) => println!("It could not be undone: {e}\nRestarting."),
            }
            std::thread::sleep(std::time::Duration::from_secs(5));
            r
        }
        // The hourly timer: what was set for tonight, and fixes by themselves.
        ["tonight"] => w
            .tonight(&mut say)
            .map(|done| println!("{done:?}"))
            .map_err(|e| e.to_string()),
        ["check"] => print(&w.check(false).map_err(|e| e.to_string())?),
        ["download"] => w.download(&mut say).map_err(|e| e.to_string()),
        ["schedule"] => w.schedule(true).map_err(|e| e.to_string()),
        ["choices", json] => {
            let c = serde_json::from_str(json).map_err(|_| "not choices".to_owned())?;
            w.set_choices(&c).map_err(|e| e.to_string())
        }
        ["restore-make"] => w.restore_make(&mut say).map_err(|e| e.to_string()),
        ["restore-go", id, way @ ("back" | "forward")] => {
            let id = nexus_restore::parse_id(id).ok_or("that is no restore point")?;
            w.restore_go(id, *way == "back").map_err(|e| e.to_string())
        }
        ["restore-remove", id] => {
            let id = nexus_restore::parse_id(id).ok_or("that is no restore point")?;
            w.restore_remove(id).map_err(|e| e.to_string())
        }
        // The first start after going back or forward (nexus-restore-first).
        ["after-going-back"] => {
            if w.after_going_back().map_err(|e| e.to_string())? {
                println!("Starting once more, with this system's kernel.");
                std::process::Command::new("/usr/bin/systemctl")
                    .args(["--no-block", "reboot"])
                    .status()
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        ["boot-good"] => w.boot_good().map_err(|e| e.to_string()),
        ["status"] => print(&w.status()),
        ["refresh"] => w.refresh(&mut say).map_err(|e| e.to_string()),
        ["run", what] => w.run(&job(what)?, false, &mut say).map_err(|e| e.to_string()),
        ["run", what, "--without-undo"] => {
            w.run(&job(what)?, true, &mut say).map_err(|e| e.to_string())
        }
        ["inspect", file] => {
            let file = std::fs::File::open(file).map_err(|e| e.to_string())?;
            print(&w.inspect(file, 0).map_err(|e| e.to_string())?)
        }
        _ => Err(
            "usage: nexus-appd [repair|undo|boot-good|status|refresh|plan JOB|run JOB|inspect FILE]"
                .into(),
        ),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexus-appd: {e}");
            ExitCode::FAILURE
        }
    }
}
