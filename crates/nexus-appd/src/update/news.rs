//! "What's new": `docs/releases/VERSION.md`, one after the other. It comes from
//! the installed package or from the signed index, and is drawn as text only.

use super::newer;

/// The notes of the installed versions, shipped in the package.
pub const INSTALLED: &str = "/usr/share/nexusos/news.md";
/// The notes of the signed index, fetched by the check.
pub const OFFERED: &str = "news.md";
/// Longer than this is not a list of changes.
const MOST: usize = 256 << 10;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// The line on top.
    pub top: String,
    /// It fixes a security problem.
    pub security: bool,
    /// "New", "Better", "Fixed", "Known limits", with their points.
    pub sections: Vec<(String, Vec<String>)>,
}

fn clean(text: &str) -> String {
    crate::sanitize(&text.replace("**", "").replace('`', ""), 600)
}

/// Every release in `text`, newest first. What is not understood is left out.
pub fn parse(text: &str) -> Vec<Release> {
    let mut all: Vec<Release> = Vec::new();
    let mut end = text.len().min(MOST);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    for line in text[..end].lines() {
        if let Some(v) = line.strip_prefix("# NexusOS ") {
            all.push(Release {
                version: clean(v),
                ..Release::default()
            });
            continue;
        }
        let Some(now) = all.last_mut() else {
            continue;
        };
        if let Some(title) = line.strip_prefix("## ") {
            now.sections.push((clean(title), Vec::new()));
        } else if line.starts_with("Security:") {
            now.security = true;
        } else if let Some(point) = line.strip_prefix("- ") {
            if let Some((_, points)) = now.sections.last_mut() {
                points.push(clean(point));
            }
        } else if let Some(more) = line.strip_prefix("  ") {
            // A point that goes on in the next line.
            if let Some(point) = now.sections.last_mut().and_then(|s| s.1.last_mut()) {
                point.push(' ');
                point.push_str(&clean(more));
            }
        } else if !line.trim().is_empty() && !line.starts_with('!') && now.sections.is_empty() {
            if !now.top.is_empty() {
                now.top.push(' ');
            }
            now.top.push_str(&clean(line));
        }
    }
    all.sort_by(|a, b| {
        if newer(&a.version, &b.version) {
            std::cmp::Ordering::Less
        } else if newer(&b.version, &a.version) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    all
}

/// The releases after `from` up to and including `to`: what an update brings,
/// skipped versions included.
pub fn between<'a>(all: &'a [Release], from: &str, to: &str) -> Vec<&'a Release> {
    all.iter()
        .filter(|r| newer(&r.version, from) && !newer(&r.version, to))
        .collect()
}

pub fn read(path: &std::path::Path) -> Vec<Release> {
    std::fs::read_to_string(path).map_or_else(|_| Vec::new(), |t| parse(&t))
}

pub fn installed() -> Vec<Release> {
    let path = std::env::var_os("NEXUS_NEWS")
        .map_or_else(|| INSTALLED.into(), std::path::PathBuf::from);
    read(&path)
}

pub fn offered() -> Vec<Release> {
    read(&super::state_dir().join(OFFERED))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# NexusOS 0.1.1\nSmaller faults fixed.\n\n## Fixed\n- Start no longer doubles\n  letters.\n- `HDMI` sound.\n\n![x](y.png)\n# NexusOS 0.1.2\nA safer lock.\nSecurity: the lock screen.\n## New\n- One.\n";

    #[test]
    fn reads_releases_newest_first() {
        let all = parse(TEXT);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].version, "0.1.2");
        assert!(all[0].security && !all[1].security);
        assert_eq!(all[1].top, "Smaller faults fixed.");
        assert_eq!(
            all[1].sections,
            [(
                "Fixed".to_owned(),
                vec!["Start no longer doubles letters.".to_owned(), "HDMI sound.".to_owned()]
            )]
        );
    }

    #[test]
    fn skipped_versions_are_included() {
        let all = parse(TEXT);
        let v = |from, to| {
            between(&all, from, to)
                .iter()
                .map(|r| r.version.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(v("0.1.0", "0.1.2"), ["0.1.2", "0.1.1"]);
        assert_eq!(v("0.1.1", "0.1.2"), ["0.1.2"]);
        assert!(v("0.1.2", "0.1.2").is_empty());
    }
}
