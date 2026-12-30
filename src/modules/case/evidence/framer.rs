// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns a pane's output into evidence records (see `format.rs`). Runs in the recorder's
//! writer thread; it gets the PTY output with the time it was read, the shell-integration
//! marks (OSC 133) at their place in the stream, and context changes from the GUI.
//!
//! * With marks: the prompt is not recorded (its `user@host` becomes context); the command
//!   is the text Patina read from the screen when it started (`C`), else the echo of the
//!   typed line; its output lines follow; `D` writes the exit code and the duration.
//! * Without marks: every output line is recorded (prompt lines included); a line that looks
//!   like a `user@host` prompt updates the context.
//! * Marks that do not come in the full order lose nothing: lines after `A` that no `B`
//!   follows (a shell that sends only `A`) are written as output at the next `A`; echoed lines
//!   after `B` that are not the command (a background job printing at the prompt, a shell that
//!   sends no `C`) are written as output before the command or at the next `A`. Both buffers
//!   are bounded: past [`MAX_HELD`] bytes they are written out at once.
//! * A full-screen program writes one note per switch and nothing of its screen.
//! * After a line that asks for a password (see `broadcast_history::asks_secret`) and waits
//!   for input, what follows on that line is never written, only a note: a remote host may
//!   echo the input. A local program that reads a password without echo prints nothing anyway.
//!
//! Stamps never go back: a clock that does is held at the last stamp written.

use super::format::{self, ContextKey, Millis, Record};
use super::Context;
use crate::blocks::Typed;
use crate::osc133::Mark;
use crate::recorder::{Piece, Stripper};

/// Most bytes of lines kept after `A` (until `B` shows they were the prompt) or after `B`
/// (until `C` shows which of them were the command); past it they are written as output.
pub const MAX_HELD: usize = 64 << 10;

/// Where the shell is, as the marks tell it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Output that belongs to no command (the start, and between `D` and `A`).
    Output,
    /// The prompt is being drawn (after `A`).
    Prompt,
    /// The user types; the prompt is `prompt_len` bytes of the pending line (after `B`).
    Typing { prompt_len: usize },
    /// A command runs since `at` (after `C`).
    Running { at: Millis },
}

/// What [`Framer::cut_secret`] left out of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cut {
    /// Nothing.
    None,
    /// The input after a password prompt (a note says so).
    New,
    /// The whole piece: it continues a line whose input is being left out.
    Dropped,
}

/// An output record: a new line, or more of the previous one (`continued`).
fn output_record(text: String, continued: bool, at: Millis) -> Record {
    if continued {
        Record::More { at, text }
    } else {
        Record::Output { at, text }
    }
}

/// The text of kept lines: one line per output record, more pieces appended.
fn joined(records: &[Record]) -> String {
    let mut text = String::new();
    for record in records {
        match record {
            Record::Output { text: line, .. } => {
                if !text.is_empty() {
                    text.push('\n');
                }
                text += line;
            }
            Record::More { text: more, .. } => text += more,
            _ => {}
        }
    }
    text
}

/// The kept lines without the last `keep` lines (each with its more pieces).
fn all_but_last_lines(mut records: Vec<Record>, keep: usize) -> Vec<Record> {
    let mut left = keep;
    let mut split = records.len();
    for (index, record) in records.iter().enumerate().rev() {
        if left == 0 {
            break;
        }
        if matches!(record, Record::Output { .. }) {
            left -= 1;
            split = index;
        }
    }
    if left > 0 {
        split = 0;
    }
    records.truncate(split);
    records
}

/// The kept lines without blank ones and without lines broken off with Ctrl+C (`^C`): a typed
/// line that never ran is not output.
fn without_abandoned(records: Vec<Record>) -> Vec<Record> {
    let mut kept = Vec::new();
    let mut line: Vec<Record> = Vec::new();
    for record in records {
        if matches!(record, Record::Output { .. }) {
            keep_unless_abandoned(&mut line, &mut kept);
        }
        line.push(record);
    }
    keep_unless_abandoned(&mut line, &mut kept);
    kept
}

/// Moves one kept line (its records) to `kept` unless it is blank or broken off with Ctrl+C.
fn keep_unless_abandoned(line: &mut Vec<Record>, kept: &mut Vec<Record>) {
    let text = joined(line);
    let text = text.trim_end();
    if text.trim().is_empty() || text.ends_with("^C") {
        line.clear();
    } else {
        kept.append(line);
    }
}

/// Whether `text` goes on after a password prompt that ends at byte `cut`.
fn has_input_after(text: &str, cut: usize) -> bool {
    text.len() > cut && text.get(cut..).is_none_or(|rest| !rest.trim().is_empty())
}

