//! What was installed when, from apt's own log.

use super::PACKAGE;
use crate::apt::read;
use std::path::Path;

const LOG: &str = "/var/log/apt/history.log";
/// Enough to scroll through.
const MOST: usize = 30;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    /// `2026-12-25 13:05`.
    pub when: String,
    /// The NexusOS this put in place.
    pub system: Option<String>,
    /// Upgraded packages other than it.
    pub packages: Vec<String>,
}

/// `name:arch (old, new), name:arch (version, automatic)`.
fn items(line: &str) -> Vec<(String, Vec<String>)> {
    line.split("), ")
        .filter_map(|item| {
            let (name, rest) = item.split_once(" (")?;
            Some((
                crate::base_name(name.trim()).to_owned(),
                rest.trim_end_matches(')').split(", ").map(str::to_owned).collect(),
            ))
        })
        .collect()
}

/// Newest first. Installing an app is not an update and is left out.
pub fn parse(log: &str) -> Vec<Entry> {
    let mut all = Vec::new();
    for block in log.split("\n\n") {
        let mut entry = Entry::default();
        for line in block.lines() {
            if let Some(date) = line.strip_prefix("Start-Date: ") {
                entry.when = date.split_whitespace().collect::<Vec<_>>().join(" ");
                entry.when.truncate(16);
            } else if let Some(list) = line.strip_prefix("Upgrade: ") {
                for (name, versions) in items(list) {
                    if name == PACKAGE {
                        entry.system = versions.get(1).cloned();
                    } else {
                        entry.packages.push(name);
                    }
                }
            } else if let Some(list) = line.strip_prefix("Downgrade: ") {
                // An undo.
                for (name, versions) in items(list) {
                    if name == PACKAGE {
                        entry.system = versions.get(1).cloned();
                    } else {
                        entry.packages.push(name);
                    }
                }
            } else if let Some(list) = line.strip_prefix("Install: ") {
                if let Some((_, v)) = items(list).into_iter().find(|i| i.0 == PACKAGE) {
                    entry.system = v.first().cloned();
                }
            }
        }
        if entry.system.is_some() || !entry.packages.is_empty() {
            all.push(entry);
        }
    }
    all.reverse();
    all.truncate(MOST);
    all
}

pub fn read_log() -> Vec<Entry> {
    let path = std::env::var_os("NEXUS_APT_LOG").map_or_else(|| LOG.into(), std::path::PathBuf::from);
    let mut text = String::new();
    let older = format!("{}.1.gz", path.display());
    if Path::new(&older).exists() {
        text.push_str(&read("/usr/bin/zcat", &["--", &older]).unwrap_or_default());
        text.push('\n');
    }
    text.push_str(&std::fs::read_to_string(path).unwrap_or_default());
    parse(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_apts_log() {
        let log = "Start-Date: 2026-12-20  10:00:01\nCommandline: apt-get install vlc\nInstall: vlc:amd64 (1)\nEnd-Date: x\n\nStart-Date: 2026-12-24  21:10:00\nInstall: libx:amd64 (2, automatic), nexusos:amd64 (0.1.1)\n\nStart-Date: 2026-12-25  02:00:09\nUpgrade: nexusos:amd64 (0.1.1, 0.1.2), firefox-esr:amd64 (1, 2)\nEnd-Date: x\n";
        let all = parse(log);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].when, "2026-12-25 02:00");
        assert_eq!(all[0].system.as_deref(), Some("0.1.2"));
        assert_eq!(all[0].packages, ["firefox-esr"]);
        assert_eq!(all[1].system.as_deref(), Some("0.1.1"));
    }
}
