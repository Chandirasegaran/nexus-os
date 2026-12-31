//! Making a point. The description is written last: a folder without one is
//! unfinished and worth nothing.

use crate::{
    BOOT_STORE, Error, Holds, ITEMS, KEEP, Manifest, Progress, Result, Root, at, boot, free,
    installed_version, plain_word, remove_tree, sync_disk,
    tree::{self, How, Kind, Record, Walk},
    write_atomic,
};
use rustix::fs::{CWD, RenameFlags};
use std::{fs, os::unix::fs::MetadataExt, path::Path};

/// Room that stays free besides what a point writes.
const SPARE: u64 = 200 << 20;
const BOOT_SPARE: u64 = 40 << 20;

/// The folders whose content is not part of the system: they stay as they are.
pub const LOCAL: &str = "usr/local";

/// What a point would write: to the system's disk and to `/boot`.
pub fn estimate(root: &Root, kernel: &str) -> Result<(u64, u64)> {
    let dpkg = root.join("var/lib/dpkg");
    let owned = tree::owned_in_usr(&dpkg)?;
    // What gets a copy of its own. With reflinks it costs nothing, but that is
    // only known once a point is made.
    let mut count = 0u64;
    let mut bytes = tree::file_bytes(&root.join("usr"), &mut |rel, m| {
        count += 1;
        !rel.starts_with(b"local/") && (m.mode() & 0o7000 != 0 || !owned.contains(rel))
    })?;
    for rel in ["etc", "var/lib/dpkg", "var/lib/nexusos"] {
        if root.join(rel).is_dir() {
            bytes += tree::file_bytes(&root.join(rel), &mut |_, _| {
                count += 1;
                true
            })?;
        }
    }
    let mut boot = 0;
    for file in boot::files(root, kernel)? {
        boot += at(&file, fs::metadata(&file))?.len();
    }
    // The list of files, and the folders: some hundred bytes for each file.
    Ok((bytes + count * 512, boot))
}

/// Whether there is room for a point beside `more` bytes to come.
pub fn room(root: &Root, kernel: &str, more: u64) -> Result<()> {
    let (bytes, boot) = estimate(root, kernel)?;
    let need = bytes.saturating_add(more).saturating_add(SPARE);
    let have = free(&root.join("var/lib/nexus"));
    if have < need {
        return Err(Error::NoSpace { need, free: have });
    }
    // An update may bring a kernel of its own, about as large as the kept one.
    let kernel_to_come = if more > 0 { boot } else { 0 };
    let boot = boot + kernel_to_come;
    let have = free(&root.join("boot"));
    let same = at(root.path(), fs::metadata(root.path()))?.dev()
        == at(root.path(), fs::metadata(root.join("boot")))?.dev();
    let need = boot + BOOT_SPARE + if same { need } else { 0 };
    if have < need {
        return Err(Error::NoSpace { need, free: have });
    }
    Ok(())
}

/// Try the two things the whole feature stands on, in the store.
fn probe(root: &Root) -> Result<bool> {
    let store = root.store();
    let dir = store.join("probe");
    remove_tree(&dir)?;
    at(&dir, fs::create_dir_all(dir.join("a")))?;
    at(&dir, fs::create_dir_all(dir.join("b")))?;
    rustix::fs::renameat_with(CWD, dir.join("a"), CWD, dir.join("b"), RenameFlags::EXCHANGE)
        .map_err(|_| Error::Layout("this file system cannot exchange two folders".into()))?;
    at(&dir, fs::write(dir.join("one"), b"x"))?;
    let one = at(&dir, fs::File::open(dir.join("one")))?;
    let two = at(&dir, fs::File::create(dir.join("two")))?;
    let reflink = rustix::fs::ioctl_ficlone(&two, &one).is_ok();
    remove_tree(&dir)?;
    Ok(reflink)
}

/// Make sure everything that is exchanged exists on the live side.
pub(crate) fn ensure_items(root: &Root) -> Result<()> {
    for (rel, _, folder) in ITEMS {
        let path = root.join(rel);
        if fs::symlink_metadata(&path).is_ok() {
            continue;
        }
        if folder {
            at(&path, fs::create_dir_all(&path))?;
        } else {
            if let Some(parent) = path.parent() {
                at(parent, fs::create_dir_all(parent))?;
            }
            at(&path, fs::File::create(&path))?;
        }
    }
    let local = root.join(LOCAL);
    if fs::symlink_metadata(&local).is_err() {
        at(&local, fs::create_dir(&local))?;
    }
    Ok(())
}

/// The title in the boot menu, while going back is offered.
pub(crate) fn write_title(root: &Root, m: &Manifest) -> Result<()> {
    // The title, then the kernel: a point may hold more than one.
    let title = format!(
        "Go back to NexusOS {} ({})\n{}\n",
        m.version,
        date(m.when),
        m.kernel
    );
    write_atomic(&root.boot_point(m.id).join("title"), title.as_bytes())
}

