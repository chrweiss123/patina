// SPDX-License-Identifier: GPL-3.0-or-later
//! The broadcast: comparing the outputs of a command of the input line (extracting the
//! output from the raw bytes of a pane, normalising it, grouping, the copied report) and
//! choosing panes by pattern (the filter and the file of saved selections).

use crate::cleantext;
use crate::compare::{self, End, Input, Options, Outcome, Own};
use crate::modules::broadcast::filter::{
    self as broadcast_filter, Facts, LiveFilter, MAX_PATTERNS,
};
use crate::modules::broadcast::saved::{
    self as broadcast_saved, Selection, MAX_HOSTS, MAX_NAME_CHARS, MAX_SELECTIONS,
};
use crate::snippet_scope;

// ---------------------------------------------------------------------------
// Comparing outputs
// ---------------------------------------------------------------------------

/// Longest command taken from the input, in characters.
const MAX_COMMAND_CHARS: usize = 256;

const ALL_OPTIONS: [Options; 4] = [
    Options {
        numbers: false,
        ips: false,
    },
    Options {
        numbers: true,
        ips: false,
    },
    Options {
        numbers: false,
        ips: true,
    },
    Options {
        numbers: true,
        ips: true,
    },
];

fn own() -> Own {
    Own::new(["web01", "web01.example.com", "host", "10.0.0.1"])
}

/// Text the comparison shows or copies: lines without control characters (`\t` allowed
/// where `tab` says so) and without characters that hide or reorder text.
fn check_plain(what: &str, text: &str, tab: bool) {
    if let Some(c) = text.chars().find(|c| {
        (c.is_control() && *c != '\n' && !(tab && *c == '\t')) || cleantext::is_invisible_format(*c)
    }) {
        panic!("{what} holds {c:?}: {text:?}");
    }
}

/// Every code fence of `markdown` is closed again (as CommonMark reads them: a fence of
/// three or more backticks, closed by a line of at least as many backticks and nothing else).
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

/// The checks of an outcome of four panes where panes 1, 2 and 4 had the same bytes (pane 4
/// with other own names: the same bytes are one group even when they name a host).
fn check_outcome(outcome: &Outcome) {
    let grouped: usize = outcome.groups.iter().map(|group| group.members.len()).sum();
    let special: usize = outcome
        .special
        .iter()
        .map(|(_, members)| members.len())
        .sum();
    assert_eq!(
        grouped + special,
        4,
        "every pane is in one place: {outcome:?}"
    );
    let place = |pane| {
        (
            outcome.group_of(pane).map(|group| group.letter.clone()),
            outcome.special_of(pane),
        )
    };
    assert_eq!(place(1), place(2), "equal outputs apart: {outcome:?}");
    assert_eq!(
        place(1),
        place(4),
        "equal outputs with other own names apart: {outcome:?}"
    );
    if let Some(reference) = outcome.groups.first() {
        assert_eq!(reference.first_diff, None);
        assert!(
            outcome
                .groups
                .iter()
                .all(|group| group.members.len() <= reference.members.len()),
            "the reference is not the largest group: {outcome:?}"
        );
    }
    // "Select only outliers": panes of the run, none of the reference, none that did not
    // answer, each once.
    let outliers = compare::outliers(outcome);
    let mut seen = std::collections::HashSet::new();
    for pane in &outliers {
        assert!(seen.insert(*pane), "outlier twice: {outcome:?}");
        assert!(outcome.panes.iter().any(|p| p.pane == *pane));
        assert!(outcome
            .groups
            .first()
            .is_none_or(|reference| reference.members.iter().all(|m| m.pane != *pane)));
        assert_ne!(outcome.special_of(*pane), Some(compare::Special::NoAnswer));
    }
    for group in &outcome.groups {
        assert!(!group.members.is_empty());
        assert!(group.excerpt.len() <= group.lines);
        for line in &group.excerpt {
            check_plain("an excerpt line", line, false);
        }
    }
    for hosts_only in [false, true] {
        let text = compare::report_text(outcome, hosts_only);
        check_plain("the text report", &text, false);
        let markdown = compare::report_markdown(outcome, hosts_only);
        check_plain("the Markdown report", &markdown, false);
        assert!(
            fences_balanced(&markdown),
            "unbalanced fences: {markdown:?}"
        );
    }
}

