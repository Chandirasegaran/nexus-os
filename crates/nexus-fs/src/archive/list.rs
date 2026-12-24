//! Read-only listing of archive contents across all supported formats.

use super::formats::{self, Holds, Packed, ToolKind};
use super::repair;
use super::safety::{self, SplitReader};
use super::tools::{self, ToolEntry};
use super::unpack;
use crate::job::words;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const MOST_LISTED: usize = 100_000;

/// One thing in an archive, with the name it would have when unpacked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub path: PathBuf,
    pub size: u64,
    pub packed: Option<u64>,
    pub crc32: Option<u32>,
    /// Seconds since 1970.
    pub mtime: Option<i64>,
    pub dir: bool,
    pub encrypted: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub items: Vec<Listed>,
    /// Some of it needs a password.
    pub locked: bool,
    /// Names that point outside and will never be unpacked.
    pub refused: usize,
    /// There is more than can be shown.
    pub cut: bool,
    /// Embedded archive comment (for ZIP).
    pub comment: Option<String>,
    /// Whether entries can be added, deleted, or renamed inside this archive.
    pub writable: bool,
    /// Number of volume files (1 for normal archive, >1 for split volumes).
    pub volumes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListError {
    /// The names themselves are encrypted.
    Password {
        wrong: bool,
    },
    Other(String),
}

impl From<io::Error> for ListError {
    fn from(e: io::Error) -> Self {
        ListError::Other(words(&e))
    }
}

impl Listing {
    /// Take `item` under the name it unpacks to; `false` when no more fits.
    fn add(&mut self, raw: &[u8], item: Listed) -> bool {
        if self.items.len() >= MOST_LISTED {
            self.cut = true;
            return false;
        }
        self.locked |= item.encrypted;
        match safety::inside(raw) {
            None => self.refused += 1,
            Some(path) if path.as_os_str().is_empty() => {}
            Some(path) => self.items.push(Listed { path, ..item }),
        }
        true
    }

    fn tar(&mut self, from: Box<dyn Read + '_>, stop: &AtomicBool) -> io::Result<()> {
        let mut tar = tar::Archive::new(from);
        for entry in tar.entries()? {
            let entry = entry?;
            let kind = entry.header().entry_type();
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if kind.is_pax_global_extensions() {
                continue;
            }
            let mtime = entry.header().mtime().ok().map(|t| t as i64);
            let item = Listed {
                path: PathBuf::new(),
                size: entry.size(),
                packed: None,
                crc32: None,
                mtime,
                dir: kind.is_dir(),
                encrypted: false,
            };
            if !self.add(&entry.path_bytes(), item) {
                break;
            }
        }
        Ok(())
    }

    fn take_tool_entries(&mut self, entries: Vec<ToolEntry>) {
        for e in entries {
            let item = Listed {
                path: PathBuf::new(),
                size: e.size,
                packed: e.packed,
                crc32: e.crc32,
                mtime: None,
                dir: e.dir,
                encrypted: e.encrypted,
            };
            if !self.add(&e.path, item) {
                break;
            }
        }
    }
}

pub(crate) fn unpacked(
    file: impl Read + 'static,
    how: Option<Packed>,
) -> io::Result<Box<dyn Read>> {
    let file = BufReader::new(file);
    Ok(match how {
        None => Box::new(file),
        Some(Packed::Gz) => Box::new(flate2::read::MultiGzDecoder::new(file)),
        Some(Packed::Bz2) => Box::new(bzip2::read::MultiBzDecoder::new(file)),
        Some(Packed::Xz) => Box::new(lzma_rust2::XzReader::new(file, true)),
        Some(Packed::Zst) => Box::new(zstd::stream::read::Decoder::with_buffer(file)?),
    })
}

fn open_stream(volumes: &[PathBuf]) -> io::Result<Box<dyn Read>> {
    if volumes.len() <= 1 {
        Ok(Box::new(File::open(&volumes[0])?))
    } else {
        Ok(Box::new(SplitReader::open(volumes)?))
    }
}

/// What is in `archive`, without writing anything. `stop` ends it early.
pub fn list(
    archive: &Path,
    password: Option<&str>,
    stop: &AtomicBool,
) -> Result<Listing, ListError> {
    let file_name = archive.file_name().unwrap_or_default();
    let (kind, stem) = formats::kind(file_name)
        .ok_or_else(|| ListError::Other("This is not an archive it knows".into()))?;
    let volumes = formats::collect_volumes(archive);
    let mut all = Listing {
        writable: formats::is_writable(file_name) && volumes.len() == 1,
        volumes: volumes.len(),
        ..Listing::default()
    };
    match kind {
        Holds::Tar(how) => all.tar(unpacked(open_stream(&volumes)?, how)?, stop)?,
        Holds::Single(_) => {
            let meta = archive.metadata()?;
            let item = Listed {
                path: PathBuf::new(),
                size: 0,
                packed: Some(meta.len()),
                crc32: None,
                mtime: Some(meta.mtime()),
                dir: false,
                encrypted: false,
            };
            all.add(stem.as_bytes(), item);
        }
        Holds::Zip => list_zip(&volumes, &mut all)?,
        Holds::SevenZ => list_seven(&volumes, password, &mut all)?,
        Holds::Tool(tool_kind) => list_tool(tool_kind, &volumes, password, stop, &mut all)?,
    }
    if stop.load(Ordering::Relaxed) {
        return Err(ListError::Other("Stopped".into()));
    }
    Ok(all)
}

