// SPDX-License-Identifier: GPL-3.0-or-later
//! The placeholders in the commands of rules: `{{host}}`, `{{user}}`, `{{exit}}`, `{{match}}`,
//! `{{g1}}` … `{{g9}}` and the named groups of a regex.
//!
//! Patina puts each value into the command as one single-quoted shell word. That is only safe
//! where a word of the shell starts: outside any quotes, not after a backslash and not after a
//! `$` (`$'…'` would read escapes). The lexer here follows the quoting rules of a POSIX shell to
//! find out where each placeholder stands; a command whose quotes are not closed is refused (the
//! shell would wait for more).

use std::collections::BTreeMap;

use crate::cleantext::is_hidden;
use crate::snippets::{segments, Segment};

use super::check::Problem;
use super::MAX_COMMAND_BYTES;

/// The placeholders every rule of a pane offers (`exit` and `match` depend on the trigger).
pub const BUILTINS: [&str; 4] = ["host", "user", "exit", "match"];
/// Most distinct placeholders in one command.
pub const MAX_PLACEHOLDERS: usize = 12;
/// Longest value that goes into a command, in characters.
pub const MAX_VALUE_CHARS: usize = 256;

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
    if text.chars().any(is_hidden) {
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

/// The raw values of a firing, by placeholder name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Values(pub BTreeMap<String, String>);

/// A value as it may go into a command: control characters (tabs and line breaks too) and
/// invisible format characters removed, at most [`MAX_VALUE_CHARS`] characters. `true`:
/// something was removed or cut.
pub fn clean_value(raw: &str) -> (String, bool) {
    let mut out = String::with_capacity(raw.len().min(MAX_VALUE_CHARS * 4));
    let mut changed = false;
    let mut count = 0;
    for c in raw.chars() {
        if is_hidden(c) {
            changed = true;
        } else if count == MAX_VALUE_CHARS {
            changed = true;
            break;
        } else {
            out.push(c);
            count += 1;
        }
    }
    (out, changed)
}

/// POSIX single quoting: the value between `'`, every `'` in it as `'\''`. Always quoted, an
/// empty value too (`''`).
pub fn shell_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for c in value.chars() {
        if c == '\'' {
            out += "'\\''";
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// A piece of a rendered command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// Text of the rule.
    Text(String),
    /// A value from the event, quoted.
    Value { name: String, quoted: String },
}

/// A command with its values put in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendered {
    pub command: String,
    pub parts: Vec<Part>,
    /// A value was cleaned or cut.
    pub changed: bool,
    /// A value holds `\` or `!` (fish and csh read those differently inside single quotes).
    pub unusual: bool,
}

/// Why a command cannot be rendered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderError {
    /// A placeholder has no value.
    Unknown,
    /// A placeholder stands inside quotes, after a backslash or after a `$`.
    Quoted,
    /// The text has a control character or a line break.
    Control,
    /// A quote is still open at the end.
    Unclosed,
    /// The command is longer than a pane takes at once.
    TooLong,
}

/// The command for `template` with `values`: each placeholder becomes the quoted, cleaned value.
/// The quoting context is checked again (a template from an old file, a snippet or a plugin is
/// not trusted), and so is the length of the result.
pub fn render(template: &str, values: &Values) -> Result<Rendered, RenderError> {
    if template.chars().any(is_hidden) {
        return Err(RenderError::Control);
    }
    let mut lexer = Lexer {
        state: State::Unquoted,
        escaped: false,
        dollar: false,
    };
    let mut rendered = Rendered {
        command: String::with_capacity(template.len()),
        parts: Vec::new(),
        changed: false,
        unusual: false,
    };
    for segment in segments(template) {
        match segment {
            Segment::Text(text) => {
                lexer.feed(&text);
                rendered.command += &text;
                rendered.parts.push(Part::Text(text));
            }
            Segment::Placeholder(name) => {
                if lexer.placeholder() != Context::Unquoted {
                    return Err(RenderError::Quoted);
                }
                let Some(raw) = values.0.get(&name) else {
                    return Err(RenderError::Unknown);
                };
                let (clean, changed) = clean_value(raw);
                let quoted = shell_quote(&clean);
                rendered.changed |= changed;
                rendered.unusual |= clean.contains(['\\', '!']);
                rendered.command += &quoted;
                rendered.parts.push(Part::Value { name, quoted });
            }
        }
        if rendered.command.len() > crate::plugin::api::MAX_SEND {
            return Err(RenderError::TooLong);
        }
    }
    if !lexer.closed() {
        return Err(RenderError::Unclosed);
    }
    Ok(rendered)
}

