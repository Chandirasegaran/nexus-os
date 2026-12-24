//! The NexusOS Snipping Tool and screen recorder.
//!
//! No command line can take a picture by itself: a start shows the frozen
//! screen, and a person chooses there. The one picture without a choice is that
//! of a key press, and the window manager vouches for each press once.

mod draw;
mod editor;
mod hold;
mod icons;
mod ops;
mod overlay;
mod places;
mod record;
mod take;
mod wl;

use overlay::{Chosen, Finish, Outcome, Shape, Start};
use places::Settings;
use nexus_portal::capture::{Client, Event};
use std::{
    io::Write,
    os::{fd::AsFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    sync::mpsc,
    time::Instant,
};
use take::{Area, Shot};
use wl::{Result, Wl};

fn main() -> ExitCode {
    let since = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let after = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
    };
    if has("--open") {
        return editor::run();
    }
    let done = if has("--now") && places::key_pressed() {
        now(after("--on").map(String::as_str))
    } else if has("--hold") {
        hold::run(
            after("--note").map(PathBuf::from),
            has("--saved"),
            has("--text"),
        )
    } else {
        pick(
            &Start {
                record: has("--record"),
                shape: if has("--full") || has("--now") {
                    Shape::Full
                } else {
                    Settings::load().shape
                },
                on: after("--on").cloned(),
            },
            since,
        )
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("nexus-snip: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Only one picker at a time.
fn only_one() -> Option<std::fs::File> {
    let display = std::env::var("WAYLAND_DISPLAY")
        .unwrap_or_default()
        .replace('/', "_");
    let file = std::fs::File::create(places::runtime().join(format!("nexus-snip-{display}.lock")))
        .ok()?;
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)
        .ok()
        .map(|()| file)
}

/// The screens as they were, and the watch over them: until this is dropped,
/// the program ends the moment capture ends (the screen locks).
struct Frozen {
    shots: Vec<Shot>,
    _watch: UnixStream,
}

fn frozen(pointer: bool) -> Result<Frozen> {
    freeze(pointer)?.wait()
}

/// A freeze on its way.
struct Freezing {
    got: mpsc::Receiver<Result<Vec<Shot>>>,
    watch: UnixStream,
}

impl Freezing {
    fn wait(self) -> Result<Frozen> {
        Ok(Frozen {
            shots: self.got.recv()??,
            _watch: self.watch,
        })
    }
}

fn freeze(pointer: bool) -> Result<Freezing> {
    let (send, got) = mpsc::channel();
    let (watch, over) = UnixStream::pair()?;
    std::thread::spawn(move || {
        let watched = (|| -> Result<()> {
            let mut client = Client::connect()?;
            let _ = send.send(take::freeze(&mut client, pointer));
            loop {
                for event in client.wait(Some(over.as_fd()))? {
                    match event {
                        Event::Stopped(_) => {
                            overlay::trace("stopped");
                            std::process::exit(0);
                        }
                        // Dropped: the pictures' memory goes with the client.
                        Event::Cancelled => return Ok(()),
                        Event::Ready(_) | Event::Windows => {}
                    }
                }
            }
        })();
        if let Err(err) = watched {
            let _ = send.send(Err(err));
        }
    });
    Ok(Freezing { got, watch })
}

/// The whole screen, saved and copied at once, with nothing to choose.
fn now(on: Option<&str>) -> Result<()> {
    // Not while the picker is open: it would be in the picture.
    let Some(_one) = only_one() else {
        return Ok(());
    };
    hold::take_down();
    let Frozen { shots, _watch } = frozen(false)?;
    let shot = on
        .and_then(|name| shots.iter().find(|s| s.name == name))
        .or(shots.first())
        .ok_or("no screen")?;
    let picture = take::cut(&shots, &shot.area).ok_or("nothing there")?;
    // Taken: a lock from here on no longer throws it away.
    drop(_watch);
    keep(&take::png(&picture)?, true).map(drop)
}

fn pick(start: &Start, since: Instant) -> Result<()> {
    // The same keys end a recording.
    if start.record && record::stop_running() {
        return Ok(());
    }
    let Some(one) = only_one() else {
        return Ok(());
    };
    let mut settings = Settings::load();
    hold::take_down();
    // Both at once: the capture does not wait for our own connection.
    let freezing = freeze(false)?;
    let mut wl = Wl::connect()?;
    let windows = take::windows();
    let Frozen { shots, _watch } = freezing.wait()?;
    let chosen = overlay::run(&mut wl, &shots, &windows, &mut settings, start, since)?;
    // Chosen: a lock from here on no longer throws it away.
    drop(_watch);
    // Escape keeps what was switched, not a full screen asked for by key.
    let chosen = match chosen {
        Some(Outcome::Take(chosen)) => chosen,
        Some(Outcome::Colour([r, g, b])) => {
            settings.store();
            let hex = format!("#{r:02X}{g:02X}{b:02X}");
            give(hex.as_bytes(), &["--text".into()])?;
            overlay::trace(&format!("colour {hex}"));
            return Ok(());
        }
        None => {
            settings.store();
            return Ok(());
        }
    };
    if start.shape != Shape::Full || chosen.shape != Shape::Full {
        settings.shape = chosen.shape;
    }
    settings.store();
    let screen = shots
        .iter()
        .find(|s| s.area.overlap(&chosen.area).is_some())
        .map(|s| s.name.clone())
        .unwrap_or_default();
    if chosen.record {
        // A snip may be taken while recording.
        drop(one);
        return record::run(&mut wl, shots, chosen, &screen, &settings);
    }
    snip(&mut wl, shots, chosen, &screen, &settings)
}

fn snip(
    wl: &mut Wl,
    mut shots: Vec<Shot>,
    chosen: Chosen,
    screen: &str,
    settings: &Settings,
) -> Result<()> {
    if chosen.delay > 0 {
        drop(shots);
        overlay::countdown(wl, screen, chosen.delay, false)?;
        // Again, without the count in it.
        shots = frozen(false)?.shots;
    }
    // A window may have moved while we counted.
    let area = match &chosen.window {
        Some(w) if chosen.delay > 0 => take::windows()
            .into_iter()
            .find(|n| n.id == w.id)
            .map_or(chosen.area, |n| Area {
                x: n.rect.x.into(),
                y: n.rect.y.into(),
                w: n.rect.w.into(),
                h: n.rect.h.into(),
            }),
        _ => chosen.area,
    };
    let mut picture = take::cut(&shots, &area).ok_or("nothing there")?;
    let k = f64::from(picture.width()) / area.w;
    if !chosen.marks.is_empty() {
        let marks: Vec<ops::Op> = chosen
            .marks
            .iter()
            .map(|o| o.mapped((area.x as f32, area.y as f32), k as f32))
            .collect();
        ops::apply(&mut picture, &marks, &mut draw::Text::new(), k as f32);
    }
    if let Some(path) = &chosen.path {
        let points: Vec<(f32, f32)> = path
            .iter()
            .map(|p| (((p.0 - area.x) * k) as f32, ((p.1 - area.y) * k) as f32))
            .collect();
        take::mask(&mut picture, &points);
    }
    drop(shots);
    let png = take::png(&picture)?;
    drop(picture);
    match chosen.finish {
        Finish::Usual => keep(&png, settings.save).map(drop),
        Finish::Save => keep(&png, true).map(drop),
        Finish::Copy => {
            give(&png, &[])?;
            places::tell_shell("screenshot-taken");
            overlay::trace("copied");
            Ok(())
        }
        Finish::Editor => {
            let file = keep(&png, settings.save)?;
            Command::new(std::env::current_exe()?)
                .arg("--open")
                .arg(file)
                .spawn()?;
            Ok(())
        }
    }
}

/// Copy, save when wanted, tell, and sound.
fn keep(png: &[u8], save: bool) -> Result<PathBuf> {
    let name = format!("{}.png", places::stamp("Screenshot"));
    let folder = places::screenshots().filter(|_| save);
    let (file, saved) = match folder {
        Some(dir) if write_new(&dir.join(&name), png).is_ok() => (dir.join(&name), true),
        _ => {
            let file = places::runtime().join(format!("nexus-snip-{name}"));
            write_new(&file, png)?;
            (file, false)
        }
    };
    let mut args = vec!["--note".into(), file.clone().into_os_string()];
    if saved {
        args.push("--saved".into());
    }
    give(png, &args)?;
    places::tell_shell("screenshot-taken");
    overlay::trace(&format!("taken {}", file.display()));
    Ok(file)
}

fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(bytes)
}

/// Start the process that holds the clipboard.
pub fn give(bytes: &[u8], args: &[std::ffi::OsString]) -> Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--hold")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    child
        .stdin
        .take()
        .ok_or("no pipe")?
        .write_all(bytes)?;
    Ok(())
}
