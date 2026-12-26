// SPDX-License-Identifier: GPL-3.0-or-later
//! A small shell lexer for the input editor's colours: commands, options, strings, variables,
//! operators and comments of a command line, line by line with the open quote carried over;
//! the bracket or quote that pairs with the one at the cursor; the first quote or bracket left
//! open. Colours and marks only: nothing here decides what runs, and a line it reads wrong is
//! only coloured wrong. Bounded: text longer than [`MAX_LEX_CHARS`] is left plain.

use std::ops::Range;

/// Longest text that is looked at, in bytes; longer text stays plain.
pub const MAX_LEX_CHARS: usize = 8192;

/// What a piece of a line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    /// The first word of a simple command.
    Command,
    /// `-x`, `--long` (up to a `=`).
    Option,
    /// `'…'`, `"…"`, `$'…'`, `` `…` ``.
    Str,
    /// `$name`, `${…}`, `$1`, `$?`.
    Var,
    /// `|`, `||`, `&&`, `;`, `&`, redirections, `(`, `)`, `$(`.
    Op,
    /// From a `#` at the start of a word to the end of the line.
    Comment,
    Plain,
    /// The bracket or quote that pairs with the one at the cursor (marked by the highlighter).
    Pair,
    /// The first quote or bracket left open (marked by the highlighter).
    Unclosed,
}

/// What a line leaves for the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    /// The quote still open at the end of the line.
    pub quote: Option<char>,
    /// The next word is a command.
    pub expect_command: bool,
    /// Open `(` and `$(` (saturating).
    pub depth: u8,
    /// The line ended with a backslash: the next one goes on with the same command.
    pub continued: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            quote: None,
            expect_command: true,
            depth: 0,
            continued: false,
        }
    }
}

/// Words after which the next word is still the command (`sudo systemctl …`).
const PREFIXES: [&str; 7] = ["sudo", "env", "nice", "time", "exec", "command", "nohup"];

/// Characters that end a word.
/// `$(`, `${` or `$name` inside a word: it is coloured on its own (`src/$f`).
fn starts_expansion(rest: &str) -> bool {
    rest.strip_prefix('$')
        .and_then(|after| after.chars().next())
        .is_some_and(|next| next == '(' || next == '{' || next == '_' || next.is_alphanumeric())
}

fn breaks_word(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '|' | '&' | ';' | '<' | '>' | '(' | ')' | '\'' | '"' | '`'
        )
}

/// A `NAME=value` assignment before a command.
fn is_assignment(word: &str) -> bool {
    match word.split_once('=') {
        Some((name, _)) => {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit())
        }
        None => false,
    }
}

/// The end (byte offset in `line`) of the quoted text whose opening quote `quote` is before
/// `from`: just after the closing quote, or `None` if the line ends first. `escapes`:
/// a backslash takes the next character.
fn quote_end(line: &str, from: usize, quote: char, escapes: bool) -> Option<usize> {
    let mut chars = line[from..].char_indices();
    while let Some((offset, c)) = chars.next() {
        if escapes && c == '\\' {
            chars.next();
        } else if c == quote {
            return Some(from + offset + c.len_utf8());
        }
    }
    None
}

