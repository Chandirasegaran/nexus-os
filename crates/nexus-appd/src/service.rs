//! `org.nexusos.Apps1` on the system bus, and the window's way to call it.
//! Every method asks polkit about the program that sent it. One job at a time;
//! the service leaves a minute after its last request.

use crate::{
    BUS_NAME, BUS_PATH, DebInfo, Plan, Status, Stop,
    work::{Job, Work},
};
use async_io::Timer;
use async_signal::{Signal, Signals};
use futures_lite::{FutureExt as _, StreamExt as _};
use serde::de::DeserializeOwned;
use std::{
    collections::HashMap,
    os::fd::OwnedFd,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use zbus::{Connection, fdo::Error, message::Header, object_server::SignalEmitter, zvariant};

const LOOK: &str = "org.nexusos.apps.look";
const CHANGE: &str = "org.nexusos.apps.change";
const UNDO: &str = "org.nexusos.apps.undo";
const CHOICES: &str = "org.nexusos.apps.choices";
const RESTORE: &str = "org.nexusos.apps.restore";
const IDLE: Duration = Duration::from_secs(60);

fn failed(e: impl ToString) -> Error {
    Error::Failed(e.to_string())
}

/// Run something that blocks away from the thread that answers the bus.
async fn off<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, Error> {
    let (done, result) = async_channel::bounded(1);
    std::thread::spawn(move || {
        // Nobody to tell if the caller has gone.
        let _ = done.try_send(work());
    });
    result.recv().await.map_err(|_| failed("The work stopped."))
}

/// The user at the other end, as the bus knows them.
async fn caller(conn: &Connection, header: &Header<'_>) -> Result<u32, Error> {
    let sender = header.sender().ok_or_else(|| failed("no sender"))?;
    let bus = zbus::fdo::DBusProxy::new(conn).await.map_err(failed)?;
    bus.get_connection_unix_user(sender.to_owned().into())
        .await
        .map_err(failed)
}

/// A `.deb` is for the user who opened it.
async fn own_copy(job: &Job, conn: &Connection, header: &Header<'_>) -> Result<(), Error> {
    let Job::InstallDeb(token) = job else {
        return Ok(());
    };
    let uid = caller(conn, header).await?;
    if token.starts_with(&format!("{uid:x}-")) {
        Ok(())
    } else {
        Err(failed(crate::Error::ReopenFile))
    }
}

/// Ask polkit whether the program that sent `header` may do `action`.
async fn allowed(conn: &Connection, header: &Header<'_>, action: &str) -> Result<(), Error> {
    let denied = |e: String| Error::AccessDenied(format!("polkit: {e}"));
    let sender = header
        .sender()
        .ok_or_else(|| Error::AccessDenied("no sender".into()))?;
    let subject = (
        "system-bus-name",
        HashMap::from([("name", zvariant::Value::from(sender.as_str()))]),
    );
    // Flag 1: a password may be asked for.
    let reply = conn
        .call_method(
            Some("org.freedesktop.PolicyKit1"),
            "/org/freedesktop/PolicyKit1/Authority",
            Some("org.freedesktop.PolicyKit1.Authority"),
            "CheckAuthorization",
            &(subject, action, HashMap::<&str, &str>::new(), 1u32, ""),
        )
        .await
        .map_err(|e| denied(e.to_string()))?;
    let (yes, _, _): (bool, bool, HashMap<String, String>) = reply
        .body()
        .deserialize()
        .map_err(|e| denied(e.to_string()))?;
    yes.then_some(())
        .ok_or_else(|| Error::AccessDenied("Cancelled.".into()))
}

struct Shared {
    /// One job at a time.
    job: async_lock::Mutex<()>,
    calls: AtomicUsize,
    /// Whose job runs, and how to cancel it.
    running: std::sync::Mutex<Option<(u32, Arc<Stop>)>>,
    /// Told to stop: what runs is finished, nothing new begins.
    stopping: AtomicBool,
    last: std::sync::Mutex<Instant>,
}

struct Call<'a>(&'a Shared);

