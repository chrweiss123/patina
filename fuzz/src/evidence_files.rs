// SPDX-License-Identifier: GPL-3.0-or-later
//! The evidence log: reading a log file (also one changed by hand, also the older plain
//! logs), writing what the framer makes of a pane's output, the export, and the redaction.

use std::collections::BTreeSet;

use crate::blocks::Typed;
use crate::i18n::Lang;
use crate::modules::case::evidence::export::{self, ExportOptions, Format, Meta};
use crate::modules::case::evidence::format::{self, Log, LogKind, Millis, Record};
use crate::modules::case::evidence::framer::Framer;
use crate::modules::case::evidence::redact::{self, Category, Options, Redactor};
use crate::modules::case::evidence::Context;
use crate::osc133::Mark;
use crate::recorder::MAX_LINE;

/// 2026-12-25T10:00:00Z: when the scripted recordings start.
const T0: Millis = 1_798_192_800_000;

/// The characters of the planted token.
const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// The letters the echoed input after the scripted password prompt is made of: one the input
/// does not hold is chosen, so that letter in a record can only come from the password input.
/// No fixed text of the harness or the framer has them (`P` of "Password:" is left out).
const SECRET_LETTERS: &[u8] = b"QXZJKVWYUGHMNBCDEFIRSTLAO";

/// Every line of a written log is one the reader knows: the first line, header lines, records
/// with a valid stamp and kind, the footer; no control characters but tab.
fn check_written(text: &str) {
    for (index, line) in text.lines().enumerate() {
        assert!(
            !line.chars().any(|c| c.is_control() && c != '\t'),
            "control character in {line:?}"
        );
        if index == 0 {
            assert_eq!(line, format::MAGIC);
        } else if let Some(ended) = line.strip_prefix("# Ended: ") {
            assert!(format::parse_stamp(ended).is_some(), "{line:?}");
        } else if !line.starts_with("# ") {
            let stamp = line.get(..24).expect("a stamp");
            assert!(format::parse_stamp(stamp).is_some(), "{line:?}");
            let kind = line[24..]
                .strip_prefix(' ')
                .and_then(|rest| rest.chars().next());
            assert!(
                matches!(kind, Some('$' | '>' | '|' | '+' | '=' | '@' | '!')),
                "{line:?}"
            );
        }
    }
}

/// Every code fence is closed again (CommonMark: three or more backticks, closed by a line of
/// at least as many backticks and nothing else).
fn fences_balanced(markdown: &str) -> bool {
    let mut open: Option<usize> = None;
    for line in markdown.lines() {
        let line = line.trim_start_matches(' ');
        let run = line.chars().take_while(|c| *c == '`').count();
        match open {
            None if run >= 3 => open = Some(run),
            Some(length) if run >= length && line[run..].trim().is_empty() => open = None,
            _ => {}
        }
    }
    open.is_none()
}

fn options(format: Format, line_times: bool, categories: BTreeSet<Category>) -> ExportOptions {
    ExportOptions {
        format,
        line_times,
        redact: Options {
            categories,
            ..Options::default()
        },
    }
}

/// The export of a log read: Markdown with balanced fences, no control characters but tab.
fn check_export(log: &Log, flags: u8) {
    let parts = format::parts(log);
    // The parts cover the records in order, without gaps.
    let mut next = 0;
    for part in &parts {
        assert_eq!(part.records().start, next, "{parts:?}");
        assert!(part.records().end > next, "{parts:?}");
        next = part.records().end;
    }
    assert_eq!(next, log.records.len());
    let _ = format::hosts_and_users(log);
    let categories: BTreeSet<Category> = Category::ALL
        .into_iter()
        .enumerate()
        .filter(|(bit, _)| flags & (1 << bit) != 0)
        .map(|(_, category)| category)
        .collect();
    let chosen: Vec<usize> = (0..parts.len())
        .filter(|index| flags & 0x40 == 0 || index % 2 == 0)
        .collect();
    let meta = Meta {
        version: "0.13.0",
        language: if flags & 0x80 == 0 {
            Lang::En
        } else {
            Lang::De
        },
    };
    for format in [Format::Markdown, Format::Text] {
        let rendered = export::render(
            log,
            &chosen,
            &options(format, flags & 0x40 != 0, categories.clone()),
            &meta,
        );
        assert!(
            !rendered
                .text
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t'),
            "control character in the export: {:?}",
            rendered.text
        );
        if format == Format::Markdown {
            assert!(
                fences_balanced(&rendered.text),
                "unbalanced fences: {:?}",
                rendered.text
            );
        }
        let (shown, more) = export::preview(&rendered.text, 5);
        assert!(rendered.text.starts_with(shown));
        assert_eq!(more, shown.len() < rendered.text.len());
    }
}

