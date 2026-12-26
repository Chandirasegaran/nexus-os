//! AppImages and archives with a ready program: installed for one person,
//! without root, in `$XDG_DATA_HOME/nexus-apps/<id>/` (`files/` and
//! `app.json`). Archives are unpacked in a bubblewrap sandbox that sees the
//! archive and one empty folder. Removing moves to the Trash.

use crate::unpack::{
    FileKind, bwrap, clean, file_kind, free_folder, icon_in, is_source, name_and_version, programs,
    quoted, menu_of, run_job, size_kb, slug, title, unpack_here, unpack_sandboxed, walk, word,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MOST_RECORD: u64 = 256 << 10;
const MOST_ICON: u64 = 2 << 20;
/// Raised when the looking for names and icons gets better: programs installed
/// before are then looked at again.
const LOOKED: u32 = 1;
const MOST_DESKTOP: u64 = 1 << 20;
/// How deep a program may hide its icon.
const ICON_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub name: String,
    pub version: String,
    pub appimage: bool,
    /// Below `files/`.
    pub program: PathBuf,
    pub icon: Option<PathBuf>,
    pub kb: u64,
    /// Seconds since 1970.
    pub installed: u64,
    /// The app id its windows use, when its own menu entry says so.
    #[serde(default)]
    pub wm_class: String,
    #[serde(default)]
    pub looked: u32,
}

/// Unpacked and looked at, not installed yet.
#[derive(Debug, Clone)]
pub struct Staged {
    pub folder: PathBuf,
    pub record: Record,
    /// Programs it could start, the likeliest first.
    pub programs: Vec<PathBuf>,
    /// Which of them is meant is not clear: ask.
    pub unsure: bool,
    /// The version that this replaces.
    pub replaces: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Looked {
    App(Box<Staged>),
    /// Nothing to start, but something to build: shown as a folder.
    Source(PathBuf),
}

#[derive(Debug, Clone)]
pub struct Home {
    pub home: PathBuf,
    pub data: PathBuf,
}

impl Home {
    pub fn from_system() -> Self {
        let home = std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from);
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        Self { home, data }
    }

    pub fn apps(&self) -> PathBuf {
        self.data.join("nexus-apps")
    }

    pub fn desktop_file(&self, id: &str) -> PathBuf {
        self.data
            .join("applications")
            .join(format!("nexus-app-{id}.desktop"))
    }