/// The tokens of one line, covering it in order on character boundaries; `state` comes from
/// the line before and is left for the next one.
pub fn line_tokens(line: &str, state: &mut State) -> Vec<(Range<usize>, Token)> {
    let mut out: Vec<(Range<usize>, Token)> = Vec::new();
    // A line break outside quotes ends a command, unless the line before ended with `\`.
    if state.quote.is_none() && !state.continued {
        state.expect_command = true;
    }
    state.continued = false;
    if line.is_empty() {
        return out;
    }
    if line.len() > MAX_LEX_CHARS {
        out.push((0..line.len(), Token::Plain));
        return out;
    }
    let push = |out: &mut Vec<(Range<usize>, Token)>, range: Range<usize>, token: Token| {
        if range.is_empty() {
            return;
        }
        match out.last_mut() {
            Some((last, kind)) if *kind == token && last.end == range.start => last.end = range.end,
            _ => out.push((range, token)),
        }
    };
    let mut at = 0;
    // A quote open from the line before.
    if let Some(quote) = state.quote {
        match quote_end(line, 0, quote, quote != '\'') {
            Some(end) => {
                push(&mut out, 0..end, Token::Str);
                state.quote = None;
                at = end;
            }
            None => {
                push(&mut out, 0..line.len(), Token::Str);
                return out;
            }
        }
    }
    while at < line.len() {
        let rest = &line[at..];
        let Some(c) = rest.chars().next() else {
            break;
        };
        let word_start = at == 0
            || line[..at]
                .chars()
                .next_back()
                .is_some_and(|before| breaks_word(before) && !matches!(before, '\'' | '"' | '`'));
        if c.is_whitespace() {
            let end = rest
                .char_indices()
                .find(|(_, c)| !c.is_whitespace())
                .map_or(line.len(), |(offset, _)| at + offset);
            push(&mut out, at..end, Token::Plain);
            at = end;
        } else if c == '#' && word_start {
            push(&mut out, at..line.len(), Token::Comment);
            at = line.len();
        } else if matches!(c, '\'' | '"' | '`') || rest.starts_with("$'") {
            let (open, quote) = if c == '$' { (2, '\'') } else { (1, c) };
            let escapes = c != '\'';
            match quote_end(line, at + open, quote, escapes) {
                Some(end) => {
                    push(&mut out, at..end, Token::Str);
                    at = end;
                }
                None => {
                    push(&mut out, at..line.len(), Token::Str);
                    state.quote = Some(quote);
                    at = line.len();
                }
            }
            state.expect_command = false;
        } else if rest.starts_with("$(") {
            push(&mut out, at..at + 2, Token::Op);
            state.depth = state.depth.saturating_add(1);
            state.expect_command = true;
            at += 2;
        } else if c == '$' {
            let after = &rest[1..];
            let len = if let Some(inner) = after.strip_prefix('{') {
                inner.find('}').map_or(after.len(), |close| close + 2)
            } else {
                match after.chars().next() {
                    Some(next) if next.is_ascii_digit() || "?$!#@*-".contains(next) => 1,
                    Some(next) if next.is_alphanumeric() || next == '_' => after
                        .char_indices()
                        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
                        .map_or(after.len(), |(offset, _)| offset),
                    _ => 0,
                }
            };
            let token = if len == 0 { Token::Plain } else { Token::Var };
            push(&mut out, at..at + 1 + len, token);
            // Inside a word (`FOO=$bar cmd`, `src/$f`) it leaves the command position as it is.
            if word_start {
                state.expect_command = false;
            }
            at += 1 + len;
        } else if c == '(' || c == ')' {
            push(&mut out, at..at + 1, Token::Op);
            if c == '(' {
                state.depth = state.depth.saturating_add(1);
                state.expect_command = true;
            } else {
                state.depth = state.depth.saturating_sub(1);
                state.expect_command = false;
            }
            at += 1;
        } else if matches!(c, '|' | '&' | ';' | '<' | '>') {
            let mut end = rest
                .char_indices()
                .find(|(_, c)| !matches!(c, '|' | '&' | ';' | '<' | '>'))
                .map_or(line.len(), |(offset, _)| at + offset);
            let op = &line[at..end];
            // `>&2`, `2>&1`: the descriptor after `&` belongs to the redirection.
            if op.ends_with(">&") || op.ends_with("<&") {
                end += line[end..]
                    .char_indices()
                    .find(|(_, c)| !c.is_ascii_digit() && *c != '-')
                    .map_or(line.len() - end, |(offset, _)| offset);
            }
            push(&mut out, at..end, Token::Op);
            if !op.contains(['<', '>']) {
                state.expect_command = true;
            }
            at = end;
        } else {
            // A word, up to the next space, operator or quote (a backslash takes the next
            // character).
            let mut end = line.len();
            let mut chars = rest.char_indices();
            while let Some((offset, c)) = chars.next() {
                if c == '\\' {
                    chars.next();
                } else if breaks_word(c) || (offset > 0 && starts_expansion(&rest[offset..])) {
                    end = at + offset;
                    break;
                }
            }
            let word = &line[at..end];
            // A descriptor right before a redirection (`2>`).
            if word.chars().all(|c| c.is_ascii_digit()) && line[end..].starts_with(['<', '>']) {
                push(&mut out, at..end, Token::Op);
            } else if state.expect_command && word.starts_with('-') && word.len() > 1 {
                // An option of a prefix (`sudo -u root …`): the command words end here.
                push(&mut out, at..end, Token::Option);
                state.expect_command = false;
            } else if state.expect_command {
                if is_assignment(word) {
                    push(&mut out, at..end, Token::Plain);
                } else {
                    push(&mut out, at..end, Token::Command);
                    state.expect_command = PREFIXES.contains(&word);
                }
            } else if word.starts_with('-') && word.len() > 1 {
                match word.find('=') {
                    Some(equals) => {
                        push(&mut out, at..at + equals, Token::Option);
                        push(&mut out, at + equals..end, Token::Plain);
                    }
                    None => push(&mut out, at..end, Token::Option),
                }
            } else {
                push(&mut out, at..end, Token::Plain);
            }
            at = end;
        }
    }
    state.continued = state.quote.is_none()
        && out
            .last()
            .is_some_and(|(_, token)| *token != Token::Comment)
        && (line.len() - line.trim_end_matches('\\').len()) % 2 == 1;
    out
}

