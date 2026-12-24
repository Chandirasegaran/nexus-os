//! Pure music-app logic without any UI toolkit types.

use crate::library::Track;
use crate::player::PRESETS;
use crate::playlist;
use crate::tags;
use std::cmp::Ordering;
use std::ops::Range;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Title,
    Artist,
    Album,
    Time,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenTarget {
    Audio(PathBuf),
    Playlist(PathBuf),
}

/// Sort track indices by column and direction.
pub fn sort_tracks(tracks: &[Track], ids: &mut [u32], sort: Sort, asc: bool) {
    ids.sort_by(|&a, &b| {
        let (x, y) = (&tracks[a as usize], &tracks[b as usize]);
        let ord = match sort {
            Sort::Title => x.title.to_lowercase().cmp(&y.title.to_lowercase()),
            Sort::Artist => x
                .artist_name()
                .to_lowercase()
                .cmp(&y.artist_name().to_lowercase()),
            Sort::Album => x
                .album_name()
                .to_lowercase()
                .cmp(&y.album_name().to_lowercase()),
            Sort::Time => x.ms.cmp(&y.ms),
        };
        let ord = if asc { ord } else { ord.reverse() };
        ord.then_with(|| x.title.to_lowercase().cmp(&y.title.to_lowercase()))
    });
}

/// Format milliseconds as `m:ss` or `h:mm:ss`.
pub fn format_ms(ms: u32) -> String {
    let total = ms / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Summarize count and total duration for a view header.
pub fn song_summary(tracks: &[Track], ids: &[u32]) -> String {
    let n = ids.len();
    let count = if n == 1 {
        "1 song".to_owned()
    } else {
        format!("{n} songs")
    };
    if n == 0 {
        return count;
    }
    let total_ms: u64 = ids.iter().map(|&i| u64::from(tracks[i as usize].ms)).sum();
    let mins = (total_ms + 30_000) / 60_000;
    if mins == 0 {
        format!("{count}, under 1 min")
    } else if mins == 1 {
        format!("{count}, 1 min")
    } else {
        format!("{count}, {mins} min")
    }
}

/// Compute which fixed-height rows are visible in the viewport, plus top/bottom spacers.
pub fn visible_rows(
    scroll: f32,
    viewport_h: f32,
    row_h: f32,
    count: usize,
) -> (Range<usize>, f32, f32) {
    if count == 0 || row_h <= 0.0 {
        return (0..0, 0.0, 0.0);
    }
    let overscan = 4usize;
    let h = viewport_h.max(row_h);
    let top = (scroll.max(0.0) / row_h).floor() as usize;
    let bottom = ((scroll.max(0.0) + h) / row_h).ceil() as usize;
    let start = top.saturating_sub(overscan).min(count);
    let end = (bottom + overscan).min(count);
    let above = start as f32 * row_h;
    let below = count.saturating_sub(end) as f32 * row_h;
    (start..end, above, below)
}

/// Blend an extracted cover RGB colour gently into a base surface RGB colour.
pub fn tint_rgb(surface: [f32; 3], cover: [u8; 3], dark: bool) -> [f32; 3] {
    let weight = if dark { 0.22 } else { 0.14 };
    [0, 1, 2].map(|i| {
        let c = f32::from(cover[i]) / 255.0;
        (surface[i] * (1.0 - weight) + c * weight).clamp(0.0, 1.0)
    })
}

/// Index of the matching EQ preset, if any.
pub fn preset_index(eq: &[f32; 10]) -> Option<usize> {
    PRESETS
        .iter()
        .position(|(_, bands)| bands.iter().zip(eq).all(|(a, b)| (a - b).abs() < 0.05))
}

/// Parse a local path or `file://` URI from command line arguments.
pub fn resolve_arg(args: &[String]) -> Option<OpenTarget> {
    let raw = args.iter().find(|a| !a.starts_with("--"))?;
    let path = if let Some(rest) = raw.strip_prefix("file://") {
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        if !rest.starts_with('/') {
            return None;
        }
        let bytes = percent_encoding::percent_decode_str(rest).collect::<Vec<u8>>();
        PathBuf::from(String::from_utf8(bytes).ok()?)
    } else if raw.contains("://") {
        return None;
    } else {
        std::path::absolute(Path::new(raw)).ok()?
    };
    if playlist::is_playlist(&path) {
        Some(OpenTarget::Playlist(path))
    } else if tags::is_audio(&path) {
        Some(OpenTarget::Audio(path))
    } else {
        None
    }
}

/// Natural comparison so `track 2` comes before `track 10`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ra = a;
    let mut rb = b;
    while !ra.is_empty() && !rb.is_empty() {
        let da = ra.chars().next().is_some_and(|c| c.is_ascii_digit());
        let db = rb.chars().next().is_some_and(|c| c.is_ascii_digit());
        if da && db {
            let ea = ra.find(|c: char| !c.is_ascii_digit()).unwrap_or(ra.len());
            let eb = rb.find(|c: char| !c.is_ascii_digit()).unwrap_or(rb.len());
            let na: u128 = ra[..ea].parse().unwrap_or(u128::MAX);
            let nb: u128 = rb[..eb].parse().unwrap_or(u128::MAX);
            if na != nb {
                return na.cmp(&nb);
            }
            ra = &ra[ea..];
            rb = &rb[eb..];
        } else {
            let ca = ra.chars().next().unwrap();
            let cb = rb.chars().next().unwrap();
            let ord = ca.to_lowercase().cmp(cb.to_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
            ra = &ra[ca.len_utf8()..];
            rb = &rb[cb.len_utf8()..];
        }
    }
    ra.len().cmp(&rb.len())
}

/// Audio files in the same folder as `file`, sorted naturally.
pub fn folder_tracks(file: &Path) -> (Vec<PathBuf>, usize) {
    let Some(dir) = file.parent() else {
        return (vec![file.to_owned()], 0);
    };
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p == file
                || (tags::is_audio(p)
                    && !p
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                    && p.is_file())
        })
        .collect();
    if !all.iter().any(|p| p == file) {
        all.push(file.to_owned());
    }
    all.sort_by(|a, b| {
        let na = a.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        let nb = b.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        natural_cmp(&na, &nb)
    });
    let at = all.iter().position(|p| p == file).unwrap_or(0);
    (all, at)
}

