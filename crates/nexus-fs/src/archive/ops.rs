//! Modifying existing archives (add, delete, rename, new folder, replace entry,
//! comment) and testing archive integrity.

use super::formats::{self, Format, Holds, Packed, ToolKind};
use super::list::unpacked;
use super::pack::{self, PackOptions, Packer};
use super::repair;
use super::safety::{SplitReader, inside, to_zip_time, zip_error};
use super::tools;
use crate::job::{Answer, Ctx, Fail, Question, Stop, fail};
use crate::{delete, sys};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestReport {
    pub files_checked: u64,
    pub bytes_checked: u64,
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
    let fname = archive.file_name().unwrap_or_default();
    let (kind, _) = formats::kind(fname).ok_or_else(|| fail("Unsupported archive format"))?;
    if !formats::is_writable(fname) {
        return Err(fail("This archive format is read-only"));
    }
    if let EditOp::SetComment(comment) = edit {
        if kind != Holds::Zip {
            return Err(fail("Comments are only saved inside zip archives"));
        }
        repair::write_zip_comment(archive, comment).map_err(fail)?;
        ctx.report.made.push(archive.to_path_buf());
        return Ok(());
    }
    match kind {
        Holds::Zip => modify_zip(ctx, archive, edit),
        Holds::Tar(how) => modify_tar(ctx, archive, how, edit),
        Holds::SevenZ => modify_seven(ctx, archive, edit),
        _ => Err(fail("This archive format is read-only")),
    }
}

fn rewrite_path(path: &Path, edit: &EditOp) -> Option<PathBuf> {
    match edit {
        EditOp::Delete { entries } => {
            if entries.iter().any(|e| path == e || path.starts_with(e)) {
                None
            } else {
                Some(path.to_path_buf())
            }
        }
        EditOp::Rename { from, to } => {
            if path == from {
                Some(to.clone())
            } else if let Ok(rest) = path.strip_prefix(from) {
                Some(to.join(rest))
            } else {
                Some(path.to_path_buf())
            }
        }
        EditOp::Replace { entry, .. } if path == entry => None,
        _ => Some(path.to_path_buf()),
    }
}

fn modify_zip(ctx: &mut Ctx<'_>, archive: &Path, edit: &EditOp) -> Result<(), Fail> {
    let comment = repair::read_zip_comment(archive).ok().flatten();
    let mut zip =
        zip::ZipArchive::new(BufReader::new(File::open(archive)?)).map_err(zip_error)?;
    let encrypted = (0..zip.len()).any(|i| zip.by_index_raw(i).is_ok_and(|f| f.encrypted()));
    let password = if encrypted {
        let Some(p) = ctx.password.clone() else {
            return Err(fail("Unlock the zip archive before editing it"));
        };
        Some(p)
    } else {
        None
    };
    let dir = archive.parent().unwrap_or(Path::new("."));
    let part = sys::part_path(dir, archive.file_name().unwrap_or_default());
    let res = (|| -> Result<(), Fail> {
        let mut writer = zip::ZipWriter::new(File::create_new(&part)?);
        let mut seen = HashSet::new();
        for i in 0..zip.len() {
            ctx.point()?;
            let is_enc = zip.by_index_raw(i).map_err(zip_error)?.encrypted();
            let mut f = if is_enc {
                zip.by_index_decrypt(i, password.as_deref().unwrap_or("").as_bytes())
            } else {
                zip.by_index(i)
            }
            .map_err(zip_error)?;
            let Some(rel) = inside(f.name().as_bytes()) else {
                continue;
            };
            let Some(next_rel) = rewrite_path(&rel, edit) else {
                continue;
            };
            seen.insert(next_rel.clone());
            let mut opts = zip::write::SimpleFileOptions::default()
                .unix_permissions(f.unix_mode().unwrap_or(0o644) & 0o777)
                .large_file(f.size() >= u64::from(u32::MAX) - 1024);
            if let Some(dt) = f.last_modified() {
                opts = opts.last_modified_time(dt);
            }
            let name_str = next_rel.to_string_lossy().into_owned();
            if f.is_dir() {
                writer.add_directory(name_str, opts).map_err(zip_error)?;
            } else if f.is_symlink() {
                let mut target = Vec::new();
                (&mut f).take(4096).read_to_end(&mut target)?;
                writer
                    .add_symlink(name_str, String::from_utf8_lossy(&target), opts)
                    .map_err(zip_error)?;
            } else {
                if let Some(p) = password.as_deref() {
                    opts = opts.with_aes_encryption(zip::AesMode::Aes256, p);
                }
                writer.start_file(name_str, opts).map_err(zip_error)?;
                io::copy(&mut f, &mut writer)?;
            }
        }
        append_zip_edit(ctx, &mut writer, edit, password.as_deref(), &seen)?;
        writer.finish().map_err(zip_error)?.sync_all()?;
        if let Some(c) = comment.as_deref() {
            repair::write_zip_comment(&part, c).map_err(fail)?;
        }
        fs::rename(&part, archive)?;
        ctx.report.made.push(archive.to_path_buf());
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&part);
    }
    res
}

