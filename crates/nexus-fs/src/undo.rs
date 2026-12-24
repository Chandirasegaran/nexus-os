//! What a job did, so that it can be taken back. Undo never removes or moves
//! anything that was changed since, and never takes another thing's place.

use crate::job::{Ctx, Fail, Stop, fail};
use crate::trash::{self, Trashed};
use crate::{name, sys, transfer};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A thing that did not exist before.
    Made {
        path: PathBuf,
        stamp: Option<u64>,
    },
    /// Moved or renamed.
    Moved {
        from: PathBuf,
        to: PathBuf,
        stamp: Option<u64>,
    },
    Trashed(Trashed),
}

impl Step {
    pub(crate) fn made(path: &Path) -> Self {
        Step::Made {
            path: path.into(),
            stamp: sys::stamp(path).ok(),
        }
    }

    pub(crate) fn moved(from: &Path, to: &Path) -> Self {
        Step::Moved {
            from: from.into(),
            to: to.into(),
            stamp: sys::stamp(to).ok(),
        }
    }
}

/// The steps of one job. Undoing it gives the record that redoes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    pub steps: Vec<Step>,
}

impl Record {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

fn unchanged(path: &Path, stamp: Option<u64>) -> Result<(), Fail> {
    match (sys::stamp(path), stamp) {
        (Ok(now), Some(then)) if now == then => Ok(()),
        (Err(e), _) => Err(e.into()),
        _ => Err(fail("It was changed since, so it is left as it is")),
    }
}

pub(crate) fn undo(ctx: &mut Ctx<'_>, record: Record) -> Result<(), Stop> {
    ctx.never_replace();
    // Renames go back all at once, so that swapped names can swap again.
    let renames: Option<Vec<(PathBuf, OsString)>> = record
        .steps
        .iter()
        .map(|s| match s {
            Step::Moved { from, to, stamp }
                if from.parent() == to.parent() && unchanged(to, *stamp).is_ok() =>
            {
                Some((to.clone(), from.file_name()?.to_owned()))
            }
            _ => None,
        })
        .collect();
    if let Some(pairs) = renames {
        return rename(ctx, &pairs);
    }
    ctx.progress.files = record.steps.len() as u64;
    for step in record.steps.into_iter().rev() {
        let path = match &step {
            Step::Made { path, .. } => path.clone(),
            Step::Moved { to, .. } => to.clone(),
            Step::Trashed(t) => t.orig.clone(),
        };
        ctx.attempt(&path, |ctx| one(ctx, &step))?;
        ctx.progress.files_done += 1;
    }
    Ok(())
}

fn one(ctx: &mut Ctx<'_>, step: &Step) -> Result<(), Fail> {
    match step {
        Step::Made { path, stamp } => {
            unchanged(path, *stamp)?;
            match trash::one(ctx, path)? {
                Some(t) => ctx.step(Step::Trashed(t)),
                None => return Err(fail("This disk has no trash, so it stays")),
            }
        }
        Step::Trashed(item) => {
            if item.orig.symlink_metadata().is_ok() {
                return Err(fail("Something with this name is there now"));
            }
            if let Some(at) = trash::back(ctx, item)? {
                ctx.step(Step::made(&at));
                ctx.report.made.push(at);
            }
        }
        Step::Moved { from, to, stamp } => {
            unchanged(to, *stamp)?;
            let (Some(parent), Some(file_name)) = (from.parent(), from.file_name()) else {
                return Err(fail("It is not known where this was"));
            };
            fs::create_dir_all(parent)?;
            let merge = from.symlink_metadata().is_ok();
            if merge && !(from.is_dir() && to.is_dir() && !same(from, to)) {
                // The same file under two spellings of one name.
                if same(from, to) {
                    fs::rename(to, from)?;
                    ctx.step(Step::moved(to, from));
                    return Ok(());
                }
                return Err(fail("Something with this name is there now"));
            }
            let mark = ctx.report.record.steps.len();
            if let Some(at) = transfer::place(ctx, to, parent, file_name, true)? {
                ctx.report.record.steps.truncate(mark);
                ctx.step(Step::moved(to, &at));
                ctx.report.made.push(at);
            }
        }
    }
    Ok(())
}

fn same(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &Path| p.symlink_metadata().ok().map(|m| (m.dev(), m.ino()));
    id(a).is_some() && id(a) == id(b)
}

/// Rename one or many. Names may be swapped among themselves; nothing else is
/// ever overwritten.
pub(crate) fn rename(ctx: &mut Ctx<'_>, pairs: &[(PathBuf, OsString)]) -> Result<(), Stop> {
    let mut plan: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (path, new) in pairs {
        let checked = ctx.attempt(path, |_| {
            name::check(new).map_err(fail)?;
            path.symlink_metadata()?;
            let to = path.with_file_name(new);
            if plan.iter().any(|p| p.1 == to) {
                return Err(fail("Two things would get the same name"));
            }
            Ok(to)
        })?;
        if let Some(to) = checked
            && to != *path
        {
            plan.push((path.clone(), to));
        }
    }
    // Where a new name is another's old name, everything steps aside first.
    let swap = plan.iter().any(|(_, to)| plan.iter().any(|(f, _)| f == to));
    let mut aside = Vec::new();
    if swap {
        for (from, to) in &plan {
            let file_name = from.file_name().unwrap_or_default();
            let parent = from.parent().unwrap_or(Path::new("/"));
            let temp = parent.join(name::free_in(
                parent,
                &name::with_tail(file_name, " (renaming)", from.is_dir()),
                from.is_dir(),
            ));
            if ctx
                .attempt(from, |_| Ok(sys::rename_new(from, &temp)?))?
                .is_some()
            {
                aside.push((from.clone(), temp, to.clone()));
            }
        }
    } else {
        aside = plan
            .iter()
            .map(|(f, t)| (f.clone(), f.clone(), t.clone()))
            .collect();
    }
    ctx.progress.files = aside.len() as u64;
    for (from, now, to) in aside {
        let renamed = ctx.attempt(&from, |_| {
            match sys::rename_new(&now, &to) {
                // Only the case of the name changes, on a drive that does not
                // tell the two apart.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && same(&now, &to) => {
                    fs::rename(&now, &to)?;
                }
                r => r?,
            }
            Ok(())
        })?;
        if renamed.is_some() {
            ctx.step(Step::moved(&from, &to));
            ctx.report.made.push(to);
        } else if now != from {
            let _ = sys::rename_new(&now, &from);
        }
        ctx.progress.files_done += 1;
    }
    Ok(())
}
