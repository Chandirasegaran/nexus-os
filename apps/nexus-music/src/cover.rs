//! Cover pictures: found, made small, kept in the cache, and their colour.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Side of the kept picture, in pixels.
pub const SIDE: u32 = 256;
const LARGEST: u64 = 16 << 20;

#[derive(Debug, Clone)]
pub struct Cover {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub colour: [u8; 3],
    /// The small copy on disk, for other programs to show.
    pub file: PathBuf,
}

fn beside(song: &Path) -> Option<Vec<u8>> {
    let dir = song.parent()?;
    for name in ["cover", "folder", "front", "Cover", "Folder"] {
        for ext in ["jpg", "jpeg", "png", "webp"] {
            let path = dir.join(format!("{name}.{ext}"));
            // A pipe by that name would never end.
            if path.is_file()
                && let Ok(f) = std::fs::File::open(path)
            {
                let mut data = Vec::new();
                f.take(LARGEST).read_to_end(&mut data).ok()?;
                return Some(data);
            }
        }
    }
    None
}

fn decode(data: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(6000);
    limits.max_image_height = Some(6000);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    std::panic::catch_unwind(move || reader.decode().ok()).ok().flatten()
}

/// The colour that best stands for a picture: strong colours count for more.
pub fn colour(rgba: &[u8]) -> [u8; 3] {
    let mut sum = [0u64; 3];
    let mut total = 0u64;
    for p in rgba.as_chunks::<4>().0.iter().step_by(7) {
        let (hi, lo) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
        let weight = 1 + u64::from(hi - lo) * u64::from(hi - lo) / 256;
        for i in 0..3 {
            sum[i] += u64::from(p[i]) * weight;
        }
        total += weight;
    }
    sum.map(|s| (s / total.max(1)) as u8)
}

/// The cover of a song, from the cache if it was made before. `stamp` changes
/// when the song does.
pub fn load(song: &Path, stamp: i64) -> Option<Cover> {
    let mut h = DefaultHasher::new();
    (song, stamp).hash(&mut h);
    let dir = nexus_config::cache_dir()?.join("music/covers");
    let file = dir.join(format!("{:016x}.png", h.finish()));
    let small = match std::fs::read(&file).ok().and_then(|d| decode(&d)) {
        Some(img) => img,
        None => {
            let data = crate::tags::picture(song).or_else(|| beside(song))?;
            let img = decode(&data)?.thumbnail(SIDE, SIDE);
            let mut png = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .ok()?;
            // The window and the media controls may both make the same one.
            static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _one = WRITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = nexus_config::write_atomic(&file, &png)
                .map_err(|e| eprintln!("music: cover cache skipped: {e}"));
            img
        }
    };
    let rgba = small.to_rgba8();
    Some(Cover {
        width: rgba.width(),
        height: rgba.height(),
        colour: colour(&rgba),
        rgba: rgba.into_raw(),
        file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strong_colour_wins_over_grey() {
        let mut px = Vec::new();
        for i in 0..700 {
            px.extend_from_slice(if i % 2 == 0 { &[128, 128, 128, 255] } else { &[200, 20, 20, 255] });
        }
        let c = colour(&px);
        assert!(c[0] > 180 && c[1] < 40, "{c:?}");
        assert!(decode(b"not a picture").is_none());
    }
}
