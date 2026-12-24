//! Damaged ZIP repair and ZIP archive comment reading/writing.

use super::safety;
use crate::{name, sys};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const LFH_SIG: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];
const CD_SIG: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const DD_SIG: [u8; 4] = [0x50, 0x4b, 0x07, 0x08];
/// Maximum file size scanned in memory for repair (256 MB cap to prevent OOM).
const MAX_REPAIR_INPUT: u64 = 256 << 20;
/// One recovered file is held in memory; larger ones are skipped.
const MAX_REPAIR_ENTRY: u64 = 256 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairReport {
    pub output: PathBuf,
    pub recovered: usize,
    pub skipped: usize,
}

/// Locate the End of Central Directory record and return its offset + comment length.
fn find_eocd(tail: &[u8]) -> Option<(usize, usize)> {
    if tail.len() < 22 {
        return None;
    }
    for i in (0..=tail.len() - 22).rev() {
        if tail[i..i + 4] == EOCD_SIG {
            let clen = u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize;
            if i + 22 + clen == tail.len() {
                return Some((i, clen));
            }
        }
    }
    None
}

/// Read the archive comment from a `.zip` file's End of Central Directory record.
pub fn read_zip_comment(path: &Path) -> io::Result<Option<String>> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    if len < 22 {
        return Ok(None);
    }
    let window = len.min(65_557);
    f.seek(SeekFrom::Start(len - window))?;
    let mut tail = vec![0u8; window as usize];
    f.read_exact(&mut tail)?;
    let Some((at, clen)) = find_eocd(&tail) else {
        return Ok(None);
    };
    if clen == 0 {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&tail[at + 22..at + 22 + clen]).into_owned();
    Ok((!text.is_empty()).then_some(text))
}

/// Write or replace the archive comment of a `.zip` file through a hidden
/// file beside it, which takes its place when all of it is on the disk.
pub fn write_zip_comment(path: &Path, comment: &str) -> Result<(), String> {
    let mut bytes = comment.len().min(u16::MAX as usize);
    while !comment.is_char_boundary(bytes) {
        bytes -= 1;
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let part = sys::part_path(dir, path.file_name().unwrap_or_default());
    let res = with_comment(path, &part, &comment.as_bytes()[..bytes]);
    if res.is_err() {
        // The old file is untouched; the partial one may not exist.
        let _ = fs::remove_file(&part);
    }
    res.map_err(|e| crate::job::words(&e))
}

fn with_comment(path: &Path, part: &Path, comment: &[u8]) -> io::Result<()> {
    let mut old = File::open(path)?;
    let meta = old.metadata()?;
    let start = meta.len().saturating_sub(65_557);
    old.seek(SeekFrom::Start(start))?;
    let mut tail = Vec::new();
    old.read_to_end(&mut tail)?;
    let (at, _) = find_eocd(&tail)
        .ok_or_else(|| io::Error::other("This zip file has no central directory end record"))?;
    old.seek(SeekFrom::Start(0))?;
    let mut out = File::create_new(part)?;
    io::copy(&mut old.take(start + at as u64 + 20), &mut out)?;
    out.write_all(&(comment.len() as u16).to_le_bytes())?;
    out.write_all(comment)?;
    out.set_permissions(meta.permissions())?;
    out.sync_all()?;
    fs::rename(part, path)
}

/// Scan a damaged `.zip` for intact Local File Headers and write recovered entries
/// into a clean `.zip` beside `dest`.
pub fn repair_zip(damaged: &Path, dest_dir: &Path) -> Result<RepairReport, String> {
    let meta = fs::metadata(damaged).map_err(|e| crate::job::words(&e))?;
    if meta.len() > MAX_REPAIR_INPUT {
        return Err("File is larger than the 256 MB repair limit".into());
    }
    let data = fs::read(damaged).map_err(|e| crate::job::words(&e))?;
    let stem = damaged
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let wanted_name = format!("{stem}-repaired.zip");
    let part = sys::part_path(dest_dir, wanted_name.as_ref());
    let res = recover_entries(&data, &part);
    match res {
        Ok((recovered, skipped)) => {
            if recovered == 0 {
                let _ = fs::remove_file(&part);
                return Err("No readable entries could be found in this zip".into());
            }
            let out_name = name::free_in(dest_dir, wanted_name.as_ref(), false);
            let output = dest_dir.join(out_name);
            if let Err(e) = sys::rename_new(&part, &output) {
                let _ = fs::remove_file(&part);
                return Err(crate::job::words(&e));
            }
            Ok(RepairReport {
                output,
                recovered,
                skipped,
            })
        }
        Err(e) => {
            let _ = fs::remove_file(&part);
            Err(e)
        }
    }
}

fn recover_entries(data: &[u8], out_part: &Path) -> Result<(usize, usize), String> {
    let file = File::create_new(out_part).map_err(|e| crate::job::words(&e))?;
    let mut writer = zip::ZipWriter::new(file);
    let mut recovered = 0usize;
    let mut skipped = 0usize;
    let mut pos = 0usize;
    while pos + 30 <= data.len() {
        let Some(rel) = data[pos..].windows(4).position(|w| w == LFH_SIG) else {
            break;
        };
        pos += rel;
        if pos + 30 > data.len() {
            break;
        }
        let header = &data[pos..pos + 30];
        let flags = u16::from_le_bytes([header[6], header[7]]);
        let method = u16::from_le_bytes([header[8], header[9]]);
        let mtime = u16::from_le_bytes([header[10], header[11]]);
        let mdate = u16::from_le_bytes([header[12], header[13]]);
        let crc = u32::from_le_bytes([header[14], header[15], header[16], header[17]]);
        let comp = u32::from_le_bytes([header[18], header[19], header[20], header[21]]) as usize;
        let name_len = u16::from_le_bytes([header[26], header[27]]) as usize;
        let extra_len = u16::from_le_bytes([header[28], header[29]]) as usize;
        let data_start = pos + 30 + name_len + extra_len;
        if data_start > data.len() {
            skipped += 1;
            pos += 4;
            continue;
        }
        let raw_name = &data[pos + 30..pos + 30 + name_len];
        let Some(safe_path) = safety::inside(raw_name) else {
            skipped += 1;
            pos = data_start;
            continue;
        };
        if safe_path.as_os_str().is_empty() || (flags & 1) != 0 {
            skipped += 1;
            pos = data_start;
            continue;
        }
        let is_dir = raw_name.ends_with(b"/");
        let (payload, next_pos, expected_crc) = slice_payload(data, data_start, flags, comp, crc);
        if write_recovered(
            &mut writer,
            &safe_path,
            is_dir,
            method,
            mtime,
            mdate,
            payload,
            expected_crc,
        ) {
            recovered += 1;
        } else {
            skipped += 1;
        }
        pos = next_pos.max(pos + 4);
    }
    let f = writer.finish().map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| crate::job::words(&e))?;
    Ok((recovered, skipped))
}

