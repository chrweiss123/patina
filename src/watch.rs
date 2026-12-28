// SPDX-License-Identifier: GPL-3.0-or-later
//! Watch mode: one command runs again and again in its pane, and what changed since the
//! previous run is highlighted (like `watch -d`, but inside the pane the user already has).
//!
//! This file holds the pure parts: the bounds of the interval, the check of the command, the
//! line diff between two runs and the bounded history. When a run is due and how it reaches
//! the shell is `watch_app.rs`; the card is `watch_card.rs`.
//!
//! Everything stays in memory and goes with the watch (its pane closed, "Close" in its bar).

use std::collections::VecDeque;
use std::ops::Range;
use std::time::{Duration, Instant, SystemTime};

use crate::blocks::BlockId;

/// The shortest interval, in seconds.
pub const MIN_INTERVAL: u64 = 1;
/// The longest interval, in seconds (one hour).
pub const MAX_INTERVAL: u64 = 3600;
/// The interval a new watch proposes (the one of `watch`).
pub const DEFAULT_INTERVAL: u64 = 2;
/// Longest command, in characters.
pub const MAX_COMMAND_CHARS: usize = 2000;
/// Most output kept of one run; more is cut off (and the run says so).
pub const MAX_RUN_BYTES: usize = 256 * 1024;
/// Most runs kept in the history.
pub const MAX_RUNS: usize = 100;
/// Most output bytes kept in the history over all its runs (the newest run always stays).
pub const MAX_HISTORY_BYTES: usize = 4 * 1024 * 1024;
/// Lines compared one by one; longer outputs are compared up to here and the rest counts as
/// changed when it differs (the diff stays fast for any output).
const MAX_DIFF_LINES: usize = 2000;

/// The interval typed into the card as seconds, if it is a whole number within the bounds.
pub fn parse_interval(text: &str) -> Option<u64> {
    text.trim()
        .parse::<u64>()
        .ok()
        .filter(|secs| (MIN_INTERVAL..=MAX_INTERVAL).contains(secs))
}

/// Why a command cannot be watched (English, for `tr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandProblem {
    Empty,
    SeveralLines,
    TooLong,
}

impl CommandProblem {
    pub fn text(self) -> &'static str {
        match self {
            CommandProblem::Empty => "Type the command to watch.",
            CommandProblem::SeveralLines => "Only a single-line command can be watched.",
            CommandProblem::TooLong => "The command is too long.",
        }
    }
}

/// The command as it goes to the shell: control characters dropped, a tab (it would complete
/// instead) a blank, the ends trimmed; one line only.
pub fn clean_command(raw: &str) -> Result<String, CommandProblem> {
    let cleaned = crate::snippets::clean_text(raw).replace('\t', " ");
    let command = cleaned.trim();
    if command.is_empty() {
        Err(CommandProblem::Empty)
    } else if command.contains('\n') {
        Err(CommandProblem::SeveralLines)
    } else if command.chars().count() > MAX_COMMAND_CHARS {
        Err(CommandProblem::TooLong)
    } else {
        Ok(command.to_owned())
    }
}

/// How a line of a run compares with the run before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineMark {
    Same,
    /// New: no line of the run before matches it.
    Added,
    /// Took the place of a line of the run before: these characters (indices) differ.
    Changed(Range<usize>),
}

impl LineMark {
    pub fn is_same(&self) -> bool {
        *self == LineMark::Same
    }
}

/// What changed between two outputs, line by line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// One mark for each line of the newer output.
    pub marks: Vec<LineMark>,
    /// Lines of the older output that are gone.
    pub removed: usize,
}

impl Diff {
    /// Whether anything differs.
    pub fn changed(&self) -> bool {
        self.removed > 0 || self.marks.iter().any(|mark| !mark.is_same())
    }
}

