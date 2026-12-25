// SPDX-License-Identifier: GPL-3.0-or-later
//! The patterns of rules: plain text or a regular expression, compiled with limits on an engine
//! without backtracking (`regex-automata`'s meta engine with the backtracker and the full DFA
//! switched off: a lazy DFA, the one-pass DFA and the PikeVM, all linear in the length of the
//! text), and the exit code conditions.

use regex_automata::meta::{self, Regex};
use regex_automata::util::syntax;

use super::MAX_PATTERN_CHARS;

/// Largest compiled NFA (and one-pass DFA) of one pattern, in bytes.
pub const NFA_LIMIT: usize = 1 << 20;
/// Largest cache of the lazy DFA of one pattern, in bytes (it starts small and is cleared when
/// full).
pub const CACHE_LIMIT: usize = 1 << 20;
/// Most capture groups whose values a command can use (`{{g1}}` to `{{g9}}`).
pub const MAX_GROUPS: usize = 9;
/// Longest message of a regex error, in characters.
const MAX_ERROR_CHARS: usize = 120;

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
        let started = std::time::Instant::now();
        for source in [r"(a+)+$", r"(.*a){12}", r"^(\w+\s?)*$"] {
            let matcher = compile(source, true, false).unwrap();
            let _ = matcher.regex.is_match(&text);
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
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