impl Drop for Call<'_> {
    fn drop(&mut self) {
        if let Ok(mut last) = self.0.last.lock() {
            *last = Instant::now();
        }
        self.0.calls.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Apps(Arc<Shared>);

impl Apps {
    fn call(&self) -> Call<'_> {
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        Call(&self.0)
    }

    /// Run `work` on a thread of its own and pass its progress to the caller.
    async fn work<T: Send + 'static>(
        &self,
        emitter: &SignalEmitter<'_>,
        header: &Header<'_>,
        work: impl FnOnce(&Work, &mut dyn FnMut(u32, &str)) -> crate::Result<T> + Send + 'static,
    ) -> Result<T, Error> {
        if self.0.stopping.load(Ordering::SeqCst) {
            return Err(failed("The computer is shutting down."));
        }
        let Some(_one) = self.0.job.try_lock() else {
            return Err(failed("Another install is running."));
        };
        let (send, receive) = async_channel::unbounded();
        let (done, result) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let r = work(&Work::default(), &mut |percent, words| {
                // Best-effort progress forwarding; a full or closed channel is harmless.
                let _ = send.try_send((percent, words.to_owned()));
            });
            // Best-effort completion send; caller may have disconnected.
            let _ = done.try_send(r);
        });
        let mut emitter = emitter.to_owned();
        if let Some(sender) = header.sender() {
            emitter = emitter.set_destination(sender.to_owned().into());
        }
        // Ends when the work drops its sender.
        while let Ok((percent, words)) = receive.recv().await {
            // Best-effort D-Bus signal; caller disconnecting does not abort the job.
            let _ = Self::progress(&emitter, percent, &words).await;
        }
        result
            .recv()
            .await
            .map_err(|_| failed("The work stopped."))?
            .map_err(failed)
    }
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, Error> {
    serde_json::to_string(value).map_err(failed)
}

fn job(text: &str) -> Result<Job, Error> {
    if text.len() > 64 << 10 {
        return Err(failed("too long"));
    }
    serde_json::from_str(text).map_err(|_| Error::InvalidArgs("not a job".into()))
}

#[zbus::interface(name = "org.nexusos.Apps1")]
impl Apps {
    async fn status(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<String, Error> {
        let _call = self.call();
        allowed(conn, &header, LOOK).await?;
        let mut status = off(|| Work::default().status()).await?;
        status.busy = self.0.job.try_lock().is_none();
        json(&status)
    }

    async fn repair_seen(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, LOOK).await?;
        Work::default().repair_seen();
        Ok(())
    }

    /// What a job would do.
    async fn simulate(
        &self,
        what: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<String, Error> {
        let _call = self.call();
        allowed(conn, &header, LOOK).await?;
        let what = job(&what)?;
        own_copy(&what, conn, &header).await?;
        let plan = off(move || Work::default().plan(&what)).await?;
        json(&plan.map_err(failed)?)
    }

    /// Fetch the package lists.
    async fn refresh(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, LOOK).await?;
        self.work(&emitter, &header, |w, p| w.refresh(p)).await
    }

    /// Ask the sources what is new (Settings > Update and the background look).
    async fn check(
        &self,
        only_ours: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<String, Error> {
        let _call = self.call();
        allowed(conn, &header, LOOK).await?;
        let checked = self
            .work(&emitter, &header, move |w, _| w.check(only_ours))
            .await?;
        json(&checked)
    }

    /// Fetch the offered updates without installing them.
    async fn download(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, LOOK).await?;
        self.work(&emitter, &header, |w, p| w.download(p)).await
    }

    /// The switches of Settings > Update.
    async fn set_choices(
        &self,
        choices: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, CHOICES).await?;
        if choices.len() > 4096 {
            return Err(failed("too long"));
        }
        let choices: crate::update::choices::Choices = serde_json::from_str(&choices)
            .map_err(|_| Error::InvalidArgs("not choices".into()))?;
        off(move || Work::default().set_choices(&choices))
            .await?
            .map_err(failed)
    }

    /// Install the offered updates tonight, or not.
    async fn tonight(
        &self,
        on: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, if on { CHANGE } else { CHOICES }).await?;
        off(move || Work::default().schedule(on))
            .await?
            .map_err(failed)
    }

    /// Copy the open `.deb` and look at the copy.
    async fn inspect(
        &self,
        file: zvariant::OwnedFd,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<String, Error> {
        let _call = self.call();
        allowed(conn, &header, LOOK).await?;
        let uid = caller(conn, &header).await?;
        let file = std::fs::File::from(OwnedFd::from(file));
        let info = self
            .work(&emitter, &header, move |w, _| w.inspect(file, uid))
            .await?;
        json(&info)
    }

    /// Install, remove, update or clean up: see `Job`.
    async fn run(
        &self,
        what: String,
        without_undo: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, CHANGE).await?;
        let what = job(&what)?;
        own_copy(&what, conn, &header).await?;
        let uid = caller(conn, &header).await?;
        let shared = self.0.clone();
        self.work(&emitter, &header, move |w, p| {
            let stop = Arc::new(Stop::default());
            let note = |now| {
                *shared.running.lock().unwrap_or_else(|e| e.into_inner()) = now;
            };
            note(Some((uid, stop.clone())));
            let done = w.run_until(&what, without_undo, &stop, p);
            note(None);
            done
        })
        .await
    }

    /// Cancel the caller's own job, while it only waits or downloads. False
    /// when there is nothing of theirs that can still be stopped.
    async fn cancel(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<bool, Error> {
        let _call = self.call();
        allowed(conn, &header, LOOK).await?;
        let uid = caller(conn, &header).await?;
        let running = self.0.running.lock().unwrap_or_else(|e| e.into_inner());
        Ok(running
            .as_ref()
            .is_some_and(|(whose, stop)| *whose == uid && stop.ask()))
    }

    async fn undo(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, UNDO).await?;
        self.work(&emitter, &header, |w, p| w.take_back(p)).await
    }

    /// A restore point of the system as it is.
    async fn restore_make(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, CHANGE).await?;
        self.work(&emitter, &header, |w, p| w.restore_make(p)).await
    }

    async fn restore_remove(
        &self,
        id: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, RESTORE).await?;
        self.work(&emitter, &header, move |w, _| w.restore_remove(id))
            .await
    }

    /// Go back (or forward again) at the next start. The caller restarts.
    async fn restore_go(
        &self,
        id: u32,
        back: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, RESTORE).await?;
        self.work(&emitter, &header, move |w, _| w.restore_go(id, back))
            .await
    }

    /// Forget a `restore_go` whose restart did not happen.
    async fn restore_cancel(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _call = self.call();
        allowed(conn, &header, CHANGE).await?;
        self.work(&emitter, &header, |w, _| w.restore_cancel()).await
    }

    #[zbus(signal)]
    async fn progress(emitter: &SignalEmitter<'_>, percent: u32, words: &str) -> zbus::Result<()>;
}

