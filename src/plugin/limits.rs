// SPDX-License-Identifier: GPL-3.0-or-later
//! Limits per plugin: how often it may type into panes, change its hint or make network
//! requests, and when it is suspended after failing again and again.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Sends per plugin: at most this many in [`SEND_WINDOW`].
pub const SEND_MAX: usize = 5;
pub const SEND_WINDOW: Duration = Duration::from_secs(10);
/// Status hints per plugin: one per second.
pub const STATUS_WINDOW: Duration = Duration::from_secs(1);
/// Failed calls in a row after which a plugin is suspended for the session.
pub const MAX_FAILURES: u32 = 3;

/// A sliding window: at most `max` events within `window`.
#[derive(Clone, Debug)]
pub struct RateLimit {
    max: usize,
    window: Duration,
    times: VecDeque<Instant>,
}

impl RateLimit {
    pub fn new(max: usize, window: Duration) -> Self {
        Self {
            max: max.max(1),
            window,
            times: VecDeque::new(),
        }
    }

    pub fn sends() -> Self {
        Self::new(SEND_MAX, SEND_WINDOW)
    }

    pub fn status() -> Self {
        Self::new(1, STATUS_WINDOW)
    }

    /// Network requests (`net::RATE_MAX` a minute).
    pub fn network() -> Self {
        Self::new(super::net::RATE_MAX, super::net::RATE_WINDOW)
    }

    /// Network requests of a plugin of manifest API `api` (`net::RATE_MAX_V3` a minute from API
    /// 3 on).
    pub fn network_for(api: u32) -> Self {
        if api >= 3 {
            Self::new(super::net::RATE_MAX_V3, super::net::RATE_WINDOW)
        } else {
            Self::network()
        }
    }

    /// Records an event at `now` if the limit allows it.
    pub fn allow(&mut self, now: Instant) -> bool {
        while self
            .times
            .front()
            .is_some_and(|&time| now.saturating_duration_since(time) >= self.window)
        {
            self.times.pop_front();
        }
        if self.times.len() >= self.max {
            return false;
        }
        self.times.push_back(now);
        true
    }
}

/// Failed calls in a row.
#[derive(Clone, Debug, Default)]
pub struct Failures {
    in_a_row: u32,
}

impl Failures {
    /// Records the outcome of a call; `true` when the plugin is to be suspended now.
    pub fn record(&mut self, failed: bool) -> bool {
        if !failed {
            self.in_a_row = 0;
            return false;
        }
        self.in_a_row += 1;
        self.in_a_row == MAX_FAILURES
    }

    #[cfg(test)]
    pub fn reset(&mut self) {
        self.in_a_row = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_three_may_make_more_requests_a_minute() {
        let now = Instant::now();
        for (api, max) in [(1, 10), (2, 10), (3, 120)] {
            let mut limit = RateLimit::network_for(api);
            assert!((0..max).all(|_| limit.allow(now)), "api {api}");
            assert!(!limit.allow(now), "api {api}");
            assert!(limit.allow(now + Duration::from_secs(60)), "api {api}");
        }
    }

    #[test]
    fn the_window_slides() {
        let start = Instant::now();
        let mut limit = RateLimit::sends();
        for i in 0..SEND_MAX {
            assert!(limit.allow(start + Duration::from_secs(i as u64)), "{i}");
        }
        assert!(!limit.allow(start + Duration::from_secs(5)));
        assert!(!limit.allow(start + Duration::from_millis(9_999)));
        // The first event left the window.
        assert!(limit.allow(start + SEND_WINDOW));
        assert!(!limit.allow(start + SEND_WINDOW));
        let mut status = RateLimit::status();
        assert!(status.allow(start));
        assert!(!status.allow(start + Duration::from_millis(500)));
        assert!(status.allow(start + Duration::from_secs(1)));
    }

    #[test]
    fn a_limit_allows_at_least_one_event_and_survives_a_clock_going_back() {
        let start = Instant::now() + Duration::from_secs(60);
        let mut none = RateLimit::new(0, Duration::from_secs(1));
        assert!(none.allow(start), "a limit of 0 counts as 1");
        assert!(!none.allow(start));
        // An earlier time than the last event (another thread's clock reading) never frees
        // a place early.
        let mut limit = RateLimit::new(1, Duration::from_secs(1));
        assert!(limit.allow(start));
        assert!(!limit.allow(start - Duration::from_secs(30)));
        assert!(limit.allow(start + Duration::from_secs(1)));
    }

    #[test]
    fn three_failures_in_a_row_suspend_once() {
        let mut failures = Failures::default();
        assert!(!failures.record(true));
        assert!(!failures.record(true));
        assert!(!failures.record(false), "a success starts over");
        assert!(!failures.record(true));
        assert!(!failures.record(true));
        assert!(failures.record(true));
        assert!(!failures.record(true), "only once");
        failures.reset();
        assert!(!failures.record(true));
    }
}
