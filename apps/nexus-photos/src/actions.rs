//! What can be done with the picture shown.

use crate::decode::{self, Ask};
use crate::edit::Edit;
use crate::loader::{self, beside};
use crate::uri;
use crate::{Msg, Photos};
use iced::Task;
use iced::advanced::image::Handle;
use nexus_fs::{Answer, Env, Event, Op, Report};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

#[path = "../../nexus-edit/src/pdf.rs"]
mod pdf;

/// A sharp part of a zoomed picture.
#[derive(Debug, Clone)]
pub struct Tile {
    pub handle: Handle,
    /// Where it is, in pixels of the whole picture.
    pub region: [u32; 4],
}

/// Where the app keeps its own things.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()))
                .join(".local/share")
        });
    base.join("nexus-photos")
}

/// A file operation, undoable. `None` when it did not run to its end.
pub fn job(op: Op) -> Task<Option<Report>> {
    beside(move || {
        let (tx, rx) = mpsc::channel();
        let _control = nexus_fs::start(Env::from_system(), op, move |e| match e {
            // Nothing is deleted for good and nothing replaced without asking.
            Event::Ask(_, reply) => {
                let _ = reply.send(Answer::Cancel);
            }
            Event::Done(report) => {
                let _ = tx.send(report);
            }
            _ => {}
        });
        rx.recv().ok()
    })
    .map(Option::flatten)
}

/// The picture as other programs take it: its pixels and its file.
pub fn contents(key: loader::Key) -> Task<Option<Result<nexus_exchange::Contents, String>>> {
    beside(move || {
        let ask = Ask {
            fit: (4096, 4096),
            region: None,
            turn: key.1,
        };
        let shot = decode::load(&key.0, &ask)?;
        let (w, h) = shot.size;
        let mut png = Vec::new();
        let mut e = png::Encoder::new(&mut png, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::Fast);
        e.write_header()
            .and_then(|mut wr| wr.write_image_data(&shot.frames[0].1))
            .map_err(|e| e.to_string())?;
        let address = uri::of(&key.0);
        Ok(vec![
            ("image/png".into(), png),
            (
                "text/uri-list".into(),
                format!("{address}\r\n").into_bytes(),
            ),
            (
                nexus_exchange::GNOME_FILES.into(),
                format!("copy\n{address}").into_bytes(),
            ),
        ])
    })
}

/// A copy of our own, turned upright, so that the wallpaper stays when the
/// picture moves and may be of any format.
pub fn wallpaper(path: PathBuf) -> Task<Option<Result<&'static str, String>>> {
    beside(move || {
        let dir = data_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        // A new name, so that the desktop sees a change.
        let copy = dir.join(format!("wallpaper-{stamp}.jpg"));
        decode::render(&path, &copy, &Edit::default())?;
        let mut settings = nexus_config::load().settings;
        settings.wallpaper.picture = copy.to_string_lossy().into_owned();
        settings.wallpaper.outputs.clear();
        nexus_config::save(&settings).map_err(|e| e.to_string())?;
        for old in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = old.file_name().to_string_lossy().into_owned();
            if name.starts_with("wallpaper-") && old.path() != copy {
                let _ = std::fs::remove_file(old.path());
            }
        }
        Ok("Set as wallpaper")
    })
}

pub fn show_in_files(path: &Path) -> std::io::Result<()> {
    let mut child = std::process::Command::new("nexus-files")
        .arg("--select")
        .arg(path)
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// An A4 page at 150 dots to the inch, the picture in its middle.
fn page(key: &loader::Key, out: std::fs::File) -> Result<(), String> {
    const W: u32 = 1240;
    const H: u32 = 1754;
    const MARGIN: u32 = 60;
    let ask = Ask {
        fit: (W - 2 * MARGIN, H - 2 * MARGIN),
        region: None,
        turn: key.1,
    };
    let shot = decode::load(&key.0, &ask)?;
    let (w, h) = shot.size;
    let mut white = vec![255u8; (W * H * 3) as usize];
    let (left, top) = ((W - w) / 2, (H - h) / 2);
    for (i, p) in shot.frames[0].1.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (left + i as u32 % w, top + i as u32 / w);
        let at = ((y * W + x) * 3) as usize;
        for c in 0..3 {
            let a = u32::from(p[3]);
            white[at + c] = ((u32::from(p[c]) * a + 255 * (255 - a)) / 255) as u8;
        }
    }
    let fail = |e: std::io::Error| e.to_string();
    let mut doc = pdf::Pdf::new(std::io::BufWriter::new(out)).map_err(fail)?;
    doc.page(W, H, &white).map_err(fail)?;
    std::io::Write::flush(&mut doc.finish().map_err(fail)?).map_err(fail)
}