/// The characters of `new` that differ from `old`: what is left between their common start
/// and their common end (character indices of `new`; empty when `new` only lost characters).
fn changed_span(old: &str, new: &str) -> Range<usize> {
    let old: Vec<char> = old.chars().collect();
    let new: Vec<char> = new.chars().collect();
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let rest = old.len().min(new.len()) - start;
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take(rest)
        .take_while(|(a, b)| a == b)
        .count();
    start..new.len() - end
}

/// The line diff of `new` against `old` (longest common subsequence of the lines). Inside a
/// changed stretch, the new lines take the places of the old ones in order: each such pair
/// marks the characters that differ, the new lines beyond them are added, the old ones beyond
/// them removed.
pub fn diff(old: &str, new: &str) -> Diff {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    // The same start and end need no table (a watched output mostly changes in few lines).
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_mid = &old[head..old.len() - tail];
    let new_mid = &new[head..new.len() - tail];
    let mut marks = vec![LineMark::Same; head];
    let mut removed = 0;
    let pairs = common_lines(old_mid, new_mid);
    // Walk the stretches between the common lines.
    let (mut o, mut n) = (0, 0);
    for (po, pn) in pairs
        .into_iter()
        .chain(std::iter::once((old_mid.len(), new_mid.len())))
    {
        let gone = &old_mid[o..po];
        for (index, line) in new_mid[n..pn].iter().enumerate() {
            marks.push(match gone.get(index) {
                Some(before) => LineMark::Changed(changed_span(before, line)),
                None => LineMark::Added,
            });
        }
        removed += gone.len().saturating_sub(pn - n);
        if pn < new_mid.len() {
            marks.push(LineMark::Same);
        }
        (o, n) = (po + 1, pn + 1);
    }
    marks.extend(std::iter::repeat_n(LineMark::Same, tail));
    Diff { marks, removed }
}

