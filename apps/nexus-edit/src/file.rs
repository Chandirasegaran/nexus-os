//! Reading and writing a text file without changing anything that was not
//! typed: its encoding, its byte order mark, its line ends and whether the
//! last line has one.

use ropey::{Rope, RopeBuilder};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// Above this the content is not hashed to notice changes, only its stamp.
const HASH_UP_TO: u64 = 32 << 20;
const BLOCK: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Windows1252,
}

impl Encoding {
    pub const ALL: [Self; 5] = [
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Windows1252,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 with mark",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Windows1252 => "Windows-1252",
        }
    }

    fn mark(self) -> &'static [u8] {
        match self {
            Self::Utf8Bom => &[0xEF, 0xBB, 0xBF],
            Self::Utf16Le => &[0xFF, 0xFE],
            Self::Utf16Be => &[0xFE, 0xFF],
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Eol {
    Lf,
    CrLf,
    Cr,
    /// Both kinds: the returns stay in the text as they are.
    Mixed,
}

impl Eol {
    pub fn name(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
            Self::Mixed => "Mixed line ends",
        }
    }

    /// What a new line is written as in the text held in memory.
    pub fn typed(self) -> &'static str {
        if self == Self::Mixed { "\r\n" } else { "\n" }
    }
}

/// Why a file must not be edited as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfit {
    /// Some bytes are no letters in the encoding: saving would lose them.
    Bytes,
    /// It holds zero bytes: not a text file.
    Binary,
}

/// What a file looked like on disk.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Stamp {
    pub len: u64,
    pub mtime: i64,
    pub nanos: i64,
    pub ino: u64,
    pub hash: Option<[u8; 32]>,
}

impl Stamp {
    fn of(m: &std::fs::Metadata) -> Self {
        Self {
            len: m.len(),
            mtime: m.mtime(),
            nanos: m.mtime_nsec(),
            ino: m.ino(),
            hash: None,
        }
    }

    /// Whether the file at `path` still holds what this stamp was taken from.
    /// Only reads it when the times differ.
    pub fn same(&self, path: &Path) -> io::Result<bool> {
        let now = Self::of(&std::fs::metadata(path)?);
        if (now.len, now.mtime, now.nanos, now.ino) == (self.len, self.mtime, self.nanos, self.ino)
        {
            return Ok(true);
        }
        match self.hash {
            Some(h) if now.len == self.len => Ok(hash(File::open(path)?)? == h),
            _ => Ok(false),
        }
    }
}

pub fn hash(mut from: impl Read) -> io::Result<[u8; 32]> {
    let mut h = Sha256::new();
    let mut block = vec![0; 1 << 16];
    loop {
        match from.read(&mut block)? {
            0 => return Ok(h.finalize().into()),
            n => h.update(&block[..n]),
        }
    }
}

pub struct Loaded {
    pub rope: Rope,
    pub encoding: Encoding,
    pub eol: Eol,
    pub unfit: Option<Unfit>,
    pub stamp: Stamp,
}