    pub fn list(&self) -> Vec<Record> {
        let mut all: Vec<Record> = fs::read_dir(self.apps())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|e| {
                let bytes = read_capped(&e.path().join("app.json"), MOST_RECORD)?;
                let r: Record = serde_json::from_slice(&bytes).ok()?;
                (e.file_name().to_str() == Some(r.id.as_str())).then_some(r)
            })
            .collect();
        all.sort_by_key(|r| r.name.to_lowercase());
        all
    }

    pub fn folder(&self, id: &str) -> PathBuf {
        self.apps().join(id)
    }

    /// The icon's full path.
    pub fn icon(&self, r: &Record) -> Option<PathBuf> {
        Some(self.folder(&r.id).join("files").join(r.icon.as_ref()?))
    }

    fn stage(&self) -> Result<PathBuf, String> {
        let apps = self.apps();
        fs::create_dir_all(&apps).map_err(word)?;
        // Left by a run that was killed.
        for e in fs::read_dir(&apps).map_err(word)?.flatten() {
            if e.file_name().to_string_lossy().starts_with(".stage-")
                && e.metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t.elapsed().is_ok_and(|a| a > Duration::from_secs(86400)))
            {
                // Best-effort cleanup of stale temporary staging folder.
                let _ = fs::remove_dir_all(e.path());
            }
        }
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = apps.join(format!(".stage-{}-{nanos}", std::process::id()));
        fs::create_dir(&dir).map_err(word)?;
        fs::create_dir(dir.join("files")).map_err(word)?;
        Ok(dir)
    }

    /// Unpack or copy `file` and see what it is. `sandbox` is off in tests
    /// only, where bubblewrap cannot run.
    pub fn look(&self, file: &Path, sandbox: bool) -> Result<Looked, String> {
        let file = fs::canonicalize(file).map_err(word)?;
        let kind = file_kind(&file);
        let stage = self.stage()?;
        let result = match kind {
            FileKind::AppImage => self.look_appimage(&file, &stage, sandbox),
            FileKind::Archive => self.look_archive(&file, &stage, sandbox),
            _ => Err("This kind of file cannot be installed here.".into()),
        };
        if result.is_err() {
            // Best-effort removal of failed staging folder.
            let _ = fs::remove_dir_all(&stage);
        }
        result
    }

    fn look_archive(&self, file: &Path, stage: &Path, sandbox: bool) -> Result<Looked, String> {
        let files = stage.join("files");
        if sandbox {
            unpack_sandboxed(file, &files)?;
        } else {
            unpack_here(file, &files)?;
        }
        let file_name = file.file_name().unwrap_or_default().to_string_lossy();
        let (name, version) = name_and_version(&file_name);
        let mut inside = fs::read_dir(&files).map_err(word)?.flatten();
        let root = match (inside.next(), inside.next()) {
            (Some(one), None) if one.file_type().is_ok_and(|t| t.is_dir()) => one.path(),
            _ => files.clone(),
        };
        let prefix = root
            .strip_prefix(&files)
            .unwrap_or(Path::new(""))
            .to_owned();
        let seen = walk(&root, 3);
        let (programs, unsure) = programs(&seen, &name);
        if programs.is_empty() {
            if !is_source(&seen) {
                return Err("There is no program in this archive.".into());
            }
            let downloads = self.home.join("Downloads");
            fs::create_dir_all(&downloads).map_err(word)?;
            let to = free_folder(&downloads, &format!("{}-source", slug(&name)));
            fs::rename(&root, &to).map_err(word)?;
            // Best-effort cleanup of empty staging folder after moving source out.
            let _ = fs::remove_dir_all(stage);
            return Ok(Looked::Source(to));
        }
        let programs: Vec<PathBuf> = programs.into_iter().map(|p| prefix.join(p)).collect();
        let found = look_over(&root, &programs[0], &name);
        let record = Record {
            id: slug(&name),
            name: found.name.unwrap_or_else(|| readable(&name)),
            version,
            appimage: false,
            program: programs[0].clone(),
            icon: found
                .icon
                .and_then(|(p, _)| Some(p.strip_prefix(&files).ok()?.to_owned())),
            kb: size_kb(&files),
            installed: 0,
            wm_class: found.wm_class,
            looked: LOOKED,
        };
        Ok(self.staged(stage, record, programs, unsure))
    }

    fn look_appimage(&self, file: &Path, stage: &Path, sandbox: bool) -> Result<Looked, String> {
        let file_name = file.file_name().unwrap_or_default().to_string_lossy();
        let (stem, version) = name_and_version(&file_name);
        let program = PathBuf::from(format!("{}.AppImage", slug(&stem)));
        let files = stage.join("files");
        let to = files.join(&program);
        fs::copy(file, &to).map_err(word)?;
        fs::set_permissions(&to, fs::Permissions::from_mode(0o755)).map_err(word)?;
        let meta = stage.join("meta");
        fs::create_dir(&meta).map_err(word)?;
        if sandbox {
            extract_appimage_meta(&to, &meta);
        }
        let found = read_appimage_meta(&meta.join("squashfs-root"), &stem);
        let icon = found.icon.and_then(|(from, kind)| {
            let to = PathBuf::from(format!("icon.{kind}"));
            fs::copy(from, files.join(&to)).ok()?;
            Some(to)
        });
        // Best-effort cleanup of temporary AppImage metadata directory.
        let _ = fs::remove_dir_all(&meta);
        let name = found.name.unwrap_or_else(|| readable(&stem));
        let record = Record {
            id: slug(&name),
            name,
            version: found.version.unwrap_or(version),
            appimage: true,
            program: program.clone(),
            icon,
            kb: size_kb(&files),
            installed: 0,
            wm_class: found.wm_class,
            looked: LOOKED,
        };
        Ok(self.staged(stage, record, vec![program], false))
    }

    fn staged(&self, stage: &Path, record: Record, programs: Vec<PathBuf>, unsure: bool) -> Looked {
        let replaces = self
            .list()
            .into_iter()
            .find(|r| r.id == record.id)
            .map(|r| r.version);
        Looked::App(Box::new(Staged {
            folder: stage.to_owned(),
            record,
            programs,
            unsure,
            replaces,
        }))
    }

    /// Install what was looked at, starting `program`.
    pub fn install(&self, staged: &Staged, program: usize) -> Result<Record, String> {
        let mut record = staged.record.clone();
        record.program = staged
            .programs
            .get(program)
            .ok_or("no such program")?
            .clone();
        record.installed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let to = self.folder(&record.id);
        let run = to.join("files").join(&record.program);
        let run = run.to_str().ok_or("The program's name is not text.")?;
        if run.chars().any(char::is_control) {
            return Err("The program's name holds odd characters.".into());
        }
        settle_icon(&staged.folder.join("files"), &mut record)?;
        let json = serde_json::to_vec(&record).map_err(word)?;
        nexus_appd::write_atomic(&staged.folder.join("app.json"), &json).map_err(word)?;
        // The older version goes to the Trash; settings are elsewhere and stay.
        if to.exists() {
            self.trash(vec![to.clone()])?;
        }
        fs::rename(&staged.folder, &to).map_err(word)?;
        let program = to.join("files").join(&record.program);
        let mode = fs::metadata(&program).map_err(word)?.permissions().mode();
        fs::set_permissions(&program, fs::Permissions::from_mode(mode | 0o700)).map_err(word)?;
        self.write_entry(&record)?;
        Ok(record)
    }

    /// The menu entry of an installed program.
    fn write_entry(&self, record: &Record) -> Result<(), String> {
        let run = self.folder(&record.id).join("files").join(&record.program);
        let run = run.to_str().ok_or("The program's name is not text.")?;
        if run.chars().any(char::is_control) {
            return Err("The program's name holds odd characters.".into());
        }
        fs::create_dir_all(self.data.join("applications")).map_err(word)?;
        let mut entry = format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec={}\nTerminal=false\nCategories=Utility;\nX-Nexus-App={}\n",
            clean(&record.name),
            quoted(run),
            record.id
        );
        if let Some(icon) = self.icon(record) {
            entry += &format!("Icon={}\n", icon.display());
        }
        if !record.wm_class.is_empty() {
            entry += &format!("StartupWMClass={}\n", clean(&record.wm_class));
        }
        nexus_appd::write_atomic(&self.desktop_file(&record.id), entry.as_bytes()).map_err(word)
    }

    /// Look again at what an earlier version installed, for its name, its icon
    /// and the id of its windows. True if anything was written.
    pub fn repair(&self, sandbox: bool) -> bool {
        let mut wrote = false;
        for mut record in self.list() {
            if record.looked >= LOOKED {
                continue;
            }
            let folder = self.folder(&record.id);
            let files = folder.join("files");
            let found = if record.appimage {
                let meta = folder.join("meta");
                // Best-effort: what a stopped repair left behind.
                let _ = fs::remove_dir_all(&meta);
                if fs::create_dir(&meta).is_err() {
                    continue;
                }
                if sandbox {
                    extract_appimage_meta(&files.join(&record.program), &meta);
                }
                let found = read_appimage_meta(&meta.join("squashfs-root"), &record.name);
                let icon = found.icon.and_then(|(from, kind)| {
                    let to = files.join(format!("icon.{kind}"));
                    fs::copy(from, &to).ok()?;
                    Some((to, kind))
                });
                // Best-effort cleanup of temporary AppImage metadata directory.
                let _ = fs::remove_dir_all(&meta);
                Found { icon, ..found }
            } else {
                // The one folder most archives hold, or the files themselves.
                let root = match record.program.components().next() {
                    Some(first) if record.program.components().count() > 1 => files.join(first),
                    _ => files.clone(),
                };
                look_over(&root, &record.program, &record.name)
            };
            if let Some(name) = found.name {
                record.name = name;
            }
            if let Some((path, _)) = found.icon
                && let Ok(rel) = path.strip_prefix(&files)
            {
                record.icon = Some(rel.to_owned());
            }
            record.wm_class = found.wm_class;
            record.looked = LOOKED;
            if settle_icon(&files, &mut record).is_err() {
                continue;
            }
            let Ok(json) = serde_json::to_vec(&record) else {
                continue;
            };
            if nexus_appd::write_atomic(&folder.join("app.json"), &json).is_ok()
                && self.write_entry(&record).is_ok()
            {
                wrote = true;
            }
        }
        wrote
    }

    pub fn discard(&self, staged: &Staged) {
        // Best-effort cleanup of cancelled staging folder.
        let _ = fs::remove_dir_all(&staged.folder);
    }

    /// The folders that hold an app's settings and data, those there are.
    pub fn data_folders(&self, names: &[&str]) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        for name in names {
            for n in [(*name).to_owned(), name.to_lowercase()] {
                if n.is_empty() || n.contains('/') || n.starts_with('.') || n == "nexus-apps" {
                    continue;
                }
                for base in [
                    self.home.join(".config"),
                    self.data.clone(),
                    self.home.join(".cache"),
                ] {
                    let p = base.join(&n);
                    if p.is_dir() && !p.is_symlink() && seen.insert(p.clone()) {
                        found.push(p);
                    }
                }
            }
        }
        found
    }

    /// Move the app (and its data, when asked for) to the Trash.
    pub fn uninstall(&self, id: &str, with: Vec<PathBuf>) -> Result<(), String> {
        if !self.list().iter().any(|r| r.id == id) {
            return Err("It is not installed.".into());
        }
        let mut gone = vec![self.folder(id)];
        let desktop = self.desktop_file(id);
        if desktop.exists() {
            gone.push(desktop);
        }
        gone.extend(with);
        self.trash(gone)
    }

    pub fn trash(&self, paths: Vec<PathBuf>) -> Result<(), String> {
        let mut env = nexus_fs::Env::from_system();
        env.home = self.home.clone();
        env.data_home = self.data.clone();
        run_job(env, nexus_fs::Op::Trash(paths))
    }
}

