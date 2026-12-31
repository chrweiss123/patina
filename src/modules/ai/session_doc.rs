// SPDX-License-Identifier: GPL-3.0-or-later
//! Documentation from sessions (see `docs/ai-agent.md#documentation-from-sessions`): what the
//! model drafts with `write_runbook` and `write_host_note` becomes text here, and what the user
//! edits is checked here again before anything is written.
//!
//! - A runbook is Markdown in the format of `runbook.rs`: the title, a line that says where it
//!   came from, the tags, then each step as a paragraph and a fenced code block. A draft is
//!   only accepted when `runbook::parse` reads exactly the steps that were asked for (a
//!   command that would break out of its fence is refused, never cleaned).
//! - A host note is an entry of the host info (`host_info.rs`) for one host, never a pattern.
//! - Secrets are replaced before anything is stored ([`redact`]), whatever the user chose for
//!   the text sent to a provider: a stored note must never hold one.
//! - [`transcript`] makes the text of a session for the case file.
//!
//! Plain Rust: no state, no I/O (the fuzz crate compiles it).

use std::collections::BTreeSet;

use super::client::{ChatMessage, Role};
use super::toolcall::StepSpec;
use crate::cleantext;
use crate::host_info::{self, Entry, Level};
use crate::modules::case::evidence::redact::{Category, Options, Redactor};
use crate::runbook;
use crate::snippet_scope::{self, Scope};

/// The largest runbook draft or file written, in bytes.
pub const MAX_FILE: usize = 64 << 10;
/// The longest transcript kept in the case file, in bytes.
pub const MAX_TRANSCRIPT: usize = 64 << 10;
/// How much of the first message (the task) a transcript keeps at least.
const KEEP_FIRST: usize = 1500;
/// The longest name of a host note entry, in characters.
const NAME_CHARS: usize = host_info::MAX_NAME_CHARS;

/// `text` with every secret replaced (the evidence redaction of secrets, and the values of the
/// unlocked vault), and how many places.
pub fn redact(text: &str) -> (String, usize) {
    let mut redactor = Redactor::new(Options {
        categories: BTreeSet::from([Category::Secret]),
        ..Options::default()
    });
    let mut out = redactor.text(text);
    let mut count: usize = redactor.counts().values().sum();
    count += crate::modules::secrets::vault::mask::redact_in_place(&mut out);
    (out, count)
}

/// A line of text for a paragraph: one line, nothing at its start that would make it a
/// heading or the fence of a code block.
fn paragraph(raw: &str, max: usize) -> String {
    let line = cleantext::one_line_max(raw, max);
    line.trim_start_matches(['#', '`', '~'])
        .trim_start()
        .to_owned()
}

/// The Markdown of a runbook. `provenance` is the line that says where it came from (it
/// comes first, below the title). `Err`: why it cannot be a runbook.
pub fn runbook_markdown(
    title: &str,
    steps: &[StepSpec],
    tags: &[String],
    provenance: &str,
) -> Result<String, String> {
    let title = cleantext::one_line_max(title, runbook::MAX_TITLE_CHARS);
    let title = title
        .trim_start_matches('#')
        .trim()
        .trim_end_matches('#')
        .trim_end();
    if title.is_empty() {
        return Err(super::t("doc-no-title").to_owned());
    }
    let mut out = format!("# {title}\n\n");
    let provenance = paragraph(provenance, 300);
    if !provenance.is_empty() {
        out.push_str(&format!("_{provenance}_\n\n"));
    }
    let tags: Vec<String> = tags
        .iter()
        .map(|tag| paragraph(&tag.replace(',', " "), 30))
        .filter(|tag| !tag.is_empty())
        .collect();
    if !tags.is_empty() {
        out.push_str(&format!("Tags: {}\n\n", tags.join(", ")));
    }
    let mut commands: Vec<String> = Vec::new();
    for step in steps {
        let text = paragraph(&step.text, super::toolcall::MAX_STEP_TEXT);
        if !text.is_empty() {
            out.push_str(&text);
            out.push_str("\n\n");
        }
        let Some(command) = step.command.as_deref() else {
            continue;
        };
        // A command is never cleaned: with a control or hidden character it is refused.
        if command
            .chars()
            .any(|c| c != '\n' && c != '\t' && cleantext::is_hidden(c))
        {
            return Err(super::t("doc-hidden-in-command").to_owned());
        }
        let command = command.trim_matches('\n');
        if command.trim().is_empty() {
            continue;
        }
        // The fence is longer than any run of backticks in the command, so no line closes it.
        let longest = command
            .split(|c| c != '`')
            .map(str::len)
            .max()
            .unwrap_or_default();
        let fence = "`".repeat((longest + 1).max(3));
        out.push_str(&format!("{fence}sh\n{command}\n{fence}\n\n"));
        commands.push(command.to_owned());
    }
    if commands.is_empty() {
        return Err(super::t("doc-no-command").to_owned());
    }
    let out = out.trim_end().to_owned() + "\n";
    if out.len() > MAX_FILE {
        return Err(super::t("doc-too-large").to_owned());
    }
    // The proof: the parser of runbooks reads what was asked for, nothing more or less.
    let book = runbook::parse(&out);
    let same = book.problems.is_empty()
        && book.title == title
        && book.steps.len() == commands.len()
        && book
            .steps
            .iter()
            .zip(&commands)
            .all(|(step, c)| step.code == *c);
    if same {
        Ok(out)
    } else {
        Err(super::t("doc-not-a-runbook").to_owned())
    }
}

