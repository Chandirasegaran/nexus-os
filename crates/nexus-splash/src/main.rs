//! `nexus-splash`: see `nexus-splash help`.

use nexus_splash::colours::{Background, Colours, Rgb};
use nexus_splash::daemon::{self, boot, service, shutdown, vt};
use nexus_splash::{image, ipc};
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::os::unix::process::CommandExt;
use std::process::ExitCode;
use zeroize::Zeroizing;

const HELP: &str = "nexus-splash: the NexusOS boot and shutdown screen
  boot [--foreground]      start the boot screen (initramfs)
  milestone NAME           a boot step was reached
  newroot DIR              the real root file system is at DIR
  ask-password PROMPT      ask on the screen, print the answer
  deactivate               close the ring and let go of the screen
  quit [--text]            end the boot screen; --text shows the console
  ping                     is the boot screen showing?
  shutdown                 the shutdown and restart screen
  --updates                the update screen; reads 'number total' lines
  set-colours [--accent #RRGGBB] [--background follow|black|green|#RRGGBB] [--out FILE] [--grub DIR]
  colour-service           the D-Bus service org.nexusos.Splash1";

/// Starts the screen in the background and returns once it listens.
fn start_boot(foreground: bool) -> ExitCode {
    // A second one would find the socket taken.
    let Ok(listener) = ipc::listen() else {
        return ExitCode::FAILURE;
    };
    if foreground {
        boot::run(listener, || {});
        return ExitCode::SUCCESS;
    }
    let mut pipe = [0; 2];
    // SAFETY: plain pipe, fork and setsid before any thread exists.
    unsafe {
        if libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return ExitCode::FAILURE;
        }
        let mut read = std::fs::File::from_raw_fd(pipe[0]);
        let mut write = std::fs::File::from_raw_fd(pipe[1]);
        match libc::fork() {
            -1 => ExitCode::FAILURE,
            0 => {
                drop(read);
                libc::setsid();
                let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
                if null >= 0 {
                    for fd in 0..3 {
                        libc::dup2(null, fd);
                    }
                    libc::close(null);
                }
                boot::run(listener, move || {
                    let _ = write.write_all(b"1");
                });
                ExitCode::SUCCESS
            }
            _ => {
                drop(write);
                let mut byte = [0];
                if read.read_exact(&mut byte).is_ok() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
        }
    }
}

/// Sends a command; succeeds if the screen program answered `ok`.
fn command(line: &str) -> ExitCode {
    match ipc::send(line) {
        Ok(reply) if reply != "fail" => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

/// The answer is written only when it is whole. Failure means: ask some other
/// way.
fn ask_password(prompt: &str) -> ExitCode {
    let Ok(mut stream) = ipc::connect() else {
        return ExitCode::FAILURE;
    };
    let prompt = prompt.replace(['\n', '\r'], " ");
    if stream
        .write_all(format!("ask {prompt}\n").as_bytes())
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    // Room for the header and the longest answer, never reallocated.
    let mut reply = Zeroizing::new(vec![0u8; 1024]);
    let mut n = 0;
    loop {
        if let Some(end) = reply[..n].iter().position(|&b| b == b'\n') {
            let length = std::str::from_utf8(&reply[..end])
                .ok()
                .and_then(|h| h.strip_prefix("ok "))
                .and_then(|l| l.parse::<usize>().ok());
            let Some(length) = length.filter(|l| end + 1 + l <= reply.len()) else {
                return ExitCode::FAILURE;
            };
            if n >= end + 1 + length {
                // SAFETY: descriptor 1, not closed here: no buffer of the
                // standard library keeps a copy.
                let mut out = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(1) });
                return if out.write_all(&reply[end + 1..end + 1 + length]).is_ok() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                };
            }
        }
        match stream.read(&mut reply[n..]) {
            Ok(0) | Err(_) => {
                // The screen program died while asking: show the console.
                vt::force_text();
                return ExitCode::FAILURE;
            }
            Ok(read) => n += read,
        }
    }
}

fn set_colours(args: &[String]) -> Result<(), String> {
    let mut accent = None;
    let mut background = None;
    let mut out = None;
    let mut theme = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let value = args.next().ok_or_else(|| format!("{arg} needs a value"))?;
        match arg.as_str() {
            "--accent" => accent = Some(Rgb::parse(value).ok_or("the accent is not #RRGGBB")?),
            "--background" => {
                background =
                    Some(Background::parse(value).ok_or("follow, black, green or #RRGGBB")?);
            }
            "--out" => out = Some(value.clone()),
            "--grub" => theme = Some(value.clone()),
            _ => return Err(format!("unknown option {arg}")),
        }
    }
    let old = Colours::system();
    let colours = if accent.is_none() && background.is_none() {
        old
    } else {
        Colours::new(
            accent.unwrap_or(old.accent),
            background.unwrap_or(Background::Follow),
        )
    };
    let write = || -> std::io::Result<()> {
        // Files for an image being built, or else this system's own.
        if out.is_none() && theme.is_none() {
            return service::store(&colours);
        }
        if let Some(path) = &out {
            image::write_atomic(path.as_ref(), &image::cpio(&colours.to_conf(), None))?;
        }
        if let Some(dir) = &theme {
            nexus_splash::grub::write(dir.as_ref(), &colours, false)?;
        }
        Ok(())
    };
    write().map_err(|e| e.to_string())
}

/// Root daemons with `@` as the first letter of their name are left alone at
/// the very end of a shutdown.
fn survive_the_end() {
    if std::env::args_os()
        .next()
        .is_some_and(|a| a.as_encoded_bytes().starts_with(b"@"))
    {
        return;
    }
    let err = std::process::Command::new("/proc/self/exe")
        .arg0("@nexus-splash")
        .args(std::env::args_os().skip(1))
        .exec();
    daemon::log(&format!("cannot restart: {err}"));
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("boot") => start_boot(rest.first().is_some_and(|a| a == "--foreground")),
        Some("milestone") => command(&format!("milestone {}", rest.join(" "))),
        Some("newroot") => command(&format!("newroot {}", rest.join(" "))),
        Some("ask-password") => ask_password(rest.first().map_or("Password", String::as_str)),
        Some("deactivate") => command("deactivate"),
        Some("quit") => {
            let text = rest.first().is_some_and(|a| a == "--text");
            let done = command(if text { "quit text" } else { "quit" });
            if text && done == ExitCode::FAILURE {
                vt::force_text();
            }
            done
        }
        Some("ping") => match ipc::send("ping") {
            Ok(reply) if reply == "shown" => ExitCode::SUCCESS,
            _ => ExitCode::FAILURE,
        },
        // Run as a shutdown begins, before the session is stopped. A second
        // and a half at the most, then the shutdown goes on without us.
        Some("await-shutdown-screen") => {
            for _ in 0..150 {
                if std::path::Path::new(nexus_splash::SHUTDOWN_UP).exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            ExitCode::SUCCESS
        }
        Some("shutdown") => {
            survive_the_end();
            shutdown::run();
            ExitCode::SUCCESS
        }
        Some("updates" | "--updates") => {
            shutdown::updates();
            ExitCode::SUCCESS
        }
        Some("set-colours") => match set_colours(rest) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("nexus-splash: {e}");
                ExitCode::FAILURE
            }
        },
        Some("colour-service") => match service::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                daemon::log(&format!("colour service: {e}"));
                ExitCode::FAILURE
            }
        },
        _ => {
            println!("{HELP}");
            ExitCode::FAILURE
        }
    }
}
