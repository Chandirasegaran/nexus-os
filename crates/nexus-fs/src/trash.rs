//! The freedesktop.org trash: the home one, and one on each other disk.

use crate::job::{Answer, Ctx, Fail, Question, Stop, fail};
use crate::undo::Step;
use crate::{Env, name, sys, transfer};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode, percent_encode};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

const KEPT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Something in a trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    /// Where it is now.
    pub file: PathBuf,
    pub info: PathBuf,
    /// Where it was.
    pub orig: PathBuf,
    /// Local time, `2026-12-24T18:30:00`.
    pub date: String,
}

impl Trashed {
    /// The `.../Trash` folder holding it.
    fn root(&self) -> Option<&Path> {
        self.info.parent()?.parent()
    }
}

struct Place {
    /// `…/Trash`, `…/.Trash/1000` or `…/.Trash-1000`.
    dir: PathBuf,
    /// The disk's top folder, when the paths inside are relative to it.
    top: Option<PathBuf>,
}

fn private(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// The top folder of the disk holding `dir`.
fn top_of(dir: &Path) -> io::Result<PathBuf> {
    let dev = dir.metadata()?.dev();
    let mut top = dir;
    while let Some(up) = top.parent() {
        if up.metadata()?.dev() != dev {
            break;
        }
        top = up;
    }
    Ok(top.to_owned())
}

/// Which trash takes things from `parent` (a real path).
fn place_for(env: &Env, parent: &Path) -> io::Result<Place> {
    let dev = parent.metadata()?.dev();
    if sys::existing(&env.data_home).metadata()?.dev() == dev {
        return Ok(Place {
            dir: env.data_home.join("Trash"),
            top: None,
        });
    }
    let top = top_of(parent)?;
    let shared = top.join(".Trash");
    // Only trusted when it is a real folder with the sticky bit.
    let dir = match shared.symlink_metadata() {
        Ok(m) if m.is_dir() && m.mode() & 0o1000 != 0 => shared.join(env.uid.to_string()),
        _ => top.join(format!(".Trash-{}", env.uid)),
    };
    if let Ok(m) = dir.symlink_metadata()
        && (!m.is_dir() || m.uid() != env.uid)
    {
        return Err(io::Error::other("The trash on this disk is not yours"));
    }
    Ok(Place {
        dir,
        top: Some(top),
    })
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Move `path` to the trash; with `link`, leave it where it is as well (a
/// second name for the same file). `Ok(None)`: this disk has no trash.
fn put(env: &Env, path: &Path, link: bool) -> io::Result<Option<Trashed>> {
    let (Some(parent), Some(file_name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::other("This cannot be moved to the trash"));
    };
    let parent = fs::canonicalize(parent)?;
    let path = parent.join(file_name);
    let meta = path.symlink_metadata()?;
    if meta.dev() != parent.metadata()?.dev() {
        return Err(io::Error::other("A disk is mounted here; eject it first"));
    }
    let Ok(place) = place_for(env, &parent) else {
        return Ok(None);
    };
    let (files, infos) = (place.dir.join("files"), place.dir.join("info"));
    if private(&files).and_then(|()| private(&infos)).is_err() {
        return Ok(None);
    }
    let real_trash = fs::canonicalize(&place.dir)?;
    if real_trash.starts_with(&path) || path.starts_with(&real_trash) {
        return Err(io::Error::other("The trash cannot be moved into itself"));
    }
    let orig = match &place.top {
        Some(top) => path.strip_prefix(top).unwrap_or(&path),
        None => &path,
    };
    let date = now();
    let text = format!(
        "[Trash Info]\nPath={}\nDeletionDate={date}\n",
        percent_encode(orig.as_os_str().as_bytes(), KEPT)
    );
    // Room for ".trashinfo" within the longest name.
    let base = if file_name.len() > 230 {
        let keep = String::from_utf8_lossy(&file_name.as_bytes()[..200]).into_owned();
        OsString::from(keep.trim_end_matches('\u{fffd}'))
    } else {
        file_name.to_owned()
    };
    for i in 1u32.. {
        let candidate = match i {
            1 => base.clone(),
            _ => name::with_tail(&base, &format!(".{i}"), meta.is_dir()),
        };
        let mut info_name = candidate.clone();
        info_name.push(".trashinfo");
        let info = infos.join(info_name);
        let file = files.join(&candidate);
        let mut f = match File::create_new(&info) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            // A full or read-only disk.
            Err(_) => return Ok(None),
        };
        if file.symlink_metadata().is_ok() {
            drop(f);
            fs::remove_file(&info)?;
            continue;
        }
        let moved = f
            .write_all(text.as_bytes())
            .and_then(|()| f.sync_all())
            .and_then(|()| {
                if link {
                    fs::hard_link(&path, &file)
                } else {
                    sys::rename_new(&path, &file)
                }
            });
        match moved {
            Ok(()) => {
                return Ok(Some(Trashed {
                    file,
                    info,
                    orig: path,
                    date,
                }));
            }
            Err(e) => {
                let _ = fs::remove_file(&info);
                match e.kind() {
                    io::ErrorKind::AlreadyExists => continue,
                    io::ErrorKind::CrossesDevices => return Ok(None),
                    _ => return Err(e),
                }
            }
        }
    }
    unreachable!("there are more numbers than files")
}

/// The thing about to be replaced, saved in the trash first.
pub(crate) struct Kept(Option<(Trashed, bool)>);

/// Save `path` before something takes its name. Where links work it keeps the
/// name until the new thing is renamed over it, so there is never a gap.
pub(crate) fn keep(ctx: &mut Ctx<'_>, path: &Path) -> Result<Kept, Fail> {
    match put(&ctx.env, path, true) {
        Ok(t) => Ok(Kept(t.map(|t| (t, true)))),
        // No hard links here (FAT): move it aside.
        Err(_) => Ok(Kept(put(&ctx.env, path, false)?.map(|t| (t, false)))),
    }
}

impl Kept {
    pub fn done(self, ctx: &mut Ctx<'_>) {
        if let Some((t, _)) = self.0 {
            ctx.step(Step::Trashed(t));
        }
    }

    /// The replacing failed: forget the saved one.
    pub fn undo(self, at: &Path) {
        if let Some((t, linked)) = self.0 {
            let back = if linked && at.symlink_metadata().is_ok() {
                fs::remove_file(&t.file)
            } else {
                sys::rename_new(&t.file, at)
            };
            if back.is_ok() {
                let _ = fs::remove_file(&t.info);
            }
        }
    }
}

/// Trash one thing; `Ok(None)` when its disk has no trash.
pub(crate) fn one(ctx: &mut Ctx<'_>, path: &Path) -> Result<Option<Trashed>, Fail> {
    ctx.on(path)?;
    Ok(put(&ctx.env, path, false)?)
}

pub(crate) fn all(ctx: &mut Ctx<'_>, paths: &[PathBuf]) -> Result<(), Stop> {
    ctx.progress.files = paths.len() as u64;
    let mut none = Vec::new();
    for path in paths {
        match ctx.attempt(path, |ctx| one(ctx, path))? {
            Some(Some(t)) => ctx.step(Step::Trashed(t)),
            Some(None) => none.push(path.clone()),
            None => {}
        }
        ctx.progress.files_done += 1;
    }
    if !none.is_empty() {
        let q = Question::NoTrash {
            paths: none.clone(),
        };
        if ctx.ask(q)? == Answer::Continue {
            crate::delete::all(ctx, &none)?;
        }
    }
    Ok(())
}

pub(crate) fn restore(ctx: &mut Ctx<'_>, items: &[Trashed]) -> Result<(), Stop> {
    ctx.progress.files = items.len() as u64;
    for item in items {
        // Merged into a folder that was there: undoing that would take the
        // folder's own things along, so it is not recorded.
        let merged = item.orig.is_dir();
        if let Some(Some(at)) = ctx.attempt(&item.orig, |ctx| back(ctx, item))? {
            if !(merged && at == item.orig) {
                ctx.step(Step::made(&at));
            }
            ctx.report.made.push(at);
        }
    }
    Ok(())
}

/// Put one thing back where it was. Records nothing but what it replaced.
pub(crate) fn back(ctx: &mut Ctx<'_>, item: &Trashed) -> Result<Option<PathBuf>, Fail> {
    let (Some(parent), Some(file_name)) = (item.orig.parent(), item.orig.file_name()) else {
        return Err(fail("It is not known where this was"));
    };
    item.file
        .symlink_metadata()
        .map_err(|_| fail("It is no longer in the trash"))?;
    fs::create_dir_all(parent)?;
    let mark = ctx.report.record.steps.len();
    let at = transfer::place(ctx, &item.file, parent, file_name, true)?;
    // Keep what was replaced; the move itself is the caller's to record.
    let mut i = 0;
    ctx.report.record.steps.retain(|s| {
        i += 1;
        i <= mark || matches!(s, Step::Trashed(_))
    });
    if at.is_some() && item.file.symlink_metadata().is_err() {
        let _ = fs::remove_file(&item.info);
    }
    Ok(at)
}

fn unescape(line: &[u8]) -> PathBuf {
    PathBuf::from(OsString::from_vec(percent_decode(line).collect()))
}

/// What is in the trash at `dir`; `top` for a disk's own trash.
fn read(dir: &Path, top: Option<&Path>) -> Vec<Trashed> {
    let infos = fs::read_dir(dir.join("info"))
        .into_iter()
        .flatten()
        .flatten();
    infos
        .filter_map(|e| {
            let info = e.path();
            let stem = info.file_name()?.as_bytes().strip_suffix(b".trashinfo")?;
            let file = dir.join("files").join(OsStr::from_bytes(stem));
            file.symlink_metadata().ok()?;
            let text = fs::read(&info).ok()?;
            let value = |key: &[u8]| {
                text.split(|&b| b == b'\n')
                    .find_map(|l| l.strip_prefix(key))
            };
            let mut orig = unescape(value(b"Path=")?);
            if orig.is_relative() {
                orig = top?.join(orig);
            }
            let date = String::from_utf8_lossy(value(b"DeletionDate=").unwrap_or_default());
            Some(Trashed {
                file,
                info,
                orig,
                date: date.into_owned(),
            })
        })
        .collect()
}

/// The top folders of every mounted disk.
fn mounts() -> Vec<PathBuf> {
    let text = fs::read("/proc/self/mountinfo").unwrap_or_default();
    text.split(|&b| b == b'\n')
        .filter_map(|line| {
            let mut f = line.split(|&b| b == b' ').skip(4);
            let at = f.next()?;
            // Octal escapes for space, tab, newline and backslash.
            let mut out = Vec::new();
            let mut i = 0;
            while i < at.len() {
                let octal = (at[i] == b'\\')
                    .then(|| at.get(i + 1..i + 4))
                    .flatten()
                    .and_then(|o| u8::from_str_radix(std::str::from_utf8(o).ok()?, 8).ok());
                match octal {
                    Some(b) => (out.push(b), i += 4),
                    None => (out.push(at[i]), i += 1),
                };
            }
            Some(PathBuf::from(OsString::from_vec(out)))
        })
        .collect()
}

/// Every trash of this user: the home one and those on mounted disks.
fn roots(env: &Env) -> Vec<(PathBuf, Option<PathBuf>)> {
    let mut roots = vec![(env.data_home.join("Trash"), None)];
    let disks = if env.disk_trashes {
        mounts()
    } else {
        Vec::new()
    };
    for top in disks {
        for dir in [
            top.join(".Trash").join(env.uid.to_string()),
            top.join(format!(".Trash-{}", env.uid)),
        ] {
            let mine = dir
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir() && m.uid() == env.uid);
            if mine && !roots.iter().any(|r| r.0 == dir) {
                roots.push((dir, Some(top.clone())));
            }
        }
    }
    roots
}

/// Everything that can be restored, newest first.
pub fn list(env: &Env) -> Vec<Trashed> {
    let mut all: Vec<Trashed> = roots(env)
        .into_iter()
        .flat_map(|(dir, top)| read(&dir, top.as_deref()))
        .collect();
    all.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.orig.cmp(&b.orig)));
    all.dedup_by(|a, b| a.file == b.file);
    all
}

/// Whether there is nothing to empty.
pub fn is_empty(env: &Env) -> bool {
    roots(env)
        .iter()
        .all(|(dir, _)| fs::read_dir(dir.join("files")).map_or(true, |mut d| d.next().is_none()))
}

pub(crate) fn empty(ctx: &mut Ctx<'_>) -> Result<(), Stop> {
    for (root, _) in roots(&ctx.env.clone()) {
        for sub in ["files", "info"] {
            let inside: Vec<PathBuf> = fs::read_dir(root.join(sub))
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .collect();
            for path in inside {
                ctx.on(&path)?;
                // Read-only folders in the trash go too.
                if let Err(e) = crate::delete::tree(&path) {
                    ctx.report.errors.push((path, crate::job::words(&e)));
                }
            }
        }
        let _ = fs::remove_file(root.join("directorysizes"));
    }
    Ok(())
}

impl Trashed {
    /// Whether this lies in the home trash of `env`.
    pub fn at_home(&self, env: &Env) -> bool {
        self.root() == Some(env.data_home.join("Trash").as_path())
    }
}
