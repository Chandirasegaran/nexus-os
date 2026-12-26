//! Safe archive unpacking inside bubblewrap, file classification, and
//! finding the runnable program and icon inside an unpacked folder.

use nexus_launcher::{DesktopEntry, parse_desktop_entry};
use std::{
    fs,
    io::Read,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Longest an archive unpack may take, in seconds.
pub const MOST_SECONDS: &str = "600";
/// More than this out of an archive stops it.
pub const MOST_UNPACKED: u64 = 8 << 30;
/// As many files as an app may hold.
pub const MOST_FILES: usize = 100_000;

/// What a file is, by its first bytes and its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Deb,
    AppImage,
    Archive,
    Rpm,
    Windows,
    Other,
}

pub fn file_kind(path: &Path) -> FileKind {
    let mut head = [0u8; 21];
    let n = fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .unwrap_or(0);
    let head = &head[..n];
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().to_lowercase());
    if head.starts_with(b"!<arch>\ndebian-binary") {
        FileKind::Deb
    } else if head.starts_with(b"\x7fELF") && head.get(8..11) == Some(b"AI\x02") {
        FileKind::AppImage
    } else if head.starts_with(b"\xed\xab\xee\xdb") || name.ends_with(".rpm") {
        FileKind::Rpm
    } else if head.starts_with(b"MZ") || name.ends_with(".exe") || name.ends_with(".msi") {
        FileKind::Windows
    } else if nexus_fs::archive::can_extract(path.file_name().unwrap_or_default()) {
        FileKind::Archive
    } else {
        FileKind::Other
    }
}