/// Turn `from` into text, block by block. `false` when bytes did not fit.
fn decode(mut from: impl Read, encoding: Encoding, mut to: impl FnMut(&str)) -> io::Result<bool> {
    let mut fits = true;
    let mut block = vec![0u8; BLOCK + 8];
    // Bytes of a letter cut in two by the end of a block.
    let mut held = 0;
    let mut first = true;
    let mut high: Option<u16> = None;
    let mut wide = String::new();
    loop {
        let n = from.read(&mut block[held..BLOCK])?;
        let end = held + n;
        if first && end < 3 && n > 0 {
            held = end;
            continue;
        }
        let mut bytes = &block[..end];
        if first {
            bytes = bytes.strip_prefix(encoding.mark()).unwrap_or(bytes);
            first = false;
        }
        let used = match encoding {
            Encoding::Utf8 | Encoding::Utf8Bom => {
                let mut rest = bytes;
                loop {
                    match std::str::from_utf8(rest) {
                        Ok(s) => {
                            to(s);
                            rest = &[];
                        }
                        Err(e) => {
                            let (good, bad) = rest.split_at(e.valid_up_to());
                            to(std::str::from_utf8(good).unwrap_or_default());
                            match e.error_len() {
                                Some(len) => {
                                    fits = false;
                                    to("\u{FFFD}");
                                    rest = &bad[len..];
                                    continue;
                                }
                                None if n == 0 => {
                                    fits = false;
                                    to("\u{FFFD}");
                                    rest = &[];
                                }
                                None => rest = bad,
                            }
                        }
                    }
                    break;
                }
                bytes.len() - rest.len()
            }
            Encoding::Windows1252 => {
                let (s, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes);
                to(&s);
                bytes.len()
            }
            Encoding::Utf16Le | Encoding::Utf16Be => {
                wide.clear();
                for &pair in bytes.as_chunks::<2>().0 {
                    let unit = if encoding == Encoding::Utf16Le {
                        u16::from_le_bytes(pair)
                    } else {
                        u16::from_be_bytes(pair)
                    };
                    if let Some(h) = high.take() {
                        if (0xDC00..0xE000).contains(&unit) {
                            let c = 0x10000
                                + ((u32::from(h) - 0xD800) << 10)
                                + (u32::from(unit) - 0xDC00);
                            wide.push(char::from_u32(c).unwrap_or('\u{FFFD}'));
                            continue;
                        }
                        fits = false;
                        wide.push('\u{FFFD}');
                    }
                    if (0xD800..0xDC00).contains(&unit) {
                        high = Some(unit);
                    } else if let Some(c) = char::from_u32(unit.into()) {
                        wide.push(c);
                    } else {
                        fits = false;
                        wide.push('\u{FFFD}');
                    }
                }
                to(&wide);
                bytes.len() / 2 * 2
            }
        };
        let left = bytes.len() - used;
        if n == 0 {
            if left > 0 || high.is_some() {
                fits = false;
                to("\u{FFFD}");
            }
            return Ok(fits);
        }
        let at = end - left;
        block.copy_within(at..end, 0);
        held = left;
    }
}

#[derive(Default)]
struct Seen {
    crlf: u64,
    lf: u64,
    cr: u64,
    zero: bool,
    /// Letters beyond ASCII that were read properly.
    wide: bool,
    last_cr: bool,
}

impl Seen {
    fn look(&mut self, s: &str) {
        for &b in s.as_bytes() {
            match b {
                b'\n' if self.last_cr => self.crlf += 1,
                b'\n' => self.lf += 1,
                _ => {
                    if self.last_cr {
                        self.cr += 1;
                    }
                    self.zero |= b == 0;
                }
            }
            self.last_cr = b == b'\r';
        }
        if !self.wide && !s.is_ascii() {
            self.wide = s.chars().any(|c| !c.is_ascii() && c != '\u{FFFD}');
        }
    }

    fn eol(&self) -> Eol {
        let cr = self.cr + u64::from(self.last_cr);
        match (self.lf, self.crlf, cr) {
            (_, 0, 0) => Eol::Lf,
            (0, _, 0) => Eol::CrLf,
            (0, 0, _) => Eol::Cr,
            // Returns alone inside lines do not make the ends mixed.
            (_, 0, _) => Eol::Lf,
            _ => Eol::Mixed,
        }
    }
}

