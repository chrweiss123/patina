// SPDX-License-Identifier: GPL-3.0-or-later
//! Timers for subscriptions: one long-lived thread per timer instead of a new thread
//! for every tick (`updater::blocking(sleep)` started up to 60 per second during fades).
//!
//! The thread lives as long as the stream does. Dropping the stream (iced does that when
//! the subscription is no longer wanted) wakes the thread at once and it ends. A tick
//! that the receiver has not taken yet is not queued again: a busy window never builds up
//! a backlog of ticks.

use std::pin::Pin;
use std::sync::mpsc::{self as std_mpsc, RecvTimeoutError};
use std::task::{Context, Poll};
use std::time::Duration;

use iced::futures::channel::mpsc;
use iced::futures::Stream;

/// The stream of ticks; the first comes after one `interval`.
pub struct Ticks<T> {
    ticks: mpsc::Receiver<T>,
    /// Dropped with the stream: the sleeping thread notices at once.
    _stop: std_mpsc::Sender<()>,
}

impl<T> Stream for Ticks<T> {
    type Item = T;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
        Pin::new(&mut self.ticks).poll_next(cx)
    }
}

/// A timer that produces `make()` every `interval` for as long as the stream exists.
pub fn every<T: Send + 'static>(
    interval: Duration,
    make: impl Fn() -> T + Send + 'static,
) -> Ticks<T> {
    let (mut tx, ticks) = mpsc::channel(1);
    let (stop, stopped) = std_mpsc::channel::<()>();
    std::thread::spawn(move || {
        // Only a timeout is a tick; a message or a closed channel means the stream is gone.
        while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(interval) {
            if let Err(err) = tx.try_send(make()) {
                if err.is_disconnected() {
                    break;
                }
                // Full: the last tick has not been taken yet, this one is dropped.
            }
        }
    });
    Ticks { ticks, _stop: stop }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::StreamExt;
    use std::sync::Arc;
    use std::time::Instant;

    #[test]
    fn ticks_arrive_at_the_interval() {
        let started = Instant::now();
        let mut ticks = every(Duration::from_millis(30), || 7);
        let got =
            iced::futures::executor::block_on(async { (ticks.next().await, ticks.next().await) });
        assert_eq!(got, (Some(7), Some(7)));
        assert!(
            started.elapsed() >= Duration::from_millis(55),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn the_thread_ends_at_once_when_the_stream_is_dropped() {
        // A long interval: the thread must not need to wake up to notice.
        let witness = Arc::new(());
        let held = witness.clone();
        let ticks = every(Duration::from_secs(3600), move || Arc::strong_count(&held));
        assert_eq!(Arc::strong_count(&witness), 2, "the thread holds one");
        drop(ticks);
        let end = Instant::now() + Duration::from_secs(2);
        while Arc::strong_count(&witness) > 1 {
            assert!(Instant::now() < end, "the timer thread is still alive");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_slow_receiver_gets_no_backlog() {
        // The ticks made while the queue is drained count extra: on a busy machine the drain
        // itself can take several intervals.
        let made = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = made.clone();
        let mut ticks = every(Duration::from_millis(5), move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        });
        // More ticks than the queue holds, nobody taking them.
        let end = Instant::now() + Duration::from_secs(10);
        while made.load(std::sync::atomic::Ordering::SeqCst) < 6 {
            assert!(Instant::now() < end, "the timer does not tick");
            std::thread::sleep(Duration::from_millis(5));
        }
        let before = made.load(std::sync::atomic::Ordering::SeqCst);
        let mut taken = 0;
        while ticks.ticks.try_recv().is_ok() {
            taken += 1;
        }
        let during = made.load(std::sync::atomic::Ordering::SeqCst) - before;
        // The channel holds one tick per sender plus its buffer of one.
        assert!(taken <= 2 + during, "{taken} ticks were queued");
    }
}
