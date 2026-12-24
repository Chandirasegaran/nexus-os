//! Changing an archive: add, delete, rename, new folder, replace, comment.
//! The new archive is written beside the old one, synced, and renamed over it;
//! a failed or stopped change leaves the old one as it was.

use super::formats::{self, Format, Holds, Packed};
use super::list::unpacked;
use super::pack::{self, PackOptions, Packer};
use super::repair;
use super::safety::{inside, to_zip_time, zip_error};
use super::unpack;
use crate::job::{Answer, Ctx, Fail, Question, Stop, fail};
use crate::{delete, sys};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufReader};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const UNSAFE_NAME: &str =
    "It holds a name that points outside; unpack it and make a new archive instead";
const TAKEN: &str = "There is already something with that name";
const GONE: &str = "That is no longer in the archive";

/// Mutation inside an existing writable archive.
#[derive(Debug, Clone)]
pub enum EditOp {
    Add {
        sources: Vec<PathBuf>,
        target_dir: PathBuf,
    },
    Delete {
        entries: Vec<PathBuf>,
    },
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    NewFolder {
        path: PathBuf,
    },
    Replace {
        entry: PathBuf,
        file: PathBuf,
    },
    SetComment(String),
}

pub(crate) fn modify_job(ctx: &mut Ctx<'_>, archive: &Path, edit: &EditOp) -> Result<(), Stop> {
    ctx.attempt(archive, |ctx| modify_inner(ctx, archive, edit))?;
    Ok(())
}