fn append_zip_edit(
    ctx: &mut Ctx<'_>,
    writer: &mut zip::ZipWriter<File>,
    edit: &EditOp,
    password: Option<&str>,
    seen: &HashSet<PathBuf>,
) -> Result<(), Fail> {
    match edit {
        EditOp::Add {
            sources,
            target_dir,
        } => {
            let mut all = Vec::new();
            for s in sources {
                let base = s.parent().unwrap_or(Path::new("/"));
                pack::gather(ctx, s, base, Path::new(""), &mut all)?;
            }
            for (src, rel, meta) in all {
                let dest_rel = if target_dir.as_os_str().is_empty() {
                    rel
                } else {
                    target_dir.join(rel)
                };
                if seen.contains(&dest_rel) {
                    continue;
                }
                let mut opts = zip::write::SimpleFileOptions::default()
                    .unix_permissions(std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o777);
                if let Some(dt) = to_zip_time(std::os::unix::fs::MetadataExt::mtime(&meta)) {
                    opts = opts.last_modified_time(dt);
                }
                let name = dest_rel.to_string_lossy().into_owned();
                if meta.is_dir() {
                    writer.add_directory(name, opts).map_err(zip_error)?;
                } else if meta.is_file() {
                    if let Some(p) = password {
                        opts = opts.with_aes_encryption(zip::AesMode::Aes256, p);
                    }
                    writer.start_file(name, opts).map_err(zip_error)?;
                    let mut f = File::open(&src)?;
                    io::copy(&mut f, writer)?;
                }
            }
        }
        EditOp::NewFolder { path } => {
            if !seen.contains(path) {
                writer
                    .add_directory(
                        path.to_string_lossy().into_owned(),
                        zip::write::SimpleFileOptions::default(),
                    )
                    .map_err(zip_error)?;
            }
        }
        EditOp::Replace { entry, file } => {
            let meta = fs::metadata(file)?;
            let mut opts = zip::write::SimpleFileOptions::default();
            if let Some(p) = password {
                opts = opts.with_aes_encryption(zip::AesMode::Aes256, p);
            }
            if let Some(dt) = to_zip_time(std::os::unix::fs::MetadataExt::mtime(&meta)) {
                opts = opts.last_modified_time(dt);
            }
            writer
                .start_file(entry.to_string_lossy().into_owned(), opts)
                .map_err(zip_error)?;
            io::copy(&mut File::open(file)?, writer)?;
        }
        _ => {}
    }
    Ok(())
}

