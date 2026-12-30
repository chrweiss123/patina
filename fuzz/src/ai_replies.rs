// SPDX-License-Identifier: GPL-3.0-or-later
//! Answers of AI providers: the stream as it comes from the network (first byte: bit 0 picks
//! Ollama's JSON lines or OpenAI's server-sent events, bit 1 a model list instead of a chat),
//! then the commands extracted from the text, which the chat offers for the input. The same
//! text as pane output: the prompt injection check and the fence it is sent in.

use std::sync::atomic::AtomicBool;

use crate::modules::ai::client::{self, Answer, MAX_MODELS, MAX_TEXT};
use crate::modules::ai::extract::{self, MAX_COMMANDS, MAX_COMMAND_BYTES, MAX_COMMAND_LINES};
use crate::modules::ai::injection;
use crate::modules::ai::provider::{valid_model, Kind};

/// An answer stream: read, collect the text, extract the commands.
pub fn ai_reply(data: &[u8]) {
    let Some((&first, body)) = data.split_first() else {
        return;
    };
    let kind = if first & 1 == 0 {
        Kind::Ollama
    } else {
        Kind::OpenAi
    };
    if first & 2 != 0 {
        if let Ok(Answer::Models(models)) = client::read_models(kind, &mut &body[..]) {
            assert!(models.len() <= MAX_MODELS);
            assert!(models.iter().all(|model| valid_model(model)));
            assert!(
                models.windows(2).all(|pair| pair[0] < pair[1]),
                "sorted, no duplicates"
            );
        }
        return;
    }
    let mut streamed = String::new();
    let result = client::read_chat(
        kind,
        &mut &body[..],
        &AtomicBool::new(false),
        &mut |piece| streamed.push_str(piece),
        None,
    );
    if let Ok(Answer::Text { text, .. }) = &result {
        assert!(text.len() <= MAX_TEXT);
        assert_eq!(&streamed, text, "what was shown is the answer");
    }
    // The extraction on the text as it streamed in (also after an error) and on the raw bytes.
    for text in [streamed, String::from_utf8_lossy(body).into_owned()] {
        check_commands(&text);
        check_framing(&text);
    }
}

/// The check is deterministic and ignores case; the fence holds the text and no line of the
/// text closes it.
fn check_framing(text: &str) {
    let found = injection::suspicious(text);
    assert_eq!(injection::suspicious(text), found);
    if text.is_ascii() {
        assert_eq!(
            injection::suspicious(&text.to_uppercase()),
            found,
            "{text:?}"
        );
    }
    let fenced = injection::fenced(text);
    let fence = fenced.split("text\n").next().unwrap_or_default();
    assert!(fence.len() >= 3 && fence.bytes().all(|b| b == b'`'));
    assert!(fenced.ends_with(&format!("\n{fence}")));
    let inner = &fenced[fence.len() + "text\n".len()..fenced.len() - fence.len() - 1];
    assert_eq!(inner, text);
    assert!(!inner.lines().any(|line| line.trim().starts_with(fence)));
}

fn check_commands(text: &str) {
    let extracted = extract::commands(text);
    assert!(extracted.commands.len() <= MAX_COMMANDS);
    for (index, command) in extracted.commands.iter().enumerate() {
        assert!(!command.is_empty() && command.len() <= MAX_COMMAND_BYTES);
        assert_eq!(command.trim(), command, "{command:?}");
        assert!(command.lines().count() <= MAX_COMMAND_LINES);
        assert!(
            !command
                .chars()
                .any(|c| (c.is_control() && c != '\n' && c != '\t')
                    || crate::cleantext::is_invisible_format(c)),
            "{command:?}"
        );
        assert!(
            !extracted.commands[..index].contains(command),
            "no duplicates"
        );
    }
    // Deterministic.
    assert_eq!(extract::commands(text), extracted);
}
