//! What a file type from the request means for names: the endings it stands
//! for, how it is shown, and what a name to save gets.

use nexus_portal::picker::{Filter, FilterKind, FilterRule};

/// How many endings an entry of the type menu lists.
const SHOWN: usize = 4;
/// About as many characters as one line of the menu holds.
const LINE: usize = 32;
/// A MIME rule such as `image/*` stands for many endings; no more are kept.
const MOST: usize = 64;

/// The usual endings of common types, the preferred one first.
const USUAL: &[(&str, &str)] = &[
    ("image/png", "png"),
    ("image/jpeg", "jpg jpeg"),
    ("image/gif", "gif"),
    ("image/webp", "webp"),
    ("image/bmp", "bmp"),
    ("image/svg+xml", "svg"),
    ("image/tiff", "tif tiff"),
    ("application/pdf", "pdf"),
    ("text/plain", "txt"),
    ("text/html", "html htm"),
    ("text/css", "css"),
    ("text/csv", "csv"),
    ("text/markdown", "md"),
    ("application/json", "json"),
    ("application/zip", "zip"),
    ("application/gzip", "gz"),
    ("application/x-compressed-tar", "tar.gz tgz"),
    ("application/x-xz-compressed-tar", "tar.xz"),
    ("application/x-tar", "tar"),
    ("audio/mpeg", "mp3"),
    ("audio/ogg", "ogg oga"),
    ("audio/flac", "flac"),
    ("audio/wav", "wav"),
    ("video/mp4", "mp4"),
    ("video/webm", "webm"),
    ("video/x-matroska", "mkv"),
    ("application/vnd.oasis.opendocument.text", "odt"),
    ("application/vnd.oasis.opendocument.spreadsheet", "ods"),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "docx",
    ),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
    ),
];

/// Every (MIME type, ending) pair: the usual ones, then the system's own.
fn table() -> &'static [(String, String)] {
    static TABLE: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let usual = USUAL.iter().flat_map(|(mime, endings)| {
            endings
                .split(' ')
                .map(move |e| ((*mime).to_owned(), e.to_owned()))
        });
        // A system without the MIME database keeps the usual ones only.
        let text = std::fs::read_to_string("/usr/share/mime/globs2").unwrap_or_default();
        let system = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let mut fields = l.split(':').skip(1);
                let (mime, glob) = (fields.next()?, fields.next()?);
                Some((mime.to_owned(), fold(glob)?))
            });
        usual.chain(system).collect()
    })
}

/// The ending a glob stands for: `*.PNG` and `*.[pP][nN][gG]` are `png`.
/// `None` when it is not one plain ending.
fn fold(glob: &str) -> Option<String> {
    let mut rest = glob.strip_prefix("*.")?.chars();
    let mut out = String::new();
    while let Some(c) = rest.next() {
        let c = match c {
            '[' => {
                let (a, b, end) = (rest.next()?, rest.next()?, rest.next()?);
                if end != ']' || !a.to_lowercase().eq(b.to_lowercase()) {
                    return None;
                }
                a
            }
            '*' | '?' | ']' | '/' => return None,
            c => c,
        };
        out.extend(c.to_lowercase());
    }
    (!out.is_empty()).then_some(out)
}

fn of_mime(mime: &str) -> impl Iterator<Item = &'static str> {
    let mime = mime.trim().to_lowercase();
    table()
        .iter()
        .filter(move |(m, _)| match mime.strip_suffix('*') {
            Some(kind) => m.starts_with(kind),
            None => *m == mime,
        })
        .map(|(_, e)| e.as_str())
}

/// A type that lets every file through.
pub fn is_any(filter: &Filter) -> bool {
    filter.rules.iter().any(|r| match r.kind {
        FilterKind::Glob => r.pattern == "*" || r.pattern == "*.*",
        FilterKind::Mime => r.pattern == "*/*",
    })
}