/// The record maker of one recording.
pub struct Framer {
    stripper: Stripper,
    phase: Phase,
    context: Context,
    last_at: Millis,
    /// The last output record was a piece of a very long line: the next text continues it.
    continuing: bool,
    /// The pending line asked for a password up to this byte; the rest of it is input.
    secret_cut: Option<usize>,
    /// The rest of the current (very long) line is input after a password prompt.
    dropping: bool,
    /// Input after a password prompt was left out of the typed line.
    typed_secret: bool,
    /// The echo of the typed lines (after `B`), as output records: the command when the screen
    /// gave none; lines that are not the command are written as output.
    echo: Vec<Record>,
    /// Lines of a marked prompt (after `A`): dropped at `B`, written as output when none comes.
    held: Vec<Record>,
    /// Bytes in `echo` and `held`.
    kept_len: usize,
    /// The stamp of the last record written.
    written: Millis,
    pieces: Vec<Piece>,
}

impl Framer {
    /// A framer for a recording that starts at `started` in `context`; `alt_screen`: a
    /// full-screen program has the screen right now.
    pub fn new(context: Context, alt_screen: bool, started: Millis) -> Self {
        Self {
            stripper: Stripper::new(alt_screen),
            phase: Phase::Output,
            context: context.cleaned(),
            last_at: started,
            continuing: false,
            secret_cut: None,
            dropping: false,
            typed_secret: false,
            echo: Vec::new(),
            held: Vec::new(),
            kept_len: 0,
            written: started,
            pieces: Vec::new(),
        }
    }

    /// The time of a record: never before the last one.
    fn time(&mut self, at: Millis) -> Millis {
        self.last_at = self.last_at.max(at);
        self.last_at
    }

    fn push(&mut self, record: Record, out: &mut Vec<Record>) {
        self.last_at = self.last_at.max(record.at());
        self.written = self.written.max(record.at());
        out.push(record);
    }

    /// The end of the command that started at `started`: at `at`, with `exit`.
    fn push_end(&mut self, at: Millis, exit: Option<i32>, started: Millis, out: &mut Vec<Record>) {
        let millis = Some(at.saturating_sub(started));
        self.push(Record::End { at, exit, millis }, out);
    }

    /// Kept lines written as output now; a stamp before the last one written is held at it.
    fn release(&mut self, records: Vec<Record>, out: &mut Vec<Record>) {
        for mut record in records {
            if let Record::Output { at, .. } | Record::More { at, .. } = &mut record {
                *at = (*at).max(self.written);
            }
            self.push(record, out);
        }
    }

    /// The kept echo and prompt lines, emptied.
    fn take_kept(&mut self) -> (Vec<Record>, Vec<Record>) {
        self.kept_len = 0;
        (
            std::mem::take(&mut self.held),
            std::mem::take(&mut self.echo),
        )
    }

    /// Output bytes as the program sent them, read at `at`.
    pub fn data(&mut self, bytes: &[u8], at: Millis, out: &mut Vec<Record>) {
        let at = self.time(at);
        self.stripper.feed_pieces(bytes, &mut self.pieces);
        self.take_pieces(at, out);
        self.watch_pending(at, out);
    }

    /// The pieces the stripper produced, by phase.
    fn take_pieces(&mut self, at: Millis, out: &mut Vec<Record>) {
        for piece in std::mem::take(&mut self.pieces) {
            match piece {
                Piece::Line(text) => {
                    self.line(text, true, at, out);
                }
                Piece::Partial(text) => {
                    self.line(text, false, at, out);
                }
                Piece::AltScreen => {
                    self.continuing = false;
                    self.secret_cut = None;
                    self.dropping = false;
                    self.push(
                        Record::Note {
                            at,
                            text: format::NOTE_FULL_SCREEN.to_owned(),
                        },
                        out,
                    );
                }
            }
        }
    }

    /// The text of a line with the input after a password prompt left out, and what was left
    /// out. `complete`: the line ended (else it is a piece of a very long one, and the rest of
    /// that line is dropped too).
    fn cut_secret(&mut self, text: String, complete: bool) -> (String, Cut) {
        if self.dropping {
            if complete {
                self.dropping = false;
            }
            return (String::new(), Cut::Dropped);
        }
        let Some(cut) = self.secret_cut else {
            return (text, Cut::None);
        };
        if complete {
            self.secret_cut = None;
        }
        if !has_input_after(&text, cut) {
            return (text, Cut::None);
        }
        let mut end = cut.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if !complete {
            self.dropping = true;
            self.secret_cut = None;
        }
        (text[..end].trim_end().to_owned(), Cut::New)
    }

