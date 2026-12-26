//! AppImages and archives with a ready program: installed for one person,
//! without root, in `$XDG_DATA_HOME/nexus-apps/<id>/` (`files/` and
//! `app.json`). Archives are unpacked in a bubblewrap sandbox that sees the
//! archive and one empty folder. Removing moves to the Trash.

use crate::{
    scan,
    unpack::{
        FileKind, ICON_DEPTH, MOST_ICON, bwrap, clean, decoded, file_kind, free_folder, icons_in,
        is_source, menu_of, name_and_version, picture, programs, quoted, ready_picture, run_job,
        size_kb, slug, title, unpack_here, unpack_sandboxed, walk, word,
    },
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
/// Raised when the looking for names and icons gets better: programs installed
/// before are then looked at again.
const LOOKED: u32 = 1;
const MOST_DESKTOP: u64 = 1 << 20;
/// The largest picture a person may choose.
const MOST_CHOSEN: u64 = 16 << 20;
/// Where the pictures to choose from wait, inside `files/`.
const PICKS: &str = ".nexus-pick";

/// The menu groups an app can be put in: their names here and in menu entries.
pub const CATEGORIES: [(&str, &str); 10] = [
    ("Accessories", "Utility"),
    ("Internet", "Network"),
    ("Office", "Office"),
    ("Graphics", "Graphics"),
    ("Sound and video", "AudioVideo"),
    ("Games", "Game"),
    ("Programming", "Development"),
    ("Education", "Education"),
    ("Science", "Science"),
    ("System", "System"),
];

/// The group for the categories a program's files name.
fn category_of(named: &[String]) -> &'static str {
    named
        .iter()
        .find_map(|n| {
            let n = match n.as_str() {
                "Audio" | "Video" => "AudioVideo",
                n => n,
            };
            CATEGORIES.iter().find(|c| c.1 == n && c.1 != "Utility")
        })
        .map_or("Utility", |c| c.1)
}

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
    /// The menu group; empty for what was installed before there was a form.
    #[serde(default)]
    pub category: String,
    /// The terminal command, empty for none.
    #[serde(default)]
    pub command: String,
    /// The person chose the icon: an upgrade keeps it.
    #[serde(default)]
    pub own_icon: bool,
}

/// What the person may change in the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choices {
    pub name: String,
    pub version: String,
    pub program: usize,
    pub category: String,
    pub command: String,
    pub icon: usize,
}

/// Why a field cannot be taken as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wrong {
    pub name: Option<&'static str>,
    pub command: Option<&'static str>,
}

impl Wrong {
    pub fn any(&self) -> bool {
        self.name.is_some() || self.command.is_some()
    }
}

/// Unpacked and looked at, not installed yet; or installed, to be edited.
#[derive(Debug, Clone)]
pub struct Staged {
    pub folder: PathBuf,
    /// As the form starts out.
    pub record: Record,
    /// Programs it could start, the likeliest first.
    pub programs: Vec<PathBuf>,
    /// Pictures to choose from, below `files/`. None: the package has none.
    pub icons: Vec<PathBuf>,
    /// Which of them the form starts with.
    pub icon: usize,
    /// The version that this replaces.
    pub replaces: Option<String>,
    /// Installed already: nothing is unpacked or thrown away.
    pub editing: bool,
}

impl Staged {
    pub fn choices(&self) -> Choices {
        Choices {
            name: self.record.name.clone(),
            version: self.record.version.clone(),
            program: self
                .programs
                .iter()
                .position(|p| *p == self.record.program)
                .unwrap_or(0),
            category: self.record.category.clone(),
            command: self.record.command.clone(),
            icon: self.icon,
        }
    }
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
    /// Where commands are looked for.
    pub path: Vec<PathBuf>,
}

