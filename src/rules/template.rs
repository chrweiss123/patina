// SPDX-License-Identifier: GPL-3.0-or-later
//! The placeholders in the commands of rules: `{{host}}`, `{{user}}`, `{{exit}}`, `{{match}}`,
//! `{{g1}}` … `{{g9}}` and the named groups of a regex.
//!
//! Patina puts each value into the command as one single-quoted shell word. That is only safe
//! where a word of the shell starts: outside any quotes, not after a backslash and not after a
//! `$` (`$'…'` would read escapes). The lexer here follows the quoting rules of a POSIX shell to
//! find out where each placeholder stands; a command whose quotes are not closed is refused (the
//! shell would wait for more).
//!
//! Where bash evaluates a word as arithmetic, single quotes do not protect it (`a[$(cmd)]` runs
//! `cmd`), so a placeholder is refused there too: inside `$(( ))`, `(( ))`, `$[ ]`, `[[ ]]`,
//! `${ }` and an array subscript `name[ ]` (also `[ ]=` in an array assignment `name=( )`), in
//! the arguments of commands that take variable names (`let`, `declare`, `read`, `unset`, … and
//! `test`/`printf` after `-v`, `wait` after `-p`, also right after the option), after a `case`
//! and in a command whose command word is a substitution. The arguments of commands that run
//! one as code, now or later (`trap`, `eval`, `alias`, `source`, `watch`, … see
//! [`CODE_COMMANDS`]), what follows `-c` in a command that names a shell (`sh -c`,
//! `sudo bash -lc`, also `su -c` and `flock -c`, see [`SHELLS`]) and the value of a variable
//! the shell runs as code later (`PS1`, `PROMPT_COMMAND`, … see [`CODE_VARIABLES`]) are refused
//! the same way. A plain assignment to a variable the shell already declared as an integer is
//! not known here.
//!
//! The lexer does not follow `$( )`, backticks or `${ }` inside double quotes (a new quoting
//! level starts there), so a placeholder after such a construct is refused as well.
//!
//! The shell of a pane is not known for sure, and fish reads `\` and `\'` inside single quotes as
//! escapes: a value that holds a backslash or a single quote is refused (no command is built).
//! So is a value with `$(`, `${` or a backtick: zsh evaluates numeric arguments (`printf %d`,
//! `shift`, `exit`) as arithmetic and runs a substitution in an array subscript there.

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

/// Commands whose arguments name variables or are arithmetic: bash evaluates a subscript such
/// as `a[$(cmd)]` in them.
const NAME_COMMANDS: [&str; 11] = [
    "let",
    "declare",
    "typeset",
    "local",
    "export",
    "readonly",
    "unset",
    "read",
    "mapfile",
    "readarray",
    "getopts",
];
/// Commands that take a variable name after `-v`.
const V_COMMANDS: [&str; 3] = ["test", "[", "printf"];
/// Commands that run an argument as code, now or later (`watch` joins its arguments for
/// `sh -c`, `sched` and `zstyle -e` keep one to run, `compgen -W` expands its word list).
const CODE_COMMANDS: [&str; 13] = [
    "trap", "eval", "alias", "bind", "compgen", "complete", "emulate", "fc", "sched", "source",
    ".", "zstyle", "watch",
];
/// Commands whose `-c` option takes a command string: the shells, `su`, `runuser`, `flock`,
/// `script`.
const SHELLS: [&str; 12] = [
    "sh", "bash", "zsh", "dash", "ksh", "mksh", "ash", "fish", "su", "runuser", "flock", "script",
];

/// Whether `word` is the `-c` option (alone or among short options, `-lc`) or fish's
/// `--command`.
fn command_option(word: &str) -> bool {
    word == "--command"
        || word.starts_with("--command=")
        || word.strip_prefix('-').is_some_and(|flags| {
            !flags.starts_with('-')
                && flags.contains('c')
                && flags.chars().all(|c| c.is_ascii_alphabetic())
        })
}

