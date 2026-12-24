//! Background worker for HTTPS currency fetching with a bounded queue.

use crate::app::Msg;
use iced::Task;
use iced::futures::channel::oneshot;
use nexus_calc::currency::{self, CurrencyError, RateTable};
use std::sync::mpsc::{self, SyncSender, TrySendError};

struct Job {
    seq: u64,
    reply: oneshot::Sender<(u64, Result<RateTable, CurrencyError>)>,
}

/// Single background thread fed by a bounded channel of capacity 4.
pub struct RateWorker {
    tx: SyncSender<Job>,
}

impl RateWorker {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel::<Job>(4);
        // If spawning fails, the dropped receiver causes fetch() to report an error.
        let _ = std::thread::Builder::new()
            .name("calc-rates".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let result = currency::fetch_ecb();
                    // Harmless if the window closed or a newer request superseded it.
                    let _ = job.reply.send((job.seq, result));
                }
            });
        Self { tx }
    }

    pub fn fetch(&self, seq: u64) -> Task<Msg> {
        let (reply_tx, reply_rx) = oneshot::channel();
        match self.tx.try_send(Job { seq, reply: reply_tx }) {
            Ok(()) => Task::perform(reply_rx, move |res| match res {
                Ok((s, got)) => Msg::RatesFetched(s, got),
                Err(_) => Msg::RatesFetched(
                    seq,
                    Err(CurrencyError::FetchFailed(
                        "Could not start the rate download".into(),
                    )),
                ),
            }),
            Err(TrySendError::Full(_)) => Task::done(Msg::RatesFetched(
                seq,
                Err(CurrencyError::FetchFailed(
                    "Still getting rates, try again soon".into(),
                )),
            )),
            Err(TrySendError::Disconnected(_)) => Task::done(Msg::RatesFetched(
                seq,
                Err(CurrencyError::FetchFailed(
                    "Rate downloader is not running".into(),
                )),
            )),
        }
    }
}
