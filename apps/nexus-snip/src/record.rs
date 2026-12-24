//! The screen recorder: the capture client's pictures, thirty a second, into
//! GStreamer, which writes a WebM file.
//!
//! VP8 and Opus are free and in Debian's main part. A graphics chip that can
//! encode VP9 is used instead when GStreamer offers it.

use crate::{
    overlay::{self, Chosen},
    places::{self, Settings},
    take::{Area, Shot},
    wl::{Result, Wl},
};
use nexus_portal::{
    Target,
    capture::{Client, Event},
    recorder,
};
use std::{
    io::{Read, Write},
    os::{fd::AsFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const RATE: u64 = 30;
/// Stop while there is still room to finish the file.
const FREE_MB: u64 = 500;
const HARDWARE: [&str; 2] = ["vavp9lpenc", "vavp9enc"];

/// Which part of the source's pictures is kept.
#[derive(Clone, Copy)]
struct Cut {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

struct Stop(Arc<AtomicBool>, UnixStream);

#[zbus::interface(name = "org.nexusos.Snip.Recording")]
impl Stop {
    fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
        let _ = (&self.1).write_all(b"q");
    }
}

/// True when a recorder was running and has been told to stop.
pub fn stop_running() -> bool {
    recorder::stop().is_ok()
}

fn tool(name: &str) -> Command {
    let mut c = Command::new(Path::new("/usr/bin").join(name));
    // Nothing from the environment may add to what sees the pictures.
    c.env_clear();
    for key in ["HOME", "XDG_RUNTIME_DIR", "PULSE_SERVER", "PIPEWIRE_REMOTE", "LANG"] {
        if let Some(v) = std::env::var_os(key) {
            c.env(key, v);
        }
    }
    c
}

fn hardware() -> Option<&'static str> {
    HARDWARE.into_iter().find(|e| {
        tool("gst-inspect-1.0")
            .args(["--exists", e])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

fn pipeline(cut: Cut, chip: Option<&str>, settings: &Settings, file: &Path) -> Vec<String> {
    let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    // About 0.07 bits a pixel: 4 Mbit/s for 1920 by 1080.
    let bits = (cut.w * cut.h * 2).clamp(1_000_000, 16_000_000);
    let encoder = match chip {
        Some(e) => format!("videoconvert ! {e}"),
        // The fastest settings: they take a third of the processor time of
        // the usual ones, and a desktop is mostly still.
        None => format!(
            "videoconvert dither=none chroma-mode=none ! video/x-raw,format=I420 ! \
             vp8enc deadline=1 cpu-used=16 threads=1 end-usage=vbr target-bitrate={bits} \
             keyframe-max-dist=60 static-threshold=100"
        ),
    };
    let mut all = words(&format!(
        "-e -q fdsrc fd=0 blocksize={} ! rawvideoparse format=bgrx width={} height={} \
         framerate={RATE}/1 ! queue max-size-buffers=3 max-size-bytes=0 max-size-time=0 ! \
         {encoder} ! queue ! webmmux name=m ! filesink",
        cut.w * cut.h * 4,
        cut.w,
        cut.h,
    ));
    all.push(format!("location={}", file.display()));
    let sources: Vec<&str> = [
        (settings.system_sound, "pulsesrc device=@DEFAULT_MONITOR@"),
        (settings.microphone, "pulsesrc"),
    ]
    .into_iter()
    .filter_map(|(on, s)| on.then_some(s))
    .collect();
    if !sources.is_empty() {
        all.extend(words("audiomixer name=a ! audioconvert ! opusenc ! queue ! m."));
        for s in sources {
            all.extend(words(&format!(
                "{s} client-name=Recorder ! queue ! audioconvert ! audioresample ! a."
            )));
        }
    }
    all
}

fn free_mb(folder: &Path) -> u64 {
    rustix::fs::statvfs(folder).map_or(u64::MAX, |s| s.f_bavail * s.f_frsize / (1 << 20))
}

fn start(args: &[String]) -> Result<Child> {
    let child = tool("gst-launch-1.0")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    if let Some(pipe) = &child.stdin {
        // Fewer turns for a whole picture.
        let _ = rustix::pipe::fcntl_setpipe_size(pipe, 1 << 20);
    }
    Ok(child)
}

/// Count down, then record until told to stop.
pub fn run(
    wl: &mut Wl,
    shots: Vec<Shot>,
    chosen: Chosen,
    screen: &str,
    settings: &Settings,
) -> Result<()> {
    // What is captured, and which part of it.
    let (target, cut) = match &chosen.window {
        Some(w) => {
            let mut client = Client::connect()?;
            // The compositor's list and the capture list name windows apart.
            let found = client
                .windows()
                .into_iter()
                .find(|c| c.app_id == w.app_id && c.title == w.title)
                .ok_or("that window is gone")?;
            let stream = client.open(
                &Target::Window {
                    id: found.id.clone(),
                    app_id: found.app_id.clone(),
                    title: found.title.clone(),
                },
                false,
            )?;
            client.request(stream);
            while !client.wait(None)?.contains(&Event::Ready(stream)) {}
            let (w, h, _) = client.picture(stream).ok_or("no picture")?;
            let cut = Cut {
                x: 0,
                y: 0,
                w: w as usize & !1,
                h: h as usize & !1,
            };
            let target = Target::Window {
                id: found.id,
                app_id: found.app_id,
                title: found.title,
            };
            (target, cut)
        }
        None => {
            let shot = shots
                .iter()
                .find(|s| s.name == screen)
                .ok_or("no such screen")?;
            let area: Area = chosen.area;
            let (x, y, w, h) = shot.pixels(&area).ok_or("nothing there")?;
            let cut = Cut {
                x: x as usize,
                y: y as usize,
                w: w as usize & !1,
                h: h as usize & !1,
            };
            (
                Target::Screen {
                    name: shot.name.clone(),
                },
                cut,
            )
        }
    };
    drop(shots);
    if cut.w < 16 || cut.h < 16 {
        return Err("too small to record".into());
    }
    if !overlay::countdown(wl, screen, chosen.delay.max(3), true)? {
        return Ok(());
    }
    let folder = places::recordings().ok_or("no home folder")?;
    std::fs::create_dir_all(&folder)?;
    if free_mb(&folder) < FREE_MB {
        notify("Not recorded", "The disk is almost full.");
        return Err("disk almost full".into());
    }
    let name = places::stamp("Recording");
    let part = folder.join(format!("{}.unfinished.webm", name.replace(' ', "-")));
    let done = folder.join(format!("{name}.webm"));
    record(&target, cut, settings, &part, &folder)?;
    if std::fs::metadata(&part).is_ok_and(|m| m.len() > 0) {
        std::fs::rename(&part, &done)?;
        overlay::trace(&format!("recorded {}", done.display()));
        notify("Recording saved", &format!("{name}.webm is in Videos, Recordings."));
        Ok(())
    } else {
        let _ = std::fs::remove_file(&part);
        notify("Not recorded", "Nothing could be written.");
        Err("nothing recorded".into())
    }
}

fn record(
    target: &Target,
    cut: Cut,
    settings: &Settings,
    part: &Path,
    folder: &Path,
) -> Result<()> {
    let stopped = Arc::new(AtomicBool::new(false));
    // One byte asks for the next picture, "q" ends.
    let (wake, mut woken) = UnixStream::pair()?;
    woken.set_nonblocking(true)?;
    let _name = zbus::blocking::connection::Builder::session()?
        .serve_at(recorder::PATH, Stop(stopped.clone(), wake.try_clone()?))?
        .name(recorder::NAME)?
        .build()?;

    let mut client = Client::connect()?;
    let stream = client.open(target, settings.pointer)?;
    client.request(stream);

    let chip = hardware();
    let mut child = start(&pipeline(cut, chip, settings, part))?;
    let pipe = child.stdin.take().ok_or("no pipe")?;
    let latest = Arc::new(Mutex::new(Vec::<u8>::new()));
    let writer = {
        let (latest, stopped, mut wake) = (latest.clone(), stopped.clone(), wake);
        let folder: PathBuf = folder.to_owned();
        std::thread::spawn(move || write_frames(pipe, &latest, &stopped, &mut wake, &folder))
    };
    overlay::trace(&format!(
        "recording {}x{} {}",
        cut.w,
        cut.h,
        chip.unwrap_or("vp8enc")
    ));

    'capture: while !stopped.load(Ordering::Relaxed) {
        for event in client.wait(Some(woken.as_fd()))? {
            match event {
                Event::Ready(_) => {
                    if let Some((w, h, data)) = client.picture(stream) {
                        let mut frame = latest.lock().unwrap_or_else(PoisonError::into_inner);
                        crop(data, w as usize, h as usize, cut, &mut frame);
                    }
                }
                // The screen locked, or the window closed.
                Event::Stopped(_) => break 'capture,
                Event::Cancelled => {
                    let mut bytes = [0; 64];
                    while matches!(woken.read(&mut bytes), Ok(1..)) {}
                    client.request(stream);
                }
                Event::Windows => {}
            }
        }
    }
    client.close(stream);
    stopped.store(true, Ordering::Relaxed);
    // Closes the video's pipe.
    let _ = writer.join();
    // With -e this ends the live sound too, and finishes the file.
    if let Some(pid) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        && (settings.system_sound || settings.microphone)
    {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::INT);
    }
    let since = Instant::now();
    while child.try_wait()?.is_none() {
        if since.elapsed() > Duration::from_secs(20) {
            child.kill()?;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Keep `cut` of a picture `width` by `height`; what a shrunken window no
/// longer covers is black.
fn crop(data: &[u8], width: usize, height: usize, cut: Cut, out: &mut Vec<u8>) {
    let row = cut.w * 4;
    out.resize(row * cut.h, 0);
    let have = width.saturating_sub(cut.x).min(cut.w) * 4;
    for (y, to) in out.chunks_exact_mut(row).enumerate() {
        let at = ((cut.y + y) * width + cut.x) * 4;
        let n = if cut.y + y < height { have } else { 0 };
        to[..n].copy_from_slice(&data[at..at + n]);
        to[n..].fill(0);
    }
}

/// Write the newest picture at a steady rate, whether or not it changed.
fn write_frames(
    mut pipe: std::process::ChildStdin,
    latest: &Mutex<Vec<u8>>,
    stopped: &AtomicBool,
    wake: &mut UnixStream,
    folder: &Path,
) {
    let mut frame = Vec::new();
    let mut start = None;
    let mut written = 0u64;
    let mut checked = 0;
    while !stopped.load(Ordering::Relaxed) {
        {
            let newest = latest.lock().unwrap_or_else(PoisonError::into_inner);
            frame.clone_from(&newest);
        }
        let _ = wake.write_all(b"n");
        if !frame.is_empty() {
            let start = *start.get_or_insert_with(Instant::now);
            let due = (start.elapsed().as_micros() as u64 * RATE) / 1_000_000 + 1;
            while written < due && !stopped.load(Ordering::Relaxed) {
                if pipe.write_all(&frame).is_err() {
                    // The encoder is gone.
                    stopped.store(true, Ordering::Relaxed);
                }
                written += 1;
            }
        }
        if written >= checked + RATE {
            checked = written;
            let least = std::env::var("NEXUS_SNIP_MIN_FREE_MB")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .map_or(FREE_MB, |v| v.max(FREE_MB));
            if free_mb(folder) < least {
                notify("Recording stopped", "The disk is almost full.");
                stopped.store(true, Ordering::Relaxed);
            }
        }
        let next = start.map_or(Duration::from_millis(5), |s| {
            (s + Duration::from_micros(written * 1_000_000 / RATE))
                .saturating_duration_since(Instant::now())
        });
        std::thread::sleep(next);
    }
    let _ = wake.write_all(b"q");
}

fn notify(title: &str, body: &str) {
    let sent = zbus::blocking::Connection::session().and_then(|c| {
        c.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "Snipping Tool",
                0u32,
                "org.nexusos.Snip",
                title,
                body,
                Vec::<&str>::new(),
                std::collections::HashMap::<&str, zbus::zvariant::Value>::new(),
                -1i32,
            ),
        )
    });
    if let Err(err) = sent {
        eprintln!("nexus-snip: {title}: {err}");
    }
}
