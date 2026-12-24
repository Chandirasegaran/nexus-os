//! What the windows hear from the player and the library.

use crate::library::Library;
use crate::player::Now;
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Debug, Clone)]
pub enum Update {
    Now(Arc<Now>),
    Library(Arc<Library>),
    /// Something to tell the person.
    Said(String),
    /// Another program asked for the window.
    Raise,
}

static LISTEN: Mutex<Vec<UnboundedSender<Update>>> = Mutex::new(Vec::new());
static OWN: Mutex<Vec<UnboundedSender<Update>>> = Mutex::new(Vec::new());
static LIBRARY: Mutex<Option<Arc<Library>>> = Mutex::new(None);
static NOW: Mutex<Option<Arc<Now>>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn listen() -> UnboundedReceiver<Update> {
    let (tx, rx) = unbounded();
    let _ = tx.unbounded_send(Update::Library(library()));
    let _ = tx.unbounded_send(Update::Now(now()));
    lock(&LISTEN).push(tx);
    rx
}

/// For parts of the program that are not windows.
pub fn follow() -> UnboundedReceiver<Update> {
    let (tx, rx) = unbounded();
    lock(&OWN).push(tx);
    rx
}

/// Whether any window is there to hear.
pub fn heard() -> bool {
    let mut all = lock(&LISTEN);
    all.retain(|s| !s.is_closed());
    !all.is_empty()
}

pub fn send(u: Update) {
    match &u {
        Update::Now(n) => *lock(&NOW) = Some(n.clone()),
        Update::Library(l) => *lock(&LIBRARY) = Some(l.clone()),
        _ => {}
    }
    lock(&OWN).retain(|s| s.unbounded_send(u.clone()).is_ok());
    lock(&LISTEN).retain(|s| s.unbounded_send(u.clone()).is_ok());
}

pub fn library() -> Arc<Library> {
    lock(&LIBRARY).clone().unwrap_or_default()
}

pub fn now() -> Arc<Now> {
    lock(&NOW).clone().unwrap_or_default()
}