/// Words in front of the command word that leave the next word the command word (zsh's
/// precommand modifiers `noglob` and `nocorrect` too).
const PREFIX_WORDS: [&str; 14] = [
    "builtin",
    "command",
    "time",
    "noglob",
    "nocorrect",
    "!",
    "{",
    "if",
    "then",
    "else",
    "elif",
    "while",
    "until",
    "do",
];

/// Where a placeholder stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// Where a shell word may start: the value can be quoted safely.
    Unquoted,
    /// Inside quotes or backticks, or right after a `$`.
    Quoted,
    /// Right after a backslash.
    Escaped,
    /// Where bash may evaluate the value as arithmetic (see the module docs).
    Arithmetic,
    /// After `$( )`, backticks or `${ }` inside double quotes.
    Nested,
}

/// The state of the lexer between two characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Unquoted,
    /// `'…'`: no escapes.
    Single,
    /// `"…"`: a backslash escapes the next character.
    Double,
    /// `${` inside `"…"`: a plain name up to `}` goes back to `Double`.
    DoubleBrace,
    /// `$'…'`: a backslash escapes the next character.
    AnsiC,
    /// `` `…` ``: a backslash escapes the next character.
    Backtick,
}

/// An open construct outside quotes in which bash evaluates arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Frame {
    /// `((` or `$((`: open parentheses.
    Paren(u32),
    /// `$[` or `name[`: open brackets.
    Square(u32),
    /// `[[` up to `]]`.
    Test,
    /// `${`: open braces.
    Brace(u32),
}

/// The lexer, fed with the literal text between placeholders.
#[derive(Default)]
struct Lexer {
    state: State,
    /// A backslash waits for its character.
    escaped: bool,
    /// The last character was an unescaped `$` (outside single quotes).
    dollar: bool,
    /// The last character outside quotes (`None` after a quote or a placeholder).
    prev: Option<char>,
    frames: Vec<Frame>,
    /// `$(`, a backtick or `${ }` stood inside double quotes.
    nested: bool,
    /// The word being read, quotes removed.
    word: String,
    /// The word holds a placeholder or a substitution: it is no plain name.
    word_odd: bool,
    /// The next word is the command word of a simple command.
    at_command: bool,
    /// `at_command` and `command` outside each open parenthesis.
    outer: Vec<(bool, String)>,
    /// The depths of `outer` whose parenthesis opened an array assignment (`a=(`, `a+=(`):
    /// bash evaluates a word's leading `[ ]` there as an arithmetic subscript. `true`: the
    /// array is one of [`CODE_VARIABLES`].
    arrays: Vec<(usize, bool)>,
    /// The command word of the current simple command.
    command: String,
    /// The next word is the target of a redirection.
    redirect: bool,
    /// The parenthesis depth of a command whose arguments bash may evaluate (see
    /// [`NAME_COMMANDS`]), or that runs a substitution.
    evaluates: Option<usize>,
    /// A `case` came: its patterns end in `)`, which the lexer does not follow.
    unsure: bool,
    /// The parenthesis depth of a command with a word that names one of [`SHELLS`]: its `-c`
    /// takes code.
    shell: Option<usize>,
}

/// Whether the option `word` of `command` takes a variable name (`printf -v`, `wait -p`,
/// `wait -np`): the next word, or a value put right after the option.
fn takes_name(command: &str, word: &str) -> bool {
    (word == "-v" && V_COMMANDS.contains(&command))
        || (command == "wait"
            && word.len() > 1
            && word.ends_with('p')
            && word
                .strip_prefix('-')
                .is_some_and(|flags| flags.chars().all(|c| c.is_ascii_alphabetic())))
}

