// SPDX-License-Identifier: GPL-3.0-or-later
//! A sliding-window rate limit.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_slides() {
        let start = Instant::now();
        let mut limit = RateLimit::new(5, Duration::from_secs(10));
        for i in 0..5 {
            assert!(limit.allow(start + Duration::from_secs(i)), "{i}");
        }
        assert!(!limit.allow(start + Duration::from_secs(5)));
        assert!(!limit.allow(start + Duration::from_millis(9_999)));
        // The first event left the window.
        assert!(limit.allow(start + Duration::from_secs(10)));
        assert!(!limit.allow(start + Duration::from_secs(10)));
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
}
