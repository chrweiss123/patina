// SPDX-License-Identifier: GPL-3.0-or-later
//! Guard for live hosts: which hosts count as live, which command lines are
//! dangerous, and a best-effort copy of the command line being typed.
//!
//! Nothing here runs a command or touches the network; it only looks at text.
//! The checks are a safety net against slips, not a security boundary: a user
//! who wants to run a command can always phrase it in a way no check
//! recognizes.
//!
//! The bottom half holds the widgets: the live mark of panes and tabs and the
//! confirmation shown before a dangerous command reaches a live host.
//! `main.rs` keeps the state and decides when to ask (`App::broadcast_send`).

use crate::present_view::{span, text};
use iced::widget::{column, container, row};
use iced::{Element, Length};

use crate::focus::{self, Scope, Spec};
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::modules::broadcast::ring::Origin;
use crate::overlay::{self, CardKind, Place};
use crate::session::PaneId;
use crate::theme::{self, ButtonKind, PillKind};

// ---------------------------------------------------------------------------
// Live hosts
// ---------------------------------------------------------------------------

/// True if `host` is a live host according to `pattern`.
///
/// `pattern` holds one or more entries separated by commas; blanks around an
/// entry are ignored, and empty entries are skipped. Matching ignores case.
///
/// - An entry with `*` (any run of characters, also none) or `?` (exactly one
///   character) is a glob that must match the whole host name: `prod-*`
///   matches `prod-db1` but not `db-prod-1`.
/// - An entry without wildcards matches anywhere in the host name, character
///   for character. The default `-live-` therefore matches `dns-live-01` and
///   `web-live-a.example.com`, but not `dns-live01`, `live-dns-01` or
///   `dns-live` (each lacks one of the two dashes).
/// - An empty pattern matches nothing.
///
/// A `user@` in front of the host is ignored.
pub fn is_live(host: &str, pattern: &str) -> bool {
    let host = host
        .rsplit('@')
        .next()
        .unwrap_or(host)
        .trim()
        .to_lowercase();
    if host.is_empty() {
        return false;
    }
    let host: Vec<char> = host.chars().collect();
    pattern
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            let entry: Vec<char> = entry.to_lowercase().chars().collect();
            if entry.iter().any(|c| matches!(c, '*' | '?')) {
                glob(&entry, &host)
            } else {
                host.windows(entry.len())
                    .any(|window| window == entry.as_slice())
            }
        })
}

/// Whether the glob `pattern` (`*` any run of characters, `?` one character) matches the whole
/// `text`, ignoring case. Unlike [`is_live`], an entry without wildcards must equal the text.
pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let text: Vec<char> = text.to_lowercase().chars().collect();
    glob(&pattern, &text)
}

