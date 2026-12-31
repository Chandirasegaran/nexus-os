//! Going back and going forward: exchange the live system with the one a point
//! holds. Run from the start-up file, before the system is in use.
//!
//! Every exchange is one `renameat2(RENAME_EXCHANGE)`: atomic, so a folder is
//! never missing and never half. The plan, with the inode each path will have
//! afterwards, is on the disk before the first exchange. A start that finds a
//! plan finishes it, whatever was chosen in the boot menu: after a power cut at
//! any point the computer ends with the complete old or the complete new system.

use crate::{
    Error, Holds, ITEMS, Manifest, Progress, Result, Root, at, installed_version, keep, make,
    plain_word, remove_tree, sync_dir, sync_disk,
    tree::{self, How, Record, Walk},
    write_atomic,
};
use rustix::fs::{CWD, RenameFlags};
use serde::{Deserialize, Serialize};
use std::{fs, os::unix::fs::MetadataExt, path::PathBuf};

/// Names in the store.
pub const PLAN: &str = "plan.json";
pub const REQUEST: &str = "request";
pub const WENT: &str = "went";
pub const FAILED: &str = "failed";

/// Called between any two changes on the disk. The tests stop there, as a power
/// cut would.
pub type Step<'a> = &'a mut dyn FnMut() -> Result<()>;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Exchange {
    /// Both below the root.
    live: String,
    stored: PathBuf,
    /// The inode that is at `live` once the exchange is done.
    after: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Plan {
    id: u32,
    back: bool,
    /// The kernel of the system that is put away.
    kernel: String,
    exchanges: Vec<Exchange>,
    next: usize,
    exchanged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing was asked for, or it is done already.
    Nothing,
    Back,
    Forward,
}

pub fn pending(root: &Root) -> bool {
    root.store().join(PLAN).exists()
}

/// Ask for it to happen at the next start.
pub fn request(root: &Root, id: u32, back: bool) -> Result<()> {
    check(root, id, back)?;
    let word = if back { "back" } else { "forward" };
    write_atomic(
        &root.store().join(REQUEST),
        format!("{word} {id}\n").as_bytes(),
    )
}

pub fn cancel(root: &Root) {
    // Best-effort: at worst the person is taken back as they asked a moment ago.
    let _ = fs::remove_file(root.store().join(REQUEST));
}

fn requested(root: &Root) -> Option<(u32, bool)> {
    let text = fs::read_to_string(root.store().join(REQUEST)).ok()?;
    let (word, id) = text.trim_end().split_once(' ')?;
    let back = match word {
        "back" => true,
        "forward" => false,
        _ => return None,
    };
    Some((crate::parse_id(id)?, back))
}

/// Whether this way is open. `Ok(None)`: it has been done.
fn check(root: &Root, id: u32, back: bool) -> Result<Option<Manifest>> {
    let m = root.manifest(id)?;
    let open = if back {
        if m.holds == Holds::After {
            return Ok(None);
        }
        root.offered_back().iter().any(|o| o.id == id)
    } else {
        if m.holds == Holds::Before {
            return Ok(None);
        }
        m.forward
    };
    if open {
        Ok(Some(m))
    } else {
        Err(Error::Refused(
            "A newer restore point has taken this one's place.".into(),
        ))
    }
}

/// The list of a point, checked against its description.
fn list(root: &Root, m: &Manifest) -> Result<Vec<Record>> {
    let unusable = |why: &str| Error::Unusable(why.into());
    let want = m.list.ok_or_else(|| unusable("its files were never recorded"))?;
    let bytes = fs::read(root.point(m.id).join("files"))
        .map_err(|_| unusable("its list of files is missing"))?;
    if crc32fast::hash(&bytes) != want {
        return Err(unusable("its list of files is broken"));
    }
    tree::decode(&bytes).ok_or_else(|| unusable("its list of files is broken"))
}

/// See that everything in the point is as it was recorded.
pub fn verify(root: &Root, id: u32, progress: Progress) -> Result<()> {
    let m = root.manifest(id)?;
    let (boot, system): (Vec<Record>, Vec<Record>) = list(root, &m)?
        .into_iter()
        .partition(|r| r.path == b"boot" || r.path.starts_with(b"boot/"));
    let items: Vec<&str> = ITEMS.iter().map(|i| i.1).collect();
    let tree = root.point(id).join("tree");
    let mut bad = tree::verify(&tree, &system, &items, progress)?;
    bad.extend(tree::verify(
        &root.boot_point(id),
        &boot,
        &["boot"],
        &mut |_, _| {},
    )?);
    match bad.first() {
        None => Ok(()),
        Some(first) => Err(Error::Unusable(format!(
            "{first}{}",
            match bad.len() {
                1 => String::new(),
                n => format!(", and {} more", n - 1),
            }
        ))),
    }
}

/// The kernel releases that have their modules below `usr`.
pub(crate) fn releases(usr: &std::path::Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(usr.join("lib/modules"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| plain_word(n) && !usr.join("lib/modules").join(n).join(BORROWED).exists())
        .collect();
    all.sort_by_key(|r| natural(r));
    all
}

/// Marks modules that are only lent to a system.
const BORROWED: &str = "nexus-borrowed";

/// The running kernel may be one the system that is now live never had: started
/// from the normal entry after going back. Without its modules `/boot/efi`
/// does not mount and the start ends in an emergency shell. So they are lent
/// from the system that was put away, until the computer has started again
/// with a kernel of its own (`return_modules`).
pub fn lend_modules(root: &Root, running: &str) -> Result<bool> {
    let Ok(went) = fs::read_to_string(root.store().join(WENT)) else {
        return Ok(false);
    };
    let Some(id) = went.split_whitespace().nth(1).and_then(crate::parse_id) else {
        return Ok(false);
    };
    if !plain_word(running) {
        return Ok(false);
    }
    let dir = root.join("usr/lib/modules");
    let (from, to) = (
        root.point(id).join("tree/usr/lib/modules").join(running),
        dir.join(running),
    );
    if to.exists() || !from.is_dir() {
        return Ok(false);
    }
    at(&dir, fs::create_dir_all(&dir))?;
    let tmp = dir.join(".nexus-borrow");
    remove_tree(&tmp)?;
    // Hard links: no room taken, and nothing writes into modules in place.
    let mut all = std::collections::HashSet::new();
    tree::scan_paths(&from, &mut all)?;
    Walk::new(How::Link(&all), false, &[], 0).copy(&from, &tmp, "modules", &mut Vec::new(), &mut |_, _| {})?;
    let mark = tmp.join(BORROWED);
    at(&mark, fs::write(&mark, b""))?;
    sync_disk(&tmp)?;
    at(&to, fs::rename(&tmp, &to))?;
    sync_dir(&dir)?;
    Ok(true)
}

/// Take lent modules away again, except those of the kernel that runs.
pub fn return_modules(root: &Root, running: &str) -> Result<()> {
    let dir = root.join("usr/lib/modules");
    for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let lent = e.path().join(BORROWED).exists() && e.file_name() != running;
        if lent || e.file_name() == ".nexus-borrow" {
            remove_tree(&e.path())?;
        }
    }
    Ok(())
}

/// `6.12.9` before `6.12.43`.
fn natural(release: &str) -> Vec<(u64, String)> {
    release
        .split(['.', '-', '+', '~', '_'])
        .map(|p| (p.parse().unwrap_or(0), p.to_owned()))
        .collect()
}

fn ino(path: &std::path::Path) -> Result<u64> {
    Ok(at(path, fs::symlink_metadata(path))?.ino())
}

fn save(root: &Root, plan: &Plan) -> Result<()> {
    let bytes = serde_json::to_vec(plan).map_err(|e| Error::Io(e.to_string()))?;
    write_atomic(&root.store().join(PLAN), &bytes)
}

/// What the start-up file runs. `asked` is the point the boot menu's entry
/// names; a request from Settings counts before it.
pub fn boot(
    root: &Root,
    asked: Option<u32>,
    progress: Progress,
    step: Step,
) -> Result<Outcome> {
    if pending(root) {
        let bytes = at(&root.store(), fs::read(root.store().join(PLAN)))?;
        let plan: Plan = serde_json::from_slice(&bytes)
            .map_err(|_| Error::Io("the plan for going back is broken".into()))?;
        return run(root, plan, progress, step);
    }
    let Some((id, back)) = requested(root).or(asked.map(|id| (id, true))) else {
        return Ok(Outcome::Nothing);
    };
    let plan = prepare(root, id, back, progress, step);
    if let Err(e) = &plan {
        // Said once. Nothing has changed.
        let _ = write_atomic(&root.store().join(FAILED), e.to_string().as_bytes());
    }
    let plan = match plan {
        Ok(Some(plan)) => plan,
        other => {
            cancel(root);
            return other.map(|_| Outcome::Nothing);
        }
    };
    save(root, &plan)?;
    step()?;
    cancel(root);
    run(root, plan, progress, step)
}

/// Everything that can fail, before the first change to the system.
fn prepare(
    root: &Root,
    id: u32,
    back: bool,
    progress: Progress,
    step: Step,
) -> Result<Option<Plan>> {
    if check(root, id, back)?.is_none() {
        return Ok(None);
    }
    root.check_layout()?;
    verify(root, id, progress)?;
    step()?;
    make::ensure_items(root)?;
    let point = root.point(id);
    let tree = point.join("tree");
    let kernel = releases(&root.join("usr"))
        .into_iter()
        .rfind(|r| root.join("boot").join(format!("vmlinuz-{r}")).exists())
        .ok_or_else(|| Error::Refused("No kernel of this system was found.".into()))?;

    // The old /etc with what must stay, beside the point's untouched copy.
    let staging = point.join("etc-next");
    remove_tree(&staging)?;
    let mut walk = Walk::new(How::Copy, false, &[], 0);
    walk.copy(&tree.join("etc"), &staging, "etc", &mut Vec::new(), &mut |_, _| {})?;
    keep::overlay(&root.join("etc"), &staging)?;
    sync_disk(&staging)?;
    step()?;

    let dev = at(root.path(), fs::metadata(root.path()))?.dev();
    let mut exchanges = Vec::new();
    // /usr/local first: it goes into the old /usr, which then takes its place.
    let local = (make::LOCAL.to_owned(), tree.join("usr/local"));
    let items = ITEMS.iter().map(|(rel, name, _)| {
        let stored = if *rel == "etc" {
            staging.clone()
        } else {
            tree.join(name)
        };
        ((*rel).to_owned(), stored)
    });
    for (live, stored) in std::iter::once(local).chain(items) {
        let there = at(&stored, fs::symlink_metadata(&stored))?;
        let here = at(&root.join(&live), fs::symlink_metadata(root.join(&live)))?;
        if there.dev() != dev || here.dev() != dev {
            return Err(Error::Layout(format!("/{live} is on another disk or volume")));
        }
        exchanges.push(Exchange {
            after: there.ino(),
            live,
            stored,
        });
    }
    Ok(Some(Plan {
        id,
        back,
        kernel,
        exchanges,
        next: 0,
        exchanged: false,
    }))
}

fn run(root: &Root, mut plan: Plan, progress: Progress, step: Step) -> Result<Outcome> {
    while let Some(e) = plan.exchanges.get(plan.next) {
        let live = root.join(&e.live);
        // Done already, if a cut came before it could be written down.
        if ino(&live)? != e.after {
            at(
                &live,
                rustix::fs::renameat_with(CWD, &e.stored, CWD, &live, RenameFlags::EXCHANGE),
            )?;
        }
        step()?;
        sync_disk(root.path())?;
        plan.next += 1;
        save(root, &plan)?;
        step()?;
        progress(
            u32::try_from(plan.next * 100 / plan.exchanges.len()).unwrap_or(100),
            "exchange",
        );
    }
    if !plan.exchanged {
        plan.exchanged = true;
        save(root, &plan)?;
    }
    step()?;
    finish(root, &plan, step)?;
    Ok(if plan.back {
        Outcome::Back
    } else {
        Outcome::Forward
    })
}

/// The point now holds the system that was live. Each part can be done again.
fn finish(root: &Root, plan: &Plan, step: Step) -> Result<()> {
    let point = root.point(plan.id);
    let (tree, next) = (point.join("tree"), point.join("etc-next"));
    // The live /etc of before takes the old copy's place. The old copy is ours
    // and holds nothing that is not in the live /etc now.
    if next.exists() {
        remove_tree(&tree.join("etc"))?;
        step()?;
        at(&next, fs::rename(&next, tree.join("etc")))?;
        step()?;
    }
    let status = tree.join("dpkg/status");
    let version = installed_version(&at(&status, fs::read_to_string(&status))?)
        .filter(|v| plain_word(v))
        .unwrap_or_else(|| "0".into());
    // Written from the plan, so that doing it twice gives the same.
    let holds = if plan.back { Holds::After } else { Holds::Before };
    let mut m = root.manifest(plan.id)?;
    if m.holds != holds {
        m.holds = holds;
        m.version = version;
        m.kernel = plan.kernel.clone();
        m.forward = plan.back;
        // Recorded at the next start (`boot::settle`).
        m.list = None;
        root.write_manifest(&m)?;
    }
    step()?;
    // Newer points are passed on the way back, and come back on the way forward.
    for mut other in root.points() {
        let passed = if plan.back {
            other.passed || other.holds == Holds::Before
        } else {
            false
        };
        if other.id > plan.id && other.passed != passed {
            other.passed = passed;
            root.write_manifest(&other)?;
        }
    }
    step()?;
    // `/boot` of its own is not mounted here: `settle` does this again.
    root.sync_titles()?;
    let way = if plan.back { "back" } else { "forward" };
    write_atomic(
        &root.store().join(WENT),
        format!("{way} {}\n", plan.id).as_bytes(),
    )?;
    step()?;
    sync_disk(root.path())?;
    let file = root.store().join(PLAN);
    at(&file, fs::remove_file(&file))?;
    sync_disk(root.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_kernels_sort_later() {
        assert!(natural("6.12.9+deb13-amd64") < natural("6.12.43+deb13-amd64"));
        assert!(natural("6.12.43+deb13-amd64") < natural("6.16.3+deb13-amd64"));
    }
}