    /// A line of text (`complete`), or a piece of a very long one.
    fn line(&mut self, text: String, complete: bool, at: Millis, out: &mut Vec<Record>) {
        let continued = self.continuing;
        self.continuing = !complete;
        let (text, cut) = self.cut_secret(text, complete);
        if cut == Cut::Dropped {
            return;
        }
        match self.phase {
            Phase::Output | Phase::Running { .. } => {
                // Blanks at the end of a line are not seen on the screen either.
                let text = if complete {
                    text.trim_end_matches(' ').to_owned()
                } else {
                    text
                };
                self.output(text, continued, at, out);
            }
            Phase::Prompt => {
                self.prompt_line(&text, at, out);
                let text = if complete {
                    text.trim_end_matches(' ').to_owned()
                } else {
                    text
                };
                self.kept_len += text.len() + 1;
                self.held.push(output_record(text, continued, at));
                if self.kept_len > MAX_HELD {
                    // This much without `B` is not a prompt: the shell sends only `A`.
                    let (held, _) = self.take_kept();
                    self.release(held, out);
                    self.phase = Phase::Output;
                }
            }
            Phase::Typing { prompt_len } => {
                let start = if continued { 0 } else { prompt_len };
                let typed = text
                    .get(start.min(text.len())..)
                    .unwrap_or_default()
                    .to_owned();
                self.kept_len += typed.len() + 1;
                self.echo.push(output_record(typed, continued, at));
                // The rest of a multi-line command has no prompt of the shell's own length.
                self.phase = Phase::Typing { prompt_len: 0 };
                if cut == Cut::New {
                    self.typed_secret = true;
                }
                if self.kept_len > MAX_HELD {
                    // Far more than a command: output while the prompt waits (a background job,
                    // a shell that sends no `C`).
                    let (_, echo) = self.take_kept();
                    self.release(echo, out);
                }
            }
        }
        if cut == Cut::New {
            self.note_secret(at, out);
        }
    }

    fn output(&mut self, text: String, continued: bool, at: Millis, out: &mut Vec<Record>) {
        self.push(output_record(text, continued, at), out);
    }

    /// At `A` or the end: lines kept at a prompt that got no `B`, and echoed lines that never
    /// became a command (but not a blank line or one broken off with Ctrl+C), are output.
    fn release_kept(&mut self, out: &mut Vec<Record>) {
        let (held, echo) = self.take_kept();
        self.release(held, out);
        self.release(without_abandoned(echo), out);
    }

    fn note_secret(&mut self, at: Millis, out: &mut Vec<Record>) {
        self.push(
            Record::Note {
                at,
                text: format::NOTE_SECRET.to_owned(),
            },
            out,
        );
    }

    /// A line of a marked prompt: not recorded, but a `user@host` in it is context.
    fn prompt_line(&mut self, text: &str, at: Millis, out: &mut Vec<Record>) {
        let chars: Vec<char> = text.chars().collect();
        if let Some(found) = crate::userhost::parse_marked(&chars) {
            self.identity(found.identity, at, out);
        }
    }

    /// After each chunk: a password prompt waiting at the end, and an unmarked prompt.
    fn watch_pending(&mut self, at: Millis, out: &mut Vec<Record>) {
        let pending = self.stripper.pending();
        match self.secret_cut {
            Some(cut) if pending.len() < cut => self.secret_cut = None,
            None if !self.dropping && crate::modules::broadcast::history::asks_secret(pending) => {
                self.secret_cut = Some(pending.len());
            }
            _ => {}
        }
        if !matches!(self.phase, Phase::Output | Phase::Running { .. }) {
            return;
        }
        let pending = self.stripper.pending();
        let ends_like_prompt = pending.trim_end().ends_with(['$', '#', '%', '>']);
        if !ends_like_prompt {
            return;
        }
        let chars: Vec<char> = pending.chars().collect();
        if let Some(found) = crate::userhost::parse_prompt(&chars) {
            self.identity(found.identity, at, out);
        }
    }

    /// A `user@host` seen in a prompt: changed parts become context records.
    fn identity(&mut self, identity: crate::userhost::Identity, at: Millis, out: &mut Vec<Record>) {
        let context = Context {
            pane: None,
            host: Some(identity.host),
            user: Some(identity.user),
        };
        self.context(context, at, out);
    }

