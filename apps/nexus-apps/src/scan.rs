//! What a program says about itself in its own files, and, only when no file
//! gives a version, by being asked inside the sandbox. The sources follow
//! linux-installer's `detect.rs` (MIT, by the owner of NexusOS).
//!
//! All of it is untrusted: every text is cleaned and cut, every file is read
//! up to a limit, and no name from inside a file is used as a path outside it.

use crate::unpack::{self, bwrap, clean, walk};
use nexus_launcher::{DesktopEntry, parse_desktop_entry};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
};

const MOST_TEXT: u64 = 1 << 20;
const MOST_ASAR_HEADER: u64 = 8 << 20;
const MOST_ASAR_ENTRIES: usize = 20_000;
const ASAR: &str = "resources/app.asar";

/// What the files say. Empty where they say nothing.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Details {
    pub name: Option<String>,
    pub version: Option<String>,
    pub wm_class: Option<String>,
    /// The main program, relative to the app's folder.
    pub program: Option<PathBuf>,
    /// An icon named by a file, relative to the app's folder.
    pub icon: Option<PathBuf>,
    /// Menu categories as the files write them.
    pub categories: Vec<String>,
}

impl Details {
    /// Fill the gaps of `self` from `other`.
    fn or(mut self, other: Details) -> Details {
        self.name = self.name.or(other.name);
        self.version = self.version.or(other.version);
        self.wm_class = self.wm_class.or(other.wm_class);
        self.program = self.program.or(other.program);
        self.icon = self.icon.or(other.icon);
        if self.categories.is_empty() {
            self.categories = other.categories;
        }
        self
    }
}

/// Everything the files under `root` tell, the surest source first.
/// `menu` is the program's own menu entry, if it brings one.
pub fn from_files(root: &Path, menu: Option<&DesktopEntry>) -> Details {
    jetbrains(root)
        .or(mozilla(root))
        .or(desktop(menu))
        .or(electron(root))
        .or(appstream(root))
        .or(version_file(root))
}

fn some(text: &str) -> Option<String> {
    Some(clean(text.trim())).filter(|s| !s.is_empty())
}

fn field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).and_then(some)
}

/// A path a file names, if it stays inside the folder.
fn inside(text: &str) -> Option<PathBuf> {
    let p = Path::new(text);
    let plain = p
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    (plain && !text.is_empty() && !text.chars().any(char::is_control)).then(|| p.to_owned())
}

/// A file of the package, by a path that does not leave it through a link.
fn read(root: &Path, rel: &str) -> Option<String> {
    let real = fs::canonicalize(root.join(rel)).ok()?;
    if !real.starts_with(fs::canonicalize(root).ok()?) || !real.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(real)
        .ok()?
        .take(MOST_TEXT)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn json(root: &Path, rel: &str) -> Option<Value> {
    serde_json::from_str(&read(root, rel)?).ok()
}

/// JetBrains programs and Android Studio: `product-info.json`.
fn jetbrains(root: &Path) -> Details {
    let mut d = Details::default();
    let Some(v) = json(root, "product-info.json") else {
        return d;
    };
    d.name = field(&v, "name");
    // "version" is often a build number; the settings folder's name holds the
    // version people know.
    d.version = field(&v, "dataDirectoryName")
        .and_then(|s| find_version(&s))
        .or_else(|| field(&v, "version").filter(|s| !s.contains('-')));
    d.icon = field(&v, "svgIconPath").and_then(|p| inside(&p));
    let launch = v.get("launch").and_then(Value::as_array);
    let linux = launch.and_then(|l| {
        l.iter()
            .find(|l| l.get("os").and_then(Value::as_str) == Some("Linux"))
            .or(l.first())
    });
    if let Some(l) = linux {
        d.program = field(l, "launcherPath").and_then(|p| inside(&p));
        d.wm_class = field(l, "startupWmClass");
    }
    d
}

/// Firefox, Thunderbird and their relatives: `application.ini`.
fn mozilla(root: &Path) -> Details {
    let mut d = Details::default();
    let Some(text) = read(root, "application.ini") else {
        return d;
    };
    let mut in_app = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_app = line == "[App]";
        } else if in_app {
            if let Some(v) = line.strip_prefix("Version=") {
                d.version = some(v);
            } else if let Some(v) = line.strip_prefix("Name=") {
                d.name = some(v);
            } else if let Some(v) = line.strip_prefix("RemotingName=") {
                d.wm_class = some(v);
            }
        }
    }
    d
}

