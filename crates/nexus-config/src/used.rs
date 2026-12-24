//! What was used last: programs and settings pages, and what the person took
//! off the list. Files are in the desktop's `recently-used.xbel`. Both stay in
//! the person's own files (mode 600) and follow "keep recent files" in
//! Settings, Privacy.

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const MOST: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    App,
    Page,
    File,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    /// A desktop file id, or `page` or `page:row` of Settings.
    pub id: String,
    /// Seconds since 1970.
    pub when: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Used {
    /// When the list was last emptied: nothing older is shown.
    pub since: i64,
    /// Newest first.
    pub items: Vec<Item>,
    /// How often each settings page was opened; emptied with the list.
    pub counts: BTreeMap<String, u32>,
    /// Taken off the list: by key, when. Used again later, it comes back.
    pub removed: BTreeMap<String, i64>,
}

pub fn key(kind: Kind, id: &str) -> String {
    let kind = match kind {
        Kind::App => "app",
        Kind::Page => "page",
        Kind::File => "file",
    };
    format!("{kind}:{id}")
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs() as i64)
}

impl Used {
    pub fn add(&mut self, kind: Kind, id: &str, when: i64) {
        self.items.retain(|i| i.kind != kind || i.id != id);
        self.removed.remove(&key(kind, id));
        self.items.insert(
            0,
            Item {
                kind,
                id: id.to_owned(),
                when,
            },
        );
        self.items.truncate(MOST);
        if kind == Kind::Page {
            let n = self.counts.entry(id.to_owned()).or_default();
            *n = n.saturating_add(1);
        }
    }

    /// The settings pages opened most, the most first.
    pub fn most_opened(&self) -> Vec<&str> {
        let mut all: Vec<(&str, u32)> = self.counts.iter().map(|(k, n)| (k.as_str(), *n)).collect();
        all.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        all.into_iter().map(|a| a.0).collect()
    }

    pub fn remove(&mut self, kind: Kind, id: &str, when: i64) {
        self.items.retain(|i| i.kind != kind || i.id != id);
        self.removed.insert(key(kind, id), when);
    }

    /// Whether something last used at `when` belongs on the list.
    pub fn shows(&self, kind: Kind, id: &str, when: i64) -> bool {
        when > self.since
            && self
                .removed
                .get(&key(kind, id))
                .is_none_or(|&at| when > at)
    }
}

fn file() -> Option<PathBuf> {
    Some(crate::data_dir()?.join("used.toml"))
}

pub fn load() -> Used {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(used: &Used) -> io::Result<()> {
    let Some(file) = file() else {
        return Ok(());
    };
    let text = toml::to_string(used).map_err(io::Error::other)?;
    crate::write_atomic(&file, text.as_bytes())
}

/// Note that this was used, unless the person keeps no list.
pub fn record(kind: Kind, id: &str) {
    if !crate::load().settings.privacy.keep_recent {
        return;
    }
    let mut used = load();
    used.add(kind, id, now());
    if let Err(err) = save(&used) {
        eprintln!("cannot keep the list of recently used things: {err}");
    }
}

pub fn remove(kind: Kind, id: &str) -> io::Result<()> {
    let mut used = load();
    used.remove(kind, id, now());
    save(&used)
}

/// Empty the list, and the desktop's list of files with it.
pub fn clear() -> io::Result<()> {
    let files = crate::data_dir().and_then(|d| Some(d.parent()?.join("recently-used.xbel")));
    if let Some(files) = files
        && files.exists()
    {
        crate::write_atomic(
            &files,
            b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xbel version=\"1.0\">\n</xbel>\n",
        )?;
    }
    save(&Used {
        since: now(),
        ..Used::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_removed_until_used_again() {
        let mut u = Used::default();
        u.add(Kind::App, "a", 1);
        u.add(Kind::App, "b", 2);
        u.add(Kind::App, "a", 3);
        let ids: Vec<&str> = u.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        u.add(Kind::Page, "sound", 4);
        u.add(Kind::Page, "sound", 5);
        u.add(Kind::Page, "about", 6);
        assert_eq!(u.most_opened(), ["sound", "about"]);
        u.remove(Kind::File, "/f", 10);
        assert!(!u.shows(Kind::File, "/f", 9));
        assert!(u.shows(Kind::File, "/f", 11));
        for n in 0..50 {
            u.add(Kind::Page, &n.to_string(), n);
        }
        assert_eq!(u.items.len(), MOST);
        let back: Used = toml::from_str(&toml::to_string(&u).unwrap()).unwrap();
        assert_eq!(back.items, u.items);
    }
}