pub fn word(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Run one file job to its end; every question is answered with "cancel".
pub fn run_job(env: nexus_fs::Env, op: nexus_fs::Op) -> Result<(), String> {
    let (send, receive) = std::sync::mpsc::channel();
    nexus_fs::start(env, op, move |e| match e {
        nexus_fs::Event::Ask(_, answer) => {
            // Unattended unpack/trash declines interactive questions safely.
            let _ = answer.send(nexus_fs::Answer::Cancel);
        }
        nexus_fs::Event::Done(report) => {
            // Best-effort delivery; caller may have timed out.
            let _ = send.send(report);
        }
        _ => {}
    });
    let report = receive.recv().map_err(word)?;
    match report.errors.first() {
        Some((path, why)) => Err(format!(
            "{}: {why}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )),
        None if report.cancelled => Err("It is too large or was stopped.".into()),
        None => Ok(()),
    }
}

/// Unpack into `into`. An entry that tries to leave the folder, a device or a
/// pipe fails the whole archive; set-user bits are never kept.
pub fn unpack_here(archive: &Path, into: &Path) -> Result<(), String> {
    let mut env = nexus_fs::Env::from_system();
    env.unpack_ask_over = MOST_UNPACKED;
    let size = fs::metadata(archive).map_err(word)?.len();
    run_job(
        env,
        nexus_fs::Op::Extract {
            archive: archive.to_owned(),
            dest: into.to_owned(),
        },
    )?;
    let cap = (size / 1024 * 100).clamp(64 * 1024, MOST_UNPACKED / 1024);
    if size_kb(into) > cap {
        return Err("It is too large.".into());
    }
    if walk(into, usize::MAX).len() >= MOST_FILES {
        return Err("It holds too many files.".into());
    }
    Ok(())
}

/// bubblewrap with the system read-only, `ro` binds, `out` as `/run/out`, no
/// network, and a time limit.
pub fn bwrap(ro: &[(&Path, &str)], out: &Path, seconds: &str) -> Command {
    let mut c = Command::new("/usr/bin/timeout");
    c.args([
        "--kill-after=5",
        seconds,
        "/usr/bin/bwrap",
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--setenv",
        "HOME",
        "/tmp",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--symlink",
        "usr/bin",
        "/bin",
        "--ro-bind-try",
        "/etc/ld.so.cache",
        "/etc/ld.so.cache",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]);
    for (from, to) in ro {
        c.arg("--ro-bind").arg(from).arg(to);
    }
    c.arg("--bind")
        .arg(out)
        .arg("/run/out")
        .stdin(Stdio::null());
    c
}

pub fn unpack_sandboxed(archive: &Path, into: &Path) -> Result<(), String> {
    let me = std::env::current_exe().map_err(word)?;
    // The name says what kind it is.
    let inner = Path::new("/run/in").join(archive.file_name().ok_or("no name")?);
    let inner = inner.to_str().ok_or("The file's name is not text.")?;
    let out = bwrap(
        &[(&me, "/run/unpack"), (archive, inner)],
        into,
        MOST_SECONDS,
    )
    .args(["/run/unpack", "--unpack", inner, "/run/out"])
    .output()
    .map_err(word)?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    Err(match out.status.code() {
        Some(124 | 137) => "Unpacking took too long.".into(),
        _ => said
            .lines()
            .last()
            .unwrap_or("It could not be unpacked.")
            .to_owned(),
    })
}

/// Files below `root` (relative and full path), to `depth` folders; links are
/// not followed.
pub fn walk(root: &Path, depth: usize) -> Vec<(PathBuf, PathBuf)> {
    let mut found = Vec::new();
    let mut todo = vec![(root.to_owned(), 0)];
    while let Some((dir, level)) = todo.pop() {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() && level < depth {
                todo.push((e.path(), level + 1));
            } else if kind.is_file() && found.len() < MOST_FILES {
                let rel = e.path().strip_prefix(root).unwrap_or(&e.path()).to_owned();
                found.push((rel, e.path()));
            }
        }
    }
    found.sort();
    found
}

/// Programs that could be the app, the likeliest first, and whether to ask.
pub fn programs(seen: &[(PathBuf, PathBuf)], name: &str) -> (Vec<PathBuf>, bool) {
    let wanted = slug(name);
    let desktop_exec = desktop_execs(seen);
    let mut all: Vec<(i32, PathBuf)> = seen
        .iter()
        .filter_map(|(rel, full)| score_program(rel, full, &wanted, &desktop_exec))
        .collect();
    all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let unsure = all.len() > 1 && all[0].0 - all[1].0 < 20;
    (all.into_iter().take(8).map(|a| a.1).collect(), unsure)
}

fn desktop_execs(seen: &[(PathBuf, PathBuf)]) -> Vec<String> {
    seen.iter()
        .filter(|f| f.0.extension().is_some_and(|x| x == "desktop"))
        .filter_map(|f| {
            let mut text = String::new();
            let file = fs::File::open(&f.1).ok()?;
            file.take(1 << 20).read_to_string(&mut text).ok()?;
            Some(text)
        })
        .filter_map(|t| {
            let exec = t.lines().find_map(|l| l.strip_prefix("Exec="))?;
            let first = exec.split_whitespace().next()?.trim_matches('"');
            Some(Path::new(first).file_name()?.to_str()?.to_owned())
        })
        .collect()
}

fn score_program(
    rel: &Path,
    full: &Path,
    wanted: &str,
    desktop_exec: &[String],
) -> Option<(i32, PathBuf)> {
    let file = rel.file_name()?.to_str()?;
    if file.contains(".so") || rel.to_str()?.chars().any(char::is_control) {
        return None;
    }
    let mut head = [0u8; 4];
    fs::File::open(full).ok()?.read_exact(&mut head).ok()?;
    let elf = head == *b"\x7fELF";
    let script =
        head.starts_with(b"#!") && fs::metadata(full).ok()?.permissions().mode() & 0o111 != 0;
    if !elf && !script {
        return None;
    }
    let base = slug(file.trim_end_matches(".sh").trim_end_matches(".bin"));
    let mut score = 0;
    if desktop_exec.iter().any(|d| d == file) {
        score += 100;
    }
    if base == wanted {
        score += 50;
    } else if base.contains(wanted) || wanted.contains(&base) {
        score += 20;
    }
    if ["run", "start", "apprun"].contains(&base.as_str()) {
        score += 10;
    }
    if ["uninstall", "setup", "update", "crash", "helper"]
        .iter()
        .any(|w| base.contains(w))
    {
        score -= 30;
    }
    score -= rel.components().count() as i32;
    Some((score, rel.to_owned()))
}

pub fn is_source(seen: &[(PathBuf, PathBuf)]) -> bool {
    const MARKS: [&str; 8] = [
        "Makefile",
        "configure",
        "CMakeLists.txt",
        "Cargo.toml",
        "meson.build",
        "setup.py",
        "package.json",
        "go.mod",
    ];
    seen.iter().any(|(rel, _)| {
        let n = rel.file_name().and_then(|n| n.to_str()).unwrap_or("");
        MARKS.contains(&n) || n.ends_with(".c") || n.ends_with(".cpp")
    })
}

/// The menu entry an unpacked program brings, the one that starts `program`
/// if there are several.
pub fn menu_of(seen: &[(PathBuf, PathBuf)], program: &Path) -> Option<DesktopEntry> {
    let wanted = program.file_name();
    let mut entries: Vec<DesktopEntry> = seen
        .iter()
        .filter(|f| f.0.extension().is_some_and(|x| x == "desktop"))
        .filter_map(|f| {
            let mut text = String::new();
            let file = fs::File::open(&f.1).ok()?;
            file.take(1 << 20).read_to_string(&mut text).ok()?;
            parse_desktop_entry(&text)
        })
        .collect();
    let starts = entries.iter().position(|e| {
        e.exec
            .split_whitespace()
            .next()
            .is_some_and(|w| Path::new(w.trim_matches('"')).file_name() == wanted)
    });
    (!entries.is_empty()).then(|| entries.swap_remove(starts.unwrap_or(0)))
}

/// The largest picture the window reads.
pub(crate) const MOST_ICON: u64 = 2 << 20;
/// How deep a program may hide its icon.
pub(crate) const ICON_DEPTH: usize = 8;
/// The widest picture that is opened.
const MOST_SIDE: u32 = 4096;

/// "png", "svg" or "ico" and the side in pixels, by what is in the file. `None`
/// for anything else, for a picture that is far from square or too large, and
/// for a drawing that reaches for other files.
pub(crate) fn picture(path: &Path) -> Option<(&'static str, u32)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() >= MOST_ICON {
        return None;
    }
    let mut head = [0u8; 256];
    let n = fs::File::open(path).ok()?.read(&mut head).ok()?;
    let head = &head[..n];
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        let side = |at: usize| Some(u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?));
        let (w, h) = (side(16)?, side(20)?);
        let square = w > 0 && u64::from(w.abs_diff(h)) * 10 <= u64::from(w);
        return (square && w <= MOST_SIDE && h <= MOST_SIDE).then_some(("png", w));
    }
    if head.starts_with(b"\0\0\x01\0") {
        // Its first picture's width; 0 stands for 256.
        let w = *head.get(6)?;
        return Some(("ico", if w == 0 { 256 } else { u32::from(w) }));
    }
    let text = String::from_utf8_lossy(head);
    let start = text.trim_start_matches('\u{feff}').trim_start();
    let svg = start.starts_with("<svg")
        || (start.starts_with("<?xml") && path.extension()? == "svg");
    (svg && self_contained(path)).then_some(("svg", 512))
}