fn slice_payload(
    data: &[u8],
    data_start: usize,
    flags: u16,
    comp: usize,
    crc: u32,
) -> (&[u8], usize, Option<u32>) {
    if (flags & 0x0008) == 0
        && comp > 0
        && comp != u32::MAX as usize
        && data_start + comp <= data.len()
    {
        return (
            &data[data_start..data_start + comp],
            data_start + comp,
            Some(crc),
        );
    }
    let mut end = data_start;
    while end + 4 <= data.len() {
        let sig = &data[end..end + 4];
        if sig == DD_SIG && end + 16 <= data.len() {
            let dd_crc =
                u32::from_le_bytes([data[end + 4], data[end + 5], data[end + 6], data[end + 7]]);
            return (&data[data_start..end], end + 16, Some(dd_crc));
        }
        if sig == LFH_SIG || sig == CD_SIG || sig == EOCD_SIG {
            return (&data[data_start..end], end, (crc != 0).then_some(crc));
        }
        end += 1;
    }
    (&data[data_start..], data.len(), (crc != 0).then_some(crc))
}

#[allow(clippy::too_many_arguments)]
fn write_recovered(
    writer: &mut zip::ZipWriter<File>,
    path: &Path,
    is_dir: bool,
    method: u16,
    mtime: u16,
    mdate: u16,
    payload: &[u8],
    expected_crc: Option<u32>,
) -> bool {
    let mut opts = zip::write::SimpleFileOptions::default();
    let yr = ((mdate >> 9) & 0x7f) + 1980;
    let mo = ((mdate >> 5) & 0x0f) as u8;
    let dy = (mdate & 0x1f) as u8;
    let hr = ((mtime >> 11) & 0x1f) as u8;
    let mn = ((mtime >> 5) & 0x3f) as u8;
    let sc = ((mtime & 0x1f) * 2) as u8;
    if let Ok(dt) = zip::DateTime::from_date_and_time(yr, mo, dy, hr, mn, sc) {
        opts = opts.last_modified_time(dt);
    }
    let name = path.to_string_lossy();
    if is_dir {
        return writer.add_directory(name, opts).is_ok();
    }
    let plain = match method {
        0 => payload.to_vec(),
        8 => {
            let mut out = Vec::new();
            let mut dec = flate2::read::DeflateDecoder::new(payload);
            let read = (&mut dec).take(MAX_REPAIR_ENTRY + 1).read_to_end(&mut out);
            if out.len() as u64 > MAX_REPAIR_ENTRY || (read.is_err() && out.is_empty()) {
                return false;
            }
            out
        }
        _ => return false,
    };
    if let Some(want) = expected_crc {
        let mut c = flate2::Crc::new();
        c.update(&plain);
        if want != 0 && c.sum() != want {
            return false;
        }
    }
    writer.start_file(name, opts).is_ok() && writer.write_all(&plain).is_ok()
}