/// The endings a type stands for, in the order of its rules.
pub fn endings(filter: &Filter) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |e: &str| {
        if out.len() < MOST && !out.iter().any(|have| have == e) {
            out.push(e.to_owned());
        }
    };
    for rule in &filter.rules {
        match rule.kind {
            FilterKind::Glob => fold(&rule.pattern).iter().for_each(|e| add(e)),
            FilterKind::Mime => of_mime(&rule.pattern).for_each(&mut add),
        }
    }
    out
}

/// The one ending a name gets for this type, if the type has one.
pub fn primary(filter: &Filter) -> Option<String> {
    if is_any(filter) {
        return None;
    }
    let glob = filter
        .rules
        .iter()
        .filter(|r| r.kind == FilterKind::Glob)
        .find_map(|r| fold(&r.pattern));
    glob.or_else(|| match filter.rules.as_slice() {
        [
            FilterRule {
                kind: FilterKind::Mime,
                pattern,
            },
        ] if !pattern.contains('*') => of_mime(pattern).next().map(str::to_owned),
        _ => None,
    })
}

/// The entry of the type menu, as in `PNG image (*.png)`.
pub fn label(filter: &Filter) -> String {
    let name = match filter.name.as_str() {
        "image/*" => "Pictures",
        "audio/*" => "Sound",
        "video/*" => "Video",
        "text/*" => "Text",
        "" => "Files",
        other => other,
    };
    let endings = endings(filter);
    if is_any(filter) || endings.is_empty() || name.contains("*.") {
        return name.to_owned();
    }
    // Fewer than four when they would not fit one line of the menu.
    let mut list: Vec<String> = Vec::new();
    let mut length = name.chars().count();
    for ending in endings.iter().take(SHOWN) {
        length += ending.chars().count() + 4;
        if length > LINE && !list.is_empty() {
            break;
        }
        list.push(format!("*.{ending}"));
    }
    if endings.len() > list.len() {
        list.push("\u{2026}".into());
    }
    format!("{name} ({})", list.join(", "))
}

/// Where `.ending` starts in `name`, when something stands before it.
fn ending_at(name: &[u8], ending: &str) -> Option<usize> {
    let at = name.len().checked_sub(ending.len() + 1)?;
    (at > 0 && name[at] == b'.' && name[at + 1..].eq_ignore_ascii_case(ending.as_bytes()))
        .then_some(at)
}

fn fits(name: &[u8], filter: &Filter) -> bool {
    let shown = String::from_utf8_lossy(name);
    endings(filter).iter().any(|e| ending_at(name, e).is_some())
        || filter
            .rules
            .iter()
            .any(|r| r.kind == FilterKind::Glob && crate::filter::glob_match(&r.pattern, &shown))
}

/// The name after the person chose another type, `None` to leave it. Only an
/// ending of one of the offered types is replaced; anything else stays and the
/// new ending follows it.
pub fn renamed(name: &[u8], chosen: &Filter, offered: &[Filter]) -> Option<Vec<u8>> {
    let ending = primary(chosen)?;
    if name.is_empty() || fits(name, chosen) {
        return None;
    }
    let known = offered
        .iter()
        .flat_map(endings)
        .filter_map(|e| ending_at(name, &e))
        .min();
    let stem = match known {
        Some(at) => &name[..at],
        None => name.strip_suffix(b".").unwrap_or(name),
    };
    Some([stem, b".", ending.as_bytes()].concat())
}

