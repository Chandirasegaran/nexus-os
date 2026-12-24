//! The store: Debian's own AppStream data (DEP-11), as apt downloads it.
//! Nothing is fetched here and nothing about the person leaves the computer.

use flate2::read::GzDecoder;
use std::{
    collections::HashSet,
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

/// Upper bound on uncompressed DEP-11 YAML read from one catalog file.
const MOST_CATALOG: u64 = 64 << 20;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub package: String,
    pub name: String,
    pub summary: String,
    pub categories: Vec<String>,
    pub icon: Option<PathBuf>,
}

/// The groups shown, and the AppStream categories in each.
pub const GROUPS: [(&str, &[&str]); 8] = [
    ("All", &[]),
    ("Internet", &["Network"]),
    ("Office", &["Office"]),
    ("Graphics", &["Graphics"]),
    ("Music & video", &["AudioVideo", "Audio", "Video"]),
    ("Games", &["Game"]),
    ("Development", &["Development"]),
    ("Tools", &["Utility", "System", "Education", "Science"]),
];

#[derive(Default)]
struct State {
    origin: String,
    entry: Entry,
    desktop: bool,
    icon: (u32, String),
    name_of_icon: String,
    key: String,
    sub: String,
    name_ta: String,
    summary_ta: String,
}

impl State {
    fn finish(&mut self, icons: &Path, prefer_ta: bool, out: &mut Vec<Entry>) {
        let mut e = std::mem::take(&mut self.entry);
        let (width, file) = std::mem::take(&mut self.icon);
        let name_ta = std::mem::take(&mut self.name_ta);
        let summary_ta = std::mem::take(&mut self.summary_ta);
        self.name_of_icon.clear();
        self.key.clear();
        self.sub.clear();
        if std::mem::take(&mut self.desktop) && nexus_appd::package_name(&e.package) {
            if prefer_ta && !name_ta.is_empty() {
                e.name = name_ta;
            }
            if prefer_ta && !summary_ta.is_empty() {
                e.summary = summary_ta;
            }
            if !e.name.is_empty() {
                if !file.is_empty() && !file.contains('/') && !self.origin.contains("..") {
                    e.icon = Some(
                        icons
                            .join(&self.origin)
                            .join(format!("{width}x{width}"))
                            .join(file),
                    );
                }
                out.push(e);
            }
        }
    }

    fn feed(&mut self, line: &str, icons: &Path, prefer_ta: bool, out: &mut Vec<Entry>) {
        if line == "---" {
            self.finish(icons, prefer_ta, out);
            return;
        }
        let indent = line.len() - line.trim_start().len();
        let t = line.trim_start();
        let item = t.strip_prefix("- ");
        if indent == 0 && item.is_none() {
            let Some((k, v)) = t.split_once(':') else {
                return;
            };
            self.key = k.to_owned();
            self.sub.clear();
            match k {
                "Type" => self.desktop = clean_val(v) == "desktop-application",
                "Package" => self.entry.package = clean_val(v),
                "Origin" => self.origin = clean_val(v).replace('/', "_"),
                _ => {}
            }
            return;
        }
        match self.key.as_str() {
            "Name" | "Summary" if indent == 2 => self.feed_locale(t),
            "Categories" => {
                if let Some(v) = item {
                    self.entry.categories.push(clean_val(v));
                }
            }
            "Icon" => self.feed_icon(indent, t, item),
            _ => {}
        }
    }

    fn feed_locale(&mut self, t: &str) {
        if let Some(v) = t.strip_prefix("C:") {
            let v = clean_val(v);
            if self.key == "Name" {
                self.entry.name = v;
            } else {
                self.entry.summary = v;
            }
        } else if let Some(v) = t.strip_prefix("ta:") {
            let v = clean_val(v);
            if self.key == "Name" {
                self.name_ta = v;
            } else {
                self.summary_ta = v;
            }
        }
    }

    fn feed_icon(&mut self, indent: usize, t: &str, item: Option<&str>) {
        if indent == 2 && item.is_none() {
            self.sub = t.trim_end_matches(':').to_owned();
            self.name_of_icon.clear();
        } else if self.sub == "cached" {
            if item.is_some() {
                self.name_of_icon.clear();
            }
            let t = item.unwrap_or(t);
            if let Some(v) = t.strip_prefix("name:") {
                self.name_of_icon = clean_val(v);
            } else if let Some(v) = t.strip_prefix("width:") {
                let w: u32 = clean_val(v).parse().unwrap_or(0);
                if self.icon.0 != 64 && w >= self.icon.0 && !self.name_of_icon.is_empty() {
                    self.icon = (w, self.name_of_icon.clone());
                }
            }
        }
    }
}

