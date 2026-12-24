//! Pictures read on their own threads, with the next and previous one kept
//! ready.

use crate::decode::{self, Ask, Meta, Shot};
use iced::Task;
use iced::advanced::image::Handle;
use iced::futures::channel::oneshot;
use std::path::PathBuf;
use std::sync::Arc;

/// A file and the quarter turns the person added.
pub type Key = (PathBuf, u8);

#[derive(Debug)]
pub struct Pic {
    pub frames: Vec<(u32, Handle)>,
    pub size: (u32, u32),
    pub full: (u32, u32),
    pub vector: bool,
    pub meta: Meta,
    pub asked: (u32, u32),
}

impl Pic {
    pub fn of(shot: Shot, asked: (u32, u32)) -> Self {
        let (w, h) = shot.size;
        Self {
            frames: shot
                .frames
                .into_iter()
                .map(|(ms, p)| (ms, Handle::from_rgba(w, h, p)))
                .collect(),
            size: shot.size,
            full: shot.full,
            vector: shot.vector,
            meta: shot.meta,
            asked,
        }
    }
}

pub type Loaded = Result<Arc<Pic>, String>;

pub fn open(key: &Key, fit: (u32, u32)) -> Loaded {
    let ask = Ask {
        fit,
        region: None,
        turn: key.1,
    };
    decode::load(&key.0, &ask).map(|s| Arc::new(Pic::of(s, fit)))
}

/// Run `work` on a thread of its own.
pub fn beside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Task<Option<T>> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    Task::perform(rx, Result::ok)
}

#[derive(Default)]
pub struct Cache {
    ready: Vec<(Key, Loaded)>,
    flying: Vec<Key>,
}

impl Cache {
    pub fn get(&self, key: &Key) -> Option<&Loaded> {
        self.ready.iter().find(|r| &r.0 == key).map(|r| &r.1)
    }

    pub fn flying(&mut self, key: Key) {
        self.flying.push(key);
    }

    pub fn put(&mut self, key: Key, got: Loaded) {
        self.flying.retain(|k| k != &key);
        self.ready.retain(|r| r.0 != key);
        self.ready.push((key, got));
    }

    /// The file changed or went.
    pub fn forget(&mut self, path: &std::path::Path) {
        self.ready.retain(|r| r.0.0 != path);
    }

    /// The one to read now, if any: the first of `wanted` (the picture shown,
    /// then its neighbours) that is neither here nor on its way. Everything
    /// else is let go.
    pub fn next(&mut self, wanted: &[Key], fit: (u32, u32)) -> Option<Key> {
        self.ready.retain(|r| wanted.contains(&r.0));
        let shown = wanted.first()?;
        let small = |got: &Loaded| {
            got.as_ref().is_ok_and(|p| {
                !p.vector
                    && p.size.0 < p.full.0
                    && (fit.0 > p.asked.0 * 6 / 5 || fit.1 > p.asked.1 * 6 / 5)
            })
        };
        let key = wanted.iter().find(|k| {
            !self.flying.contains(k)
                && match self.get(k) {
                    None => true,
                    // The window grew: read the shown one again.
                    Some(got) => *k == shown && small(got),
                }
        })?;
        // The one looked at does not wait; neighbours go one at a time.
        if key != shown && !self.flying.is_empty() {
            return None;
        }
        if self.flying.len() >= 3 {
            return None;
        }
        self.flying.push(key.clone());
        Some(key.clone())
    }
}
