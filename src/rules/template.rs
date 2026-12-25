// SPDX-License-Identifier: GPL-3.0-or-later
//! The placeholders in the commands of rules: `{{host}}`, `{{user}}`, `{{exit}}`, `{{match}}`,
//! `{{g1}}` … `{{g9}}` and the named groups of a regex.
//!
//! Patina puts each value into the command as one single-quoted shell word. That is only safe
//! where a word of the shell starts: outside any quotes, not after a backslash and not after a
//! `$` (`$'…'` would read escapes). The lexer here follows the quoting rules of a POSIX shell to
//! find out where each placeholder stands; a command whose quotes are not closed is refused (the
//! shell would wait for more).

use crate::snippets::{segments, Segment};

use super::check::Problem;
use super::MAX_COMMAND_BYTES;

/// The placeholders every rule of a pane offers (`exit` and `match` depend on the trigger).
pub const BUILTINS: [&str; 4] = ["host", "user", "exit", "match"];
/// Most distinct placeholders in one command.
pub const MAX_PLACEHOLDERS: usize = 12;

/// Where a placeholder stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// Where a shell word may start: the value can be quoted safely.
    Unquoted,
    /// Inside quotes or backticks, or right after a `$`.
    Quoted,
    /// Right after a backslash.
    Escaped,
}

/// The state of the lexer between two characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Unquoted,
    /// `'…'`: no escapes.
    Single,
    /// `"…"`: a backslash escapes the next character.
    Double,
    /// `$'…'`: a backslash escapes the next character.
    AnsiC,
    /// `` `…` ``: a backslash escapes the next character.
    Backtick,
}

/// The lexer, fed with the literal text between placeholders.
struct Lexer {
    state: State,
    /// A backslash waits for its character.
    escaped: bool,
    /// The last character was an unquoted, unescaped `$`.
    dollar: bool,
}

impl Lexer {
    fn feed(&mut self, text: &str) {
        for c in text.chars() {
            let dollar = std::mem::take(&mut self.dollar);
            if std::mem::take(&mut self.escaped) {
                continue;
            }
            match (self.state, c) {
                (State::Single, '\'') => self.state = State::Unquoted,
                (State::Single, _) => {}
                (_, '\\') => self.escaped = true,
                (State::Unquoted, '\'') if dollar => self.state = State::AnsiC,
                (State::Unquoted, '\'') => self.state = State::Single,
                (State::Unquoted, '"') => self.state = State::Double,
                (State::Unquoted, '`') => self.state = State::Backtick,
                (State::Unquoted, '$') => self.dollar = true,
                (State::Double, '"') | (State::AnsiC, '\'') | (State::Backtick, '`') => {
                    self.state = State::Unquoted;
                }
                _ => {}
            }
        }
    }

    /// The context of a placeholder at this point; the placeholder then counts as a word.
    fn placeholder(&mut self) -> Context {
        let dollar = std::mem::take(&mut self.dollar);
        if std::mem::take(&mut self.escaped) {
            Context::Escaped
        } else if self.state != State::Unquoted || dollar {
            Context::Quoted
        } else {
            Context::Unquoted
        }
    }

    /// Whether the text may end here (no open quote, no backslash at the end).
    fn closed(&self) -> bool {
        self.state == State::Unquoted && !self.escaped
    }
}

/// The placeholders of a one-line command in order, each with the context it stands in; `Err`
/// when a quote is still open at the end (or the text ends in a backslash).
pub fn placeholder_contexts(text: &str) -> Result<Vec<(String, Context)>, ()> {
    let mut lexer = Lexer {
        state: State::Unquoted,
        escaped: false,
        dollar: false,
    };
    let mut found = Vec::new();
    for segment in segments(text) {
        match segment {
            Segment::Text(text) => lexer.feed(&text),
            Segment::Placeholder(name) => {
                let context = lexer.placeholder();
                found.push((name, context));
            }
        }
    }
    if lexer.closed() {
        Ok(found)
    } else {
        Err(())
    }
}

/// Whether `name` is reserved for Patina's own values (a regex group must not take it).
pub fn reserved(name: &str) -> bool {
    BUILTINS.contains(&name) || group_number(name).is_some()
}

/// `g1` … `g9` → 1 … 9.
pub fn group_number(name: &str) -> Option<usize> {
    let digit = name.strip_prefix('g')?;
    let number: usize = (digit.len() == 1).then(|| digit.parse().ok())??;
    (1..=9).contains(&number).then_some(number)
}

