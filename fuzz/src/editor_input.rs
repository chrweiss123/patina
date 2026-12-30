// SPDX-License-Identifier: GPL-3.0-or-later
//! The input editor: what Enter sends for any text (always a clean paste and one Enter, and
//! what Patina's copy of the command line sees is the text itself), what the input history
//! keeps and reads back, the colours and bracket pairs of any text, the suggestions and the
//! key mapping.
//!
//! The input is split at the first `0xFF` byte: before it the editor's text, after it an
//! input history file.

use std::collections::VecDeque;

use alacritty_terminal::term::TermMode;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use crate::editor::{self, history, keys, lex, suggest};
use crate::guard::LineBuffer;

/// The most bytes of the text whose every cursor position is tried for a bracket pair.
const MAX_PAIR_BYTES: usize = 512;
/// The most bytes read as keys.
const MAX_KEYS: usize = 64;

/// The editor's text and an input history file.
pub fn editor_input(data: &[u8]) {
    let (text, file) = match data.iter().position(|byte| *byte == 0xFF) {
        Some(split) => (&data[..split], Some(&data[split + 1..])),
        None => (data, None),
    };
    let raw = String::from_utf8_lossy(text);
    submit(&raw);
    keep(&raw);
    colours(&raw);
    suggestions(&raw);
    key_mapping(text);
    if let Some(file) = file {
        history_file(file);
    }
}

/// What Enter sends.
fn submit(raw: &str) {
    let text = editor::submit_text(raw);
    assert_eq!(
        editor::submit_text(&text),
        text,
        "made again, it stays the same"
    );
    assert!(!text.ends_with('\n'));
    assert!(text
        .chars()
        .all(|c| !c.is_control() || matches!(c, '\t' | '\n')));
    if text.is_empty() {
        return;
    }
    // Bracketed: the markers around the text, Enter after them, no other escape.
    let bracketed = editor::submit_bytes(&text, TermMode::BRACKETED_PASTE);
    assert!(bracketed.starts_with(b"\x1b[200~"));
    assert!(bracketed.ends_with(b"\x1b[201~\r"));
    let inner = &bracketed[6..bracketed.len() - 7];
    assert_eq!(inner, text.as_bytes());
    assert!(!inner.contains(&0x1b));
    // Plain: a carriage return per line, nothing else of the C0 range but tabs.
    let plain = editor::submit_bytes(&text, TermMode::empty());
    assert!(!plain.contains(&0x1b) && !plain.contains(&b'\n'));
    assert!(plain.ends_with(b"\r"));
    assert_eq!(
        plain.iter().filter(|byte| **byte == b'\r').count(),
        text.split('\n').count()
    );
    assert!(plain
        .iter()
        .all(|byte| *byte >= 0x20 || matches!(byte, b'\t' | b'\r')));
    // Patina's copy of the command line (the live host guard reads it) sees the text.
    let mut line = LineBuffer::new();
    assert_eq!(line.feed(&bracketed).as_deref(), Some(text.as_str()));
    assert!(!line.uncertain() && line.line().is_empty());
}

/// What the input history keeps.
fn keep(raw: &str) {
    if raw.split('\n').any(|line| line.starts_with(' '))
        || raw
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n'))
        || raw.trim().is_empty()
    {
        assert!(!history::keepable(raw));
    }
    let (mut kept, _) = history::History::open(None, crate::config::HistoryMode::Memory, 10, true);
    let (recorded, error) = kept.record(history::LOCAL, 1, raw);
    assert_eq!(recorded, history::keepable(raw));
    assert!(error.is_none());
    let (mut off, _) = history::History::open(None, crate::config::HistoryMode::Off, 10, true);
    assert!(!off.record(history::LOCAL, 1, raw).0);
}

/// The colours and marks of any text.
fn colours(raw: &str) {
    let mut state = lex::State::default();
    for line in raw.split('\n') {
        let tokens = lex::line_tokens(line, &mut state);
        let mut at = 0;
        for (range, _) in &tokens {
            assert_eq!(range.start, at);
            assert!(range.end > range.start);
            assert!(line.is_char_boundary(range.start) && line.is_char_boundary(range.end));
            at = range.end;
        }
        assert_eq!(at, line.len());
    }
    if let Some(found) = lex::unclosed(raw) {
        let c = raw[found.at..].chars().next().expect("a character");
        if found.quote {
            assert!(matches!(c, '\'' | '"' | '`'), "{c:?}");
        } else {
            assert!(matches!(c, '(' | '[' | '{'), "{c:?}");
        }
    }
    if raw.len() > MAX_PAIR_BYTES {
        return;
    }
    for cursor in (0..=raw.len()).filter(|at| raw.is_char_boundary(*at)) {
        let Some((open, close)) = lex::matching_pair(raw, cursor) else {
            continue;
        };
        assert!(open < close && raw.is_char_boundary(open) && raw.is_char_boundary(close));
        let first = raw[open..].chars().next().expect("a character");
        let last = raw[close..].chars().next().expect("a character");
        let expected = match first {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            '\'' | '"' | '`' => first,
            other => panic!("not a bracket or quote: {other:?}"),
        };
        assert_eq!(last, expected);
        // The cursor is at one of them or just after.
        let near = |at: usize, c: char| cursor == at || cursor == at + c.len_utf8();
        assert!(near(open, first) || near(close, last));
    }
}