fn modify_tar(
    ctx: &mut Ctx<'_>,
    archive: &Path,
    how: Option<Packed>,
    edit: &EditOp,
) -> Result<(), Fail> {
    let dir = archive.parent().unwrap_or(Path::new("."));
    let part = sys::part_path(dir, archive.file_name().unwrap_or_default());
    if how == Some(Packed::Bz2) {
        return Err(fail(
            "Editing .tar.bz2 in place is not supported; convert to .tar.zst first",
        ));
    }
    let res = (|| -> Result<(), Fail> {
        let stream = unpacked(File::open(archive)?, how)?;
        let mut tar = tar::Archive::new(stream);
        let stage = sys::part_path(dir, OsStr::new("taredit"));
        fs::create_dir_all(&stage)?;
        let inner = (|| -> Result<(), Fail> {
            for entry in tar.entries()? {
                let mut entry = entry?;
                let raw = entry.path_bytes().into_owned();
                let Some(rel) = inside(&raw) else { continue };
                if rel.as_os_str().is_empty() {
                    continue;
                }
                let Some(next_rel) = rewrite_path(&rel, edit) else {
                    continue;
                };
                let kind = entry.header().entry_type();
                let target = stage.join(&next_rel);
                if kind.is_dir() {
                    fs::create_dir_all(&target)?;
                } else if kind.is_file() {
                    if let Some(p) = target.parent() {
                        fs::create_dir_all(p)?;
                    }
                    let mut out = File::create(&target)?;
                    io::copy(&mut entry, &mut out)?;
                }
            }
            apply_fs_edit(ctx, &stage, edit)?;
            let mut all = Vec::new();
            for e in fs::read_dir(&stage)? {
                pack::gather(ctx, &e?.path(), &stage, &part, &mut all)?;
            }
            write_tar_variant(ctx, &all, &part, how)?;
            fs::rename(&part, archive)?;
            ctx.report.made.push(archive.to_path_buf());
            Ok(())
        })();
        let _ = delete::tree(&stage);
        inner
    })();
    if res.is_err() {
        let _ = fs::remove_file(&part);
    }
    res
}

fn write_tar_variant(
    ctx: &mut Ctx<'_>,
    all: &[(PathBuf, PathBuf, fs::Metadata)],
    part: &Path,
    how: Option<Packed>,
) -> Result<(), Fail> {
    if let Some(how) = how {
        let format = match how {
            Packed::Gz => Format::TarGz,
            Packed::Xz => Format::TarXz,
            Packed::Zst => Format::TarZst,
            Packed::Bz2 => unreachable!(),
        };
        let mut packer = Packer::new(
            format,
            File::create_new(part)?,
            part,
            None,
            &PackOptions::default(),
        )?;
        for (src, rel, meta) in all {
            let f = meta.is_file().then(|| File::open(src)).transpose()?;
            packer.add(ctx, src, rel, meta, f)?;
        }
        packer.finish()?.sync_all()?;
        return Ok(());
    }
    let mut builder = tar::Builder::new(File::create_new(part)?);
    for (src, rel, meta) in all {
        let mut header = tar::Header::new_gnu();
        header.set_metadata(meta);
        if meta.is_dir() {
            header.set_size(0);
            builder.append_data(&mut header, rel, io::empty())?;
        } else if meta.is_file() {
            builder.append_data(&mut header, rel, File::open(src)?)?;
        }
    }
    builder.into_inner()?.sync_all()?;
    Ok(())
}

fn modify_seven(ctx: &mut Ctx<'_>, archive: &Path, edit: &EditOp) -> Result<(), Fail> {
    let dir = archive.parent().unwrap_or(Path::new("."));
    let stage = sys::part_path(dir, OsStr::new("7zedit"));
    let part = sys::part_path(dir, archive.file_name().unwrap_or_default());
    let res = (|| -> Result<(), Fail> {
        fs::create_dir_all(&stage)?;
        super::unpack::unpack_raw_to(ctx, archive, &stage)?;
        apply_fs_edit(ctx, &stage, edit)?;
        let mut all = Vec::new();
        for e in fs::read_dir(&stage)? {
            pack::gather(ctx, &e?.path(), &stage, &part, &mut all)?;
        }
        let mut packer = Packer::new(
            Format::SevenZ,
            File::create_new(&part)?,
            &part,
            ctx.password.clone(),
            &PackOptions::default(),
        )?;
        for (src, rel, meta) in all {
            let f = meta.is_file().then(|| File::open(&src)).transpose()?;
            packer.add(ctx, &src, &rel, &meta, f)?;
        }
        packer.finish()?.sync_all()?;
        fs::rename(&part, archive)?;
        ctx.report.made.push(archive.to_path_buf());
        Ok(())
    })();
    let _ = delete::tree(&stage);
    if res.is_err() {
        let _ = fs::remove_file(&part);
    }
    res
}