impl Home {
    pub fn from_system() -> Self {
        let home = std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from);
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        let path = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        Self { home, data, path }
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
        let (mut programs, _) = programs(&seen, &name);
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
        let deep = walk(&root, ICON_DEPTH);
        let menu = menu_of(&deep, &programs[0]);
        let details = scan::from_files(&root, menu.as_ref());
        // The one a file of the program names goes first.
        if let Some(named) = details.program.as_ref().filter(|p| seen.iter().any(|f| f.0 == **p)) {
            programs.retain(|p| p != named);
            programs.insert(0, named.clone());
        }
        let version = details
            .version
            .clone()
            .or_else(|| Some(version).filter(|v| !v.is_empty()))
            .or_else(|| {
                // Only now is the program asked, and only inside the box.
                let meta = stage.join("meta");
                let asked = (sandbox && fs::create_dir_all(&meta).is_ok())
                    .then(|| scan::ask_version(&root, &programs[0], &meta))
                    .flatten();
                let _ = fs::remove_dir_all(meta);
                asked
            })
            .unwrap_or_default();
        let programs: Vec<PathBuf> = programs.into_iter().map(|p| prefix.join(p)).collect();
        let record = Record {
            id: String::new(),
            name: details.name.clone().unwrap_or_else(|| readable(&name)),
            version,
            appimage: false,
            program: programs[0].clone(),
            icon: None,
            kb: size_kb(&files),
            installed: 0,
            wm_class: details.wm_class.clone().unwrap_or_default(),
            looked: LOOKED,
            category: category_of(&details.categories).into(),
            command: String::new(),
            own_icon: false,
        };
        let pictures = Pictures {
            root: &root,
            called: &name,
            menu_icon: menu.as_ref().map_or("", |m| m.icon.as_str()),
            named: details.icon.as_deref(),
        };
        self.staged(stage, record, programs, pictures)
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
        let root = meta.join("squashfs-root");
        // The AppImage made this folder itself: a link in its place could
        // point anywhere.
        let ours = fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir());
        let root = if ours { root } else { meta.clone() };
        let menu = menu_of(&walk(&root, ICON_DEPTH), Path::new("AppRun"));
        let details = scan::from_files(&root, menu.as_ref());
        let version = appimage_version(&root)
            .or_else(|| details.version.clone())
            .unwrap_or(version);
        let record = Record {
            id: String::new(),
            name: details.name.clone().unwrap_or_else(|| readable(&stem)),
            version,
            appimage: true,
            program: program.clone(),
            icon: None,
            kb: size_kb(&files),
            installed: 0,
            wm_class: details.wm_class.clone().unwrap_or_default(),
            looked: LOOKED,
            category: category_of(&details.categories).into(),
            command: String::new(),
            own_icon: false,
        };
        let pictures = Pictures {
            root: &root,
            called: &stem,
            menu_icon: menu.as_ref().map_or("", |m| m.icon.as_str()),
            named: details.icon.as_deref(),
        };
        let looked = self.staged(stage, record, vec![program], pictures);
        // Best-effort cleanup of temporary AppImage metadata directory.
        let _ = fs::remove_dir_all(&meta);
        looked
    }

    /// Finish what was read: the id it installs under, the pictures to choose
    /// from, and what the person chose before for the same app.
    fn staged(
        &self,
        stage: &Path,
        mut record: Record,
        programs: Vec<PathBuf>,
        pictures: Pictures,
    ) -> Result<Looked, String> {
        let files = stage.join("files");
        let installed = self.list();
        // The package's own name, or what the file is called: an install made
        // before the files were read is found too.
        let ids = [slug(&record.name), slug(pictures.called)];
        let old = ids
            .iter()
            .find_map(|id| installed.iter().find(|r| r.id == *id));
        // What it is filed under comes from the file, as it always did.
        record.id = old.map_or_else(|| ids[1].clone(), |r| r.id.clone());
        let mut names = vec![pictures.called.to_owned(), record.name.clone()];
        names.extend(record.program.file_stem().map(|s| s.to_string_lossy().into_owned()));
        let into = fresh_picks(&files)?;
        scan::icons(pictures.root, &names, pictures.menu_icon, pictures.named, &into);
        let mut icons = picks(&files);
        let mut icon = 0;
        if let Some(old) = old {
            record.name = old.name.clone();
            if !old.category.is_empty() {
                record.category = old.category.clone();
                record.command = old.command.clone();
            }
            let tail = |p: &Path| p.components().skip(1).collect::<PathBuf>();
            if let Some(p) = programs
                .iter()
                .find(|p| **p == old.program)
                .or_else(|| programs.iter().find(|p| tail(p) == tail(&old.program)))
            {
                record.program = p.clone();
            }
            if old.own_icon
                && let Some(chosen) = self.icon(old)
                && let Some(at) = add_pick(&files, &chosen, &mut icons)
            {
                icon = at;
                record.own_icon = true;
            }
        }
        // Offer a command only where none was ever decided.
        if old.is_none_or(|o| o.category.is_empty()) {
            let wanted = slug(&record.name);
            if self.command_problem(&wanted, &record.id).is_none() {
                record.command = wanted;
            }
        }
        record.icon = icons.get(icon).cloned();
        Ok(Looked::App(Box::new(Staged {
            folder: stage.to_owned(),
            record,
            programs,
            icons,
            icon,
            replaces: old.map(|r| r.version.clone()),
            editing: false,
        })))
    }

    /// An installed app as the form takes it, read from its folder as it is.
    pub fn edit(&self, id: &str) -> Result<Staged, String> {
        let mut record = self
            .list()
            .into_iter()
            .find(|r| r.id == id)
            .ok_or("It is not installed.")?;
        let folder = self.folder(id);
        let files = folder.join("files");
        let (root, prefix) = root_of(&files, &record);
        let mut found = vec![record.program.clone()];
        if !record.appimage {
            let (all, _) = programs(&walk(&root, 3), &record.id);
            for p in all.into_iter().map(|p| prefix.join(p)) {
                if p != record.program {
                    found.push(p);
                }
            }
        }
        if picks(&files).is_empty() && !record.appimage {
            let menu = menu_of(&walk(&root, ICON_DEPTH), &record.program);
            let names = [record.id.clone(), record.name.clone()];
            let into = fresh_picks(&files)?;
            let menu_icon = menu.as_ref().map_or("", |m| m.icon.as_str());
            scan::icons(&root, &names, menu_icon, None, &into);
        }
        let mut icons = picks(&files);
        let mut icon = 0;
        // The one it has now, unless it is only our letter.
        if let Some(now) = self.icon(&record)
            && read_capped(&now, MOST_ICON)
                .is_some_and(|b| b != shell_core::tile::svg(&record.name).as_bytes())
        {
            fs::create_dir_all(files.join(PICKS)).map_err(word)?;
            icon = add_pick(&files, &now, &mut icons).unwrap_or(0);
        }
        if record.category.is_empty() {
            record.category = "Utility".into();
        }
        Ok(Staged {
            folder,
            programs: found,
            icons,
            icon,
            replaces: None,
            editing: true,
            record,
        })
    }

    /// Keep a picture the person chose with the ones to choose from, and give
    /// its place there.
    pub fn add_picture(&self, staged: &Staged, file: &Path) -> Result<PathBuf, String> {
        let meta = fs::metadata(file).map_err(word)?;
        if !meta.is_file() || meta.len() > MOST_CHOSEN {
            return Err("That picture is too large.".into());
        }
        let bytes = read_capped(file, MOST_CHOSEN).ok_or("The picture cannot be read.")?;
        let (bytes, kind) = if picture(file).is_some_and(|p| p.0 == "svg") {
            (bytes, "svg")
        } else {
            (decoded(bytes).ok_or("That is not a picture we can use.")?, "png")
        };
        if bytes.len() as u64 > MOST_ICON {
            return Err("That picture is too large.".into());
        }
        let files = staged.folder.join("files");
        // A form that was closed meanwhile takes nothing more.
        if !files.is_dir() {
            return Err("The form was closed.".into());
        }
        let picks = files.join(PICKS);
        fs::create_dir_all(&picks).map_err(word)?;
        let rel = free_pick(&picks, kind);
        nexus_appd::write_atomic(&picks.join(&rel), &bytes).map_err(word)?;
        Ok(Path::new(PICKS).join(rel))
    }

    fn command_file(&self, name: &str) -> PathBuf {
        self.home.join(".local/bin").join(name)
    }

    /// Whether the command file called `name` is one we made for `id`.
    fn owns_command(&self, name: &str, id: &str) -> bool {
        let at = self.command_file(name);
        fs::symlink_metadata(&at).is_ok_and(|m| m.is_file())
            && read_capped(&at, 4096).is_some_and(|b| {
                String::from_utf8_lossy(&b)
                    .lines()
                    .any(|l| l.strip_prefix(MARK) == Some(id))
            })
    }

    /// Why `name` cannot be the terminal command of app `id`. None for a name
    /// that can, and for none at all.
    pub fn command_problem(&self, name: &str, id: &str) -> Option<&'static str> {
        if name.is_empty() {
            return None;
        }
        if name.len() > 40 {
            return Some("That is too long");
        }
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        {
            return Some("Letters, digits, . _ - only");
        }
        if name.starts_with(['-', '.']) {
            return Some("Cannot start with - or .");
        }
        let own_dir = self.home.join(".local/bin");
        let ours = self.command_file(name);
        let taken = (fs::symlink_metadata(&ours).is_ok() && !self.owns_command(name, id))
            || self
                .path
                .iter()
                .any(|d| *d != own_dir && fs::symlink_metadata(d.join(name)).is_ok());
        taken.then_some("That command already exists")
    }

    pub fn check(&self, staged: &Staged, choices: &Choices) -> Wrong {
        Wrong {
            name: clean(choices.name.trim())
                .is_empty()
                .then_some("Give it a name"),
            command: self.command_problem(&choices.command, &staged.record.id),
        }
    }

    /// The record as the choices make it.
    fn chosen(&self, staged: &Staged, choices: &Choices) -> Result<Record, String> {
        let wrong = self.check(staged, choices);
        if let Some(why) = wrong.name.or(wrong.command) {
            return Err(why.into());
        }
        let mut record = staged.record.clone();
        record.name = clean(choices.name.trim());
        record.version = clean(choices.version.trim());
        record.program = staged
            .programs
            .get(choices.program)
            .ok_or("no such program")?
            .clone();
        record.category = CATEGORIES
            .iter()
            .find(|c| c.1 == choices.category)
            .map_or("Utility", |c| c.1)
            .into();
        record.command = choices.command.clone();
        Ok(record)
    }

    /// Write the command of `record`, and take away the one it had before.
    fn set_command(&self, record: &Record, before: &str) -> Result<(), String> {
        if before != record.command && self.owns_command(before, &record.id) {
            fs::remove_file(self.command_file(before)).map_err(word)?;
        }
        if record.command.is_empty() {
            return Ok(());
        }
        if let Some(why) = self.command_problem(&record.command, &record.id) {
            return Err(why.into());
        }
        let run = self.folder(&record.id).join("files").join(&record.program);
        let run = run.to_str().ok_or("The program's name is not text.")?;
        let script = format!(
            "#!/bin/sh\n{MARK}{}\nexec '{}' \"$@\"\n",
            record.id,
            run.replace('\'', "'\\''")
        );
        let at = self.command_file(&record.command);
        fs::create_dir_all(self.home.join(".local/bin")).map_err(word)?;
        nexus_appd::write_atomic(&at, script.as_bytes()).map_err(word)?;
        fs::set_permissions(&at, fs::Permissions::from_mode(0o755)).map_err(word)
    }

    /// Install what was looked at, as chosen.
    pub fn install(&self, staged: &Staged, choices: &Choices) -> Result<Record, String> {
        let mut record = self.chosen(staged, choices)?;
        record.icon = staged.icons.get(choices.icon).cloned();
        // Kept through an upgrade: one the person picked, not our first find.
        record.own_icon = choices.icon != 0
            || (staged.record.own_icon && choices.icon == staged.icon)
            || record.icon.as_ref().is_some_and(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("chosen-"))
            });
        record.installed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let to = self.folder(&record.id);
        let run = to.join("files").join(&record.program);
        let run = run.to_str().ok_or("The program's name is not text.")?;
        if run.chars().any(char::is_control) {
            return Err("The program's name holds odd characters.".into());
        }
        let before = self
            .list()
            .into_iter()
            .find(|r| r.id == record.id)
            .map_or_else(String::new, |r| r.command);
        settle_icon(&staged.folder.join("files"), &mut record, ".nexus-icon")?;
        let json = serde_json::to_vec(&record).map_err(word)?;
        nexus_appd::write_atomic(&staged.folder.join("app.json"), &json).map_err(word)?;
        // The older version goes to the Trash; settings are elsewhere and stay.
        if to.exists() {
            self.trash(vec![to.clone()])?;
        }
        fs::rename(&staged.folder, &to).map_err(word)?;
        make_runnable(&to.join("files").join(&record.program))?;
        self.write_entry(&record)?;
        self.set_command(&record, &before)?;
        Ok(record)
    }

    /// Keep what was changed about an installed app. Nothing is unpacked.
    pub fn save(&self, staged: &Staged, choices: &Choices) -> Result<Record, String> {
        let mut record = self.chosen(staged, choices)?;
        let before = self
            .list()
            .into_iter()
            .find(|r| r.id == record.id)
            .ok_or("It is not installed.")?;
        let folder = self.folder(&record.id);
        let files = folder.join("files");
        let picture_changed = choices.icon != staged.icon;
        // A letter tile follows the name.
        if picture_changed || (staged.icons.is_empty() && record.name != before.name) {
            record.icon = staged.icons.get(choices.icon).cloned();
            record.own_icon = picture_changed;
            // A new name for it, so that the menus read it again.
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            settle_icon(&files, &mut record, &format!(".nexus-icon-{nanos}"))?;
        } else {
            record.icon = before.icon.clone();
        }
        make_runnable(&files.join(&record.program))?;
        let json = serde_json::to_vec(&record).map_err(word)?;
        nexus_appd::write_atomic(&folder.join("app.json"), &json).map_err(word)?;
        self.write_entry(&record)?;
        self.set_command(&record, &before.command)?;
        if record.icon != before.icon
            && let Some(old) = self.icon(&before)
        {
            // Best-effort: the old picture is not used any more.
            let _ = fs::remove_file(old);
        }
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
            "[Desktop Entry]\nType=Application\nName={}\nExec={}\nTerminal=false\nCategories={};\nX-Nexus-App={}\n",
            clean(&record.name),
            quoted(run),
            CATEGORIES
                .iter()
                .find(|c| c.1 == record.category)
                .map_or("Utility", |c| c.1),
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
                let icon = found.icon.and_then(|from| {
                    let (bytes, kind) = ready_picture(&from)?;
                    let to = files.join(format!("icon.{kind}"));
                    fs::write(&to, bytes).ok()?;
                    Some(to)
                });
                // Best-effort cleanup of temporary AppImage metadata directory.
                let _ = fs::remove_dir_all(&meta);
                Found { icon, ..found }
            } else {
                let (root, _) = root_of(&files, &record);
                look_over(&root, &record.program, &record.name)
            };
            if let Some(name) = found.name {
                record.name = name;
            }
            if let Some(path) = found.icon
                && let Ok(rel) = path.strip_prefix(&files)
            {
                record.icon = Some(rel.to_owned());
            }
            record.wm_class = found.wm_class;
            record.looked = LOOKED;
            if settle_icon(&files, &mut record, ".nexus-icon").is_err() {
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
        // An installed app that was only being edited stays.
        if !staged.editing {
            // Best-effort cleanup of cancelled staging folder.
            let _ = fs::remove_dir_all(&staged.folder);
        }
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
        let Some(record) = self.list().into_iter().find(|r| r.id == id) else {
            return Err("It is not installed.".into());
        };
        let mut gone = vec![self.folder(id)];
        if self.owns_command(&record.command, id) {
            gone.push(self.command_file(&record.command));
        }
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
    for pattern in [
        "*.desktop",
        ".DirIcon",
        "*.png",
        "*.svg",
        "usr/share/icons/*",
        "usr/share/pixmaps/*",
        "usr/share/metainfo/*",
        "application.ini",
        "product-info.json",
        "resources/app.asar",
    ] {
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

const MARK: &str = "# Made by NexusOS Apps: ";

/// What an unpacked program says about itself, for the repair.
struct Found {
    name: Option<String>,
    /// The picture's full path.
    icon: Option<PathBuf>,
    wm_class: String,
}

/// Where the pictures of a package are looked for.
struct Pictures<'a> {
    root: &'a Path,
    /// What the file is called.
    called: &'a str,
    menu_icon: &'a str,
    named: Option<&'a Path>,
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
        icon: icons_in(root, &seen, &names, menu_icon)
            .into_iter()
            .next()
            .map(|i| i.path),
        wm_class: menu.map_or_else(String::new, |m| clean(&m.wm_class)),
        name: menu_name,
    }
}