fn read_capped(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let f = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(limit).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn extract_appimage_meta(appimage: &Path, meta: &Path) {
    for pattern in ["*.desktop", ".DirIcon", "*.png", "*.svg", "usr/share/icons/*"] {
        // Best-effort metadata extraction inside sandbox; missing patterns are fine.
        let _ = bwrap(&[(appimage, "/run/app")], meta, "15")
            .args([
                "--chdir",
                "/run/out",
                "/run/app",
                "--appimage-extract",
                pattern,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// What an unpacked program says about itself.
struct Found {
    name: Option<String>,
    version: Option<String>,
    /// The picture's full path and its kind.
    icon: Option<(PathBuf, &'static str)>,
    wm_class: String,
}

/// Its menu entry, if it brings one, and the picture that is most its own.
fn look_over(root: &Path, program: &Path, name: &str) -> Found {
    let seen = walk(root, ICON_DEPTH);
    let menu = menu_of(&seen, program);
    let mut names = vec![name.to_owned()];
    names.extend(
        program
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned()),
    );
    let menu_name = menu
        .as_ref()
        .map(|m| clean(&m.name))
        .filter(|n| !n.is_empty());
    names.extend(menu_name.clone());
    let menu_icon = menu.as_ref().map_or("", |m| m.icon.as_str());
    Found {
        icon: icon_in(root, &seen, &names, menu_icon),
        wm_class: menu.map_or_else(String::new, |m| clean(&m.wm_class)),
        name: menu_name,
        version: None,
    }
}

fn read_appimage_meta(root: &Path, stem: &str) -> Found {
    // The AppImage made this folder itself: a link in its place could point
    // anywhere.
    if !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        return Found {
            name: None,
            version: None,
            icon: None,
            wm_class: String::new(),
        };
    }
    let inside = |p: &Path| {
        let real = fs::canonicalize(p).ok()?;
        (real.starts_with(fs::canonicalize(root).ok()?) && real.is_file()).then_some(real)
    };
    let version = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "desktop"))
        .filter_map(|e| inside(&e.path()))
        .find_map(|p| read_capped(&p, MOST_DESKTOP).and_then(|b| String::from_utf8(b).ok()))
        .and_then(|entry| {
            entry
                .lines()
                .find_map(|l| l.strip_prefix("X-AppImage-Version="))
                .map(|v| clean(v.trim()))
                .filter(|v| !v.is_empty())
        });
    Found {
        version,
        ..look_over(root, Path::new("AppRun"), stem)
    }
}

/// Give the program a picture of its own: a copy of the one found, or else a
/// tile with its letter. Its place survives whatever the program does with its
/// own files.
fn settle_icon(files: &Path, record: &mut Record) -> Result<(), String> {
    let found = record
        .icon
        .as_ref()
        .map(|p| files.join(p))
        .filter(|p| p.is_file());
    // By what is in it: `.DirIcon` and the like have no ending.
    let kind = match &found {
        Some(p) if !read_capped(p, 8).is_some_and(|h| h.starts_with(b"\x89PNG")) => "svg",
        Some(_) => "png",
        None => "svg",
    };
    let to = PathBuf::from(format!(".nexus-icon.{kind}"));
    let bytes = match &found {
        Some(p) => read_capped(p, MOST_ICON).ok_or("The icon cannot be read.")?,
        None => shell_core::tile::svg(&record.name).into_bytes(),
    };
    nexus_appd::write_atomic(&files.join(&to), &bytes).map_err(word)?;
    record.icon = Some(to);
    Ok(())
}

/// "Foo-Bar" is "Foo Bar".
fn readable(name: &str) -> String {
    title(&name.replace('-', " "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("nexus-apps-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn home(&self) -> Home {
            Home {
                home: self.0.join("home"),
                data: self.0.join("home/.local/share"),
            }
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    enum Item<'a> {
        File(&'a str, &'a [u8], u32),
        Link(&'a str, &'a str),
        Device(&'a str),
    }

    fn archive(path: &Path, items: &[Item]) {
        let mut tar = tar::Builder::new(fs::File::create(path).unwrap());
        for item in items {
            let mut h = tar::Header::new_gnu();
            let (name, data, mode, kind, link) = match item {
                Item::File(n, d, m) => (*n, *d, *m, tar::EntryType::Regular, ""),
                Item::Link(n, t) => (*n, &b""[..], 0o777, tar::EntryType::Symlink, *t),
                Item::Device(n) => (*n, &b""[..], 0o644, tar::EntryType::Char, ""),
            };
            let old = h.as_old_mut();
            old.name[..name.len()].copy_from_slice(std::ffi::OsStr::new(name).as_bytes());
            old.linkname[..link.len()].copy_from_slice(link.as_bytes());
            h.set_entry_type(kind);
            h.set_mode(mode);
            h.set_size(data.len() as u64);
            h.set_cksum();
            tar.append(&h, data).unwrap();
        }
        tar.finish().unwrap();
    }

    #[test]
    fn harmful_archives_are_refused_and_nothing_gets_out() {
        let s = Scratch::new("harmful");
        let outside = s.0.join("outside");
        fs::create_dir(&outside).unwrap();
        let out = outside.to_str().unwrap();
        let absolute = format!("{out}/abs");
        let cases: [&[Item]; 6] = [
            &[Item::File("../../../../outside/up", b"x", 0o644)],
            &[Item::File(&absolute, b"x", 0o644)],
            &[Item::Link("app/link", out)],
            &[Item::Link("app/link", "../../../outside")],
            &[
                Item::Link("a", "b/c"),
                Item::File("a/x", b"x", 0o644),
                Item::Link("d", ".."),
            ],
            &[Item::Device("app/dev")],
        ];
        for (i, items) in cases.iter().enumerate() {
            let file = s.0.join(format!("bad{i}-1.0.tar"));
            archive(&file, items);
            assert!(s.home().look(&file, false).is_err(), "case {i}");
        }
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        assert!(!s.0.join("up").exists());
        assert!(s.home().list().is_empty());
    }

    #[test]
    fn install_upgrade_and_remove_an_archive() {
        let s = Scratch::new("good");
        let home = s.home();
        let put = |version: &str| {
            let file = s.0.join(format!("demo-{version}-linux-x86_64.tar"));
            let dir = format!("demo-{version}/demo");
            archive(
                &file,
                &[
                    Item::File(&dir, b"#!/bin/sh\n", 0o4755),
                    Item::File(&format!("demo-{version}/demo.png"), b"png", 0o644),
                ],
            );
            let Looked::App(staged) = home.look(&file, false).unwrap() else {
                panic!("not an app");
            };
            assert!(!staged.unsure);
            let replaces = staged.replaces.clone();
            (home.install(&staged, 0).unwrap(), replaces)
        };
        let (first, none) = put("1.0");
        assert_eq!(
            (first.name.as_str(), first.version.as_str(), none),
            ("Demo", "1.0", None)
        );
        let program = home.folder("demo").join("files").join(&first.program);
        assert_eq!(
            fs::metadata(&program).unwrap().permissions().mode() & 0o7000,
            0
        );
        assert!(
            fs::read_to_string(home.desktop_file("demo"))
                .unwrap()
                .contains("Name=Demo")
        );
        fs::create_dir_all(home.home.join(".config/demo")).unwrap();
        let (second, old) = put("2.0");
        assert_eq!(
            (second.version.as_str(), old.as_deref()),
            ("2.0", Some("1.0"))
        );
        assert_eq!(home.list().len(), 1);
        assert_eq!(
            home.data_folders(&["demo"]),
            [home.home.join(".config/demo")]
        );
        home.uninstall("demo", Vec::new()).unwrap();
        assert!(home.list().is_empty() && !home.desktop_file("demo").exists());
        assert!(home.home.join(".config/demo").exists());
        assert!(home.data.join("Trash/files").read_dir().unwrap().count() >= 2);
    }

    /// The start of a PNG: enough to tell its size.
    fn png(side: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        b.extend(side.to_be_bytes());
        b.extend(side.to_be_bytes());
        b.extend([8, 6, 0, 0, 0]);
        b
    }

    /// A Flutter program as LocalSend ships it: no menu entry, the logo deep
    /// inside its assets.
    #[test]
    fn the_logo_of_a_flutter_archive_is_its_icon() {
        let s = Scratch::new("flutter");
        let home = s.home();
        let file = s.0.join("LocalSend-1.17.0-linux-x86-64.tar");
        let (small, white, big, huge, plugin) = (png(32), png(32), png(512), png(1024), png(512));
        let img = "data/flutter_assets/assets/img";
        archive(
            &file,
            &[
                Item::File("localsend_app", b"\x7fELF....", 0o755),
                Item::File("lib/libapp.so", b"\x7fELF....", 0o755),
                Item::File(&format!("{img}/logo-32.png"), &small, 0o644),
                Item::File(&format!("{img}/logo-32-white.png"), &white, 0o644),
                Item::File(&format!("{img}/logo-512.png"), &big, 0o644),
                Item::File(&format!("{img}/splash.png"), &huge, 0o644),
                Item::File("data/flutter_assets/packages/x/assets/icon.png", &plugin, 0o644),
            ],
        );
        let Looked::App(staged) = home.look(&file, false).unwrap() else {
            panic!("not an app");
        };
        let r = home.install(&staged, 0).unwrap();
        assert_eq!(r.name, "LocalSend");
        let icon = home.icon(&r).expect("no icon");
        assert_eq!(icon.extension().unwrap(), "png");
        assert_eq!(fs::read(&icon).unwrap(), big);
        let entry = fs::read_to_string(home.desktop_file(&r.id)).unwrap();
        assert!(entry.contains(&format!("Icon={}\n", icon.display())), "{entry}");
    }

    #[test]
    fn a_menu_entry_gives_the_name_the_icon_and_the_window_id() {
        let s = Scratch::new("menu");
        let home = s.home();
        let file = s.0.join("thing-2.0.tar");
        let (theme, other) = (png(256), png(512));
        archive(
            &file,
            &[
                Item::File("thing/thing", b"\x7fELF....", 0o755),
                Item::File(
                    "thing/thing.desktop",
                    b"[Desktop Entry]\nType=Application\nName=The Thing\nExec=thing %U\nIcon=org.example.Thing\nStartupWMClass=org.example.thing_app\n",
                    0o644,
                ),
                Item::File(
                    "thing/usr/share/icons/hicolor/256x256/apps/org.example.Thing.png",
                    &theme,
                    0o644,
                ),
                Item::File("thing/logo.png", &other, 0o644),
            ],
        );
        let Looked::App(staged) = home.look(&file, false).unwrap() else {
            panic!("not an app");
        };
        let r = home.install(&staged, 0).unwrap();
        assert_eq!((r.id.as_str(), r.name.as_str()), ("thing", "The Thing"));
        assert_eq!(fs::read(home.icon(&r).unwrap()).unwrap(), theme);
        let entry = fs::read_to_string(home.desktop_file("thing")).unwrap();
        assert!(entry.contains("StartupWMClass=org.example.thing_app\n"), "{entry}");
    }

    #[test]
    fn an_app_installed_before_is_repaired_and_one_without_a_picture_gets_its_letter() {
        let s = Scratch::new("repair");
        let home = s.home();
        let files = home.folder("localsend").join("files");
        fs::create_dir_all(files.join("data/flutter_assets/assets/img")).unwrap();
        fs::write(files.join("localsend_app"), b"\x7fELF....").unwrap();
        let big = png(512);
        fs::write(files.join("data/flutter_assets/assets/img/logo-512.png"), &big).unwrap();
        let bare = home.folder("bare").join("files");
        fs::create_dir_all(&bare).unwrap();
        fs::write(bare.join("bare"), b"\x7fELF....").unwrap();
        // As 0.1.1 wrote it.
        for (id, name, program) in [("localsend", "LocalSend", "localsend_app"), ("bare", "Bare", "bare")] {
            let record = format!(
                r#"{{"id":"{id}","name":"{name}","version":"1","appimage":false,"program":"{program}","icon":null,"kb":1,"installed":1}}"#
            );
            fs::write(home.folder(id).join("app.json"), record).unwrap();
        }
        assert!(home.repair(false));
        let list = home.list();
        let icon = |id: &str| home.icon(list.iter().find(|r| r.id == id).unwrap()).unwrap();
        assert_eq!(fs::read(icon("localsend")).unwrap(), big);
        assert!(fs::read_to_string(icon("bare")).unwrap().starts_with("<svg"));
        assert!(
            fs::read_to_string(home.desktop_file("localsend"))
                .unwrap()
                .contains(&format!("Icon={}", icon("localsend").display()))
        );
        // Once is enough.
        assert!(!home.repair(false));
    }

    #[test]
    fn source_code_is_only_opened() {
        let s = Scratch::new("source");
        let file = s.0.join("thing-1.0.tar");
        archive(
            &file,
            &[
                Item::File("thing/Makefile", b"all:\n", 0o644),
                Item::File("thing/a.c", b"", 0o644),
            ],
        );
        assert!(
            matches!(s.home().look(&file, false).unwrap(), Looked::Source(p) if p.join("Makefile").exists())
        );
    }

    #[test]
    fn names_and_exec_lines() {
        assert_eq!(
            name_and_version("Foo-Bar-1.2.3-linux-x86_64.tar.gz"),
            ("Foo-Bar".into(), "1.2.3".into())
        );
        assert_eq!(
            name_and_version("krita-v5.2.AppImage"),
            ("krita".into(), "5.2".into())
        );
        assert_eq!(name_and_version("tool.zip"), ("tool".into(), String::new()));
        assert_eq!(quoted("/a b/$x%"), "\"/a b/\\\\$x%%\"");
    }

    #[test]
    fn kinds_by_content() {
        let s = Scratch::new("kinds");
        let p = |name: &str, head: &[u8]| {
            fs::write(s.0.join(name), head).unwrap();
            file_kind(&s.0.join(name))
        };
        assert_eq!(p("a", b"!<arch>\ndebian-binary   "), FileKind::Deb);
        assert_eq!(p("b", b"\x7fELF\x02\x01\x01\0AI\x02\0"), FileKind::AppImage);
        assert_eq!(p("c.exe", b"MZ"), FileKind::Windows);
        assert_eq!(p("d.rpm", b""), FileKind::Rpm);
        assert_eq!(p("e.txt", b"hello"), FileKind::Other);
    }
}