fn desktop(menu: Option<&DesktopEntry>) -> Details {
    let Some(m) = menu else {
        return Details::default();
    };
    Details {
        name: some(&m.name),
        wm_class: some(&m.wm_class),
        categories: m.categories.iter().filter_map(|c| some(c)).collect(),
        ..Details::default()
    }
}

/// The app's asar, only when it really is inside the package: a folder on the
/// way could be a link to somewhere else.
fn asar_of(root: &Path) -> Option<Asar> {
    let real = fs::canonicalize(root.join(ASAR)).ok()?;
    real.starts_with(fs::canonicalize(root).ok()?)
        .then(|| Asar::open(&real))
        .flatten()
}

/// An Electron app's `package.json`.
fn package_json(v: &Value) -> Details {
    Details {
        name: field(v, "productName"),
        version: field(v, "version"),
        wm_class: field(v, "desktopName").and_then(|s| some(s.trim_end_matches(".desktop"))),
        ..Details::default()
    }
}

/// Unpacked as `resources/app`, or packed into `resources/app.asar`.
fn electron(root: &Path) -> Details {
    json(root, "resources/app/package.json")
        .map(|v| package_json(&v))
        .or_else(|| {
            let mut asar = asar_of(root)?;
            let bytes = asar.read("package.json", MOST_TEXT)?;
            Some(package_json(&serde_json::from_slice(&bytes).ok()?))
        })
        .unwrap_or_default()
}

/// The text of the first `<tag>` without attributes: translations have one.
fn xml_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let i = xml.find(&open)? + open.len();
    let j = xml[i..].find('<')? + i;
    some(&xml[i..j])
}

fn xml_attr(s: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let i = s.find(&key)? + key.len();
    let j = s[i..].find('"')? + i;
    some(&s[i..j])
}

fn appstream(root: &Path) -> Details {
    let mut d = Details::default();
    for dir in ["usr/share/metainfo", "usr/share/appdata", "share/metainfo"] {
        for e in fs::read_dir(root.join(dir)).into_iter().flatten().flatten() {
            let rel = Path::new(dir).join(e.file_name());
            let Some(xml) = rel.to_str().and_then(|r| read(root, r)) else {
                continue;
            };
            d.name = d.name.or_else(|| xml_text(&xml, "name"));
            // The first release listed is the newest.
            if let Some(i) = xml.find("<release ") {
                d.version = d.version.or_else(|| xml_attr(&xml[i..], "version"));
            }
            if d.categories.is_empty() {
                d.categories = xml
                    .split("<category>")
                    .skip(1)
                    .take(8)
                    .filter_map(|s| some(s.split('<').next()?))
                    .collect();
            }
        }
    }
    d
}

fn version_file(root: &Path) -> Details {
    let version = ["VERSION", "version", "version.txt", "VERSION.txt"]
        .iter()
        .find_map(|f| find_version(read(root, f)?.lines().next()?));
    Details {
        version,
        ..Details::default()
    }
}

/// The first thing in `text` that looks like a version: "1.2", "v2026.2.2",
/// "3.0.1-rc1", with a following "beta 2" or "Patch 3".
pub fn find_version(text: &str) -> Option<String> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || "|,()".contains(c))
        .filter(|w| !w.is_empty())
        .take(64)
        .collect();
    for (i, w) in words.iter().enumerate() {
        let Some(start) = w.find(|c: char| c.is_ascii_digit()) else {
            continue;
        };
        // Glued to a word, as in "AndroidStudio2026.2.2".
        let prefix = &w[..start];
        if !(prefix.ends_with('v') || prefix.chars().all(|c| c.is_ascii_alphabetic())) {
            continue;
        }
        let token: String = w[start..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || ".-+".contains(*c))
            .collect();
        let token = token.trim_end_matches(['.', '-', '+']);
        let major = token.split('.').next().unwrap_or("");
        if !token.contains('.') || !major.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let mut version = token.to_owned();
        let more = ["patch", "beta", "alpha", "rc", "canary", "preview", "eap", "update"];
        if let Some(q) = words.get(i + 1)
            && more.contains(&q.to_lowercase().as_str())
        {
            version = format!("{version} {q}");
            if let Some(n) = words.get(i + 2)
                && n.chars().all(|c| c.is_ascii_digit())
            {
                version = format!("{version} {n}");
            }
        }
        return some(&version);
    }
    None
}

