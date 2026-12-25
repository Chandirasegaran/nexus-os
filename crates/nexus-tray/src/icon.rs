//! The picture of one item: by name (its own theme folder too) or as pixels.
//! Only PNG and SVG, only from disk or the program's own message.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Largest side of pixels we take.
pub const MAX_SIDE: i32 = 512;
/// The size icons are chosen for: 18 px at 200 %.
pub const WANTED: u32 = 36;
const MAX_FILE: u64 = 1 << 20;

#[derive(Clone, PartialEq)]
pub enum Icon {
    /// The text of an SVG file.
    Svg {
        data: Arc<Vec<u8>>,
        /// Of one grey tone: it takes the bar's text colour.
        plain: bool,
    },
    Pixels {
        width: u32,
        height: u32,
        rgba: Arc<Vec<u8>>,
        plain: bool,
    },
}

impl std::fmt::Debug for Icon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Svg { data, plain } => write!(f, "Svg({} B, plain {plain})", data.len()),
            Self::Pixels {
                width,
                height,
                plain,
                ..
            } => write!(f, "Pixels({width}x{height}, plain {plain})"),
        }
    }
}

/// Pixels as the bus carries them: width, height, ARGB in network order.
pub type Pixmap = (i32, i32, Vec<u8>);

fn sound(p: &Pixmap) -> bool {
    let (w, h, data) = p;
    (1..=MAX_SIDE).contains(w)
        && (1..=MAX_SIDE).contains(h)
        && data.len() == (*w as usize) * (*h as usize) * 4
}

/// The best of the sizes offered: the smallest that is at least `wanted`,
/// else the largest.
pub fn best(sizes: impl Iterator<Item = u32> + Clone, wanted: u32) -> Option<usize> {
    let numbered = sizes.enumerate();
    numbered
        .clone()
        .filter(|(_, s)| *s >= wanted)
        .min_by_key(|(_, s)| *s)
        .or_else(|| numbered.max_by_key(|(_, s)| *s))
        .map(|(i, _)| i)
}

/// The best pixmap, if any is sound.
pub fn from_pixmaps(maps: &[Pixmap], wanted: u32) -> Option<Icon> {
    let sound: Vec<&Pixmap> = maps.iter().take(32).filter(|p| sound(p)).collect();
    let at = best(sound.iter().map(|p| p.0.max(p.1) as u32), wanted)?;
    let (w, h, data) = sound[at];
    let mut rgba = Vec::with_capacity(data.len());
    for argb in data.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[argb[1], argb[2], argb[3], argb[0]]);
    }
    // Nothing to see is no icon.
    if rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        return None;
    }
    Some(pixels(*w as u32, *h as u32, rgba))
}

fn pixels(width: u32, height: u32, rgba: Vec<u8>) -> Icon {
    let plain = is_plain(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 40)
            .map(|p| [p[0], p[1], p[2]]),
    );
    Icon::Pixels {
        width,
        height,
        rgba: Arc::new(rgba),
        plain,
    }
}

/// Whether all colours are greys of about one lightness: then the drawing
/// means only its shape, and takes the bar's text colour.
pub fn is_plain(colours: impl Iterator<Item = [u8; 3]>) -> bool {
    let (mut low, mut high, mut any) = (255u8, 0u8, false);
    for [r, g, b] in colours {
        let (min, max) = (r.min(g).min(b), r.max(g).max(b));
        if max - min > 32 {
            return false;
        }
        low = low.min(max);
        high = high.max(max);
        any = true;
    }
    any && high - low <= 64
}

/// The colours written in an SVG, as far as they are written as `#…`.
fn svg_colours(text: &str) -> impl Iterator<Item = [u8; 3]> + '_ {
    text.split('#').skip(1).filter_map(|rest| {
        let digits: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
        let n = u32::from_str_radix(&digits, 16).ok()?;
        match digits.len() {
            3 => Some([n >> 8, (n >> 4) & 15, n & 15].map(|v| (v * 17) as u8)),
            6 => Some([(n >> 16) as u8, (n >> 8) as u8, n as u8]),
            _ => None,
        }
    })
}

/// Decode a PNG of at most [`MAX_SIDE`].
pub fn png(data: &[u8]) -> Option<Icon> {
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(data), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE as u32);
    limits.max_image_height = Some(MAX_SIDE as u32);
    limits.max_alloc = Some(8 << 20);
    reader.limits(limits);
    let picture = reader.decode().ok()?.into_rgba8();
    Some(pixels(
        picture.width(),
        picture.height(),
        picture.into_raw(),
    ))
}