/// Catches the request to stop, so that it cannot cut dpkg off half way. The
/// signal stays caught for as long as this is held.
pub fn hold_stop() -> Result<Signals, String> {
    Signals::new([Signal::Term, Signal::Hup]).map_err(|e| e.to_string())
}

/// Until asked to stop, or a minute with nothing to do.
async fn until_stopped_or_idle(shared: &Shared, signals: &mut Signals) {
    loop {
        let last = shared.last.lock().map_or_else(|e| *e.into_inner(), |l| *l);
        let idle = shared.calls.load(Ordering::SeqCst) == 0;
        if idle && last.elapsed() >= IDLE {
            return;
        }
        let at = if idle {
            last + IDLE
        } else {
            Instant::now() + IDLE
        };
        let stop = async {
            signals.next().await;
            true
        };
        let tick = async {
            Timer::at(at).await;
            false
        };
        if stop.or(tick).await {
            shared.stopping.store(true, Ordering::SeqCst);
            return;
        }
    }
}

/// Finish what an earlier run left, on a thread of its own.
async fn repair_at_start() {
    let (done, wait) = async_channel::bounded(1);
    std::thread::spawn(move || {
        // The receiver waits below; it cannot have gone.
        let _ = done.try_send(Work::default().repair(&mut |_, _| {}));
    });
    if let Ok(Err(e)) = wait.recv().await {
        eprintln!("nexus-appd: repair: {e}");
    }
}

pub fn serve() -> Result<(), String> {
    async_io::block_on(async {
        // First, so that a stop during the repair waits for it too.
        let mut signals = hold_stop()?;
        let shared = Arc::new(Shared {
            job: async_lock::Mutex::new(()),
            calls: AtomicUsize::new(0),
            running: std::sync::Mutex::new(None),
            stopping: AtomicBool::new(false),
            last: std::sync::Mutex::new(Instant::now()),
        });
        let work = Work::default();
        work.prepare().map_err(|e| e.to_string())?;
        // Copies left over from an earlier run are nobody's, unless one is
        // still needed to mend an install that was cut off.
        if !work.unfinished() {
            let _ = std::fs::remove_dir_all(work.state.join("incoming"));
        }
        work.prepare().map_err(|e| e.to_string())?;
        let conn = Connection::system().await.map_err(|e| e.to_string())?;
        conn.object_server()
            .at(BUS_PATH, Apps(shared.clone()))
            .await
            .map_err(|e| e.to_string())?;
        // Looked at before the name is taken: the bus holds back the call that
        // started us until then. The lock is held only for a real repair, or
        // that very call would be told another install is running.
        let repairing = if work.unfinished() {
            Some(shared.job.lock().await)
        } else {
            None
        };
        conn.request_name(BUS_NAME)
            .await
            .map_err(|e| e.to_string())?;
        if repairing.is_some() {
            repair_at_start().await;
        }
        drop(repairing);
        until_stopped_or_idle(&shared, &mut signals).await;
        // The running job ends before we do, and its caller gets the answer.
        let _last = shared.job.lock().await;
        while shared.calls.load(Ordering::SeqCst) > 0 {
            Timer::after(Duration::from_millis(50)).await;
        }
        Timer::after(Duration::from_millis(200)).await;
        Ok(())
    })
}