fn marked(path: &Path) -> io::Result<Option<Encoding>> {
    let mut head = [0u8; 3];
    let mut f = File::open(path)?;
    let mut n = 0;
    while n < 3 {
        match f.read(&mut head[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok([Encoding::Utf8Bom, Encoding::Utf16Le, Encoding::Utf16Be]
        .into_iter()
        .find(|e| head[..n].starts_with(e.mark())))
}

/// Read `path`. `forced` is the encoding the user picked. `early` is given the
/// beginning of a long file before the rest is read.
pub fn load(
    path: &Path,
    forced: Option<Encoding>,
    mut early: impl FnMut(&str),
) -> io::Result<Loaded> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(io::Error::other("not an ordinary file"));
    }
    let mut stamp = Stamp::of(&meta);
    let mut encoding = match forced {
        Some(e) => e,
        None => marked(path)?.unwrap_or(Encoding::Utf8),
    };
    let mut seen;
    let fits;
    let mut shown = meta.len() < 4 << 20;
    loop {
        seen = Seen::default();
        let ok = decode(File::open(path)?, encoding, |s| {
            seen.look(s);
            if !shown && !s.is_empty() {
                shown = true;
                let mut end = s.len().min(64 << 10);
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                early(&s[..end]);
            }
        })?;
        // Not UTF-8 anywhere beyond ASCII: an old Windows file.
        if !ok && forced.is_none() && encoding == Encoding::Utf8 && !seen.wide && !seen.zero {
            encoding = Encoding::Windows1252;
            continue;
        }
        fits = ok;
        break;
    }
    let eol = seen.eol();
    let mut build = RopeBuilder::new();
    let mut pending_cr = false;
    let mut text = String::new();
    decode(File::open(path)?, encoding, |s| match eol {
        Eol::Lf | Eol::Mixed => build.append(s),
        Eol::Cr => {
            text.clear();
            text.extend(s.chars().map(|c| if c == '\r' { '\n' } else { c }));
            build.append(&text);
        }
        Eol::CrLf => {
            if s.is_empty() {
                return;
            }
            // In a CRLF file every return stands before a line feed.
            text.clear();
            if pending_cr && !s.starts_with('\n') {
                text.push('\r');
            }
            text.extend(s.chars().filter(|&c| c != '\r'));
            pending_cr = s.ends_with('\r');
            build.append(&text);
        }
    })?;
    let rope = build.finish();
    if meta.len() <= HASH_UP_TO || std::fs::OpenOptions::new().write(true).open(path).is_err() {
        stamp.hash = Some(hash(File::open(path)?)?);
    }
    Ok(Loaded {
        rope,
        encoding,
        eol,
        unfit: if seen.zero && !matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be) {
            Some(Unfit::Binary)
        } else if !fits {
            Some(Unfit::Bytes)
        } else {
            None
        },
        stamp,
    })
}

/// The first letter the encoding has no byte for.
pub fn cannot_write(rope: &Rope, encoding: Encoding) -> Option<char> {
    if encoding != Encoding::Windows1252 {
        return None;
    }
    rope.chunks().find_map(|c| {
        if c.is_ascii() || !encoding_rs::WINDOWS_1252.encode(c).2 {
            return None;
        }
        c.chars().find(|c| {
            encoding_rs::WINDOWS_1252
                .encode(c.encode_utf8(&mut [0; 4]))
                .2
        })
    })
}

/// The bytes of the file for this text.
pub fn encode(rope: &Rope, encoding: Encoding, eol: Eol, out: &mut dyn Write) -> io::Result<()> {
    if let Some(c) = cannot_write(rope, encoding) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("“{c}” cannot be written in {}", encoding.name()),
        ));
    }
    out.write_all(encoding.mark())?;
    let mut line = String::new();
    for chunk in rope.chunks() {
        let s: &str = match eol {
            Eol::Lf | Eol::Mixed => chunk,
            Eol::CrLf | Eol::Cr => {
                line.clear();
                let end = if eol == Eol::Cr { "\r" } else { "\r\n" };
                for (i, part) in chunk.split('\n').enumerate() {
                    if i > 0 {
                        line.push_str(end);
                    }
                    line.push_str(part);
                }
                &line
            }
        };
        match encoding {
            Encoding::Utf8 | Encoding::Utf8Bom => out.write_all(s.as_bytes())?,
            Encoding::Windows1252 => out.write_all(&encoding_rs::WINDOWS_1252.encode(s).0)?,
            Encoding::Utf16Le => {
                for u in s.encode_utf16() {
                    out.write_all(&u.to_le_bytes())?;
                }
            }
            Encoding::Utf16Be => {
                for u in s.encode_utf16() {
                    out.write_all(&u.to_be_bytes())?;
                }
            }
        }
    }
    Ok(())
}