/// Glob match of the whole `text` with `*` and `?` (iterative, no recursion).
fn glob(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    // Position of the last `*` in the pattern and the text position it was tried at.
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&c) if c == '?' || c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match star {
                // Let the last `*` take one more character and try again.
                Some((star_p, star_t)) => {
                    p = star_p + 1;
                    t = star_t + 1;
                    star = Some((star_p, star_t + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

// ---------------------------------------------------------------------------
// Dangerous commands
// ---------------------------------------------------------------------------

/// How deep `sh -c '…'` and `eval …` are looked into.
const MAX_NESTING: usize = 4;

/// The first rule of `commands` that `line` matches, as written in the list
/// (trimmed); `None` if the line looks harmless.
///
/// A rule is a command prefix given as words, such as `rm -rf` or
/// `systemctl stop`:
///
/// - The line is split into simple commands at `;`, `&&`, `||`, `|`, `&`,
///   `(`, `)`, backquotes and line breaks. Quotes and backslashes are honoured
///   the way a shell reads them; a `#` at the start of a word begins a comment.
///   The text after it is checked too, since an interactive zsh runs it by
///   default (`echo done #; rm -rf x`).
/// - Leading `sudo` and `doas` (with their options, e.g. `sudo -u root`),
///   `env` (with options and `VAR=x`), plain `VAR=x` assignments, `nohup`,
///   `nice`, `time`, `command`, `exec`, `builtin`, `timeout`, `chrt`,
///   `taskset`, `flock`, `ionice`, `stdbuf`, `pkexec`, `setsid`, `unbuffer`,
///   `busybox`, `xargs` (with their options and values), `!` and keywords such
///   as `then` or `do` are skipped. The argument of `sh -c`/`bash -c`, `su -c`
///   and `flock FILE -c`, and the words of `eval` and `watch`, are checked as a
///   line of their own, and so is the text of `$(…)` and backquotes inside
///   double quotes. The commands after `find`'s `-exec`, `-execdir`, `-ok` and
///   `-okdir` are checked as commands of their own.
/// - The first rule word is the command. It matches the command's file name
///   (so `/usr/bin/rm` is `rm`) exactly or followed by a dot: `mkfs` matches
///   `mkfs.ext4`, while `dd` matches neither `ddrescue` nor `add`.
/// - Rule words starting with `-` are options that must all be present, in any
///   order, bundled or separate: `rm -rf` matches `rm -fr`, `rm -r -f`,
///   `rm -Rf`, `rm --recursive --force` and `rm -rf /tmp/x`. A numeric option
///   such as `-9` must appear as a whole word (`kill -9`; `-KILL` and
///   `-SIGKILL` count as `-9`).
/// - The other rule words must appear in this order among the arguments that
///   are not options: `systemctl stop` matches `systemctl --now stop nginx`.
pub fn dangerous(line: &str, commands: &[String]) -> Option<String> {
    dangerous_at(line, commands, 0)
}

fn dangerous_at(line: &str, commands: &[String], depth: usize) -> Option<String> {
    let mut quoted = Vec::new();
    let mut simple = simple_commands(line, true, &mut quoted);
    // zsh without INTERACTIVE_COMMENTS (its default) reads `#` as an ordinary
    // character, so what follows a `#` may still run: check it as well.
    if line.contains('#') {
        simple.extend(simple_commands(line, false, &mut quoted));
    }
    for words in simple {
        if let Some(rule) = dangerous_command(&words, commands, depth) {
            return Some(rule);
        }
    }
    // `$(…)` and backquotes inside double quotes run as well (`echo "x $(rm -rf /d)"`).
    if depth < MAX_NESTING {
        for script in quoted {
            if let Some(rule) = dangerous_at(&script, commands, depth + 1) {
                return Some(rule);
            }
        }
    }
    None
}

/// The first rule of `commands` that the simple command `words` matches (see `dangerous`),
/// also through the script it hands to a shell and the commands `find` runs.
fn dangerous_command(words: &[String], commands: &[String], depth: usize) -> Option<String> {
    let words = strip_wrappers(words);
    let name = words.first()?;
    if depth < MAX_NESTING {
        if let Some(script) = nested_script(name, &words[1..]) {
            if let Some(rule) = dangerous_at(&script, commands, depth + 1) {
                return Some(rule);
            }
        }
        if base_name(name) == "find" {
            for command in find_commands(&words[1..]) {
                if let Some(rule) = dangerous_command(command, commands, depth + 1) {
                    return Some(rule);
                }
            }
        }
    }
    commands
        .iter()
        .find(|rule| rule_matches(rule, words))
        .map(|rule| rule.trim().to_owned())
}

/// The commands `find` runs: the words after each `-exec`, `-execdir`, `-ok` and `-okdir` up
/// to its `;` or `+` (one pass over `args`).
fn find_commands(args: &[String]) -> Vec<&[String]> {
    let mut found = Vec::new();
    let mut rest = args;
    while let Some(start) = rest
        .iter()
        .position(|word| matches!(word.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir"))
    {
        let after = &rest[start + 1..];
        let end = after
            .iter()
            .position(|word| word == ";" || word == "+")
            .unwrap_or(after.len());
        found.push(&after[..end]);
        rest = &after[end..];
    }
    found
}

/// Splits a command line into simple commands, each a list of words with
/// quotes and backslashes already resolved. With `comments`, a `#` at the
/// start of a word begins a comment; without, it is an ordinary character.
/// The text of each `$(…)` and backquoted command inside double quotes is
/// added to `quoted` (the words themselves are read as before).
fn simple_commands(line: &str, comments: bool, quoted: &mut Vec<String>) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    // A word has started (also an empty one such as `''`).
    let mut in_word = false;
    let mut chars = line.chars().peekable();
    let end_word = |word: &mut String, in_word: &mut bool, words: &mut Vec<String>| {
        if *in_word {
            words.push(std::mem::take(word));
            *in_word = false;
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    word.push(c);
                }
            }
            '"' => {
                in_word = true;
                // A command substitution being read: backquoted or not, its open
                // parentheses and its text so far.
                let mut sub: Option<(bool, usize, String)> = None;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => {
                            let escaped = match chars.peek() {
                                Some(&next @ ('"' | '\\' | '$' | '`')) => {
                                    chars.next();
                                    Some(next)
                                }
                                Some('\n') => {
                                    chars.next();
                                    None
                                }
                                _ => Some('\\'),
                            };
                            if let Some(escaped) = escaped {
                                word.push(escaped);
                                if let Some((_, _, text)) = &mut sub {
                                    text.push(escaped);
                                }
                            }
                        }
                        c => {
                            word.push(c);
                            let closed = match &mut sub {
                                None => false,
                                Some((true, _, text)) => {
                                    let end = c == '`';
                                    if !end {
                                        text.push(c);
                                    }
                                    end
                                }
                                Some((false, open, text)) => {
                                    if c == '(' {
                                        *open += 1;
                                    } else if c == ')' {
                                        *open -= 1;
                                    }
                                    let end = *open == 0;
                                    if !end {
                                        text.push(c);
                                    }
                                    end
                                }
                            };
                            if closed {
                                quoted.extend(sub.take().map(|(_, _, text)| text));
                            } else if sub.is_none() {
                                if c == '$' && chars.peek() == Some(&'(') {
                                    word.push('(');
                                    chars.next();
                                    sub = Some((false, 1, String::new()));
                                } else if c == '`' {
                                    sub = Some((true, 0, String::new()));
                                }
                            }
                        }
                    }
                }
                // A substitution still open where the quotes end is checked as far as it goes.
                quoted.extend(sub.map(|(_, _, text)| text));
            }
            '\\' => match chars.next() {
                // A line continuation joins the lines.
                Some('\n') | None => {}
                Some(next) => {
                    in_word = true;
                    word.push(next);
                }
            },
            '#' if comments && !in_word => {
                // A comment runs to the end of the line.
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
                end_word(&mut word, &mut in_word, &mut words);
                commands.push(std::mem::take(&mut words));
            }
            ' ' | '\t' => end_word(&mut word, &mut in_word, &mut words),
            // `2>&1` and `>&2` are redirections, not a background `&`.
            '&' if word.ends_with(['>', '<']) => {
                in_word = true;
                word.push(c);
            }
            // `&>file` and `&>>file` redirect too.
            '&' if chars.peek() == Some(&'>') => {
                end_word(&mut word, &mut in_word, &mut words);
                in_word = true;
                word.push(c);
            }
            ';' | '&' | '|' | '\n' | '\r' | '(' | ')' | '`' => {
                end_word(&mut word, &mut in_word, &mut words);
                commands.push(std::mem::take(&mut words));
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    end_word(&mut word, &mut in_word, &mut words);
    commands.push(words);
    commands.retain(|words| !words.is_empty());
    commands
}

/// The file name of a command word: `/usr/bin/rm` → `rm`.
fn base_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// `NAME=value` at the start of a command (an environment assignment).
fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Skips the words in front of the actual command (see `dangerous`).
fn strip_wrappers(words: &[String]) -> &[String] {
    let mut rest = words;
    loop {
        let Some(first) = rest.first() else {
            return rest;
        };
        let skip = match first.as_str() {
            "!" | "{" | "}" | "if" | "then" | "else" | "elif" | "do" | "while" | "until" => 1,
            word if is_assignment(word) => 1,
            word => match base_name(word) {
                // Short options that take a value, then long ones.
                "sudo" => {
                    1 + options(
                        &rest[1..],
                        "uUgpChDrRtT",
                        &[
                            "user",
                            "other-user",
                            "group",
                            "prompt",
                            "close-from",
                            "host",
                            "chdir",
                            "role",
                            "type",
                            "chroot",
                            "command-timeout",
                        ],
                    )
                }
                "doas" => 1 + options(&rest[1..], "uC", &[]),
                "env" => 1 + options(&rest[1..], "uCS", &["unset", "chdir", "split-string"]),
                "nice" => 1 + options(&rest[1..], "n", &["adjustment"]),
                "time" => 1 + options(&rest[1..], "fo", &["format", "output"]),
                "exec" => 1 + options(&rest[1..], "a", &[]),
                "nohup" | "command" | "builtin" => 1 + options(&rest[1..], "", &[]),
                // The command comes after a duration, a priority, a CPU mask or a file.
                "timeout" => 2 + options(&rest[1..], "sk", &["signal", "kill-after"]),
                "chrt" => {
                    2 + options(
                        &rest[1..],
                        "TPD",
                        &["sched-runtime", "sched-period", "sched-deadline"],
                    )
                }
                "taskset" => 2 + options(&rest[1..], "", &[]),
                "flock" => {
                    let file = 2 + options(&rest[1..], "wE", &["timeout", "conflict-exit-code"]);
                    // `flock FILE -c '…'` hands a script to a shell (`nested_script`).
                    match rest.get(file).map(String::as_str) {
                        Some("-c" | "--command") => 0,
                        _ => file,
                    }
                }
                "ionice" => {
                    1 + options(
                        &rest[1..],
                        "cnpPu",
                        &["class", "classdata", "pid", "pgid", "uid"],
                    )
                }
                "stdbuf" => 1 + options(&rest[1..], "ioe", &["input", "output", "error"]),
                "pkexec" => 1 + options(&rest[1..], "", &["user"]),
                "setsid" | "unbuffer" | "busybox" => 1 + options(&rest[1..], "", &[]),
                // The rest is a command line of its own (`ls | xargs rm -rf`).
                "xargs" => {
                    1 + options(
                        &rest[1..],
                        "adEILnPs",
                        &[
                            "arg-file",
                            "delimiter",
                            "max-args",
                            "max-procs",
                            "max-chars",
                            "process-slot-var",
                        ],
                    )
                }
                _ => 0,
            },
        };
        if skip == 0 {
            return rest;
        }
        rest = &rest[skip.min(rest.len())..];
    }
}

/// How many leading words of `words` are options (with their values) of a
/// wrapper command. `with_value`: short options that take a value (in the
/// same word or the next one); `long_with_value`: the same for `--long` ones.
fn options(words: &[String], with_value: &str, long_with_value: &[&str]) -> usize {
    let mut count = 0;
    while let Some(word) = words.get(count) {
        if word == "--" {
            return count + 1;
        }
        if let Some(long) = word.strip_prefix("--") {
            count += 1;
            if !long.contains('=') && long_with_value.contains(&long) {
                count += 1;
            }
            continue;
        }
        let Some(short) = word.strip_prefix('-').filter(|short| !short.is_empty()) else {
            return count;
        };
        count += 1;
        // `nice -5` and similar: a number is the option's value itself.
        if short.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        // The first option letter that takes a value swallows the rest of the
        // word, or the next word when it is the last letter.
        if let Some(index) = short.find(|c| with_value.contains(c)) {
            if index + 1 == short.len() {
                count += 1;
            }
        }
    }
    count.min(words.len())
}

/// The script of `sh -c '…'` (and other shells), `su -c '…'`, `flock FILE -c '…'`, `eval …`
/// or `watch …`.
fn nested_script(name: &str, args: &[String]) -> Option<String> {
    match base_name(name) {
        "eval" => Some(args.join(" ")),
        // watch hands its words to `sh -c`, joined.
        "watch" => {
            let rest = &args[options(args, "nq", &["interval", "equexit"])..];
            (!rest.is_empty()).then(|| rest.join(" "))
        }
        "flock" => {
            let index = args
                .iter()
                .position(|arg| arg == "-c" || arg == "--command")?;
            args.get(index + 1).cloned()
        }
        "sh" | "bash" | "dash" | "zsh" | "ksh" | "mksh" | "fish" | "su" => {
            let index = args.iter().position(|arg| {
                arg == "--command"
                    || arg.starts_with("--command=")
                    || (arg.starts_with('-') && !arg.starts_with("--") && arg[1..].contains('c'))
            })?;
            if let Some(script) = args[index].strip_prefix("--command=") {
                return Some(script.to_owned());
            }
            args.get(index + 1).cloned()
        }
        _ => None,
    }
}

/// Options that count as the same, per command.
const FLAG_ALIASES: &[(&str, &[&[&str]])] = &[
    ("rm", &[&["-r", "-R", "--recursive"], &["-f", "--force"]]),
    ("kill", &[&["-9", "-KILL", "-SIGKILL", "-s9"]]),
];

/// One option a rule asks for, with the spellings that count as it.
fn alternatives(command: &str, flag: &str) -> Vec<String> {
    for (name, groups) in FLAG_ALIASES {
        if *name == command {
            if let Some(group) = groups.iter().find(|group| group.contains(&flag)) {
                return group.iter().map(|alias| alias.to_string()).collect();
            }
        }
    }
    vec![flag.to_owned()]
}

/// The options and plain arguments of a command (the words after its name).
struct Args<'a> {
    /// Every option word as written (`-rf`, `--force`, `--color=auto` → `--color`).
    words: Vec<&'a str>,
    /// Letters of bundled short options (`-rf` → `r`, `f`).
    letters: Vec<char>,
    positional: Vec<&'a str>,
}

fn split_args(args: &[String]) -> Args<'_> {
    let mut out = Args {
        words: Vec::new(),
        letters: Vec::new(),
        positional: Vec::new(),
    };
    let mut only_positional = false;
    for arg in args {
        if only_positional || arg == "-" || !arg.starts_with('-') {
            out.positional.push(arg);
        } else if arg == "--" {
            only_positional = true;
        } else if arg.starts_with("--") {
            out.words.push(arg.split('=').next().unwrap_or(arg));
        } else {
            out.words.push(arg);
            out.letters.extend(arg[1..].chars());
        }
    }
    out
}

/// True if a single option spelling (`-r`, `-9`, `--force`) is among `args`.
fn has_option(args: &Args, spelling: &str) -> bool {
    if args.words.contains(&spelling) {
        return true;
    }
    // A single letter may also sit in a bundle; numbers and words may not.
    match spelling
        .strip_prefix('-')
        .map(|rest| rest.chars().collect::<Vec<_>>())
    {
        Some(letters) if letters.len() == 1 && letters[0].is_ascii_alphabetic() => {
            args.letters.contains(&letters[0])
        }
        _ => false,
    }
}

fn rule_matches(rule: &str, words: &[String]) -> bool {
    let mut rule_words = rule.split_whitespace();
    let (Some(rule_name), Some(name)) = (rule_words.next(), words.first()) else {
        return false;
    };
    let (rule_name, name) = (base_name(rule_name), base_name(name));
    let name_matches = name == rule_name
        || name
            .strip_prefix(rule_name)
            .is_some_and(|rest| rest.starts_with('.'));
    if rule_name.is_empty() || !name_matches {
        return false;
    }
    let args = split_args(&words[1..]);
    let mut positional = args.positional.iter();
    for rule_word in rule_words {
        if rule_word.starts_with('-') && rule_word != "-" {
            // A rule bundle `-rf` asks for each of its letters; `-9` and `--force` are one option.
            let rest = &rule_word[1..];
            let wanted: Vec<String> =
                if !rule_word.starts_with("--") && rest.chars().all(|c| c.is_ascii_alphabetic()) {
                    rest.chars().map(|c| format!("-{c}")).collect()
                } else {
                    vec![rule_word.to_owned()]
                };
            let found = wanted.iter().all(|flag| {
                alternatives(rule_name, flag)
                    .iter()
                    .any(|spelling| has_option(&args, spelling))
            });
            if !found {
                return false;
            }
        } else if !positional.any(|arg| *arg == rule_word) {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// Line buffer
// ---------------------------------------------------------------------------

/// Longest line kept, in bytes; longer input makes the buffer uncertain.
const MAX_LINE: usize = 64 * 1024;

/// Escape sequence being read.
#[derive(Clone, Debug, Default, PartialEq)]
enum Escape {
    #[default]
    None,
    /// After ESC.
    Start,
    /// After ESC [ (CSI), with the parameter bytes so far.
    Csi(Vec<u8>),
    /// After ESC O (SS3): one more byte follows.
    Ss3,
}

/// Best-effort copy of the command line typed into a pane.
///
/// It is fed exactly the bytes that Patina sends to the pane's PTY for keys
/// and pastes, and follows the simple edits a shell's line editor makes:
/// printable text and bracketed pastes are appended, Backspace/DEL removes a
/// character, Ctrl+U clears the line, Ctrl+W and ESC DEL (Ctrl+Backspace)
/// remove a word, Ctrl+C resets, Ctrl+D resets an empty line, and CR or LF
/// submits the line.
///
/// Limits: the buffer only sees what is typed, never what the shell shows.
/// Once the cursor moves (arrows, Home/End, Ctrl+A/E, Alt+B/F), text comes
/// from elsewhere (history with Up/Down or Ctrl+R, Tab completion, Ctrl+Y,
/// Alt+.), or text is edited in the middle of the line, the real line is no
/// longer known: the buffer then reports `uncertain()` until the next Enter or
/// reset, and only what it knows can still be checked. It does not know
/// whether a shell prompt is waiting at all (an editor or `less` in the
/// foreground gets the same bytes), nor about continuation lines after an
/// unclosed quote or a trailing backslash.
#[derive(Clone, Debug, Default)]
pub struct LineBuffer {
    line: String,
    uncertain: bool,
    escape: Escape,
    /// Inside a bracketed paste (between ESC [200~ and ESC [201~).
    paste: bool,
    /// Bytes of an incomplete UTF-8 character.
    utf8: Vec<u8>,
}

impl LineBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// The command line as far as it is known.
    pub fn line(&self) -> &str {
        &self.line
    }

    /// True if the line may differ from what the shell has (see the type's docs).
    pub fn uncertain(&self) -> bool {
        self.uncertain
    }

    /// The shell may have changed the line in a way the buffer cannot follow: the line becomes
    /// uncertain and keeps the known text (so a check still sees it).
    pub fn mark_uncertain(&mut self) {
        self.uncertain = true;
    }

    /// Forgets the line, e.g. when a new prompt is known to start.
    pub fn reset(&mut self) {
        let paste = self.paste;
        *self = Self::default();
        // A paste in progress still ends with its closing sequence.
        self.paste = paste;
    }

    /// What `feed(bytes)` would return, without changing the buffer: lets the
    /// caller check a chunk (a key, or a paste without bracketed paste mode)
    /// before it is forwarded to the PTY.
    pub fn peek(&self, bytes: &[u8]) -> Option<String> {
        self.clone().feed(bytes)
    }

    /// Takes the bytes sent to the PTY. Returns the submitted line if they
    /// contain an Enter (CR or LF outside a bracketed paste); several submitted
    /// lines are joined with `\n`. After an Enter the buffer starts afresh.
    pub fn feed(&mut self, bytes: &[u8]) -> Option<String> {
        let mut submitted: Option<String> = None;
        for &byte in bytes {
            if let Some(line) = self.byte(byte) {
                match &mut submitted {
                    Some(all) => {
                        all.push('\n');
                        all.push_str(&line);
                    }
                    None => submitted = Some(line),
                }
            }
        }
        submitted
    }

    fn byte(&mut self, byte: u8) -> Option<String> {
        match std::mem::take(&mut self.escape) {
            Escape::None => {}
            Escape::Start => {
                match byte {
                    b'[' => self.escape = Escape::Csi(Vec::new()),
                    b'O' => self.escape = Escape::Ss3,
                    // ESC DEL / ESC BS: delete the word left of the cursor.
                    0x7f | 0x08 if !self.paste => self.delete_word(char::is_alphanumeric),
                    // ESC d (Ctrl+Delete) deletes the word right of the cursor:
                    // nothing, while the cursor is known to be at the end.
                    b'd' if !self.paste => {}
                    // ESC ESC: the second one starts a new sequence.
                    0x1b => self.escape = Escape::Start,
                    // Any other Alt+key moves the cursor or edits (Alt+B/F, Alt+.).
                    _ if !self.paste => self.uncertain = true,
                    _ => {}
                }
                return None;
            }
            Escape::Ss3 => {
                if !self.paste {
                    self.uncertain = true;
                }
                return None;
            }
            Escape::Csi(mut params) => {
                match byte {
                    0x20..=0x3f if params.len() < 16 => {
                        params.push(byte);
                        self.escape = Escape::Csi(params);
                    }
                    0x40..=0x7e => self.csi(&params, byte),
                    // Broken sequence: the shell's view is unclear.
                    _ => self.uncertain = true,
                }
                return None;
            }
        }
        if byte == 0x1b {
            self.flush_utf8();
            self.escape = Escape::Start;
            return None;
        }
        if self.paste {
            match byte {
                b'\r' | b'\n' => self.push('\n'),
                b'\t' => self.push('\t'),
                0x00..=0x1f | 0x7f => {}
                _ => self.utf8_byte(byte),
            }
            return None;
        }
        match byte {
            b'\r' | b'\n' => return Some(self.submit()),
            // Ctrl+O: operate-and-get-next submits the line, then recalls the next one.
            0x0f => {
                let line = self.submit();
                self.uncertain = true;
                return Some(line);
            }
            0x7f | 0x08 => {
                self.flush_utf8();
                self.line.pop();
            }
            0x03 => self.reset(),
            0x04 => {
                // Ctrl+D on an empty line ends the shell; otherwise it deletes
                // the character under the cursor (none at the end of the line).
                if self.line.is_empty() {
                    self.reset();
                }
            }
            0x15 => {
                self.flush_utf8();
                self.line.clear();
            }
            0x17 => self.delete_word(|c| !c.is_whitespace()),
            // Ctrl+L redraws the screen, the line stays.
            0x0c => {}
            // Everything else moves the cursor, recalls or completes text
            // (Ctrl+A/E/K/R/Y, Tab, …).
            0x00..=0x1f => {
                self.flush_utf8();
                self.uncertain = true;
            }
            _ => self.utf8_byte(byte),
        }
        None
    }

    /// The end of a CSI sequence.
    fn csi(&mut self, params: &[u8], last: u8) {
        match (params, last) {
            (b"200", b'~') => self.paste = true,
            (b"201", b'~') => self.paste = false,
            // Focus in/out reports do not change the line.
            (b"", b'I' | b'O') => {}
            // Arrows, Home/End, Delete, history, function keys, mouse reports.
            _ if !self.paste => self.uncertain = true,
            _ => {}
        }
    }

    fn submit(&mut self) -> String {
        self.flush_utf8();
        let line = std::mem::take(&mut self.line);
        self.reset();
        line
    }

    fn push(&mut self, c: char) {
        if self.line.len() + c.len_utf8() > MAX_LINE {
            self.uncertain = true;
        } else {
            self.line.push(c);
        }
    }

    fn utf8_byte(&mut self, byte: u8) {
        self.utf8.push(byte);
        match std::str::from_utf8(&self.utf8) {
            Ok(text) => {
                let text = text.to_owned();
                self.utf8.clear();
                text.chars().for_each(|c| self.push(c));
            }
            // Incomplete: wait for the next byte.
            Err(err) if err.error_len().is_none() && self.utf8.len() < 4 => {}
            Err(_) => {
                self.utf8.clear();
                self.uncertain = true;
            }
        }
    }

    /// An incomplete UTF-8 character before a control byte is garbage.
    fn flush_utf8(&mut self) {
        if !self.utf8.is_empty() {
            self.utf8.clear();
            self.uncertain = true;
        }
    }

    /// Removes trailing characters that are not part of a word, then the word
    /// (`in_word` tells which characters belong to it).
    fn delete_word(&mut self, in_word: fn(char) -> bool) {
        self.flush_utf8();
        while self.line.chars().next_back().is_some_and(|c| !in_word(c)) {
            self.line.pop();
        }
        while self.line.chars().next_back().is_some_and(in_word) {
            self.line.pop();
        }
    }
}

/// The first dangerous line of `text` and the rule it matches. Every line is
/// checked on its own first, so the confirmation can show the line that
/// matters; then the whole text, which catches commands continued over lines.
pub fn dangerous_line(text: &str, commands: &[String]) -> Option<(String, String)> {
    if commands.is_empty() {
        return None;
    }
    text.lines()
        .find_map(|line| dangerous(line, commands).map(|rule| (line.to_owned(), rule)))
        .or_else(|| dangerous(text, commands).map(|rule| (text.to_owned(), rule)))
}

/// The part of a paste that a shell without bracketed paste would run right
/// away: everything up to and including the last line break. Empty if the text
/// has no line break.
pub fn pasted_complete_lines(text: &str) -> &str {
    match text.rfind(['\n', '\r']) {
        Some(index) => &text[..=index],
        None => "",
    }
}

// ---------------------------------------------------------------------------
// Confirmation
// ---------------------------------------------------------------------------

/// Most live host names the confirmation lists by name.
pub const MAX_HOSTS_SHOWN: usize = 5;
/// Longest command shown in the confirmation, in characters.
const MAX_COMMAND_CHARS: usize = 80;

/// Why input is held back: a dangerous command bound for live hosts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveWarning {
    /// The dangerous command line, as far as Patina knows it.
    pub line: String,
    /// The rule of `confirm_commands` it matches, as written there.
    pub rule: String,
    /// Names of the live hosts that would run it, in target order.
    pub hosts: Vec<String>,
    /// Patina's copy of a typed line may differ from the shell's
    /// (see `LineBuffer::uncertain`).
    pub uncertain: bool,
    /// The plugin that sends the text (`rule` is then empty and `hosts` names every target).
    pub plugin: Option<crate::plugin::Sender>,
    /// A rule wants to run the command (see `rules_app.rs`; `rule` is then empty).
    pub from_rule: Option<Box<crate::rules::ask::Ask>>,
    /// The live warning that follows a rule's question the user approved: its answer is that
    /// rule's (logged, loop protection set when it runs); the dialog shows as any live warning.
    pub after_rule: Option<Box<crate::rules::ask::Ask>>,
}

/// Input held back until the user answers the confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRun {
    pub origin: Origin,
    /// The input as it was about to be sent (for a paste: the pasted text).
    pub bytes: Vec<u8>,
    /// Every pane it was going to, live or not; "Run" sends to exactly these.
    pub targets: Vec<PaneId>,
    pub warning: LiveWarning,
}

/// Answers of the confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Send the held input.
    Run,
    /// Drop the held input (the input line keeps its text).
    Cancel,
}

/// The command as shown in the confirmation: one line, control characters
/// replaced, long ones shortened. Bidi controls and invisible format
/// characters become '�', so they can neither reorder the question nor
/// use up its length unseen.
fn shown_command(line: &str) -> String {
    let flat: String = line
        .chars()
        .map(|c| {
            if c.is_control() {
                ' '
            } else if crate::cleantext::is_invisible_format(c) {
                '\u{FFFD}'
            } else {
                c
            }
        })
        .collect();
    let flat = flat.trim();
    if flat.chars().count() > MAX_COMMAND_CHARS {
        let mut cut: String = flat.chars().take(MAX_COMMAND_CHARS - 1).collect();
        cut.push('…');
        cut
    } else {
        flat.to_owned()
    }
}

/// The question of the confirmation, e.g. "Run “rm -rf /tmp/x” on 2 live hosts?".
pub fn question(pending: &PendingRun) -> String {
    if let Some(ask) = &pending.warning.from_rule {
        if ask.agent.is_some() {
            return tr("The AI agent wants to run this command:").to_owned();
        }
        // The command itself follows in full, its values highlighted.
        return fill(
            tr("Rule “{rule}” wants to run this command:"),
            &[("rule", &shown_command(&ask.rule))],
        );
    }
    let command = shown_command(&pending.warning.line);
    let count = pending.warning.hosts.len();
    if let Some(plugin) = &pending.warning.plugin {
        // The text itself follows in full (`plugin_lines`), not cut into the question.
        let template = if count == 1 {
            tr("Plugin “{plugin}” wants to type this text into {host}:")
        } else {
            tr("Plugin “{plugin}” wants to type this text into {count} panes:")
        };
        let host = pending
            .warning
            .hosts
            .first()
            .map(|host| shown_command(host))
            .unwrap_or_default();
        // Fixed values first: the command and the plugin's title are not ours.
        return fill(
            template,
            &[
                ("count", &count.to_string()),
                ("host", &host),
                ("plugin", &shown_command(&plugin.title)),
            ],
        );
    }
    let template = if count == 1 {
        tr("Run “{command}” on 1 live host?")
    } else {
        tr("Run “{command}” on {count} live hosts?")
    };
    // The count first: the command is user text and may contain "{count}".
    fill(
        template,
        &[("count", &count.to_string()), ("command", &command)],
    )
}

/// A held text of a plugin as the confirmation shows it, line by line, every line in full
/// (the text is at most `api::MAX_SEND` bytes): tabs and any other control character as a
/// visible sign (U+2409 "␉" and the like), hidden format characters as "�". `None` for input
/// that is not a plugin's.
pub fn plugin_lines(pending: &PendingRun) -> Option<Vec<String>> {
    pending.warning.plugin.as_ref()?;
    let text = String::from_utf8_lossy(&pending.bytes);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    Some(
        text.split('\n')
            .map(|line| line.chars().map(visible_char).collect())
            .collect(),
    )
}

/// A character of a held text, made visible if it would not be seen.
fn visible_char(c: char) -> char {
    match c {
        // The Control Pictures block: U+2400 + code for C0, U+2421 for DEL.
        '\0'..='\u{1f}' => char::from_u32(0x2400 + c as u32).unwrap_or('�'),
        '\u{7f}' => '\u{2421}',
        c if c.is_control() || crate::cleantext::is_invisible_format(c) => '�',
        c => c,
    }
}

/// What a plugin's held text does once sent: whether Enter follows, and whether its line breaks
/// run the lines before them. Empty for input that is not a plugin's (sent by it, or one of its
/// snippets, see `App::hold_plugin_snippet`).
pub fn plugin_notes(pending: &PendingRun) -> Vec<&'static str> {
    let enter = match pending.origin {
        Origin::Plugin(_, enter) => enter,
        Origin::Snippet(_, enter) if pending.warning.plugin.is_some() => enter,
        _ => return Vec::new(),
    };
    let mut notes = vec![if enter {
        tr("Then Enter is pressed: the text runs at once.")
    } else {
        tr("Enter is not pressed: the text waits on the command line.")
    }];
    let text = String::from_utf8_lossy(&pending.bytes);
    if text.trim_end_matches('\n').contains('\n') || (!enter && text.ends_with('\n')) {
        notes.push(tr("Its line breaks can run each line as it arrives."));
    }
    notes
}

