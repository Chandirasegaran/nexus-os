//! Thumbnails. Broken and hostile files are a common way in, so every file is
//! decoded by a second copy of this program that may not use the network,
//! may only read, and has little memory and time. Results go to the cache the
//! whole desktop shares (`~/.cache/thumbnails`).

use iced::advanced::image::Handle;
use iced::futures::channel::mpsc::UnboundedSender;
use shell_core::filetype::{self, FileType};
use shell_core::icons::IconId;
use md5::{Digest, Md5};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read};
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

/// Whether it is worth looking into a file of this name: there may be a
/// preview, or the name does not say what it is.
pub fn can(name: &str) -> bool {
    use IconId as I;
    let t = filetype::of_name(name);
    match t.icon {
        I::Image | I::Raw | I::Pdf | I::Video | I::Song | I::Font | I::Unknown => true,
        // Text whose first lines can be shown.
        I::Doc | I::Markdown | I::Script | I::Code | I::Web | I::Data | I::Config => true,
        I::Log | I::Subtitles => true,
        I::Drawing => ends(name, &["svg"]),
        I::Ebook => ends(name, &["epub"]),
        I::Spreadsheet => ends(name, &["csv", "tsv"]),
        _ => false,
    }
}

fn ends(name: &str, endings: &[&str]) -> bool {
    let lower = name.to_lowercase();
    endings.iter().any(|e| {
        lower
            .strip_suffix(e)
            .is_some_and(|rest| rest.ends_with('.'))
    })
}

/// The first bytes, for telling what a file is. Nothing is decoded here.
pub fn head(path: &Path) -> Vec<u8> {
    let mut head = Vec::new();
    if let Ok(f) = File::open(path) {
        let _ = f.take(4 << 10).read_to_end(&mut head);
    }
    head
}

/// What a file is, after a look at its first bytes.
pub fn kind(path: &Path) -> FileType {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match fs::metadata(path) {
        Ok(m) if m.is_file() => filetype::of_file(&name, m.len(), &head(path)),
        _ => filetype::of_name(&name),
    }
}

/// A decoded picture.
#[derive(Debug, Clone)]
pub struct Made {
    pub path: PathBuf,
    pub mtime: i64,
    /// `None`: it could not be made.
    pub picture: Option<(Handle, (u32, u32))>,
    /// What it is, when the first bytes say more than the name.
    pub kind: Option<FileType>,
}

/// Pixels and their size.
type Picture = (Handle, (u32, u32));

#[derive(Default)]
pub struct Thumbs {
    ready: HashMap<PathBuf, (i64, Option<Picture>)>,
    kinds: HashMap<PathBuf, (i64, FileType)>,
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