/// Reads one shell word the way `sh` does for the quoting used here (`'…'`, `\x` and plain
/// characters that need no quotes); `None` when it is not exactly one such word.
#[cfg(any(test, fuzzing))]
pub fn unquote_word(word: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => loop {
                match chars.next()? {
                    '\'' => break,
                    c => out.push(c),
                }
            },
            '\\' => out.push(chars.next()?),
            c if c.is_alphanumeric() || "_-./,:@+%=".contains(c) => out.push(c),
            _ => return None,
        }
    }
    Some(out)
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
        assert_eq!(check("ls \u{202E}x", &known), Err(Problem::CommandControl));
    }

    fn values(list: &[(&str, &str)]) -> Values {
        Values(
            list.iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        )
    }

    #[test]
    fn values_are_quoted_for_the_shell() {
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
        for value in [
            "$(rm -rf ~)",
            "`x`",
            "a'b\"c",
            ";|&<>*?[]{}~#",
            "grüße 🌍",
            "",
            "''",
            "\\n",
            "-rf",
        ] {
            assert_eq!(
                unquote_word(&shell_quote(value)).as_deref(),
                Some(value),
                "{value:?}"
            );
        }
        assert_eq!(unquote_word("a b"), None);
        assert_eq!(unquote_word("'open"), None);
    }

    #[test]
    fn values_lose_control_characters_and_are_cut() {
        assert_eq!(
            clean_value("a\nb\tc\u{1b}d\u{202E}e\u{200B}f"),
            ("abcdef".to_owned(), true)
        );
        assert_eq!(clean_value("plain"), ("plain".to_owned(), false));
        let long = "ä".repeat(MAX_VALUE_CHARS + 5);
        let (cut, changed) = clean_value(&long);
        assert!(changed);
        assert_eq!(cut.chars().count(), MAX_VALUE_CHARS);
        let exact = "x".repeat(MAX_VALUE_CHARS);
        assert_eq!(clean_value(&exact), (exact.clone(), false));
    }

    #[test]
    fn render_puts_quoted_values_in() {
        let rendered = render("cat {{g1}}", &values(&[("g1", "a b; rm x")])).unwrap();
        assert_eq!(rendered.command, "cat 'a b; rm x'");
        assert_eq!(
            rendered.parts,
            [
                Part::Text("cat ".into()),
                Part::Value {
                    name: "g1".into(),
                    quoted: "'a b; rm x'".into()
                }
            ]
        );
        assert!(!rendered.changed && !rendered.unusual);
        let odd = render("echo {{g1}}", &values(&[("g1", "hi!\n")])).unwrap();
        assert_eq!(odd.command, "echo 'hi!'");
        assert!(odd.changed && odd.unusual);
        let plain = render("uptime", &Values::default()).unwrap();
        assert_eq!(plain.command, "uptime");
        assert_eq!(plain.parts, [Part::Text("uptime".into())]);
    }

    #[test]
    fn render_refuses_what_is_not_safe() {
        let host = values(&[("host", "web")]);
        assert_eq!(render("ls '{{host}}'", &host), Err(RenderError::Quoted));
        assert_eq!(render("ls ${{host}}", &host), Err(RenderError::Quoted));
        assert_eq!(render("ls {{unit}}", &host), Err(RenderError::Unknown));
        assert_eq!(render("ls\nrm", &host), Err(RenderError::Control));
        assert_eq!(render("echo \"x", &host), Err(RenderError::Unclosed));
        let big = values(&[("g1", &"'".repeat(MAX_VALUE_CHARS))]);
        let template = "x {{g1}} ".repeat(5);
        assert_eq!(render(&template, &big), Err(RenderError::TooLong));
    }
}
