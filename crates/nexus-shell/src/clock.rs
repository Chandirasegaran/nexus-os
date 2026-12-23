//! Wakes once a minute, on the minute. Nothing polls.

use iced::futures::{SinkExt, Stream, StreamExt, channel::mpsc};
use std::{
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn until_next_minute(now: SystemTime) -> Duration {
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let into = Duration::new(since.as_secs() % 60, since.subsec_nanos());
    // A little past the boundary, so the new minute has surely begun.
    Duration::from_secs(60) - into + Duration::from_millis(20)
}

/// One item at every minute change.
///
/// A sleeping thread does not notice the wall clock being changed; the next
/// tick corrects it, at most a minute late.
pub fn minutes() -> impl Stream<Item = ()> {
    iced::stream::channel(1, async |mut out| {
        let (tx, mut rx) = mpsc::unbounded();
        thread::spawn(move || {
            loop {
                thread::sleep(until_next_minute(SystemTime::now()));
                if tx.unbounded_send(()).is_err() {
                    break;
                }
            }
        });
        while rx.next().await.is_some() {
            if out.send(()).await.is_err() {
                break;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleeps_to_the_boundary() {
        let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
        assert_eq!(until_next_minute(at(120)), Duration::from_millis(60_020));
        assert_eq!(until_next_minute(at(179)), Duration::from_millis(1_020));
    }
}
