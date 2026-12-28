// SPDX-License-Identifier: GPL-3.0-or-later
//! The brake on repeated failed attempts (handshakes and pairing messages that do not
//! decrypt, unknown or blocked devices, replays): the receiving device answers none of them,
//! and after a few it does not even try to decrypt what the same source sends for a while.
//!
//! - Per source (the sender's relay address, or the address of the direct path) the first
//!   [`FREE_TRIES`] failures cost nothing; then each failure doubles the wait, from one second
//!   up to [`MAX_WAIT`]. A success forgets the source.
//! - Memory is bounded: at most [`MAX_SOURCES`] sources are remembered (the one braked the
//!   shortest is dropped first). The sources are kept as a keyed hash, not as addresses.
//! - Against a scanner that changes its address for every try: more than
//!   [`GLOBAL_LIMIT`] failures within a minute brake every source that has not succeeded
//!   before, until the minute is over. Paired devices that connected before keep getting in.
//! - Only handshakes are braked: the frames of an established session are never refused and
//!   never counted (`paths::endpoint`), so stale frames cannot lock a paired device out.

use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;
use std::time::{Duration, Instant};

/// Failures per source before the brake engages.
pub const FREE_TRIES: u32 = 3;
/// The longest wait of one source.
pub const MAX_WAIT: Duration = Duration::from_secs(15 * 60);
/// The most sources remembered.
pub const MAX_SOURCES: usize = 4096;
/// Failures per minute (all sources) above which unknown sources are braked.
pub const GLOBAL_LIMIT: u32 = 120;
/// The most sources remembered as having succeeded.
const MAX_GOOD: usize = 1024;
const WINDOW: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug)]
struct Entry {
    failures: u32,
    until: Instant,
}

/// The brake of one device.
#[derive(Debug)]
pub struct Brake {
    hasher: RandomState,
    sources: HashMap<u64, Entry>,
    good: HashSet<u64>,
    window_start: Option<Instant>,
    window_failures: u32,
}

impl Default for Brake {
    fn default() -> Self {
        Self {
            hasher: RandomState::new(),
            sources: HashMap::new(),
            good: HashSet::new(),
            window_start: None,
            window_failures: 0,
        }
    }
}

impl Brake {
    fn key(&self, source: &[u8]) -> u64 {
        self.hasher.hash_one(source)
    }

    fn global_braked(&mut self, now: Instant) -> bool {
        match self.window_start {
            Some(start) if now.duration_since(start) < WINDOW => {
                self.window_failures > GLOBAL_LIMIT
            }
            _ => {
                self.window_start = None;
                self.window_failures = 0;
                false
            }
        }
    }

    /// Whether to look at what `source` sent at all (false: drop it unread, send nothing).
    pub fn allowed(&mut self, source: &[u8], now: Instant) -> bool {
        let key = self.key(source);
        if let Some(entry) = self.sources.get(&key) {
            if now < entry.until {
                return false;
            }
        }
        self.good.contains(&key) || !self.global_braked(now)
    }

    /// An attempt from `source` failed (nothing was answered).
    pub fn failed(&mut self, source: &[u8], now: Instant) {
        let key = self.key(source);
        self.good.remove(&key);
        if self
            .window_start
            .is_none_or(|start| now.duration_since(start) >= WINDOW)
        {
            self.window_start = Some(now);
            self.window_failures = 0;
        }
        self.window_failures = self.window_failures.saturating_add(1);
        if !self.sources.contains_key(&key) && self.sources.len() >= MAX_SOURCES {
            // Forget the source whose brake ends first (it is the least dangerous one).
            if let Some(oldest) = self
                .sources
                .iter()
                .min_by_key(|(_, entry)| entry.until)
                .map(|(key, _)| *key)
            {
                self.sources.remove(&oldest);
            }
        }
        let entry = self.sources.entry(key).or_insert(Entry {
            failures: 0,
            until: now,
        });
        entry.failures = entry.failures.saturating_add(1);
        if entry.failures > FREE_TRIES {
            let doublings = (entry.failures - FREE_TRIES - 1).min(20);
            let wait = Duration::from_secs(1u64 << doublings).min(MAX_WAIT);
            entry.until = now + wait;
        }
    }

    /// An attempt from `source` succeeded (a paired device got in): forget its failures.
    pub fn succeeded(&mut self, source: &[u8]) {
        let key = self.key(source);
        self.sources.remove(&key);
        if self.good.len() >= MAX_GOOD {
            self.good.clear();
        }
        self.good.insert(key);
    }

    /// How many sources are remembered (tests: the memory bound).
    #[cfg(test)]
    pub fn remembered(&self) -> usize {
        self.sources.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brake_doubles_per_failure_and_forgets_on_success() {
        let mut brake = Brake::default();
        let now = Instant::now();
        let scanner = b"scanner";
        for _ in 0..FREE_TRIES {
            assert!(brake.allowed(scanner, now));
            brake.failed(scanner, now);
        }
        assert!(brake.allowed(scanner, now), "the first tries are free");
        brake.failed(scanner, now);
        assert!(!brake.allowed(scanner, now));
        assert!(brake.allowed(scanner, now + Duration::from_secs(1)));
        brake.failed(scanner, now + Duration::from_secs(1));
        assert!(!brake.allowed(scanner, now + Duration::from_millis(2900)));
        assert!(brake.allowed(scanner, now + Duration::from_secs(3)));
        // The wait never grows past the maximum.
        for _ in 0..40 {
            brake.failed(scanner, now);
        }
        assert!(!brake.allowed(scanner, now + MAX_WAIT - Duration::from_secs(1)));
        assert!(brake.allowed(scanner, now + MAX_WAIT));
        // Another source is not braked; a success forgets.
        assert!(brake.allowed(b"laptop", now));
        brake.succeeded(scanner);
        assert!(brake.allowed(scanner, now));
    }

    #[test]
    fn memory_is_bounded_and_a_flood_brakes_unknown_sources_only() {
        let mut brake = Brake::default();
        let now = Instant::now();
        brake.succeeded(b"laptop");
        for i in 0..(MAX_SOURCES + 500) {
            brake.failed(&i.to_be_bytes(), now);
        }
        assert!(brake.remembered() <= MAX_SOURCES);
        // More than the global limit within a minute: new sources wait, known good ones not.
        assert!(!brake.allowed(b"new device", now));
        assert!(brake.allowed(b"laptop", now));
        assert!(brake.allowed(b"new device", now + WINDOW));
    }
}
