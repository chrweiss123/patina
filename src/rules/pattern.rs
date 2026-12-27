// SPDX-License-Identifier: GPL-3.0-or-later
//! The patterns of rules: plain text or a regular expression, compiled with limits on an engine
//! without backtracking (`regex-automata`'s meta engine with the backtracker and the full DFA
//! switched off: a lazy DFA, the one-pass DFA and the PikeVM, all linear in the length of the
//! text), and the exit code conditions.
//!
//! Linear can still be slow when the lazy DFA gives up and the PikeVM steps through many states
//! for every byte, so a search goes through the text in windows and stops when it took longer
//! than [`SEARCH_LIMIT`]: the rules run on the window's thread, which must not stall. The time
//! is the thread's CPU time (`cpu_time`): a busy machine that gives the thread no CPU for a
//! while does not make a fast pattern fail.

use std::time::Duration;

use crate::cpu_time::CpuInstant;

use regex_automata::meta::{self, Regex};
use regex_automata::util::syntax;
use regex_automata::Input;

use crate::cleantext::cut_bytes;

use super::MAX_PATTERN_CHARS;

/// Largest compiled NFA (and one-pass DFA) of one pattern, in bytes: it bounds the states the
/// PikeVM steps through for every byte.
pub const NFA_LIMIT: usize = 256 << 10;
/// Largest cache of the lazy DFA of one pattern, in bytes (it starts small and is cleared when
/// full).
pub const CACHE_LIMIT: usize = 1 << 20;
/// Most capture groups whose values a command can use (`{{g1}}` to `{{g9}}`).
pub const MAX_GROUPS: usize = 9;
/// Longest message of a regex error, in characters.
const MAX_ERROR_CHARS: usize = 120;
/// Longest raw value taken from a match, in bytes (it is cleaned and cut further before it is
/// used).
pub const MAX_RAW_VALUE_BYTES: usize = 4096;
/// Bytes one step of a search starts matches in; the time is checked between steps.
pub const WINDOW: usize = 2 << 10;
/// Bytes a step also looks at beyond its window: a match that starts in the window and is no
/// longer than this is found whole.
pub const OVERLAP: usize = 2 << 10;
/// Longest CPU time one search may take before it is stopped (checked between windows).
pub const SEARCH_LIMIT: Duration = Duration::from_millis(25);

/// A search took longer than [`SEARCH_LIMIT`] and was stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooSlow;

/// A compiled pattern.
#[derive(Clone, Debug)]
pub struct Matcher {
    regex: Regex,
}

/// Why a pattern cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternError {
    Empty,
    TooLong,
    /// The regex is not valid (one line from the engine).
    Invalid(String),
    /// The regex is over the size limits.
    TooComplex,
}

/// `source` as a regular expression (`regex`) or as plain text (`ignore_case` for both); `^` and
/// `$` match at line ends.
pub fn compile(source: &str, regex: bool, ignore_case: bool) -> Result<Matcher, PatternError> {
    if source.is_empty() {
        return Err(PatternError::Empty);
    }
    if source.chars().count() > MAX_PATTERN_CHARS {
        return Err(PatternError::TooLong);
    }
    let pattern = if regex {
        source.to_owned()
    } else {
        escape(source)
    };
    let syntax = syntax::Config::new()
        .case_insensitive(ignore_case)
        .multi_line(true)
        .crlf(true)
        .unicode(true)
        .utf8(true)
        .nest_limit(64);
    let config = meta::Config::new()
        // No backtracking engine (linear time on any text) and no full DFA (whose build time and
        // memory can explode).
        .backtrack(false)
        .dfa(false)
        .nfa_size_limit(Some(NFA_LIMIT))
        .onepass_size_limit(Some(NFA_LIMIT))
        .hybrid_cache_capacity(CACHE_LIMIT);
    meta::Builder::new()
        .syntax(syntax)
        .configure(config)
        .build(&pattern)
        .map(|regex| Matcher { regex })
        .map_err(|err| {
            if err.size_limit().is_some() {
                PatternError::TooComplex
            } else {
                PatternError::Invalid(crate::cleantext::one_line_max(
                    &err.to_string(),
                    MAX_ERROR_CHARS,
                ))
            }
        })
}