/// The window's side. Every call takes as long as the work and the password
/// question do.
pub mod client {
    use super::*;

    async fn proxy() -> Result<zbus::Proxy<'static>, String> {
        let conn = Connection::system().await.map_err(words)?;
        zbus::Proxy::new(&conn, BUS_NAME, BUS_PATH, BUS_NAME)
            .await
            .map_err(words)
    }

    /// The service's own words, without the D-Bus names around them.
    fn words(e: zbus::Error) -> String {
        match e {
            zbus::Error::MethodError(_, Some(text), _) => text,
            zbus::Error::FDO(e) => e.to_string(),
            e => e.to_string(),
        }
    }

    fn read<T: DeserializeOwned>(text: &str) -> Result<T, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    pub async fn status() -> Result<Status, String> {
        let text: String = proxy().await?.call("Status", &()).await.map_err(words)?;
        read(&text)
    }

    pub async fn repair_seen() -> Result<(), String> {
        proxy().await?.call("RepairSeen", &()).await.map_err(words)
    }

    pub async fn simulate(job: &Job) -> Result<Plan, String> {
        let what = serde_json::to_string(job).map_err(|e| e.to_string())?;
        let text: String = proxy()
            .await?
            .call("Simulate", &(what,))
            .await
            .map_err(words)?;
        read(&text)
    }

    /// What is running; `tell` gets the progress meanwhile.
    async fn watched<T>(
        proxy: &zbus::Proxy<'static>,
        call: impl Future<Output = zbus::Result<T>>,
        tell: impl Fn(u32, String),
    ) -> Result<T, String> {
        let mut signals = proxy.receive_signal("Progress").await.map_err(words)?;
        let progress = async {
            while let Some(m) = signals.next().await {
                if let Ok((percent, text)) = m.body().deserialize::<(u32, String)>() {
                    tell(percent, text);
                }
            }
            std::future::pending().await
        };
        futures_lite::future::or(call, progress)
            .await
            .map_err(words)
    }

    pub async fn refresh(tell: impl Fn(u32, String)) -> Result<(), String> {
        let p = proxy().await?;
        watched(&p, p.call::<_, _, ()>("Refresh", &()), tell).await
    }

    pub async fn check(only_ours: bool) -> Result<crate::update::check::Checked, String> {
        let p = proxy().await?;
        let text: String = p.call("Check", &(only_ours,)).await.map_err(words)?;
        read(&text)
    }

    pub async fn download(tell: impl Fn(u32, String)) -> Result<(), String> {
        let p = proxy().await?;
        watched(&p, p.call::<_, _, ()>("Download", &()), tell).await
    }

    pub async fn set_choices(choices: &crate::update::choices::Choices) -> Result<(), String> {
        let text = serde_json::to_string(choices).map_err(|e| e.to_string())?;
        let p = proxy().await?;
        p.call("SetChoices", &(text,)).await.map_err(words)
    }

    pub async fn tonight(on: bool) -> Result<(), String> {
        proxy().await?.call("Tonight", &(on,)).await.map_err(words)
    }

    pub async fn inspect(file: std::fs::File) -> Result<DebInfo, String> {
        let p = proxy().await?;
        let fd = zvariant::OwnedFd::from(OwnedFd::from(file));
        let text: String = p.call("Inspect", &(fd,)).await.map_err(words)?;
        read(&text)
    }

    pub async fn run(
        job: Job,
        without_undo: bool,
        tell: impl Fn(u32, String),
    ) -> Result<(), String> {
        let what = serde_json::to_string(&job).map_err(|e| e.to_string())?;
        let p = proxy().await?;
        watched(&p, p.call::<_, _, ()>("Run", &(what, without_undo)), tell).await
    }

    pub async fn cancel() -> Result<bool, String> {
        proxy().await?.call("Cancel", &()).await.map_err(words)
    }

    pub async fn restore_make(tell: impl Fn(u32, String)) -> Result<(), String> {
        let p = proxy().await?;
        watched(&p, p.call::<_, _, ()>("RestoreMake", &()), tell).await
    }

    pub async fn restore_remove(id: u32) -> Result<(), String> {
        let p = proxy().await?;
        p.call("RestoreRemove", &(id,)).await.map_err(words)
    }

    pub async fn restore_go(id: u32, back: bool) -> Result<(), String> {
        let p = proxy().await?;
        p.call("RestoreGo", &(id, back)).await.map_err(words)
    }

    pub async fn restore_cancel() -> Result<(), String> {
        let p = proxy().await?;
        p.call("RestoreCancel", &()).await.map_err(words)
    }

    pub async fn undo(tell: impl Fn(u32, String)) -> Result<(), String> {
        let p = proxy().await?;
        watched(&p, p.call::<_, _, ()>("Undo", &()), tell).await
    }
}
