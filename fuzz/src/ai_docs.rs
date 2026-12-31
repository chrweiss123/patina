// SPDX-License-Identifier: GPL-3.0-or-later
//! Documentation from sessions (`modules/ai/session_doc.rs`): the tool calls of the model
//! (`write_runbook`, `write_host_note`) are untrusted text. Whatever they hold, the draft is
//! bounded, a runbook draft is read back by the runbook parser as exactly the steps that were
//! asked for (or refused), a host note is a usable host info entry for one plain host, a
//! text the user edits is checked like a file of the runbooks folder, and the transcript of a
//! session stays within its cap without the system prompt.

use crate::modules::ai::client::{ChatMessage, Role};
use crate::modules::ai::session_doc::{self, MAX_FILE, MAX_TRANSCRIPT};
use crate::modules::ai::toolcall::{self, Call, NoteTarget};
use crate::runbook;

/// The bytes as the text of an answer (the calls), then as a text the user edits and as
/// messages of a conversation.
pub fn ai_doc(data: &[u8]) {
    let text = String::from_utf8_lossy(data).into_owned();
    // Every line may be a call: the bytes as one answer in a tool block, and as they are.
    let blocked = format!("```tool\n{text}\n```\n");
    for reply in [&text, &blocked] {
        for call in toolcall::parse(reply, 4) {
            if let Ok(call) = call {
                check_call(call);
            }
        }
    }
    // An edit: the check never panics, and what it accepts parses with a title and steps.
    if let Ok(checked) = session_doc::check_runbook(&text) {
        assert!(!checked.title.is_empty() && checked.steps >= 1);
        assert!(text.len() <= MAX_FILE);
    }
    // A host and a note as the user could type them.
    let (host, note) = text.split_once('\n').unwrap_or((&text, ""));
    if let Ok(entry) = session_doc::host_note_entry(host, note, "from session 1", &[]) {
        assert!(entry.usable());
        assert_eq!(entry.scope.hosts.len(), 1);
        assert!(!entry.scope.hosts[0].contains(['*', '?', '[', ']']));
    }
    // A conversation made of the lines.
    let messages: Vec<ChatMessage> = text
        .lines()
        .enumerate()
        .map(|(n, line)| ChatMessage {
            role: match n % 3 {
                0 => Role::System,
                1 => Role::User,
                _ => Role::Assistant,
            },
            content: line.repeat(1 + n % 50),
        })
        .collect();
    for limit in [200, 2000, MAX_TRANSCRIPT] {
        let transcript = session_doc::transcript(&messages, limit);
        assert!(
            transcript.len() <= limit.max(1600),
            "{} > {limit}",
            transcript.len()
        );
    }
    let (redacted, _) = session_doc::redact(&text);
    // Redaction never grows a text without bound.
    assert!(redacted.len() <= text.len() * 4 + 64);
}

fn check_call(call: Call) {
    match call {
        Call::WriteRunbook { title, steps, tags } => {
            assert!(title.chars().count() <= toolcall::MAX_TITLE);
            assert!((1..=toolcall::MAX_DRAFT_STEPS).contains(&steps.len()));
            assert!(tags.len() <= toolcall::MAX_TAGS);
            for step in &steps {
                assert!(step.text.chars().count() <= toolcall::MAX_STEP_TEXT);
                assert!(step
                    .command
                    .as_ref()
                    .is_none_or(|c| c.len() <= toolcall::MAX_STEP_COMMAND));
            }
            if let Ok(markdown) =
                session_doc::runbook_markdown(&title, &steps, &tags, "created by the assistant")
            {
                assert!(markdown.len() <= MAX_FILE);
                let book = runbook::parse(&markdown);
                assert!(book.problems.is_empty());
                let asked: Vec<&str> = steps
                    .iter()
                    .filter_map(|s| s.command.as_deref())
                    .map(|c| c.trim_matches('\n'))
                    .filter(|c| !c.trim().is_empty())
                    .collect();
                let read: Vec<&str> = book.steps.iter().map(|s| s.code.as_str()).collect();
                assert_eq!(read, asked);
                // What the check of an edit accepts, the draft passes too.
                assert!(session_doc::check_runbook(&markdown).is_ok());
            }
        }
        Call::WriteHostNote { target, text } => {
            assert!(text.chars().count() <= toolcall::MAX_HOST_NOTE);
            if let NoteTarget::Pane(pane) = target {
                assert!((1..=4).contains(&pane));
            }
        }
        _ => {}
    }
}
