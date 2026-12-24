//! Path safety, link containment, permission sanitization, and split-volume I/O.

use crate::job::{Ctx, Fail, fail};
use crate::{name, sys};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// The path of an entry inside the target, or `None` when it points outside.
/// Rejects leading `/`, NUL bytes, `..` components, and overlong names.
/// Also treats `\` as a path separator when checking for traversal.
pub(crate) fn inside(raw: &[u8]) -> Option<PathBuf> {
    if raw.first() == Some(&b'/') || raw.first() == Some(&b'\\') || raw.contains(&0) {
        return None;
    }
    let mut out = PathBuf::new();
    for part in raw.split(|&b| b == b'/' || b == b'\\') {
        match part {
            b"" | b"." => {}
            b".." => return None,
            p if p.len() > name::MAX => return None,
            p => out.push(OsStr::from_bytes(p)),
        }
    }
    Some(out)
}

/// Whether a link at `at` (relative) may point at `target`: only upwards
/// first and only as far as the top, then only downwards.
pub(crate) fn link_stays(at: &Path, target: &[u8]) -> bool {
    if target.is_empty() || target[0] == b'/' || target.contains(&0) {
        return false;
    }
    let mut room = at.components().count().saturating_sub(1);
    let mut down = false;
    for part in target.split(|&b| b == b'/') {
        match part {
            b"" | b"." => {}
            b".." if down || room == 0 => return false,
            b".." => room -= 1,
            _ => down = true,
        }
    }
    true
}

/// Strip setuid, setgid, sticky, and world-writable bits from extracted files.
pub(crate) fn safe_file_mode(mode: u32) -> u32 {
    (mode & 0o755) | 0o600
}

pub(crate) fn zip_error(e: zip::result::ZipError) -> Fail {
    Fail::Io(e.into())
}

/// An entry's name as the archive gives it, not checked yet. One that is not
/// the text it says it is keeps its raw bytes.
pub(crate) fn zip_name<R: std::io::Read + ?Sized>(f: &zip::read::ZipFile<'_, R>) -> Vec<u8> {
    match f.name() {
        Ok(name) => name.as_bytes().to_vec(),
        Err(_) => f.name_raw().to_vec(),
    }
}

pub(crate) fn zip_time(t: zip::DateTime) -> Option<i64> {
    use chrono::TimeZone;
    chrono::Local
        .with_ymd_and_hms(
            t.year().into(),
            t.month().into(),
            t.day().into(),
            t.hour().into(),
            t.minute().into(),
            t.second().into(),
        )
        .single()
        .map(|d| d.timestamp())
}

pub(crate) fn to_zip_time(mtime: i64) -> Option<zip::DateTime> {
    use chrono::{Datelike, Timelike};
    let w = chrono::DateTime::from_timestamp(mtime, 0)?
        .with_timezone(&chrono::Local)
        .naive_local();
    zip::DateTime::from_date_and_time(
        u16::try_from(w.year()).ok()?,
        w.month() as u8,
        w.day() as u8,
        w.hour() as u8,
        w.minute() as u8,
        w.second() as u8,
    )
    .ok()
}

pub(crate) trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// Open either a single archive file or a `.001` split sequence as one seekable stream.
pub(crate) fn open_zip_stream(volumes: &[PathBuf]) -> io::Result<Box<dyn ReadSeek>> {
    if volumes.len() <= 1 {
        Ok(Box::new(BufReader::new(File::open(&volumes[0])?)))
    } else {
        Ok(Box::new(SplitReader::open(volumes)?))
    }
}

/// A seekable reader across ordered split-volume files (`.001`, `.002`, ...).
pub(crate) struct SplitReader {
    parts: Vec<(File, u64, u64)>,
    pos: u64,
    total: u64,
}

impl SplitReader {
    pub(crate) fn open(paths: &[PathBuf]) -> io::Result<Self> {
        let mut parts = Vec::with_capacity(paths.len());
        let mut total = 0u64;
        for p in paths {
            let f = File::open(p)?;
            let len = f.metadata()?.len();
            parts.push((f, total, len));
            total = total.saturating_add(len);
        }
        Ok(Self {
            parts,
            pos: 0,
            total,
        })
    }
}

