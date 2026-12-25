//! Installs, updates and removals, one after the other. The queue lives in the
//! program, not in a window: a closed sheet or window stops nothing, the
//! process stays until the work is done and says so with a notification.
//! `worker` does the work; this part keeps the state.

use std::{
    path::PathBuf,
    sync::{
        Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Install(Vec<String>),
    /// A package file as it was confirmed. `removes` are the packages the
    /// person was told would go.
    Deb {
        path: PathBuf,
        package: String,
        version: String,
        removes: Vec<String>,
    },
    /// `data` goes to the Trash once the package has gone.
    Remove { package: String, data: Vec<PathBuf> },
    /// Everything when empty.
    Update(Vec<String>),
    CleanUp,
    Undo,
    /// Fetch the package lists.
    Refresh,
}

impl What {
    /// Whether it changes this package.
    pub fn touches(&self, name: &str) -> bool {
        match self {
            Self::Install(names) | Self::Update(names) => names.iter().any(|n| n == name),
            Self::Deb { package, .. } | Self::Remove { package, .. } => package == name,
            _ => false,
        }
    }
}

/// What a running job is at, as `nexus-appd` says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// apt is taken by the background updates or another program.
    Lock,
    /// With the bytes to fetch, 0 when not known.
    Download(u64),
    /// The old versions are being packed for an undo.
    Keep,
    Install,
    Remove,
    Other,
}