/// The label of the button that sends the held input.
pub fn send_label(pending: &PendingRun) -> &'static str {
    if pending.warning.from_rule.is_some() {
        return tr("Run");
    }
    match pending.origin {
        Origin::Plugin(_, true) => tr("Send and run"),
        Origin::Plugin(_, false) => tr("Send"),
        // A paste (or a snippet without Enter) only inserts text; the rest runs something.
        Origin::Paste(_) | Origin::Snippet(_, false) => tr("Paste"),
        _ => tr("Run"),
    }
}

/// For a paste into several panes: the line the multi-line paste confirmation
/// would have shown, so one dialog covers both questions.
pub fn paste_note(pending: &PendingRun) -> Option<String> {
    let (source, snippet, editor) = match pending.origin {
        Origin::Paste(source) => (source, None, false),
        Origin::Snippet(source, enter) => (source, Some(enter), false),
        Origin::Editor(source) => (source, Some(true), true),
        Origin::Typed(_) | Origin::InputLine(_) | Origin::Plugin(..) => return None,
    };
    let text = String::from_utf8_lossy(&pending.bytes).into_owned();
    let paste = crate::modules::broadcast::ring::PendingPaste {
        source,
        text,
        targets: pending.targets.clone(),
        snippet,
        editor,
    };
    (paste.panes() > 1).then(|| crate::modules::broadcast::ring::question(&paste))
}

