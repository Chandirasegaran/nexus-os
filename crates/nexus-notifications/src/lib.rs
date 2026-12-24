//! The notification history and the `org.freedesktop.Notifications` server.
//! Drawing is the shell's job.

mod server;

pub use server::{Request, Server, serve};
use std::{sync::Arc, time::SystemTime};

/// How many notifications are remembered.
pub const HISTORY: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

/// A picture sent inside the notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

/// A `timeout_ms` that means: as long as the user chose in Settings.
pub const USERS_TIMEOUT: u32 = u32::MAX;

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    /// Icon name or path the sender gave.
    pub icon: String,
    /// The sender's desktop file id, if it said.
    pub desktop_entry: String,
    pub summary: String,
    pub body: String,
    pub image: Option<Image>,
    /// A picture file the sender named.
    pub image_path: Option<String>,
    /// Key and label.
    pub actions: Vec<(String, String)>,
    pub urgency: Urgency,
    /// The sender plays its own sound.
    pub silent: bool,
    /// How long the toast stays; `None` until dismissed.
    pub timeout_ms: Option<u32>,
    /// Not to be kept in the history.
    pub transient: bool,
    pub time: SystemTime,
}

impl Note {
    pub fn new(id: u32, app: &str, summary: &str, body: &str) -> Self {
        Self {
            id,
            app: app.into(),
            icon: String::new(),
            desktop_entry: String::new(),
            summary: summary.into(),
            body: body.into(),
            image: None,
            image_path: None,
            actions: Vec::new(),
            urgency: Urgency::Normal,
            silent: false,
            timeout_ms: Some(5000),
            transient: false,
            time: SystemTime::now(),
        }
    }

    /// The action a click on the notification itself runs.
    pub fn default_action(&self) -> Option<&str> {
        self.actions
            .iter()
            .find(|(k, _)| k == "default")
            .map(|(k, _)| k.as_str())
    }
}

/// Newest last.
#[derive(Debug, Default)]
pub struct Center {
    notes: Vec<Note>,
    unread: Vec<u32>,
}

impl Center {
    /// Add, or replace the one with the same id.
    pub fn push(&mut self, note: Note) {
        self.remove(note.id);
        self.unread.push(note.id);
        self.notes.push(note);
        while self.notes.len() > HISTORY {
            let old = self.notes.remove(0);
            self.unread.retain(|i| *i != old.id);
        }
    }

    pub fn get(&self, id: u32) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }

    pub fn remove(&mut self, id: u32) -> Option<Note> {
        self.unread.retain(|i| *i != id);
        let at = self.notes.iter().position(|n| n.id == id)?;
        Some(self.notes.remove(at))
    }

    pub fn clear(&mut self) -> Vec<u32> {
        self.unread.clear();
        self.notes.drain(..).map(|n| n.id).collect()
    }

    pub fn mark_read(&mut self) {
        self.unread.clear();
    }

    pub fn len(&self) -> usize {
        self.notes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    pub fn unread(&self) -> usize {
        self.unread.len()
    }

    /// Unread ones from the app with this desktop file id or name.
    pub fn unread_for(&self, id: &str, name: &str) -> usize {
        self.notes
            .iter()
            .filter(|n| self.unread.contains(&n.id))
            .filter(|n| n.desktop_entry == id || n.app.eq_ignore_ascii_case(name))
            .count()
    }

    /// One group per app, the app that spoke last first; newest first inside.
    pub fn groups(&self) -> Vec<(&str, Vec<&Note>)> {
        let mut groups: Vec<(&str, Vec<&Note>)> = Vec::new();
        for note in self.notes.iter().rev() {
            match groups.iter_mut().find(|(app, _)| *app == note.app) {
                Some((_, list)) => list.push(note),
                None => groups.push((&note.app, vec![note])),
            }
        }
        groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_replaces_and_counts() {
        let mut c = Center::default();
        c.push(Note::new(1, "Mail", "a", ""));
        c.push(Note::new(2, "Chat", "b", ""));
        c.push(Note::new(3, "Mail", "c", ""));
        let g = c.groups();
        assert_eq!(g[0].0, "Mail");
        assert_eq!(g[0].1.len(), 2);
        assert_eq!(g[0].1[0].summary, "c");
        c.push(Note::new(2, "Chat", "b again", ""));
        assert_eq!(c.len(), 3);
        assert_eq!(c.unread_for("mail", "mail"), 2);
        c.mark_read();
        assert_eq!(c.unread(), 0);
        for i in 10..(20 + HISTORY as u32) {
            c.push(Note::new(i, "x", "", ""));
        }
        assert_eq!(c.len(), HISTORY);
    }
}
