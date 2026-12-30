// SPDX-License-Identifier: GPL-3.0-or-later
//! The clipboard history: Patina's own recent copies, newest first, at most [`MAX_ENTRIES`].
//! The entries live only in memory, are never written anywhere and are wiped when they go
//! (expired, cleared, pushed out or at the end). A copy that holds a secret (what the
//! redaction finds as one: passwords, tokens, keys) is never kept.
//!
//! The app side (`app.rs`) offers every copy, expires the entries and lists them.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use crate::modules::case::evidence::redact::{Category, Options, Redactor};

/// Most entries kept; the oldest goes first.
pub const MAX_ENTRIES: usize = 50;
/// Longer copies are not kept (memory, and the secret search runs while the copy is made).
pub const MAX_BYTES: usize = 256 * 1024;

/// One kept copy.
#[derive(Debug)]
pub struct Entry {
    /// Its number, unique while Patina runs.
    pub id: u64,
    pub text: Zeroizing<String>,
    /// When it was kept, by the monotonic clock and by the wall clock (Unix seconds).
    at: Instant,
    wall: u64,
}

/// The kept copies, newest first.
#[derive(Debug, Default)]
pub struct History {
    entries: VecDeque<Entry>,
    last_id: u64,
}

impl History {
    /// Keeps `text` as the newest entry (an equal older one moves up); false when it is not
    /// kept: blank, longer than [`MAX_BYTES`] or holding a secret. `wall` is the wall-clock
    /// time now (Unix seconds).
    pub fn push(&mut self, text: &str, now: Instant, wall: u64) -> bool {
        if text.trim().is_empty() || text.len() > MAX_BYTES || has_secret(text) {
            return false;
        }
        self.entries.retain(|entry| entry.text.as_str() != text);
        self.last_id += 1;
        self.entries.push_front(Entry {
            id: self.last_id,
            text: Zeroizing::new(text.to_owned()),
            at: now,
            wall,
        });
        self.entries.truncate(MAX_ENTRIES);
        true
    }

    /// Forgets the entries kept for `keep` or longer, by either clock (the monotonic one stops
    /// while the computer sleeps, see `clock::period_passed`).
    pub fn expire(&mut self, now: Instant, wall: u64, keep: Duration) {
        self.entries.retain(|entry| {
            let awake = now.saturating_duration_since(entry.at);
            !crate::clock::period_passed(keep, awake, entry.wall, wall)
        });
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Forgets the entries `drop` picks (copies that hold a value of the vault).
    pub fn forget(&mut self, drop: impl Fn(&str) -> bool) {
        self.entries.retain(|entry| !drop(&entry.text));
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries, newest first.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }

    /// The text of entry `id`, if it is still kept.
    pub fn get(&self, id: u64) -> Option<&str> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.text.as_str())
    }
}

/// Whether the redaction finds a secret in `text` (also the body of a private key), or a line
/// it could not search (fail closed).
pub fn has_secret(text: &str) -> bool {
    let mut redactor = Redactor::new(Options {
        categories: [Category::Secret].into_iter().collect(),
        ..Options::default()
    });
    redactor.text(text);
    let counts = redactor.counts();
    // Without own patterns, a line counted as Custom is one that took too long to search.
    counts.contains_key(&Category::Secret) || counts.contains_key(&Category::Custom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(history: &History) -> Vec<&str> {
        history.entries().map(|entry| entry.text.as_str()).collect()
    }

    #[test]
    fn newest_first_without_doubles_and_at_most_fifty() {
        let now = Instant::now();
        let mut history = History::default();
        assert!(history.push("one", now, 0));
        assert!(history.push("two", now, 0));
        assert!(history.push("one", now, 0));
        assert_eq!(texts(&history), ["one", "two"]);
        for n in 0..60 {
            history.push(&format!("copy {n}"), now, 0);
        }
        assert_eq!(history.entries().count(), MAX_ENTRIES);
        assert_eq!(texts(&history)[0], "copy 59");
        assert_eq!(texts(&history)[MAX_ENTRIES - 1], "copy 10");
        // The numbers stay unique: an entry pushed again gets a new one.
        let first = history.entries().next().unwrap().id;
        assert_eq!(history.get(first), Some("copy 59"));
        assert_eq!(history.get(0), None);
    }

    #[test]
    fn blank_long_and_secret_copies_are_not_kept() {
        let now = Instant::now();
        let mut history = History::default();
        assert!(!history.push("  \n\t", now, 0));
        assert!(!history.push(&"x".repeat(MAX_BYTES + 1), now, 0));
        for secret in [
            "export DB_PASSWORD=hunter2",
            "curl -H 'Authorization: Bearer abcdefghijklmnop' https://x",
            "ghp_0123456789abcdefghijABCDEFGHIJ0123456789",
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----",
            // The body and end of a key whose start was not selected.
            "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAAB\n-----END OPENSSH PRIVATE KEY-----",
        ] {
            assert!(!history.push(secret, now, 0), "{secret}");
        }
        assert!(history.is_empty());
        // Ordinary output is kept, also with words like "password" in it.
        assert!(history.push("ls -la /etc\npasswd shadow group", now, 0));
        assert!(history.push("Enter password:", now, 0));
        assert_eq!(history.entries().count(), 2);
    }

    #[test]
    fn a_line_too_long_to_search_counts_as_a_secret() {
        // More finds in one line than the redaction searches: the line is replaced whole,
        // and nobody knows what else it held.
        let line = "token=abc ".repeat(5000);
        assert!(line.len() <= MAX_BYTES);
        assert!(has_secret(&line));
        let mut history = History::default();
        assert!(!history.push(&line, Instant::now(), 0));
    }

    #[test]
    fn entries_expire_and_clear() {
        let start = Instant::now();
        let mut history = History::default();
        history.push("old", start, 0);
        history.push("new", start + Duration::from_secs(600), 0);
        let keep = Duration::from_secs(15 * 60);
        history.expire(start + Duration::from_secs(899), 0, keep);
        assert_eq!(texts(&history), ["new", "old"]);
        history.expire(start + Duration::from_secs(900), 0, keep);
        assert_eq!(texts(&history), ["new"]);
        history.clear();
        assert!(history.is_empty());
    }

    #[test]
    fn time_asleep_counts_too() {
        // The monotonic clock stops while the computer sleeps; the wall clock does not.
        let start = Instant::now();
        let keep = Duration::from_secs(15 * 60);
        let mut history = History::default();
        history.push("before the night", start, 1_000_000);
        history.expire(start + Duration::from_secs(60), 1_000_000 + 899, keep);
        assert!(!history.is_empty());
        history.expire(start + Duration::from_secs(60), 1_000_000 + 8 * 3600, keep);
        assert!(history.is_empty());
    }
}