/// Escapes the meta characters of the regex syntax (`\ . + * ? ( ) | [ ] { } ^ $ # & - ~`) and
/// nothing else, so the text matches literally.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '.'
                | '+'
                | '*'
                | '?'
                | '('
                | ')'
                | '|'
                | '['
                | ']'
                | '{'
                | '}'
                | '^'
                | '$'
                | '#'
                | '&'
                | '-'
                | '~'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

impl Matcher {
    /// Explicit capture groups (without the whole match).
    pub fn group_count(&self) -> usize {
        self.regex.captures_len().saturating_sub(1)
    }

    /// The names of the named groups, in order.
    pub fn group_names(&self) -> Vec<String> {
        self.regex
            .group_info()
            .pattern_names(regex_automata::PatternID::ZERO)
            .flatten()
            .map(str::to_owned)
            .collect()
    }

    /// Runs `step` on the windows of `text` until it finds something, the text ends or the
    /// time is up.
    fn windows(
        &self,
        text: &str,
        mut step: impl FnMut(Input<'_>) -> bool,
    ) -> Result<bool, TooSlow> {
        let started = CpuInstant::now();
        let mut start: usize = 0;
        loop {
            let end = floor_boundary(text, start.saturating_add(WINDOW + OVERLAP));
            if step(Input::new(text).span(start..end)) {
                return Ok(true);
            }
            if end >= text.len() {
                return Ok(false);
            }
            if started.elapsed() >= SEARCH_LIMIT {
                return Err(TooSlow);
            }
            start = floor_boundary(text, start + WINDOW);
        }
    }

    /// The first match in `text` with its values: `match` (the whole match), `g1` … `g9` and the
    /// named groups; a group that took part in no match gives `""`. Each value is cut to
    /// [`MAX_RAW_VALUE_BYTES`]. A match longer than [`OVERLAP`] may be cut or missed where one
    /// window ends.
    pub fn find(&self, text: &str) -> Result<Option<Vec<(String, String)>>, TooSlow> {
        let mut caps = self.regex.create_captures();
        if !self.windows(text, |input| {
            self.regex.search_captures(&input, &mut caps);
            // A match that starts where the next window starts and runs into this one's end is
            // cut there: the next window has it whole.
            caps.get_match().is_some_and(|whole| {
                whole.end() < input.end()
                    || input.end() >= text.len()
                    || whole.start() < input.start() + WINDOW
            })
        })? {
            return Ok(None);
        }
        let Some(whole) = caps.get_match() else {
            return Ok(None);
        };
        let value = |index: usize| -> String {
            caps.get_group(index)
                .map(|span| cut_bytes(&text[span.range()], MAX_RAW_VALUE_BYTES).to_owned())
                .unwrap_or_default()
        };
        let mut values = vec![(
            String::from("match"),
            cut_bytes(&text[whole.range()], MAX_RAW_VALUE_BYTES).to_owned(),
        )];
        let names: Vec<Option<&str>> = self
            .regex
            .group_info()
            .pattern_names(regex_automata::PatternID::ZERO)
            .collect();
        for (index, name) in names.iter().enumerate().skip(1) {
            if index <= MAX_GROUPS {
                values.push((format!("g{index}"), value(index)));
            }
            if let Some(name) = name {
                values.push(((*name).to_owned(), value(index)));
            }
        }
        Ok(Some(values))
    }

    /// Whether `text` holds a match.
    pub fn is_match(&self, text: &str) -> Result<bool, TooSlow> {
        self.windows(text, |input| self.regex.is_match(input))
    }

    /// The byte ranges of group `group` (0: the whole match) of every match in `text`, left to
    /// right and not overlapping, at most `max` of them; a match the group took no part in
    /// gives none. Searched in windows like [`Matcher::find`], with the same time limit. A
    /// match cut where a window ends is searched again from its start, so it is found whole
    /// when it is no longer than a window and its overlap; a longer one is cut there, and its
    /// group then runs on to the next white space (for redaction: no tail is left in clear).
    pub fn find_spans(
        &self,
        text: &str,
        group: usize,
        max: usize,
    ) -> Result<Vec<std::ops::Range<usize>>, TooSlow> {
        let started = CpuInstant::now();
        let mut caps = self.regex.create_captures();
        let mut spans = Vec::new();
        let mut start = 0;
        while start <= text.len() && spans.len() < max {
            let end = floor_boundary(text, start.saturating_add(WINDOW + OVERLAP));
            self.regex
                .search_captures(&Input::new(text).span(start..end), &mut caps);
            match caps.get_match() {
                // Cut by the window's end: again from where it starts, in a window of its own.
                Some(whole) if whole.end() == end && end < text.len() && whole.start() > start => {
                    start = whole.start();
                }
                Some(whole) => {
                    let cut = whole.end() == end && end < text.len();
                    let mut stop = whole.end();
                    if let Some(span) = caps.get_group(group) {
                        let mut range = span.range();
                        if cut && range.end == end {
                            range.end = next_space(text, end);
                            stop = stop.max(range.end);
                        }
                        spans.push(range);
                    }
                    start = if stop > whole.start() {
                        stop
                    } else {
                        // An empty match: on to the next character.
                        text[whole.end()..]
                            .chars()
                            .next()
                            .map_or(text.len() + 1, |c| whole.end() + c.len_utf8())
                    };
                }
                None if end >= text.len() => break,
                None => start = floor_boundary(text, start + WINDOW),
            }
            if started.elapsed() >= SEARCH_LIMIT {
                return Err(TooSlow);
            }
        }
        Ok(spans)
    }
}

/// Where the first white space at or after `at` (a char boundary) is, else the end of `text`.
fn next_space(text: &str, at: usize) -> usize {
    text[at..]
        .char_indices()
        .find(|(_, c)| c.is_whitespace())
        .map_or(text.len(), |(offset, _)| at + offset)
}

/// `at`, or the char boundary of `text` right before it (at most its length).
fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl ExitCond {
    /// Whether the exit code `code` meets the condition.
    pub fn holds(self, code: i32) -> bool {
        match self {
            ExitCond::Eq(want) => code == want,
            ExitCond::Ne(other) => code != other,
            ExitCond::Range(low, high) => (low..=high).contains(&code),
        }
    }
}

/// A condition on the exit code of a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitCond {
    Eq(i32),
    Ne(i32),
    /// Both ends included.
    Range(i32, i32),
}