/// A bracket or quote outside of quotes and comments, as [`walk`] finds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mark {
    at: usize,
    c: char,
}

/// What [`walk`] found: the bracket pairs and quote pairs (byte offsets), and what is left
/// open at the end.
#[derive(Debug, Default)]
struct Walk {
    pairs: Vec<(usize, usize)>,
    open_quote: Option<usize>,
    open_brackets: Vec<Mark>,
}

fn closer(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        _ => '}',
    }
}

/// Goes through `text` once: quotes (with their escapes), brackets outside of quotes,
/// comments.
fn walk(text: &str) -> Walk {
    let mut found = Walk::default();
    let mut chars = text.char_indices().peekable();
    let mut before: Option<char> = None;
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
                before = Some('x');
                continue;
            }
            '\'' | '"' | '`' => {
                let ansi = c == '\'' && before == Some('$');
                let escapes = c != '\'' || ansi;
                match quote_end(text, at + 1, c, escapes) {
                    Some(end) => {
                        found.pairs.push((at, end - c.len_utf8()));
                        while chars.peek().is_some_and(|(next, _)| *next < end) {
                            chars.next();
                        }
                    }
                    None => {
                        found.open_quote = Some(at);
                        return found;
                    }
                }
            }
            '#' if before
                .is_none_or(|b| b.is_whitespace() || matches!(b, ';' | '|' | '&' | '(')) =>
            {
                while chars.peek().is_some_and(|(_, next)| *next != '\n') {
                    chars.next();
                }
            }
            '(' | '[' | '{' => found.open_brackets.push(Mark { at, c }),
            ')' | ']' | '}' => {
                if let Some(index) = found
                    .open_brackets
                    .iter()
                    .rposition(|mark| closer(mark.c) == c)
                {
                    // Brackets opened after it and never closed stay unmatched.
                    let open = found.open_brackets.remove(index);
                    found.open_brackets.truncate(index);
                    found.pairs.push((open.at, at));
                }
            }
            _ => {}
        }
        before = Some(c);
    }
    found
}

/// The pair of the bracket (`( ) [ ] { }`) or quote (`' " ``) at `cursor` (a byte offset), else
/// of the one just left of it: the byte offsets of both. Quotes follow their escapes, and a
/// bracket inside quotes or a comment pairs with nothing.
pub fn matching_pair(text: &str, cursor: usize) -> Option<(usize, usize)> {
    if text.len() > MAX_LEX_CHARS || !text.is_char_boundary(cursor.min(text.len())) {
        return None;
    }
    let found = walk(text);
    let at_cursor = text[cursor.min(text.len())..]
        .chars()
        .next()
        .map(|_| cursor);
    let left = text[..cursor.min(text.len())]
        .char_indices()
        .next_back()
        .map(|(at, _)| at);
    [at_cursor, left].into_iter().flatten().find_map(|at| {
        found
            .pairs
            .iter()
            .copied()
            .find(|(open, close)| *open == at || *close == at)
    })
}