/// `PROGRAM --version` in the box: no network, no home, no display, a few
/// seconds. Without the box it does not run at all.
pub fn ask_version(root: &Path, program: &Path, scratch: &Path) -> Option<String> {
    let run = Path::new("/run/app").join(program);
    let run = run.to_str()?;
    let (mut out, writer) = std::io::pipe().ok()?;
    let mut command = bwrap(&[(root, "/run/app")], scratch, "5");
    command
        .args(["--chdir", "/run/app", run, "--version"])
        .stdout(writer.try_clone().ok()?)
        .stderr(writer);
    let mut child = command.spawn().ok()?;
    // It holds the writing end.
    drop(command);
    let mut said = Vec::new();
    // A program that goes on talking loses its reader.
    let _ = (&mut out).take(4096).read_to_end(&mut said);
    drop(out);
    if !child.wait().ok()?.success() {
        return None;
    }
    String::from_utf8_lossy(&said).lines().find_map(find_version)
}

/// An Electron `app.asar`: a header in JSON, then the files one after another.
/// Names inside it are only ever compared, never used as paths.
pub struct Asar {
    file: fs::File,
    header: Value,
    /// Where the files begin, and how long the whole thing is.
    base: u64,
    length: u64,
}

/// A file inside: its path in there, where it is and how long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    offset: u64,
    size: u64,
}

impl Asar {
    pub fn open(path: &Path) -> Option<Self> {
        if !fs::symlink_metadata(path).ok()?.is_file() {
            return None;
        }
        let mut file = fs::File::open(path).ok()?;
        let length = file.metadata().ok()?.len();
        let mut head = [0u8; 16];
        file.read_exact(&mut head).ok()?;
        let word = |at: usize| Some(u32::from_le_bytes(head[at..at + 4].try_into().ok()?));
        let (mark, all, text) = (word(0)?, u64::from(word(4)?), u64::from(word(12)?));
        if mark != 4 || all > MOST_ASAR_HEADER || text + 8 > all || 8 + all > length {
            return None;
        }
        let mut json = vec![0; usize::try_from(text).ok()?];
        file.read_exact(&mut json).ok()?;
        Some(Self {
            file,
            header: serde_json::from_slice(&json).ok()?,
            base: 8 + all,
            length,
        })
    }

    /// The files whose sizes and places make sense.
    pub fn entries(&self) -> Vec<Entry> {
        let mut found = Vec::new();
        let mut seen = 0;
        let mut todo = vec![(String::new(), &self.header)];
        while let Some((at, node)) = todo.pop() {
            let Some(files) = node.get("files").and_then(Value::as_object) else {
                continue;
            };
            for (name, inner) in files {
                seen += 1;
                if seen > MOST_ASAR_ENTRIES || name == "node_modules" || name.contains('/') {
                    continue;
                }
                let name = format!("{at}{name}");
                if inner.get("files").is_some() {
                    todo.push((format!("{name}/"), inner));
                    continue;
                }
                let size = inner.get("size").and_then(Value::as_u64);
                let offset = inner
                    .get("offset")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse::<u64>().ok());
                if let (Some(size), Some(offset)) = (size, offset)
                    && self
                        .base
                        .checked_add(offset)
                        .and_then(|from| from.checked_add(size))
                        .is_some_and(|end| end <= self.length)
                {
                    found.push(Entry { name, offset, size });
                }
            }
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        found
    }

    pub fn bytes(&mut self, entry: &Entry, limit: u64) -> Option<Vec<u8>> {
        if entry.size > limit {
            return None;
        }
        self.file
            .seek(SeekFrom::Start(self.base + entry.offset))
            .ok()?;
        let mut out = vec![0; usize::try_from(entry.size).ok()?];
        self.file.read_exact(&mut out).ok()?;
        Some(out)
    }

    fn read(&mut self, name: &str, limit: u64) -> Option<Vec<u8>> {
        let entry = self.entries().into_iter().find(|e| e.name == name)?;
        self.bytes(&entry, limit)
    }
}

/// How many pictures the form offers.
const MOST_CHOICES: usize = 6;

