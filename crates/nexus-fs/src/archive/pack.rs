//! Creating and converting archives (`zip`, `7z`, `tar.gz`, `tar.xz`, `tar.zst`)
//! with level, solid, dictionary, threads, passwords, filters, and split volumes.

use super::formats::{self, Format};
use super::repair;
use super::safety::{self, to_zip_time, zip_error};
use super::{tools, unpack};
use crate::job::{Ctx, Fail, Stop, fail};
use crate::undo::Step;
use crate::{delete, name, sys};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Options when packing or converting an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackOptions {
    /// Compression level 0 (store) through 9 (maximum).
    pub level: u8,
    /// Solid mode (used by 7z).
    pub solid: bool,
    /// Dictionary size in MB (0 = format default, used by 7z).
    pub dict_mb: u32,
    /// Worker threads (0 = automatic).
    pub threads: u32,
    /// Hide file names when encrypting a 7z archive.
    pub hide_names: bool,
    /// Split volume size in bytes (`None` = single file).
    pub split_bytes: Option<u64>,
    /// Glob patterns to include (empty = include all).
    pub include: Vec<String>,
    /// Glob patterns to exclude.
    pub exclude: Vec<String>,
    /// Archive comment (supported by zip).
    pub comment: Option<String>,
    /// Password for the output archive during conversion.
    pub new_password: Option<String>,
}

impl Default for PackOptions {
    fn default() -> Self {
        Self {
            level: 6,
            solid: true,
            dict_mb: 0,
            threads: 0,
            hide_names: true,
            split_bytes: None,
            include: Vec::new(),
            exclude: Vec::new(),
            comment: None,
            new_password: None,
        }
    }
}

/// Gather everything below `path`, links not followed, obeying include/exclude filters.
pub(crate) fn gather(
    ctx: &mut Ctx<'_>,
    path: &Path,
    base: &Path,
    skip: &Path,
    out: &mut Vec<(PathBuf, PathBuf, fs::Metadata)>,
) -> Result<(), Stop> {
    ctx.point()?;
    if path == skip {
        return Ok(());
    }
    let Some(meta) = ctx.attempt(path, |_| Ok(path.symlink_metadata()?))? else {
        return Ok(());
    };
    let rel = path.strip_prefix(base).unwrap_or(path).to_owned();
    let dir = meta.is_dir();
    let keep = dir || formats::passes_filters(&rel, &ctx.pack.include, &ctx.pack.exclude);
    if keep {
        out.push((path.into(), rel, meta));
    }
    if dir {
        let children = ctx.attempt(path, |_| {
            Ok(fs::read_dir(path)?
                .map(|e| e.map(|e| e.path()))
                .collect::<io::Result<Vec<_>>>()?)
        })?;
        let mut children = children.unwrap_or_default();
        children.sort();
        for child in children {
            gather(ctx, &child, base, skip, out)?;
        }
    }
    Ok(())
}

/// A file being packed: counted, pausable, and exactly as long as announced.
pub(crate) struct Feed<'c, 'a> {
    pub ctx: &'c mut Ctx<'a>,
    pub from: File,
    pub left: u64,
}

impl Read for Feed<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.ctx
            .point()
            .map_err(|_| io::Error::other("cancelled"))?;
        let most = buf.len().min(self.left.try_into().unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        let n = self.from.read(&mut buf[..most])?;
        if n == 0 {
            return Err(io::Error::other("A file changed while it was packed"));
        }
        self.left -= n as u64;
        self.ctx.progress.bytes_done += n as u64;
        self.ctx.tell(false);
        Ok(n)
    }
}