/// Read one icon file, if it is of a kind we know.
pub fn load(path: &Path) -> Option<Icon> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let ext = path.extension()?.to_str()?;
    if ext != "png" && ext != "svg" {
        return None;
    }
    let data = fs::read(path).ok()?;
    if ext == "png" {
        return png(&data);
    }
    let text = std::str::from_utf8(&data).ok()?;
    // A drawing may name other files; we read none for it.
    if !text.contains("<svg") || text.contains("<image") {
        return None;
    }
    let named_plain = path
        .file_stem()
        .is_some_and(|s| s.to_string_lossy().ends_with("-symbolic"));
    let plain = named_plain || is_plain(svg_colours(text));
    Some(Icon::Svg {
        data: Arc::new(data),
        plain,
    })
}

/// A name is one file name, nothing that walks.
fn sound_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && !name.contains('/') && !name.starts_with('.')
}

/// The size a folder's name says, `48x48` or `48`; drawings scale to any.
fn folder_size(name: &str) -> Option<u32> {
    if name == "scalable" || name == "symbolic" {
        return Some(WANTED);
    }
    name.split(['x', '@']).next()?.parse().ok()
}

/// Every file of the icon `name` under `root`, with its size, looking at most
/// four folders deep and at a limited number of entries.
fn files_in(
    root: &Path,
    name: &str,
    size: u32,
    depth: u8,
    budget: &mut u32,
    out: &mut Vec<(u32, PathBuf)>,
) {
    for ext in ["svg", "png"] {
        let path = root.join(format!("{name}.{ext}"));
        if path.is_file() {
            out.push((size, path));
        }
    }
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            let part = entry.file_name();
            let size = folder_size(&part.to_string_lossy()).unwrap_or(size);
            files_in(&entry.path(), name, size, depth - 1, budget, out);
        }
    }
}

fn best_file(found: &[(u32, PathBuf)]) -> Option<Icon> {
    let at = best(found.iter().map(|f| f.0), WANTED)?;
    load(&found[at].1).or_else(|| found.iter().find_map(|f| load(&f.1)))
}

/// Find `name`: the program's own theme folder first, then the system's
/// themes under `data_dirs`. A full path is read as it is.
pub fn find(name: &str, own: Option<&str>, data_dirs: &[PathBuf]) -> Option<Icon> {
    if name.starts_with('/') {
        return load(Path::new(name));
    }
    if !sound_name(name) {
        return None;
    }
    if let Some(own) = own.map(Path::new).filter(|p| p.is_absolute()) {
        let mut found = Vec::new();
        files_in(own, name, WANTED, 4, &mut 2000, &mut found);
        if let Some(icon) = best_file(&found) {
            return Some(icon);
        }
    }
    const SIZES: [&str; 11] = [
        "symbolic", "scalable", "48x48", "64x64", "36x36", "32x32", "24x24", "22x22", "128x128",
        "256x256", "16x16",
    ];
    const KINDS: [&str; 6] = [
        "status",
        "apps",
        "devices",
        "actions",
        "panel",
        "categories",
    ];
    for theme in ["hicolor", "Adwaita"] {
        let mut found = Vec::new();
        for dir in data_dirs {
            let theme = dir.join("icons").join(theme);
            for size in SIZES {
                for kind in KINDS {
                    for ext in ["svg", "png"] {
                        let path = theme.join(size).join(kind).join(format!("{name}.{ext}"));
                        if path.is_file() {
                            found.push((folder_size(size).unwrap_or(WANTED), path));
                        }
                    }
                }
            }
        }
        if let Some(icon) = best_file(&found) {
            return Some(icon);
        }
    }
    data_dirs
        .iter()
        .flat_map(|d| ["svg", "png"].map(|e| d.join("pixmaps").join(format!("{name}.{e}"))))
        .find_map(|p| load(&p))
}

