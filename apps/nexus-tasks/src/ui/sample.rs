//! Readings once a second from a thread of their own, and none while no window
//! of ours can be seen.

use iced::Task;
use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use nexus_ipc::{Client, Event, Reply, Request};
use nexus_tasks::group::Window;
use nexus_tasks::machine::{Machine, Reader};
use nexus_tasks::proc::{self, Process, Table};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Sample {
    pub machine: Machine,
    pub procs: Arc<Vec<Process>>,
    pub windows: Arc<Vec<Window>>,
    /// Proportional memory of the processes asked about.
    pub pss: Option<u64>,
    /// Seconds with no reading before this one.
    pub missed: u32,
}

#[derive(Default)]
struct State {
    hidden: bool,
    now: bool,
    selected: Vec<i32>,
}

#[derive(Default)]
pub struct Control {
    state: Mutex<State>,
    wake: Condvar,
}

impl Control {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Read again at once, for this selection.
    pub fn select(&self, pids: Vec<i32>) {
        let mut s = self.lock();
        if s.selected != pids {
            s.selected = pids;
            s.now = true;
            self.wake.notify_all();
        }
    }

    pub fn refresh(&self) {
        self.lock().now = true;
        self.wake.notify_all();
    }

    fn hide(&self, hidden: bool) {
        let mut s = self.lock();
        if s.hidden != hidden {
            s.hidden = hidden;
            self.wake.notify_all();
        }
    }
}

fn windows_of(client: &mut Option<Client>) -> Vec<Window> {
    if client.is_none() {
        *client = Client::connect().ok();
    }
    let Some(c) = client else { return Vec::new() };
    match c.request(&Request::Windows) {
        Ok(Reply::Windows { windows }) => windows
            .into_iter()
            .filter(|w| w.pid > 0)
            .map(|w| Window {
                id: w.id,
                pid: w.pid,
                app_id: nexus_tasks::clean(&w.app_id),
            })
            .collect(),
        _ => {
            *client = None;
            Vec::new()
        }
    }
}

/// Sleep in the compositor's events until what can be seen changes.
fn watch_sight(control: Arc<Control>) {
    let me = std::process::id() as i32;
    std::thread::spawn(move || {
        let Ok(mut events) = Client::connect() else {
            return;
        };
        let Ok(mut asks) = Client::connect() else {
            return;
        };
        if events.send(&Request::Subscribe).is_err() {
            return;
        }
        while let Ok(Some(line)) = events.line() {
            if !matches!(
                serde_json::from_str::<Event>(&line),
                Ok(Event::Windows { .. } | Event::Outputs { .. })
            ) {
                continue;
            }
            let (Ok(Reply::Windows { windows }), Ok(Reply::Outputs { outputs })) = (
                asks.request(&Request::Windows),
                asks.request(&Request::Outputs),
            ) else {
                return;
            };
            let mut ours = windows.iter().filter(|w| w.pid == me).peekable();
            let hidden = ours.peek().is_some()
                && ours.all(|w| {
                    w.minimized
                        || outputs
                            .iter()
                            .any(|o| o.name == w.output && o.active_workspace != w.workspace)
                });
            control.hide(hidden);
        }
    });
}

fn run(control: &Control, out: &UnboundedSender<Sample>) {
    let mut table = Table::new();
    let mut machine = Reader::default();
    let mut client = None;
    // Two readings close together, so the first picture has shares in it.
    table.read();
    machine.read();
    std::thread::sleep(Duration::from_millis(250));
    let mut last = Instant::now();
    loop {
        let selected = control.lock().selected.clone();
        let pss = (!selected.is_empty())
            .then(|| selected.iter().map(|&p| proc::pss(p)).sum::<Option<u64>>())
            .flatten();
        let missed = (last.elapsed().as_secs_f32().round() as u32).saturating_sub(1);
        last = Instant::now();
        let sample = Sample {
            procs: Arc::new(table.read()),
            machine: machine.read(),
            windows: Arc::new(windows_of(&mut client)),
            pss,
            missed,
        };
        if out.unbounded_send(sample).is_err() {
            return;
        }
        let mut state = control.lock();
        let due = Instant::now() + Duration::from_secs(1);
        loop {
            if std::mem::take(&mut state.now) {
                // Not so close that the shares mean nothing.
                drop(state);
                std::thread::sleep(Duration::from_millis(100));
                break;
            }
            if state.hidden {
                state = control
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                if !state.hidden {
                    break;
                }
                continue;
            }
            let Some(left) = due.checked_duration_since(Instant::now()) else {
                break;
            };
            state = control
                .wake
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

pub fn start(control: Arc<Control>) -> Task<Sample> {
    let (tx, rx) = unbounded();
    watch_sight(control.clone());
    std::thread::spawn(move || run(&control, &tx));
    Task::run(rx, |s| s)
}