fn clean_val(v: &str) -> String {
    v.trim().trim_matches(['"', '\'']).to_owned()
}

fn is_tamil() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok())
        .is_some_and(|v| v.starts_with("ta"))
}

/// `text` is one DEP-11 file; icons are under `icons/<origin>/`.
pub fn parse(text: impl BufRead, icons: &Path) -> Vec<Entry> {
    parse_with_lang(text, icons, is_tamil())
}

fn parse_with_lang(text: impl BufRead, icons: &Path, prefer_ta: bool) -> Vec<Entry> {
    let mut all = Vec::new();
    let mut state = State::default();
    for line in text.lines().map_while(Result::ok) {
        state.feed(&line, icons, prefer_ta, &mut all);
    }
    state.finish(icons, prefer_ta, &mut all);
    all
}

/// Where the lists are; a test names a folder of its own.
fn places() -> Vec<PathBuf> {
    match std::env::var_os("NEXUS_APPS_CATALOG") {
        Some(dir) => vec![dir.into()],
        None => [
            "/var/lib/swcatalog/yaml",
            "/var/cache/swcatalog/yaml",
            "/var/lib/apt/lists",
        ]
        .map(PathBuf::from)
        .to_vec(),
    }
}

fn icon_root() -> &'static Path {
    for dir in ["/var/lib/swcatalog/icons", "/var/cache/swcatalog/icons"] {
        if Path::new(dir).is_dir() {
            return Path::new(dir);
        }
    }
    Path::new("/var/lib/swcatalog/icons")
}

/// Everything the lists on this computer know, by name.
pub fn load() -> Vec<Entry> {
    let mut files: Vec<PathBuf> = Vec::new();
    for dir in places() {
        files.extend(
            fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let n = p.file_name().unwrap_or_default().to_string_lossy();
                    n.ends_with(".yml.gz") || n.ends_with(".yml")
                }),
        );
    }
    let icons = icon_root();
    let mut seen = HashSet::new();
    let mut all = Vec::new();
    for file in files {
        let Ok(f) = fs::File::open(&file) else {
            continue;
        };
        let read: Box<dyn Read> = if file.extension().is_some_and(|e| e == "gz") {
            Box::new(GzDecoder::new(f).take(MOST_CATALOG))
        } else {
            Box::new(f.take(MOST_CATALOG))
        };
        for e in parse(BufReader::new(read), icons) {
            if seen.insert(e.package.clone()) {
                all.push(e);
            }
        }
    }
    all.sort_by_key(|e| e.name.to_lowercase());
    all
}

pub fn find<'a>(all: &'a [Entry], query: &str, group: usize) -> Vec<&'a Entry> {
    let q = query.trim().to_lowercase();
    let wanted = GROUPS.get(group).map_or(&[][..], |g| g.1);
    let mut found: Vec<&Entry> = all
        .iter()
        .filter(|e| wanted.is_empty() || e.categories.iter().any(|c| wanted.contains(&c.as_str())))
        .filter(|e| {
            q.is_empty()
                || e.name.to_lowercase().contains(&q)
                || e.package.contains(&q)
                || e.summary.to_lowercase().contains(&q)
        })
        .collect();
    if !q.is_empty() {
        // Names that begin with it first.
        found.sort_by_key(|e| !e.name.to_lowercase().starts_with(&q));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_dep11() {
        let text = "---\nFile: DEP-11\nOrigin: debian-trixie-main\n---\nType: desktop-application\nID: a.desktop\nPackage: foo\nName:\n  C: Foo\n  ta: ஃபூ\nSummary:\n  C: 'Does things'\nCategories:\n- Game\nIcon:\n  cached:\n  - name: foo_a.png\n    width: 48\n    height: 48\n  - name: foo_a.png\n    width: 64\n    height: 64\n  remote:\n  - url: x\n    width: 128\n---\nType: font\nPackage: fonts-x\nName:\n  C: X\n";
        let all = parse_with_lang(text.as_bytes(), Path::new("/i"), false);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name, "Foo");
        assert_eq!(all[0].summary, "Does things");
        assert_eq!(
            all[0].icon.as_deref(),
            Some(Path::new("/i/debian-trixie-main/64x64/foo_a.png"))
        );
        assert_eq!(find(&all, "", 5).len(), 1);
        assert_eq!(find(&all, "", 1).len(), 0);
        assert_eq!(find(&all, "thing", 0).len(), 1);

        let ta = parse_with_lang(text.as_bytes(), Path::new("/i"), true);
        assert_eq!(ta[0].name, "ஃபூ");
    }
}
