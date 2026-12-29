//! The kernel files, and what the first start after going back has to do.
//!
//! `/boot` is not exchanged: other systems' files and the boot menu are there.
//! A point keeps the kernel of the system it holds in `/boot/nexus-restore/N`.

use crate::{
    Error, Holds, ITEMS, Manifest, Result, Root, at, flip, free, make, plain_word, remove_tree,
    sync_disk, sync_dir, tree,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const PREFIXES: [&str; 4] = ["vmlinuz-", "initrd.img-", "System.map-", "config-"];

/// The files of one kernel in `/boot`. It must have a kernel and a start-up
/// file.
pub fn files(root: &Root, release: &str) -> Result<Vec<PathBuf>> {
    if !plain_word(release) {
        return Err(Error::Layout("the kernel has an odd name".into()));
    }
    let boot = root.join("boot");
    for needed in &PREFIXES[..2] {
        if !boot.join(format!("{needed}{release}")).is_file() {
            return Err(Error::Layout(format!("/boot/{needed}{release} is missing")));
        }
    }
    Ok(PREFIXES
        .iter()
        .map(|p| boot.join(format!("{p}{release}")))
        .filter(|p| p.is_file())
        .collect())
}

/// Copy a file whole or not at all, unchanged: the kernel stays signed.
pub(crate) fn copy(from: &Path, to: &Path) -> Result<()> {
    let tmp = to.with_extension("nexus-new");
    at(&tmp, (|| {
        let mut read = fs::File::open(from)?;
        let mut write = fs::File::create(&tmp)?;
        io::copy(&mut read, &mut write)?;
        write.set_permissions(read.metadata()?.permissions())?;
        write.sync_all()?;
        fs::rename(&tmp, to)
    })())?;
    sync_dir(to.parent().unwrap_or(Path::new(".")))
}

/// The releases that have a kernel file in `/boot`.
fn in_boot(root: &Root) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(root.join("boot"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            // Any of its files: a removal cut off half way is finished too.
            PREFIXES
                .iter()
                .find_map(|p| name.strip_prefix(p).map(str::to_owned))
        })
        .filter(|r| plain_word(r))
        .collect();
    all.sort();
    all.dedup();
    all
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settled {
    pub id: u32,
    pub back: bool,
    /// NexusOS as it runs now, and as it is in the point.
    pub now: String,
    pub left: String,
    /// The running kernel has no modules in this system: start again.
    pub restart: bool,
}

/// Put `/boot` right for the system that is live now, and record the point's
/// files. Run at the first start after going back or forward; run again if it
/// was cut off. `done` ends it.
pub fn settle(root: &Root, running: &str, step: flip::Step) -> Result<Option<Settled>> {
    let store = root.store();
    let Ok(went) = fs::read_to_string(store.join(flip::WENT)) else {
        return Ok(None);
    };
    let mut words = went.split_whitespace();
    let (Some(way), Some(id)) = (words.next(), words.next().and_then(crate::parse_id)) else {
        return Err(Error::Io("the note of going back is broken".into()));
    };
    let booted = words.next() == Some("booted");
    let mut m = root.manifest(id)?;
    if !booted {
        kernels(root, &m, step)?;
        step()?;
        at(
            &store,
            fs::write(store.join("went.new"), format!("{way} {id} booted\n")),
        )?;
        at(&store, fs::rename(store.join("went.new"), store.join(flip::WENT)))?;
        sync_disk(&store)?;
    }
    step()?;
    remove_tree(&root.boot_point(id).join("boot.old"))?;
    if m.list.is_none() {
        let mut list = Vec::new();
        for (_, name, _) in ITEMS {
            let path = root.point(id).join("tree").join(name);
            tree::scan(&path, name, &mut list, &mut |_, _| {})?;
        }
        make::scan_boot(root, id, &mut list)?;
        make::save_list(root, &mut m, &list)?;
        root.write_manifest(&m)?;
    }
    if m.holds == Holds::Before {
        make::write_title(root, &m)?;
    }
    let status = root.join("var/lib/dpkg/status");
    let now = crate::installed_version(&at(&status, fs::read_to_string(&status))?)
        .unwrap_or_default();
    let usr = flip::releases(&root.join("usr"));
    Ok(Some(Settled {
        id,
        back: way == "back",
        now,
        left: m.version,
        restart: !usr.iter().any(|r| r == running),
    }))
}

/// Forget the note: `settle` will not be run again.
pub fn done(root: &Root) -> Result<()> {
    let path = root.store().join(flip::WENT);
    at(&path, fs::remove_file(&path))?;
    sync_disk(&root.store())
}

/// Exchange the kernel files: the point's go into `/boot`, and those of the
/// system that was left go into the point, where they are out of the menu.
fn kernels(root: &Root, m: &Manifest, step: flip::Step) -> Result<()> {
    let point = root.boot_point(m.id);
    let (kept, next, old) = (
        point.join("boot"),
        point.join("boot.next"),
        point.join("boot.old"),
    );
    // Exchanged already, and cut off before the note said so.
    if old.exists() && !next.exists() {
        return Ok(());
    }
    let boot = root.join("boot");
    let live = flip::releases(&root.join("usr"));
    let theirs = flip::releases(&root.point(m.id).join("tree/usr"));
    // Kernels that belong to the system that was left, and not to this one.
    let leaving: Vec<String> = in_boot(root)
        .into_iter()
        .filter(|r| !live.contains(r) && theirs.contains(r))
        .collect();
    if !next.exists() {
        // Taken from /boot before anything there is written over.
        let tmp = point.join("boot.tmp");
        remove_tree(&tmp)?;
        at(&tmp, fs::create_dir_all(&tmp))?;
        // All that is removed or written over below.
        let mut wanted = std::collections::BTreeSet::new();
        for r in &leaving {
            wanted.extend(PREFIXES.iter().map(|p| boot.join(format!("{p}{r}"))));
        }
        wanted.extend(files(root, &m.kernel)?);
        for e in at(&kept, fs::read_dir(&kept))? {
            wanted.insert(boot.join(at(&kept, e)?.file_name()));
        }
        wanted.retain(|p| p.is_file());
        let need: u64 = wanted
            .iter()
            .filter_map(|p| p.metadata().ok())
            .map(|p| p.len())
            .sum();
        let have = free(&point);
        if have < need + (10 << 20) {
            return Err(Error::NoSpace { need, free: have });
        }
        for file in &wanted {
            copy(file, &tmp.join(file.file_name().unwrap_or_default()))?;
        }
        at(&tmp, fs::rename(&tmp, &next))?;
        sync_disk(&point)?;
    }
    step()?;
    // Cut off between the two renames at the end: all is in /boot already.
    let entries = match fs::read_dir(&kept) {
        Ok(entries) => Some(entries),
        Err(_) if old.exists() => None,
        Err(e) => return at(&kept, Err(e)),
    };
    for e in entries.into_iter().flatten() {
        let e = at(&kept, e)?;
        copy(&e.path(), &boot.join(e.file_name()))?;
        step()?;
    }
    for r in &leaving {
        for p in PREFIXES {
            let file = boot.join(format!("{p}{r}"));
            match fs::remove_file(&file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return at(&file, Err(e)),
                _ => {}
            }
            step()?;
        }
    }
    sync_dir(&boot)?;
    if kept.exists() {
        at(&kept, fs::rename(&kept, &old))?;
        step()?;
    }
    at(&next, fs::rename(&next, &kept))?;
    step()?;
    sync_dir(&point)
}