impl Step {
    /// The stage word of the service's signal.
    pub fn read(stage: &str) -> Self {
        let mut words = stage.split(' ');
        match words.next() {
            Some("wait") => Self::Lock,
            Some("download") => {
                Self::Download(words.next().and_then(|n| n.parse().ok()).unwrap_or(0))
            }
            Some("keep") => Self::Keep,
            Some("install") => Self::Install,
            Some("remove") => Self::Remove,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Behind another job; by its name, when it is one of this program's.
    Waiting(Option<String>),
    /// Asked for; a password may be wanted.
    Starting,
    /// The step and, where there is one, the percent.
    Working(Step, Option<u32>),
    Done,
    /// What the service said.
    Failed(String),
    /// The disk is too full to keep an undo: the person decides.
    NoRoom,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: u64,
    pub what: What,
    /// What people call it: a package or an app.
    pub name: String,
    pub state: State,
    pub without_undo: bool,
    /// Its sheet is in front of the person: no notification needed.
    pub shown: bool,
}

impl Item {
    pub fn active(&self) -> bool {
        matches!(
            self.state,
            State::Waiting(_) | State::Starting | State::Working(..)
        )
    }

    /// Whether it has changed nothing yet, so that it may be cancelled.
    pub fn cancellable(&self) -> bool {
        matches!(
            self.state,
            State::Waiting(_) | State::Working(Step::Lock | Step::Download(_), _)
        )
    }

    pub fn percent(&self) -> Option<u32> {
        match self.state {
            State::Working(_, percent) => percent,
            _ => None,
        }
    }

    /// "Installing Brave".
    pub fn doing(&self) -> String {
        let name = &self.name;
        match &self.what {
            What::Install(_) | What::Deb { .. } => format!("Installing {name}"),
            What::Remove { .. } => format!("Removing {name}"),
            What::Update(one) if !one.is_empty() => format!("Updating {name}"),
            What::Update(_) => "Updating".into(),
            What::CleanUp => "Cleaning up".into(),
            What::Undo => "Undoing the last update".into(),
            What::Refresh => "Checking for updates".into(),
        }
    }

    /// What the finished sheet and the notification say.
    pub fn outcome(&self) -> String {
        let name = &self.name;
        let failed = matches!(self.state, State::Failed(_));
        match (&self.what, failed) {
            (What::Install(_) | What::Deb { .. }, false) => format!("{name} is installed"),
            (What::Install(_) | What::Deb { .. }, true) => format!("{name} was not installed"),
            (What::Remove { .. }, false) => format!("{name} is removed"),
            (What::Remove { .. }, true) => format!("{name} was not removed"),
            (What::Update(one), false) if !one.is_empty() => format!("{name} is updated"),
            (What::Update(_), false) => "Updates are installed".into(),
            (What::Update(_), true) => "Updating did not work".into(),
            (What::CleanUp, false) => "Cleaned up".into(),
            (What::CleanUp, true) => "Cleaning up did not work".into(),
            (What::Undo, false) => "The last update is undone".into(),
            (What::Undo, true) => "The update was not undone".into(),
            (What::Refresh, false) => "Checked for updates".into(),
            (What::Refresh, true) => "Checking for updates did not work".into(),
        }
    }

    /// One line for where it is.
    pub fn line(&self) -> String {
        match &self.state {
            State::Waiting(Some(other)) => format!("Waiting for {other}"),
            State::Waiting(None) => "Waiting for another install".into(),
            State::Starting => "Starting".into(),
            State::Working(step, percent) => {
                let at = percent.map_or_else(String::new, |p| format!(", {p} %"));
                match step {
                    Step::Lock => "Waiting for background updates".into(),
                    Step::Download(0) => format!("Downloading{at}"),
                    Step::Download(bytes) => {
                        format!("Downloading{at} of {}", crate::model::size(bytes.div_ceil(1000)))
                    }
                    Step::Keep => "Keeping the old versions for an undo".into(),
                    Step::Install if percent.is_some() => format!("Installing{at}"),
                    Step::Remove if percent.is_some() => format!("Removing{at}"),
                    _ => self.doing(),
                }
            }
            State::Done | State::Failed(_) => self.outcome(),
            State::NoRoom => "No room to keep an undo".into(),
        }
    }
}

/// What went wrong, for people. The service's own words go under "Details".
pub fn plainly(error: &str) -> &'static str {
    let e = error.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    if has(&["cancelled", "dismissed"]) {
        "It was cancelled. Nothing was changed."
    } else if has(&["not enough free space", "no space left", "enough space"]) {
        "There is not enough free space on the disk."
    } else if has(&["failed to fetch", "unable to fetch", "could not resolve", "connect"]) {
        "The download did not work. Check the network and try again."
    } else if has(&["unmet dependencies", "broken packages", "depends:"]) {
        "It needs other packages that this computer cannot get."
    } else if has(&["post-installation", "pre-installation", "subprocess", "sub-process"]) {
        "The package could not be set up."
    } else {
        "Something went wrong. Details say what."
    }
}

#[derive(Debug, Default)]
pub struct Queue {
    pub items: Vec<Item>,
    last: u64,
}

impl Queue {
    /// Join the line; the same job asked twice is one.
    pub fn add(&mut self, what: What, name: String) -> u64 {
        if let Some(had) = self.items.iter().find(|i| i.active() && i.what == what) {
            return had.id;
        }
        let ahead = self.items.iter().find(|i| i.active()).map(|i| i.name.clone());
        self.last += 1;
        self.items.push(Item {
            id: self.last,
            what,
            name,
            state: match ahead {
                Some(name) => State::Waiting(Some(name)),
                None => State::Starting,
            },
            without_undo: false,
            shown: false,
        });
        self.last
    }