/// Apply `edit` to `archive` synchronously without UI prompts (for direct callers/tests).
pub fn modify(
    archive: &Path,
    password: Option<&str>,
    edit: EditOp,
    stop: &AtomicBool,
) -> Result<(), String> {
    let extra = crate::Extra {
        password: password.map(str::to_owned),
        ..crate::Extra::default()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let ctl = crate::start_with(
        crate::Env::from_system(),
        crate::Op::ModifyArchive {
            archive: archive.to_path_buf(),
            edit,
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
    if stop.load(std::sync::atomic::Ordering::Relaxed) {
        ctl.cancel();
    }
    let report = rx.recv().map_err(|_| "Worker stopped".to_owned())?;
    if let Some((_, why)) = report.errors.first() {
        Err(why.clone())
    } else if report.cancelled {
        Err("Cancelled or password required".into())
    } else {
        Ok(())
    }
}

fn modify_inner(ctx: &mut Ctx<'_>, archive: &Path, edit: &EditOp) -> Result<(), Fail> {
    // A link to an archive: change the file and keep the link.
    let archive = &fs::canonicalize(archive)?;
    let fname = archive.file_name().unwrap_or_default();
    let (kind, _) = formats::kind(fname).ok_or_else(|| fail("Unsupported archive format"))?;
    if !formats::is_writable(fname) || formats::collect_volumes(archive).len() > 1 {
        return Err(fail("This archive can only be read"));
    }
    check_names(edit)?;
    if let EditOp::SetComment(comment) = edit {
        if kind != Holds::Zip {
            return Err(fail("Comments are only saved inside zip archives"));
        }
        repair::write_zip_comment(archive, comment).map_err(fail)?;
    } else {
        beside(archive, |part| match kind {
            Holds::Zip => modify_zip(ctx, archive, part, edit),
            Holds::Tar(how) => modify_tar(ctx, archive, how, part, edit),
            Holds::SevenZ => modify_seven(ctx, archive, part, edit),
            _ => Err(fail("This archive can only be read")),
        })?;
    }
    ctx.report.made.push(archive.to_path_buf());
    Ok(())
}

/// Every name the change brings must stay inside the archive.
fn check_names(edit: &EditOp) -> Result<(), Fail> {
    let safe = |p: &Path| {
        inside(p.as_os_str().as_bytes()).is_some_and(|i| i == p && !i.as_os_str().is_empty())
    };
    let good = match edit {
        EditOp::Rename { from, to } => safe(to) && !to.starts_with(from),
        EditOp::NewFolder { path } => safe(path),
        EditOp::Replace { entry, .. } => safe(entry),
        EditOp::Add { target_dir, .. } => target_dir.as_os_str().is_empty() || safe(target_dir),
        EditOp::Delete { .. } | EditOp::SetComment(_) => true,
    };
    if good {
        Ok(())
    } else {
        Err(fail("That name cannot be used"))
    }
}

/// Let `write` make a hidden file beside `archive`; take its place only when
/// all of it worked and is on the disk.
fn beside(archive: &Path, write: impl FnOnce(&Path) -> Result<(), Fail>) -> Result<(), Fail> {
    let dir = archive.parent().unwrap_or(Path::new("."));
    let part = sys::part_path(dir, archive.file_name().unwrap_or_default());
    let res = write(&part).and_then(|()| {
        let file = File::open(&part)?;
        file.set_permissions(fs::metadata(archive)?.permissions())?;
        file.sync_all()?;
        fs::rename(&part, archive)?;
        File::open(dir)?.sync_all()?;
        Ok(())
    });
    if res.is_err() {
        // Nothing may be there yet; the old archive is untouched either way.
        let _ = fs::remove_file(&part);
    }
    res
}

fn rewrite_path(path: &Path, edit: &EditOp) -> Option<PathBuf> {
    match edit {
        EditOp::Delete { entries } => {
            (!entries.iter().any(|e| path.starts_with(e))).then(|| path.to_path_buf())
        }
        EditOp::Rename { from, to } => Some(match path.strip_prefix(from) {
            Ok(rest) if rest.as_os_str().is_empty() => to.clone(),
            Ok(rest) => to.join(rest),
            Err(_) => path.to_path_buf(),
        }),
        EditOp::Replace { entry, .. } if path == entry => None,
        _ => Some(path.to_path_buf()),
    }
}

/// Refuse a change that names nothing, or a name that is taken.
fn check_against(old: &[(PathBuf, bool)], edit: &EditOp) -> Result<(), Fail> {
    let has = |p: &Path| old.iter().any(|(o, _)| o.starts_with(p));
    match edit {
        EditOp::Delete { entries } if !entries.iter().all(|e| has(e)) => Err(fail(GONE)),
        EditOp::Rename { from, .. } if !has(from) => Err(fail(GONE)),
        EditOp::Rename { to, .. } if has(to) => Err(fail(TAKEN)),
        EditOp::NewFolder { path } if has(path) => Err(fail(TAKEN)),
        EditOp::Replace { entry, .. } if !has(entry) => Err(fail(GONE)),
        _ => Ok(()),
    }
}

/// One thing the change puts into the archive.
struct Incoming {
    from: PathBuf,
    name: PathBuf,
    meta: fs::Metadata,
}

fn incoming(ctx: &mut Ctx<'_>, edit: &EditOp, skip: &Path) -> Result<Vec<Incoming>, Fail> {
    let mut new = Vec::new();
    match edit {
        EditOp::Add {
            sources,
            target_dir,
        } => {
            for s in sources {
                let base = s.parent().unwrap_or(Path::new("/"));
                let mut all = Vec::new();
                pack::gather(ctx, s, base, skip, &mut all)?;
                new.extend(all.into_iter().map(|(from, rel, meta)| Incoming {
                    from,
                    name: target_dir.join(rel),
                    meta,
                }));
            }
        }
        EditOp::Replace { entry, file } => new.push(Incoming {
            from: file.clone(),
            name: entry.clone(),
            meta: fs::metadata(file)?,
        }),
        _ => {}
    }
    if new
        .iter()
        .any(|n| !(n.meta.is_dir() || n.meta.is_file() || n.meta.is_symlink()))
    {
        return Err(fail("Pipes and devices cannot be added"));
    }
    Ok(new)
}

/// Whether the old entry at `name` stays. New files take the place of old
/// ones; folders merge; a file and a folder of one name are refused.
fn stays(name: &Path, dir: bool, new: &[Incoming]) -> Result<bool, Fail> {
    match new.iter().find(|n| n.name == name) {
        None => Ok(true),
        Some(n) if n.meta.is_dir() == dir => Ok(false),
        Some(_) => Err(fail(TAKEN)),
    }
}

/// The password new entries are locked with, checked against an old one.
fn zip_password(
    ctx: &mut Ctx<'_>,
    archive: &Path,
    old: &mut zip::ZipArchive<BufReader<File>>,
) -> Result<Option<String>, Fail> {
    let mut locked = None;
    for i in 0..old.len() {
        if old.by_index_raw(i).map_err(zip_error)?.encrypted() {
            locked = Some(i);
            break;
        }
    }
    let Some(i) = locked else { return Ok(None) };
    let mut given = ctx.password.clone();
    let mut wrong = false;
    loop {
        if let Some(p) = given.take() {
            match old.by_index_decrypt(i, p.as_bytes()) {
                Ok(_) => return Ok(Some(p)),
                Err(zip::result::ZipError::InvalidPassword) => wrong = true,
                Err(e) => return Err(zip_error(e)),
            }
        }
        let question = Question::Password {
            archive: archive.to_path_buf(),
            wrong,
        };
        let Answer::Password(p) = ctx.ask(question)? else {
            ctx.ctl.cancel();
            return Err(Fail::Stop);
        };
        given = Some(p);
    }
}

/// Unchanged entries are copied byte for byte, still packed and still locked.
fn modify_zip(ctx: &mut Ctx<'_>, archive: &Path, part: &Path, edit: &EditOp) -> Result<(), Fail> {
    let mut old = zip::ZipArchive::new(BufReader::new(File::open(archive)?)).map_err(zip_error)?;
    let mut names = Vec::with_capacity(old.len());
    for i in 0..old.len() {
        let f = old.by_index_raw(i).map_err(zip_error)?;
        let name = inside(&super::safety::zip_name(&f)).ok_or_else(|| fail(UNSAFE_NAME))?;
        names.push((name, f.is_dir()));
    }
    check_against(&names, edit)?;
    let new = incoming(ctx, edit, archive)?;
    let password = if new.is_empty() {
        None
    } else {
        zip_password(ctx, archive, &mut old)?
    };
    let mut writer = zip::ZipWriter::new(File::create_new(part)?);
    writer
        .set_raw_comment(old.comment().into())
        .map_err(zip_error)?;
    for (i, (name, dir)) in names.iter().enumerate() {
        ctx.point()?;
        let Some(next) = rewrite_path(name, edit) else {
            continue;
        };
        if !stays(&next, *dir, &new)? {
            continue;
        }
        let f = old.by_index_raw(i).map_err(zip_error)?;
        if next == *name {
            writer.raw_copy_file(f).map_err(zip_error)?;
        } else {
            let mut text = next.to_string_lossy().into_owned();
            if *dir {
                text.push('/');
            }
            writer.raw_copy_file_rename(f, text).map_err(zip_error)?;
        }
    }
    if let EditOp::NewFolder { path } = edit {
        let opts = zip::write::SimpleFileOptions::default().unix_permissions(0o755);
        writer
            .add_directory(path.to_string_lossy(), opts)
            .map_err(zip_error)?;
    }
    ctx.progress.bytes_done = 0;
    ctx.progress.bytes = new
        .iter()
        .filter(|n| n.meta.is_file())
        .map(|n| n.meta.len())
        .sum();
    let kept: HashSet<PathBuf> = names.into_iter().filter(|n| n.1).map(|n| n.0).collect();
    for n in new
        .iter()
        .filter(|n| !(n.meta.is_dir() && kept.contains(&n.name)))
    {
        ctx.point()?;
        add_zip(ctx, &mut writer, n, password.as_deref())?;
    }
    writer.finish().map_err(zip_error)?;
    Ok(())
}

fn add_zip(
    ctx: &mut Ctx<'_>,
    writer: &mut zip::ZipWriter<File>,
    n: &Incoming,
    password: Option<&str>,
) -> Result<(), Fail> {
    let mut opts = zip::write::SimpleFileOptions::default()
        .unix_permissions(n.meta.permissions().mode() & 0o777)
        .large_file(n.meta.len() >= u64::from(u32::MAX) - 1024);
    if let Some(dt) = to_zip_time(n.meta.mtime()) {
        opts = opts.last_modified_time(dt);
    }
    let name = n.name.to_string_lossy().into_owned();
    if n.meta.is_dir() {
        writer.add_directory(name, opts).map_err(zip_error)?;
    } else if n.meta.is_symlink() {
        let target = fs::read_link(&n.from)?;
        writer
            .add_symlink(name, target.to_string_lossy(), opts)
            .map_err(zip_error)?;
    } else {
        if let Some(p) = password {
            opts = opts.with_aes_encryption(zip::AesMode::Aes256, p);
        }
        writer.start_file(name, opts).map_err(zip_error)?;
        let mut feed = pack::Feed {
            from: File::open(&n.from)?,
            left: n.meta.len(),
            ctx,
        };
        let copied = io::copy(&mut feed, writer);
        // A stopped job shows as stopped, not as a broken copy.
        feed.ctx.point()?;
        copied?;
    }
    Ok(())
}

fn tar_names(archive: &Path, how: Option<Packed>) -> Result<Vec<(PathBuf, bool)>, Fail> {
    let mut tar = tar::Archive::new(unpacked(File::open(archive)?, how)?);
    let mut names = Vec::new();
    for entry in tar.entries()? {
        let entry = entry?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() {
            continue;
        }
        let name = inside(&entry.path_bytes()).ok_or_else(|| fail(UNSAFE_NAME))?;
        if !name.as_os_str().is_empty() {
            names.push((name, kind.is_dir()));
        }
    }
    Ok(names)
}

fn tar_writer(how: Option<Packed>, part: &Path) -> Result<Packer, Fail> {
    let out = File::create_new(part)?;
    let format = match how {
        None => return Ok(Packer::plain_tar(out)),
        Some(Packed::Gz) => Format::TarGz,
        Some(Packed::Xz) => Format::TarXz,
        Some(Packed::Zst) => Format::TarZst,
        Some(Packed::Bz2) => return Err(fail("This archive can only be read")),
    };
    Packer::new(format, out, part, None, &PackOptions::default())
}

/// Entries go across one by one, so links, rights and times stay.
fn modify_tar(
    ctx: &mut Ctx<'_>,
    archive: &Path,
    how: Option<Packed>,
    part: &Path,
    edit: &EditOp,
) -> Result<(), Fail> {
    let names = tar_names(archive, how)?;
    check_against(&names, edit)?;
    let new = incoming(ctx, edit, archive)?;
    let mut packer = tar_writer(how, part)?;
    let mut old = tar::Archive::new(unpacked(File::open(archive)?, how)?);
    for entry in old.entries()? {
        ctx.point()?;
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() {
            continue;
        }
        let name = inside(&entry.path_bytes()).ok_or_else(|| fail(UNSAFE_NAME))?;
        if name.as_os_str().is_empty() {
            continue;
        }
        let Some(next) = rewrite_path(&name, edit) else {
            continue;
        };
        if !stays(&next, kind.is_dir(), &new)? {
            continue;
        }
        let mut link = entry.link_name_bytes().map(|l| l.into_owned());
        if kind.is_hard_link()
            && let Some(target) = link.as_deref().and_then(inside)
        {
            let moved = rewrite_path(&target, edit)
                .ok_or_else(|| fail("Another item in the archive is a link to it"))?;
            link = Some(moved.into_os_string().into_encoded_bytes());
        }
        packer.copy_tar(&next, link.as_deref(), &mut entry)?;
    }
    if let EditOp::NewFolder { path } = edit {
        packer.folder(path)?;
    }
    let kept: HashSet<PathBuf> = names.into_iter().filter(|n| n.1).map(|n| n.0).collect();
    for n in new
        .iter()
        .filter(|n| !(n.meta.is_dir() && kept.contains(&n.name)))
    {
        let file = n.meta.is_file().then(|| File::open(&n.from)).transpose()?;
        packer.add(ctx, &n.from, &n.name, &n.meta, file)?;
    }
    packer.finish()?;
    Ok(())
}

/// Whether a 7z needs a password: its names are hidden or its content locked.
fn seven_locked(archive: &Path) -> bool {
    use sevenz_rust2::{ArchiveReader, Password};
    ArchiveReader::open(archive, Password::empty())
        .map_or(true, |r| super::list::is_locked(r.archive()))
}

/// 7z cannot be copied entry by entry: unpack into a hidden folder, change
/// that, and pack it again.
fn modify_seven(ctx: &mut Ctx<'_>, archive: &Path, part: &Path, edit: &EditOp) -> Result<(), Fail> {
    // Unpacking asks for the password when it has none, and keeps it.
    let locked = seven_locked(archive);
    let dir = archive.parent().unwrap_or(Path::new("."));
    let stage = sys::part_path(dir, OsStr::new("7zedit"));
    let res = (|| -> Result<(), Fail> {
        fs::create_dir(&stage)?;
        let errors = ctx.report.errors.len();
        unpack::unpack_raw_to(ctx, archive, &stage)?;
        if ctx.report.errors.len() > errors {
            return Err(fail("Some of it could not be kept, so it was not changed"));
        }
        apply_fs_edit(ctx, &stage, archive, edit)?;
        let mut all = Vec::new();
        for e in fs::read_dir(&stage)? {
            pack::gather(ctx, &e?.path(), &stage, part, &mut all)?;
        }
        let password = ctx.password.clone().filter(|_| locked);
        let out = File::create_new(part)?;
        let mut packer = Packer::new(Format::SevenZ, out, part, password, &PackOptions::default())?;
        for (src, rel, meta) in all {
            let f = meta.is_file().then(|| File::open(&src)).transpose()?;
            packer.add(ctx, &src, &rel, &meta, f)?;
        }
        packer.finish()?;
        Ok(())
    })();
    // Only the hidden copy is removed.
    let _ = delete::tree(&stage);
    res
}

fn names_under(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, bool)>) -> io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let is_dir = e.file_type()?.is_dir();
        let path = e.path();
        out.push((path.strip_prefix(root).unwrap_or(&path).to_owned(), is_dir));
        if is_dir {
            names_under(root, &path, out)?;
        }
    }
    Ok(())
}