/// Make pixels smaller to `target` on their longer side, each new pixel the
/// mean of those under it. Never larger.
pub fn shrink(width: u32, height: u32, rgba: &[u8], target: u32) -> (u32, u32, Vec<u8>) {
    let long = width.max(height);
    if long <= target || rgba.len() != (width * height * 4) as usize {
        return (width, height, rgba.to_vec());
    }
    let w = (width * target / long).max(1);
    let h = (height * target / long).max(1);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let (y0, y1) = (y * height / h, ((y + 1) * height).div_ceil(h));
        for x in 0..w {
            let (x0, x1) = (x * width / w, ((x + 1) * width).div_ceil(w));
            let (mut sum, mut alpha, mut n) = ([0u32; 3], 0u32, 0u32);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let at = ((sy * width + sx) * 4) as usize;
                    let a = u32::from(rgba[at + 3]);
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u32::from(rgba[at + c]) * a;
                    }
                    alpha += a;
                    n += 1;
                }
            }
            for s in sum {
                out.push(s.checked_div(alpha).unwrap_or(0) as u8);
            }
            out.push((alpha / n.max(1)) as u8);
        }
    }
    (w, h, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(side: i32, argb: [u8; 4]) -> Pixmap {
        (side, side, argb.repeat((side * side) as usize))
    }

    #[test]
    fn the_best_size_is_chosen() {
        let sizes = [16u32, 64, 48, 24];
        assert_eq!(best(sizes.iter().copied(), 36), Some(2));
        assert_eq!(best(sizes.iter().copied(), 100), Some(1));
        assert_eq!(best([].iter().copied(), 36), None);
    }

    #[test]
    fn pixels_are_checked_and_turned_around() {
        let icon = from_pixmaps(&[map(8, [255, 200, 10, 30])], 36);
        let Some(Icon::Pixels { rgba, plain, .. }) = icon else {
            panic!()
        };
        assert_eq!(&rgba[..4], &[200, 10, 30, 255]);
        assert!(!plain);
        // Too large, wrong length, negative, empty.
        let huge = (4000, 4000, vec![255; 16]);
        assert!(from_pixmaps(&[huge], 36).is_none());
        assert!(from_pixmaps(&[(-1, -1, vec![0; 4])], 36).is_none());
        assert!(from_pixmaps(&[(2, 2, vec![0; 15])], 36).is_none());
        assert!(from_pixmaps(&[map(8, [0, 0, 0, 0])], 36).is_none());
        // The sound one beside a broken one.
        assert!(from_pixmaps(&[(4000, 4000, vec![]), map(4, [255; 4])], 36).is_some());
    }

    #[test]
    fn one_grey_takes_the_colour_of_the_bar() {
        assert!(is_plain([[220, 220, 220], [240, 240, 240]].into_iter()));
        assert!(!is_plain([[220, 220, 220], [20, 20, 20]].into_iter()));
        assert!(!is_plain([[200, 30, 30]].into_iter()));
        assert!(!is_plain([].into_iter()));
        assert!(is_plain(svg_colours("fill=\"#2e3436\" stroke='#333'")));
        assert!(!is_plain(svg_colours("fill=\"#0082c9\"")));
    }

    #[test]
    fn names_are_found_in_the_own_folder_first_and_never_walk() {
        let dir = std::env::temp_dir().join(format!("nexus-tray-icons-{}", std::process::id()));
        let own = dir.join("own/hicolor/22x22/status");
        let system = dir.join("share/icons/hicolor/scalable/apps");
        fs::create_dir_all(&own).unwrap();
        fs::create_dir_all(&system).unwrap();
        fs::write(system.join("x.svg"), "<svg fill=\"#c00\"/>").unwrap();
        fs::write(own.join("x.svg"), "<svg fill=\"#000\"/>").unwrap();
        fs::write(
            system.join("evil.svg"),
            "<svg><image href=\"/etc/x\"/></svg>",
        )
        .unwrap();
        fs::write(system.join("big.svg"), vec![b' '; 2 << 20]).unwrap();
        let dirs = [dir.join("share")];
        let plain = |i: Option<Icon>| matches!(i, Some(Icon::Svg { plain: true, .. }));
        assert!(plain(find("x", dir.join("own").to_str(), &dirs)));
        assert!(!plain(find("x", None, &dirs)));
        assert!(find("x", None, &dirs).is_some());
        assert!(find("evil", None, &dirs).is_none());
        assert!(find("big", None, &dirs).is_none());
        assert!(find("../x", None, &dirs).is_none());
        assert!(find("nothing", None, &dirs).is_none());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn shrinking_takes_the_mean_and_keeps_colour_beside_nothing() {
        let rgba = [
            [255, 0, 0, 255],
            [0, 0, 0, 0],
            [255, 0, 0, 255],
            [0, 0, 0, 0],
        ]
        .concat();
        let (w, h, out) = shrink(2, 2, &rgba, 1);
        assert_eq!((w, h), (1, 1));
        assert_eq!(out, [255, 0, 0, 127]);
        assert_eq!(shrink(2, 2, &rgba, 8).0, 2);
    }
}