/// The input as a log file: read, written, read and written again (the second writing is
/// what the first one reads back as), the export of it.
fn read_file(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let log = format::parse(&text);
    assert!(log.records.iter().all(|record| match record {
        Record::Command { text, .. } => text
            .split('\n')
            .all(|line| line.len() <= format::MAX_RECORD_TEXT),
        Record::Output { text, .. } | Record::More { text, .. } | Record::Note { text, .. } => {
            text.len() <= format::MAX_RECORD_TEXT && !text.contains('\n')
        }
        Record::Context { value, .. } => !value.is_empty() && !value.contains('\n'),
        Record::End { .. } => true,
    }));
    if let Some((kind, header)) = format::parse_header(&text) {
        assert_eq!(kind, log.kind);
        assert_eq!(header, log.header);
    }
    let _ = format::last_stamp(&text);
    if log.kind == LogKind::Evidence {
        let first = format::serialize(&log);
        check_written(&first);
        let second = format::serialize(&format::parse(&first));
        check_written(&second);
        assert_eq!(format::serialize(&format::parse(&second)), second);
    }
    check_export(&log, data.first().copied().unwrap_or(0));
}

/// The input as a script for the framer: bytes `0xF0..=0xF7` are steps (marks A, B, C, D 0,
/// D 1, a context change, one second later, full-screen on/off), `0xFE` turns the clock back,
/// `0xFF` ends a chunk of output; other bytes are output. Once, at a place the first byte
/// chooses, a password prompt is shown and the input after it is echoed: it never becomes
/// part of a record.
fn framer_script(data: &[u8]) {
    let Some((&first, script)) = data.split_first() else {
        return;
    };
    let mut framer = Framer::new(Context::default(), first & 1 != 0, T0);
    let mut records = Vec::new();
    let mut now = T0;
    let mut chunk: Vec<u8> = Vec::new();
    let mut chunks = 0usize;
    let mut alt = first & 1 != 0;
    let mut commands = 0usize;
    let mut contexts = 0usize;
    let secret_at = usize::from(first >> 1);
    let mut secret_done = false;
    let letter = SECRET_LETTERS
        .iter()
        .copied()
        .find(|letter| !data.contains(letter));
    let mut secret = vec![letter.unwrap_or(b'x'); 12];
    secret.extend_from_slice(b"\r\n");
    let flush = |framer: &mut Framer, chunk: &mut Vec<u8>, now: Millis, out: &mut Vec<Record>| {
        if !chunk.is_empty() {
            framer.data(&chunk[..], now, out);
            chunk.clear();
        }
    };
    for &byte in script {
        if (0xF0..=0xF7).contains(&byte) || byte >= 0xFE {
            flush(&mut framer, &mut chunk, now, &mut records);
        }
        match byte {
            0xF0 => framer.mark(Mark::PromptStart, None, now, &mut records),
            0xF1 => framer.mark(Mark::PromptEnd, None, now, &mut records),
            0xF2 => {
                commands += 1;
                let typed = (commands % 2 == 0).then(|| Typed {
                    text: "ls -la /etc".to_owned(),
                    certain: true,
                });
                framer.mark(Mark::OutputStart, typed, now, &mut records);
            }
            0xF3 => framer.mark(Mark::Finished(Some(0)), None, now, &mut records),
            0xF4 => framer.mark(Mark::Finished(Some(1)), None, now, &mut records),
            0xF5 => {
                contexts += 1;
                let context = Context {
                    pane: (contexts % 3 == 0).then(|| format!("pane {contexts}")),
                    host: Some(format!("web-{}", contexts % 4)),
                    user: (contexts % 2 == 0).then(|| "deploy".to_owned()),
                };
                framer.context(context, now, &mut records);
            }
            0xF6 => now += 1000,
            0xF7 => {
                alt = !alt;
                let switch: &[u8] = if alt { b"\x1b[?1049h" } else { b"\x1b[?1049l" };
                framer.data(switch, now, &mut records);
            }
            0xFE => now = now.saturating_sub(700),
            0xFF => {
                chunks += 1;
                if chunks == secret_at && !secret_done {
                    secret_done = true;
                    framer.data(b"\x18\r\nPassword: ", now, &mut records);
                    framer.data(&secret, now, &mut records);
                }
            }
            _ => chunk.push(byte),
        }
    }
    flush(&mut framer, &mut chunk, now, &mut records);
    if !secret_done {
        framer.data(b"\x18\r\nPassword: ", now, &mut records);
        framer.data(&secret, now, &mut records);
    }
    let failure = (first & 0x80 != 0).then_some("the disk is full");
    framer.finish(now, failure, &mut records);

    let mut last = T0;
    for record in &records {
        assert!(record.at() >= last, "a stamp went back: {records:?}");
        last = record.at();
        let text = match record {
            Record::Command { text, .. } => text.as_str(),
            Record::Output { text, .. } | Record::More { text, .. } => {
                assert!(text.len() < MAX_LINE + 4, "{}", text.len());
                text.as_str()
            }
            Record::Note { text, .. } => text.as_str(),
            Record::Context { value, .. } => value.as_str(),
            Record::End { .. } => "",
        };
        assert!(
            !text
                .chars()
                .any(|c| (c.is_control() && c != '\t' && c != '\n') || c == '\r'),
            "{record:?}"
        );
        if !matches!(record, Record::Command { .. }) {
            assert!(!text.contains('\n'), "{record:?}");
        }
        if let Some(letter) = letter {
            assert!(
                !text.contains(char::from(letter)),
                "the password input was recorded: {records:?}"
            );
        }
    }
    // What is written reads back the same.
    let fits = records.iter().all(|record| match record {
        Record::Command { text, .. } => text.len() < format::MAX_RECORD_TEXT,
        _ => true,
    });
    if fits {
        let log = Log {
            kind: LogKind::Evidence,
            header: format::Header::new(T0, &Context::default()),
            records,
            ended: Some(now.max(last)),
            skipped: 0,
            cut: false,
        };
        let written = format::serialize(&log);
        check_written(&written);
        assert_eq!(format::parse(&written), log, "{written}");
    }
}

