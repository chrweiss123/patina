// SPDX-License-Identifier: GPL-3.0-or-later
//! The evidence log: what a pane's recording writes (see `recorder.rs`, which owns the folder,
//! the file and the writer thread).
//!
//! * [`format`]: the line format "Patina evidence log 1" (UTC stamps in milliseconds, one
//!   record per line: command, output, end, context, note).
//! * [`framer`]: turns the PTY output and the shell-integration marks into those records.
//! * [`redact`]: replaces IP addresses, names, secrets and the user's own patterns in what
//!   is exported or copied (the log files are never changed).
//! * [`store`]: the logs in the folder: the list, reading one, the search.
//! * [`export`]: a log (or chosen commands of it) as Markdown or text, and a command block
//!   of a pane as evidence.
//!
//! Only PTY output and marks ever reach it: never keystrokes, pastes or other input.

pub mod export;
pub mod format;
pub mod framer;
pub mod redact;
pub mod store;

/// Who and where, as far as Patina knows it. Values are one line, at most [`MAX_CONTEXT`]
/// characters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub pane: Option<String>,
    pub host: Option<String>,
    pub user: Option<String>,
}

/// Longest context value kept (characters).
pub const MAX_CONTEXT: usize = 120;

/// A context value as it is written: one plain line, at most [`MAX_CONTEXT`] characters;
/// `None` when nothing is left.
pub fn clean_value(value: &str) -> Option<String> {
    Some(crate::cleantext::one_line_max(value, MAX_CONTEXT)).filter(|value| !value.is_empty())
}

impl Context {
    /// The same context with every value cleaned (see [`clean_value`]).
    pub fn cleaned(self) -> Context {
        let clean = |value: Option<String>| value.as_deref().and_then(clean_value);
        Context {
            pane: clean(self.pane),
            host: clean(self.host),
            user: clean(self.user),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_values_are_one_clean_line() {
        let context = Context {
            pane: Some("a\nb\u{202e}c".into()),
            host: Some("   ".into()),
            user: Some("x".repeat(500)),
        }
        .cleaned();
        assert_eq!(context.pane.as_deref(), Some("a bc"));
        assert_eq!(context.host, None);
        assert_eq!(context.user.unwrap().chars().count(), MAX_CONTEXT + 1);
        assert_eq!(clean_value(""), None);
    }
}