pub(crate) enum Packer {
    Zip(Box<zip::ZipWriter<File>>, Option<String>, u8),
    TarGz(Box<tar::Builder<flate2::write::GzEncoder<File>>>),
    TarZst(Box<tar::Builder<zstd::stream::write::Encoder<'static, File>>>),
    TarXz(Box<tar::Builder<File>>, PathBuf, PathBuf, u8, u32),
    Seven(Box<sevenz_rust2::ArchiveWriter<File>>),
}

impl Packer {
    pub(crate) fn new(
        format: Format,
        out: File,
        out_path: &Path,
        password: Option<String>,
        opts: &PackOptions,
    ) -> Result<Self, Fail> {
        if password.is_some() && !format.supports_password() {
            return Err(fail(format!(
                "{} cannot have a password; use zip or 7z",
                format.label()
            )));
        }
        Ok(match format {
            Format::Zip => Packer::Zip(Box::new(zip::ZipWriter::new(out)), password, opts.level),
            Format::TarGz => Packer::TarGz(Box::new(tar::Builder::new(
                flate2::write::GzEncoder::new(out, flate2::Compression::new(u32::from(opts.level.min(9)))),
            ))),
            Format::TarZst => {
                let z_level = match opts.level {
                    0 => 1,
                    l => ((i32::from(l.min(9)) * 19) / 9).max(1),
                };
                Packer::TarZst(Box::new(tar::Builder::new(
                    zstd::stream::write::Encoder::new(out, z_level)?,
                )))
            }
            Format::TarXz => {
                drop(out);
                let _ = fs::remove_file(out_path);
                let tar_part = sys::part_path(
                    out_path.parent().unwrap_or(Path::new("/tmp")),
                    OsStr::new("xz-raw.tar"),
                );
                let tar_file = File::create_new(&tar_part)?;
                Packer::TarXz(
                    Box::new(tar::Builder::new(tar_file)),
                    tar_part,
                    out_path.to_path_buf(),
                    opts.level,
                    opts.threads,
                )
            }
            Format::SevenZ => {
                use sevenz_rust2::{EncoderMethod, Password, encoder_options::AesEncoderOptions};
                let mut writer =
                    sevenz_rust2::ArchiveWriter::new(out).map_err(|e| fail(e.to_string()))?;
                let method = if opts.level == 0 {
                    EncoderMethod::COPY
                } else {
                    EncoderMethod::LZMA2
                };
                if let Some(p) = password {
                    writer.set_content_methods(vec![
                        AesEncoderOptions::new(Password::new(&p)).into(),
                        method.into(),
                    ]);
                } else if opts.level == 0 {
                    writer.set_content_methods(vec![EncoderMethod::COPY.into()]);
                }
                Packer::Seven(Box::new(writer))
            }
        })
    }