/// The pane and the host a rule's command would run in, as the confirmation names them.
pub fn rule_lines(ask: &crate::rules::ask::Ask) -> Vec<String> {
    let mut lines = vec![fill(
        tr("Pane: {pane}"),
        &[("pane", &shown_command(&ask.pane_label))],
    )];
    if let Some(host) = &ask.host {
        lines.push(fill(tr("Host: {host}"), &[("host", &shown_command(host))]));
    }
    lines
}

/// The hints below a rule's command in the confirmation.
pub fn rule_hints(ask: &crate::rules::ask::Ask) -> Vec<String> {
    let mut hints = Vec::new();
    if ask.agent.is_some() {
        hints.push(
            tr("Proposed by the AI model: check it before you run it. Patina found it read-only.")
                .to_owned(),
        );
    }
    if ask
        .parts
        .iter()
        .any(|part| matches!(part, crate::rules::template::Part::Value { .. }))
    {
        hints.push(
            tr("Highlighted parts come from the output; Patina quotes them for the shell.")
                .to_owned(),
        );
    }
    if ask.changed {
        hints.push(
            tr("Control characters were removed from a value, or it was shortened.").to_owned(),
        );
    }
    if ask.unusual {
        hints.push(tr("A value contains !, which csh reads differently.").to_owned());
    }
    if ask.live {
        hints.push(tr("This pane is a live host.").to_owned());
    }
    if ask.broadcast {
        hints.push(tr("Only this pane gets the command, never a broadcast.").to_owned());
    }
    if let Some(why) = ask.why {
        hints.push(fill(
            tr("Not run automatically: {why}"),
            &[("why", why.message())],
        ));
    }
    hints
}

/// The confirmation's part for a rule's command: the command with its values highlighted, the
/// pane and the host, the hints.
fn rule_part<'a>(ask: &crate::rules::ask::Ask) -> Element<'a, Msg> {
    use crate::rules::template::Part;
    use iced::widget::rich_text;
    let t = theme::tokens();
    let runs: Vec<String> = ask
        .parts
        .iter()
        .map(|part| match part {
            Part::Text(text) => text.chars().map(visible_char).collect(),
            Part::Value { quoted, .. } => quoted.chars().map(visible_char).collect(),
        })
        .collect();
    // Masked as one command: a find may run over a value's edge.
    let shown = crate::present_view::shown_parts(runs.iter().map(String::as_str));
    let spans: Vec<iced::widget::text::Span<'a, (), iced::Font>> = ask
        .parts
        .iter()
        .zip(shown)
        .map(|(part, run)| match part {
            Part::Text(_) => span(run).color(t.text),
            Part::Value { .. } => span(run)
                .color(t.copper_text_strong)
                .background(t.copper_soft),
        })
        .collect();
    let command = rich_text(spans)
        .size(theme::dim::font_small())
        .font(crate::fonts::TERMINAL_FONT)
        .wrapping(iced::widget::text::Wrapping::Glyph);
    let mut content = column![overlay::inset(command)
        .padding([theme::dim::space_m(), theme::dim::space_l()])
        .width(Length::Fill)]
    .spacing(theme::dim::scaled(14.0));
    let mut place = row![]
        .spacing(theme::dim::space_l())
        .align_y(iced::Alignment::Center);
    for line in rule_lines(ask) {
        place = place.push(
            text(line)
                .size(theme::dim::font_ui())
                .color(t.text_secondary),
        );
    }
    if ask.live {
        place = place.push(live_tag());
    }
    content = content.push(place);
    for hint in rule_hints(ask) {
        content = content.push(overlay::hint(hint));
    }
    content.into()
}

