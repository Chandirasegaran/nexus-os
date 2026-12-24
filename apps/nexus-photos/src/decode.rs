//! Reading pictures. A broken or hostile file is a common way in, so a second
//! copy of this program reads it: no network, no home folder, read only, with
//! limits on memory and time. It sends plain pixels back through a pipe.

use crate::edit::{self, Edit};
use image::{AnimationDecoder, DynamicImage, ImageDecoder, RgbaImage, metadata::Orientation};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

/// Files larger than this are not opened.
const MOST_BYTES: u64 = 300 << 20;
const MOST_PIXELS: u64 = 120_000_000;
const MOST_SIDE: u32 = 50_000;
/// All frames of one animation together.
const MOST_FRAMES: usize = 64 << 20;
const MOST_REPLY: u64 = 600 << 20;
const MEMORY: u64 = 1536 << 20;
const SECONDS: u64 = 20;
const MAGIC: &[u8; 4] = b"NXP1";
const FENCED: &str = "NEXUS_FENCED";

pub const ENDINGS: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "jfif", "webp", "gif", "bmp", "tif", "tiff", "svg", "svgz",
    "avif", "heic", "heif",
];

pub fn is_picture(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ENDINGS.contains(&e.to_ascii_lowercase().as_str()))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ask {
    /// The answer is no larger than this.
    pub fit: (u32, u32),
    /// Only this part, in pixels of the whole picture as shown.
    pub region: Option<[u32; 4]>,
    /// Quarter turns on top of the file's own.
    pub turn: u8,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Meta {
    /// `2026:12:24 18:30:00`, when the camera wrote one.
    pub taken: Option<String>,
    pub camera: Option<String>,
    pub place: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Shot {
    pub size: (u32, u32),
    /// The whole picture's size, as shown.
    pub full: (u32, u32),
    pub vector: bool,
    /// Milliseconds and RGBA; one for a still picture.
    pub frames: Vec<(u32, Vec<u8>)>,
    pub meta: Meta,
}

fn word(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

fn say(m: &str) -> io::Error {
    io::Error::other(m.to_owned())
}

const BROKEN: &str = "This file is broken or is not a picture.";
const TOO_BIG: &str = "This picture is too large to open.";

// ---- the parent ----

fn bwrap() -> bool {
    static THERE: OnceLock<bool> = OnceLock::new();
    *THERE.get_or_init(|| {
        Command::new("bwrap")
            .args(["--ro-bind", "/", "/", "--unshare-all", "true"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// This program again, fenced in, able to read `source` and write `room`.
fn helper(source: &Path, room: Option<&Path>) -> io::Result<Command> {
    let own = std::env::current_exe()?;
    if !bwrap() {
        return Ok(Command::new(own));
    }
    let mut c = Command::new("bwrap");
    c.args(["--unshare-all", "--die-with-parent", "--new-session"])
        .args(["--clearenv", "--setenv", "PATH", "/usr/bin:/bin"])
        .args(["--setenv", FENCED, "1"])
        .args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"])
        .args(["--tmpfs", "/tmp", "--tmpfs", "/run", "--tmpfs", "/home"])
        .args(["--tmpfs", "/root", "--tmpfs", "/var", "--tmpfs", "/mnt"])
        .args(["--tmpfs", "/media"])
        .arg("--ro-bind")
        .arg(&own)
        .arg(&own)
        .arg("--ro-bind")
        .arg(source)
        .arg(source);
    if let Some(room) = room {
        c.arg("--bind").arg(room).arg(room);
    }
    c.arg("--").arg(&own);
    Ok(c)
}

/// Run the helper and take what it writes, for at most `SECONDS`.
fn answer(mut c: Command) -> io::Result<Vec<u8>> {
    let mut child = c
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let pid = rustix::process::Pid::from_child(&child);
    let (done, wait) = channel::<()>();
    let watch = std::thread::spawn(move || {
        if wait.recv_timeout(Duration::from_secs(SECONDS)) == Err(RecvTimeoutError::Timeout) {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            return true;
        }
        false
    });
    let mut out = Vec::new();
    let read = child
        .stdout
        .take()
        .ok_or_else(|| say("no pipe"))
        .and_then(|s| s.take(MOST_REPLY).read_to_end(&mut out));
    // Ended before the child is reaped, so the kill cannot hit another.
    let _ = done.send(());
    let late = watch.join().unwrap_or(false);
    let status = child.wait()?;
    read?;
    if late {
        return Err(say("Opening this picture takes too long."));
    }
    if out.len() < 5 || &out[..4] != MAGIC {
        return Err(say(if status.success() { BROKEN } else { TOO_BIG }));
    }
    Ok(out)
}

fn take<'a>(at: &mut &'a [u8], n: usize) -> io::Result<&'a [u8]> {
    let (a, b) = at.split_at_checked(n).ok_or_else(|| say(BROKEN))?;
    *at = b;
    Ok(a)
}

fn number(at: &mut &[u8]) -> io::Result<u32> {
    Ok(u32::from_le_bytes(
        take(at, 4)?.try_into().map_err(|_| say(BROKEN))?,
    ))
}

fn words(at: &mut &[u8]) -> io::Result<String> {
    let n = number(at)? as usize;
    Ok(String::from_utf8_lossy(take(at, n.min(4096))?).into_owned())
}

fn check(out: &[u8]) -> io::Result<&[u8]> {
    let mut at = &out[4..];
    if take(&mut at, 1)?[0] != 0 {
        return Err(say(&words(&mut at)?));
    }
    Ok(at)
}

fn parse(out: &[u8]) -> io::Result<Shot> {
    let mut at = check(out)?;
    let size = (number(&mut at)?, number(&mut at)?);
    let full = (number(&mut at)?, number(&mut at)?);
    let vector = take(&mut at, 1)?[0] != 0;
    let mut some = || words(&mut at).map(|s| (!s.is_empty()).then_some(s));
    let meta = Meta {
        taken: some()?,
        camera: some()?,
        place: some()?,
    };
    let count = number(&mut at)?;
    let bytes = (size.0 as usize)
        .checked_mul(size.1 as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|&n| n > 0 && n <= 256 << 20)
        .ok_or_else(|| say(TOO_BIG))?;
    let mut frames = Vec::new();
    for _ in 0..count.min(1000) {
        let ms = number(&mut at)?;
        frames.push((ms, take(&mut at, bytes)?.to_vec()));
    }
    if frames.is_empty() {
        return Err(say(BROKEN));
    }
    Ok(Shot {
        size,
        full,
        vector,
        frames,
        meta,
    })
}

/// The pixels of `path`, or a sentence for the person.
pub fn load(path: &Path, ask: &Ask) -> Result<Shot, String> {
    let shot = (|| {
        let real = fs::canonicalize(path)?;
        let meta = fs::metadata(&real)?;
        if !meta.is_file() {
            return Err(say(BROKEN));
        }
        if meta.len() > MOST_BYTES {
            return Err(say(TOO_BIG));
        }
        let mut c = helper(&real, None)?;
        c.arg("--decode").arg(&real);
        let r = ask.region.unwrap_or_default();
        for n in [
            ask.fit.0,
            ask.fit.1,
            r[0],
            r[1],
            r[2],
            r[3],
            ask.turn.into(),
        ] {
            c.arg(n.to_string());
        }
        parse(&answer(c)?)
    })();
    shot.map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => "This picture is not there any more.".into(),
        io::ErrorKind::PermissionDenied => "You may not open this file.".into(),
        _ => e.to_string(),
    })
}

/// Write `source` with `edit` applied to `out`, whose ending names the format.
pub fn render(source: &Path, out: &Path, edit: &Edit) -> Result<(), String> {
    let done = (|| {
        let real = fs::canonicalize(source)?;
        let dir = out.parent().ok_or_else(|| say("no folder"))?;
        // A folder of its own is all the helper may write to.
        let room = dir.join(format!(".photos-{}", std::process::id()));
        fs::create_dir_all(&room)?;
        let made = room.join(out.file_name().unwrap_or_default());
        let done = (|| {
            let mut c = helper(&real, Some(&room))?;
            c.arg("--render")
                .arg(&real)
                .arg(&made)
                .arg(serde_json::to_string(edit).map_err(word)?);
            check(&answer(c)?)?;
            File::open(&made)?.sync_all()?;
            fs::rename(&made, out)
        })();
        let _ = fs::remove_dir_all(&room);
        done
    })();
    done.map_err(|e: io::Error| e.to_string())
}

// ---- the helper ----

fn limit() {
    use rustix::process::{Resource, Rlimit, setrlimit};
    for (resource, value) in [
        (Resource::As, MEMORY),
        (Resource::Cpu, SECONDS),
        (Resource::Fsize, 512 << 20),
        (Resource::Core, 0),
    ] {
        let _ = setrlimit(
            resource,
            Rlimit {
                current: Some(value),
                maximum: Some(value),
            },
        );
    }
}

enum Format {
    Svg,
    /// HEIC and AVIF: Debian's libheif reads them.
    Heif,
    Gif,
    Other,
}

fn sniff(path: &Path) -> io::Result<Format> {
    let mut head = Vec::new();
    File::open(path)?.take(64).read_to_end(&mut head)?;
    let ending = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    Ok(if head.starts_with(b"GIF8") {
        Format::Gif
    } else if head.get(4..8) == Some(b"ftyp") {
        Format::Heif
    } else if ending == "svg" || ending == "svgz" {
        Format::Svg
    } else {
        Format::Other
    })
}

fn fits(w: u32, h: u32) -> io::Result<()> {
    if w > MOST_SIDE || h > MOST_SIDE || u64::from(w) * u64::from(h) > MOST_PIXELS {
        return Err(say(TOO_BIG));
    }
    Ok(())
}

/// The picture and the turn its file asks for.
fn still(
    path: &Path,
    format: Option<image::ImageFormat>,
) -> io::Result<(DynamicImage, Orientation)> {
    let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
    if let Some(f) = format {
        reader.set_format(f);
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(768 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| say(BROKEN))?;
    let (w, h) = decoder.dimensions();
    fits(w, h)?;
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let picture = DynamicImage::from_decoder(decoder).map_err(|e| match e {
        image::ImageError::Limits(_) => say(TOO_BIG),
        _ => say(BROKEN),
    })?;
    Ok((picture, turn))
}

/// Through `heif-dec`, which turns the picture itself.
fn heif(path: &Path) -> io::Result<DynamicImage> {
    // A large C library: behind the fence only, but for the tests.
    if std::env::var_os(FENCED).is_none() && std::env::var_os("NEXUS_PHOTOS_TEST").is_none() {
        return Err(say(
            "HEIC and AVIF need bubblewrap, which is not working here.",
        ));
    }
    let dir = std::env::temp_dir().join(format!("nexus-heif-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let out = dir.join("out.png");
    let ran = Command::new("heif-dec")
        .arg(path)
        .arg(&out)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let made = match ran {
        Err(_) => Err(say(
            "HEIC and AVIF pictures need the package libheif-examples.",
        )),
        Ok(s) => {
            // A file of several pictures gives numbered ones: take the first.
            let first = if out.exists() {
                out
            } else {
                dir.join("out-1.png")
            };
            if s.success() && first.exists() {
                still(&first, Some(image::ImageFormat::Png)).map(|p| p.0)
            } else {
                Err(say(BROKEN))
            }
        }
    };
    let _ = fs::remove_dir_all(&dir);
    made
}

fn exif_of(path: &Path) -> Meta {
    let read = || {
        let mut file = BufReader::new(File::open(path).ok()?);
        exif::Reader::new().read_from_container(&mut file).ok()
    };
    let Some(data) = read() else {
        return Meta::default();
    };
    let text = |tag| {
        let f = data.get_field(tag, exif::In::PRIMARY)?;
        let exif::Value::Ascii(parts) = &f.value else {
            return None;
        };
        let s = String::from_utf8_lossy(parts.first()?).trim().to_owned();
        (!s.is_empty()).then_some(s.chars().take(80).collect::<String>())
    };
    let maker = text(exif::Tag::Make);
    let model = text(exif::Tag::Model);
    let camera = match (maker, model) {
        (Some(a), Some(b)) if b.starts_with(a.split(' ').next().unwrap_or(&a)) => Some(b),
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    };
    let degrees = |tag, side| {
        let f = data.get_field(tag, exif::In::PRIMARY)?;
        let exif::Value::Rational(v) = &f.value else {
            return None;
        };
        let d = v.first()?.to_f64() + v.get(1)?.to_f64() / 60.0 + v.get(2)?.to_f64() / 3600.0;
        let side = data.get_field(side, exif::In::PRIMARY)?;
        d.is_finite()
            .then(|| format!("{d:.5}° {}", side.display_value()))
    };
    let place = degrees(exif::Tag::GPSLatitude, exif::Tag::GPSLatitudeRef)
        .zip(degrees(exif::Tag::GPSLongitude, exif::Tag::GPSLongitudeRef))
        .map(|(a, b)| format!("{a}, {b}"));
    Meta {
        taken: text(exif::Tag::DateTimeOriginal).or_else(|| text(exif::Tag::DateTime)),
        camera,
        place,
    }
}

/// `w` by `h` made no larger than `fit`, the shape kept.
pub fn within(w: u32, h: u32, fit: (u32, u32), may_grow: bool) -> (u32, u32) {
    let k = (f64::from(fit.0) / f64::from(w)).min(f64::from(fit.1) / f64::from(h));
    let k = if may_grow { k } else { k.min(1.0) };
    (
        ((f64::from(w) * k).round() as u32).max(1),
        ((f64::from(h) * k).round() as u32).max(1),
    )
}

fn shrunk(p: &DynamicImage, to: (u32, u32)) -> RgbaImage {
    if (p.width(), p.height()) == to {
        p.to_rgba8()
    } else {
        p.thumbnail_exact(to.0, to.1).to_rgba8()
    }
}

fn swapped(turn: u8, (w, h): (u32, u32)) -> (u32, u32) {
    if turn % 2 == 1 { (h, w) } else { (w, h) }
}

fn swaps(o: Orientation) -> u8 {
    use Orientation::*;
    u8::from(matches!(
        o,
        Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH
    ))
}

/// One decoded still picture cut and scaled as asked.
fn shape(mut p: DynamicImage, o: Orientation, ask: &Ask) -> ((u32, u32), RgbaImage) {
    let full = swapped(ask.turn + swaps(o), (p.width(), p.height()));
    let out = match ask.region {
        None => {
            // Scale first: turning the small one is far cheaper.
            let to = within(full.0, full.1, ask.fit, false);
            let to = swapped(ask.turn + swaps(o), to);
            let mut small = DynamicImage::ImageRgba8(shrunk(&p, to));
            drop(p);
            small.apply_orientation(o);
            edit::turned(small.to_rgba8(), ask.turn)
        }
        Some([x, y, w, h]) => {
            p.apply_orientation(o);
            if !ask.turn.is_multiple_of(4) {
                p = DynamicImage::ImageRgba8(edit::turned(p.to_rgba8(), ask.turn));
            }
            let x = x.min(full.0 - 1);
            let y = y.min(full.1 - 1);
            let part = p.crop_imm(x, y, w.clamp(1, full.0 - x), h.clamp(1, full.1 - y));
            drop(p);
            let to = within(part.width(), part.height(), ask.fit, false);
            shrunk(&part, to)
        }
    };
    (full, out)
}

type Frames = Vec<(u32, Vec<u8>)>;
/// The answer's size, the whole picture's, and the pixels.
type Drawn<P> = io::Result<((u32, u32), (u32, u32), P)>;

fn animation(path: &Path, ask: &Ask) -> Drawn<Frames> {
    let file = BufReader::new(File::open(path)?);
    let mut decoder = image::codecs::gif::GifDecoder::new(file).map_err(|_| say(BROKEN))?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 << 20);
    decoder.set_limits(limits).map_err(|_| say(TOO_BIG))?;
    let (w, h) = decoder.dimensions();
    fits(w, h)?;
    if w == 0 || h == 0 {
        return Err(say(BROKEN));
    }
    let full = swapped(ask.turn, (w, h));
    let to = swapped(ask.turn, within(full.0, full.1, ask.fit, false));
    let mut frames: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut size = to;
    // Only every `step`th frame is kept once they would take too much room.
    let (mut step, mut held) = (1usize, 0u32);
    for (i, frame) in decoder.into_frames().enumerate().take(2000) {
        let Ok(frame) = frame else {
            break;
        };
        let (n, d) = frame.delay().numer_denom_ms();
        let ms = (n / d.max(1)).max(20);
        held = held.saturating_add(ms);
        if i % step != 0 {
            continue;
        }
        let small = shrunk(&DynamicImage::ImageRgba8(frame.into_buffer()), to);
        let small = edit::turned(small, ask.turn);
        size = small.dimensions();
        frames.push((std::mem::take(&mut held), small.into_raw()));
        if frames.len() > 1 && frames.len() * frames[0].1.len() > MOST_FRAMES {
            step *= 2;
            let mut kept: Vec<(u32, Vec<u8>)> = Vec::new();
            for (k, f) in frames.into_iter().enumerate() {
                match kept.last_mut() {
                    Some(last) if k % 2 == 1 => last.0 = last.0.saturating_add(f.0),
                    _ => kept.push(f),
                }
            }
            frames = kept;
        }
    }
    if frames.is_empty() {
        return Err(say(BROKEN));
    }
    Ok((size, full, frames))
}

fn svg(path: &Path, ask: &Ask) -> Drawn<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    if fs::metadata(path)?.len() > 8 << 20 {
        return Err(say(TOO_BIG));
    }
    let data = fs::read(path)?;
    let mut options = usvg::Options::default();
    // Nothing but the file itself is read.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_data(&data, &options).map_err(|_| say(BROKEN))?;
    let s = tree.size();
    let own = (
        (s.width().ceil() as u32).clamp(1, MOST_SIDE),
        (s.height().ceil() as u32).clamp(1, MOST_SIDE),
    );
    let full = swapped(ask.turn, own);
    // The region, and the picture's size once drawn.
    let [rx, ry, rw, rh] = ask.region.unwrap_or([0, 0, full.0, full.1]);
    let (rw, rh) = (rw.max(1), rh.max(1));
    let out = within(rw, rh, ask.fit, true);
    let out = (out.0.min(4096), out.1.min(4096));
    let k = out.0 as f32 / rw as f32;
    let (fw, fh) = (full.0 as f32 * k, full.1 as f32 * k);
    let turn = ask.turn % 4;
    let (dx, dy) = (-(rx as f32) * k, -(ry as f32) * k);
    let (tx, ty) = match turn {
        1 => (fw + dx, dy),
        2 => (fw + dx, fh + dy),
        3 => (dx, fh + dy),
        _ => (dx, dy),
    };
    let mut map = tiny_skia::Pixmap::new(out.0, out.1).ok_or_else(|| say(TOO_BIG))?;
    let transform = tiny_skia::Transform::from_scale(k, k)
        .post_rotate(90.0 * f32::from(turn))
        .post_translate(tx, ty);
    resvg::render(&tree, transform, &mut map.as_mut());
    let pixels = map
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Ok((out, full, pixels))
}

fn decode(path: &Path, ask: &Ask, out: &mut impl Write) -> io::Result<()> {
    let mut meta = Meta::default();
    let mut vector = false;
    let (size, full, frames) = match sniff(path)? {
        Format::Gif => animation(path, ask)?,
        Format::Svg => {
            vector = true;
            let (size, full, pixels) = svg(path, ask)?;
            (size, full, vec![(0, pixels)])
        }
        format => {
            let (p, o) = match format {
                Format::Heif => (heif(path)?, Orientation::NoTransforms),
                _ => still(path, None)?,
            };
            meta = exif_of(path);
            let (full, small) = shape(p, o, ask);
            (small.dimensions(), full, vec![(0, small.into_raw())])
        }
    };
    out.write_all(MAGIC)?;
    out.write_all(&[0])?;
    for n in [size.0, size.1, full.0, full.1] {
        out.write_all(&n.to_le_bytes())?;
    }
    out.write_all(&[u8::from(vector)])?;
    for s in [meta.taken, meta.camera, meta.place] {
        put(out, s.as_deref().unwrap_or(""))?;
    }
    out.write_all(&(frames.len() as u32).to_le_bytes())?;
    for (ms, pixels) in frames {
        out.write_all(&ms.to_le_bytes())?;
        out.write_all(&pixels)?;
    }
    Ok(())
}

fn put(out: &mut impl Write, s: &str) -> io::Result<()> {
    out.write_all(&(s.len() as u32).to_le_bytes())?;
    out.write_all(s.as_bytes())
}

/// The whole picture with `e` applied, written as `out`'s ending says. A JPEG
/// keeps the camera's notes.
fn write_edited(source: &Path, out: &Path, e: &Edit) -> io::Result<()> {
    let mut notes = None;
    let picture = match sniff(source)? {
        Format::Svg => {
            let ask = Ask {
                fit: (4096, 4096),
                region: None,
                turn: 0,
            };
            let (size, _, pixels) = svg(source, &ask)?;
            RgbaImage::from_raw(size.0, size.1, pixels).ok_or_else(|| say(BROKEN))?
        }
        Format::Heif => heif(source)?.to_rgba8(),
        _ => {
            let (mut p, o) = still(source, None)?;
            p.apply_orientation(o);
            if let Ok(reader) = image::ImageReader::open(source)?.with_guessed_format()
                && let Ok(mut d) = reader.into_decoder()
                && let Ok(Some(mut exif)) = d.exif_metadata()
            {
                // The pixels are upright now.
                let _ = Orientation::remove_from_exif_chunk(&mut exif);
                notes = Some(exif);
            }
            p.to_rgba8()
        }
    };
    let picture = edit::apply(picture, e);
    let format = image::ImageFormat::from_path(out).map_err(word)?;
    let mut file = BufWriter::new(File::create(out)?);
    if format == image::ImageFormat::Jpeg {
        let rgb = DynamicImage::ImageRgba8(picture).to_rgb8();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 92);
        if let Some(n) = notes {
            let _ = image::ImageEncoder::set_exif_metadata(&mut enc, n);
        }
        enc.encode_image(&rgb).map_err(word)?;
    } else {
        picture.write_to(&mut file, format).map_err(word)?;
    }
    file.flush()
}

fn run(args: &[OsString], out: &mut impl Write) -> io::Result<()> {
    let text = |i: usize| args.get(i).and_then(|a| a.to_str()).unwrap_or_default();
    let n = |i: usize| text(i).parse::<u32>().unwrap_or(0);
    let source = PathBuf::from(args.get(1).ok_or_else(|| say(BROKEN))?);
    match text(0) {
        "--decode" => {
            let region = [n(4), n(5), n(6), n(7)];
            let ask = Ask {
                fit: (n(2).clamp(1, 8192), n(3).clamp(1, 8192)),
                region: (region[2] > 0).then_some(region),
                turn: (n(8) % 4) as u8,
            };
            decode(&source, &ask, out)
        }
        _ => {
            let to = PathBuf::from(args.get(2).ok_or_else(|| say(BROKEN))?);
            let e: Edit = serde_json::from_str(text(3)).map_err(word)?;
            write_edited(&source, &to, &e)?;
            out.write_all(MAGIC)?;
            out.write_all(&[0])
        }
    }
}

/// The helper's whole life: `--decode …` or `--render …`.
pub fn run_helper(args: &[OsString]) -> ExitCode {
    limit();
    let mut out = BufWriter::with_capacity(1 << 20, io::stdout().lock());
    let done = run(args, &mut out).or_else(|e| {
        out.write_all(MAGIC)?;
        out.write_all(&[1])?;
        put(&mut out, &e.to_string())
    });
    match done.and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_replies() {
        assert_eq!(within(4000, 3000, (1000, 800), false), (1000, 750));
        assert_eq!(within(40, 20, (1000, 800), false), (40, 20));
        assert_eq!(within(40, 20, (80, 80), true), (80, 40));
        let mut reply = Vec::new();
        reply.extend_from_slice(MAGIC);
        reply.push(1);
        put(&mut reply, "No.").unwrap();
        assert_eq!(parse(&reply).unwrap_err().to_string(), "No.");
        assert!(parse(b"NXP1\0\x01").is_err());
    }
}