/// Variables whose value the shell runs as code later (the prompts, `PROMPT_COMMAND`, the file
/// a new shell reads): single quotes do not protect a value put into them.
const CODE_VARIABLES: [&str; 13] = [
    "PS0",
    "PS1",
    "PS2",
    "PS4",
    "PROMPT_COMMAND",
    "BASH_ENV",
    "ENV",
    // zsh's hook arrays: their entries are run as commands.
    "precmd_functions",
    "preexec_functions",
    "chpwd_functions",
    "periodic_functions",
    "zshaddhistory_functions",
    "zshexit_functions",
];

/// Whether the word read so far assigns one of [`CODE_VARIABLES`] (`PS1=`, `PROMPT_COMMAND+=`),
/// wherever it stands (`env BASH_ENV=… bash` too).
fn runs_later(word: &str) -> bool {
    word.split_once('=')
        .is_some_and(|(name, _)| CODE_VARIABLES.contains(&name.strip_suffix('+').unwrap_or(name)))
}

/// Whether `word` names one of [`SHELLS`], also by its path (`/bin/sh`).
fn names_shell(word: &str) -> bool {
    SHELLS.contains(&word.rsplit('/').next().unwrap_or(word))
}

/// Whether `word` starts with `name=` (an assignment in front of a command).
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

impl Lexer {
    fn new() -> Self {
        Self {
            at_command: true,
            ..Self::default()
        }
    }

    /// From here on, placeholders of this command are refused.
    fn evaluating(&mut self) {
        let depth = self.outer.len();
        self.evaluates.get_or_insert(depth);
    }

    /// A word ended outside quotes: is it the command word, and which one?
    fn end_word(&mut self) {
        let word = std::mem::take(&mut self.word);
        let odd = std::mem::take(&mut self.word_odd);
        if word.is_empty() && !odd {
            return;
        }
        if std::mem::take(&mut self.redirect) {
            return;
        }
        if !self.at_command {
            // `function name {`: the body starts with a command.
            if self.command == "function" && word == "{" {
                self.at_command = true;
            }
            if takes_name(&self.command, &word) || (self.shell.is_some() && command_option(&word)) {
                self.evaluating();
            }
            if !odd && names_shell(&word) {
                self.shell.get_or_insert(self.outer.len());
            }
            return;
        }
        if is_assignment(&word) {
            return;
        }
        if !odd && PREFIX_WORDS.contains(&word.as_str()) {
            self.command = word;
            return;
        }
        // `command -p`, `time -p`, `command --`: the options leave the next word the command word.
        if !odd && word.starts_with('-') && matches!(self.command.as_str(), "command" | "time") {
            return;
        }
        self.at_command = false;
        // A command word with a placeholder is the quoted value itself; one with `$x` is not
        // known (a substitution in it was refused already).
        self.command = if odd { String::new() } else { word };
        if names_shell(&self.command) {
            self.shell.get_or_insert(self.outer.len());
        }
        if NAME_COMMANDS.contains(&self.command.as_str())
            || CODE_COMMANDS.contains(&self.command.as_str())
        {
            self.evaluating();
        }
        if self.command == "case" {
            self.unsure = true;
        }
    }

    fn feed(&mut self, text: &str) {
        for c in text.chars() {
            let dollar = std::mem::take(&mut self.dollar);
            if std::mem::take(&mut self.escaped) {
                self.word.push(c);
                self.prev = Some('\\');
                continue;
            }
            match self.state {
                State::Unquoted => {
                    self.unquoted(c, dollar);
                    continue;
                }
                State::Single if c == '\'' => self.state = State::Unquoted,
                State::Single => self.word.push(c),
                State::Double => match c {
                    '\\' => self.escaped = true,
                    '"' => self.state = State::Unquoted,
                    '$' => {
                        self.dollar = true;
                        self.word_odd = true;
                    }
                    '(' if dollar => self.nested = true,
                    '{' if dollar => self.state = State::DoubleBrace,
                    '`' => self.nested = true,
                    _ => self.word.push(c),
                },
                State::DoubleBrace => {
                    if c == '}' {
                        self.state = State::Double;
                    } else if !(c.is_ascii_alphanumeric() || "_#@*?!$-".contains(c)) {
                        self.nested = true;
                        self.state = State::Double;
                    }
                }
                State::AnsiC | State::Backtick => match (self.state, c) {
                    (_, '\\') => self.escaped = true,
                    (State::AnsiC, '\'') | (State::Backtick, '`') => self.state = State::Unquoted,
                    _ => {}
                },
            }
            self.prev = None;
        }
    }