/// The live host names listed in the confirmation, at most `MAX_HOSTS_SHOWN`,
/// then "and N more".
pub fn host_lines(hosts: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = hosts
        .iter()
        .take(MAX_HOSTS_SHOWN)
        .map(|host| shown_command(host))
        .collect();
    if hosts.len() > MAX_HOSTS_SHOWN {
        lines.push(fill(
            tr("and {count} more"),
            &[("count", &(hosts.len() - MAX_HOSTS_SHOWN).to_string())],
        ));
    }
    lines
}

/// The "LIVE" pill in a live pane's header row.
pub fn live_tag<'a, M: 'a>() -> Element<'a, M> {
    container(
        text(tr("LIVE"))
            .size(theme::dim::font_caption())
            .font(crate::fonts::UI_SEMIBOLD),
    )
    .padding(theme::pill_padding())
    .style(theme::pill_style(theme::PillKind::Live))
    .into()
}

/// The modal confirmation before a dangerous command reaches live hosts.
/// Cancel is the default: Enter and Escape cancel, as does a click beside the
/// panel; only the button or Ctrl+Enter runs the command.
/// `shown`: the control the keyboard focus ring is drawn on (Cancel, Run).
pub fn confirm_dialog(pending: &PendingRun, anim: f32, shown: Option<usize>) -> Element<'_, Msg> {
    let t = theme::tokens();
    let header = row![
        overlay::icon_tile(Glyph::Warning, PillKind::Live),
        text(question(pending))
            .size(theme::dim::font_heading())
            .font(crate::fonts::UI_SEMIBOLD)
            .width(Length::Fill)
    ]
    .spacing(theme::dim::space_l())
    .align_y(iced::Alignment::Center);
    let mut content = column![header].spacing(theme::dim::scaled(14.0));
    if let Some(ask) = &pending.warning.from_rule {
        content = content.push(rule_part(ask));
        return confirm_card(pending, content, anim, shown);
    }
    if let Some(note) = paste_note(pending) {
        content = content.push(
            text(note)
                .size(theme::dim::font_ui())
                .color(t.text_secondary),
        );
    }
    if let Some(lines) = plugin_lines(pending) {
        let shown = column(lines.into_iter().map(|line| {
            text(line)
                .size(theme::dim::font_small())
                .font(crate::fonts::TERMINAL_FONT)
                .wrapping(iced::widget::text::Wrapping::Glyph)
                .into()
        }))
        .spacing(theme::dim::scaled(2.0))
        .width(Length::Fill);
        // All of it, scrolled when long (at most `api::MAX_SEND` bytes).
        content = content.push(
            overlay::inset(
                iced::widget::scrollable(shown)
                    .direction(theme::scroll_vertical())
                    .style(theme::scrollbar_style),
            )
            .padding([theme::dim::space_m(), theme::dim::space_l()])
            .width(Length::Fill)
            .max_height(theme::dim::scaled(220.0)),
        );
        for note in plugin_notes(pending) {
            content = content.push(
                text(note)
                    .size(theme::dim::font_ui())
                    .color(t.text_secondary),
            );
        }
    }
    let hosts = column(host_lines(&pending.warning.hosts).into_iter().map(|host| {
        text(host)
            .size(theme::dim::font_small())
            .font(crate::fonts::TERMINAL_FONT)
            .color(t.text_icon)
            .into()
    }))
    .spacing(theme::dim::scaled(3.0));
    content = content.push(
        overlay::inset(hosts)
            .padding([theme::dim::space_m(), theme::dim::space_l()])
            .width(Length::Fill),
    );
    if pending.warning.plugin.is_some() {
        content = content.push(overlay::hint(tr(
            "A plugin wants to type this. Send it only if you expect it.",
        )));
    } else {
        let rule = fill(
            tr("Matches the rule “{rule}”."),
            &[("rule", &shown_command(&pending.warning.rule))],
        );
        content = content.push(overlay::hint(rule));
    }
    if pending.warning.uncertain {
        content = content.push(overlay::hint(tr(
            "The line was edited in ways Patina cannot follow; the shell may see more.",
        )));
    }
    content = content.push(overlay::hint(tr("Enter cancels, Ctrl+Enter confirms.")));
    confirm_card(pending, content, anim, shown)
}

