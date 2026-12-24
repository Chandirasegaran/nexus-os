//! What plays now and what comes after.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Place in the order without shuffle.
    pub key: f64,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Queue {
    pub items: Arc<Vec<Item>>,
    pub at: usize,
    pub shuffle: bool,
    pub repeat: Repeat,
    seed: u64,
}

impl Queue {
    fn random(&mut self, below: usize) -> usize {
        if self.seed == 0 {
            self.seed = std::time::UNIX_EPOCH
                .elapsed()
                .map_or(1, |d| d.as_nanos() as u64)
                | 1;
        }
        // xorshift64
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed % below as u64) as usize
    }

    fn mix(&mut self, from: usize) {
        let mut items = self.items.to_vec();
        for i in (from + 1..items.len()).rev() {
            let j = from + self.random(i - from + 1);
            items.swap(i, j);
        }
        self.items = Arc::new(items);
    }

    pub fn current(&self) -> Option<&PathBuf> {
        self.items.get(self.at).map(|i| &i.path)
    }

    /// A new queue that starts at `start`.
    pub fn set(&mut self, paths: Vec<PathBuf>, start: usize) {
        let items = paths
            .into_iter()
            .enumerate()
            .map(|(i, path)| Item { key: i as f64, path })
            .collect::<Vec<_>>();
        self.at = start.min(items.len().saturating_sub(1));
        self.items = Arc::new(items);
        if self.shuffle && !self.items.is_empty() {
            let items = Arc::make_mut(&mut self.items);
            items.swap(0, self.at);
            self.at = 0;
            self.mix(1);
        }
    }

    pub fn set_shuffle(&mut self, on: bool) {
        if self.shuffle == on {
            return;
        }
        self.shuffle = on;
        if self.items.is_empty() {
            return;
        }
        if on {
            self.mix(self.at + 1);
        } else {
            let key = self.items[self.at.min(self.items.len() - 1)].key;
            let items = Arc::make_mut(&mut self.items);
            items.sort_by(|a, b| a.key.total_cmp(&b.key));
            self.at = items.iter().position(|i| i.key == key).unwrap_or(0);
        }
    }

    /// Where the song after this one is; `auto` when the song ended by itself.
    pub fn after(&self, auto: bool) -> Option<usize> {
        let n = self.items.len();
        if n == 0 {
            None
        } else if auto && self.repeat == Repeat::One {
            Some(self.at)
        } else if self.at + 1 < n {
            Some(self.at + 1)
        } else if self.repeat != Repeat::Off || !auto {
            Some(0)
        } else {
            None
        }
    }

    pub fn before(&self) -> usize {
        match self.at {
            0 if self.repeat == Repeat::All => self.items.len().saturating_sub(1),
            n => n.saturating_sub(1),
        }
    }

    /// Right after the current song, or at the end.
    pub fn add(&mut self, paths: Vec<PathBuf>, next: bool) {
        if paths.is_empty() {
            return;
        }
        let was_empty = self.items.is_empty();
        let at = if next && !was_empty { self.at + 1 } else { self.items.len() };
        let items = Arc::make_mut(&mut self.items);
        let top = items.iter().map(|i| i.key).fold(-1.0, f64::max);
        let (low, step) = if next && !was_empty {
            let low = items[self.at].key;
            let high = items.iter().map(|i| i.key).filter(|k| *k > low).fold(low + 1.0, f64::min);
            (low, (high - low) / (paths.len() + 1) as f64)
        } else {
            (top, 1.0)
        };
        for (n, path) in paths.into_iter().enumerate() {
            let key = low + step * (n + 1) as f64;
            items.insert(at + n, Item { key, path });
        }
    }

    pub fn remove(&mut self, i: usize) {
        if i >= self.items.len() {
            return;
        }
        Arc::make_mut(&mut self.items).remove(i);
        if i < self.at {
            self.at -= 1;
        }
        self.at = self.at.min(self.items.len().saturating_sub(1));
    }

    /// Drag a row from one place to another.
    pub fn shift(&mut self, from: usize, to: usize) {
        let n = self.items.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let items = Arc::make_mut(&mut self.items);
        let item = items.remove(from);
        items.insert(to, item);
        if self.at == from {
            self.at = to;
        } else if from < self.at && to >= self.at {
            self.at -= 1;
        } else if from > self.at && to <= self.at {
            self.at += 1;
        }
        if !self.shuffle {
            for (i, item) in items.iter_mut().enumerate() {
                item.key = i as f64;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(n: usize) -> Vec<PathBuf> {
        (0..n).map(|i| PathBuf::from(format!("/{i}"))).collect()
    }

    fn all(q: &Queue) -> Vec<PathBuf> {
        q.items.iter().map(|i| i.path.clone()).collect()
    }

    #[test]
    fn shuffle_keeps_the_song_and_comes_back() {
        let mut q = Queue::default();
        q.set(paths(50), 7);
        q.set_shuffle(true);
        assert_eq!(q.current(), Some(&PathBuf::from("/7")));
        assert_ne!(all(&q), paths(50));
        q.set_shuffle(false);
        assert_eq!((all(&q), q.at), (paths(50), 7));
    }

    #[test]
    fn repeat_and_ends() {
        let mut q = Queue::default();
        assert_eq!(q.after(true), None);
        q.set(paths(2), 1);
        assert_eq!((q.after(true), q.after(false)), (None, Some(0)));
        q.repeat = Repeat::All;
        assert_eq!(q.after(true), Some(0));
        q.repeat = Repeat::One;
        assert_eq!((q.after(true), q.after(false)), (Some(1), Some(0)));
    }

    #[test]
    fn add_remove_drag() {
        let mut q = Queue::default();
        q.set(paths(3), 1);
        q.add(vec!["/next".into()], true);
        q.add(vec!["/last".into()], false);
        assert_eq!(all(&q), ["/0", "/1", "/next", "/2", "/last"].map(PathBuf::from));
        q.shift(4, 0);
        assert_eq!((q.at, q.current()), (2, Some(&PathBuf::from("/1"))));
        q.remove(0);
        assert_eq!((q.at, q.current()), (1, Some(&PathBuf::from("/1"))));
        q.set_shuffle(true);
        q.set_shuffle(false);
        assert_eq!(all(&q), ["/0", "/1", "/next", "/2"].map(PathBuf::from));
    }
}