fn apply_fs_edit(ctx: &mut Ctx<'_>, stage: &Path, edit: &EditOp) -> Result<(), Fail> {
    match edit {
        EditOp::Delete { entries } => {
            for rel in entries {
                let p = stage.join(rel);
                if p.is_dir() {
                    delete::tree(&p)?;
                } else if p.symlink_metadata().is_ok() {
                    fs::remove_file(&p)?;
                }
            }
        }
        EditOp::Rename { from, to } => {
            let src = stage.join(from);
            let dst = stage.join(to);
            if let Some(p) = dst.parent() {
                fs::create_dir_all(p)?;
            }
            sys::rename_new(&src, &dst)?;
        }
        EditOp::NewFolder { path } => fs::create_dir_all(stage.join(path))?,
        EditOp::Replace { entry, file } => {
            let dst = stage.join(entry);
            if let Some(p) = dst.parent() {
                fs::create_dir_all(p)?;
            }
            fs::copy(file, &dst)?;
        }
        EditOp::Add {
            sources,
            target_dir,
        } => {
            let mut all = Vec::new();
            for s in sources {
                let base = s.parent().unwrap_or(Path::new("/"));
                pack::gather(ctx, s, base, stage, &mut all)?;
            }
            for (src, rel, meta) in all {
                let dst = stage.join(target_dir).join(rel);
                if meta.is_dir() {
                    fs::create_dir_all(&dst)?;
                } else if meta.is_file() {
                    if let Some(p) = dst.parent() {
                        fs::create_dir_all(p)?;
                    }
                    fs::copy(&src, &dst)?;
                }
            }
        }
        EditOp::SetComment(_) => {}
    }
    Ok(())
}

pub(crate) fn test_job(ctx: &mut Ctx<'_>, archive: &Path) -> Result<(), Stop> {
    ctx.attempt(archive, |ctx| {
        let rep = test_inner(ctx, archive)?;
        ctx.report.note = Some(format!(
            "Checked {} files ({} bytes): no errors found.",
            rep.files_checked, rep.bytes_checked
        ));
        Ok(())
    })?;
    Ok(())
}

fn test_inner(ctx: &mut Ctx<'_>, archive: &Path) -> Result<TestReport, Fail> {
    let fname = archive.file_name().unwrap_or_default();
    let (kind, _) = formats::kind(fname).ok_or_else(|| fail("Unsupported archive format"))?;
    let volumes = formats::collect_volumes(archive);
    match kind {
        Holds::Zip => test_zip(ctx, archive, &volumes),
        Holds::SevenZ => test_seven(ctx, archive, &volumes),
        Holds::Tar(how) => test_tar(ctx, &volumes, how),
        Holds::Single(how) => {
            let mut r = unpacked(File::open(archive)?, Some(how))?;
            let bytes = io::copy(&mut r, &mut io::sink())?;
            Ok(TestReport {
                files_checked: 1,
                bytes_checked: bytes,
            })
        }
        Holds::Tool(tk) => test_tool(ctx, &volumes, tk),
    }
}

fn test_zip(ctx: &mut Ctx<'_>, archive: &Path, volumes: &[PathBuf]) -> Result<TestReport, Fail> {
    if volumes.len() > 1
        && formats::split_part(volumes[0].file_name().unwrap_or_default()).is_none()
    {
        tools::sevenz_test(volumes, ctx.password.as_deref()).map_err(fail)?;
        return Ok(TestReport {
            files_checked: 0,
            bytes_checked: 0,
        });
    }
    let mut zip = if volumes.len() <= 1 {
        zip::ZipArchive::new(BufReader::new(File::open(&volumes[0])?)).map_err(zip_error)?
    } else {
        zip::ZipArchive::new(SplitReader::open(volumes)?).map_err(zip_error)?
    };
    ctx.progress.files = zip.len() as u64;
    let mut bytes_checked = 0u64;
    let mut pw = ctx.password.clone();
    for i in 0..zip.len() {
        ctx.point()?;
        let enc = zip.by_index_raw(i).map_err(zip_error)?.encrypted();
        let mut f = if enc {
            let pass = match &pw {
                Some(p) => p.clone(),
                None => ask_pw(ctx, archive, false)?,
            };
            pw = Some(pass.clone());
            zip.by_index_decrypt(i, pass.as_bytes()).map_err(zip_error)?
        } else {
            zip.by_index(i).map_err(zip_error)?
        };
        bytes_checked += io::copy(&mut f, &mut io::sink())?;
        ctx.progress.files_done = (i + 1) as u64;
        ctx.progress.bytes_done = bytes_checked;
        ctx.tell(false);
    }
    Ok(TestReport {
        files_checked: zip.len() as u64,
        bytes_checked,
    })
}