/// Checks the command of a "suggest" or "run" action: one line, no control characters, at most
/// 1024 bytes, quotes closed, at most 12 placeholders, each one `known` and outside quotes.
pub fn check(text: &str, known: &dyn Fn(&str) -> bool) -> Result<(), Problem> {
    if text.contains(['\n', '\r']) {
        return Err(Problem::CommandMultiLine);
    }
    if text.chars().any(char::is_control) {
        return Err(Problem::CommandControl);
    }
    if text.len() > MAX_COMMAND_BYTES {
        return Err(Problem::CommandTooLong);
    }
    let found = placeholder_contexts(text).map_err(|()| Problem::UnclosedQuote)?;
    let mut names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    if names.len() > MAX_PLACEHOLDERS {
        return Err(Problem::TooManyPlaceholders);
    }
    for (name, context) in &found {
        if !known(name) {
            return Err(Problem::PlaceholderUnknown(name.clone()));
        }
        if *context != Context::Unquoted {
            return Err(Problem::PlaceholderQuoted(name.clone()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contexts(text: &str) -> Result<Vec<Context>, ()> {
        placeholder_contexts(text).map(|found| found.into_iter().map(|(_, c)| c).collect())
    }

    #[test]
    fn placeholders_outside_quotes_are_unquoted() {
        use Context::*;
        assert_eq!(contexts("ls {{g1}}"), Ok(vec![Unquoted]));
        assert_eq!(contexts("echo \"a\" {{g1}}"), Ok(vec![Unquoted]));
        assert_eq!(contexts("echo 'it''s' {{g1}}"), Ok(vec![Unquoted]));
        assert_eq!(contexts("echo \\\"{{g1}}"), Ok(vec![Unquoted]));
        assert_eq!(contexts("a={{g1}} b{{g2}}"), Ok(vec![Unquoted, Unquoted]));
        assert_eq!(
            contexts("echo $x {{g1}} $(true) {{g2}}"),
            Ok(vec![Unquoted, Unquoted])
        );
        assert_eq!(contexts("{{ host }}"), Ok(vec![Unquoted]));
    }

    #[test]
    fn placeholders_in_quotes_or_after_a_backslash_are_refused() {
        use Context::*;
        assert_eq!(contexts("ls \"{{g1}}\""), Ok(vec![Quoted]));
        assert_eq!(contexts("ls '{{g1}}'"), Ok(vec![Quoted]));
        assert_eq!(contexts("ls `{{g1}}`"), Ok(vec![Quoted]));
        assert_eq!(contexts("ls $'{{g1}}'"), Ok(vec![Quoted]));
        assert_eq!(contexts("ls ${{g1}}"), Ok(vec![Quoted]));
        assert_eq!(contexts("ls \\{{g1}}"), Ok(vec![Escaped]));
        assert_eq!(contexts("ls \"a\\\"{{g1}}\""), Ok(vec![Quoted]));
        assert_eq!(contexts("ls $'a\\'{{g1}}'"), Ok(vec![Quoted]));
    }

    #[test]
    fn open_quotes_are_found() {
        assert_eq!(contexts("echo \"x"), Err(()));
        assert_eq!(contexts("echo 'x"), Err(()));
        assert_eq!(contexts("echo `x"), Err(()));
        assert_eq!(contexts("echo x\\"), Err(()));
        assert_eq!(contexts("echo 'a\\' b"), Ok(vec![]));
        assert_eq!(contexts("echo \"a\\\" b"), Err(()));
        assert_eq!(contexts("echo 'a' \"b\" `c` $'d'"), Ok(vec![]));
    }

    #[test]
    fn reserved_names() {
        for name in ["host", "user", "exit", "match", "g1", "g9"] {
            assert!(reserved(name), "{name}");
        }
        for name in ["g0", "g10", "g", "unit", "Host", "g01"] {
            assert!(!reserved(name), "{name}");
        }
        assert_eq!(group_number("g3"), Some(3));
    }

    #[test]
    fn the_command_check() {
        let known = |name: &str| BUILTINS.contains(&name);
        assert_eq!(check("ls {{host}}", &known), Ok(()));
        assert_eq!(check("ls\nrm", &known), Err(Problem::CommandMultiLine));
        assert_eq!(check("ls\u{1b}[1m", &known), Err(Problem::CommandControl));
        assert_eq!(check("ls \t x", &known), Err(Problem::CommandControl));
        assert_eq!(
            check(&"x".repeat(MAX_COMMAND_BYTES + 1), &known),
            Err(Problem::CommandTooLong)
        );
        assert_eq!(check("echo \"x", &known), Err(Problem::UnclosedQuote));
        assert_eq!(
            check("ls {{unit}}", &known),
            Err(Problem::PlaceholderUnknown("unit".into()))
        );
        assert_eq!(
            check("ls '{{host}}'", &known),
            Err(Problem::PlaceholderQuoted("host".into()))
        );
        let many: String = (0..13).map(|i| format!("{{{{p{i}}}}} ")).collect();
        assert_eq!(check(&many, &|_| true), Err(Problem::TooManyPlaceholders));
        let twelve: String = (0..12)
            .map(|i| format!("{{{{p{i}}}}} {{{{p{i}}}}} "))
            .collect();
        assert_eq!(check(&twelve, &|_| true), Ok(()));
    }
}