    /// What it is, when that was found to differ from what its name says.
    pub fn kind(&self, path: &Path, mtime: i64) -> Option<&FileType> {
        self.kinds.get(path).filter(|k| k.0 == mtime).map(|k| &k.1)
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
            self.kinds.clear();
            self.asked.clear();
        }
        self.asked.remove(&(made.path.clone(), made.mtime));
        if let Some(kind) = made.kind {
            self.kinds.insert(made.path.clone(), (made.mtime, kind));
        }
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
                    let found = kind(&path);
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let kind = (found != filetype::of_name(&name)).then(|| found.clone());
                    let picture = make(&path, mtime, size);
                    let _ = reply.unbounded_send(Made {
                        path,
                        mtime,
                        picture,
                        kind,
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
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    // Nothing is started for a file that can have no preview.
    let what = Preview::of(path)?;
    // Of a film, a song or a text only a small part is read.
    let whole = !matches!(what, Preview::Video | Preview::Music | Preview::Text);
    if whole && meta.len() > MOST {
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

/// Kinds whose first lines say what is in them.
pub fn reads_as_text(icon: IconId) -> bool {
    use IconId as I;
    matches!(
        icon,
        I::Doc
            | I::Markdown
            | I::Script
            | I::Code
            | I::Web
            | I::Data
            | I::Config
            | I::Log
            | I::Subtitles
            | I::Spreadsheet
    )
}

/// How a preview is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Preview {
    Picture,
    Svg,
    Heif,
    Raw,
    Pdf,
    Video,
    Music,
    Epub,
    Font,
    Text,
}

/// A text that may hold passwords or keys: its words never go into the store of
/// pictures. Anything hidden or in a hidden folder (.env, .ssh, .aws), and
/// names that say it.
fn private(path: &Path) -> bool {
    let hidden = path
        .components()
        .any(|c| matches!(c, std::path::Component::Normal(n) if n.to_string_lossy().starts_with('.')));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    hidden
        || name.starts_with("id_")
        || name.ends_with(".env")
        || ["password", "passwd", "secret", "credential", "token", "recovery", "apikey", "api_key"]
            .iter()
            .any(|w| name.contains(w))
}

impl Preview {
    fn of(path: &Path) -> Option<Self> {
        use IconId as I;
        let name = path.file_name()?.to_string_lossy().into_owned();
        let found = kind(path);
        let name_can = can(&name);
        Some(match found.icon {
            I::Image => match filetype::sniff(&head(path)) {
                Some("image/heif" | "image/avif") => Self::Heif,
                _ if ends(&name, &["heic", "heif", "avif"]) => Self::Heif,
                _ => Self::Picture,
            },
            I::Drawing if name_can => Self::Svg,
            I::Raw => Self::Raw,
            I::Pdf => Self::Pdf,
            I::Video => Self::Video,
            I::Song => Self::Music,
            I::Ebook if name_can => Self::Epub,
            I::Font => Self::Font,
            i if reads_as_text(i) && !private(path) && filetype::is_text(&head(path)) => {
                Self::Text
            }
            _ => return None,
        })
    }
}

/// Run a decoder of the system, which writes a picture.
fn run(command: &mut Command, name: &str) -> io::Result<()> {
    command
        .status()?
        .success()
        .then_some(())
        .ok_or_else(|| io::Error::other(name.to_owned()))
}

fn decode(path: &Path, size: u32) -> io::Result<image::RgbaImage> {
    let fail = |m: &str| io::Error::other(m.to_owned());
    let room = PathBuf::from(std::env::var_os("TMPDIR").unwrap_or_else(|| "/tmp".into()));
    let what = Preview::of(path).ok_or_else(|| fail("nothing to show"))?;
    // Only plain pictures are read without the fence.
    if std::env::var_os(FENCED).is_none() && !matches!(what, Preview::Picture | Preview::Svg) {
        return Err(fail("only behind the fence"));
    }
    let picture = match what {
        Preview::Picture => open_picture(path)?,
        Preview::Svg => return svg_file(path, size),
        Preview::Heif => {
            let out = room.join("heif.png");
            run(Command::new("heif-dec").arg(path).arg(&out), "heif-dec")?;
            // A file with several pictures gives several: the first one.
            let first = room.join("heif-1.png");
            open_picture(if out.exists() { &out } else { &first })?
        }
        Preview::Raw => raw(path)?,
        Preview::Pdf => {
            let stem = room.join("page");
            run(
                Command::new("pdftoppm")
                    .args(["-png", "-singlefile", "-f", "1", "-l", "1", "-scale-to"])
                    .arg(size.to_string())
                    .arg(path)
                    .arg(&stem),
                "pdftoppm",
            )?;
            open_picture(&stem.with_extension("png"))?
        }
        Preview::Video => {
            let frame = room.join("frame.png");
            run(
                Command::new("ffmpegthumbnailer")
                    .arg("-i")
                    .arg(path)
                    .arg("-o")
                    .arg(&frame)
                    .arg("-s")
                    .arg(size.to_string()),
                "ffmpegthumbnailer",
            )?;
            open_picture(&frame)?
        }
        Preview::Music => cover(path)?,
        Preview::Epub => epub(path)?,
        Preview::Font => return font(path, size),
        Preview::Text => return text(path, size),
    };
    let small = if picture.width() > size || picture.height() > size {
        picture.thumbnail(size, size)
    } else {
        picture
    };
    Ok(small.to_rgba8())
}

fn from_memory(data: &[u8]) -> io::Result<image::DynamicImage> {
    let mut reader = image::ImageReader::new(io::Cursor::new(data)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    reader.decode().map_err(io::Error::other)
}

/// The turn a camera wrote into a TIFF-like file, 1 when there is none.
fn tiff_turn(data: &[u8]) -> u8 {
    let little = match data.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return 1,
    };
    let number = |at: usize, n: usize| -> Option<u32> {
        let b = data.get(at..at.checked_add(n)?)?;
        let step = |v: u32, &x: &u8| v << 8 | u32::from(x);
        Some(if little {
            b.iter().rev().fold(0, step)
        } else {
            b.iter().fold(0, step)
        })
    };
    let find = || {
        let start = number(4, 4)? as usize;
        (0..number(start, 2)?.min(200) as usize)
            .map(|i| start + 2 + i * 12)
            .find(|&at| number(at, 2) == Some(0x0112))
            .and_then(|at| number(at + 8, 2))
    };
    u8::try_from(find().unwrap_or(1)).unwrap_or(1)
}

/// The picture a camera keeps inside its raw file: the largest JPEG in it that
/// can be read. The raw data itself is not developed.
fn raw(path: &Path) -> io::Result<image::DynamicImage> {
    let data = fs::read(path)?;
    let mut found: Vec<(u64, usize)> = data
        .windows(3)
        .enumerate()
        .filter(|(_, w)| w == b"\xff\xd8\xff")
        .take(64)
        .filter_map(|(at, _)| {
            let (w, h) = image::ImageReader::with_format(
                io::Cursor::new(&data[at..]),
                image::ImageFormat::Jpeg,
            )
            .into_dimensions()
            .ok()?;
            let pixels = u64::from(w) * u64::from(h);
            (pixels <= 120_000_000).then_some((pixels, at))
        })
        .collect();
    found.sort_unstable_by(|a, b| b.cmp(a));
    let mut picture = found
        .iter()
        .take(4)
        .find_map(|&(_, at)| from_memory(&data[at..]).ok())
        .ok_or_else(|| io::Error::other("no picture inside"))?;
    if let Some(turn) = image::metadata::Orientation::from_exif(tiff_turn(&data)) {
        picture.apply_orientation(turn);
    }
    Ok(picture)
}

/// The cover kept in a music file.
fn cover(path: &Path) -> io::Result<image::DynamicImage> {
    use lofty::file::TaggedFileExt;
    use lofty::picture::PictureType;
    let file = lofty::read_from_path(path).map_err(io::Error::other)?;
    let pictures = || file.tags().iter().flat_map(|t| t.pictures());
    let one = pictures()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures().next())
        .ok_or_else(|| io::Error::other("no cover"))?;
    from_memory(one.data())
}

/// The value of `name="..."` inside one tag.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!(" {name}="))? + name.len() + 2;
    let quote = tag[at..].chars().next().filter(|c| matches!(c, '"' | '\''))?;
    tag[at + 1..].split(quote).next()
}

/// The path inside the book that `href` in the file `from` points to.
fn inside(from: &str, href: &str) -> String {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for p in href.split('/') {
        match p {
            ".." => drop(parts.pop()),
            "." | "" => {}
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// Where the cover is, as the book's list of parts says.
fn cover_href(list: &str) -> Option<&str> {
    let tags = || list.split('<').map(|t| t.split('>').next().unwrap_or(t));
    let items = || tags().filter(|t| t.starts_with("item "));
    let marked = items().find(|t| {
        attribute(t, "properties").is_some_and(|p| p.split(' ').any(|w| w == "cover-image"))
    });
    let named = || {
        let id = tags()
            .filter(|t| t.starts_with("meta "))
            .find(|t| attribute(t, "name") == Some("cover"))
            .and_then(|t| attribute(t, "content"))?;
        items().find(|t| attribute(t, "id") == Some(id))
    };
    attribute(marked.or_else(named)?, "href")
}

/// The cover of an e-book.
fn epub(path: &Path) -> io::Result<image::DynamicImage> {
    let mut book =
        zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(io::Error::other)?;
    let mut read = |name: &str, most: u64| -> io::Result<Vec<u8>> {
        let mut data = Vec::new();
        let part = book.by_name(name).map_err(io::Error::other)?;
        part.take(most).read_to_end(&mut data)?;
        Ok(data)
    };
    let none = || io::Error::other("no cover");
    let container = read("META-INF/container.xml", 64 << 10)?;
    let container = String::from_utf8_lossy(&container);
    let tag = container.split("<rootfile ").nth(1).ok_or_else(none)?;
    let list_at = attribute(&format!(" {tag}"), "full-path")
        .ok_or_else(none)?
        .to_owned();
    let list = read(&list_at, 1 << 20)?;
    let list = String::from_utf8_lossy(&list);
    let href = cover_href(&list).ok_or_else(none)?;
    from_memory(&read(&inside(&list_at, href), 16 << 20)?)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The first lines of a text as a small page.
fn page(start: &[u8]) -> Option<String> {
    let lines: Vec<String> = String::from_utf8_lossy(start)
        .lines()
        .take(14)
        .map(|l| {
            l.replace('\t', "    ")
                .chars()
                .filter(|c| !c.is_control() && !matches!(c, '\u{fffe}' | '\u{ffff}'))
                .take(30)
                .collect()
        })
        .collect();
    if lines.iter().all(|l: &String| l.trim().is_empty()) {
        return None;
    }
    let mut svg = String::from(
        "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='256'>\
         <rect x='1' y='1' width='198' height='254' fill='#fff' stroke='#8794a8' stroke-width='2'/>",
    );
    for (n, line) in lines.iter().enumerate() {
        let y = 26 + n * 17;
        svg.push_str(&format!(
            "<text x='12' y='{y}' font-family=\"'Noto Sans Mono', 'Spline Sans Mono', 'DejaVu Sans Mono'\" font-size='13' fill='#1f2937' \
             xml:space='preserve'>{}</text>",
            escape(line)
        ));
    }
    svg.push_str("</svg>");
    Some(svg)
}

fn text(path: &Path, size: u32) -> io::Result<image::RgbaImage> {
    let mut start = Vec::new();
    File::open(path)?.take(8 << 10).read_to_end(&mut start)?;
    let svg = page(&start).ok_or_else(|| io::Error::other("empty"))?;
    let mut options = resvg::usvg::Options::default();
    options.fontdb_mut().load_system_fonts();
    draw_svg(svg.as_bytes(), &options, size)
}

/// "Aa" in the font itself.
fn font(path: &Path, size: u32) -> io::Result<image::RgbaImage> {
    let none = || io::Error::other("not a font that can be shown");
    let mut options = resvg::usvg::Options::default();
    options.fontdb_mut().load_font_file(path)?;
    let face = options.fontdb.faces().next().ok_or_else(none)?;
    let family = escape(&face.families.first().ok_or_else(none)?.0);
    let weight = face.weight.0;
    let style = match face.style {
        resvg::usvg::fontdb::Style::Italic => "italic",
        resvg::usvg::fontdb::Style::Oblique => "oblique",
        resvg::usvg::fontdb::Style::Normal => "normal",
    };
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='256' height='256'>\
         <rect x='2' y='2' width='252' height='252' rx='20' fill='#fff' stroke='#8794a8' stroke-width='3'/>\
         <text x='128' y='170' text-anchor='middle' font-family=\"'{family}'\" font-weight='{weight}' \
         font-style='{style}' font-size='128' fill='#111827'>Aa</text></svg>"
    );
    draw_svg(svg.as_bytes(), &options, size)
}

fn draw_svg(
    data: &[u8],
    options: &resvg::usvg::Options,
    size: u32,
) -> io::Result<image::RgbaImage> {
    let fail = |m: &str| io::Error::other(m.to_owned());
    let tree = resvg::usvg::Tree::from_data(data, options).map_err(io::Error::other)?;
    let s = tree.size();
    let scale = size as f32 / s.width().max(s.height());
    let (w, h) = (
        (s.width() * scale).round().max(1.0) as u32,
        (s.height() * scale).round().max(1.0) as u32,
    );
    let mut map = resvg::tiny_skia::Pixmap::new(w, h).ok_or_else(|| fail("size"))?;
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
    image::RgbaImage::from_raw(w, h, data).ok_or_else(|| fail("size"))
}

fn svg_file(path: &Path, size: u32) -> io::Result<image::RgbaImage> {
    let data = fs::read(path)?;
    if data.len() > 4 << 20 {
        return Err(io::Error::other("too large"));
    }
    let mut options = resvg::usvg::Options::default();
    // Nothing but the file itself is read.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options.fontdb_mut().load_system_fonts();
    draw_svg(&data, &options, size)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_gets_a_preview() {
        for name in [
            "a.png", "a.HEIC", "a.avif", "a.tiff", "a.cr2", "a.pdf", "a.mkv", "a.mp3", "a.epub",
            "a.ttf", "a.txt", "a.md", "a.py", "a.csv", "a.svg", "noending",
        ] {
            assert!(can(name), "{name}");
        }
        for name in ["a.zip", "a.deb", "a.exe", "a.pem", "a.docx", "a.odg", "a.mobi", "a.iso"] {
            assert!(!can(name), "{name}");
        }
    }

    #[test]
    fn texts_with_passwords_get_no_preview() {
        let dir = std::env::temp_dir().join(format!("nexus-private-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".ssh")).unwrap();
        for (name, shown) in [
            ("notes.txt", true),
            (".env", false),
            ("prod.env", false),
            ("My passwords.txt", false),
            ("id_ed25519", false),
            (".ssh/config", false),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, "KEY=hunter2\n").unwrap();
            assert_eq!(Preview::of(&path).is_some(), shown, "{name}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_text_becomes_a_page_and_markup_stays_words() {
        let svg = page(b"a < b & \"c\"\n\x01<script>").unwrap_or_default();
        assert!(svg.contains("a &lt; b &amp; &quot;c&quot;"), "{svg}");
        assert!(svg.contains("&lt;script&gt;"));
        assert!(page(b" \n\n").is_none());
    }

    #[test]
    fn the_cover_of_a_book_is_found() {
        let three = r#"<item id="x" href="a.xhtml"/><item id="i" properties="cover-image" href="img/c.jpg"/>"#;
        assert_eq!(cover_href(three), Some("img/c.jpg"));
        let two = r#"<meta name="cover" content="c1"/><item href="c.png" id="c1"/>"#;
        assert_eq!(cover_href(two), Some("c.png"));
        assert_eq!(cover_href("<item id='a' href='a'/>"), None);
        assert_eq!(inside("OPS/book.opf", "../c.png"), "c.png");
        assert_eq!(inside("OPS/book.opf", "img/c.png"), "OPS/img/c.png");
    }

    #[test]
    fn a_raw_file_says_how_it_is_turned() {
        let le = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0";
        assert_eq!(tiff_turn(le), 6);
        assert_eq!(tiff_turn(b"MM\0*\0\0\0\xff"), 1);
        assert_eq!(tiff_turn(b"xx"), 1);
    }
}