    /// Who and where changed (the GUI's view, or a prompt): one record per changed value;
    /// values that are `None` stay as they are.
    pub fn context(&mut self, context: Context, at: Millis, out: &mut Vec<Record>) {
        let at = self.time(at);
        let context = context.cleaned();
        let changes = [
            (ContextKey::Host, context.host),
            (ContextKey::User, context.user),
            (ContextKey::Pane, context.pane),
        ];
        for (key, value) in changes {
            let Some(value) = value else { continue };
            let current = match key {
                ContextKey::Host => &mut self.context.host,
                ContextKey::User => &mut self.context.user,
                ContextKey::Pane => &mut self.context.pane,
            };
            if current.as_deref() == Some(value.as_str()) {
                continue;
            }
            *current = Some(value.clone());
            self.push(Record::Context { at, key, value }, out);
        }
    }

    /// A note from the GUI (a runbook step was sent): one clean line, at most
    /// [`format::MAX_RECORD_TEXT`] bytes.
    pub fn note(&mut self, text: &str, at: Millis, out: &mut Vec<Record>) {
        let at = self.time(at);
        let text = crate::cleantext::one_line(text);
        let text = crate::cleantext::cut_bytes(&text, format::MAX_RECORD_TEXT).to_owned();
        self.push(Record::Note { at, text }, out);
    }

    /// The unfinished line is written out as output (in the output phases), with the input
    /// after a password prompt left out.
    fn flush_pending(&mut self, at: Millis, out: &mut Vec<Record>) {
        let text = self.stripper.take_line();
        if text.is_empty() && !self.dropping {
            self.continuing = false;
            self.secret_cut = None;
            return;
        }
        if matches!(self.phase, Phase::Output | Phase::Running { .. }) {
            self.line(text, true, at, out);
        } else {
            self.continuing = false;
            self.secret_cut = None;
            self.dropping = false;
        }
    }

    /// A shell-integration mark, at its place in the stream; `typed`: the command as Patina
    /// read it from the screen (for `C`).
    pub fn mark(&mut self, mark: Mark, typed: Option<Typed>, at: Millis, out: &mut Vec<Record>) {
        // A full-screen program's marks mean nothing for the main screen.
        if self.stripper.alt_screen() {
            return;
        }
        let at = self.time(at);
        match mark {
            Mark::PromptStart => {
                self.flush_pending(at, out);
                self.release_kept(out);
                if let Phase::Running { at: started } = self.phase {
                    self.push_end(at, None, started, out);
                }
                self.phase = Phase::Prompt;
                self.typed_secret = false;
            }
            Mark::PromptEnd => {
                if matches!(self.phase, Phase::Prompt) {
                    // The lines since `A` were the prompt.
                    self.take_kept();
                    let pending = self.stripper.pending().to_owned();
                    self.prompt_line(&pending, at, out);
                    self.phase = Phase::Typing {
                        prompt_len: pending.len(),
                    };
                }
            }
            Mark::OutputStart => {
                if matches!(self.phase, Phase::Running { .. }) {
                    return;
                }
                let (text, cut) = self.command_text(typed, out);
                self.stripper.take_line();
                self.continuing = false;
                self.dropping = false;
                self.push(Record::Command { at, text }, out);
                if cut {
                    self.note_secret(at, out);
                }
                self.phase = Phase::Running { at };
                self.typed_secret = false;
            }
            Mark::Finished(exit) => {
                let Phase::Running { at: started } = self.phase else {
                    return;
                };
                self.flush_pending(at, out);
                self.push_end(at, exit, started, out);
                self.phase = Phase::Output;
            }
        }
    }