fn list_zip(volumes: &[PathBuf], all: &mut Listing) -> Result<(), ListError> {
    let other = |e: String| ListError::Other(e);
    if volumes.len() == 1 {
        all.comment = repair::read_zip_comment(&volumes[0]).ok().flatten();
    }
    let mut zip = if volumes.len() > 1
        && formats::split_part(volumes[0].file_name().unwrap_or_default()).is_none()
    {
        let entries = tools::sevenz_list(volumes, None).map_err(other)?;
        all.take_tool_entries(entries);
        return Ok(());
    } else {
        zip::ZipArchive::new(safety::open_zip_stream(volumes)?).map_err(|e| other(e.to_string()))?
    };
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i).map_err(|e| other(e.to_string()))?;
        let mtime = f.last_modified().and_then(safety::zip_time);
        let encrypted = f.encrypted();
        let packed = Some(f.compressed_size());
        let crc = Some(f.crc32());
        let item = Listed {
            path: PathBuf::new(),
            size: f.size(),
            packed,
            crc32: crc,
            mtime,
            dir: f.is_dir(),
            encrypted,
        };
        if !all.add(&safety::zip_name(&f), item) {
            break;
        }
    }
    Ok(())
}

fn list_seven(
    volumes: &[PathBuf],
    password: Option<&str>,
    all: &mut Listing,
) -> Result<(), ListError> {
    if volumes.len() > 1 {
        return match tools::sevenz_list(volumes, password) {
            Ok(entries) => {
                all.take_tool_entries(entries);
                Ok(())
            }
            Err(e) if e == "PASSWORD" => Err(ListError::Password {
                wrong: password.is_some(),
            }),
            Err(e) => Err(ListError::Other(e)),
        };
    }
    use sevenz_rust2::{ArchiveReader, Error, Password};
    let key = password.map_or_else(Password::empty, Password::new);
    let reader = ArchiveReader::open(&volumes[0], key).map_err(|e| match e {
        Error::PasswordRequired => ListError::Password { wrong: false },
        _ if password.is_some() => ListError::Password { wrong: true },
        Error::MaybeBadPassword(_) => ListError::Password { wrong: false },
        e => ListError::Other(e.to_string()),
    })?;
    all.locked = password.is_some() || is_locked(reader.archive());
    for f in &reader.archive().files {
        if f.is_anti_item {
            continue;
        }
        let crc = f.has_crc.then_some(f.crc as u32);
        let item = Listed {
            path: PathBuf::new(),
            size: f.size,
            packed: None,
            crc32: crc,
            mtime: None,
            dir: f.is_directory,
            encrypted: false,
        };
        if !all.add(f.name.as_bytes(), item) {
            break;
        }
    }
    Ok(())
}

/// Whether anything in a 7z was written through its cipher.
pub(crate) fn is_locked(archive: &sevenz_rust2::Archive) -> bool {
    use sevenz_rust2::EncoderMethod;
    let mut coders = archive.blocks.iter().flat_map(|b| &b.coders);
    coders.any(|c| c.encoder_method_id() == EncoderMethod::ID_AES256_SHA256)
}

const TOOL_BROKEN: &str = "This archive is damaged, protected by a password, or unsupported";

fn list_tool(
    kind: ToolKind,
    volumes: &[PathBuf],
    password: Option<&str>,
    stop: &AtomicBool,
    all: &mut Listing,
) -> Result<(), ListError> {
    if kind.streams()
        && password.is_none()
        && let Ok(mut tool) = tools::bsdtar_stream(volumes)
        && let Some(out) = tool.stdout.take()
    {
        let read = all.tar(Box::new(BufReader::new(out)), stop);
        if read.is_err() || all.cut {
            let _ = tool.kill();
        }
        let status = tool.wait()?;
        // It can leave out everything and still call that a success.
        let any = all.refused > 0 || !all.items.is_empty();
        if read.is_ok() && any && (status.success() || all.cut) {
            return Ok(());
        }
        // Reset any partial entries before fallback.
        all.items.clear();
        all.refused = 0;
    }
    let res = match kind {
        ToolKind::Rar => tools::lsar_list(volumes, password),
        _ => tools::sevenz_list(volumes, password),
    };
    match res {
        Ok(entries) => {
            all.take_tool_entries(entries);
            Ok(())
        }
        Err(e) if e == "PASSWORD" && kind == ToolKind::Rar => {
            Err(ListError::Other(unpack::RAR_LOCKED.into()))
        }
        Err(e) if e == "PASSWORD" => Err(ListError::Password {
            wrong: password.is_some(),
        }),
        Err(e) if !e.is_empty() => Err(ListError::Other(e)),
        Err(_) => Err(ListError::Other(TOOL_BROKEN.into())),
    }
}
