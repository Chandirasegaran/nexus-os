//! What was used last, newest first: files, programs and settings pages, and
//! an offer or two that fit now. The same rows as search results.

use crate::{
    app::Data,
    effect::Effect,
    search::{Hit, Picture, file_glyph},
};
use md5::{Digest, Md5};
use nexus_config::used::{self, Kind, Used};
use nexus_ui::glyph;
use std::path::{Path, PathBuf};

pub const MOST: usize = 7;
pub const GROUP: &str = "Recently used";

/// The files of `recently-used.xbel` with when each was last used.
pub fn files_with_time(xbel: &str) -> Vec<(i64, PathBuf)> {
    let mut found: Vec<(i64, PathBuf)> = xbel
        .split("<bookmark ")
        .skip(1)
        .filter_map(|b| {
            let attr = |name: &str| {
                let from = b.find(&format!("{name}=\""))? + name.len() + 2;
                Some(&b[from..from + b[from..].find('"')?])
            };
            let path = percent_decode(attr("href")?.strip_prefix("file://")?);
            let when = attr("modified")
                .or_else(|| attr("visited"))
                .and_then(|w| chrono::DateTime::parse_from_rfc3339(w).ok())
                .map_or(0, |w| w.timestamp());
            Some((when, PathBuf::from(path)))
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut seen = std::collections::HashSet::new();
    found.retain(|f| seen.insert(f.1.clone()));
    found
}

fn percent_decode(s: &str) -> String {
    let bytes = s.replace("&amp;", "&").replace("&apos;", "'").into_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Files that are still there and still belong on the list, newest first.
pub fn files(data: &Data, used: &Used) -> Vec<(i64, PathBuf)> {
    if !data.settings.privacy.keep_recent {
        return Vec::new();
    }
    let xbel = data.data_home().join("recently-used.xbel");
    let Ok(text) = std::fs::read_to_string(xbel) else {
        return Vec::new();
    };
    files_with_time(&text)
        .into_iter()
        .filter(|(when, p)| used.shows(Kind::File, &p.to_string_lossy(), *when))
        .filter(|(_, p)| p.exists())
        .take(MOST)
        .collect()
}

/// "25 minutes ago".
pub fn ago(seconds: i64) -> String {
    let some = |n: i64, what: &str| {
        let s = if n == 1 { "" } else { "s" };
        format!("{n} {what}{s} ago")
    };
    match seconds {
        ..60 => "Just now".into(),
        60..3600 => some(seconds / 60, "minute"),
        3600..86_400 => some(seconds / 3600, "hour"),
        86_400..172_800 => "Yesterday".into(),
        _ => some(seconds / 86_400, "day"),
    }
}

/// "PNG picture", "PDF document", "Folder".
pub fn kind_of(path: &Path, dir: bool) -> String {
    if dir {
        return "Folder".into();
    }
    let Some(ext) = path.extension().map(|e| e.to_string_lossy().to_uppercase()) else {
        return "File".into();
    };
    let what = match ext.as_str() {
        "PNG" | "JPG" | "JPEG" | "GIF" | "WEBP" | "SVG" | "BMP" => "picture",
        "MP3" | "FLAC" | "OGG" | "OPUS" | "WAV" | "M4A" => "audio",
        "MP4" | "MKV" | "WEBM" | "MOV" | "AVI" => "video",
        "PDF" | "ODT" | "DOC" | "DOCX" | "TXT" | "MD" => "document",
        "ODS" | "XLS" | "XLSX" | "CSV" => "spreadsheet",
        "ODP" | "PPT" | "PPTX" => "presentation",
        "ZIP" | "GZ" | "XZ" | "ZST" | "7Z" | "TAR" => "archive",
        _ => "file",
    };
    format!("{ext} {what}")
}

/// The shared thumbnail of a picture, if some program has made one.
fn thumbnail(data: &Data, path: &Path) -> Option<Picture> {
    let address: String = path
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .map(|&b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    let name: String = Md5::digest(format!("file://{address}").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let cache =
        std::env::var_os("XDG_CACHE_HOME").map_or_else(|| data.home.join(".cache"), PathBuf::from);
    ["normal", "large"].iter().find_map(|size| {
        let file = cache.join(format!("thumbnails/{size}/{name}.png"));
        let picture = image::open(file).ok()?.thumbnail(60, 60).into_rgba8();
        Some(Picture::Thumb(iced::widget::image::Handle::from_rgba(
            picture.width(),
            picture.height(),
            picture.into_raw(),
        )))
    })
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn file_hit(data: &Data, path: &Path, detail: String) -> Hit {
    let dir = path.is_dir();
    let symbol = Picture::Symbol(file_glyph(path, dir));
    let picture = if kind_of(path, dir).ends_with("picture") {
        thumbnail(data, path).unwrap_or(symbol)
    } else {
        symbol
    };
    Hit {
        group: GROUP,
        label: name_of(path),
        detail: format!("{detail} \u{2022} {}", kind_of(path, dir)),
        picture,
        effect: Effect::OpenPath(path.to_owned()),
        used: Some((Kind::File, path.to_string_lossy().into_owned())),
    }
}

fn app_hit(data: &Data, id: &str, detail: String) -> Option<Hit> {
    let app = data.apps.apps.iter().find(|a| a.id == id)?;
    Some(Hit {
        group: GROUP,
        label: app.entry.name.clone(),
        detail: if detail.is_empty() {
            "App".into()
        } else {
            format!("{detail} \u{2022} App")
        },
        picture: Picture::App(app.id.clone()),
        effect: Effect::Launch(app.id.clone()),
        used: Some((Kind::App, app.id.clone())),
    })
}

fn page_hit(id: &str, detail: String) -> Option<Hit> {
    let (page, row) = id.split_once(':').map_or((id, None), |(p, r)| (p, Some(r)));
    let entry = row.and_then(|r| {
        nexus_config::pages::ENTRIES
            .iter()
            .find(|e| e.page == page && e.row == r)
    });
    let name = match entry {
        Some(e) => e.name.to_owned(),
        None => format!("{} settings", nexus_config::pages::page_name(page)?),
    };
    let mut words = vec!["nexus-settings", "--page", page];
    if let Some(row) = row {
        words.extend(["--row", row]);
    }
    Some(Hit {
        group: GROUP,
        label: name,
        detail: format!("{detail} \u{2022} Settings"),
        picture: Picture::Symbol(glyph::SLIDERS),
        effect: Effect::Exec(words.iter().map(ToString::to_string).collect()),
        used: Some((Kind::Page, id.to_owned())),
    })
}

/// Something to switch on that fits this moment.
fn offers(data: &Data) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut offer = |label: &str, effect| {
        out.push(Hit {
            group: GROUP,
            label: label.into(),
            detail: "Action".into(),
            picture: Picture::Symbol(glyph::ACTION),
            effect,
            used: None,
        });
    };
    if !data.settings.notifications.do_not_disturb {
        offer("Turn on do not disturb", Effect::Dnd(true));
    }
    let evening = !(6..20).contains(&chrono::Timelike::hour(&data.now));
    if evening && data.night_kelvin == 0 {
        offer("Turn on night light", Effect::NightToggle);
    }
    out
}

/// The rows before anything is typed. The second value says that nothing has
/// been used yet: the rows are then the pinned programs.
pub fn rows(data: &Data) -> (Vec<Hit>, bool) {
    let used = if data.settings.privacy.keep_recent {
        used::load()
    } else {
        Used::default()
    };
    let now = used::now();
    let mut all: Vec<(i64, Hit)> = files(data, &used)
        .into_iter()
        .map(|(when, p)| (when, file_hit(data, &p, ago(now - when))))
        .collect();
    if data.settings.privacy.keep_recent {
        all.extend(used.items.iter().filter_map(|i| {
            if !used.shows(i.kind, &i.id, i.when) {
                return None;
            }
            let detail = ago(now - i.when);
            match i.kind {
                Kind::App => app_hit(data, &i.id, detail),
                Kind::Page => page_hit(&i.id, detail),
                Kind::File => None,
            }
            .map(|h| (i.when, h))
        }));
    }
    all.sort_by_key(|h| std::cmp::Reverse(h.0));
    let nothing = all.is_empty();
    let mut out: Vec<Hit> = all.into_iter().map(|h| h.1).collect();
    if nothing {
        out = data
            .settings
            .start
            .pins
            .iter()
            .filter_map(|p| {
                let id = &data.apps.get(p)?.id;
                app_hit(data, id, String::new())
            })
            .collect();
    }
    let offers = offers(data);
    out.truncate(MOST - offers.len().min(2));
    out.extend(offers.into_iter().take(2));
    (out, nothing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_kinds() {
        assert_eq!(ago(3), "Just now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(25 * 60), "25 minutes ago");
        assert_eq!(ago(4 * 3600), "4 hours ago");
        assert_eq!(ago(90_000), "Yesterday");
        assert_eq!(ago(3 * 86_400), "3 days ago");
        assert_eq!(kind_of(Path::new("a.png"), false), "PNG picture");
        assert_eq!(kind_of(Path::new("a"), true), "Folder");
    }

    #[test]
    fn newest_first_and_each_once() {
        let x = r#"<xbel><bookmark href="file:///h/a%20b.txt" modified="2026-01-01T00:00:00Z"></bookmark>
          <bookmark href="file:///h/new.png" modified="2026-02-01T00:00:00Z"></bookmark>
          <bookmark href="file:///h/new.png" modified="2026-01-02T00:00:00Z"></bookmark>
          <bookmark href="http://example.com" modified="2027-01-01T00:00:00Z"></bookmark></xbel>"#;
        let found: Vec<PathBuf> = files_with_time(x).into_iter().map(|f| f.1).collect();
        assert_eq!(
            found,
            [PathBuf::from("/h/new.png"), PathBuf::from("/h/a b.txt")]
        );
    }
}