/// `command` NUL `raw bytes of a pane`: the output extracted, normalised with every
/// combination of the switches, grouped with a copy of itself and other bytes, reported.
pub fn compare_output(data: &[u8]) {
    let (head, raw) = match data.iter().position(|&b| b == 0) {
        Some(at) => (&data[..at], &data[at + 1..]),
        None => (&[][..], data),
    };
    let command: String = String::from_utf8_lossy(head)
        .chars()
        .take(MAX_COMMAND_CHARS)
        .collect();
    let extracted = compare::extract(raw, &command, None);
    let text = &extracted.text;
    check_plain("the extracted output", text, true);
    let compared = if text.is_empty() {
        0
    } else {
        text.split('\n').count()
    };
    assert!(compared <= compare::MAX_LINES);
    assert!(extracted.lines >= compared, "lines counted: {extracted:?}");
    assert!(
        extracted.lines <= compare::MAX_LINES || extracted.cut,
        "lines left out without a note"
    );
    assert!(!text.contains('\r'));
    let own = own();
    for options in ALL_OPTIONS {
        let normal = compare::normalise(text, &own, options);
        assert!(!normal.contains('\r'));
        check_plain("the normalised output", &normal, true);
        assert!(
            normal.len() <= 8 * text.len() + 8,
            "normalising grew {} bytes to {}",
            text.len(),
            normal.len()
        );
        assert_eq!(
            normal.split('\n').count(),
            text.split('\n').count(),
            "the line count changed"
        );
        assert_eq!(
            compare::normalise(&normal, &own, options),
            normal,
            "normalising twice changes it ({options:?}): {text:?}"
        );
    }
    // Two panes with these bytes, one with other bytes (with a label from the input, for the
    // Markdown escaping).
    let other: Vec<u8> = raw.iter().rev().copied().collect();
    let label: String = command.chars().take(64).collect();
    let input = |pane, label: &str, own: Own, bytes: Vec<u8>| Input {
        pane,
        label: label.to_owned(),
        own,
        end: End::Done,
        bytes,
        truncated: false,
        full_screen: false,
        prompt_row: None,
    };
    let inputs = vec![
        input(1, "web01", own.clone(), raw.to_vec()),
        input(2, "web*01 [x]", own.clone(), raw.to_vec()),
        input(3, &label, Own::new(["web03"]), other),
        input(
            4,
            "db02",
            Own::new(["db02.example.org", "10.9.9.9"]),
            raw.to_vec(),
        ),
    ];
    let mut stamp = [0u8; 8];
    for (slot, byte) in stamp.iter_mut().zip(raw.iter().rev()) {
        *slot = *byte;
    }
    let outcome = compare::evaluate(
        7,
        &command,
        u64::from_le_bytes(stamp),
        inputs,
        Options::default(),
    );
    check_outcome(&outcome);
    for options in &ALL_OPTIONS[1..] {
        check_outcome(&outcome.regrouped(*options));
    }
}

// ---------------------------------------------------------------------------
// Choosing panes by pattern
// ---------------------------------------------------------------------------

/// A saved-selections file (input starting with `{`), or a filter (first line) and panes
/// (`host TAB name` per line).
pub fn broadcast_filter(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if text.starts_with('{') {
        saved_selections(text);
    } else {
        filter(text);
    }
}