    pub(crate) fn add(
        &mut self,
        ctx: &mut Ctx<'_>,
        path: &Path,
        rel: &Path,
        meta: &fs::Metadata,
        from: Option<File>,
    ) -> Result<(), Fail> {
        let text = rel.to_string_lossy().into_owned();
        let feed = from.map(|from| Feed {
            ctx,
            from,
            left: meta.len(),
        });
        match self {
            Packer::Zip(z, password, level) => {
                let mut options = zip::write::SimpleFileOptions::default()
                    .unix_permissions(meta.mode() & 0o777)
                    .large_file(meta.len() >= u64::from(u32::MAX) - 1024);
                if *level == 0 {
                    options = options.compression_method(zip::CompressionMethod::Stored);
                } else {
                    options = options
                        .compression_method(zip::CompressionMethod::Deflated)
                        .compression_level(Some(i64::from((*level).min(9))));
                }
                if let Some(t) = to_zip_time(meta.mtime()) {
                    options = options.last_modified_time(t);
                }
                if meta.is_symlink() {
                    let target = fs::read_link(path)?;
                    z.add_symlink(text, target.to_string_lossy(), options)
                        .map_err(zip_error)?;
                } else if let Some(mut feed) = feed {
                    if let Some(p) = password.as_deref() {
                        options = options.with_aes_encryption(zip::AesMode::Aes256, p);
                    }
                    z.start_file(text, options).map_err(zip_error)?;
                    io::copy(&mut feed, z)?;
                } else {
                    z.add_directory(text, options).map_err(zip_error)?;
                }
            }
            Packer::TarGz(t) => append_tar(t, path, rel, meta, feed)?,
            Packer::TarZst(t) => append_tar(t, path, rel, meta, feed)?,
            Packer::TarXz(t, ..) => append_tar(t, path, rel, meta, feed)?,
            Packer::Seven(s) => {
                use sevenz_rust2::{ArchiveEntry, NtTime};
                if meta.is_symlink() {
                    return Err(fail("7z cannot keep links; use zip or tar.zst"));
                }
                let mut entry = if meta.is_dir() {
                    ArchiveEntry::new_directory(&text)
                } else {
                    ArchiveEntry::new_file(&text)
                };
                let when = SystemTime::UNIX_EPOCH + Duration::from_secs(meta.mtime().max(0) as u64);
                if let Ok(t) = NtTime::try_from(when) {
                    entry.has_last_modified_date = true;
                    entry.last_modified_date = t;
                }
                s.push_archive_entry(entry, feed)
                    .map_err(|e| fail(e.to_string()))?;
            }
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<File, Fail> {
        Ok(match self {
            Packer::Zip(z, _, _) => z.finish().map_err(zip_error)?,
            Packer::TarGz(t) => t.into_inner()?.finish()?,
            Packer::TarZst(t) => t.into_inner()?.finish()?,
            Packer::TarXz(t, tar_part, out_path, level, threads) => {
                let raw = t.into_inner()?;
                raw.sync_all()?;
                drop(raw);
                let res = tools::xz_compress(&tar_part, &out_path, level, threads);
                let _ = fs::remove_file(&tar_part);
                res?;
                File::open(&out_path)?
            }
            Packer::Seven(s) => s.finish()?,
        })
    }
}

fn append_tar<W: io::Write>(
    t: &mut tar::Builder<W>,
    path: &Path,
    rel: &Path,
    meta: &fs::Metadata,
    feed: Option<Feed<'_, '_>>,
) -> Result<(), Fail> {
    let mut header = tar::Header::new_gnu();
    header.set_metadata(meta);
    if meta.is_symlink() {
        header.set_size(0);
        t.append_link(&mut header, rel, fs::read_link(path)?)?;
    } else if let Some(feed) = feed {
        t.append_data(&mut header, rel, feed)?;
    } else {
        header.set_size(0);
        t.append_data(&mut header, rel, io::empty())?;
    }
    Ok(())
}

pub(crate) fn compress(
    ctx: &mut Ctx<'_>,
    sources: &[PathBuf],
    dest: &Path,
    wanted: &OsStr,
    format: Format,
) -> Result<(), Stop> {
    let part = sys::part_path(dest, wanted);
    let mut all = Vec::new();
    for s in sources {
        let base = s.parent().unwrap_or(Path::new("/"));
        gather(ctx, s, base, &part, &mut all)?;
    }
    compress_gathered(ctx, &all, &part, dest, wanted, format, ctx.password.clone())
}

pub(crate) fn compress_gathered(
    ctx: &mut Ctx<'_>,
    all: &[(PathBuf, PathBuf, fs::Metadata)],
    part: &Path,
    dest: &Path,
    wanted: &OsStr,
    format: Format,
    password: Option<String>,
) -> Result<(), Stop> {
    ctx.progress.files = all.iter().filter(|e| !e.2.is_dir()).count() as u64;
    ctx.progress.bytes = all
        .iter()
        .filter(|e| e.2.is_file())
        .map(|e| e.2.len())
        .sum();
    let done = ctx.attempt(dest, |ctx| {
        let packed = pack(ctx, all, part, dest, wanted, format, password.clone());
        let _ = fs::remove_file(part);
        packed
    });
    let _ = fs::remove_file(part);
    done.map(|_| ())
}

fn pack(
    ctx: &mut Ctx<'_>,
    all: &[(PathBuf, PathBuf, fs::Metadata)],
    part: &Path,
    dest: &Path,
    wanted: &OsStr,
    format: Format,
    password: Option<String>,
) -> Result<(), Fail> {
    name::check(wanted).map_err(fail)?;
    (ctx.progress.files_done, ctx.progress.bytes_done) = (0, 0);
    let opts = ctx.pack.clone();
    // Use 7zz in bwrap for unencrypted 7z when custom solid/dict/threads options are set.
    let use_7zz = format == Format::SevenZ
        && password.is_none()
        && (!opts.solid || opts.dict_mb > 0 || opts.threads > 0);
    let mut used_7zz = false;
    if use_7zz {
        let pairs: Vec<(PathBuf, PathBuf)> = all
            .iter()
            .filter(|(_, _, m)| m.is_file() || m.is_dir())
            .map(|(s, r, _)| (s.clone(), r.clone()))
            .collect();
        if tools::sevenz_pack(&pairs, part, opts.level, opts.solid, opts.dict_mb, opts.threads)
            .is_ok()
        {
            used_7zz = true;
            ctx.progress.files_done = ctx.progress.files;
            ctx.progress.bytes_done = ctx.progress.bytes;
        }
    }
    if !used_7zz {
        let mut packer = Packer::new(format, File::create_new(part)?, part, password, &opts)?;
        for (path, rel, meta) in all {
            ctx.on(path)?;
            let mut from = None;
            if meta.is_file() {
                match ctx.attempt(path, |_| Ok(File::open(path)?))? {
                    Some(f) => from = Some(f),
                    None => continue,
                }
            } else if !meta.is_dir() && !meta.is_symlink() {
                ctx.report
                    .errors
                    .push((path.clone(), "Pipes and devices are left out".into()));
                continue;
            }
            if format == Format::SevenZ && meta.is_symlink() {
                let why = "7z cannot keep links; use zip or tar.zst";
                ctx.report.errors.push((path.clone(), why.into()));
                continue;
            }
            let added = packer.add(ctx, path, rel, meta, from);
            ctx.point()?;
            added?;
            if !meta.is_dir() {
                ctx.progress.files_done += 1;
            }
        }
        packer.finish()?.sync_all()?;
    }
    if format == Format::Zip
        && let Some(comment) = opts.comment.as_deref().filter(|c| !c.is_empty())
    {
        repair::write_zip_comment(part, comment).map_err(fail)?;
    }
    if let Some(vol_bytes) = opts.split_bytes {
        let made = safety::split_write(part, dest, wanted, vol_bytes, Some(ctx))?;
        for at in made {
            ctx.step(Step::made(&at));
            ctx.report.made.push(at);
        }
    } else {
        let at = dest.join(name::free_in(dest, wanted, false));
        sys::rename_new(part, &at)?;
        ctx.step(Step::made(&at));
        ctx.report.made.push(at);
    }
    Ok(())
}

/// Convert an existing archive into `format` safely via a hidden staging folder.
pub(crate) fn convert(
    ctx: &mut Ctx<'_>,
    archive: &Path,
    dest: &Path,
    wanted: &OsStr,
    format: Format,
) -> Result<(), Stop> {
    let stage = sys::part_path(dest, OsStr::new("convert"));
    let created = ctx.attempt(archive, |ctx| {
        fs::create_dir(&stage)?;
        unpack::unpack_raw_to(ctx, archive, &stage)
    })?;
    if created.is_none() {
        let _ = delete::tree(&stage);
        return Ok(());
    }
    let part = sys::part_path(dest, wanted);
    let mut all = Vec::new();
    let entries = fs::read_dir(&stage).into_iter().flatten().flatten();
    for entry in entries {
        gather(ctx, &entry.path(), &stage, &part, &mut all)?;
    }
    let out_pw = ctx.pack.new_password.clone();
    let res = compress_gathered(ctx, &all, &part, dest, wanted, format, out_pw);
    let _ = delete::tree(&stage);
    res
}