/// Index pairs of the lines `old` and `new` have in common, in order (a longest common
/// subsequence). Beyond `MAX_DIFF_LINES` lines on either side no line counts as common.
fn common_lines(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    if old.is_empty() || new.is_empty() || old.len() > MAX_DIFF_LINES || new.len() > MAX_DIFF_LINES
    {
        return Vec::new();
    }
    let (rows, cols) = (old.len() + 1, new.len() + 1);
    // lengths[i][j]: the longest common subsequence of old[i..] and new[j..].
    let mut lengths = vec![0u16; rows * cols];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            lengths[i * cols + j] = if old[i] == new[j] {
                lengths[(i + 1) * cols + j + 1] + 1
            } else {
                lengths[(i + 1) * cols + j].max(lengths[i * cols + j + 1])
            };
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            pairs.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if lengths[(i + 1) * cols + j] >= lengths[i * cols + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// One finished run.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Counted from 1 over the watch's life (older ones may have left the history).
    pub number: u64,
    /// When it was sent.
    pub at: SystemTime,
    /// As the shell integration reported it (`None`: not reported).
    pub exit: Option<i32>,
    /// The plain output (see `Blocks::output_text`).
    pub output: String,
    /// Output beyond `MAX_RUN_BYTES` was cut off.
    pub cut: bool,
    /// Against the run before (none for the first run).
    pub diff: Option<Diff>,
}

impl Run {
    pub fn failed(&self) -> bool {
        self.exit.is_some_and(|code| code != 0)
    }

    /// Whether its output differs from the run before.
    #[cfg(test)]
    pub fn changed(&self) -> bool {
        self.diff.as_ref().is_some_and(Diff::changed)
    }
}

/// The runs kept, oldest first: at most `max_runs` and `max_bytes` of output; the oldest go
/// first, the newest always stays.
#[derive(Clone, Debug)]
pub struct History {
    runs: VecDeque<Run>,
    bytes: usize,
    max_runs: usize,
    max_bytes: usize,
}

impl Default for History {
    fn default() -> Self {
        Self::with_limits(MAX_RUNS, MAX_HISTORY_BYTES)
    }
}

impl History {
    pub fn with_limits(max_runs: usize, max_bytes: usize) -> Self {
        Self {
            runs: VecDeque::new(),
            bytes: 0,
            max_runs: max_runs.max(1),
            max_bytes,
        }
    }

    /// Adds a finished run; its diff against the newest run kept is worked out here.
    pub fn push(&mut self, mut run: Run) {
        run.diff = self.runs.back().map(|last| diff(&last.output, &run.output));
        self.bytes += run.output.len();
        self.runs.push_back(run);
        while self.runs.len() > self.max_runs
            || (self.bytes > self.max_bytes && self.runs.len() > 1)
        {
            if let Some(old) = self.runs.pop_front() {
                self.bytes -= old.output.len();
            }
        }
    }

    pub fn len(&self) -> usize {
        self.runs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&Run> {
        self.runs.get(index)
    }

    pub fn last(&self) -> Option<&Run> {
        self.runs.back()
    }

    /// Output bytes kept.
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

/// Why a watch stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The user stopped it.
    User,
    /// A run ended with this exit code and "Stop when a run fails" was on.
    Failed(i32),
    /// The pane is on a live host now, and the start was not confirmed for that one.
    Live,
    /// The pane's program ended.
    Ended,
}

/// Where a running watch is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The next run is due at this moment (or as soon as the shell waits for a command).
    Due(Instant),
    /// A run was sent into the prompt of this block at that moment; its end is awaited.
    Running { block: BlockId, since: Instant },
}

/// One pane's watch.
#[derive(Clone, Debug)]
pub struct Watch {
    pub command: String,
    pub interval: Duration,
    /// Stop when a run reports an exit code other than 0.
    pub stop_on_error: bool,
    /// The live host the user confirmed running it on (`None`: confirmed for none).
    pub live_confirmed: Option<String>,
    pub phase: Phase,
    /// The due run waits: the shell does not wait for a command with an empty command line.
    pub waiting: bool,
    /// Runs sent so far.
    pub runs: u64,
    pub history: History,
    /// Set once it stopped (the history stays until the watch is closed).
    pub stopped: Option<Stop>,
}

impl Watch {
    /// A watch whose first run is due at `now`.
    pub fn new(
        command: String,
        interval: Duration,
        stop_on_error: bool,
        live_confirmed: Option<String>,
        now: Instant,
    ) -> Self {
        Self {
            command,
            interval,
            stop_on_error,
            live_confirmed,
            phase: Phase::Due(now),
            waiting: false,
            runs: 0,
            history: History::default(),
            stopped: None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.stopped.is_none()
    }

    /// A run was sent into the prompt of `block` at `now`.
    pub fn sent(&mut self, block: BlockId, now: Instant) {
        self.runs += 1;
        self.waiting = false;
        self.phase = Phase::Running { block, since: now };
    }

    /// The run that was sent ended with `output`; the next one is due an interval after the
    /// last was sent. With "Stop when a run fails" a non-zero exit code stops the watch.
    pub fn finished(&mut self, exit: Option<i32>, output: String, cut: bool, at: SystemTime) {
        let since = match self.phase {
            Phase::Running { since, .. } => since,
            Phase::Due(_) => return,
        };
        self.history.push(Run {
            number: self.runs,
            at,
            exit,
            output,
            cut,
            diff: None,
        });
        self.phase = Phase::Due(since + self.interval);
        if let (true, Some(code)) = (self.stop_on_error, exit.filter(|code| *code != 0)) {
            self.stopped = Some(Stop::Failed(code));
        }
    }

    /// The run's block went away before it ended (the blocks were dropped): no result, the
    /// next one is due as usual.
    pub fn lost(&mut self) {
        if let Phase::Running { since, .. } = self.phase {
            self.phase = Phase::Due(since + self.interval);
        }
    }

    /// Whether a run is due at `now`.
    pub fn due(&self, now: Instant) -> bool {
        self.is_active() && matches!(self.phase, Phase::Due(at) if now >= at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(old: &str, new: &str) -> Vec<LineMark> {
        diff(old, new).marks
    }

    #[test]
    fn the_interval_has_bounds() {
        assert_eq!(parse_interval("1"), Some(1));
        assert_eq!(parse_interval(" 3600 "), Some(3600));
        for bad in ["0", "3601", "", "2.5", "-1", "abc", "99999999999999999999"] {
            assert_eq!(parse_interval(bad), None, "{bad}");
        }
    }

    #[test]
    fn commands_are_single_lines_without_control_characters() {
        assert_eq!(clean_command("  df -h\t/ "), Ok("df -h /".to_owned()));
        assert_eq!(clean_command("ls\x1b[31m"), Ok("ls[31m".to_owned()));
        assert_eq!(clean_command(" \t "), Err(CommandProblem::Empty));
        assert_eq!(clean_command("a\nb"), Err(CommandProblem::SeveralLines));
        assert_eq!(clean_command("a\rb"), Err(CommandProblem::SeveralLines));
        let long = "x".repeat(MAX_COMMAND_CHARS + 1);
        assert_eq!(clean_command(&long), Err(CommandProblem::TooLong));
    }

    #[test]
    fn equal_outputs_have_no_changes() {
        let d = diff("a\nb\nc", "a\nb\nc");
        assert!(!d.changed());
        assert_eq!(d.marks.len(), 3);
        assert!(!diff("", "").changed());
    }

    #[test]
    fn a_changed_line_marks_only_the_characters_that_differ() {
        let d = diff("disk 12%\nload 0.5\nok", "disk 13%\nload 0.5\nok");
        assert_eq!(
            d.marks,
            [LineMark::Changed(6..7), LineMark::Same, LineMark::Same]
        );
        assert_eq!(d.removed, 0);
        assert!(d.changed());
        // Longer and shorter values.
        assert_eq!(marks("n=9", "n=10"), [LineMark::Changed(2..4)]);
        assert_eq!(marks("n=10", "n=9"), [LineMark::Changed(2..3)]);
        // Only characters went: nothing to paint, but the line still counts as changed.
        assert_eq!(marks("abc", "ac"), [LineMark::Changed(1..1)]);
        // Characters, not bytes.
        assert_eq!(marks("ä1ü", "ä2ü"), [LineMark::Changed(1..2)]);
    }

    #[test]
    fn added_and_removed_lines_are_told_apart() {
        let d = diff("a\nb\nc", "a\nx\nb\nc\nd");
        assert_eq!(
            d.marks,
            [
                LineMark::Same,
                LineMark::Added,
                LineMark::Same,
                LineMark::Same,
                LineMark::Added
            ]
        );
        assert_eq!(d.removed, 0);
        let d = diff("a\nb\nc\nd", "a\nd");
        assert_eq!(d.marks, [LineMark::Same, LineMark::Same]);
        assert_eq!(d.removed, 2);
        assert!(d.changed());
        // A stretch of two old lines replaced by three new ones: two pairs and one added.
        let d = diff("h\n1\n2\nt", "h\n1x\n2x\n3x\nt");
        assert_eq!(
            d.marks,
            [
                LineMark::Same,
                LineMark::Changed(1..2),
                LineMark::Changed(1..2),
                LineMark::Added,
                LineMark::Same
            ]
        );
        assert_eq!(d.removed, 0);
        // Everything new.
        assert_eq!(marks("", "a\nb"), [LineMark::Added, LineMark::Added]);
        assert_eq!(diff("a\nb", "").removed, 2);
    }

    #[test]
    fn huge_outputs_are_compared_without_a_table() {
        let old: String = (0..5000).map(|i| format!("line {i}\n")).collect();
        let mut new = old.clone();
        new += "extra\n";
        let d = diff(&old, &new);
        assert_eq!(d.marks.len(), 5001);
        assert_eq!(d.marks.iter().filter(|mark| !mark.is_same()).count(), 1);
        // Different everywhere and too long for the table: everything changed, nothing lost.
        let other: String = (0..5000).map(|i| format!("other {i}\n")).collect();
        let d = diff(&old, &other);
        assert_eq!(d.marks.len(), 5000);
        assert!(d.marks.iter().all(|mark| !mark.is_same()));
    }

    fn run(number: u64, output: &str) -> Run {
        Run {
            number,
            at: SystemTime::UNIX_EPOCH,
            exit: Some(0),
            output: output.to_owned(),
            cut: false,
            diff: None,
        }
    }

    #[test]
    fn the_history_keeps_its_count_and_byte_limits() {
        let mut history = History::with_limits(3, 1000);
        for number in 1..=5 {
            history.push(run(number, "x"));
        }
        assert_eq!(history.len(), 3);
        assert_eq!(history.get(0).map(|run| run.number), Some(3));
        assert_eq!(history.last().map(|run| run.number), Some(5));
        assert_eq!(history.bytes(), 3);
        // Bytes: the oldest leave until the rest fits.
        let mut history = History::with_limits(100, 10);
        history.push(run(1, "aaaa"));
        history.push(run(2, "bbbb"));
        assert_eq!(history.len(), 2);
        history.push(run(3, "cccc"));
        assert_eq!(history.len(), 2);
        assert_eq!(history.get(0).map(|run| run.number), Some(2));
        assert_eq!(history.bytes(), 8);
        // A run larger than the limit alone stays: the newest is always there.
        history.push(run(4, &"z".repeat(50)));
        assert_eq!(history.len(), 1);
        assert_eq!(history.last().map(|run| run.number), Some(4));
        assert_eq!(history.bytes(), 50);
    }

    #[test]
    fn each_run_is_compared_with_the_one_before() {
        let mut history = History::default();
        history.push(run(1, "a\nb"));
        history.push(run(2, "a\nb"));
        history.push(run(3, "a\nc"));
        assert_eq!(history.get(0).and_then(|run| run.diff.clone()), None);
        assert!(!history.get(1).is_some_and(Run::changed));
        assert!(history.get(2).is_some_and(Run::changed));
    }

    #[test]
    fn a_failed_run_stops_the_watch_only_when_asked() {
        let start = Instant::now();
        for (stop_on_error, exit, stopped) in [
            (true, Some(2), Some(Stop::Failed(2))),
            (true, Some(0), None),
            // Not reported: not known to have failed.
            (true, None, None),
            (false, Some(1), None),
        ] {
            let mut watch = Watch::new(
                "x".into(),
                Duration::from_secs(5),
                stop_on_error,
                None,
                start,
            );
            assert!(watch.due(start));
            watch.sent(1, start);
            assert!(!watch.due(start + Duration::from_secs(60)), "busy");
            watch.finished(exit, "out".into(), false, SystemTime::now());
            assert_eq!(watch.stopped, stopped, "{stop_on_error} {exit:?}");
            assert_eq!(watch.history.len(), 1);
            assert_eq!(
                watch.history.last().map(|run| run.failed()),
                Some(exit.is_some_and(|c| c != 0))
            );
            // The next run counts from when the last was sent.
            let next = start + Duration::from_secs(5);
            assert_eq!(watch.due(next), stopped.is_none());
            assert!(!watch.due(next - Duration::from_millis(1)));
        }
    }

    #[test]
    fn a_lost_run_leaves_no_result() {
        let start = Instant::now();
        let mut watch = Watch::new("x".into(), Duration::from_secs(2), true, None, start);
        watch.sent(4, start);
        watch.lost();
        assert!(watch.history.is_empty());
        assert_eq!(watch.phase, Phase::Due(start + Duration::from_secs(2)));
        // An end reported while none runs counts for nothing.
        watch.finished(Some(1), "late".into(), false, SystemTime::now());
        assert!(watch.history.is_empty() && watch.is_active());
    }
}
