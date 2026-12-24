//! Making, inspecting, unpacking, editing, testing, and repairing archives.
//! Unpacking writes into a new hidden folder beside the target first, so
//! nothing is overwritten without policy and failed or stopped runs leave
//! nothing behind.

mod checksum;
mod formats;
mod list;
mod ops;
mod pack;
mod place;
mod repair;
mod safety;
mod tools;
mod unpack;
mod verify;

pub use checksum::Checksums;
pub use formats::{Format, can_extract, glob_match, is_writable, passes_filters, stem};
pub use list::{ListError, Listed, Listing, list};
pub use ops::{EditOp, modify};
pub use pack::PackOptions;
pub use place::{Overwrite, extract_one_to};
pub use repair::{RepairReport, read_zip_comment, repair_zip, write_zip_comment};
pub use tools::{Par2Report, par2_create, par2_repair, par2_verify};
pub use verify::TestReport;

use crate::job::{Ctx, Stop, fail};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Par2Action {
    Create(u8),
    Verify,
    Repair,
}

pub(crate) fn extract(ctx: &mut Ctx<'_>, archive: &Path, dest: &Path) -> Result<(), Stop> {
    unpack::extract(ctx, archive, dest)
}

pub(crate) fn compress(
    ctx: &mut Ctx<'_>,
    sources: &[PathBuf],
    dest: &Path,
    wanted: &OsStr,
    format: Format,
) -> Result<(), Stop> {
    pack::compress(ctx, sources, dest, wanted, format)
}

pub(crate) fn convert(
    ctx: &mut Ctx<'_>,
    archive: &Path,
    dest: &Path,
    wanted: &OsStr,
    format: Format,
) -> Result<(), Stop> {
    pack::convert(ctx, archive, dest, wanted, format)
}

pub(crate) fn modify_job(ctx: &mut Ctx<'_>, archive: &Path, edit: &EditOp) -> Result<(), Stop> {
    ops::modify_job(ctx, archive, edit)
}

pub(crate) fn test_job(ctx: &mut Ctx<'_>, archive: &Path) -> Result<(), Stop> {
    verify::test_job(ctx, archive)
}

pub(crate) fn repair_zip_job(
    ctx: &mut Ctx<'_>,
    archive: &Path,
    dest: &Path,
) -> Result<(), Stop> {
    ctx.attempt(archive, |ctx| {
        let rep = repair_zip(archive, dest).map_err(fail)?;
        ctx.report.made.push(rep.output);
        ctx.report.note = Some(format!(
            "Recovered {} entries ({} skipped).",
            rep.recovered, rep.skipped
        ));
        Ok(())
    })?;
    Ok(())
}

pub(crate) fn par2_job(ctx: &mut Ctx<'_>, path: &Path, action: Par2Action) -> Result<(), Stop> {
    ctx.attempt(path, |ctx| {
        let rep = match action {
            Par2Action::Create(pct) => par2_create(path, pct),
            Par2Action::Verify => par2_verify(path),
            Par2Action::Repair => par2_repair(path),
        }
        .map_err(fail)?;
        ctx.report.made.extend(rep.files_made);
        ctx.report.note = Some(rep.message);
        Ok(())
    })?;
    Ok(())
}

/// Compute CRC32, MD5, SHA-256, and SHA-512 checksums of a file on disk.
pub fn checksums_of_file(path: &Path) -> Result<Checksums, String> {
    checksum::of_file(path)
}

/// Compute CRC32, MD5, SHA-256, and SHA-512 checksums of a single file inside an archive.
pub fn checksums_of_entry(
    archive: &Path,
    entry: &Path,
    password: Option<&str>,
) -> Result<Checksums, String> {
    let tmp = crate::sys::part_path(Path::new("/tmp"), OsStr::new("cksum"));
    extract_one_to(archive, entry, &tmp, password)?;
    let res = checksum::of_file(&tmp);
    let _ = std::fs::remove_file(&tmp);
    res
}