/// `"0"`, `"!=0"` or `"1-5"` (low ≤ high), numbers 0..=255; blanks around the parts are allowed.
pub fn parse_exit(text: &str) -> Option<ExitCond> {
    let number = |part: &str| -> Option<i32> {
        let part = part.trim();
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse().ok().filter(|code| (0..=255).contains(code))
    };
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("!=") {
        return number(rest).map(ExitCond::Ne);
    }
    if let Some((low, high)) = text.split_once('-') {
        let (low, high) = (number(low)?, number(high)?);
        return (low <= high).then_some(ExitCond::Range(low, high));
    }
    number(text).map(ExitCond::Eq)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_patterns_match_literally() {
        let matcher = compile("a.b (x)*", false, false).unwrap();
        assert!(matcher.regex.is_match("say a.b (x)* now"));
        assert!(!matcher.regex.is_match("aXb (x)"));
        assert_eq!(matcher.group_count(), 0);
        let all = "\\.+*?()|[]{}^$#&-~ plain";
        assert!(compile(all, false, false).unwrap().regex.is_match(all));
    }

    #[test]
    fn case_and_line_anchors() {
        let matcher = compile("error", false, true).unwrap();
        assert!(matcher.regex.is_match("An ERROR happened"));
        let anchored = compile("^done$", true, false).unwrap();
        assert!(anchored.regex.is_match("first\ndone\nlast"));
        assert!(anchored.regex.is_match("first\r\ndone\r\nlast"));
        assert!(!anchored.regex.is_match("not done yet"));
    }

    #[test]
    fn groups_are_counted_and_named() {
        let matcher = compile(r"unit (?P<unit>\S+) (\d+)", true, false).unwrap();
        assert_eq!(matcher.group_count(), 2);
        assert_eq!(matcher.group_names(), ["unit"]);
    }

    #[test]
    fn bad_patterns_are_refused() {
        assert_eq!(compile("", true, false).unwrap_err(), PatternError::Empty);
        assert_eq!(
            compile(&"a".repeat(MAX_PATTERN_CHARS + 1), false, false).unwrap_err(),
            PatternError::TooLong
        );
        assert!(compile(&"ä".repeat(MAX_PATTERN_CHARS), false, false).is_ok());
        assert_eq!(
            compile("(a{1000}){1000}", true, false).unwrap_err(),
            PatternError::TooComplex
        );
        match compile("(", true, false).unwrap_err() {
            PatternError::Invalid(message) => {
                assert!(!message.contains('\n'), "{message}");
                assert!(message.chars().count() <= MAX_ERROR_CHARS + 1, "{message}");
            }
            other => panic!("{other:?}"),
        }
        // Look-around and back-references do not exist in a linear-time engine.
        assert!(matches!(
            compile(r"(a)\1", true, false),
            Err(PatternError::Invalid(_))
        ));
    }

    #[test]
    fn slow_patterns_for_backtrackers_stay_fast() {
        let text = format!("{}!", "a".repeat(100_000));
        let started = CpuInstant::now();
        for source in [r"(a+)+$", r"(.*a){12}", r"^(\w+\s?)*$"] {
            let matcher = compile(source, true, false).unwrap();
            let _ = matcher.regex.is_match(&text);
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn find_gives_the_match_and_the_groups() {
        let matcher = compile(r"unit (?P<unit>\S+)( failed)?", true, false).unwrap();
        let values = matcher.find("x\nunit nginx.service ok").unwrap().unwrap();
        assert_eq!(
            values,
            [
                ("match".to_owned(), "unit nginx.service".to_owned()),
                ("g1".to_owned(), "nginx.service".to_owned()),
                ("unit".to_owned(), "nginx.service".to_owned()),
                ("g2".to_owned(), String::new()),
            ]
        );
        assert_eq!(matcher.find("nothing here"), Ok(None));
        let long = compile("a+", true, false).unwrap();
        let text = "a".repeat(MAX_RAW_VALUE_BYTES * 2);
        assert_eq!(
            long.find(&text).unwrap().unwrap()[0].1.len(),
            MAX_RAW_VALUE_BYTES
        );
        assert_eq!(long.is_match("baab"), Ok(true));
        assert_eq!(long.is_match("b"), Ok(false));
    }

    #[test]
    fn matches_are_found_across_windows() {
        // A match right where a window ends, and one far into the text; `^` does not match in
        // the middle of a line where a window starts.
        for at in [WINDOW - 3, WINDOW, 3 * WINDOW + 17, 200_000] {
            let text = format!("{}\nunit ä-{at} failed\n", "x".repeat(at));
            let matcher = compile(r"^unit (\S+) failed$", true, false).unwrap();
            let values = matcher.find(&text).unwrap().expect("found");
            assert_eq!(values[1], ("g1".to_owned(), format!("ä-{at}")), "{at}");
            assert_eq!(matcher.is_match(&text), Ok(true));
        }
        let text = format!("{}unit x failed", "y".repeat(WINDOW));
        let anchored = compile(r"^unit", true, false).unwrap();
        assert_eq!(anchored.is_match(&text), Ok(false));
        // A match that starts just before the end of the first window and runs past it is
        // taken whole, not cut where that window ends.
        let unanchored = compile(r"host=(\S+)", true, false).unwrap();
        for at in [
            WINDOW + OVERLAP - 8,
            WINDOW + OVERLAP - 5,
            WINDOW + OVERLAP - 1,
        ] {
            let text = format!("{} host=web1234567 down", "x".repeat(at));
            let values = unanchored.find(&text).unwrap().expect("found");
            assert_eq!(
                values[1],
                ("g1".to_owned(), "web1234567".to_owned()),
                "{at}"
            );
        }
        // Multi-byte characters where windows end.
        let text = "ä".repeat(3 * WINDOW);
        assert_eq!(compile("b", false, false).unwrap().find(&text), Ok(None));
    }

    #[test]
    fn a_search_that_takes_too_long_is_stopped() {
        // Thousands of states for every byte: the lazy DFA gives up and the PikeVM is slow.
        let matcher = compile(r"([a-z]*a[a-z]{2000}[^a-z])", true, false).unwrap();
        let text = "a".repeat(super::super::engine::MAX_SCAN_BYTES);
        for search in 0..2 {
            let started = CpuInstant::now();
            let result = if search == 0 {
                matcher.find(&text).map(|found| found.is_some())
            } else {
                matcher.is_match(&text)
            };
            let took = started.elapsed();
            // Debug builds are slow: the limit plus a window or two, never the whole text (CPU
            // time: the work, not the wait for a CPU on a busy machine).
            assert!(took < Duration::from_secs(3), "{took:?}");
            assert_eq!(result, Err(TooSlow));
        }
        // The pattern of the report no longer fits in the limits.
        assert_eq!(
            compile(r"([a-z]*a[a-z]{15000})", true, false).unwrap_err(),
            PatternError::TooComplex
        );
    }

    #[test]
    fn find_spans_gives_every_match_or_its_group() {
        let matcher = compile(r"key=(\w+)|(x)", true, false).unwrap();
        let text = "key=a1 x key=ä b key=z";
        assert_eq!(
            matcher.find_spans(text, 0, 10),
            Ok(vec![0..6, 7..8, 9..15, 18..23])
        );
        // The group: matches it took no part in give nothing.
        assert_eq!(
            matcher.find_spans(text, 1, 10),
            Ok(vec![4..6, 13..15, 22..23])
        );
        assert_eq!(matcher.find_spans(text, 0, 2), Ok(vec![0..6, 7..8]));
        assert_eq!(matcher.find_spans("nothing", 0, 10), Ok(vec![]));
        // Empty matches move on by one character, also over multi-byte ones.
        let empty = compile(r"y*", true, false).unwrap();
        assert_eq!(empty.find_spans("äy", 0, 10), Ok(vec![0..0, 2..3, 3..3]));
        // A match where a window ends is found whole, and so is one in a later window.
        let x = "x".repeat(WINDOW - 1);
        let text = format!("{x}ab{x}{x}ab");
        let spans = compile("ab", false, false)
            .unwrap()
            .find_spans(&text, 0, usize::MAX)
            .unwrap();
        let second = 3 * WINDOW - 1;
        assert_eq!(spans, [WINDOW - 1..WINDOW + 1, second..second + 2]);
        // A match the window's end cuts is searched again from its start and found whole.
        let password = compile(r"password=(\S+)", true, false).unwrap();
        let text = format!("{}password={}", "x ".repeat(2035), "v".repeat(100));
        let spans = password.find_spans(&text, 1, usize::MAX).unwrap();
        assert_eq!((spans.len(), spans[0].clone()), (1, 4079..text.len()));
        // One longer than a window and its overlap: its group runs on to the next blank.
        let long = format!("password={} next", "v".repeat(2 * (WINDOW + OVERLAP)));
        let spans = password.find_spans(&long, 1, usize::MAX).unwrap();
        assert_eq!((spans.len(), spans[0].clone()), (1, 9..long.len() - 5));
        // Too slow: stopped.
        let slow = compile(r"([a-z]*a[a-z]{2000}[^a-z])", true, false).unwrap();
        let text = "a".repeat(super::super::engine::MAX_SCAN_BYTES);
        assert_eq!(slow.find_spans(&text, 0, 10), Err(TooSlow));
    }

    #[test]
    fn exit_conditions_hold() {
        assert!(ExitCond::Eq(0).holds(0) && !ExitCond::Eq(0).holds(1));
        assert!(ExitCond::Ne(0).holds(2) && !ExitCond::Ne(0).holds(0));
        assert!(ExitCond::Range(1, 5).holds(5) && !ExitCond::Range(1, 5).holds(6));
    }

    #[test]
    fn exit_conditions() {
        for (text, expected) in [
            ("0", Some(ExitCond::Eq(0))),
            (" != 1 ", Some(ExitCond::Ne(1))),
            ("1-5", Some(ExitCond::Range(1, 5))),
            ("2 - 2", Some(ExitCond::Range(2, 2))),
            ("255", Some(ExitCond::Eq(255))),
            ("5-1", None),
            ("256", None),
            ("-1", None),
            ("!=", None),
            ("", None),
            ("1-", None),
            ("+1", None),
            ("0001", None),
            ("1-2-3", None),
        ] {
            assert_eq!(parse_exit(text), expected, "{text:?}");
        }
    }
}