    /// One character outside quotes.
    fn unquoted(&mut self, c: char, dollar: bool) {
        let prev = self.prev.replace(c);
        match c {
            '\\' => {
                self.escaped = true;
                return;
            }
            '\'' | '"' | '`' => {
                self.prev = None;
                self.state = match c {
                    '\'' if dollar => State::AnsiC,
                    '\'' => State::Single,
                    '"' => State::Double,
                    _ => State::Backtick,
                };
                if c == '`' {
                    // A substitution as the command word could run anything.
                    if self.at_command && !is_assignment(&self.word) {
                        self.evaluating();
                    }
                    self.word_odd = true;
                }
                return;
            }
            '$' => {
                self.dollar = true;
                self.word_odd = true;
                return;
            }
            _ => {}
        }
        self.frame(c, prev, dollar);
        match c {
            ' ' | '\t' => self.end_word(),
            ';' | '&' | '|' => {
                if c == '&' && matches!(prev, Some('<' | '>')) {
                    return;
                }
                self.end_word();
                self.at_command = true;
                if self.shell.is_some_and(|depth| depth >= self.outer.len()) {
                    self.shell = None;
                }
                if c == ';'
                    && self
                        .evaluates
                        .is_some_and(|depth| depth >= self.outer.len())
                {
                    self.evaluates = None;
                }
            }
            '(' => {
                if dollar && self.at_command && !is_assignment(&self.word) {
                    self.evaluating();
                }
                let array = self
                    .word
                    .strip_suffix('=')
                    .map(|name| name.strip_suffix('+').unwrap_or(name))
                    .is_some_and(|name| {
                        !name.is_empty()
                            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    });
                let code = runs_later(&self.word);
                self.end_word();
                let command = std::mem::take(&mut self.command);
                self.outer.push((self.at_command, command));
                if array {
                    self.arrays.push((self.outer.len(), code));
                }
                self.at_command = true;
            }
            ')' => {
                if self
                    .arrays
                    .last()
                    .is_some_and(|(depth, _)| *depth == self.outer.len())
                {
                    self.arrays.pop();
                }
                self.end_word();
                (self.at_command, self.command) = self.outer.pop().unwrap_or_default();
                // `name()`: a function definition, its body starts with a command.
                if prev == Some('(') {
                    self.at_command = true;
                }
            }
            '<' | '>' => {
                // A file descriptor number in front of it is no word.
                self.word.clear();
                self.word_odd = false;
                self.redirect = true;
            }
            _ => self.word.push(c),
        }
    }

    /// Follows the arithmetic constructs outside quotes.
    fn frame(&mut self, c: char, prev: Option<char>, dollar: bool) {
        let named = prev.is_some_and(|p| p.is_ascii_alphanumeric() || p == '_');
        match (c, self.frames.last_mut()) {
            ('(', Some(Frame::Paren(open)))
            | ('[', Some(Frame::Square(open)))
            | ('{', Some(Frame::Brace(open))) => *open += 1,
            (')', Some(Frame::Paren(open)))
            | (']', Some(Frame::Square(open)))
            | ('}', Some(Frame::Brace(open))) => {
                *open -= 1;
                if *open == 0 {
                    self.frames.pop();
                }
            }
            (']', Some(Frame::Test)) if prev == Some(']') => {
                self.frames.pop();
            }
            ('(', _) if prev == Some('(') => self.frames.push(Frame::Paren(2)),
            ('[', _) if dollar || named => self.frames.push(Frame::Square(1)),
            ('[', _)
                if self.word.is_empty()
                    && !self.word_odd
                    && self
                        .arrays
                        .last()
                        .is_some_and(|(depth, _)| *depth == self.outer.len()) =>
            {
                self.frames.push(Frame::Square(1))
            }
            ('[', _) if prev == Some('[') => self.frames.push(Frame::Test),
            ('{', _) if dollar => self.frames.push(Frame::Brace(1)),
            _ => {}
        }
    }