    pub fn get(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    /// The one whose turn it is.
    pub fn next(&self) -> Option<&Item> {
        self.items.iter().find(|i| i.active())
    }

    pub fn set(&mut self, id: u64, state: State) {
        if let Some(i) = self.get_mut(id) {
            i.state = state;
        }
        // Those behind wait for whoever is in front now.
        let front = self.next().map(|i| (i.id, i.name.clone()));
        if let Some((first, name)) = front {
            for i in &mut self.items {
                if i.id != first && i.active() {
                    i.state = State::Waiting(Some(name.clone()));
                }
            }
        }
    }

    /// Take it out of the line, if its work has not begun.
    pub fn cancel(&mut self, id: u64) -> bool {
        let waiting = self
            .get(id)
            .is_some_and(|i| matches!(i.state, State::Waiting(_)));
        if waiting {
            self.items.retain(|i| i.id != id);
        }
        waiting
    }

    pub fn show(&mut self, id: Option<u64>) {
        for i in &mut self.items {
            i.shown = Some(i.id) == id;
        }
        // Finished and no longer looked at: gone.
        self.items.retain(|i| i.active() || i.shown);
    }

    /// Once more, after "Continue anyway".
    pub fn retry_without_undo(&mut self, id: u64) {
        if let Some(i) = self.get_mut(id)
            && i.state == State::NoRoom
        {
            i.without_undo = true;
            i.state = State::Starting;
        }
    }
}

type Watcher = Box<dyn Fn() -> bool + Send>;

struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
    watchers: Mutex<Vec<Watcher>>,
    windows: AtomicUsize,
}

static SHARED: Shared = Shared {
    queue: Mutex::new(Queue {
        items: Vec::new(),
        last: 0,
    }),
    changed: Condvar::new(),
    watchers: Mutex::new(Vec::new()),
    windows: AtomicUsize::new(0),
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Look at the queue, or change it; a change wakes the worker and the windows.
pub fn read<T>(f: impl FnOnce(&Queue) -> T) -> T {
    f(&lock(&SHARED.queue))
}

pub fn change<T>(f: impl FnOnce(&mut Queue) -> T) -> T {
    let out = f(&mut lock(&SHARED.queue));
    SHARED.changed.notify_all();
    lock(&SHARED.watchers).retain(|w| w());
    out
}

/// Sleep until there is work.
pub(crate) fn next_job() -> Item {
    let mut queue = lock(&SHARED.queue);
    loop {
        if let Some(item) = queue.next() {
            return item.clone();
        }
        queue = SHARED
            .changed
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

/// `told` is called after each change until it returns false.
pub fn watch(told: impl Fn() -> bool + Send + 'static) {
    lock(&SHARED.watchers).push(Box::new(told));
}

/// Whether work is running or waiting.
pub fn busy() -> bool {
    read(|q| q.next().is_some())
}

pub fn window_opened() {
    SHARED.windows.fetch_add(1, Ordering::SeqCst);
}

pub fn window_closed() {
    if SHARED.windows.fetch_sub(1, Ordering::SeqCst) == 1 {
        change(|q| q.show(None));
    }
}

pub fn windows() -> usize {
    SHARED.windows.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install(name: &str) -> What {
        What::Install(vec![name.into()])
    }

    #[test]
    fn a_second_install_waits_in_line_and_is_not_asked_twice() {
        let mut q = Queue::default();
        let brave = q.add(install("brave"), "Brave".into());
        assert_eq!(q.add(install("brave"), "Brave".into()), brave);
        let vlc = q.add(install("vlc"), "VLC".into());
        assert_eq!(q.get(vlc).unwrap().line(), "Waiting for Brave");
        q.set(brave, State::Working(Step::Install, Some(30)));
        assert_eq!(q.get(brave).unwrap().line(), "Installing, 30 %");
        assert!(!q.get(brave).unwrap().cancellable() && q.get(vlc).unwrap().cancellable());
        assert_eq!(q.next().unwrap().id, brave);
        q.set(brave, State::Done);
        assert_eq!(q.next().unwrap().id, vlc);
    }

    #[test]
    fn only_what_waits_can_be_cancelled_and_unwatched_results_go() {
        let mut q = Queue::default();
        let a = q.add(install("a"), "A".into());
        let b = q.add(install("b"), "B".into());
        q.set(a, State::Working(Step::Install, None));
        assert!(!q.cancel(a));
        assert!(q.cancel(b));
        q.show(Some(a));
        q.set(a, State::Done);
        assert!(q.get(a).is_some());
        q.show(None);
        assert!(q.items.is_empty());
    }

    #[test]
    fn the_services_stages_are_read() {
        assert_eq!(Step::read("download 2500000"), Step::Download(2_500_000));
        assert_eq!(Step::read("wait"), Step::Lock);
        assert_eq!(Step::read("Unpacking vlc"), Step::Other);
        let mut q = Queue::default();
        let id = q.add(install("vlc"), "VLC".into());
        q.set(id, State::Working(Step::Download(2_500_000), Some(45)));
        assert_eq!(q.get(id).unwrap().line(), "Downloading, 45 % of 3 MB");
        assert!(q.get(id).unwrap().cancellable());
    }

    #[test]
    fn errors_are_said_plainly() {
        assert!(plainly("E: Failed to fetch http://x  Connection failed").contains("network"));
        assert!(plainly("Sub-process /usr/bin/dpkg returned an error code (1)").contains("set up"));
        assert!(plainly("Cancelled.").contains("Nothing was changed"));
    }
}
