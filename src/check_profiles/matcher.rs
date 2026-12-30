// SPDX-License-Identifier: GPL-3.0-or-later
//! The patterns of check profiles: regular expressions compiled like the patterns of rules
//! (`rules::pattern`): `regex-automata`'s meta engine without the backtracker and the full DFA,
//! so a search is linear in the length of the text, with small size limits. A profile's
//! patterns match one line of the output at a time; lines are cut before they are searched (see
//! `rules.rs`), and the work on one output is bounded by [`Budget`].

use std::time::Duration;

use regex_automata::meta::{self, Regex};
use regex_automata::util::captures::Captures;
use regex_automata::util::syntax;

use crate::cpu_time::CpuInstant;
use crate::i18n::{fill, tr};

/// Longest pattern, in characters.
pub const MAX_PATTERN_CHARS: usize = 400;
/// Largest compiled NFA (and one-pass DFA) of one pattern, in bytes.
const NFA_LIMIT: usize = 64 << 10;
/// Largest cache of the lazy DFA of one pattern, in bytes.
const CACHE_LIMIT: usize = 256 << 10;
/// Most matches of one pattern that are taken from one line.
pub const MAX_MATCHES_PER_LINE: usize = 64;

/// A compiled pattern.
#[derive(Clone, Debug)]
pub struct Pattern {
    regex: Regex,
}

/// A match of a [`Pattern`] in a line, with its groups.
pub struct Found<'a> {
    line: &'a str,
    caps: Captures,
}

impl Found<'_> {
    /// The text of the group `name` (`None` when the pattern has no such group or it took no
    /// part in the match).
    pub fn group(&self, name: &str) -> Option<&str> {
        self.caps
            .get_group_by_name(name)
            .and_then(|span| self.line.get(span.range()))
    }

    /// The text of group `index` (0: the whole match).
    pub fn index(&self, index: usize) -> Option<&str> {
        self.caps
            .get_group(index)
            .and_then(|span| self.line.get(span.range()))
    }
}

/// Compiles `source`; the error is a sentence for the warnings of a profile file.
pub fn compile(source: &str) -> Result<Pattern, String> {
    if source.is_empty() {
        return Err(tr("The pattern is empty.").to_owned());
    }
    if source.chars().count() > MAX_PATTERN_CHARS {
        return Err(fill(
            tr("The pattern is longer than {count} characters."),
            &[("count", &MAX_PATTERN_CHARS.to_string())],
        ));
    }
    let syntax = syntax::Config::new()
        .multi_line(true)
        .crlf(true)
        .unicode(true)
        .utf8(true)
        .nest_limit(32);
    let config = meta::Config::new()
        .backtrack(false)
        .dfa(false)
        .nfa_size_limit(Some(NFA_LIMIT))
        .onepass_size_limit(Some(NFA_LIMIT))
        .hybrid_cache_capacity(CACHE_LIMIT);
    meta::Builder::new()
        .syntax(syntax)
        .configure(config)
        .build(source)
        .map(|regex| Pattern { regex })
        .map_err(|err| {
            if err.size_limit().is_some() {
                tr("The pattern is too complex.").to_owned()
            } else {
                fill(
                    tr("The pattern is not valid: {error}"),
                    &[(
                        "error",
                        &crate::cleantext::one_line_max(&err.to_string(), 120),
                    )],
                )
            }
        })
}

impl Pattern {
    /// Whether `line` holds a match.
    pub fn is_match(&self, line: &str) -> bool {
        self.regex.is_match(line)
    }

    /// The first match in `line`.
    pub fn find<'a>(&self, line: &'a str) -> Option<Found<'a>> {
        let mut caps = self.regex.create_captures();
        self.regex.captures(line, &mut caps);
        caps.is_match().then_some(Found { line, caps })
    }

    /// The matches in `line`, left to right and not overlapping, at most
    /// [`MAX_MATCHES_PER_LINE`].
    pub fn find_all<'a>(&self, line: &'a str) -> Vec<Found<'a>> {
        self.regex
            .captures_iter(line)
            .take(MAX_MATCHES_PER_LINE)
            .map(|caps| Found { line, caps })
            .collect()
    }

    /// Whether the pattern has a group called `name`.
    pub fn has_group(&self, name: &str) -> bool {
        self.regex
            .group_info()
            .to_index(regex_automata::PatternID::ZERO, name)
            .is_some()
    }

    /// The number of explicit groups (without the whole match).
    pub fn group_count(&self) -> usize {
        self.regex.captures_len().saturating_sub(1)
    }
}

/// The CPU time one output may take to read (all patterns of one check together). The tests run
/// unoptimised builds on loaded machines: they get 20 times as much, the limit itself is tested
/// with `Budget::new`.
pub const OUTPUT_BUDGET: Duration = Duration::from_millis(if cfg!(test) { 5000 } else { 250 });

/// A limit on the CPU time of the work on one output, checked between lines.
pub struct Budget {
    started: CpuInstant,
    limit: Duration,
}

impl Budget {
    pub fn new(limit: Duration) -> Self {
        Self {
            started: CpuInstant::now(),
            limit,
        }
    }

    /// Whether the time is up.
    pub fn spent(&self) -> bool {
        self.started.elapsed() >= self.limit
    }
}