/// An evidence log: the input as a file, and as a script for the framer.
pub fn evidence_log(data: &[u8]) {
    read_file(data);
    framer_script(data);
}

/// Redaction. Byte 0: the categories (bit 0 IP, 1 host, 2 user, 3 secret, 4 e-mail, 5 own
/// patterns); up to the first NUL: own patterns, one per line; the rest: text lines. Nothing
/// at all is redacted without a category; with secrets and IP addresses ticked, a password, a
/// token and an address appended to a line never survive.
pub fn redact(data: &[u8]) {
    let Some((&flags, rest)) = data.split_first() else {
        return;
    };
    let (patterns, text) = match rest.iter().position(|byte| *byte == 0) {
        Some(at) => (&rest[..at], &rest[at + 1..]),
        None => (&[][..], rest),
    };
    let sources: Vec<String> = String::from_utf8_lossy(patterns)
        .lines()
        .take(redact::MAX_REDACT_PATTERNS + 2)
        .map(str::to_owned)
        .collect();
    let (custom, errors) = redact::compile_custom(&sources);
    assert!(custom.len() + errors.len() <= redact::MAX_REDACT_PATTERNS);
    let categories: BTreeSet<Category> = Category::ALL
        .into_iter()
        .enumerate()
        .filter(|(bit, _)| flags & (1 << bit) != 0)
        .map(|(_, category)| category)
        .collect();
    let text = String::from_utf8_lossy(text);
    let options = Options {
        categories: categories.clone(),
        custom,
        known_hosts: vec!["db-live-1.example.com".to_owned(), "x".to_owned()],
        known_users: vec!["alice".to_owned(), "root".to_owned()],
    };
    let mut redactor = Redactor::new(options.clone());
    let mut plain = Redactor::new(Options {
        categories: BTreeSet::new(),
        ..options
    });
    // The planted values, made from the input so they vary.
    let word: String = text
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .take(12)
        .map(char::from)
        .collect();
    let password = format!("Pw{word}9");
    let mut token = String::from("ghp_");
    for index in 0..36 {
        let byte = text.as_bytes().get(index).copied().unwrap_or(b'k');
        token.push(char::from(ALPHABET[usize::from(byte) % ALPHABET.len()]));
    }
    let octets: Vec<u8> = text.bytes().chain([7, 8, 9]).take(3).collect();
    let address = format!("10.{}.{}.{}", octets[0], octets[1], octets[2]);
    for line in text.lines() {
        // Nothing is redacted without a category (a search that took too long is redacted
        // whole: fail closed).
        let unchanged = plain.line(line);
        assert!(
            unchanged == line || unchanged == "[REDACTED]",
            "{line:?} → {unchanged:?}"
        );
        let out = redactor.line(line);
        assert!(!out.contains('\n'));
        let planted_line = format!("{line} api_key={password} {token} {address} ");
        let planted = redactor.line(&planted_line);
        let known = |value: &str| line.contains(value);
        if categories.contains(&Category::Secret) {
            if !known(&password) {
                assert!(
                    !planted.contains(&password),
                    "{planted_line:?} → {planted:?}"
                );
            }
            if !known(&token) {
                assert!(!planted.contains(&token), "{planted_line:?} → {planted:?}");
            }
        }
        if categories.contains(&Category::Ip) && !known(&address) {
            assert!(
                !planted.contains(&address),
                "{planted_line:?} → {planted:?}"
            );
        }
    }
    assert!(redactor
        .counts()
        .keys()
        .all(|category| categories.contains(category) || *category == Category::Custom));
}
