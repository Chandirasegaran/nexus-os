//! Format detection, split-volume pairing, and glob filtering for archives.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// Writable archive formats that NexusOS can create and convert to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    SevenZ,
    TarGz,
    TarXz,
    TarZst,
}

impl Format {
    pub const ALL: [Format; 5] = [
        Format::Zip,
        Format::SevenZ,
        Format::TarGz,
        Format::TarXz,
        Format::TarZst,
    ];

    pub fn ending(self) -> &'static str {
        match self {
            Format::Zip => ".zip",
            Format::SevenZ => ".7z",
            Format::TarGz => ".tar.gz",
            Format::TarXz => ".tar.xz",
            Format::TarZst => ".tar.zst",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Zip => "zip",
            Format::SevenZ => "7z",
            Format::TarGz => "tar.gz",
            Format::TarXz => "tar.xz",
            Format::TarZst => "tar.zst",
        }
    }

    pub fn supports_password(self) -> bool {
        matches!(self, Format::Zip | Format::SevenZ)
    }

    pub fn supports_hidden_names(self) -> bool {
        matches!(self, Format::SevenZ)
    }

    pub fn supports_solid(self) -> bool {
        matches!(self, Format::SevenZ)
    }

    pub fn supports_comment(self) -> bool {
        matches!(self, Format::Zip)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Packed {
    Gz,
    Bz2,
    Xz,
    Zst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolKind {
    Rar,
    Iso,
    Deb,
    Rpm,
    Cab,
    Lzh,
    Arj,
    /// A split zip or 7z, which only the 7z helper reads.
    Split,
}

impl ToolKind {
    /// Whether `bsdtar` reads it.
    pub(crate) fn streams(self) -> bool {
        !matches!(self, ToolKind::Arj | ToolKind::Split)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Holds {
    Zip,
    SevenZ,
    Tar(Option<Packed>),
    Single(Packed),
    Tool(ToolKind),
}

impl Holds {
    pub(crate) fn is_writable(self) -> bool {
        matches!(self, Holds::Zip | Holds::SevenZ | Holds::Tar(_))
            && self != Holds::Tar(Some(Packed::Bz2))
    }
}

/// Strip `.001`..`.999` suffix if present, returning `(base_name, volume_index)`.
pub(crate) fn split_part(file_name: &OsStr) -> Option<(OsString, u32)> {
    let b = file_name.as_bytes();
    if b.len() < 5 || b[b.len() - 4] != b'.' {
        return None;
    }
    let tail = &b[b.len() - 3..];
    if !tail.iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let num: u32 = std::str::from_utf8(tail).ok()?.parse().ok()?;
    if num == 0 {
        return None;
    }
    let base = OsString::from_vec(b[..b.len() - 4].to_vec());
    Some((base, num))
}

/// Strip `.part1.rar`, `.part01.rar`, etc., returning base stem if multi-part RAR.
fn rar_part_stem(lower: &[u8], orig: &[u8]) -> Option<OsString> {
    if !lower.ends_with(b".rar") {
        return None;
    }
    let without_rar = &lower[..lower.len() - 4];
    let dot = without_rar.iter().rposition(|&c| c == b'.')?;
    let part = &without_rar[dot + 1..];
    let digits = part.strip_prefix(b"part")?;
    if digits.is_empty() || !digits.iter().all(|c| c.is_ascii_digit()) || dot == 0 {
        return None;
    }
    Some(OsString::from_vec(orig[..dot].to_vec()))
}

/// What the name says it is, and the name without that ending.
pub(crate) fn kind(file_name: &OsStr) -> Option<(Holds, OsString)> {
    // Handle `.zip.001`, `.7z.001`, `.tar.zst.001`, etc.
    if let Some((base, _)) = split_part(file_name)
        && let Some((holds, stem)) = kind_inner(&base)
    {
        return Some((holds, stem));
    }
    kind_inner(file_name)
}

fn kind_inner(file_name: &OsStr) -> Option<(Holds, OsString)> {
    use Packed::*;
    use ToolKind::*;
    let bytes = file_name.as_bytes();
    let lower = bytes.to_ascii_lowercase();
    if let Some(stem) = rar_part_stem(&lower, bytes) {
        return Some((Holds::Tool(Rar), stem));
    }
    let all: [(&str, Holds); 25] = [
        (".tar.gz", Holds::Tar(Some(Gz))),
        (".tar.bz2", Holds::Tar(Some(Bz2))),
        (".tar.xz", Holds::Tar(Some(Xz))),
        (".tar.zst", Holds::Tar(Some(Zst))),
        (".tgz", Holds::Tar(Some(Gz))),
        (".tbz2", Holds::Tar(Some(Bz2))),
        (".tbz", Holds::Tar(Some(Bz2))),
        (".txz", Holds::Tar(Some(Xz))),
        (".tzst", Holds::Tar(Some(Zst))),
        (".tar", Holds::Tar(None)),
        (".rar", Holds::Tool(Rar)),
        (".zip", Holds::Zip),
        (".jar", Holds::Zip),
        (".7z", Holds::SevenZ),
        (".iso", Holds::Tool(Iso)),
        (".deb", Holds::Tool(Deb)),
        (".rpm", Holds::Tool(Rpm)),
        (".cab", Holds::Tool(Cab)),
        (".lzh", Holds::Tool(Lzh)),
        (".lha", Holds::Tool(Lzh)),
        (".arj", Holds::Tool(Arj)),
        (".gz", Holds::Single(Gz)),
        (".bz2", Holds::Single(Bz2)),
        (".xz", Holds::Single(Xz)),
        (".zst", Holds::Single(Zst)),
    ];
    all.iter().find_map(|(end, kind)| {
        let n = lower.len().checked_sub(end.len())?;
        (n > 0 && lower.ends_with(end.as_bytes())).then(|| {
            (
                *kind,
                OsString::from_vec(bytes[..n].to_vec()),
            )
        })
    })
}

/// The name without its archive ending.
pub fn stem(file_name: &OsStr) -> OsString {
    kind(file_name).map_or_else(|| file_name.to_owned(), |k| k.1)
}

/// Whether "Extract" is offered for this name.
pub fn can_extract(file_name: &OsStr) -> bool {
    kind(file_name).is_some()
}

/// Whether entries can be added, deleted, or renamed inside this archive.
pub fn is_writable(file_name: &OsStr) -> bool {
    if split_part(file_name).is_some() {
        return false;
    }
    kind(file_name).is_some_and(|(h, _)| h.is_writable())
}

/// Collect ordered split volume files if `archive` is part of a split set.
/// Returns `vec![archive]` for single-file archives.
pub(crate) fn collect_volumes(archive: &Path) -> Vec<PathBuf> {
    let Some(name) = archive.file_name() else {
        return vec![archive.to_path_buf()];
    };
    let dir = archive.parent().unwrap_or(Path::new("."));
    if let Some((base, _)) = split_part(name) {
        let mut vols = Vec::new();
        for idx in 1..=999u32 {
            let mut candidate = base.clone();
            candidate.push(format!(".{idx:03}"));
            let p = dir.join(&candidate);
            if p.is_file() {
                vols.push(p);
            } else {
                break;
            }
        }
        if !vols.is_empty() {
            return vols;
        }
    }
    let lower = name.as_bytes().to_ascii_lowercase();
    if let Some(stem) = rar_part_stem(&lower, name.as_bytes())
        && let Ok(entries) = fs::read_dir(dir)
    {
        let prefix = stem.as_bytes().to_ascii_lowercase();
        let mut found: Vec<(u32, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let n = p.file_name()?.as_bytes();
                let l = n.to_ascii_lowercase();
                if l.starts_with(&prefix) && l.ends_with(b".rar") {
                    let rest = &l[prefix.len()..l.len() - 4];
                    let num = rest.strip_prefix(b".part")?.iter().fold(0u32, |a, b| {
                        a.saturating_mul(10).saturating_add(u32::from(b.saturating_sub(b'0')))
                    });
                    return Some((num, p));
                }
                None
            })
            .collect();
        found.sort_by_key(|(n, _)| *n);
        if !found.is_empty() {
            return found.into_iter().map(|(_, p)| p).collect();
        }
    }
    if lower.ends_with(b".zip") {
        let stem = &name.as_bytes()[..name.as_bytes().len() - 4];
        let mut vols = Vec::new();
        for idx in 1..=99u32 {
            let mut v = stem.to_vec();
            v.extend_from_slice(format!(".z{idx:02}").as_bytes());
            let p = dir.join(OsString::from_vec(v));
            if p.is_file() {
                vols.push(p);
            } else {
                break;
            }
        }
        if !vols.is_empty() {
            // The .zip comes first: it is what the helper is given.
            vols.insert(0, archive.to_path_buf());
            return vols;
        }
    }
    vec![archive.to_path_buf()]
}

/// Simple glob matching supporting `*` and `?`.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut match_ti) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi].eq_ignore_ascii_case(&t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            match_ti = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Whether `rel` passes `include` and `exclude` glob filters.
pub fn passes_filters(rel: &Path, include: &[String], exclude: &[String]) -> bool {
    let full = rel.to_string_lossy();
    let name = rel.file_name().unwrap_or_default().to_string_lossy();
    let matches_any = |pats: &[String]| {
        pats.iter().filter(|p| !p.trim().is_empty()).any(|pat| {
            let pat = pat.trim();
            if pat.contains('/') {
                glob_match(pat, &full)
            } else {
                glob_match(pat, &name) || full.split('/').any(|part| glob_match(pat, part))
            }
        })
    };
    if !include.is_empty() && include.iter().any(|p| !p.trim().is_empty()) && !matches_any(include) {
        return false;
    }
    !matches_any(exclude)
}