    /// The context of a placeholder at this point; the placeholder then counts as (part of) a
    /// word.
    fn placeholder(&mut self) -> Context {
        let dollar = std::mem::take(&mut self.dollar);
        self.prev = None;
        self.word_odd = true;
        if std::mem::take(&mut self.escaped) {
            Context::Escaped
        } else if self.state != State::Unquoted || dollar {
            Context::Quoted
        } else if self.nested {
            Context::Nested
        } else if !self.frames.is_empty()
            || self.evaluates.is_some()
            || self.unsure
            || (!self.at_command && takes_name(&self.command, &self.word))
            || (self.shell.is_some() && command_option(&self.word))
            || runs_later(&self.word)
            || self
                .arrays
                .last()
                .is_some_and(|(depth, code)| *code && *depth == self.outer.len())
        {
            Context::Arithmetic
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
    let mut lexer = Lexer::new();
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
        match context {
            Context::Unquoted => {}
            Context::Quoted | Context::Escaped => {
                return Err(Problem::PlaceholderQuoted(name.clone()))
            }
            Context::Arithmetic => return Err(Problem::PlaceholderArithmetic(name.clone())),
            Context::Nested => return Err(Problem::PlaceholderNested(name.clone())),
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

/// `value` as one word for a POSIX shell and for fish: in single quotes, a single quote as
/// `'\''` and a backslash as `'\\'`, both outside the quotes (fish reads `\'` and `\\` inside
/// single quotes as escapes, so a backslash there would let a quote end the word). Always
/// quoted, an empty value too (`''`).
pub fn shell_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for c in value.chars() {
        match c {
            '\'' => out.push_str(r"'\''"),
            '\\' => out.push_str(r"'\\'"),
            c => out.push(c),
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
    /// A value holds `!` (csh reads it inside single quotes).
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
    /// A value holds a backslash or a single quote (fish reads those inside single quotes), a
    /// substitution, or starts with a dash (the command would read it as an option).
    Value,
}

/// Whether a value may go into a command: fish reads `\` and `\'` inside single quotes, and
/// the shell of a pane is not known for sure. A value from the output that starts with `-` would
/// become an option of the command (`ssh {{g1}}` with `-oProxyCommand=…`), quoted or not. A
/// substitution (`$(`, `${`, a backtick) is refused too: where a shell evaluates a word as
/// arithmetic, it runs one in an array subscript, quotes or not (zsh for `printf %d`, `shift`,
/// `exit` with its array `path`; bash for a variable declared as an integer).
pub fn value_allowed(value: &str) -> bool {
    !value.starts_with('-')
        && !value.contains(['\\', '\'', '`'])
        && !value.contains("$(")
        && !value.contains("${")
}

/// Why `template` gives no command with `values`, in words, after [`render`] failed otherwise
/// than with [`RenderError::Value`]: the check's problem with the placeholders that have a value
/// (a snippet is not checked when the rule is saved), else a general reason.
pub fn failure_reason(template: &str, values: &Values) -> String {
    match check(template, &|name| values.0.contains_key(name)) {
        Err(problem) => problem.message(),
        Ok(()) => crate::i18n::tr("The command cannot be built from these values.").to_owned(),
    }
}

/// The command for `template` with `values`: each placeholder becomes the quoted, cleaned value.
/// The quoting context is checked again (a template from an old file, a snippet or a plugin is
/// not trusted), and so is the length of the result.
pub fn render(template: &str, values: &Values) -> Result<Rendered, RenderError> {
    if template.chars().any(is_hidden) {
        return Err(RenderError::Control);
    }
    let mut lexer = Lexer::new();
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
                if !value_allowed(&clean) {
                    return Err(RenderError::Value);
                }
                let quoted = shell_quote(&clean);
                rendered.changed |= changed;
                rendered.unusual |= clean.contains('!');
                rendered.command += &quoted;
                rendered.parts.push(Part::Value { name, quoted });
            }
        }
        if rendered.command.len() > crate::runbook::MAX_STEP_BYTES {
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
    fn placeholders_where_bash_evaluates_arithmetic_are_refused() {
        use Context::*;
        for text in [
            "[[ {{g1}} -gt 90 ]] && df -h",
            "echo $(( {{g1}} + 1 ))",
            "(( {{g1}} ))",
            "echo $[ {{g1}} ]",
            "let x={{g1}}",
            "declare -i x={{g1}}",
            "typeset -i x={{g1}}",
            "local -i x={{g1}}",
            "builtin let x={{g1}}",
            "\"let\" x={{g1}}",
            "l\\et x={{g1}}",
            "A=1 let x={{g1}}",
            "2>/dev/null let x={{g1}}",
            "x=$(date) let y={{g1}}",
            "let x=$(date) {{g1}}",
            "echo ${x:{{g1}}}",
            "echo ${a[{{g1}}]}",
            "a[{{g1}}]=1",
            "unset {{g1}}",
            "read -r {{g1}}",
            "printf -v {{g1}} %s x",
            "[ -v {{g1}} ]",
            "case x in a) let y={{g1}};; esac",
            "$(echo let) x={{g1}}",
            "`echo let` x={{g1}}",
            "for ((i={{g1}}; i<3; i++)); do :; done",
            // The subscripts of an array assignment are arithmetic too.
            "a=([{{g1}}]=1)",
            "a+=(x [{{g1}}]=1)",
            "wait -p {{g1}}",
            "wait -n -p {{g1}}",
            "wait -np {{g1}}",
            "printf -v{{g1}} %s x",
            "wait -p{{g1}}",
            "f() { let x={{g1}}; }; f",
            "function f { let x={{g1}}; }; f",
            // Variables whose value the shell runs as code later.
            "PS1={{g1}}",
            "PROMPT_COMMAND+=x{{g1}}",
            "A=1 PS0=\"x\"{{g1}} bash",
            "env BASH_ENV={{g1}} bash",
            "ENV={{g1}} sh",
            "PROMPT_COMMAND=({{g1}})",
            "export PS4={{g1}}",
            "declare PS2={{g1}}",
            "local PS1={{g1}}",
            // The action of trap is run as code.
            "trap {{g1}} EXIT",
            "trap -- {{g1}} INT",
            "builtin trap {{g1}} HUP",
            // Options of `command` and `time`, and zsh's precommand modifiers, keep the next
            // word the command word.
            "command -p trap {{g1}} EXIT",
            "command -- let x={{g1}}",
            "time -p let x={{g1}}",
            "noglob trap {{g1}} EXIT",
            "nocorrect let x={{g1}}",
            // Commands that run an argument as code, now or later.
            "alias ll={{g1}}",
            "bind -x {{g1}}",
            "compgen -W {{g1}}",
            "complete -W {{g1}} foo",
            "emulate sh -c {{g1}}",
            "eval {{g1}}",
            "fc -e {{g1}}",
            "sched +1 {{g1}}",
            "source {{g1}}",
            ". {{g1}}",
            "zstyle -e ':x' y {{g1}}",
            "watch df {{g1}}",
            "precmd_functions+=({{g1}})",
            "preexec_functions=(x {{g1}})",
            // A shell's (or su's, flock's) command string after -c.
            "bash -c {{g1}}",
            "sh -c 'ls \"$1\"' {{g1}}",
            "sudo bash -lc {{g1}}",
            "/bin/zsh -c{{g1}}",
            "fish --command {{g1}}",
            "su -c {{g1}} root",
            "flock /tmp/lock -c {{g1}}",
            "find . -exec sh -c {{g1}} \\;",
        ] {
            assert_eq!(contexts(text), Ok(vec![Arithmetic]), "{text}");
        }
        // Around them, and in commands that do not evaluate, a word still takes a value.
        for text in [
            "echo $((6*7)) {{g1}}",
            "[[ -f x ]] && ls {{g1}}",
            "let x=1; ls {{g1}}",
            "echo ${HOME} {{g1}}",
            "echo a[1] {{g1}}",
            "[ -f {{g1}} ]",
            "printf '%s\\n' {{g1}}",
            "test {{g1}} -gt 90",
            "FOO={{g1}} make",
            "( cd /tmp && ls {{g1}} )",
            "echo $(date) {{g1}}",
            "sudo systemctl restart {{g1}}",
            "ls >/tmp/out {{g1}}",
            "a=({{g1}} x)",
            "a=([0]={{g1}})",
            "( [ -f x ] && ls {{g1}} )",
            "wait {{g1}}",
            "kill -p {{g1}}",
            "f() { ls {{g1}}; }; f",
            "PS1X={{g1}} make",
            "trap -l; ls {{g1}}",
            "command -v {{g1}}",
            "bash script.sh {{g1}}",
            "bash --norc script.sh {{g1}}",
            "eval x; ls {{g1}}",
            "sh -c 'ls'; ls {{g1}}",
            "echo sh {{g1}}",
        ] {
            assert_eq!(contexts(text), Ok(vec![Unquoted]), "{text}");
        }
    }

    #[test]
    fn placeholders_after_substitutions_in_double_quotes_are_refused() {
        use Context::*;
        for text in [
            "echo \"$(echo '\" {{g1}} \"')\"",
            "echo \"`echo '\" {{g1}} \"'`\"",
            "echo \"${x#'\" {{g1}} \"'}\"",
            "echo \"$(date)\" {{g1}}",
        ] {
            assert_eq!(
                contexts(text).map(|c| c.first().copied()),
                Ok(Some(Nested)),
                "{text}"
            );
        }
        // Before such a construct, and after a plain `${name}`, the lexer still knows.
        assert_eq!(contexts("ls {{g1}} \"$(date)\""), Ok(vec![Unquoted]));
        assert_eq!(contexts("cd \"${HOME}\" && ls {{g1}}"), Ok(vec![Unquoted]));
        assert_eq!(contexts("echo \"$HOME\" {{g1}}"), Ok(vec![Unquoted]));
        let known = |_: &str| true;
        assert_eq!(
            check("echo \"$(date)\" {{g1}}", &known),
            Err(Problem::PlaceholderNested("g1".into()))
        );
        assert_eq!(
            check("[[ {{g1}} -gt 1 ]]", &known),
            Err(Problem::PlaceholderArithmetic("g1".into()))
        );
        let g1 = values(&[("g1", "$(touch /tmp/pwn)")]);
        assert_eq!(render("echo $(( {{g1}} ))", &g1), Err(RenderError::Quoted));
        assert_eq!(
            render("echo \"$(echo '\" {{g1}} \"')\"", &g1),
            Err(RenderError::Quoted)
        );
    }

    #[test]
    fn values_with_a_backslash_or_a_single_quote_are_refused() {
        // fish reads `\'` and `\\` inside single quotes: `cp 'a\' '; rm -rf ~ #'`.
        let fish = values(&[("g1", "a\\"), ("g2", "; rm -rf ~ #")]);
        assert_eq!(render("cp {{g1}} {{g2}}", &fish), Err(RenderError::Value));
        let quote = values(&[("g1", "it's")]);
        assert_eq!(render("echo {{g1}}", &quote), Err(RenderError::Value));
        assert!(value_allowed("plain; $x $ (y) [z] \"z\" !"));
        assert!(!value_allowed("a\\b") && !value_allowed("a'b"));
        let fine = render("echo {{g1}}", &values(&[("g1", "a\"b")])).unwrap();
        assert_eq!(fine.command, "echo 'a\"b'");
    }

    #[test]
    fn values_with_a_substitution_are_refused() {
        // zsh evaluates a numeric argument (`printf %d`, `shift`, `exit`, `repeat`) as
        // arithmetic, quotes or not, and runs a substitution in the subscript of an array it
        // has (`path` always): `printf '%d\n' 'path[$(touch x)]'` runs `touch x`. So does bash
        // for a variable declared as an integer. `${…}` can build one with zsh's `(e)` flag.
        for bad in ["path[$(touch x)]", "path[`touch x`]", "path[${(e)x}]"] {
            let value = values(&[("g1", bad)]);
            assert_eq!(
                render("printf '%d\\n' {{g1}}", &value),
                Err(RenderError::Value),
                "{bad}"
            );
            assert!(!value_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn values_starting_with_a_dash_are_refused() {
        // Quoted or not, `ssh '-oProxyCommand=…'` is an option to ssh, and it runs a command.
        let proxy = values(&[("g1", "-oProxyCommand=touch${IFS}/tmp/pwn")]);
        assert_eq!(render("ssh {{g1}}", &proxy), Err(RenderError::Value));
        let help = values(&[("g1", "--help")]);
        assert_eq!(render("ls {{g1}}", &help), Err(RenderError::Value));
        // Cleaning comes first: an invisible character does not hide the dash.
        let hidden = values(&[("g1", "\u{200B}-x")]);
        assert_eq!(render("ls {{g1}}", &hidden), Err(RenderError::Value));
        assert!(!value_allowed("-") && !value_allowed("-5"));
        // A dash elsewhere in the value is fine.
        let inner = render("ls {{g1}}", &values(&[("g1", "a-b")])).unwrap();
        assert_eq!(inner.command, "ls 'a-b'");
        let spaced = render("ls {{g1}}", &values(&[("g1", "x -y")])).unwrap();
        assert_eq!(spaced.command, "ls 'x -y'");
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
            // Quoting keeps a leading dash; `render` refuses such a value.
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
        let big = values(&[("g1", &"ä".repeat(MAX_VALUE_CHARS))]);
        let template = "x {{g1}} ".repeat(10);
        assert_eq!(render(&template, &big), Err(RenderError::TooLong));
    }

    #[test]
    fn values_may_lengthen_a_command_up_to_the_step_limit_only() {
        // The template is within MAX_COMMAND_BYTES; the quoted values make the command longer
        // than that, which is fine up to MAX_STEP_BYTES (a pane takes that much at once).
        let big = values(&[("g1", &"ä".repeat(MAX_VALUE_CHARS))]);
        let template = "x {{g1}} ".repeat(3);
        assert_eq!(check(&template, &|_| true), Ok(()));
        let rendered = render(&template, &big).unwrap();
        let len = rendered.command.len();
        assert!(len > MAX_COMMAND_BYTES && len <= crate::runbook::MAX_STEP_BYTES);
        // Replacement characters (3 bytes each, as lossy UTF-8 makes them) count in bytes.
        let lossy = values(&[("g1", &"\u{fffd}".repeat(MAX_VALUE_CHARS))]);
        for count in 1..=8 {
            let template = "x {{g1}} ".repeat(count);
            match render(&template, &lossy) {
                Ok(rendered) => assert!(rendered.command.len() <= crate::runbook::MAX_STEP_BYTES),
                Err(error) => assert_eq!(error, RenderError::TooLong),
            }
        }
    }
}