/// An SVG that brings everything it draws: no picture by address, and no
/// entities of its own.
fn self_contained(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let text = String::from_utf8_lossy(&bytes);
    !["<image", "<!ENTITY", "feImage", "@import"]
        .iter()
        .any(|w| text.contains(w))
}

/// The picture as the menus take it: PNG or SVG. An `.ico` becomes a PNG, and
/// a PNG is opened within limits to see that it is one.
pub(crate) fn ready_picture(path: &Path) -> Option<(Vec<u8>, &'static str)> {
    let kind = picture(path)?.0;
    let bytes = fs::read(path).ok()?;
    if kind == "svg" {
        return Some((bytes, "svg"));
    }
    decoded(bytes).map(|png| (png, "png"))
}

/// Any raster picture we read, as a PNG of at most 512 pixels.
pub(crate) fn decoded(bytes: Vec<u8>) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MOST_SIDE);
    limits.max_image_height = Some(MOST_SIDE);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    let png = reader.format() == Some(image::ImageFormat::Png);
    let picture = reader.decode().ok()?;
    if png && picture.width() <= 512 && picture.height() <= 512 {
        return Some(bytes);
    }
    let small = if picture.width() > 512 || picture.height() > 512 {
        picture.thumbnail(512, 512)
    } else {
        picture
    };
    let mut out = std::io::Cursor::new(Vec::new());
    small.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// "logo-512@2x" is "logo".
pub(crate) fn bare(stem: &str) -> String {
    let mut s = slug(stem);
    while let Some((head, tail)) = s.rsplit_once('-') {
        let size = tail.trim_end_matches("px").trim_end_matches('x');
        if size.is_empty() || !size.chars().all(|c| c.is_ascii_digit() || c == 'x') {
            break;
        }
        s = head.to_owned();
    }
    s
}

/// How much a file looks like the app's icon; 0 for not at all.
pub(crate) fn icon_score(rel: &Path, names: &[String], menu_icon: &str) -> i32 {
    let Some(stem) = rel.file_stem().map(|s| s.to_string_lossy()) else {
        return 0;
    };
    let path = rel.to_string_lossy().to_lowercase();
    if path.contains("node_modules/") {
        return 0;
    }
    if !menu_icon.is_empty() && (stem == menu_icon || rel == Path::new(menu_icon)) {
        return 100;
    }
    let stem = bare(&stem);
    let theme = (path.contains("share/icons/") && path.contains("/apps/"))
        || path.contains("share/pixmaps/");
    let mut score = if theme {
        80
    } else if names.contains(&stem) {
        70
    } else if ["icon", "logo", "appicon", "app-icon"].contains(&stem.as_str()) {
        60
    } else if names.iter().any(|n| stem.contains(n.as_str())) {
        45
    } else if stem.contains("icon") || stem.contains("logo") {
        40
    } else {
        return 0;
    };
    // Variants for one place, and the pictures of parts the program uses.
    let odd = [
        "white", "black", "mono", "tray", "notif", "symbolic", "badge", "overlay", "disabled",
        "splash", "banner",
    ];
    if odd.iter().any(|w| stem.contains(w)) {
        score -= 25;
    }
    if path.contains("packages/") {
        score -= 30;
    }
    score
}