/// `29 December`, in UTC: the boot menu has no time zone.
pub fn date(when: u64) -> String {
    // Days since 1 March 0000 (Howard Hinnant's civil-from-days).
    let z = i64::try_from(when / 86_400).unwrap_or(0) + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = [
        "March", "April", "May", "June", "July", "August", "September", "October", "November",
        "December", "January", "February",
    ][usize::try_from(mp).unwrap_or(0).min(11)];
    format!("{day} {month}")
}

/// Records of one point: those of `tree`, and of the kernel files in `boot`.
pub(crate) fn save_list(root: &Root, m: &mut Manifest, list: &[Record]) -> Result<()> {
    let bytes = tree::encode(list);
    write_atomic(&root.point(m.id).join("files"), &bytes)?;
    m.list = Some(crc32fast::hash(&bytes));
    Ok(())
}

/// Record the point's kernel files, in its place on `/boot`.
pub(crate) fn scan_boot(root: &Root, id: u32, list: &mut Vec<Record>) -> Result<()> {
    tree::scan(&root.boot_point(id).join("boot"), "boot", list, &mut |_, _| {})
}

/// Make a point of the system as it is. `kernel` is the release that runs.
pub fn make(root: &Root, kernel: &str, when: u64, progress: Progress) -> Result<Manifest> {
    root.check_layout()?;
    if crate::flip::pending(root) || root.store().join(crate::flip::WENT).exists() {
        return Err(Error::Refused(
            "Going back is not finished. Restart first.".into(),
        ));
    }
    if !plain_word(kernel) {
        return Err(Error::Layout("the kernel has an odd name".into()));
    }
    root.make_store()?;
    root.drop_unfinished()?;
    if root.points().len() >= KEEP {
        return Err(Error::Full);
    }
    room(root, kernel, 0)?;
    let status = root.join("var/lib/dpkg/status");
    let version = installed_version(&at(&status, fs::read_to_string(&status))?)
        .filter(|v| plain_word(v))
        .ok_or_else(|| Error::Layout("NexusOS is not installed as a package".into()))?;
    ensure_items(root)?;
    let reflink = probe(root)?;

    let mut m = Manifest {
        format: 1,
        id: root.next_id(),
        version,
        kernel: kernel.to_owned(),
        when,
        holds: Holds::Before,
        forward: false,
        passed: false,
        list: None,
    };
    let dir = root.point(m.id);
    let done = fill(root, &mut m, &dir, reflink, progress);
    if done.is_err() {
        // What is left is dropped by the next try all the same.
        let _ = remove_tree(&dir);
        let _ = remove_tree(&root.boot_point(m.id));
    }
    done?;
    // Only now: a point without its description is never in the menu.
    write_title(root, &m)?;
    // A newer point ends going forward to what an older one came back from.
    for mut old in root.points() {
        if old.id != m.id && old.forward {
            old.forward = false;
            root.write_manifest(&old)?;
        }
    }
    Ok(m)
}

fn fill(
    root: &Root,
    m: &mut Manifest,
    dir: &Path,
    reflink: bool,
    progress: Progress,
) -> Result<()> {
    at(dir, fs::create_dir(dir))?;
    let tree_dir = dir.join("tree");
    at(&tree_dir, fs::create_dir(&tree_dir))?;
    let owned = tree::owned_in_usr(&root.join("var/lib/dpkg"))?;
    let mut total = 0;
    for (rel, ..) in ITEMS {
        total += tree::file_bytes(&root.join(rel), &mut |name, _| {
            rel != "usr" || !name.starts_with(b"local/")
        })?;
    }
    let mut list = Vec::new();
    for (rel, name, _) in ITEMS {
        let from = root.join(rel);
        let how = if rel == "usr" && !reflink {
            How::Link(&owned)
        } else {
            How::Copy
        };
        let empty: &[&[u8]] = if rel == "usr" { &[b"local"] } else { &[] };
        let mut walk = Walk::new(how, reflink, empty, total);
        walk.copy(&from, &tree_dir.join(name), name, &mut list, progress)?;
    }

    let boot_dir = root.boot_point(m.id).join("boot");
    at(&boot_dir, fs::create_dir_all(&boot_dir))?;
    for file in boot::files(root, &m.kernel)? {
        let to = boot_dir.join(file.file_name().unwrap_or_default());
        boot::copy(&file, &to)?;
    }
    scan_boot(root, m.id, &mut list)?;
    debug_assert!(root.join(BOOT_STORE).is_dir());
    debug_assert!(list.iter().any(|r| matches!(r.kind, Kind::File { .. })));
    save_list(root, m, &list)?;
    // Everything on the disk before the point says it is one.
    sync_disk(dir)?;
    sync_disk(&boot_dir)?;
    root.write_manifest(m)?;
    sync_disk(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_named() {
        assert_eq!(date(0), "1 January");
        assert_eq!(date(1_798_502_400), "29 December");
        assert_eq!(date(951_782_400), "29 February");
    }
}
