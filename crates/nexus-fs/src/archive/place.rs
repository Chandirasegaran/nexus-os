//! Controlled placement of unpacked entries with overwrite policy and single-entry extraction.

use crate::job::{Answer, Clash, Ctx, Fail, Side, fail, words};
use crate::undo::Step;
use crate::{delete, name, sys};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// What to do when an unpacked file already exists in the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overwrite {
    /// Ask per clash ("for all" supported).
    Ask,
    /// Overwrite existing files and merge folders.
    All,
    /// Overwrite only when the archive entry is newer.
    Newer,
    /// Keep both by renaming (`name (2)`).
    #[default]
    Rename,
}

impl Overwrite {
    pub const ALL: [Overwrite; 4] = [
        Overwrite::Ask,
        Overwrite::All,
        Overwrite::Newer,
        Overwrite::Rename,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Overwrite::Ask => "Ask",
            Overwrite::All => "Overwrite all",
            Overwrite::Newer => "Overwrite newer",
            Overwrite::Rename => "Rename",
        }
    }
}

pub(crate) fn finish(
    ctx: &mut Ctx<'_>,
    part: &Path,
    dest: &Path,
    stem: &OsStr,
    lift: bool,
) -> Result<(), Fail> {
    let mut inside = fs::read_dir(part)?;
    let (first, second) = (inside.next().transpose()?, inside.next().transpose()?);
    let (from, wanted) = match (first, second) {
        (None, _) => return Err(fail("There is nothing in it to unpack")),
        // A lone plain file holds no links, so it may always come out.
        (Some(one), None) if lift || one.file_type()?.is_file() => (one.path(), one.file_name()),
        _ => (part.to_owned(), stem.to_owned()),
    };
    place_with_policy(ctx, &from, dest, &wanted, ctx.overwrite)
}

fn place_with_policy(
    ctx: &mut Ctx<'_>,
    from: &Path,
    dest_dir: &Path,
    wanted: &OsStr,
    policy: Overwrite,
) -> Result<(), Fail> {
    let dir = from.symlink_metadata()?.is_dir();
    if policy == Overwrite::Rename {
        let mut to = dest_dir.join(name::free_in(dest_dir, wanted, dir));
        while let Err(e) = sys::rename_new(from, &to) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e.into());
            }
            to = dest_dir.join(name::free_in(dest_dir, wanted, dir));
        }
        ctx.step(Step::made(&to));
        ctx.report.made.push(to);
        return Ok(());
    }
    let to = dest_dir.join(wanted);
    match sys::rename_new(from, &to) {
        Ok(()) => {
            ctx.step(Step::made(&to));
            ctx.report.made.push(to);
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            resolve_clash(ctx, from, &to, dest_dir, wanted, policy)
        }
        Err(e) => Err(e.into()),
    }
}

fn resolve_clash(
    ctx: &mut Ctx<'_>,
    from: &Path,
    to: &Path,
    dest_dir: &Path,
    wanted: &OsStr,
    policy: Overwrite,
) -> Result<(), Fail> {
    let src_m = from.symlink_metadata()?;
    let dst_m = to.symlink_metadata()?;
    if src_m.is_dir() && dst_m.is_dir() {
        for child in fs::read_dir(from)? {
            let child = child?;
            place_with_policy(ctx, &child.path(), to, &child.file_name(), policy)?;
        }
        return Ok(());
    }
    // A file never takes the place of a folder, nor a folder of a file: both
    // stay, so nothing of the user's is lost.
    if src_m.is_dir() != dst_m.is_dir() {
        return place_with_policy(ctx, from, dest_dir, wanted, Overwrite::Rename);
    }
    match policy {
        Overwrite::All => replace_entry(ctx, from, to),
        Overwrite::Newer => {
            if src_m.mtime() > dst_m.mtime() {
                replace_entry(ctx, from, to)
            } else {
                Ok(())
            }
        }
        Overwrite::Ask => {
            let s = Side {
                path: from.to_path_buf(),
                size: src_m.len(),
                mtime: src_m.mtime(),
                dir: src_m.is_dir(),
            };
            let d = Side {
                path: to.to_path_buf(),
                size: dst_m.len(),
                mtime: dst_m.mtime(),
                dir: dst_m.is_dir(),
            };
            match ctx.clash(s, d)? {
                Clash::Replace => replace_entry(ctx, from, to),
                Clash::KeepBoth => {
                    place_with_policy(ctx, from, dest_dir, wanted, Overwrite::Rename)
                }
                Clash::Skip => Ok(()),
            }
        }
        Overwrite::Rename => unreachable!(),
    }
}

fn replace_entry(ctx: &mut Ctx<'_>, from: &Path, to: &Path) -> Result<(), Fail> {
    fs::rename(from, to)?;
    ctx.report.made.push(to.to_path_buf());
    Ok(())
}

/// Extract a single file from `archive` directly to `dest_file` (used for opening a file
/// inside an archive or computing its checksum).
pub fn extract_one_to(
    archive: &Path,
    entry_path: &Path,
    dest_file: &Path,
    password: Option<&str>,
) -> Result<(), String> {
    let dir = dest_file.parent().unwrap_or(Path::new("/tmp"));
    let stage = sys::part_path(dir, OsStr::new("one"));
    fs::create_dir_all(&stage).map_err(|e| words(&e))?;
    let mut only = HashSet::new();
    only.insert(entry_path.to_path_buf());
    let extra = crate::Extra {
        only: Some(only),
        password: password.map(str::to_owned),
        overwrite: Overwrite::All,
        ..crate::Extra::default()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    crate::start_with(
        crate::Env::from_system(),
        crate::Op::Extract {
            archive: archive.to_path_buf(),
            dest: stage.clone(),
        },
        extra,
        move |e| match e {
            crate::Event::Ask(_, reply) => {
                let _ = reply.send(Answer::Cancel);
            }
            crate::Event::Done(r) => {
                let _ = tx.send(r);
            }
            _ => {}
        },
    );
    let report = rx.recv().map_err(|_| "Worker stopped".to_owned())?;
    let res = copy_extracted(&stage, dir, entry_path, dest_file, report.cancelled);
    let _ = delete::tree(&stage);
    res
}

fn copy_extracted(
    stage: &Path,
    dir: &Path,
    entry_path: &Path,
    dest_file: &Path,
    cancelled: bool,
) -> Result<(), String> {
    if cancelled {
        return Err("Password needed or cancelled".into());
    }
    let candidate = find_extracted_file(stage, entry_path)
        .ok_or_else(|| "Entry not found inside archive".to_owned())?;
    let part = sys::part_path(dir, dest_file.file_name().unwrap_or_default());
    fs::copy(&candidate, &part).map_err(|e| words(&e))?;
    fs::rename(&part, dest_file).map_err(|e| words(&e))?;
    Ok(())
}

fn find_extracted_file(stage: &Path, entry: &Path) -> Option<PathBuf> {
    // Links are never followed: a link to "." would be walked without end.
    let is_file = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_file());
    let exact = stage.join(entry);
    if is_file(&exact) {
        return Some(exact);
    }
    let name = entry.file_name()?;
    let direct = stage.join(name);
    if is_file(&direct) {
        return Some(direct);
    }
    let mut stack = vec![stage.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                stack.push(e.path());
            } else if kind.is_file() && e.file_name() == name {
                return Some(e.path());
            }
        }
    }
    None
}