fn read_appimage_meta(root: &Path, stem: &str) -> Found {
    // The AppImage made this folder itself: a link in its place could point
    // anywhere.
    if !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        return Found {
            name: None,
            icon: None,
            wm_class: String::new(),
        };
    }
    look_over(root, Path::new("AppRun"), stem)
}

/// `X-AppImage-Version` of the menu entry at the top of an AppImage.
fn appimage_version(root: &Path) -> Option<String> {
    let top = fs::canonicalize(root).ok()?;
    fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "desktop"))
        .filter_map(|e| fs::canonicalize(e.path()).ok())
        .filter(|real| real.starts_with(&top) && real.is_file())
        .find_map(|p| read_capped(&p, MOST_DESKTOP).and_then(|b| String::from_utf8(b).ok()))
        .and_then(|entry| {
            entry
                .lines()
                .find_map(|l| l.strip_prefix("X-AppImage-Version="))
                .map(|v| clean(v.trim()))
                .filter(|v| !v.is_empty())
        })
}

/// The one folder most archives hold, or the files themselves; and its place
/// below `files/`.
fn root_of(files: &Path, record: &Record) -> (PathBuf, PathBuf) {
    match record.program.components().next() {
        Some(first) if record.program.components().count() > 1 => {
            (files.join(first), Path::new(&first).to_owned())
        }
        _ => (files.to_owned(), PathBuf::new()),
    }
}

