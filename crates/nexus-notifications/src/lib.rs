//! Notification daemon state engine (`org.freedesktop.Notifications` model).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Low,
    Normal,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    pub urgency: Urgency,
    pub ttl_ms: u32,
    pub read: bool,
}

pub struct NotificationCenter {
    next_id: u32,
    pub dnd: bool,
    pub max_history: usize,
    pub active_toasts: Vec<Notification>,
    pub history: Vec<Notification>,
}

impl Default for NotificationCenter {
    fn default() -> Self {
        Self {
            next_id: 1,
            dnd: false,
            max_history: 50,
            active_toasts: Vec::new(),
            history: Vec::new(),
        }
    }
}

impl NotificationCenter {
    pub fn push(
        &mut self,
        app: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
        urgency: Urgency,
        ttl_ms: u32,
    ) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let n = Notification {
            id,
            app: app.into(),
            title: title.into(),
            body: body.into(),
            urgency,
            ttl_ms: if urgency == Urgency::Critical { 0 } else { ttl_ms },
            read: false,
        };
        // Critical notifications bypass Do Not Disturb.
        if !self.dnd || urgency == Urgency::Critical {
            self.active_toasts.push(n.clone());
        }
        self.history.insert(0, n);
        if self.history.len() > self.max_history {
            self.history.truncate(self.max_history);
        }
        id
    }

    pub fn tick(&mut self, elapsed_ms: u32) {
        self.active_toasts.retain_mut(|t| {
            if t.ttl_ms == 0 {
                return true; // sticky / critical
            }
            if elapsed_ms >= t.ttl_ms {
                false
            } else {
                t.ttl_ms -= elapsed_ms;
                true
            }
        });
    }

    pub fn dismiss_toast(&mut self, id: u32) {
        self.active_toasts.retain(|t| t.id != id);
    }

    pub fn mark_all_read(&mut self) {
        for n in &mut self.history {
            n.read = true;
        }
    }

    pub fn unread_count(&self) -> usize {
        self.history.iter().filter(|n| !n.read).count()
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.active_toasts.clear();
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // reads better step by step
mod tests {
    use super::*;

    #[test]
    fn dnd_suppresses_normal_but_allows_critical() {
        let mut nc = NotificationCenter::default();
        nc.dnd = true;
        nc.push("Files", "Copied", "done", Urgency::Normal, 3000);
        assert!(nc.active_toasts.is_empty());
        assert_eq!(nc.history.len(), 1);
        nc.push("Battery", "Low", "5% left", Urgency::Critical, 3000);
        assert_eq!(nc.active_toasts.len(), 1);
        assert_eq!(nc.unread_count(), 2);
    }

    #[test]
    fn tick_expires_normal_but_keeps_critical() {
        let mut nc = NotificationCenter::default();
        let n1 = nc.push("A", "t", "b", Urgency::Normal, 2000);
        let n2 = nc.push("B", "c", "b", Urgency::Critical, 1000);
        nc.tick(1500);
        assert!(nc.active_toasts.iter().any(|t| t.id == n1));
        nc.tick(1000);
        assert!(!nc.active_toasts.iter().any(|t| t.id == n1));
        assert!(nc.active_toasts.iter().any(|t| t.id == n2));
    }

    #[test]
    fn history_is_capped() {
        let mut nc = NotificationCenter::default();
        nc.max_history = 3;
        for i in 0..10 {
            nc.push("App", format!("T{i}"), "b", Urgency::Normal, 1000);
        }
        assert_eq!(nc.history.len(), 3);
        assert_eq!(nc.history[0].title, "T9");
    }

    #[test]
    fn dismiss_mark_read_and_clear() {
        let mut nc = NotificationCenter::default();
        let id1 = nc.push("A", "1", "b", Urgency::Normal, 0); // sticky
        nc.push("B", "2", "b", Urgency::Low, 100);
        nc.tick(500);
        assert_eq!(nc.active_toasts.len(), 1);
        assert_eq!(nc.active_toasts[0].id, id1);
        nc.dismiss_toast(id1);
        assert!(nc.active_toasts.is_empty());
        nc.mark_all_read();
        assert_eq!(nc.unread_count(), 0);
        nc.clear_history();
        assert!(nc.history.is_empty());
    }
}
