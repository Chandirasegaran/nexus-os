//! Thumbnails. Broken and hostile files are a common way in, so every file is
//! decoded by a second copy of this program that may not use the network,
//! may only read, and has little memory and time. Results go to the cache the
//! whole desktop shares (`~/.cache/thumbnails`).

use iced::advanced::image::Handle;
use iced::futures::channel::mpsc::UnboundedSender;
use md5::{Digest, Md5};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const SMALL: u32 = 256;
pub const LARGE: u32 = 1024;
/// Files larger than this are not looked into.
const MOST: u64 = 200 << 20;
const MEMORY: u64 = 1 << 30;
const SECONDS: u64 = 12;

pub fn can(ending: &str) -> bool {
    matches!(
        ending,
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "svg"
            | "pdf"
            | "mp4"
            | "mkv"
            | "webm"
            | "avi"
            | "mov"
            | "m4v"
    )
}

/// A decoded picture.
#[derive(Debug, Clone)]
pub struct Made {
    pub path: PathBuf,
    pub mtime: i64,
    /// `None`: it could not be made.
    pub picture: Option<(Handle, (u32, u32))>,
}

/// Pixels and their size.
type Picture = (Handle, (u32, u32));

#[derive(Default)]
pub struct Thumbs {
    ready: HashMap<PathBuf, (i64, Option<Picture>)>,
    asked: HashSet<(PathBuf, i64)>,
}

impl Thumbs {
    pub fn get(&self, path: &Path, mtime: i64) -> Option<(&Handle, (u32, u32))> {
        let (at, picture) = self.ready.get(path)?;
        picture
            .as_ref()
            .filter(|_| *at == mtime)
            .map(|p| (&p.0, p.1))
    }

    /// Ask for one that is not there yet.
    pub fn want(&mut self, path: &Path, mtime: i64, reply: &UnboundedSender<Made>) {
        if self.ready.get(path).is_some_and(|r| r.0 == mtime)
            || !self.asked.insert((path.to_owned(), mtime))
        {
            return;
        }
        let _ = worker().send((path.to_owned(), mtime, SMALL, reply.clone()));
    }

    pub fn put(&mut self, made: Made) {
        // Pictures are the bulk of the memory: start again when full.
        if self.ready.len() > 600 {
            self.ready.clear();
            self.asked.clear();
        }
        self.asked.remove(&(made.path.clone(), made.mtime));
        self.ready.insert(made.path, (made.mtime, made.picture));
    }
}

type Request = (PathBuf, i64, u32, UnboundedSender<Made>);

/// One thread, newest wish first: what is on screen now comes before what was
/// scrolled past.
fn worker() -> &'static Sender<Request> {
    static W: OnceLock<Sender<Request>> = OnceLock::new();
    W.get_or_init(|| {
        let (tx, rx) = channel::<Request>();
        std::thread::spawn(move || {
            let mut waiting = Vec::new();
            loop {
                if waiting.is_empty() {
                    let Ok(r) = rx.recv() else { return };
                    waiting.push(r);
                }
                waiting.extend(rx.try_iter());
                let too_many = waiting.len().saturating_sub(200);
                waiting.drain(..too_many);
                if let Some((path, mtime, size, reply)) = waiting.pop() {
                    let picture = make(&path, mtime, size);
                    let _ = reply.unbounded_send(Made {
                        path,
                        mtime,
                        picture,
                    });
                }
            }
        });
        tx
    })
}

fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache")))?;
    Some(base.join("thumbnails"))
}

/// The cache's name for a file: the MD5 of its address.
fn cache_name(path: &Path) -> String {
    let hash = Md5::digest(crate::uri::of(path).as_bytes());
    hash.iter().map(|b| format!("{b:02x}")).collect::<String>() + ".png"
}

fn read_png(file: &Path, mtime: Option<i64>) -> Option<(Vec<u8>, u32, u32)> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(file).ok()?));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().ok()?;
    if let Some(mtime) = mtime {
        let same = reader
            .info()
            .uncompressed_latin1_text
            .iter()
            .any(|t| t.keyword == "Thumb::MTime" && t.text == mtime.to_string());
        if !same {
            return None;
        }
    }
    let size = reader.output_buffer_size();
    if size > 64 << 20 {
        return None;
    }
    let mut data = vec![0; size];
    let info = reader.next_frame(&mut data).ok()?;
    data.truncate(info.buffer_size());
    let data = match info.color_type {
        png::ColorType::Rgba => data,
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        _ => return None,
    };
    Some((data, info.width, info.height))
}

