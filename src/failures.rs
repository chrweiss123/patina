// SPDX-License-Identifier: GPL-3.0-or-later
//! Failed host connections: every pane started for a host whose program ended with an exit
//! code other than 0 or by a signal, or whose (re)connect could not start, with the last lines
//! it showed. The list is app-wide, kept in memory only (screen lines may be sensitive) and
//! bounded (`MAX_ENTRIES` entries of at most `TAIL_LINES` × `TAIL_CHARS` characters).
//!
//! A normal logout (exit code 0) and a connection the user ended ("Disconnect all") are not
//! failures.
#![cfg_attr(
    not(test),
    allow(dead_code, reason = "the overview of failed connections reads them")
)]

use std::collections::VecDeque;

use crate::group::GroupId;
use crate::session::PaneId;

/// Failures kept; the oldest goes when a new one comes.
pub const MAX_ENTRIES: usize = 50;
/// Lines of a pane's output kept per failure (the last ones).
pub const TAIL_LINES: usize = 5;
/// Characters kept of each of those lines.
pub const TAIL_CHARS: usize = 200;
/// Characters kept of the error of a connection that could not start.
pub const ERROR_CHARS: usize = 200;

/// How a failed connection ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// The program ended with this exit code (never 0).
    Code(i32),
    /// The program was ended by a signal, or its status is not known.
    Signal,
    /// The connection could not start; the error, printable and short.
    NotStarted(String),
}

impl End {
    /// How the program ended, from the exit code alacritty reported: `None` for an exit code
    /// of 0 (not a failure).
    pub fn from_code(code: Option<i32>) -> Option<Self> {
        match code {
            Some(0) => None,
            Some(code) => Some(Self::Code(code)),
            None => Some(Self::Signal),
        }
    }

    /// A connection that could not start, with its error (made printable and cut).
    pub fn not_started(error: &str) -> Self {
        Self::NotStarted(crate::hosts::printable_max(error, ERROR_CHARS))
    }
}

/// One failed connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// When it ended (seconds since the epoch).
    pub at: u64,
    pub pane: PaneId,
    /// `user@host` (or the host) it connected to, printable.
    pub target: String,
    pub end: End,
    /// The last lines the pane showed (see `clean_tail`), top to bottom.
    pub tail: Vec<String>,
    /// The host group of the pane's tab then: its id and name.
    pub group: Option<(GroupId, String)>,
}

/// The failures, oldest first.
#[derive(Debug, Default)]
pub struct Failures {
    entries: VecDeque<Failure>,
}

impl Failures {
    /// Adds a failure; beyond `MAX_ENTRIES` the oldest one goes.
    pub fn record(&mut self, failure: Failure) {
        self.entries.push_back(failure);
        while self.entries.len() > MAX_ENTRIES {
            self.entries.pop_front();
        }
    }

    /// The pane's output has been read to its end now: its newest failure gets these lines
    /// (the last line, such as "Connection refused", can come after the exit code). Nothing
    /// changes without a failure of the pane, or when `tail` is empty.
    pub fn refresh_tail(&mut self, pane: PaneId, tail: Vec<String>) {
        if tail.is_empty() {
            return;
        }
        if let Some(entry) = self
            .entries
            .iter_mut()
            .rev()
            .find(|entry| entry.pane == pane)
        {
            entry.tail = tail;
        }
    }