fn apply_fs_edit(
    ctx: &mut Ctx<'_>,
    stage: &Path,
    archive: &Path,
    edit: &EditOp,
) -> Result<(), Fail> {
    let mut old = Vec::new();
    names_under(stage, stage, &mut old)?;
    check_against(&old, edit)?;
    match edit {
        EditOp::Delete { entries } => {
            for rel in entries {
                let p = stage.join(rel);
                if p.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                    delete::tree(&p)?;
                } else if p.symlink_metadata().is_ok() {
                    fs::remove_file(&p)?;
                }
            }
        }
        EditOp::Rename { from, to } => {
            let dst = stage.join(to);
            if let Some(p) = dst.parent() {
                fs::create_dir_all(p)?;
            }
            sys::rename_new(&stage.join(from), &dst)?;
        }
        EditOp::NewFolder { path } => fs::create_dir_all(stage.join(path))?,
        EditOp::Add { .. } | EditOp::Replace { .. } => {
            for n in incoming(ctx, edit, archive)? {
                put(stage, &n)?;
            }
        }
        EditOp::SetComment(_) => {}
    }
    Ok(())
}

/// Copy one new thing into the unpacked tree, never through a link.
fn put(stage: &Path, n: &Incoming) -> Result<(), Fail> {
    if n.meta.is_symlink() {
        return Err(fail("7z cannot keep links; use zip or tar.zst"));
    }
    let mut at = stage.to_path_buf();
    for part in n.name.parent().unwrap_or(Path::new("")).components() {
        at.push(part);
        if at.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
            return Err(fail(TAKEN));
        }
    }
    fs::create_dir_all(&at)?;
    let dst = stage.join(&n.name);
    if n.meta.is_dir() {
        fs::create_dir_all(&dst)?;
        return Ok(());
    }
    if dst.symlink_metadata().is_ok() {
        // A folder here makes this fail, which is what is wanted.
        fs::remove_file(&dst)?;
    }
    fs::copy(&n.from, &dst)?;
    Ok(())
}
