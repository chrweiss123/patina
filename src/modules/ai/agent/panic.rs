// SPDX-License-Identifier: GPL-3.0-or-later
//! The panic button of the agent (`ai.panic`, see `docs/ai-agent.md#panic`).
//!
//! It works everywhere in the application, also with a dialog open, and does five things at
//! once: the request under way is cancelled, the processes of the invisible channel are ended,
//! the agent's command that still runs in a pane is interrupted (only one the agent started,
//! as Stop does), the run ends, and every right of the agent is taken back (autonomous mode
//! off, the level back to "Run after approval", the engine's grants for the agent forgotten).
//! What happened is written to the step log, kept as a [`Report`] for the bar, and logged as
//! counts in the request log (never any text).
//!
//! Plain Rust: no state of the application.

/// What a panic did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Unix seconds.
    pub at: u64,
    /// Commands the run had run (as proposed; at most [`MAX_LISTED`]).
    pub ran: Vec<String>,
    /// Commands that were still running and were ended or interrupted, with how.
    pub aborted: Vec<(String, Abort)>,
    /// Proposals that waited for the user (dialog open or not) and will never run.
    pub dropped: usize,
    /// The request to the provider was cancelled.
    pub request_cancelled: bool,
    /// Autonomous mode was on.
    pub was_autonomous: bool,
    /// Entries the agent had written to the case file (they stay: the case file only grows).
    pub case_entries: usize,
    /// The rights taken back, by id.
    pub revoked: Vec<&'static str>,
}

/// The most commands a report lists.
pub const MAX_LISTED: usize = 50;

/// How a running command was ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Abort {
    /// A process of the invisible channel was killed.
    Killed,
    /// The command in the pane got `SIGTERM` (then `SIGKILL` after the grace).
    Ended,
    /// Ctrl+C was typed into the pane of an ssh host.
    Interrupted,
    /// It runs in a pane, but cannot be told from the user's own commands (the shell marks
    /// none): left alone.
    Left,
}

impl Report {
    /// The lines the step log and the bar show (the commands are what the model proposed; a
    /// caller masks them in presentation mode).
    pub fn lines(&self) -> Vec<String> {
        use crate::modules::ai::{t, ta};
        let mut lines = vec![ta(
            "panic-done",
            &[
                ("ran", &self.ran.len().to_string()),
                ("aborted", &self.aborted.len().to_string()),
                ("dropped", &self.dropped.to_string()),
            ],
        )];
        for (command, how) in &self.aborted {
            lines.push(ta(
                match how {
                    Abort::Killed => "panic-killed",
                    Abort::Ended => "panic-ended",
                    Abort::Interrupted => "panic-interrupted",
                    Abort::Left => "panic-left",
                },
                &[("command", command)],
            ));
        }
        if self.was_autonomous {
            lines.push(t("panic-autonomous-off").to_owned());
        }
        lines.push(t("panic-rights-revoked").to_owned());
        if self.case_entries > 0 {
            lines.push(ta(
                "panic-case-entries",
                &[("count", &self.case_entries.to_string())],
            ));
        }
        lines
    }

    /// The outcome field of the request log: counts and right ids only.
    pub fn log_outcome(&self) -> String {
        format!(
            "ran={} aborted={} dropped={} rights={}",
            self.ran.len(),
            self.aborted.len(),
            self.dropped,
            self.revoked.join(","),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_line_has_counts_and_no_commands() {
        let report = Report {
            ran: vec!["df -h".into()],
            aborted: vec![("sleep 100".into(), Abort::Ended)],
            dropped: 2,
            revoked: vec!["autonomous"],
            ..Report::default()
        };
        let line = report.log_outcome();
        assert_eq!(line, "ran=1 aborted=1 dropped=2 rights=autonomous");
        assert!(!line.contains("df") && !line.contains("sleep"));
    }
}