/// What a checked runbook text is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub title: String,
    pub steps: usize,
}

/// Whether `text` (as the user edited it) can be saved as a runbook: not too large, no hidden
/// characters, a title and at least one step, and nothing the parser would leave out.
pub fn check_runbook(text: &str) -> Result<Checked, String> {
    if text.len() > MAX_FILE {
        return Err(super::t("doc-too-large").to_owned());
    }
    if text
        .chars()
        .any(|c| c != '\n' && c != '\t' && cleantext::is_hidden(c))
    {
        return Err(super::t("doc-hidden-in-text").to_owned());
    }
    let book = runbook::parse(text);
    if book.title.is_empty() {
        return Err(super::t("doc-no-title").to_owned());
    }
    if let Some(problem) = book.problem_lines().into_iter().next() {
        return Err(problem);
    }
    if book.steps.is_empty() {
        return Err(super::t("doc-no-command").to_owned());
    }
    Ok(Checked {
        title: book.title,
        steps: book.steps.len(),
    })
}

/// The file name for a runbook titled `title`: its slug and `.md`.
pub fn file_name(title: &str) -> String {
    format!("{}.md", crate::library::layout::slug(title))
}

/// Whether `host` can be the host of a note: one name, no pattern (a note that fits many hosts
/// is the user's to write).
pub fn host_ok(host: &str) -> bool {
    !host.contains(['*', '?', '[', ']']) && snippet_scope::pattern_ok(host)
}

/// The host info entry for a note on `host`. `provenance` ends the text; `taken` are the names
/// of the entries that exist (the name is made unique among them).
pub fn host_note_entry(
    host: &str,
    text: &str,
    provenance: &str,
    taken: &[String],
) -> Result<Entry, String> {
    let host = host.trim();
    if !host_ok(host) {
        return Err(super::t("doc-bad-host").to_owned());
    }
    let body = host_info::clean_text(text);
    if body.is_empty() {
        return Err(super::t("doc-empty-note").to_owned());
    }
    let provenance = paragraph(provenance, 300);
    let text = if provenance.is_empty() {
        body
    } else {
        format!("{body}\n\n{provenance}")
    };
    if text.chars().count() > host_info::MAX_TEXT_CHARS {
        return Err(super::t("doc-too-large").to_owned());
    }
    let base = cleantext::name(&format!("AI note: {host}"), NAME_CHARS).unwrap_or_default();
    let mut name = base.clone();
    let mut n = 1;
    while taken.iter().any(|known| cleantext::same_name(known, &name)) {
        n += 1;
        let suffix = format!(" {n}");
        let keep = NAME_CHARS - suffix.chars().count();
        name = format!("{}{suffix}", base.chars().take(keep).collect::<String>());
    }
    let entry = Entry {
        name,
        scope: Scope {
            hosts: vec![host.to_owned()],
            ..Scope::default()
        },
        level: Level::Info,
        text,
        links: Vec::new(),
    };
    if entry.usable() {
        Ok(entry)
    } else {
        Err(super::t("doc-bad-host").to_owned())
    }
}

/// The text of a session for the case file: who said what, from the first message (the
/// task, cut at [`KEEP_FIRST`] bytes) and as many of the newest as fit in `limit` bytes; what
/// is left out is counted. The system prompt is never part of it.
pub fn transcript(messages: &[ChatMessage], limit: usize) -> String {
    let lines: Vec<String> = messages
        .iter()
        .filter(|message| message.role != Role::System)
        .map(|message| {
            let who = match message.role {
                Role::Assistant => "AI",
                _ if message.content.starts_with("Tool results:") => "Tools",
                _ => "User",
            };
            format!("{who}: {}", message.content.trim())
        })
        .collect();
    let Some((first, rest)) = lines.split_first() else {
        return String::new();
    };
    let (mut out, _) = super::toolcall::head_bytes(first, KEEP_FIRST.min(limit));
    let mut used = out.len();
    // The newest messages that fit, kept in their order.
    let mut keep = 0;
    for line in rest.iter().rev() {
        if used + line.len() + 2 > limit.saturating_sub(80) {
            break;
        }
        used += line.len() + 2;
        keep += 1;
    }
    let left_out = rest.len() - keep;
    if left_out > 0 {
        out.push_str(&format!("\n\n[... {left_out} messages left out ...]"));
    }
    for line in &rest[left_out..] {
        out.push_str("\n\n");
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests;