/// From the cache, or made now by the helper.
pub fn make(path: &Path, mtime: i64, size: u32) -> Option<(Handle, (u32, u32))> {
    let handle = |(data, w, h): (Vec<u8>, u32, u32)| (Handle::from_rgba(w, h, data), (w, h));
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MOST {
        return None;
    }
    let folder = if size > SMALL { "xx-large" } else { "large" };
    let cache = cache_dir()?.join(folder);
    // A thumbnail of a thumbnail would go on for ever.
    if path.starts_with(cache_dir()?) {
        return read_png(path, None).map(handle);
    }
    fs::create_dir_all(&cache).ok()?;
    let _ = fs::set_permissions(&cache, fs::Permissions::from_mode(0o700));
    let out = cache.join(cache_name(path));
    if let Some(p) = read_png(&out, Some(mtime)) {
        return Some(handle(p));
    }
    helper(path, &out, size).ok()?;
    read_png(&out, Some(mtime)).map(handle)
}

/// Set inside the fence. PDF and video decoders are large C programs with a
/// history of holes: they only run there.
const FENCED: &str = "NEXUS_FENCED";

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

/// Run this program again, fenced in, to decode `path` into `out`.
fn helper(path: &Path, out: &Path, size: u32) -> io::Result<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _one = LOCK.lock();
    let own = std::env::current_exe()?;
    let dir = out.parent().ok_or_else(|| io::Error::other("no folder"))?;
    // A folder of its own is all it may write to.
    let room = dir.join(format!(".make-{}", std::process::id()));
    fs::create_dir_all(&room)?;
    let made = room.join("out.png");
    let mut c = if bwrap() {
        let mut c = Command::new("bwrap");
        c.args(["--unshare-all", "--die-with-parent", "--new-session"])
            .args(["--clearenv", "--setenv", "PATH", "/usr/bin:/bin"])
            .args(["--setenv", FENCED, "1", "--setenv", "TMPDIR"])
            .arg(&room)
            // The system to read; no home, no sockets of the session.
            .args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"])
            .args(["--tmpfs", "/tmp", "--tmpfs", "/run", "--tmpfs", "/home"])
            .args(["--tmpfs", "/root", "--tmpfs", "/var", "--tmpfs", "/mnt"])
            .args(["--tmpfs", "/media", "--ro-bind"])
            .arg(&own)
            .arg(&own)
            .arg("--bind")
            .arg(&room)
            .arg(&room)
            .arg("--ro-bind")
            .arg(path)
            .arg(path)
            .arg("--")
            .arg(&own);
        c
    } else {
        Command::new(&own)
    };
    let mut child = c
        .arg("--thumbnail")
        .arg(path)
        .arg(&made)
        .arg(size.to_string())
        .env("TMPDIR", &room)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let began = Instant::now();
    let ok = loop {
        if let Some(status) = child.try_wait()? {
            break status.success();
        }
        if began.elapsed() > Duration::from_secs(SECONDS) {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let moved = if ok { fs::rename(&made, out) } else { Ok(()) };
    let _ = fs::remove_dir_all(&room);
    moved?;
    ok.then_some(())
        .ok_or_else(|| io::Error::other("could not be made"))
}

fn limit() {
    use rustix::process::{Resource, Rlimit, setrlimit};
    for (resource, value) in [
        (Resource::As, MEMORY),
        (Resource::Cpu, SECONDS),
        (Resource::Fsize, 64 << 20),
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

fn write_png(out: &Path, source: &Path, rgba: &image::RgbaImage) -> io::Result<()> {
    let mtime = fs::metadata(source)?
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut e = png::Encoder::new(
        BufWriter::new(File::create(out)?),
        rgba.width(),
        rgba.height(),
    );
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    let fail = io::Error::other::<png::EncodingError>;
    e.add_text_chunk("Thumb::URI".into(), crate::uri::of(source))
        .map_err(fail)?;
    e.add_text_chunk("Thumb::MTime".into(), mtime.to_string())
        .map_err(fail)?;
    let mut w = e.write_header().map_err(fail)?;
    w.write_image_data(rgba).map_err(fail)?;
    w.finish().map_err(fail)
}

fn decode(path: &Path, size: u32) -> io::Result<image::RgbaImage> {
    let ending = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let fail = |m: String| io::Error::other(m);
    let room = PathBuf::from(std::env::var_os("TMPDIR").unwrap_or_else(|| "/tmp".into()));
    let fenced = std::env::var_os(FENCED).is_some();
    let picture = match ending.as_str() {
        "pdf" | "mp4" | "mkv" | "webm" | "avi" | "mov" | "m4v" if !fenced => {
            return Err(fail("only behind the fence".into()));
        }
        "svg" => {
            let data = fs::read(path)?;
            if data.len() > 4 << 20 {
                return Err(fail("too large".into()));
            }
            let mut options = resvg::usvg::Options::default();
            // Nothing but the file itself is read.
            options.image_href_resolver.resolve_string = Box::new(|_, _| None);
            options.fontdb_mut().load_system_fonts();
            let tree =
                resvg::usvg::Tree::from_data(&data, &options).map_err(|e| fail(e.to_string()))?;
            let s = tree.size();
            let scale = size as f32 / s.width().max(s.height());
            let (w, h) = (
                (s.width() * scale).round().max(1.0) as u32,
                (s.height() * scale).round().max(1.0) as u32,
            );
            let mut map = resvg::tiny_skia::Pixmap::new(w, h).ok_or_else(|| fail("size".into()))?;
            resvg::render(
                &tree,
                resvg::tiny_skia::Transform::from_scale(scale, scale),
                &mut map.as_mut(),
            );
            let data: Vec<u8> = map
                .pixels()
                .iter()
                .flat_map(|p| {
                    let c = p.demultiply();
                    [c.red(), c.green(), c.blue(), c.alpha()]
                })
                .collect();
            return image::RgbaImage::from_raw(w, h, data).ok_or_else(|| fail("size".into()));
        }
        "pdf" => {
            let stem = room.join("page");
            let ok = Command::new("pdftoppm")
                .args(["-png", "-singlefile", "-f", "1", "-l", "1", "-scale-to"])
                .arg(size.to_string())
                .arg(path)
                .arg(&stem)
                .status()?
                .success();
            if !ok {
                return Err(fail("pdftoppm".into()));
            }
            open_picture(&stem.with_extension("png"))?
        }
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "m4v" => {
            let frame = room.join("frame.png");
            let ok = Command::new("ffmpegthumbnailer")
                .arg("-i")
                .arg(path)
                .arg("-o")
                .arg(&frame)
                .arg("-s")
                .arg(size.to_string())
                .status()?
                .success();
            if !ok {
                return Err(fail("ffmpegthumbnailer".into()));
            }
            open_picture(&frame)?
        }
        _ => open_picture(path)?,
    };
    let small = if picture.width() > size || picture.height() > size {
        picture.thumbnail(size, size)
    } else {
        picture
    };
    Ok(small.to_rgba8())
}

fn open_picture(path: &Path) -> io::Result<image::DynamicImage> {
    let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(io::Error::other)?;
    let turn = image::ImageDecoder::orientation(&mut decoder);
    let mut picture = image::DynamicImage::from_decoder(decoder).map_err(io::Error::other)?;
    if let Ok(o) = turn {
        picture.apply_orientation(o);
    }
    Ok(picture)
}

/// The helper's whole life: `--thumbnail SOURCE OUT SIZE`.
pub fn run_helper(args: &[std::ffi::OsString]) -> std::process::ExitCode {
    limit();
    let [source, out, size] = args else {
        return std::process::ExitCode::FAILURE;
    };
    let size = size
        .to_string_lossy()
        .parse()
        .unwrap_or(SMALL)
        .clamp(16, LARGE);
    let done = decode(Path::new(source), size)
        .and_then(|p| write_png(Path::new(out), Path::new(source), &p));
    match done {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}