/// Non-hidden subdirectories in `dir`, sorted naturally.
pub fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && !p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .take(500)
        .collect();
    out.sort_by(|a, b| {
        let na = a.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        let nb = b.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        natural_cmp(&na, &nb)
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::Tags;

    fn track(title: &str, artist: &str, album: &str, ms: u32) -> Track {
        Track::from(
            PathBuf::from(format!("/{title}.mp3")),
            Tags {
                title: title.into(),
                artist: artist.into(),
                album: album.into(),
                ms,
                ..Tags::default()
            },
            0,
            1,
        )
    }

    #[test]
    fn formats_time_and_summary() {
        assert_eq!(format_ms(0), "0:00");
        assert_eq!(format_ms(65_000), "1:05");
        assert_eq!(format_ms(3_661_000), "1:01:01");
        let tracks = [track("A", "X", "Al", 90_000), track("B", "Y", "Al", 90_000)];
        assert_eq!(song_summary(&tracks, &[0]), "1 song, 2 min");
        assert_eq!(song_summary(&tracks, &[0, 1]), "2 songs, 3 min");
        assert_eq!(song_summary(&tracks, &[]), "0 songs");
    }

    #[test]
    fn virtual_window_is_bounded() {
        let (range, above, below) = visible_rows(440.0, 220.0, 44.0, 20_000);
        assert_eq!(range, 6..19);
        assert_eq!(above, 6.0 * 44.0);
        assert_eq!(below, (20_000 - 19) as f32 * 44.0);
        assert_eq!(visible_rows(0.0, 100.0, 44.0, 0), (0..0, 0.0, 0.0));
    }

    #[test]
    fn sorts_and_matches_presets() {
        let tracks = [
            track("Zeta", "B", "Al1", 100_000),
            track("Alpha", "A", "Al2", 200_000),
        ];
        let mut ids = [0, 1];
        sort_tracks(&tracks, &mut ids, Sort::Title, true);
        assert_eq!(ids, [1, 0]);
        sort_tracks(&tracks, &mut ids, Sort::Time, false);
        assert_eq!(ids, [1, 0]);
        assert_eq!(preset_index(&[0.0; 10]), Some(0));
        assert_eq!(preset_index(&[1.0; 10]), None);
    }

    #[test]
    fn resolves_local_uris_and_natural_order() {
        assert_eq!(
            resolve_arg(&["file:///tmp/a%20b.mp3".into()]),
            Some(OpenTarget::Audio(PathBuf::from("/tmp/a b.mp3")))
        );
        assert_eq!(resolve_arg(&["https://example.com/a.mp3".into()]), None);
        assert_eq!(
            resolve_arg(&["file:///tmp/list.m3u8".into()]),
            Some(OpenTarget::Playlist(PathBuf::from("/tmp/list.m3u8")))
        );
        assert_eq!(natural_cmp("track 2.ogg", "track 10.ogg"), Ordering::Less);
    }

    #[test]
    fn tint_stays_in_unit_range() {
        let t = tint_rgb([0.05, 0.08, 0.07], [240, 100, 40], true);
        assert!(t.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(t[0] > 0.05);
    }
}
