// SPDX-License-Identifier: GPL-3.0-or-later
//! Case files (`case/`): reading and checking a file (also one changed by hand), the entries
//! written back, an entry appended, the exports.

use std::collections::BTreeSet;

use crate::modules::case::file::export::{self, Format};
use crate::modules::case::file::{self as case as case, Draft, Kind};
use crate::modules::case::evidence::redact::{self, Category};

/// 2026-12-25T10:00:00Z: when the appended entry is made.
const T0: u64 = 1_798_192_800_000;

/// A case file's text: reading never panics and is deterministic; the entries before the first
/// broken one are an intact chain that writes back to lines that read the same; without a break
/// every line was an entry; an entry appended to an intact case keeps it intact; both exports
/// render (the JSON one is JSON, with the same head hash) and redacting everything leaves no
/// host or user of the case in them.
pub fn case_file(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let read = case::read(&text);
    assert_eq!(read, case::read(&text), "deterministic");
    assert!(read.entries.len() <= case::MAX_ENTRIES);
    if let Some(broken) = read.broken {
        assert_eq!(broken.entry, read.entries.len() + 1);
    } else {
        assert_eq!(read.entries.len(), text.lines().count());
        assert!(text.is_empty() || text.ends_with('\n'));
    }
    // What was accepted writes back to a file that reads the same and is intact.
    let written: String = read
        .entries
        .iter()
        .map(|entry| entry.to_line() + "\n")
        .collect();
    let again = case::read(&written);
    assert_eq!(again.entries, read.entries);
    if !read.entries.is_empty() {
        assert!(again.intact(), "{:?}", again.broken);
        for line in written.lines() {
            assert!(line.len() <= case::MAX_LINE);
            assert!(!line.chars().any(|c| c.is_control()));
        }
    }
    // An entry made of the input appended to the accepted entries keeps the chain.
    if read.entries.len() < case::MAX_ENTRIES {
        let kinds = Kind::ALL;
        let draft = Draft {
            kind: Some(kinds[data.len() % kinds.len()]),
            pane: text.chars().take(300).collect(),
            host: text.chars().rev().take(40).collect(),
            title: text.chars().take(5000).collect(),
            text: text.to_string(),
            exit: data.first().map(|b| i32::from(*b) - 128),
            ..Draft::default()
        };
        let id = read
            .entries
            .first()
            .map_or("FUZZ", |entry| entry.case.as_str());
        let next = case::next_entry(id, read.entries.last(), &draft, T0);
        let appended = format!("{written}{}\n", next.to_line());
        let case = case::read(&appended);
        assert!(case.intact(), "{:?}", case.broken);
        assert_eq!(case.head(), next.hash);
        assert_eq!(case.entries.last(), Some(&next));
    }
    // The exports.
    for format in [Format::Markdown, Format::Json] {
        let plain = export::render(&read, format, redact::Options::default(), T0);
        if format == Format::Json {
            let value: serde_json::Value = serde_json::from_str(&plain.text).expect("JSON");
            assert_eq!(value["head"], read.head());
        }
    }
    let all = redact::Options {
        categories: Category::ALL.into_iter().collect::<BTreeSet<_>>(),
        ..redact::Options::default()
    };
    let hidden = export::render(&read, Format::Json, all, T0);
    let value: serde_json::Value = serde_json::from_str(&hidden.text).expect("JSON");
    for (entry, shown) in read
        .entries
        .iter()
        .zip(value["entries"].as_array().expect("list"))
    {
        // The case's own hosts and users (names of valid characters) never stay in their field.
        let host = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
        let user = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if !entry.host.is_empty() && entry.host.chars().all(host) {
            assert_ne!(shown["host"], entry.host.as_str());
        }
        if !entry.user.is_empty() && entry.user.chars().all(user) {
            assert_ne!(shown["user"], entry.user.as_str());
        }
        // An export that redacted something carries no hashes (they would give the redacted
        // values away); one that redacted nothing carries every hash.
        if value["head"].as_str().is_none_or(str::is_empty) {
            assert!(shown["hash"].is_null(), "{shown}");
        } else {
            assert_eq!(shown["hash"], entry.hash.as_str());
        }
    }
}