    /// The failures, newest first; only those of the group `group` when one is given.
    pub fn newest_first(&self, group: Option<GroupId>) -> impl Iterator<Item = &Failure> {
        self.entries.iter().rev().filter(move |entry| {
            group.is_none_or(|group| entry.group.as_ref().is_some_and(|(id, _)| *id == group))
        })
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// The last lines of a terminal made safe to show: control and invisible characters dropped
/// (tabs become a space), blanks at the end of a line trimmed, each line cut to `TAIL_CHARS`
/// characters. Of what is left, the last `TAIL_LINES` lines up to the last one with text are
/// kept, without blank lines at their start.
pub fn clean_tail(lines: impl IntoIterator<Item = String>) -> Vec<String> {
    let cleaned: Vec<String> = lines
        .into_iter()
        .map(|line| {
            let text: String = line
                .chars()
                .filter_map(|c| match c {
                    '\t' => Some(' '),
                    c if crate::cleantext::is_hidden(c) => None,
                    c => Some(c),
                })
                .take(TAIL_CHARS)
                .collect();
            text.trim_end().to_owned()
        })
        .collect();
    let Some(last) = cleaned.iter().rposition(|line| !line.is_empty()) else {
        return Vec::new();
    };
    let window = &cleaned[(last + 1).saturating_sub(TAIL_LINES)..=last];
    let first = window.iter().position(|line| !line.is_empty()).unwrap_or(0);
    window[first..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(pane: PaneId, group: Option<GroupId>) -> Failure {
        Failure {
            at: 1_766_500_000,
            pane,
            target: format!("admin@web{pane}"),
            end: End::Code(255),
            tail: vec!["ssh: connect to host web port 22: Connection refused".to_owned()],
            group: group.map(|id| (id, format!("group {id}"))),
        }
    }

    #[test]
    fn exit_codes_other_than_zero_and_signals_are_failures() {
        assert_eq!(End::from_code(Some(0)), None);
        assert_eq!(End::from_code(Some(255)), Some(End::Code(255)));
        assert_eq!(End::from_code(Some(1)), Some(End::Code(1)));
        assert_eq!(End::from_code(None), Some(End::Signal));
        let long = format!("bad\u{1b}[31m {}", "x".repeat(400));
        let End::NotStarted(error) = End::not_started(&long) else {
            panic!("not started");
        };
        assert!(!error.contains('\u{1b}'), "{error}");
        assert!(error.chars().count() <= ERROR_CHARS + 1, "{error}");
    }

    #[test]
    fn the_list_keeps_the_newest_entries() {
        let mut failures = Failures::default();
        assert!(failures.is_empty());
        for pane in 1..=(MAX_ENTRIES as u64 + 7) {
            failures.record(failure(pane, None));
        }
        assert_eq!(failures.len(), MAX_ENTRIES);
        let panes: Vec<PaneId> = failures
            .newest_first(None)
            .map(|entry| entry.pane)
            .collect();
        assert_eq!(panes.first(), Some(&(MAX_ENTRIES as u64 + 7)));
        assert_eq!(panes.last(), Some(&8), "the oldest ones are gone");
        failures.clear();
        assert!(failures.is_empty());
    }

    #[test]
    fn the_list_can_be_filtered_by_group() {
        let mut failures = Failures::default();
        failures.record(failure(1, Some(7)));
        failures.record(failure(2, None));
        failures.record(failure(3, Some(8)));
        failures.record(failure(4, Some(7)));
        let of = |group| -> Vec<PaneId> {
            failures
                .newest_first(group)
                .map(|entry| entry.pane)
                .collect()
        };
        assert_eq!(of(None), [4, 3, 2, 1]);
        assert_eq!(of(Some(7)), [4, 1]);
        assert_eq!(of(Some(8)), [3]);
        assert!(of(Some(9)).is_empty());
    }

    #[test]
    fn the_newest_failure_of_a_pane_gets_the_later_lines() {
        let mut failures = Failures::default();
        failures.record(failure(1, None));
        failures.record(failure(2, None));
        failures.record(failure(1, None));
        failures.refresh_tail(1, vec!["Connection closed.".to_owned()]);
        let tails: Vec<(PaneId, Vec<String>)> = failures
            .newest_first(None)
            .map(|entry| (entry.pane, entry.tail.clone()))
            .collect();
        assert_eq!(tails[0], (1, vec!["Connection closed.".to_owned()]));
        assert_ne!(tails[1].1, tails[0].1, "other panes stay");
        assert_ne!(
            tails[2].1, tails[0].1,
            "the older failure of the pane stays"
        );
        // Nothing to refresh: an empty tail or a pane without a failure.
        failures.refresh_tail(1, Vec::new());
        failures.refresh_tail(9, vec!["x".to_owned()]);
        assert_eq!(
            failures.newest_first(None).next().unwrap().tail,
            ["Connection closed."]
        );
    }

    #[test]
    fn tails_are_cleaned_and_bounded() {
        let lines = [
            "",
            "   ",
            "one\u{202e}gpj.exe\u{7}",
            "two\twith tab   ",
            "",
            "three\u{200b}",
            "  ",
        ]
        .map(str::to_owned);
        assert_eq!(
            clean_tail(lines),
            ["onegpj.exe", "two with tab", "", "three"]
        );
        // The last lines with text; a blank line at the start of them is left out.
        let lines = ["a", "b", "", "c", "d", "e", "f", ""].map(str::to_owned);
        assert_eq!(clean_tail(lines), ["c", "d", "e", "f"]);
        let lines = ["a", "b", "c", "d", "e", "f", "g"].map(str::to_owned);
        assert_eq!(clean_tail(lines), ["c", "d", "e", "f", "g"]);
        let long = clean_tail(["y".repeat(TAIL_CHARS * 3)]);
        assert_eq!(long[0].chars().count(), TAIL_CHARS);
        assert!(clean_tail(["", " ", "\u{1b}"].map(str::to_owned)).is_empty());
        assert!(clean_tail(Vec::<String>::new()).is_empty());
        assert_eq!(clean_tail(["x".to_owned()]), ["x"]);
    }
}