impl Read for SplitReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.total {
            return Ok(0);
        }
        let idx = self
            .parts
            .partition_point(|(_, start, len)| start + len <= self.pos);
        let Some((file, start, len)) = self.parts.get_mut(idx) else {
            return Ok(0);
        };
        let local = self.pos - *start;
        let avail = (*len - local).min(buf.len() as u64) as usize;
        file.seek(SeekFrom::Start(local))?;
        let n = file.read(&mut buf[..avail])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for SplitReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let next = match from {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::End(n) => i128::from(self.total) + i128::from(n),
            SeekFrom::Current(n) => i128::from(self.pos) + i128::from(n),
        };
        if next < 0 {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        self.pos = u64::try_from(next).unwrap_or(u64::MAX);
        Ok(self.pos)
    }
}

/// Write `source` out as `.001`, `.002`, ... beside `dest` using hidden partial files.
pub(crate) fn split_write(
    source: &Path,
    dest: &Path,
    base_name: &OsStr,
    volume_bytes: u64,
    mut ctx: Option<&mut Ctx<'_>>,
) -> Result<Vec<PathBuf>, Fail> {
    if volume_bytes < 1024 {
        return Err(fail("Split volume size must be at least 1 KB"));
    }
    let mut reader = File::open(source)?;
    let total = reader.metadata()?.len();
    if total == 0 {
        return Err(fail("Cannot split an empty archive"));
    }
    let count = total.div_ceil(volume_bytes);
    if count > 999 {
        return Err(fail(
            "That would make more than 999 volumes; choose larger ones",
        ));
    }
    let base_name = free_set(dest, base_name, count as u32)?;
    let mut made = Vec::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut index = 1u32;
    let mut remaining_total = total;
    while remaining_total > 0 {
        let vol_os = volume_name(&base_name, index);
        let part = sys::part_path(dest, &vol_os);
        let res = write_one_volume(
            &mut reader,
            &part,
            volume_bytes.min(remaining_total),
            &mut buf,
            ctx.as_deref_mut(),
        );
        match res {
            Ok(written) => {
                remaining_total = remaining_total.saturating_sub(written);
                let final_path = dest.join(&vol_os);
                if let Err(e) = sys::rename_new(&part, &final_path) {
                    for p in made.iter().chain([&part]) {
                        // Only what this run wrote.
                        let _ = fs::remove_file(p);
                    }
                    return Err(e.into());
                }
                made.push(final_path);
                index += 1;
            }
            Err(e) => {
                // Clean up partial volume and any already-committed volumes on failure.
                let _ = fs::remove_file(&part);
                for p in made {
                    let _ = fs::remove_file(p);
                }
                return Err(e);
            }
        }
    }
    Ok(made)
}

fn volume_name(base: &OsStr, index: u32) -> OsString {
    let mut name = base.as_bytes().to_vec();
    name.extend_from_slice(format!(".{index:03}").as_bytes());
    OsString::from_vec(name)
}

/// A name no file of the set uses yet, so volumes of two sets never mix.
fn free_set(dest: &Path, wanted: &OsStr, count: u32) -> Result<OsString, Fail> {
    let mut base = wanted.to_owned();
    for n in 2..100 {
        let taken =
            (1..=count + 1).any(|i| dest.join(volume_name(&base, i)).symlink_metadata().is_ok());
        if !taken {
            return Ok(base);
        }
        let text = wanted.to_string_lossy();
        let (stem, ending) = text.split_at(text.find('.').unwrap_or(text.len()));
        base = format!("{stem} ({n}){ending}").into();
    }
    Err(fail("There are already too many archives of that name"))
}

fn write_one_volume(
    reader: &mut File,
    part: &Path,
    target_bytes: u64,
    buf: &mut [u8],
    mut ctx: Option<&mut Ctx<'_>>,
) -> Result<u64, Fail> {
    let mut out = File::create_new(part)?;
    let mut left = target_bytes;
    let mut written = 0u64;
    while left > 0 {
        if let Some(c) = ctx.as_deref_mut() {
            c.point()?;
        }
        let want = buf.len().min(left as usize);
        let n = reader.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        left -= n as u64;
        written += n as u64;
    }
    out.sync_all()?;
    Ok(written)
}