/// The grey rest and the list for any text.
fn suggestions(raw: &str) {
    let history: Vec<&str> = raw.split('\n').filter(|line| !line.is_empty()).collect();
    let snippets = [suggest::SnippetCandidate {
        name: "snippet".to_owned(),
        text: raw.lines().last().unwrap_or_default().to_owned(),
        placeholders: false,
    }];
    if let Some(first) = history.first() {
        for prefix in first
            .char_indices()
            .map(|(at, _)| &first[..at])
            .filter(|prefix| !prefix.is_empty())
            .take(16)
        {
            if let Some(rest) = suggest::inline(prefix, &history, &snippets) {
                assert!(!rest.is_empty());
                let full = format!("{prefix}{rest}");
                assert!(
                    history.contains(&full.as_str()) || snippets[0].text == full,
                    "{full:?}"
                );
            }
        }
    }
    let list = suggest::list(raw.lines().next().unwrap_or_default(), &history, &snippets);
    assert!(list.len() <= suggest::MAX_LIST);
    for (index, item) in list.iter().enumerate() {
        assert!(list[..index].iter().all(|other| other.text != item.text));
        let chars = item.label.chars().count();
        assert!(item.positions.iter().all(|at| *at < chars));
    }
    let mut from = None;
    for _ in 0..history.len().min(32) + 1 {
        match suggest::browse("", &history, from, true) {
            Some((index, text)) => {
                assert_eq!(history[index], text);
                assert!(from.is_none_or(|from| index > from));
                from = Some(index);
            }
            None => break,
        }
    }
}

/// The bytes as key presses: the mapping never fails.
fn key_mapping(bytes: &[u8]) {
    const NAMED: [Named; 12] = [
        Named::Enter,
        Named::Tab,
        Named::Escape,
        Named::Backspace,
        Named::Delete,
        Named::ArrowUp,
        Named::ArrowDown,
        Named::ArrowLeft,
        Named::ArrowRight,
        Named::Home,
        Named::End,
        Named::Space,
    ];
    let keymap = crate::keymap::Keymap::default();
    for pair in bytes.chunks(2).take(MAX_KEYS) {
        let (byte, flags) = (pair[0], pair.get(1).copied().unwrap_or(0));
        let (key, text) = if byte & 0x80 == 0 {
            let c = char::from(byte & 0x7f);
            (Key::Character(c.to_string().into()), Some(c.to_string()))
        } else {
            (Key::Named(NAMED[usize::from(byte) % NAMED.len()]), None)
        };
        let mut modifiers = Modifiers::empty();
        for (bit, modifier) in [
            (1, Modifiers::CTRL),
            (2, Modifiers::SHIFT),
            (4, Modifiers::ALT),
            (8, Modifiers::LOGO),
        ] {
            if flags & bit != 0 {
                modifiers |= modifier;
            }
        }
        let bit = |n: u8| flags & (1 << n) != 0;
        let ctx = keys::Ctx {
            list_open: bit(4),
            ghost: bit(5),
            empty: bit(6),
            single_line: bit(7),
            at_end: bit(4) && bit(5),
            first_line: bit(6) || bit(7),
            last_line: bit(5) || bit(6),
            has_selection: byte & 1 == 1,
        };
        let action = keymap.action_for_chord(&key, modifiers, text.as_deref());
        let _ = keys::outcome(&key, modifiers, text.as_deref(), ctx, action);
    }
}

/// An input history file: what is read is what can be kept, and writing it reads back the
/// same.
fn history_file(bytes: &[u8]) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return;
    };
    let Ok((hosts, _)) = history::parse(text, 1000) else {
        return;
    };
    assert!(hosts.len() <= history::MAX_HOSTS);
    for (key, entries) in &hosts {
        assert!(history::valid_key(key), "{key:?}");
        assert!(!entries.is_empty() && entries.len() <= 1000);
        assert!(entries
            .iter()
            .all(|entry| history::keepable(&entry.command)));
    }
    let kept: Vec<(String, VecDeque<history::Entry>)> = hosts
        .iter()
        .map(|(key, entries)| (key.clone(), entries.iter().cloned().collect()))
        .collect();
    let written = history::serialize(&kept);
    assert!(written.len() as u64 <= history::MAX_FILE_BYTES);
    let (again, dropped) = history::parse(&written, 1000).expect("reads back");
    assert_eq!(dropped, 0);
    if (text.len() as u64) < history::MAX_FILE_BYTES / 2 {
        assert_eq!(again, hosts);
    }
    assert_eq!(history::serialize(&kept), written);
}