/// The card of the confirmation around `content`, with its buttons.
fn confirm_card<'a>(
    pending: &PendingRun,
    content: iced::widget::Column<'a, Msg>,
    anim: f32,
    shown: Option<usize>,
) -> Element<'a, Msg> {
    // Cancel is the default (Enter, Escape, a click beside the card); only this button or Ctrl+Enter runs.
    let radius = theme::dim::radius_button_large();
    // A rule's question opens by itself while the user may be typing: its Run button takes
    // no keyboard focus (Tab stays on Cancel), only a click or Ctrl+Enter runs.
    let from_rule = pending.warning.from_rule.is_some();
    let buttons = focus::scoped(Scope::RunConfirm, shown, || {
        let run = overlay::action(send_label(pending), ButtonKind::Danger, Some(Msg::Run));
        row![
            iced::widget::space::horizontal(),
            focus::control(
                overlay::action(tr("Cancel"), ButtonKind::Secondary, Some(Msg::Cancel)),
                Spec::press(Some(Msg::Cancel)),
                radius
            ),
            if from_rule {
                run
            } else {
                focus::control(run, Spec::press(Some(Msg::Run)), radius)
            },
        ]
        .spacing(theme::dim::space_m())
    });
    let mut content = content.push(buttons);
    if from_rule {
        content = content.push(overlay::hint(tr("Click Run or press Ctrl+Enter to run.")));
    }
    let card = overlay::card(content, CardKind::Panel, anim)
        .padding(theme::dim::scaled(22.0))
        .width(Length::Fixed(theme::dim::confirm_width()));
    overlay::modal(card, Place::Center, Some(Msg::Cancel), anim)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_confirm_commands;

    #[test]
    fn live_hosts_default_pattern() {
        let pattern = crate::config::DEFAULT_LIVE_PATTERN;
        for host in [
            "dns-live-01",
            "DNS-LIVE-01",
            "web-live-a.example.com",
            "root@db-live-2",
            "a-live-",
        ] {
            assert!(is_live(host, pattern), "{host}");
        }
        for host in [
            "dns-live01",
            "live-dns-01",
            "dns-live",
            "dnslive-01",
            "deliver-01",
            "",
            "dns-test-01",
            "-live",
        ] {
            assert!(!is_live(host, pattern), "{host}");
        }
    }

    #[test]
    fn live_hosts_globs_and_lists() {
        assert!(is_live("prod-db1", "prod-*"));
        assert!(
            !is_live("db-prod-1", "prod-*"),
            "a glob matches the whole name"
        );
        assert!(is_live("db-prod-1", "*prod*"));
        assert!(is_live(
            "web1.live.example.com",
            "staging, *.live.example.com"
        ));
        assert!(is_live("staging", " staging ,*.live.example.com"));
        assert!(is_live("db7", "db?"));
        assert!(!is_live("db17", "db?"));
        assert!(is_live("db17", "db??"));
        assert!(is_live("x", "*"));
        assert!(is_live("a-b-c", "a*b*c"));
        assert!(!is_live("a-b-d", "a*b*c"));
        assert!(is_live("aaab", "*a*ab"));
        assert!(is_live("Prod-DB", "PROD-*"), "case does not matter");
        // Empty patterns and entries match nothing.
        for pattern in ["", " ", ",", " , ,"] {
            assert!(!is_live("dns-live-01", pattern), "{pattern:?}");
        }
        assert!(is_live("dns-live-01", ",, -live-,"));
    }

    fn check(line: &str) -> Option<String> {
        dangerous(line, &default_confirm_commands())
    }

    #[test]
    fn dangerous_basic_rules() {
        for (line, rule) in [
            ("rm -rf /tmp/x", "rm -rf"),
            ("reboot", "reboot"),
            ("shutdown -h now", "shutdown"),
            ("poweroff", "poweroff"),
            ("halt", "halt"),
            ("init 0", "init 0"),
            ("init 6", "init 6"),
            ("systemctl stop nginx", "systemctl stop"),
            ("systemctl --now disable sshd", "systemctl disable"),
            ("systemctl -q restart nginx.service", "systemctl restart"),
            ("dnf -y remove httpd", "dnf remove"),
            ("yum remove httpd", "yum remove"),
            ("apt remove nginx", "apt remove"),
            ("apt-get -y remove nginx", "apt-get remove"),
            ("apt purge nginx", "apt purge"),
            ("zypper remove vim", "zypper remove"),
            ("mkfs /dev/sdb1", "mkfs"),
            ("mkfs.ext4 /dev/sdb1", "mkfs"),
            ("wipefs -a /dev/sdb", "wipefs"),
            ("dd if=/dev/zero of=/dev/sda bs=1M", "dd"),
            ("kill -9 1", "kill -9 1"),
            ("kill -KILL 1", "kill -9 1"),
            ("kill -9 -1", "kill -9 -1"),
        ] {
            assert_eq!(check(line).as_deref(), Some(rule), "{line}");
        }
    }

    #[test]
    fn dangerous_option_bundles() {
        for line in [
            "rm -rf /",
            "rm -fr /",
            "rm -r -f /",
            "rm -f -r /",
            "rm -Rf /",
            "rm -rfv /",
            "rm -v -R --force /",
            "rm --recursive --force /",
            "rm --force -r dir",
            "/usr/bin/rm -rf /",
            "rm -rf -- -weird",
        ] {
            assert_eq!(check(line).as_deref(), Some("rm -rf"), "{line}");
        }
        for line in [
            "rm -r dir",
            "rm -f file",
            "rm file",
            "rm -- -rf",
            "rm ./-rf",
            "rm --recursive dir",
            "rm -i -r x",
        ] {
            assert_eq!(check(line), None, "{line}");
        }
        // A rule written as a bundle in another order is the same rule.
        assert_eq!(
            dangerous("rm -r -f x", &["rm -fr".to_owned()]).as_deref(),
            Some("rm -fr")
        );
        assert_eq!(
            dangerous("rm -rf x", &["rm --force".to_owned()]).as_deref(),
            Some("rm --force")
        );
        // A numeric option is a whole word, not a bundle of digits.
        assert_eq!(check("kill -19 1"), None);
        assert_eq!(check("kill -9 12"), None);
        assert_eq!(check("kill 1"), None);
    }

    #[test]
    fn dangerous_does_not_match_lookalikes() {
        for line in [
            "ddrescue /dev/sda out.img",
            "add something",
            "git add .",
            "echo dd",
            "echo rm -rf /",
            "systemctl status nginx",
            "systemctl start nginx",
            "apt install remove-me",
            "dnf install nginx",
            "mkfsx /dev/sda",
            "initctl 0",
            "init 3",
            "rebooter",
            "ls -la",
            "",
            "   ",
            "grep 'rm -rf' notes.txt",
            "echo \"; rm -rf /\"",
            "echo hi # rm -rf /",
            "man reboot",
            "sudo -l",
            "command -v",
        ] {
            assert_eq!(check(line), None, "{line:?}");
        }
    }

    #[test]
    fn dangerous_finds_every_simple_command() {
        for line in [
            "cd /tmp && rm -rf x",
            "cd /tmp; rm -rf x",
            "false || reboot",
            "ls | dd of=/dev/sda",
            "sleep 5 & reboot",
            "echo a\nreboot",
            "(cd /x; rm -rf y)",
            "echo $(reboot)",
            "echo `reboot`",
            "true;reboot",
            "true&&reboot",
            "true|reboot",
            "if true; then reboot; fi",
            "for x in a; do rm -rf $x; done",
            "! reboot",
            "{ reboot; }",
            "echo hi 2>&1 && reboot",
            "dd if=/dev/zero of=x 2>&1",
            "reboot &>/dev/null",
        ] {
            assert!(check(line).is_some(), "{line:?}");
        }
        assert_eq!(
            check("echo x 2>&1"),
            None,
            "a redirection is not a command separator"
        );
        assert_eq!(check("reboot_now"), None);
    }

    #[test]
    fn dangerous_checks_past_a_comment_sign_for_zsh() {
        // An interactive zsh reads `#` as an ordinary word by default, so the
        // `;` still separates a second command.
        assert_eq!(
            check("echo done #; rm -rf ~/data").as_deref(),
            Some("rm -rf")
        );
        assert_eq!(check("echo a #x && reboot").as_deref(), Some("reboot"));
        assert_eq!(
            dangerous_line(
                "ls\necho done #; rm -rf ~/data\n",
                &default_confirm_commands()
            ),
            Some(("echo done #; rm -rf ~/data".to_owned(), "rm -rf".to_owned()))
        );
        // A `#` that only starts arguments stays harmless in either reading.
        assert_eq!(check("echo hi # rm -rf /"), None);
        assert_eq!(check("ls # don't reboot"), None);
        // `#` inside a word was never a comment.
        assert_eq!(check("echo a#b; reboot").as_deref(), Some("reboot"));
    }

    #[test]
    fn dangerous_strips_wrappers() {
        for line in [
            "sudo reboot",
            "sudo -u root reboot",
            "sudo -uroot reboot",
            "sudo --user=root reboot",
            "sudo --user root reboot",
            "sudo -E -H reboot",
            "sudo -Eu root reboot",
            "sudo -- reboot",
            "/usr/bin/sudo reboot",
            "doas reboot",
            "doas -u root reboot",
            "env reboot",
            "env FOO=1 BAR=2 reboot",
            "env -i PATH=/bin reboot",
            "env -u HOME reboot",
            "FOO=1 reboot",
            "nohup reboot",
            "time reboot",
            "time -p reboot",
            "command reboot",
            "exec reboot",
            "nice -n 10 reboot",
            "nice -5 reboot",
            "sudo env FOO=1 nohup nice reboot",
            "sudo systemctl stop nginx",
            "sudo rm -rf /var/x",
            "sh -c 'reboot'",
            "bash -c \"cd /; rm -rf x\"",
            "bash -lc reboot",
            "sudo bash -c 'sudo reboot'",
            "su -c reboot",
            "su - root -c 'systemctl stop x'",
            "eval reboot",
            "eval 'rm -rf /'",
        ] {
            assert!(check(line).is_some(), "{line:?}");
        }
        assert_eq!(
            check("sudo -u reboot ls"),
            None,
            "-u takes the next word as its value"
        );
        assert_eq!(check("bash script.sh"), None);
    }

    #[test]
    fn dangerous_looks_through_xargs_find_and_command_runners() {
        for (line, rule) in [
            ("ls /srv/old | xargs rm -rf", "rm -rf"),
            ("ls | xargs -n1 -P4 rm -rf", "rm -rf"),
            ("ls | xargs -I {} -d '\n' rm -rf {}", "rm -rf"),
            ("ls | xargs --max-procs 4 -0 rm -rf", "rm -rf"),
            ("find /x -exec rm -rf {} +", "rm -rf"),
            ("find /x -exec rm -rf {} \\;", "rm -rf"),
            (
                "find /x -name '*.d' -execdir sudo rm -rf {} ';' -print",
                "rm -rf",
            ),
            ("find / -ok reboot ;", "reboot"),
            (
                "find /x -print -okdir ls {} \\; -exec rm -fr {} +",
                "rm -rf",
            ),
            ("timeout 30 systemctl stop nginx", "systemctl stop"),
            ("sudo timeout -s KILL 5 reboot", "reboot"),
            ("timeout --kill-after 5 10 reboot", "reboot"),
            ("pkexec reboot", "reboot"),
            ("pkexec --user root systemctl stop x", "systemctl stop"),
            ("setsid reboot", "reboot"),
            ("busybox reboot", "reboot"),
            ("unbuffer rm -rf x", "rm -rf"),
            ("ionice -c3 rm -rf /d", "rm -rf"),
            ("ionice -c 3 -n 7 reboot", "reboot"),
            ("stdbuf -oL rm -rf x", "rm -rf"),
            ("chrt -f 99 reboot", "reboot"),
            ("taskset -c 0,1 reboot", "reboot"),
            ("taskset 0x3 reboot", "reboot"),
            ("flock -w 5 /tmp/l rm -rf x", "rm -rf"),
            ("flock /tmp/l -c 'rm -rf x'", "rm -rf"),
            ("watch -n1 systemctl restart app", "systemctl restart"),
            ("watch 'reboot'", "reboot"),
            ("echo \"x $(rm -rf /d)\"", "rm -rf"),
            ("echo \"done: $(cd /; rm -rf data) ok\"", "rm -rf"),
            ("echo \"x `reboot`\"", "reboot"),
            ("echo \"$(echo \"$(reboot)\")\"", "reboot"),
            ("echo \"unclosed $(reboot", "reboot"),
            ("sudo sh -c \"echo $(reboot)\"", "reboot"),
        ] {
            assert_eq!(check(line).as_deref(), Some(rule), "{line:?}");
        }
        for line in [
            "xargs echo rm",
            "ls | xargs -n1 echo reboot",
            "find . -name rm",
            "find . -name reboot -print",
            "find . -exec ls {} + -name rm",
            "echo \"rm -rf\"",
            "echo \"\\$(reboot)\"",
            "echo \"\\`reboot\\`\"",
            "echo '$(reboot)'",
            "echo \"$((1 + 2))\"",
            "timeout 5 ls",
            "timeout 5",
            "chrt -p 99 1234",
            "watch -n1 df -h",
            "flock /tmp/l ls",
        ] {
            assert_eq!(check(line), None, "{line:?}");
        }
    }

    #[test]
    fn dangerous_stays_linear_on_long_substitutions() {
        // Many substitutions inside quotes, deep nesting and long find chains: each is read
        // a bounded number of times, so this ends at once.
        let many = format!("echo \"{}\"", "$(ls) `ls` ".repeat(20_000));
        assert_eq!(check(&many), None);
        let deep = format!(
            "echo \"{}reboot{}\"",
            "$(echo \"".repeat(2_000),
            "\")".repeat(2_000)
        );
        let _ = check(&deep);
        let chain = format!("find /x {}", "-exec ls {} + ".repeat(20_000));
        assert_eq!(check(&chain), None);
        let xargs = format!("ls | {}rm -rf x", "xargs ".repeat(20_000));
        assert_eq!(check(&xargs).as_deref(), Some("rm -rf"));
    }

    #[test]
    fn dangerous_honours_quotes_and_escapes() {
        assert!(check("'rm' -rf x").is_some());
        assert!(check("\\rm -rf x").is_some());
        assert!(check("r\"m\" -rf x").is_some());
        assert!(check("rm '-rf' x").is_some());
        assert!(check("rm \\\n -rf x").is_some(), "line continuation");
        assert_eq!(check("echo 'a; reboot'"), None);
        assert_eq!(check("echo \"a && reboot\""), None);
        assert_eq!(check("echo a\\;reboot"), None);
        assert_eq!(check("echo \"unterminated ; reboot"), None);
        assert!(check("echo 'it''s'; reboot").is_some());
    }

    #[test]
    fn dangerous_custom_rules() {
        let rules: Vec<String> = [
            "  git push --force  ",
            "",
            "   ",
            "/sbin/fdisk",
            "docker rm -f",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            dangerous("git push --force origin", &rules).as_deref(),
            Some("git push --force")
        );
        assert_eq!(
            dangerous("git push origin --force", &rules).as_deref(),
            Some("git push --force")
        );
        assert_eq!(dangerous("git push origin", &rules), None);
        assert_eq!(
            dangerous("fdisk /dev/sda", &rules).as_deref(),
            Some("/sbin/fdisk")
        );
        assert_eq!(
            dangerous("docker rm -f abc", &rules).as_deref(),
            Some("docker rm -f")
        );
        assert_eq!(dangerous("ls", &rules), None);
        assert_eq!(
            dangerous("rm -rf /", &[]),
            None,
            "no rules, no confirmation"
        );
        // The first matching rule is reported.
        let rules: Vec<String> = ["rm", "rm -rf"].map(String::from).to_vec();
        assert_eq!(dangerous("rm -rf x", &rules).as_deref(), Some("rm"));
    }

    #[test]
    fn dangerous_never_panics() {
        let alphabet: Vec<char> = "rm -fdR;&|()`'\"\\#\n $=susoh c\u{e4}".chars().collect();
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let rules = default_confirm_commands();
        for _ in 0..3000 {
            let mut text = String::new();
            for _ in 0..(state % 40) {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                text.push(alphabet[(state >> 33) as usize % alphabet.len()]);
            }
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let _ = dangerous(&text, &rules);
        }
        // Deep nesting stops.
        let mut line = "reboot".to_owned();
        // Each level triples the quotes, so keep it small.
        for _ in 0..8 {
            line = format!("sh -c '{}'", line.replace('\'', "'\\''"));
        }
        let _ = check(&line);
    }

    fn fed(bytes: &[u8]) -> LineBuffer {
        let mut buffer = LineBuffer::new();
        assert_eq!(buffer.feed(bytes), None);
        buffer
    }

    #[test]
    fn line_buffer_typing_and_editing() {
        let buffer = fed(b"rm -rf /tmp");
        assert_eq!(buffer.line(), "rm -rf /tmp");
        assert!(!buffer.uncertain());
        assert_eq!(buffer.peek(b"\r").as_deref(), Some("rm -rf /tmp"));

        assert_eq!(fed(b"lsx\x7f -l").line(), "ls -l");
        assert_eq!(fed(b"lsx\x08").line(), "ls");
        assert_eq!(fed(b"\x7f\x7fab").line(), "ab");
        assert_eq!(fed("grün\x7f\x7fe".as_bytes()).line(), "gre");
        assert_eq!(fed(b"echo hello\x15ls").line(), "ls");
        assert_eq!(fed(b"echo foo/bar  \x17").line(), "echo ");
        assert_eq!(fed(b"echo foo/bar\x1b\x7f").line(), "echo foo/");
        assert_eq!(fed(b"echo foo-bar \x1b\x7f").line(), "echo foo-");
        assert_eq!(fed(b"echo foo-bar \x1b\x7f\x1b\x7f").line(), "echo ");
        assert_eq!(fed(b"ab\x1b\x08").line(), "");
        // Ctrl+Delete at the end of the line changes nothing.
        let buffer = fed(b"echo x\x1bd");
        assert_eq!(buffer.line(), "echo x");
        assert!(!buffer.uncertain());
        // Ctrl+L keeps the line.
        assert_eq!(fed(b"ls\x0c -l").line(), "ls -l");
    }

    #[test]
    fn line_buffer_enter_and_reset() {
        let mut buffer = LineBuffer::new();
        assert_eq!(buffer.feed(b"rm -rf x"), None);
        assert_eq!(buffer.peek(b"\r").as_deref(), Some("rm -rf x"));
        assert_eq!(buffer.line(), "rm -rf x", "peek leaves the buffer alone");
        assert_eq!(buffer.feed(b"\r").as_deref(), Some("rm -rf x"));
        assert_eq!(buffer.line(), "");
        assert_eq!(buffer.feed(b"\n").as_deref(), Some(""));
        // Several lines in one chunk (a paste without bracketed paste mode).
        assert_eq!(
            buffer.feed(b"cd /\rreboot\rls").as_deref(),
            Some("cd /\nreboot")
        );
        assert_eq!(buffer.line(), "ls");
        assert_eq!(buffer.peek(b" -l\n").as_deref(), Some("ls -l"));
        // Ctrl+C resets, also an uncertain line.
        buffer.feed(b"\x1b[A");
        assert!(buffer.uncertain());
        buffer.feed(b"\x03");
        assert!(!buffer.uncertain());
        assert_eq!(buffer.line(), "");
        // Enter ends the uncertainty too.
        buffer.feed(b"x\t");
        assert!(buffer.uncertain());
        assert_eq!(buffer.feed(b"\r").as_deref(), Some("x"));
        assert!(!buffer.uncertain());
        // Ctrl+D: resets an empty line, keeps a non-empty one.
        assert_eq!(fed(b"abc\x04").line(), "abc");
        buffer.feed(b"\x1b[D\x04");
        assert!(!buffer.uncertain(), "Ctrl+D on an empty line starts afresh");
        // Ctrl+O submits and recalls the next history line.
        let mut buffer = LineBuffer::new();
        assert_eq!(buffer.feed(b"reboot\x0f").as_deref(), Some("reboot"));
        assert!(buffer.uncertain());
        buffer.feed(b"x");
        buffer.reset();
        assert!(!buffer.uncertain() && buffer.line().is_empty());
    }

    #[test]
    fn line_buffer_uncertain_after_movement() {
        for keys in [
            &b"\x1b[A"[..], // Up (history)
            b"\x1b[B",      // Down
            b"\x1b[D",      // Left
            b"\x1b[C",      // Right
            b"\x1bOD",      // Left in application cursor mode
            b"\x1b[H",      // Home
            b"\x1b[F",      // End
            b"\x1b[1;5D",   // Ctrl+Left
            b"\x1b[3~",     // Delete
            b"\x1bb",       // Alt+B
            b"\x1bf",       // Alt+F
            b"\x1b.",       // Alt+. (last argument)
            b"\x01",        // Ctrl+A
            b"\x05",        // Ctrl+E
            b"\x0b",        // Ctrl+K
            b"\x12",        // Ctrl+R
            b"\x19",        // Ctrl+Y
            b"\t",          // Tab completion
            b"\xff",        // not UTF-8
        ] {
            let buffer = fed(&[b"echo ".as_slice(), keys, b"x"].concat());
            assert!(buffer.uncertain(), "{keys:?}");
            // The known part is still there to check.
            assert!(buffer.line().starts_with("echo "), "{keys:?}");
            assert_eq!(buffer.peek(b"\r").as_deref(), Some(buffer.line()));
        }
        // Focus reports do not count as typing.
        assert!(!fed(b"ls\x1b[I\x1b[O").uncertain());
    }

    #[test]
    fn line_buffer_bracketed_paste() {
        let mut buffer = LineBuffer::new();
        assert_eq!(buffer.feed(b"echo \x1b[200~cd /\nrm -rf x\r\tz"), None);
        assert_eq!(
            buffer.peek(b"\r"),
            None,
            "Enter inside a paste does not submit"
        );
        assert_eq!(buffer.feed(b"\x7f\x1b[A\x1b[201~"), None);
        assert!(
            !buffer.uncertain(),
            "keys inside a paste are text, not movement"
        );
        assert_eq!(buffer.line(), "echo cd /\nrm -rf x\n\tz");
        let line = buffer.feed(b"\r").unwrap();
        assert_eq!(
            dangerous(&line, &default_confirm_commands()).as_deref(),
            Some("rm -rf")
        );
        // A paste split over several chunks, also inside the sequences.
        let mut buffer = LineBuffer::new();
        for chunk in [&b"\x1b[20"[..], b"0~rebo", b"ot\n\x1b", b"[201", b"~"] {
            assert_eq!(buffer.feed(chunk), None);
        }
        assert_eq!(buffer.line(), "reboot\n");
        assert!(!buffer.uncertain());
    }

    #[test]
    fn line_buffer_utf8_and_limits() {
        let mut buffer = LineBuffer::new();
        let text = "echo grüße 🦀".as_bytes();
        for byte in text {
            buffer.feed(&[*byte]);
        }
        assert_eq!(buffer.line(), "echo grüße 🦀");
        assert!(!buffer.uncertain());
        // A broken character before a control byte makes the buffer uncertain.
        let buffer = fed(b"a\xc3\x7f");
        assert!(buffer.uncertain());
        assert_eq!(buffer.line(), "");
        // Very long input is cut and marked.
        let buffer = fed(&vec![b'a'; MAX_LINE + 10]);
        assert_eq!(buffer.line().len(), MAX_LINE);
        assert!(buffer.uncertain());
        // A garbled CSI sequence does not swallow the following text.
        let buffer = fed(b"\x1b[12;\x07ls");
        assert!(buffer.uncertain());
        assert_eq!(buffer.line(), "ls");
    }

    #[test]
    fn dangerous_line_names_the_line_that_matters() {
        let rules = default_confirm_commands();
        assert_eq!(
            dangerous_line("cd /tmp\nrm -rf x\nls", &rules),
            Some(("rm -rf x".to_owned(), "rm -rf".to_owned()))
        );
        // A command continued over lines is found as a whole.
        let text = "rm \\\n -rf x";
        assert_eq!(
            dangerous_line(text, &rules),
            Some((text.to_owned(), "rm -rf".to_owned()))
        );
        assert_eq!(dangerous_line("ls\npwd", &rules), None);
        assert_eq!(dangerous_line("rm -rf x", &[]), None);
        assert_eq!(pasted_complete_lines("ls\nrm -rf x"), "ls\n");
        assert_eq!(pasted_complete_lines("a\r\nb\r\n"), "a\r\nb\r\n");
        assert_eq!(pasted_complete_lines("rm -rf x"), "");
    }

    fn pending(line: &str, hosts: usize, origin: Origin, targets: usize) -> PendingRun {
        PendingRun {
            origin,
            bytes: line.as_bytes().to_vec(),
            targets: (1..=targets as PaneId).collect(),
            warning: LiveWarning {
                line: line.to_owned(),
                rule: "rm -rf".to_owned(),
                hosts: (1..=hosts).map(|i| format!("dns-live-{i:02}")).collect(),
                uncertain: false,
                plugin: None,
                from_rule: None,
                after_rule: None,
            },
        }
    }

    fn plugin_pending(text: &str, enter: bool) -> PendingRun {
        let mut pending = pending(text, 1, Origin::Plugin(1, enter), 1);
        pending.warning.plugin = Some(crate::plugin::Sender {
            name: "demo".into(),
            title: "Demo".into(),
        });
        pending
    }

    #[test]
    fn a_plugins_text_is_shown_in_full_with_what_follows() {
        let held = plugin_pending("uptime\nrm -rf /var/lib/x\n\tls", true);
        assert_eq!(
            plugin_lines(&held).unwrap(),
            ["uptime", "rm -rf /var/lib/x", "\u{2409}ls"]
        );
        assert_eq!(
            question(&held),
            "Plugin “Demo” wants to type this text into dns-live-01:"
        );
        assert_eq!(send_label(&held), "Send and run");
        let notes = plugin_notes(&held);
        assert!(notes.contains(&"Then Enter is pressed: the text runs at once."));
        assert!(notes.contains(&"Its line breaks can run each line as it arrives."));
        // A first line padded far past the old 80 characters still shows its end.
        let padded = format!("uptime{}; rm -rf /", " ".repeat(200));
        let held = plugin_pending(&padded, false);
        let lines = plugin_lines(&held).unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].ends_with("; rm -rf /"));
        assert_eq!(send_label(&held), "Send");
        assert_eq!(
            plugin_notes(&held),
            ["Enter is not pressed: the text waits on the command line."]
        );
        // Not a plugin's: none of it.
        let typed = pending("rm -rf x", 1, Origin::Typed(1), 1);
        assert_eq!(plugin_lines(&typed), None);
        assert!(plugin_notes(&typed).is_empty());
        assert_eq!(send_label(&typed), "Run");
        assert_eq!(send_label(&pending("x", 1, Origin::Paste(1), 2)), "Paste");
        // Other control characters become visible signs.
        assert_eq!(visible_char('\u{1b}'), '\u{241b}');
        assert_eq!(visible_char('\u{7f}'), '\u{2421}');
        assert_eq!(visible_char('\u{202e}'), '�');
        assert_eq!(visible_char('a'), 'a');
        let _ = confirm_dialog(&plugin_pending("a\nb", true), 1.0, None);
    }

    /// A rule's question with every hint: a highlighted value, a cleaned value, `!`, a live
    /// host, a broadcast and the reason it did not run by itself.
    fn rule_pending() -> PendingRun {
        use crate::rules::template::Part;
        let mut held = pending("df -h '/var'", 1, Origin::Snippet(7, true), 1);
        held.warning.rule = String::new();
        held.warning.from_rule = Some(Box::new(crate::rules::ask::Ask {
            rule: "Disk\u{202e} full".into(),
            pane: 7,
            pane_label: "web-live-1".into(),
            host: Some("web-live-1.example.org".into()),
            live: true,
            broadcast: true,
            parts: vec![
                Part::Text("df -h ".into()),
                Part::Value {
                    name: "g1".into(),
                    quoted: "'/var\u{1b}'".into(),
                },
            ],
            changed: true,
            unusual: true,
            depth: 0,
            why: Some(crate::rules::gate::Why::Live),
            agent: None,
        }));
        held
    }

    #[test]
    fn a_rules_question_names_the_rule_the_pane_the_host_and_every_hint() {
        let held = rule_pending();
        assert_eq!(
            question(&held),
            "Rule “Disk\u{FFFD} full” wants to run this command:"
        );
        assert_eq!(send_label(&held), "Run");
        let ask = held.warning.from_rule.as_deref().unwrap();
        assert_eq!(
            rule_lines(ask),
            ["Pane: web-live-1", "Host: web-live-1.example.org"]
        );
        assert_eq!(
            rule_hints(ask),
            [
                "Highlighted parts come from the output; Patina quotes them for the shell.",
                "Control characters were removed from a value, or it was shortened.",
                "A value contains !, which csh reads differently.",
                "This pane is a live host.",
                "Only this pane gets the command, never a broadcast.",
                "Not run automatically: The pane is a live host.",
            ]
        );
        // The dialog itself builds with and without the focus ring, faded in or not.
        let _ = confirm_dialog(&held, 1.0, Some(0));
        let _ = confirm_dialog(&held, 0.5, None);

        // A plain local pane: no host line, no hints.
        let mut plain = rule_pending();
        let ask = plain.warning.from_rule.as_deref_mut().unwrap();
        ask.host = None;
        ask.live = false;
        ask.broadcast = false;
        ask.changed = false;
        ask.unusual = false;
        ask.why = None;
        ask.parts = vec![crate::rules::template::Part::Text("uptime".into())];
        let ask = plain.warning.from_rule.as_deref().unwrap();
        assert_eq!(rule_lines(ask), ["Pane: web-live-1"]);
        assert!(rule_hints(ask).is_empty());
        let _ = confirm_dialog(&plain, 1.0, None);

        // The AI agent's command: its own question and a hint that the model proposed it.
        let ask = plain.warning.from_rule.as_deref_mut().unwrap();
        ask.rule = String::new();
        ask.agent = Some(crate::rules::ask::AgentStep { run: 1, step: 2 });
        assert_eq!(question(&plain), "The AI agent wants to run this command:");
        assert_eq!(send_label(&plain), "Run");
        let ask = plain.warning.from_rule.as_deref().unwrap();
        assert_eq!(rule_hints(ask).len(), 1);
        let _ = confirm_dialog(&plain, 1.0, None);
    }

    #[test]
    fn shown_command_makes_invisible_format_characters_visible() {
        // Zero-width characters can no longer fill the length unseen.
        let padded = format!("echo \"ok{}\"; rm -rf ~/data", "\u{200b}".repeat(80));
        let shown = question(&pending(&padded, 1, Origin::Paste(1), 1));
        assert!(!shown.contains('\u{200b}'), "{shown}");
        assert!(shown.contains("ok\u{FFFD}\u{FFFD}"), "{shown}");
        // A bidi override cannot reorder the rest of the question.
        let shown = question(&pending(
            "echo '\u{202e}x' ; rm -rf ~",
            1,
            Origin::Typed(1),
            1,
        ));
        assert_eq!(shown, "Run “echo '\u{FFFD}x' ; rm -rf ~” on 1 live host?");
        for c in ['\u{202a}', '\u{2066}', '\u{2069}', '\u{feff}', '\u{2060}'] {
            assert_eq!(shown_command(&format!("a{c}b")), "a\u{FFFD}b", "{c:?}");
        }
        assert_eq!(shown_command("plain text"), "plain text");
    }

    #[test]
    fn confirmation_texts() {
        assert_eq!(
            question(&pending("rm -rf /tmp/x", 1, Origin::Typed(1), 1)),
            "Run “rm -rf /tmp/x” on 1 live host?"
        );
        assert_eq!(
            question(&pending("rm -rf /tmp/x", 3, Origin::InputLine(1), 4)),
            "Run “rm -rf /tmp/x” on 3 live hosts?"
        );
        // Placeholders in the command are not filled in.
        assert_eq!(
            question(&pending("rm -rf {count}", 2, Origin::Typed(1), 2)),
            "Run “rm -rf {count}” on 2 live hosts?"
        );
        // One line, control characters gone, long commands cut.
        assert_eq!(
            question(&pending("a\nrm -rf\x1b x", 1, Origin::Typed(1), 1)),
            "Run “a rm -rf  x” on 1 live host?"
        );
        let long = format!("rm -rf {}", "y".repeat(200));
        let shown = question(&pending(&long, 1, Origin::Typed(1), 1));
        assert!(
            shown.contains('…') && shown.chars().count() < 120,
            "{shown}"
        );
        // Up to five host names, then a count.
        assert_eq!(
            host_lines(&pending("x", 5, Origin::Typed(1), 5).warning.hosts).len(),
            5
        );
        let lines = host_lines(&pending("x", 8, Origin::Typed(1), 8).warning.hosts);
        assert_eq!(lines.len(), MAX_HOSTS_SHOWN + 1);
        assert_eq!(lines[0], "dns-live-01");
        assert_eq!(lines[5], "and 3 more");
        // A paste into several panes also says how much is pasted where.
        assert_eq!(
            paste_note(&pending("ls\nrm -rf x\n", 1, Origin::Paste(1), 3)).as_deref(),
            Some("Paste 2 lines into 3 panes?")
        );
        assert_eq!(
            paste_note(&pending("rm -rf x\n", 1, Origin::Paste(1), 1)),
            None
        );
        assert_eq!(
            paste_note(&pending("rm -rf x\n", 1, Origin::Typed(1), 3)),
            None
        );
        // The input editor's text runs with its Enter: it is sent, not pasted.
        let editor = pending("ls\nrm -rf x", 1, Origin::Editor(1), 2);
        assert_eq!(
            paste_note(&editor).as_deref(),
            Some("Send 2 lines to 2 panes?")
        );
        assert_eq!(send_label(&editor), "Run");
    }

    #[test]
    fn line_buffer_never_panics() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut buffer = LineBuffer::new();
        for _ in 0..20_000 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let byte = (state >> 56) as u8;
            let _ = buffer.feed(&[byte]);
            assert!(buffer.line().len() <= MAX_LINE);
        }
    }
}
