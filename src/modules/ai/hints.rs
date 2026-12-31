// SPDX-License-Identifier: GPL-3.0-or-later
//! Short event hints for the model (see `docs/ai-agent.md#events`): a command finished, an
//! error was seen, new output in a pane the model reads.
//!
//! A hint says *that* something happened in a pane of the run, never what: no output, no
//! command line, no host name, so a hint cannot carry a secret or an instruction. Hints of the
//! same kind in the same pane are coalesced, at most one message goes out per [`MIN_GAP`] and
//! it has at most [`MAX_LINES`] short lines. They ride on the next request of the run and never
//! start one.
//!
//! Plain Rust: no state of the application (compiled in the fuzz crate).

use std::time::{Duration, Instant};

/// The shortest time between two messages of hints.
pub const MIN_GAP: Duration = Duration::from_secs(5);
/// The most lines in one message.
pub const MAX_LINES: usize = 2;
/// The most distinct hints kept while they wait.
pub const MAX_PENDING: usize = 32;

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A command ended; the exit code when the shell told it.
    Finished(Option<i32>),
    /// A command ended with an error (not zero, or a signal).
    Error,
    /// The pane printed something since the model last read it.
    Output,
}

/// A hint: what, and in which pane of the run (1 to 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hint {
    pub pane: usize,
    pub kind: Kind,
}

/// The hints waiting for the next request.
#[derive(Clone, Debug, Default)]
pub struct Hints {
    pending: Vec<Hint>,
    last: Option<Instant>,
}

impl Hints {
    /// Notes a hint; the same kind in the same pane replaces the earlier one (the newest exit
    /// code counts), so a flood stays one line.
    pub fn push(&mut self, hint: Hint) {
        let same = |h: &Hint| {
            h.pane == hint.pane
                && std::mem::discriminant(&h.kind) == std::mem::discriminant(&hint.kind)
        };
        if let Some(at) = self.pending.iter().position(same) {
            self.pending[at] = hint;
        } else if self.pending.len() < MAX_PENDING {
            self.pending.push(hint);
        }
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// The message for the next request, if hints wait and the gap since the last message is
    /// over; the hints are then used up.
    pub fn take(&mut self, now: Instant) -> Option<String> {
        if self.pending.is_empty()
            || self
                .last
                .is_some_and(|last| now.duration_since(last) < MIN_GAP)
        {
            return None;
        }
        self.last = Some(now);
        let mut lines = Vec::new();
        for hint in &self.pending {
            lines.push(line(hint));
        }
        self.pending.clear();
        let more = lines.len().saturating_sub(MAX_LINES);
        lines.truncate(MAX_LINES);
        let mut text = format!("Events (from Patina, no content): {}", lines.join("; "));
        if more > 0 {
            text.push_str(&format!("; and {more} more"));
        }
        Some(text)
    }
}

fn line(hint: &Hint) -> String {
    let pane = hint.pane;
    match hint.kind {
        Kind::Finished(Some(code)) => format!("pane {pane}: a command finished (exit code {code})"),
        Kind::Finished(None) => format!("pane {pane}: a command finished"),
        Kind::Error => format!("pane {pane}: an error was seen"),
        Kind::Output => format!("pane {pane}: new output"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(pane: usize, kind: Kind) -> Hint {
        Hint { pane, kind }
    }

    #[test]
    fn hints_are_short_coalesced_and_rate_limited() {
        let start = Instant::now();
        let mut hints = Hints::default();
        assert_eq!(hints.take(start), None);
        hints.push(hint(1, Kind::Finished(Some(1))));
        hints.push(hint(1, Kind::Finished(Some(0))));
        hints.push(hint(1, Kind::Error));
        hints.push(hint(2, Kind::Output));
        hints.push(hint(2, Kind::Output));
        hints.push(hint(3, Kind::Output));
        let text = hints.take(start).expect("a message");
        assert_eq!(
            text,
            "Events (from Patina, no content): pane 1: a command finished (exit code 0); pane 1: an error was seen; and 2 more"
        );
        assert!(hints.is_empty());
        // The gap: nothing before it is over, the hints wait.
        hints.push(hint(2, Kind::Output));
        assert_eq!(hints.take(start + Duration::from_secs(1)), None);
        assert!(!hints.is_empty());
        let text = hints.take(start + MIN_GAP).expect("later");
        assert!(text.ends_with("pane 2: new output"), "{text}");
        assert!(text.lines().count() == 1 && text.len() < 200);
    }

    #[test]
    fn a_flood_cannot_grow_the_queue() {
        let mut hints = Hints::default();
        for pane in 0..1000 {
            hints.push(hint(pane, Kind::Output));
        }
        assert_eq!(hints.pending.len(), MAX_PENDING);
    }
}