/// Ask the desktop to print the file.
fn portal(title: &str, file: std::fs::File) -> Result<(), String> {
    use zbus::zvariant::{Fd, Value};
    let gone = |e: zbus::Error| format!("Printing is not ready here: {e}");
    // Kept: the desktop asks the bus who is printing after this returns.
    static BUS: std::sync::OnceLock<zbus::blocking::Connection> = std::sync::OnceLock::new();
    let bus = match BUS.get() {
        Some(bus) => bus,
        None => {
            let made = zbus::blocking::Connection::session().map_err(gone)?;
            BUS.get_or_init(|| made)
        }
    };
    let options: std::collections::HashMap<&str, Value<'_>> =
        std::collections::HashMap::from([("modal", Value::from(true))]);
    let fd = Fd::from(std::os::fd::OwnedFd::from(file));
    bus.call_method(
        Some("org.freedesktop.portal.Desktop"),
        "/org/freedesktop/portal/desktop",
        Some("org.freedesktop.portal.Print"),
        "Print",
        &("", title, fd, options),
    )
    .map_err(gone)?;
    Ok(())
}

pub fn print(key: loader::Key) -> Task<Option<Result<&'static str, String>>> {
    beside(move || {
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .ok_or("No folder for the page")?;
        let path = dir.join(format!("nexus-photos-print-{}.pdf", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let made = (|| {
            use std::os::unix::fs::OpenOptionsExt;
            let out = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .map_err(|e| e.to_string())?;
            page(&key, out)?;
            std::fs::File::open(&path).map_err(|e| e.to_string())
        })();
        // For tests: keep the page where asked instead of printing it.
        if let Some(to) = std::env::var_os("NEXUS_PHOTOS_PRINT_TO") {
            return made.and_then(|_| {
                std::fs::rename(&path, to).map_err(|e| e.to_string())?;
                Ok("Page made")
            });
        }
        let _ = std::fs::remove_file(&path);
        let name = crate::folder::name(&key.0);
        portal(&name, made?)?;
        Ok("")
    })
}

impl Photos {
    /// Read the visible part at the screen's own sharpness.
    pub fn sharpen(&mut self) -> Task<Msg> {
        let (Some(p), Some(path)) = (self.pic.clone(), self.path().map(Path::to_owned)) else {
            return Task::none();
        };
        let want = self.scale_now() * self.scale;
        let have = p.size.0 as f32 / p.full.0 as f32;
        if p.frames.len() > 1 || (!p.vector && have >= 1.0) || want <= have * 1.02 {
            self.tile = None;
            return Task::none();
        }
        let place = self.place();
        let s = self.scale_now();
        let part = |start: f32, view: f32, full: u32| {
            let a = ((-view / 2.0 - start) / s).floor().max(0.0) as u32;
            let b = (((view / 2.0 - start) / s).ceil().max(0.0) as u32).min(full);
            (a, b.saturating_sub(a))
        };
        let (x, w) = part(place.x, self.view_size.width, p.full.0);
        let (y, h) = part(place.y, self.view_size.height, p.full.1);
        if w == 0 || h == 0 {
            return Task::none();
        }
        let side = |n: u32| ((n as f32 * want).round() as u32).clamp(1, 8192);
        let ask = Ask {
            fit: (side(w), side(h)),
            region: Some([x, y, w, h]),
            turn: self.turn,
        };
        let n = self.settle;
        beside(move || {
            let shot = decode::load(&path, &ask).ok()?;
            let (tw, th) = shot.size;
            let pixels = shot.frames.into_iter().next()?.1;
            Some(Tile {
                handle: Handle::from_rgba(tw, th, pixels),
                region: [x, y, w, h],
            })
        })
        .map(move |t| Msg::Tile(n, t.flatten()))
    }

    pub fn delete(&mut self) -> Task<Msg> {
        match self.path().map(Path::to_owned) {
            Some(path) => {
                self.show = false;
                job(Op::Trash(vec![path.clone()])).map(move |r| Msg::Deleted(path.clone(), r))
            }
            None => Task::none(),
        }
    }
}