fn test_seven(ctx: &mut Ctx<'_>, archive: &Path, volumes: &[PathBuf]) -> Result<TestReport, Fail> {
    if volumes.len() > 1 {
        tools::sevenz_test(volumes, ctx.password.as_deref()).map_err(fail)?;
        return Ok(TestReport {
            files_checked: 0,
            bytes_checked: 0,
        });
    }
    use sevenz_rust2::{ArchiveReader, Password};
    let key = ctx
        .password
        .as_deref()
        .map_or_else(Password::empty, Password::new);
    let mut reader = ArchiveReader::open(archive, key).map_err(|e| fail(e.to_string()))?;
    let mut files_checked = 0u64;
    let mut bytes_checked = 0u64;
    reader
        .for_each_entries(|e, r| {
            let n = io::copy(r, &mut io::sink())?;
            if !e.is_directory() {
                files_checked += 1;
                bytes_checked += n;
            }
            Ok(true)
        })
        .map_err(|e| fail(e.to_string()))?;
    Ok(TestReport {
        files_checked,
        bytes_checked,
    })
}

fn test_tar(
    ctx: &mut Ctx<'_>,
    volumes: &[PathBuf],
    how: Option<Packed>,
) -> Result<TestReport, Fail> {
    let stream: Box<dyn Read> = if volumes.len() <= 1 {
        Box::new(File::open(&volumes[0])?)
    } else {
        Box::new(SplitReader::open(volumes)?)
    };
    let mut tar = tar::Archive::new(unpacked(stream, how)?);
    let mut files = 0u64;
    let mut bytes = 0u64;
    for entry in tar.entries()? {
        ctx.point()?;
        let mut entry = entry?;
        bytes += io::copy(&mut entry, &mut io::sink())?;
        files += 1;
        ctx.progress.files_done = files;
        ctx.progress.bytes_done = bytes;
        ctx.tell(false);
    }
    Ok(TestReport {
        files_checked: files,
        bytes_checked: bytes,
    })
}

fn test_tool(ctx: &mut Ctx<'_>, volumes: &[PathBuf], kind: ToolKind) -> Result<TestReport, Fail> {
    if kind != ToolKind::Arj && ctx.password.is_none() {
        if let Ok(mut tool) = tools::bsdtar_stream(volumes)
            && let Some(out) = tool.stdout.take()
        {
            let mut tar = tar::Archive::new(BufReader::new(out));
            let (mut files, mut bytes) = (0u64, 0u64);
            let ok = (|| -> io::Result<()> {
                for entry in tar.entries()? {
                    let mut e = entry?;
                    bytes += io::copy(&mut e, &mut io::sink())?;
                    files += 1;
                }
                Ok(())
            })();
            let status = tool.wait()?;
            if ok.is_ok() && status.success() {
                return Ok(TestReport {
                    files_checked: files,
                    bytes_checked: bytes,
                });
            }
        }
    }
    if kind == ToolKind::Rar {
        let stage = sys::part_path(&std::env::temp_dir(), OsStr::new("rartest"));
        fs::create_dir_all(&stage)?;
        let res = tools::unar_extract(volumes, &stage, ctx.password.as_deref());
        // Best-effort cleanup of temporary test extraction directory.
        let _ = delete::tree(&stage);
        res.map_err(fail)?;
        return Ok(TestReport {
            files_checked: 0,
            bytes_checked: 0,
        });
    }
    tools::sevenz_test(volumes, ctx.password.as_deref()).map_err(fail)?;
    Ok(TestReport {
        files_checked: 0,
        bytes_checked: 0,
    })
}

fn ask_pw(ctx: &mut Ctx<'_>, archive: &Path, wrong: bool) -> Result<String, Fail> {
    match ctx.ask(Question::Password {
        archive: archive.to_path_buf(),
        wrong,
    })? {
        Answer::Password(p) => Ok(p),
        _ => {
            ctx.ctl.cancel();
            Err(Fail::Stop)
        }
    }
}