/// The pictures that could be the app's icon, the best first: those lying in
/// its folder and those packed in its `app.asar`. They are copied into `into`
/// under names of our own, as PNG or SVG.
pub fn icons(root: &Path, names: &[String], menu_icon: &str, named: Option<&Path>, into: &Path) {
    let seen = walk(root, crate::unpack::ICON_DEPTH);
    let mut all = unpack::icons_in(root, &seen, names, menu_icon);
    // The one a file of the program names goes first.
    if let Some(p) = named.map(|p| root.join(p))
        && let Ok(real) = fs::canonicalize(&p)
        && fs::canonicalize(root).is_ok_and(|r| real.starts_with(r))
        && let Some((_, side)) = unpack::picture(&real)
    {
        all.insert(0, unpack::Icon { score: 110, side, path: real, stem: String::new() });
    }
    let mut packed = Vec::new();
    // What is taken out of the asar waits here until it is looked at.
    let out = into.join("from-asar");
    if let Some(mut asar) = asar_of(root)
        && fs::create_dir_all(&out).is_ok()
    {
        let names: Vec<String> = names.iter().map(|n| unpack::slug(n)).collect();
        let wanted: Vec<(i32, Entry, &str)> = asar
            .entries()
            .into_iter()
            .filter_map(|e| {
                let kind = ["png", "svg", "ico"]
                    .into_iter()
                    .find(|k| e.name.to_lowercase().ends_with(&format!(".{k}")))?;
                let score = unpack::icon_score(Path::new(&e.name), &names, menu_icon);
                (score > 0).then_some((score, e, kind))
            })
            .take(32)
            .collect();
        for (n, (score, entry, kind)) in wanted.into_iter().enumerate() {
            let Some(bytes) = asar.bytes(&entry, unpack::MOST_ICON) else {
                continue;
            };
            let path = out.join(format!("{n}.{kind}"));
            if fs::write(&path, bytes).is_ok()
                && let Some((_, side)) = unpack::picture(&path)
            {
                let stem = Path::new(&entry.name)
                    .file_stem()
                    .map_or_else(String::new, |s| unpack::bare(&s.to_string_lossy()));
                packed.push(unpack::Icon { score, side, path, stem });
            }
        }
    }
    all.extend(packed);
    unpack::best_first(&mut all);
    let best = all.first().map_or(0, |i| i.score);
    let mut taken: Vec<Vec<u8>> = Vec::new();
    let mut stems: Vec<String> = Vec::new();
    for icon in all {
        // Tray and one-colour variants are far behind the real ones.
        if taken.len() == MOST_CHOICES || icon.score + 30 < best {
            continue;
        }
        // One of each name: "logo-32" adds nothing to "logo-512".
        if !icon.stem.is_empty() && stems.contains(&icon.stem) {
            continue;
        }
        let Some((bytes, kind)) = unpack::ready_picture(&icon.path) else {
            continue;
        };
        if taken.contains(&bytes) {
            continue;
        }
        if fs::write(into.join(format!("{}.{kind}", taken.len())), &bytes).is_ok() {
            stems.push(icon.stem);
            taken.push(bytes);
        }
    }
    // Best-effort: the copies are made.
    let _ = fs::remove_dir_all(out);
}