fn make_runnable(program: &Path) -> Result<(), String> {
    let mode = fs::metadata(program).map_err(word)?.permissions().mode();
    fs::set_permissions(program, fs::Permissions::from_mode(mode | 0o700)).map_err(word)
}

/// An empty folder for the pictures to choose from, whatever the package put
/// at that place.
fn fresh_picks(files: &Path) -> Result<PathBuf, String> {
    let at = files.join(PICKS);
    match fs::symlink_metadata(&at) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(&at).map_err(word)?,
        Ok(_) => fs::remove_file(&at).map_err(word)?,
        Err(_) => {}
    }
    fs::create_dir(&at).map_err(word)?;
    Ok(at)
}

/// The pictures to choose from, below `files/`.
fn picks(files: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(files.join(PICKS))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| Path::new(PICKS).join(e.file_name()))
        .filter(|p| p.extension().is_some_and(|x| x == "png" || x == "svg"))
        .collect();
    all.sort();
    all
}

fn free_pick(picks: &Path, kind: &str) -> PathBuf {
    (0..)
        .map(|n| PathBuf::from(format!("chosen-{n}.{kind}")))
        .find(|p| !picks.join(p).exists())
        .unwrap_or_else(|| PathBuf::from("chosen"))
}

/// Put the picture at `from` among the choices, unless it is one already, and
/// say where it is.
fn add_pick(files: &Path, from: &Path, icons: &mut Vec<PathBuf>) -> Option<usize> {
    let bytes = read_capped(from, MOST_ICON)?;
    if let Some(at) = icons
        .iter()
        .position(|p| read_capped(&files.join(p), MOST_ICON).as_ref() == Some(&bytes))
    {
        return Some(at);
    }
    let picks = files.join(PICKS);
    let kind = if bytes.starts_with(b"\x89PNG") { "png" } else { "svg" };
    let rel = free_pick(&picks, kind);
    fs::write(picks.join(&rel), bytes).ok()?;
    icons.push(Path::new(PICKS).join(rel));
    Some(icons.len() - 1)
}