fn saved_selections(text: &str) {
    let Ok((kept, _dropped)) = broadcast_saved::parse(text) else {
        return;
    };
    assert!(kept.len() <= MAX_SELECTIONS);
    for (index, selection) in kept.iter().enumerate() {
        check_selection(selection);
        assert!(
            !kept[..index]
                .iter()
                .any(|known| broadcast_saved::same_name(&known.name, &selection.name)),
            "two selections named {:?}",
            selection.name
        );
    }
    let again = broadcast_saved::parse(&broadcast_saved::serialize(&kept))
        .expect("what Patina writes reads back");
    assert_eq!(again, (kept, 0), "the file does not read back the same");
}

/// A kept selection keeps every rule.
fn check_selection(selection: &Selection) {
    assert_eq!(
        cleantext::name(&selection.name, MAX_NAME_CHARS).as_deref(),
        Some(selection.name.as_str()),
        "name not clean"
    );
    assert!(!selection.hosts.is_empty() || !selection.patterns.is_empty());
    assert!(selection.hosts.len() <= MAX_HOSTS);
    assert!(selection.patterns.len() <= MAX_PATTERNS);
    for host in &selection.hosts {
        assert_eq!(
            broadcast_saved::clean_host(host).as_deref(),
            Some(host.as_str()),
            "host not clean"
        );
    }
    for pattern in &selection.patterns {
        assert!(
            snippet_scope::pattern_ok(pattern),
            "bad pattern {pattern:?}"
        );
        assert!(!pattern.contains([',', ' ']));
        assert_eq!(*pattern, pattern.to_lowercase());
    }
    assert_eq!(selection.normalised().as_ref(), Some(selection));
}

fn filter(text: &str) {
    let mut lines = text.lines();
    let (patterns, _rejected) = broadcast_filter::parse_patterns(lines.next().unwrap_or(""));
    assert!(patterns.len() <= MAX_PATTERNS);
    for (index, pattern) in patterns.iter().enumerate() {
        assert!(
            snippet_scope::pattern_ok(pattern),
            "bad pattern {pattern:?}"
        );
        assert_eq!(*pattern, pattern.to_lowercase());
        assert!(!patterns[..index].contains(pattern), "{pattern:?} twice");
    }
    for (index, line) in lines.take(64).enumerate() {
        let (raw_host, name) = line.split_once('\t').unwrap_or((line, ""));
        let host = broadcast_saved::clean_host(raw_host);
        let facts = Facts {
            name: name.to_owned(),
            hosts: host.iter().cloned().collect(),
            live: index % 2 == 1,
            labels: vec!["tag:prod".to_owned(), "group:site".to_owned()],
        };
        let shouted = Facts {
            name: name.to_ascii_uppercase(),
            hosts: facts
                .hosts
                .iter()
                .map(|host| host.to_ascii_uppercase())
                .collect(),
            live: facts.live,
            labels: facts.labels.clone(),
        };
        for pattern in &patterns {
            let found = broadcast_filter::matches(pattern, &facts);
            assert_eq!(
                found,
                broadcast_filter::matches(&pattern.to_ascii_uppercase(), &facts),
                "case of {pattern:?} counts"
            );
            assert_eq!(
                found,
                broadcast_filter::matches(pattern, &shouted),
                "case of the pane counts for {pattern:?}"
            );
        }
        assert!(broadcast_filter::passes(&[], LiveFilter::All, &facts));
        let kept = broadcast_filter::passes(&patterns, LiveFilter::All, &facts);
        assert_eq!(
            broadcast_filter::passes(&patterns, LiveFilter::Only, &facts),
            kept && facts.live
        );
        assert_eq!(
            broadcast_filter::passes(&patterns, LiveFilter::Without, &facts),
            kept && !facts.live
        );
        if let Some(host) = &host {
            assert!(
                broadcast_filter::matches("*", &facts),
                "`*` misses {host:?}"
            );
            assert!(
                broadcast_filter::matches(host, &facts),
                "{host:?} does not match itself"
            );
        }
    }
}