/// The name to save under: one without any ending gets the type's. A name
/// that has one, and a hidden file's name, stay as typed.
pub fn completed(name: &[u8], chosen: Option<&Filter>) -> Vec<u8> {
    let plain = !name.is_empty() && !name.contains(&b'.');
    match chosen.filter(|f| plain && !fits(name, f)).and_then(primary) {
        Some(ending) => [name, b".", ending.as_bytes()].concat(),
        None => name.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(name: &str, rules: &[(FilterKind, &str)]) -> Filter {
        Filter {
            name: name.into(),
            rules: rules
                .iter()
                .map(|&(kind, p)| FilterRule {
                    kind,
                    pattern: p.into(),
                })
                .collect(),
        }
    }
    fn globs(name: &str, patterns: &[&str]) -> Filter {
        let rules: Vec<_> = patterns.iter().map(|&p| (FilterKind::Glob, p)).collect();
        filter(name, &rules)
    }
    fn mime(name: &str, m: &str) -> Filter {
        filter(name, &[(FilterKind::Mime, m)])
    }

    #[test]
    fn labels_show_endings_once() {
        assert_eq!(
            label(&globs("PNG image", &["*.[pP][nN][gG]"])),
            "PNG image (*.png)"
        );
        assert_eq!(
            label(&globs("Images (*.png)", &["*.png"])),
            "Images (*.png)"
        );
        assert_eq!(
            label(&globs("Many", &["*.a", "*.b", "*.c", "*.d", "*.e"])),
            "Many (*.a, *.b, *.c, *.d, \u{2026})"
        );
        assert!(label(&mime("image/*", "image/*")).starts_with("Pictures (*.png, *.jpg, "));
        assert_eq!(label(&globs("All files", &["*"])), "All files");
        assert_eq!(
            label(&mime("Web page", "text/html")),
            "Web page (*.html, *.htm)"
        );
    }

    #[test]
    fn one_clear_ending() {
        assert_eq!(primary(&mime("JPEG", "image/jpeg")).as_deref(), Some("jpg"));
        assert_eq!(
            primary(&globs("JPEG", &["*.jpg", "*.jpeg"])).as_deref(),
            Some("jpg")
        );
        assert_eq!(primary(&mime("Pictures", "image/*")), None);
        assert_eq!(primary(&globs("All", &["*.*"])), None);
    }

    #[test]
    fn a_chosen_type_changes_only_offered_endings() {
        let offered = [
            globs("PNG", &["*.png"]),
            globs("JPG", &["*.jpg", "*.jpeg"]),
            globs("Text", &["*.txt"]),
            globs("Archive", &["*.tar.gz"]),
            globs("All files", &["*"]),
        ];
        let to = |name: &[u8], i: usize| renamed(name, &offered[i], &offered);
        assert_eq!(to(b"notes.txt", 0), Some(b"notes.png".to_vec()));
        assert_eq!(to(b"report.v2", 0), Some(b"report.v2.png".to_vec()));
        assert_eq!(to(b"a.TAR.GZ", 0), Some(b"a.png".to_vec()));
        assert_eq!(to(b"a.png", 3), Some(b"a.tar.gz".to_vec()));
        assert_eq!(to(b"photo.JPEG", 1), None);
        assert_eq!(to(b".bashrc", 0), Some(b".bashrc.png".to_vec()));
        assert_eq!(to(b".png", 1), Some(b".png.jpg".to_vec()));
        assert_eq!(to(b"notes.", 0), Some(b"notes.png".to_vec()));
        assert_eq!(to(b"", 0), None);
        assert_eq!(to(b"bad\xff.txt", 0), Some(b"bad\xff.png".to_vec()));
        assert_eq!(to(b"notes.txt", 4), None);
    }

    #[test]
    fn a_name_without_an_ending_gets_one_on_saving() {
        let png = globs("PNG", &["*.png"]);
        assert_eq!(completed(b"shot", Some(&png)), b"shot.png");
        assert_eq!(completed(b"shot.jpg", Some(&png)), b"shot.jpg");
        assert_eq!(completed(b".hidden", Some(&png)), b".hidden");
        assert_eq!(
            completed(b"Makefile", Some(&globs("m", &["Makefile"]))),
            b"Makefile"
        );
        assert_eq!(completed(b"shot", None), b"shot");
        assert_eq!(completed(b"b\xffd", Some(&png)), b"b\xffd.png");
    }
}