/// Give the program a picture of its own: a copy of the one chosen, or else a
/// tile with its letter. Its place survives whatever the program does with its
/// own files.
fn settle_icon(files: &Path, record: &mut Record, stem: &str) -> Result<(), String> {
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
    let to = PathBuf::from(format!("{stem}.{kind}"));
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
                path: vec![self.0.join("bin")],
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
            let replaces = staged.replaces.clone();
            (home.install(&staged, &staged.choices()).unwrap(), replaces)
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

    /// A real PNG of one shade.
    fn shade(side: u32, grey: u8) -> Vec<u8> {
        let picture = image::RgbaImage::from_pixel(side, side, image::Rgba([grey, 0, 0, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn png(side: u32) -> Vec<u8> {
        shade(side, 9)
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
        let r = home.install(&staged, &staged.choices()).unwrap();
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
        let r = home.install(&staged, &staged.choices()).unwrap();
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

    /// A tar of one program that says nothing about itself.
    fn plain_tool(s: &Scratch, name: &str) -> Staged {
        let file = s.0.join(format!("{name}.tar"));
        archive(&file, &[Item::File("tool/tool", b"\x7fELF....", 0o755)]);
        match s.home().look(&file, false).unwrap() {
            Looked::App(staged) => *staged,
            Looked::Source(_) => panic!("not an app"),
        }
    }

    #[test]
    fn a_command_name_is_plain_and_takes_nothing_that_is_not_ours() {
        let s = Scratch::new("names");
        let home = s.home();
        let bin = home.home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(s.0.join("bin")).unwrap();
        for good in ["", "demo", "demo-2.0_x", "Studio"] {
            assert_eq!(home.command_problem(good, "demo"), None, "{good}");
        }
        for bad in ["-x", ".x", "..", "a b", "a/b", "a;b", "é", "x'y", &"a".repeat(41)] {
            assert!(home.command_problem(bad, "demo").is_some(), "{bad}");
        }
        // Already a command of the system.
        fs::write(s.0.join("bin/ls"), "").unwrap();
        assert!(home.command_problem("ls", "demo").is_some());
        // The person's own file, a link, and the command of another app.
        fs::write(bin.join("mine"), "#!/bin/sh\necho mine\n").unwrap();
        std::os::unix::fs::symlink(bin.join("mine"), bin.join("link")).unwrap();
        fs::write(bin.join("other"), format!("#!/bin/sh\n{MARK}other\n")).unwrap();
        for taken in ["mine", "link", "other"] {
            assert!(home.command_problem(taken, "demo").is_some(), "{taken}");
        }
        assert_eq!(home.command_problem("other", "other"), None);

        // Install refuses it too, and leaves the file as it was.
        let staged = plain_tool(&s, "tool-1.0");
        let mut choices = staged.choices();
        choices.command = "mine".into();
        assert!(home.install(&staged, &choices).is_err());
        assert_eq!(fs::read_to_string(bin.join("mine")).unwrap(), "#!/bin/sh\necho mine\n");
        assert!(home.list().is_empty());
    }

    #[test]
    fn what_is_chosen_is_installed_kept_by_an_upgrade_edited_and_removed() {
        let s = Scratch::new("chosen");
        let home = s.home();
        let bin = home.home.join(".local/bin");
        let staged = plain_tool(&s, "tool-1.0");
        assert!(staged.icons.is_empty());
        assert_eq!(staged.record.version, "1.0");
        assert_eq!(staged.record.command, "tool");
        let mut choices = staged.choices();
        choices.name = "My Tool".into();
        choices.category = "Development".into();
        choices.command = "mt".into();
        let r = home.install(&staged, &choices).unwrap();
        let entry = fs::read_to_string(home.desktop_file(&r.id)).unwrap();
        assert!(entry.contains("Name=My Tool\n"), "{entry}");
        assert!(entry.contains("Categories=Development;\n"), "{entry}");
        let command = fs::read_to_string(bin.join("mt")).unwrap();
        assert!(command.contains("files/tool/tool' \"$@\""), "{command}");
        assert_eq!(fs::metadata(bin.join("mt")).unwrap().permissions().mode() & 0o777, 0o755);

        // The newer version starts from what was chosen.
        let staged = plain_tool(&s, "tool-2.0");
        assert_eq!(staged.replaces.as_deref(), Some("1.0"));
        let c = staged.choices();
        assert_eq!((c.name.as_str(), c.command.as_str()), ("My Tool", "mt"));
        assert_eq!(c.category, "Development");
        home.install(&staged, &c).unwrap();
        assert!(bin.join("mt").exists());

        // Edit: a new command takes the place of the old one.
        let staged = home.edit(&r.id).unwrap();
        assert!(staged.editing);
        let mut c = staged.choices();
        c.command = "mytool".into();
        c.name = "Tool".into();
        home.save(&staged, &c).unwrap();
        assert!(!bin.join("mt").exists() && bin.join("mytool").exists());
        assert_eq!(home.list()[0].name, "Tool");
        // Throwing the form away leaves the app.
        home.discard(&staged);
        assert!(staged.folder.exists());

        home.uninstall(&r.id, Vec::new()).unwrap();
        assert!(!bin.join("mytool").exists());
    }

    #[test]
    fn a_picture_the_person_chose_stays() {
        let s = Scratch::new("picture");
        let home = s.home();
        let mut staged = plain_tool(&s, "tool-1.0");
        let chosen = s.0.join("mine.png");
        fs::write(&chosen, png(64)).unwrap();
        let rel = home.add_picture(&staged, &chosen).unwrap();
        staged.icons.push(rel);
        let r = home.install(&staged, &staged.choices()).unwrap();
        assert!(r.own_icon);
        let bytes = fs::read(home.icon(&r).unwrap()).unwrap();
        let again = plain_tool(&s, "tool-2.0");
        assert_eq!(again.icons.len(), 1);
        let r = home.install(&again, &again.choices()).unwrap();
        assert_eq!(fs::read(home.icon(&r).unwrap()).unwrap(), bytes);
        fs::write(&chosen, "no picture").unwrap();
        let staged = home.edit(&r.id).unwrap();
        assert!(home.add_picture(&staged, &chosen).is_err());
    }

}