/// The menu entry of an AppImage or a program, read from its own text.
pub fn entry_of(text: &str) -> Option<DesktopEntry> {
    parse_desktop_entry(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("nexus-scan-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn put(&self, rel: &str, what: impl AsRef<[u8]>) {
            let p = self.0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, what).unwrap();
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// An asar holding `files`; `lie` replaces the size written for a name.
    fn asar(files: &[(&str, &[u8])], lie: Option<(&str, u64)>) -> Vec<u8> {
        let mut list = serde_json::Map::new();
        let mut data = Vec::new();
        for (name, bytes) in files {
            let size = lie
                .filter(|l| l.0 == *name)
                .map_or(bytes.len() as u64, |l| l.1);
            list.insert(
                (*name).to_owned(),
                serde_json::json!({ "size": size, "offset": data.len().to_string() }),
            );
            data.extend_from_slice(bytes);
        }
        let json = serde_json::json!({ "files": list }).to_string();
        let pad = (4 - json.len() % 4) % 4;
        let payload = 4 + json.len() + pad;
        let mut out = Vec::new();
        for n in [4, payload + 4, payload, json.len()] {
            out.extend_from_slice(&(n as u32).to_le_bytes());
        }
        out.extend_from_slice(json.as_bytes());
        out.extend(std::iter::repeat_n(0, pad));
        out.extend(data);
        out
    }

    #[test]
    fn jetbrains_says_name_version_program_icon_and_class() {
        let s = Scratch::new("jetbrains");
        s.put(
            "product-info.json",
            r#"{"name":"Android Studio","version":"AI-262.1","dataDirectoryName":"AndroidStudio2026.2.2",
                "svgIconPath":"bin/studio.svg",
                "launch":[{"os":"Linux","launcherPath":"bin/studio.sh","startupWmClass":"jetbrains-studio"}]}"#,
        );
        let d = from_files(&s.0, None);
        assert_eq!(d.name.as_deref(), Some("Android Studio"));
        assert_eq!(d.version.as_deref(), Some("2026.2.2"));
        assert_eq!(d.program.as_deref(), Some(Path::new("bin/studio.sh")));
        assert_eq!(d.icon.as_deref(), Some(Path::new("bin/studio.svg")));
        assert_eq!(d.wm_class.as_deref(), Some("jetbrains-studio"));
        // A path that leaves the folder is not taken.
        s.put("product-info.json", r#"{"name":"X","svgIconPath":"../../etc/x.svg"}"#);
        assert_eq!(from_files(&s.0, None).icon, None);
    }

    #[test]
    fn mozilla_appstream_version_file_and_menu_entry() {
        let s = Scratch::new("mozilla");
        s.put("application.ini", "[App]\nName=Firefox\nVersion=133.0.3\nRemotingName=firefox\n");
        let d = from_files(&s.0, None);
        assert_eq!(
            (d.name.as_deref(), d.version.as_deref(), d.wm_class.as_deref()),
            (Some("Firefox"), Some("133.0.3"), Some("firefox"))
        );
        let s = Scratch::new("appstream");
        s.put(
            "usr/share/metainfo/a.xml",
            r#"<component><name>Paint</name><categories><category>Graphics</category></categories>
               <releases><release version="2.5" date="x"/><release version="2.4"/></releases></component>"#,
        );
        let d = from_files(&s.0, None);
        assert_eq!((d.name.as_deref(), d.version.as_deref()), (Some("Paint"), Some("2.5")));
        assert_eq!(d.categories, ["Graphics"]);
        let s = Scratch::new("versionfile");
        s.put("VERSION", "tool v1.7.7\n");
        assert_eq!(from_files(&s.0, None).version.as_deref(), Some("1.7.7"));
        let menu = entry_of(
            "[Desktop Entry]\nType=Application\nName=Menu Name\nExec=x\nCategories=Game;\nStartupWMClass=Xy\n",
        )
        .unwrap();
        let d = from_files(&s.0, Some(&menu));
        assert_eq!((d.name.as_deref(), d.wm_class.as_deref()), (Some("Menu Name"), Some("Xy")));
        assert_eq!(d.categories, ["Game"]);
    }

    #[test]
    fn electron_unpacked_or_in_the_asar() {
        let package = r#"{"name":"acme","productName":"Acme Notes","version":"3.2.1","desktopName":"acme-notes.desktop"}"#;
        let s = Scratch::new("electron");
        s.put("resources/app/package.json", package);
        let plain = from_files(&s.0, None);
        let s = Scratch::new("asar");
        s.put(ASAR, asar(&[("package.json", package.as_bytes())], None));
        assert_eq!(from_files(&s.0, None), plain);
        assert_eq!(plain.name.as_deref(), Some("Acme Notes"));
        assert_eq!(plain.version.as_deref(), Some("3.2.1"));
        assert_eq!(plain.wm_class.as_deref(), Some("acme-notes"));
    }

    #[test]
    fn an_asar_with_wrong_sizes_gives_nothing() {
        let s = Scratch::new("wrong");
        let at = s.0.join("a.asar");
        let files: [(&str, &[u8]); 2] = [("package.json", b"{}"), ("icon.png", b"1234")];
        // A file said to be longer than the whole archive is left out.
        for size in [1 << 40, u64::MAX, 100] {
            fs::write(&at, asar(&files, Some(("icon.png", size)))).unwrap();
            let names: Vec<String> = Asar::open(&at).unwrap().entries().into_iter().map(|e| e.name).collect();
            assert_eq!(names, ["package.json"], "{size}");
        }
        // A header longer than the file, or than we read, and a cut file.
        let whole = asar(&files, None);
        for (at_byte, n) in [(4, u32::MAX), (4, 1 << 24), (12, u32::MAX), (0, 7)] {
            let mut bad = whole.clone();
            bad[at_byte..at_byte + 4].copy_from_slice(&n.to_le_bytes());
            fs::write(&at, bad).unwrap();
            assert!(Asar::open(&at).is_none(), "{at_byte} {n}");
        }
        fs::write(&at, &whole[..20]).unwrap();
        assert!(Asar::open(&at).is_none());
    }

    #[test]
    fn versions_are_found_and_build_numbers_are_not() {
        for (text, want) in [
            ("Android Studio | 2026.2.2 Patch 3", Some("2026.2.2 Patch 3")),
            ("obsidian v1.7.7", Some("1.7.7")),
            ("tool version 2.10.1-rc1 (linux)", Some("2.10.1-rc1")),
            ("Build #AI-262.10968.63", None),
            ("released 2024", None),
        ] {
            assert_eq!(find_version(text).as_deref(), want, "{text}");
        }
    }
}