    /// The command at `C`: what the screen showed, unless input after a password prompt is
    /// involved; else the echo of the typed lines; else what is typed on the pending line.
    /// `true` with it: input after a password prompt was left out of the pending line.
    /// Kept lines that are not the command are written as output first: with the screen's text,
    /// all but its last lines (the command's own), else the lines kept at a prompt without `B`.
    fn command_text(&mut self, typed: Option<Typed>, out: &mut Vec<Record>) -> (String, bool) {
        let prompt_len = match self.phase {
            Phase::Typing { prompt_len } => prompt_len,
            _ => 0,
        };
        let pending = self.stripper.pending().to_owned();
        let pending_secret = self
            .secret_cut
            .is_some_and(|cut| has_input_after(&pending, cut));
        let from_screen = typed
            .map(|typed| typed.text)
            .filter(|text| !text.trim().is_empty());
        let (held, echo) = self.take_kept();
        if let Some(text) = from_screen.filter(|_| !self.typed_secret && !pending_secret) {
            self.secret_cut = None;
            let typed_here = pending
                .get(prompt_len.min(pending.len())..)
                .is_some_and(|rest| !rest.trim().is_empty());
            let lines = text
                .trim()
                .lines()
                .count()
                .saturating_sub(usize::from(typed_here));
            let mut kept = held;
            kept.extend(echo);
            let stray = all_but_last_lines(kept, lines);
            self.release(stray, out);
            return (text, false);
        }
        self.release(held, out);
        let mut text = joined(&echo);
        let (rest, cut) = self.cut_secret(pending, true);
        let start = if text.is_empty() { prompt_len } else { 0 };
        let rest = rest.get(start.min(rest.len())..).unwrap_or_default();
        if !rest.trim().is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text += rest;
        }
        (text.trim().to_owned(), cut == Cut::New)
    }

    /// The recording ends at `at`: the unfinished line is written out, a running command
    /// gets an end without exit code, and `failure` (why it ended on its own) a note.
    pub fn finish(&mut self, at: Millis, failure: Option<&str>, out: &mut Vec<Record>) {
        let at = self.time(at);
        self.stripper.finish_pieces(&mut self.pieces);
        self.take_pieces(at, out);
        self.release_kept(out);
        if let Phase::Running { at: started } = self.phase {
            self.push_end(at, None, started, out);
            self.phase = Phase::Output;
        }
        if let Some(reason) = failure {
            self.push(
                Record::Note {
                    at,
                    text: format!("{}{reason}", format::NOTE_STOPPED),
                },
                out,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::case::evidence::format::NOTE_SECRET;

    const T0: Millis = 1_798_192_800_000;

    fn framer() -> Framer {
        Framer::new(Context::default(), false, T0)
    }

    fn texts(records: &[Record]) -> Vec<String> {
        records
            .iter()
            .map(|record| {
                let mut out = String::new();
                format::write_record(record, &mut out);
                // Without the stamp.
                out.lines()
                    .map(|line| line[25..].to_owned())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect()
    }

    fn typed(text: &str) -> Option<Typed> {
        Some(Typed {
            text: text.into(),
            certain: true,
        })
    }

    /// A marked command: prompt, typed line, output, end.
    fn session(
        framer: &mut Framer,
        out: &mut Vec<Record>,
        base: Millis,
        command: &str,
        output: &[u8],
    ) {
        framer.mark(Mark::PromptStart, None, base + 10, out);
        framer.data(b"\x1b[1mme@laptop\x1b[0m:~$ ", base + 11, out);
        framer.mark(Mark::PromptEnd, None, base + 12, out);
        framer.data(command.as_bytes(), base + 13, out);
        framer.data(b"\r\n", base + 14, out);
        framer.mark(Mark::OutputStart, typed(command), base + 20, out);
        framer.data(output, base + 30, out);
        framer.mark(Mark::Finished(Some(0)), None, base + 197, out);
    }

    #[test]
    fn a_marked_command_gives_command_output_and_end_with_exact_stamps() {
        let mut framer = framer();
        let mut out = Vec::new();
        session(
            &mut framer,
            &mut out,
            T0,
            "ls -la /etc",
            b"total 120\r\n.\r\n",
        );
        assert_eq!(
            out,
            vec![
                Record::Context {
                    at: T0 + 12,
                    key: ContextKey::Host,
                    value: "laptop".into()
                },
                Record::Context {
                    at: T0 + 12,
                    key: ContextKey::User,
                    value: "me".into()
                },
                Record::Command {
                    at: T0 + 20,
                    text: "ls -la /etc".into()
                },
                Record::Output {
                    at: T0 + 30,
                    text: "total 120".into()
                },
                Record::Output {
                    at: T0 + 30,
                    text: ".".into()
                },
                Record::End {
                    at: T0 + 197,
                    exit: Some(0),
                    millis: Some(177)
                },
            ]
        );
        // The same prompt again: no new context.
        out.clear();
        session(&mut framer, &mut out, T0 + 1000, "true", b"");
        assert_eq!(texts(&out), ["$ true", "= 0 177"]);
    }

    #[test]
    fn ctrl_c_at_a_prompt_writes_nothing_and_a_missing_end_is_closed_at_the_next_prompt() {
        let mut framer = Framer::new(
            Context {
                host: Some("laptop".into()),
                user: Some("me".into()),
                ..Context::default()
            },
            false,
            T0,
        );
        let mut out = Vec::new();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.data(b"me@laptop:~$ ", T0, &mut out);
        framer.mark(Mark::PromptEnd, None, T0, &mut out);
        framer.data(b"half typed^C\r\n", T0, &mut out);
        framer.mark(Mark::PromptStart, None, T0 + 1, &mut out);
        assert!(out.is_empty(), "{out:?}");
        // D without C is ignored.
        framer.mark(Mark::Finished(Some(1)), None, T0 + 2, &mut out);
        assert!(out.is_empty(), "{out:?}");
        // C, output, then a new prompt without D.
        framer.data(b"me@laptop:~$ ", T0, &mut out);
        framer.mark(Mark::PromptEnd, None, T0, &mut out);
        framer.mark(Mark::OutputStart, typed("sleep 1"), T0 + 100, &mut out);
        framer.data(b"partial", T0 + 150, &mut out);
        framer.mark(Mark::PromptStart, None, T0 + 1100, &mut out);
        assert_eq!(texts(&out), ["$ sleep 1", "| partial", "= - 1000"]);
    }

    #[test]
    fn without_the_screen_text_the_echo_is_the_command() {
        let mut framer = framer();
        let mut out = Vec::new();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.data(b"$ ", T0, &mut out);
        framer.mark(Mark::PromptEnd, None, T0, &mut out);
        framer.data(b"echo hi\r\n", T0, &mut out);
        framer.mark(Mark::OutputStart, None, T0, &mut out);
        framer.data(b"hi\r\n", T0, &mut out);
        framer.mark(Mark::Finished(None), None, T0, &mut out);
        assert_eq!(texts(&out), ["$ echo hi", "| hi", "= - 0"]);
        // A multi-line command (continuation prompt included) and an empty typed text.
        out.clear();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.data(b"$ ", T0, &mut out);
        framer.mark(Mark::PromptEnd, None, T0, &mut out);
        framer.data(b"for i in 1; do\r\n> echo $i; done\r\n", T0, &mut out);
        framer.mark(Mark::OutputStart, typed("  "), T0, &mut out);
        assert_eq!(texts(&out), ["$ for i in 1; do\n> > echo $i; done"]);
        // Typed text still on the pending line when C comes.
        out.clear();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.data(b"$ ", T0, &mut out);
        framer.mark(Mark::PromptEnd, None, T0, &mut out);
        framer.data(b"uptime", T0, &mut out);
        framer.mark(Mark::OutputStart, None, T0, &mut out);
        // The command before never got its `D`: it ends at the next prompt.
        assert_eq!(texts(&out), ["= - 0", "$ uptime"]);
    }

    #[test]
    fn without_marks_every_line_is_output_and_prompts_give_context() {
        let mut framer = framer();
        let mut out = Vec::new();
        framer.data(b"root@db-live-1:~# ", T0, &mut out);
        framer.data(b"id\r\nuid=0(root)\r\nroot@db-live-1:~# ", T0 + 5, &mut out);
        assert_eq!(
            texts(&out),
            [
                "@ host db-live-1",
                "@ user root",
                "| root@db-live-1:~# id",
                "| uid=0(root)"
            ]
        );
        // The pending prompt is written at the end.
        out.clear();
        framer.finish(T0 + 9, None, &mut out);
        assert_eq!(texts(&out), ["| root@db-live-1:~#"]);
    }

    #[test]
    fn an_image_between_two_commands_writes_no_output() {
        let mut framer = framer();
        let mut out = Vec::new();
        let mut image = b"\x1bPq".to_vec();
        while image.len() < 300 * 1024 {
            image.extend_from_slice(b"#0;2;0;0;0~~@@-");
        }
        image.extend_from_slice(b"\x1b\\");
        session(&mut framer, &mut out, T0, "img2sixel photo.jpg", &image);
        session(&mut framer, &mut out, T0 + 1000, "true", b"");
        let texts = texts(&out);
        assert!(
            texts
                .iter()
                .all(|text| !text.starts_with('|') && !text.starts_with('+')),
            "{texts:?}"
        );
    }

    #[test]
    fn full_screen_programs_write_one_note_and_their_marks_are_ignored() {
        let mut framer = framer();
        let mut out = Vec::new();
        framer.data(b"before\r\n\x1b[?1049hvim screen", T0, &mut out);
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.mark(Mark::OutputStart, typed("x"), T0, &mut out);
        framer.data(b"more\x1b[?1049lafter\r\n", T0, &mut out);
        assert_eq!(
            texts(&out),
            [
                "| before",
                "! full-screen program: output not recorded",
                "| after"
            ]
        );
        // A recording that starts inside one says so at once.
        let mut framer = Framer::new(Context::default(), true, T0);
        let mut out = Vec::new();
        framer.finish(T0, None, &mut out);
        assert_eq!(texts(&out), ["! full-screen program: output not recorded"]);
    }

    #[test]
    fn a_long_line_is_split_and_a_progress_bar_leaves_its_last_state() {
        let mut framer = framer();
        let mut out = Vec::new();
        let mut long = vec![b'x'; crate::recorder::MAX_LINE + 5];
        long.extend_from_slice(b"\r\n");
        framer.data(&long, T0, &mut out);
        assert_eq!(out.len(), 2);
        assert!(
            matches!(&out[0], Record::Output { text, .. } if text.len() == crate::recorder::MAX_LINE)
        );
        assert_eq!(texts(&out[1..]), ["+ xxxxx"]);
        out.clear();
        framer.data(b"10%\r50%\r100%\r\n", T0, &mut out);
        assert_eq!(texts(&out), ["| 100%"]);
    }

    #[test]
    fn input_after_a_password_prompt_is_never_written() {
        // An echoing host: the prompt waits, then the input comes back.
        let mut framer = framer();
        let mut out = Vec::new();
        framer.data(b"[sudo] password for admin: ", T0, &mut out);
        framer.data(b"hunter2\r\n", T0 + 1, &mut out);
        framer.data(b"uid=0(root)\r\n", T0 + 2, &mut out);
        assert_eq!(
            texts(&out),
            [
                "| [sudo] password for admin:",
                "! input at a password prompt not recorded",
                "| uid=0(root)"
            ]
        );
        // Typed without echo: nothing to cut.
        out.clear();
        framer.data(b"Password: ", T0, &mut out);
        framer.data(b"\r\n", T0, &mut out);
        assert_eq!(texts(&out), ["| Password:"]);
        // A prompt redrawn shorter drops the cut.
        out.clear();
        framer.data(b"Password: ", T0, &mut out);
        framer.data(b"\rok\r\n", T0, &mut out);
        assert_eq!(texts(&out), ["| ok"]);
        // In the typing phase of a marked prompt, and still pending at C.
        for ending in [&b"hunter2\r\n"[..], b"hunter2"] {
            let mut framer = self::framer();
            let mut out = Vec::new();
            framer.mark(Mark::PromptStart, None, T0, &mut out);
            framer.data(b"$ ", T0, &mut out);
            framer.mark(Mark::PromptEnd, None, T0, &mut out);
            framer.data(b"Password: ", T0, &mut out);
            framer.data(ending, T0, &mut out);
            framer.mark(Mark::OutputStart, typed("Password: hunter2"), T0, &mut out);
            framer.data(b"done\r\n", T0, &mut out);
            framer.finish(T0, None, &mut out);
            let all = texts(&out).join("\n");
            assert!(!all.contains("hunter2"), "{all}");
            assert!(all.contains(NOTE_SECRET), "{all}");
            assert!(all.contains("$ Password:"), "{all}");
        }
        // A secret still pending when a mark or the end comes.
        let mut framer = self::framer();
        let mut out = Vec::new();
        framer.data(b"Passphrase for key: ", T0, &mut out);
        framer.data(b"s3cret", T0, &mut out);
        framer.finish(T0, Some("the disk is full"), &mut out);
        assert_eq!(
            texts(&out),
            [
                "| Passphrase for key:",
                "! input at a password prompt not recorded",
                "! stopped early: the disk is full"
            ]
        );
    }

    #[test]
    fn a_secret_in_a_very_long_line_is_dropped_to_its_end() {
        let mut framer = framer();
        let mut out = Vec::new();
        framer.data(b"Password: ", T0, &mut out);
        let mut input = vec![b's'; crate::recorder::MAX_LINE * 2];
        input.extend_from_slice(b"\r\nnext\r\n");
        framer.data(&input, T0, &mut out);
        let all = texts(&out).join("\n");
        assert!(!all.contains("sss"), "{all}");
        assert!(all.ends_with("| next"), "{all}");
    }

    #[test]
    fn context_changes_are_written_once_and_the_clock_never_goes_back() {
        let mut framer = Framer::new(
            Context {
                pane: Some("web".into()),
                ..Context::default()
            },
            false,
            T0,
        );
        let mut out = Vec::new();
        framer.context(
            Context {
                pane: Some("web".into()),
                host: Some("db-1".into()),
                user: None,
            },
            T0 + 50,
            &mut out,
        );
        framer.context(
            Context {
                host: Some("db-1".into()),
                ..Context::default()
            },
            T0 + 60,
            &mut out,
        );
        framer.data(b"late\r\n", T0 - 1000, &mut out);
        assert_eq!(texts(&out), ["@ host db-1", "| late"]);
        // The second context changed nothing, but its time counts.
        assert_eq!(out[1].at(), T0 + 60);
    }

    #[test]
    fn a_background_job_printing_at_a_marked_prompt_is_recorded() {
        // Full marks: the job's lines come between `B` and `C`, the command is typed after them.
        for typed_line in [&b"ls\r\n"[..], b"ls"] {
            let mut framer = framer();
            let mut out = Vec::new();
            framer.mark(Mark::PromptStart, None, T0, &mut out);
            framer.data(b"$ ", T0, &mut out);
            framer.mark(Mark::PromptEnd, None, T0, &mut out);
            framer.data(b"bg line 1\r\nbg line 2\r\n", T0 + 1, &mut out);
            framer.data(typed_line, T0 + 2, &mut out);
            framer.mark(Mark::OutputStart, typed("ls"), T0 + 3, &mut out);
            framer.data(b"file1\r\n", T0 + 4, &mut out);
            framer.mark(Mark::Finished(Some(0)), None, T0 + 5, &mut out);
            assert_eq!(
                texts(&out),
                ["| bg line 1", "| bg line 2", "$ ls", "| file1", "= 0 2"],
                "{typed_line:?}"
            );
        }
        // The job prints and the user never runs a command: written at the next prompt, but
        // not a line broken off with Ctrl+C.
        let mut framer = framer();
        let mut out = Vec::new();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.data(b"$ ", T0, &mut out);
        framer.mark(Mark::PromptEnd, None, T0, &mut out);
        framer.data(b"tail line\r\nhalf^C\r\n", T0 + 1, &mut out);
        framer.mark(Mark::PromptStart, None, T0 + 2, &mut out);
        assert_eq!(texts(&out), ["| tail line"]);
        // A multi-line command keeps all its lines as the command.
        let mut framer = self::framer();
        let mut out = Vec::new();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.data(b"$ ", T0, &mut out);
        framer.mark(Mark::PromptEnd, None, T0, &mut out);
        framer.data(b"for i in 1; do\r\n> echo $i; done\r\n", T0, &mut out);
        framer.mark(
            Mark::OutputStart,
            typed("for i in 1; do\necho $i; done"),
            T0,
            &mut out,
        );
        assert_eq!(texts(&out), ["$ for i in 1; do\n> echo $i; done"]);
    }

    #[test]
    fn a_shell_that_sends_only_a_loses_no_output() {
        let mut framer = framer();
        let mut out = Vec::new();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.data(b"$ ls\r\nfile1\r\n", T0 + 1, &mut out);
        framer.mark(Mark::PromptStart, None, T0 + 2, &mut out);
        framer.data(b"$ ", T0 + 3, &mut out);
        framer.finish(T0 + 4, None, &mut out);
        // As without marks: the prompt still pending at the end is written too.
        assert_eq!(texts(&out), ["| $ ls", "| file1", "| $"]);
        // A multi-line prompt with `B` is still not recorded.
        let mut framer = self::framer();
        let mut out = Vec::new();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.data(b"~/src\r\n$ ", T0, &mut out);
        framer.mark(Mark::PromptEnd, None, T0, &mut out);
        framer.data(b"true\r\n", T0, &mut out);
        framer.mark(Mark::OutputStart, typed("true"), T0, &mut out);
        assert_eq!(texts(&out), ["$ true"]);
    }

    #[test]
    fn a_shell_that_sends_no_c_keeps_its_buffers_bounded_and_loses_no_output() {
        // `A` and `B` but never `C`: a long-running command's output comes while "typing".
        let mut framer = framer();
        let mut out = Vec::new();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.data(b"$ ", T0, &mut out);
        framer.mark(Mark::PromptEnd, None, T0, &mut out);
        framer.data(b"tail -f app.log\r\n", T0, &mut out);
        for index in 0..10_000 {
            framer.data(format!("line {index}\r\n").as_bytes(), T0 + 1, &mut out);
            assert!(framer.kept_len <= MAX_HELD + crate::recorder::MAX_LINE + 1);
        }
        framer.mark(Mark::PromptStart, None, T0 + 2, &mut out);
        let all = texts(&out);
        assert_eq!(all.len(), 10_001, "{:?}", &all[..3]);
        assert_eq!(all[0], "| tail -f app.log");
        assert_eq!(all[10_000], "| line 9999");
        // After `A` only, the same: past the bound the lines are written at once.
        let mut framer = self::framer();
        let mut out = Vec::new();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        for index in 0..10_000 {
            framer.data(format!("line {index}\r\n").as_bytes(), T0 + 1, &mut out);
            assert!(framer.kept_len <= MAX_HELD + crate::recorder::MAX_LINE + 1);
        }
        assert!(!out.is_empty());
        framer.finish(T0 + 2, None, &mut out);
        assert_eq!(texts(&out).len(), 10_000);
    }

    #[test]
    fn a_running_command_ends_with_the_recording() {
        let mut framer = framer();
        let mut out = Vec::new();
        framer.mark(Mark::PromptStart, None, T0, &mut out);
        framer.mark(Mark::OutputStart, typed("top"), T0, &mut out);
        framer.data(b"line", T0 + 5, &mut out);
        framer.finish(T0 + 7, None, &mut out);
        assert_eq!(texts(&out), ["$ top", "| line", "= - 7"]);
    }
}
