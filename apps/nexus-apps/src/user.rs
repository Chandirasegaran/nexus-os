//! AppImages and archives with a ready program: installed for one person,
//! without root, in `$XDG_DATA_HOME/nexus-apps/<id>/` (`files/` and
//! `app.json`). Archives are unpacked in a bubblewrap sandbox that sees the
//! archive and one empty folder. Removing moves to the Trash.

use crate::unpack::{
    FileKind, bwrap, clean, file_kind, free_folder, icon_in, is_source, name_and_version, programs,
    quoted, run_job, size_kb, slug, title, unpack_here, unpack_sandboxed, walk, word,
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
const MOST_DESKTOP: u64 = 1 << 20;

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
        let icon = icon_in(&seen, &name).map(|p| prefix.join(p));
        let record = Record {
            id: slug(&name),
            name: title(&name),
            version,
            appimage: false,
            program: programs[0].clone(),
            icon,
            kb: size_kb(&files),
            installed: 0,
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
        let (name, app_ver, icon) = read_appimage_meta(&meta.join("squashfs-root"), &files, &stem);
        // Best-effort cleanup of temporary AppImage metadata directory.
        let _ = fs::remove_dir_all(&meta);
        let record = Record {
            id: slug(&name),
            name,
            version: app_ver.unwrap_or(version),
            appimage: true,
            program: program.clone(),
            icon,
            kb: size_kb(&files),
            installed: 0,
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
        let desktop = self.desktop_file(&record.id);
        fs::create_dir_all(self.data.join("applications")).map_err(word)?;
        let mut entry = format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec={}\nTerminal=false\nCategories=Utility;\nX-Nexus-App={}\n",
            record.name,
            quoted(run),
            record.id
        );
        if let Some(icon) = self.icon(&record) {
            entry += &format!("Icon={}\n", icon.display());
        }
        nexus_appd::write_atomic(&desktop, entry.as_bytes()).map_err(word)?;
        Ok(record)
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
    for pattern in ["*.desktop", ".DirIcon", "*.png", "*.svg"] {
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

fn read_appimage_meta(
    root: &Path,
    files: &Path,
    stem: &str,
) -> (String, Option<String>, Option<PathBuf>) {
    // The AppImage made this folder itself: a link in its place could point
    // anywhere.
    let own = fs::symlink_metadata(root).is_ok_and(|m| m.is_dir());
    let inside = |p: &Path| {
        let real = fs::canonicalize(p).ok()?;
        (own && real.starts_with(fs::canonicalize(root).ok()?) && real.is_file()).then_some(real)
    };
    let entry = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "desktop"))
        .filter_map(|e| inside(&e.path()))
        .find_map(|p| read_capped(&p, MOST_DESKTOP).and_then(|b| String::from_utf8(b).ok()));
    let get = |key: &str| {
        entry
            .as_deref()?
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(|v| clean(v.trim()))
            .filter(|v| !v.is_empty())
    };
    let name = get("Name").unwrap_or_else(|| title(stem));
    let mut icons = Vec::new();
    if let Some(icon) = get("Icon").filter(|i| !i.contains('/')) {
        icons.extend([format!("{icon}.svg"), format!("{icon}.png")]);
    }
    icons.push(".DirIcon".into());
    let icon = icons.iter().find_map(|n| {
        let real = inside(&root.join(n))?;
        let ext = match real.extension().and_then(|e| e.to_str()) {
            Some("svg") => "svg",
            _ => "png",
        };
        let to = PathBuf::from(format!("icon.{ext}"));
        fs::copy(real, files.join(&to)).ok()?;
        Some(to)
    });
    (name, get("X-AppImage-Version"), icon)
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
