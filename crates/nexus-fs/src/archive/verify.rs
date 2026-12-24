//! Testing that an archive can be read to its end. Nothing is written beside it.

use super::formats::{self, Holds, Packed, ToolKind};
use super::list::unpacked;
use super::safety::{self, SplitReader, zip_error};
use super::{tools, unpack};
use crate::job::{Answer, Ctx, Fail, Question, Stop, fail};
use crate::{delete, sys};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestReport {
    pub files_checked: u64,
    pub bytes_checked: u64,
}

impl TestReport {
    /// A helper program checked it; it does not count for us.
    const UNCOUNTED: TestReport = TestReport {
        files_checked: 0,
        bytes_checked: 0,
    };
}

pub(crate) fn test_job(ctx: &mut Ctx<'_>, archive: &Path) -> Result<(), Stop> {
    ctx.attempt(archive, |ctx| {
        let rep = test_inner(ctx, archive)?;
        ctx.report.note = Some(if rep == TestReport::UNCOUNTED {
            "Checked: no errors found.".into()
        } else {
            format!(
                "Checked {} files ({} bytes): no errors found.",
                rep.files_checked, rep.bytes_checked
            )
        });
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
        return Ok(TestReport::UNCOUNTED);
    }
    let mut zip = zip::ZipArchive::new(safety::open_zip_stream(volumes)?).map_err(zip_error)?;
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
        return Ok(TestReport::UNCOUNTED);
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
        let got = io::copy(&mut entry, &mut io::sink())?;
        if got < entry.size() {
            return Err(fail("The archive is cut short"));
        }
        bytes += got;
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
    if kind.streams() && ctx.password.is_none() {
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
        return test_rar(ctx, volumes);
    }
    tools::sevenz_test(volumes, ctx.password.as_deref()).map_err(fail)?;
    Ok(TestReport::UNCOUNTED)
}

/// RAR has no test of its own in the free tools: unpack and throw away.
fn test_rar(ctx: &mut Ctx<'_>, volumes: &[PathBuf]) -> Result<TestReport, Fail> {
    let beside = volumes[0].parent().unwrap_or(Path::new("."));
    let mut stage = sys::part_path(beside, OsStr::new("rartest"));
    if fs::create_dir(&stage).is_err() {
        // A read-only disc or folder: use the temporary folder.
        stage = sys::part_path(&std::env::temp_dir(), OsStr::new("rartest"));
        fs::create_dir(&stage)?;
    }
    let res = unpack::watched(ctx, &stage, u64::MAX, |watch| {
        tools::unar_extract(volumes, &stage, watch)
    });
    // Best-effort cleanup of the temporary copy.
    let _ = delete::tree(&stage);
    res.map_err(|e| match e {
        unpack::Helper::Locked => fail(unpack::RAR_LOCKED),
        unpack::Helper::TooBig => fail("There is not enough room to check it"),
        unpack::Helper::Failed(e) => e,
    })?;
    Ok(TestReport::UNCOUNTED)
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