/// Where a quote or bracket is left open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unclosed {
    /// Byte offset of the opening character.
    pub at: usize,
    /// A quote (else a bracket).
    pub quote: bool,
}

/// The quote left open at the end of `text`, else the first bracket left open.
pub fn unclosed(text: &str) -> Option<Unclosed> {
    if text.len() > MAX_LEX_CHARS {
        return None;
    }
    let found = walk(text);
    if let Some(at) = found.open_quote {
        return Some(Unclosed { at, quote: true });
    }
    found.open_brackets.first().map(|mark| Unclosed {
        at: mark.at,
        quote: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tokens of `text` (lines joined by `\n`) as (piece, token), without plain spaces.
    fn tokens(text: &str) -> Vec<(String, Token)> {
        let mut state = State::default();
        let mut out = Vec::new();
        for line in text.split('\n') {
            let found = line_tokens(line, &mut state);
            check_cover(line, &found);
            for (range, token) in found {
                let piece = &line[range];
                if !(token == Token::Plain && piece.trim().is_empty()) {
                    out.push((piece.trim().to_owned(), token));
                }
            }
        }
        out
    }

    fn check_cover(line: &str, found: &[(Range<usize>, Token)]) {
        let mut at = 0;
        for (range, _) in found {
            assert_eq!(range.start, at, "{line:?}: {found:?}");
            assert!(range.end > range.start);
            assert!(line.is_char_boundary(range.start) && line.is_char_boundary(range.end));
            at = range.end;
        }
        assert_eq!(at, line.len(), "{line:?}: {found:?}");
    }

    fn kinds(text: &str, token: Token) -> Vec<String> {
        tokens(text)
            .into_iter()
            .filter(|(_, kind)| *kind == token)
            .map(|(piece, _)| piece)
            .collect()
    }

    #[test]
    fn commands_start_simple_commands() {
        assert_eq!(
            kinds(
                "ls -l | grep x && make; cd /tmp & echo $(date) `w` (pwd)",
                Token::Command
            ),
            ["ls", "grep", "make", "cd", "echo", "date", "pwd"]
        );
        assert_eq!(
            kinds("sudo nice -n 5 systemctl restart nginx", Token::Command),
            ["sudo", "nice"],
            "an option after a prefix ends the command words"
        );
        assert_eq!(
            kinds("sudo systemctl restart nginx", Token::Command),
            ["sudo", "systemctl"]
        );
        assert_eq!(kinds("LANG=C FOO_1=x sort file", Token::Command), ["sort"]);
        assert_eq!(kinds("echo 2>&1 >/dev/null", Token::Command), ["echo"]);
        assert_eq!(
            kinds("echo 2>&1 >/dev/null", Token::Op),
            ["2>&1", ">"],
            "redirections are operators"
        );
    }

    #[test]
    fn options_strings_variables_and_comments() {
        assert_eq!(
            kinds(
                "tar -xzf a.tgz --strip-components=1 --verbose",
                Token::Option
            ),
            ["-xzf", "--strip-components", "--verbose"]
        );
        assert_eq!(
            kinds(r#"echo 'a b' "c \" d" $'e\'f' x"#, Token::Str),
            ["'a b'", r#""c \" d""#, r"$'e\'f'"]
        );
        assert_eq!(
            kinds("echo $HOME ${PATH:-x} $1 $? $ x", Token::Var),
            ["$HOME", "${PATH:-x}", "$1", "$?"]
        );
        // Inside a word too; an assignment before the command keeps the command position.
        assert_eq!(
            kinds("grep -n x src/$f --prefix=${HOME}/y a$1", Token::Var),
            ["$f", "${HOME}", "$1"]
        );
        assert_eq!(kinds("FOO=$bar make test", Token::Command), ["make"]);
        assert_eq!(kinds("cp a$b c", Token::Command), ["cp"]);
        assert_eq!(kinds("ls # list it", Token::Comment), ["# list it"]);
        assert_eq!(kinds("echo a#b", Token::Comment), Vec::<String>::new());
    }

    #[test]
    fn a_quote_goes_on_over_the_line_break() {
        let text = "echo \"one\ntwo\" three\nls";
        assert_eq!(kinds(text, Token::Str), ["\"one", "two\""]);
        assert_eq!(kinds(text, Token::Command), ["echo", "ls"]);
        // A backslash at the end of a line: the next line goes on with the same command.
        assert_eq!(
            kinds("make \\\n  install\nls", Token::Command),
            ["make", "ls"]
        );
        let mut state = State::default();
        line_tokens("echo 'open", &mut state);
        assert_eq!(state.quote, Some('\''));
        assert_eq!(line_tokens("still", &mut state), [(0..5, Token::Str)]);
        assert_eq!(state.quote, Some('\''));
    }

    #[test]
    fn tokens_cover_umlauts_and_emoji_on_char_boundaries() {
        for line in [
            "echo ä'ö' \"ü\" 🦀 $ß -ä=ö",
            "grün|blau&&rot;#😀",
            "\u{301}x 'a\u{301}",
            "",
            "   ",
        ] {
            let mut state = State::default();
            let found = line_tokens(line, &mut state);
            if !line.is_empty() {
                check_cover(line, &found);
            }
        }
        let long = "x".repeat(MAX_LEX_CHARS + 1);
        assert_eq!(
            line_tokens(&long, &mut State::default()),
            [(0..long.len(), Token::Plain)]
        );
    }

    #[test]
    fn the_pair_of_a_bracket_or_quote_is_found() {
        let text = "echo $(ls [a] {b}) 'x(y' \"\\\"\"";
        let pair = |cursor: usize| matching_pair(text, cursor);
        let paren = text.find("$(").unwrap() + 1;
        let close = text.find(") ").unwrap();
        assert_eq!(pair(paren), Some((paren, close)));
        assert_eq!(
            pair(close + 1),
            Some((paren, close)),
            "just left of the cursor"
        );
        let square = text.find('[').unwrap();
        assert_eq!(pair(square), Some((square, square + 2)));
        let curly = text.find('{').unwrap();
        assert_eq!(pair(curly + 2), Some((curly, curly + 2)));
        // A quote: its other end; the bracket inside it pairs with nothing.
        let quote = text.find('\'').unwrap();
        assert_eq!(pair(quote), Some((quote, quote + 4)));
        assert_eq!(pair(quote + 2), None);
        // An escaped quote inside double quotes.
        let double = text.find('"').unwrap();
        assert_eq!(pair(double), Some((double, text.len() - 1)));
        assert_eq!(pair(0), None);
        assert_eq!(matching_pair("a(ä)", 2), Some((1, 4)));
        assert_eq!(matching_pair("ä", 1), None, "not a character boundary");
        assert_eq!(matching_pair("()", 99), Some((0, 1)));
    }

    #[test]
    fn the_first_quote_or_bracket_left_open_is_found() {
        assert_eq!(unclosed("echo 'a b"), Some(Unclosed { at: 5, quote: true }));
        assert_eq!(
            unclosed("echo $(ls (x)"),
            Some(Unclosed {
                at: 6,
                quote: false
            })
        );
        assert_eq!(unclosed("echo \"a\" (b) [c] {d}"), None);
        assert_eq!(unclosed("echo \\' \\("), None, "escaped");
        assert_eq!(unclosed("echo ')' }"), None);
        assert_eq!(unclosed("ls # don't"), None, "a comment");
        assert_eq!(
            unclosed("for f in *; do\n  echo \"$f\ndone"),
            Some(Unclosed {
                at: 22,
                quote: true
            })
        );
        assert_eq!(unclosed(""), None);
    }
}