/// A picture that could be the program's icon.
pub(crate) struct Icon {
    pub score: i32,
    pub side: u32,
    pub path: PathBuf,
    /// Its name without size, to tell copies of one picture.
    pub stem: String,
}

/// By score, then the largest up to 512; beyond that only for want of another.
pub(crate) fn best_first(all: &mut [Icon]) {
    let size = |i: &Icon| if i.side > 512 { 255 } else { i.side };
    all.sort_by(|a, b| (b.score, size(b)).cmp(&(a.score, size(a))).then_with(|| a.path.cmp(&b.path)));
}

/// The pictures among the files of an unpacked program, the best first. `seen`
/// is `walk(root, ..)`; `menu_icon` is the `Icon=` of its own menu entry and
/// `names` what the program is called.
pub(crate) fn icons_in(
    root: &Path,
    seen: &[(PathBuf, PathBuf)],
    names: &[String],
    menu_icon: &str,
) -> Vec<Icon> {
    let names: Vec<String> = names.iter().map(|n| slug(n)).collect();
    // `.DirIcon` of an AppDir is often a link; followed inside the folder only.
    let dir_icon = fs::canonicalize(root.join(".DirIcon"))
        .ok()
        .filter(|real| fs::canonicalize(root).is_ok_and(|r| real.starts_with(r)))
        .map(|real| (90, real, String::new()));
    let mut all: Vec<Icon> = seen
        .iter()
        // Our own copies are not the program's.
        .filter(|(rel, _)| !rel.to_string_lossy().contains(".nexus-"))
        .filter_map(|(rel, full)| {
            let score = icon_score(rel, &names, menu_icon);
            let stem = bare(&rel.file_stem()?.to_string_lossy());
            (score > 0).then(|| (score, full.clone(), stem))
        })
        .chain(dir_icon)
        .filter_map(|(score, path, stem)| {
            let (_, side) = picture(&path)?;
            Some(Icon { score, side, path, stem })
        })
        .collect();
    best_first(&mut all);
    all
}

pub fn size_kb(dir: &Path) -> u64 {
    let mut total = 0;
    let mut todo = vec![dir.to_owned()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            match fs::symlink_metadata(e.path()) {
                Ok(m) if m.is_dir() => todo.push(e.path()),
                Ok(m) => total += m.len(),
                Err(_) => {}
            }
        }
    }
    total.div_ceil(1024)
}

/// "Foo-Bar-1.2.3-linux-x86_64.tar.gz" is ("Foo-Bar", "1.2.3").
pub fn name_and_version(file: &str) -> (String, String) {
    let mut stem = file;
    for end in [
        ".appimage",
        ".tar.gz",
        ".tar.xz",
        ".tar.bz2",
        ".tar.zst",
        ".tgz",
        ".txz",
        ".zip",
        ".7z",
        ".tar",
    ] {
        let cut = stem.len().saturating_sub(end.len());
        if cut > 0 && stem.get(cut..).is_some_and(|s| s.eq_ignore_ascii_case(end)) {
            stem = &stem[..cut];
            break;
        }
    }
    let mut name = Vec::new();
    let mut version = String::new();
    for part in stem.split(['-', '_', ' ']) {
        let low = part.to_lowercase();
        let digits = low.strip_prefix('v').unwrap_or(&low);
        if ["linux", "x86", "x64", "64", "x86_64", "amd64", "portable"].contains(&low.as_str()) {
            continue;
        }
        if digits.starts_with(|c: char| c.is_ascii_digit()) && !name.is_empty() {
            if version.is_empty() {
                version = clean(digits);
            }
        } else if version.is_empty() {
            name.push(part);
        }
    }
    let name = clean(&name.join("-"));
    (if name.is_empty() { "App".into() } else { name }, version)
}

pub fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let s: Vec<&str> = s.split('-').filter(|p| !p.is_empty()).collect();
    let s: String = s.join("-").chars().take(60).collect();
    if s.is_empty() { "app".into() } else { s }
}

pub fn title(name: &str) -> String {
    let mut c = name.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// One line, short, and nothing that ends it.
pub fn clean(text: &str) -> String {
    let marks = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
    text.chars()
        .filter(|c| !c.is_control() && !marks(*c))
        .take(80)
        .collect()
}

/// An argument of an `Exec=` line.
pub fn quoted(path: &str) -> String {
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn free_folder(dir: &Path, name: &str) -> PathBuf {
    let mut at = dir.join(name);
    let mut n = 2;
    while at.exists() {
        at = dir.join(format!("{name}-{n}"));
        n += 1;
    }
    at
}
