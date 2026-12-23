//! Clipboard history. Kept in memory only, except what the user pins.

use std::{path::Path, sync::Arc};

/// Entries kept besides the pinned ones, and the most their bytes may sum to.
const KEEP: usize = 30;
const BYTES: usize = 32 << 20;
/// Larger copies are not remembered.
pub const ENTRY: usize = 8 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(Arc<str>),
    /// A PNG file's bytes.
    Image(Arc<[u8]>),
}

impl Content {
    fn len(&self) -> usize {
        match self {
            Self::Text(t) => t.len(),
            Self::Image(b) => b.len(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: u64,
    pub content: Content,
    pub pinned: bool,
}

/// Whether the types a program offers say the content is secret, or not
/// meant for a history.
pub fn secret(mimes: &[String]) -> bool {
    mimes.iter().any(|m| {
        let m = m.to_ascii_lowercase();
        m.contains("passwordmanagerhint")
            || m == "application/x-nexus-secret"
            || m.contains("excludeclipboardcontentfrommonitorprocessing")
    })
}

#[derive(Debug, Default)]
pub struct History {
    /// Newest first.
    pub entries: Vec<Entry>,
    next: u64,
}

impl History {
    /// Remember a copy. The same content again moves to the front.
    pub fn push(&mut self, content: Content) {
        if content.len() > ENTRY || content.len() == 0 {
            return;
        }
        if let Some(at) = self.entries.iter().position(|e| e.content == content) {
            let e = self.entries.remove(at);
            self.entries.insert(0, e);
            return;
        }
        self.next += 1;
        self.entries.insert(
            0,
            Entry {
                id: self.next,
                content,
                pinned: false,
            },
        );
        let (mut kept, mut bytes) = (0, 0);
        self.entries.retain(|e| {
            if e.pinned {
                return true;
            }
            kept += 1;
            bytes += e.content.len();
            kept <= KEEP && bytes <= BYTES
        });
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn remove(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
    }

    /// Everything but the pins.
    pub fn clear(&mut self) {
        self.entries.retain(|e| e.pinned);
    }

    pub fn pin(&mut self, id: u64, on: bool) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.pinned = on;
        }
    }

    /// Pinned first, then by age; only those containing `query`.
    pub fn view(&self, query: &str) -> Vec<&Entry> {
        let q = query.to_lowercase();
        let matches = |e: &&Entry| match &e.content {
            Content::Text(t) => t.to_lowercase().contains(&q),
            Content::Image(_) => q.is_empty(),
        };
        let mut out: Vec<&Entry> = self.entries.iter().filter(matches).collect();
        out.sort_by_key(|e| !e.pinned);
        out
    }

    /// The pins as files in `dir`, readable only by the user.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        match std::fs::remove_dir_all(dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        for (i, e) in self.entries.iter().filter(|e| e.pinned).enumerate() {
            let (name, bytes): (String, &[u8]) = match &e.content {
                Content::Text(t) => (format!("{i:03}.txt"), t.as_bytes()),
                Content::Image(b) => (format!("{i:03}.png"), b),
            };
            nexus_config::write_atomic(&dir.join(name), bytes)?;
        }
        Ok(())
    }

    pub fn load(&mut self, dir: &Path) {
        let Ok(files) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<_> = files.flatten().map(|f| f.path()).collect();
        paths.sort();
        for path in paths.into_iter().rev() {
            let content = match path.extension().and_then(|e| e.to_str()) {
                Some("txt") => std::fs::read_to_string(&path)
                    .ok()
                    .map(|t| Content::Text(t.into())),
                Some("png") => std::fs::read(&path).ok().map(|b| Content::Image(b.into())),
                _ => None,
            };
            if let Some(content) = content {
                self.push(content);
                if let Some(first) = self.entries.first_mut() {
                    first.pinned = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Content {
        Content::Text(t.into())
    }

    #[test]
    fn secrets_are_recognised() {
        assert!(secret(&[
            "text/plain".into(),
            "x-kde-passwordManagerHint".into()
        ]));
        assert!(!secret(&["text/plain".into()]));
    }

    #[test]
    fn keeps_pins_and_bounds_the_rest() {
        let mut h = History::default();
        h.push(text("keep me"));
        h.pin(1, true);
        for i in 0..50 {
            h.push(text(&format!("item {i}")));
        }
        assert_eq!(h.entries.len(), KEEP + 1);
        h.push(text("item 30"));
        assert_eq!(h.entries[0].content, text("item 30"));
        assert_eq!(h.view("")[0].content, text("keep me"));
        assert_eq!(h.view("ITEM 49").len(), 1);
        h.clear();
        assert_eq!(h.entries.len(), 1);

        let dir = std::env::temp_dir().join(format!("nexus-pins-{}", std::process::id()));
        h.save(&dir).unwrap();
        let mut back = History::default();
        back.load(&dir);
        assert_eq!(back.entries.len(), 1);
        assert!(back.entries[0].pinned);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
