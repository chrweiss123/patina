// SPDX-License-Identifier: GPL-3.0-or-later
//! Triage sets (SOC tools): predefined read-only command sets such as "Linux first response"
//! that run one after another in a pane the user chooses, after the user approved every
//! command on a card (see `triage_app.rs`, `triage_card.rs`).
//!
//! This module is pure data and logic: the file format, the built-in sets (compiled in from
//! `src/triage/*.toml`), the user's sets in `triage/` next to the config file, and the check
//! every command must pass.
//!
//! # File format
//!
//! The subset of TOML that `config.toml` uses:
//!
//! ```toml
//! name = "Linux first response"      # required, at most 80 characters
//! description = "Who is on it …"     # optional, one line
//! sudo = false                       # optional: commands may start with `sudo `
//! timeout = 60                       # optional: seconds per command (5 to 600)
//! max_output_kib = 256               # optional: output kept per command (16 to 256)
//! commands = [
//!   "who",
//!   "ss -tupan",
//! ]
//! ```
//!
//! # The read-only check
//!
//! Trust boundary: a user's set file may come from someone else. A set is refused as a whole,
//! with a warning, when one of its commands fails [`check_command`]. It is an allow rule:
//! printable ASCII of letters, digits, blanks and `- _ . / : , = + ~ @ % * ? [ ]` only (so no
//! character that chains, redirects, substitutes, quotes or expands history), no `VAR=value`
//! in front, file patterns (`*`, `?`, `[`) only in paths from `/` or `~/` (a pattern in the
//! working folder could turn into an option such as `-delete`), and then the program must be
//! one of the known read-only programs with arguments of the shapes it only reads with
//! (`allow.rs`: `ls`, `ps`, `ss`, `cat` of paths that are no device, `systemctl status`,
//! `journalctl` without `--vacuum`/`--follow`, `crontab -l`, `find` without
//! `-exec`/`-delete`, …). An unknown program is refused, also one named by a path outside
//! the system folders (`./ps`). `sudo` only where the set says so (the card shows it), and
//! then without options. On top, nothing that the live host guard (`guard::dangerous`) calls
//! dangerous, with the user's list and the built-in one. The check runs again right before
//! each command is sent.
//!
//! This is a safety net against slips and careless sets, not a sandbox: the card lists every
//! command for the user to read before anything runs.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config::{self, Line, Value};
use crate::i18n::{fill, tr};

mod allow;

/// Largest set file read.
pub const MAX_FILE_BYTES: u64 = 32 << 10;
/// Most set files read from the folder.
pub const MAX_FILES: usize = 64;
/// Most directory entries looked at.
const MAX_ENTRIES: usize = 1000;
/// Most commands of a set.
pub const MAX_COMMANDS: usize = 100;
/// Longest command, in bytes.
pub const MAX_COMMAND_BYTES: usize = 512;
/// Longest name, in characters.
pub const MAX_NAME_CHARS: usize = 80;
/// Longest description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 300;
/// The time a command may take, by default and at most (seconds).
pub const DEFAULT_TIMEOUT_SECS: i64 = 60;
pub const MIN_TIMEOUT_SECS: i64 = 5;
pub const MAX_TIMEOUT_SECS: i64 = 600;
/// The output kept of each command, by default and at most (KiB).
pub const DEFAULT_OUTPUT_KIB: i64 = 256;
pub const MIN_OUTPUT_KIB: i64 = 16;
pub const MAX_OUTPUT_KIB: i64 = 256;

/// The built-in sets: file stem and text.
const BUILT_IN: [(&str, &str); 3] = [
    (
        "linux-first-response",
        include_str!("triage/linux-first-response.toml"),
    ),
    ("linux-network", include_str!("triage/linux-network.toml")),
    (
        "linux-persistence",
        include_str!("triage/linux-persistence.toml"),
    ),
];

/// The folder of the user's sets: `triage/` next to the config file.
pub fn folder_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name("triage")
}

/// A set that passed every check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Set {
    /// `builtin:<stem>` or `user:<stem>`.
    pub id: String,
    pub name: String,
    pub description: String,
    pub sudo: bool,
    pub timeout: Duration,
    /// Bytes of each command's output kept.
    pub max_output: usize,
    pub commands: Vec<String>,
    pub builtin: bool,
}

/// Why a command is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Empty,
    TooLong,
    /// A character that is not printable ASCII.
    NotPrintable,
    /// A shell character that chains, redirects, substitutes or quotes.
    ShellChar(char),
    /// `VAR=value` in front of the command.
    Assignment,
    /// A file pattern (`*`, `?`, `[`) in the program name or in a word that is not a path
    /// from `/` or `~/` (it could turn into an option such as `-delete`).
    Pattern,
    /// `sudo` where the set does not allow it, or with options.
    Sudo,
    /// A program that is not one of the known read-only programs (or a path to one outside
    /// the system folders).
    Unknown(String),
    /// An option or operand the program does not only read with (program, word; the word
    /// is empty when one is missing).
    Argument(String, String),
    /// A path whose contents may not be read (device files, `..`, `/proc` links, log
    /// buffers that reading empties).
    Path(String),
    /// A program that starts a pager without `--no-pager`.
    Pager(String),
    /// A program that asks the resolver for every address without `-n`.
    Numeric(String),
    /// The live host guard calls it dangerous (the rule).
    Dangerous(String),
}

impl Refusal {
    /// The reason in the current language.
    pub fn message(&self) -> String {
        match self {
            Refusal::Empty => crate::modules::mt("soc", "the-command-is-empty").to_owned(),
            Refusal::TooLong => crate::modules::mt("soc", "the-command-is-too-long").to_owned(),
            Refusal::NotPrintable => {
                crate::modules::mt("soc", "the-command-holds-characters-other-than").to_owned()
            }
            Refusal::ShellChar(c) => crate::modules::mta(
                "soc",
                "the-shell-character-char-is-not-allowed",
                &[("char", &c.to_string())],
            ),
            Refusal::Assignment => {
                crate::modules::mt("soc", "a-variable-assignment-in-front-of-the").to_owned()
            }
            Refusal::Pattern => {
                crate::modules::mt("soc", "a-file-pattern-is-only-allowed-in-a-path").to_owned()
            }
            Refusal::Sudo => {
                crate::modules::mt("soc", "sudo-is-not-allowed-here-or-has-options").to_owned()
            }
            Refusal::Unknown(word) => crate::modules::mta(
                "soc",
                "program-is-not-one-of-the-read-only",
                &[("program", word)],
            ),
            Refusal::Argument(program, word) if word.is_empty() => crate::modules::mta(
                "soc",
                "program-an-argument-is-missing-or-the",
                &[("program", program)],
            ),
            Refusal::Argument(program, word) => crate::modules::mta(
                "soc",
                "program-the-argument-word-is-not-allowed-in",
                &[("program", program), ("word", word)],
            ),
            Refusal::Numeric(program) => crate::modules::mta(
                "soc",
                "program-needs-n-without-it-every-address-is",
                &[("program", program)],
            ),
            Refusal::Pager(program) => crate::modules::mta(
                "soc",
                "program-needs-no-pager-a-pager-would-wait",
                &[("program", program)],
            ),
            Refusal::Path(path) => crate::modules::mta(
                "soc",
                "the-contents-of-path-may-not-be-read-device",
                &[("path", path)],
            ),
            Refusal::Dangerous(rule) => crate::modules::mta(
                "soc",
                "the-live-host-guard-calls-it-dangerous-rule",
                &[("rule", rule)],
            ),
        }
    }
}

/// Characters a command must not hold.
const SHELL_CHARS: &[char] = &[
    ';', '&', '|', '<', '>', '`', '$', '(', ')', '{', '}', '\\', '!', '#', '"', '\'',
];

/// Whether `command` may run in a triage set: see the module documentation. `sudo` whether
/// the set allows `sudo`; `confirm` the live host guard's rules.
pub fn check_command(command: &str, sudo: bool, confirm: &[String]) -> Result<(), Refusal> {
    let command = command.trim();
    if command.is_empty() {
        return Err(Refusal::Empty);
    }
    if command.len() > MAX_COMMAND_BYTES {
        return Err(Refusal::TooLong);
    }
    if !command.bytes().all(|byte| (0x20..0x7f).contains(&byte)) {
        return Err(Refusal::NotPrintable);
    }
    if let Some(c) = command
        .chars()
        .find(|c| SHELL_CHARS.contains(c) || !allowed_char(*c))
    {
        return Err(Refusal::ShellChar(c));
    }
    let mut words: Vec<&str> = command.split_ascii_whitespace().collect();
    if words.first() == Some(&"sudo") {
        if !sudo || words.get(1).is_none_or(|word| word.starts_with('-')) {
            return Err(Refusal::Sudo);
        }
        words.remove(0);
    }
    let first = words.first().copied().unwrap_or_default();
    if first.contains('=') {
        return Err(Refusal::Assignment);
    }
    let pattern = |word: &str| word.contains(['*', '?', '[']);
    if pattern(first)
        || words[1..]
            .iter()
            .any(|word| pattern(word) && !word.starts_with('/') && !word.starts_with("~/"))
    {
        return Err(Refusal::Pattern);
    }
    allow::check(first, &words[1..])?;
    let mut rules = config::default_confirm_commands();
    rules.extend(confirm.iter().cloned());
    if let Some(rule) = crate::guard::dangerous(command, &rules) {
        return Err(Refusal::Dangerous(rule));
    }
    Ok(())
}

/// The characters a command may hold at all (on top of [`SHELL_CHARS`]): letters, digits,
/// the blank and `- _ . / : , = + ~ @ % * ? [ ]`.
fn allowed_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(
            c,
            ' ' | '-'
                | '_'
                | '.'
                | '/'
                | ':'
                | ','
                | '='
                | '+'
                | '~'
                | '@'
                | '%'
                | '*'
                | '?'
                | '['
                | ']'
        )
}

/// Why a set file is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Unreadable,
    NotRegular,
    TooLarge,
    NotUtf8,
    /// A line that is not in the format (its number).
    Syntax(usize),
    UnknownKey(String),
    WrongType(String),
    DuplicateKey(String),
    NoName,
    NoCommands,
    TooManyCommands,
    /// A set with this name is there already.
    SameName,
    /// Command `number` (1-based) is refused.
    Command(usize, Refusal),
}

impl Problem {
    pub fn message(&self) -> String {
        let key = |template: &'static str, key: &str| fill(tr(template), &[("key", key)]);
        match self {
            Problem::Unreadable => crate::modules::mt("soc", "the-file-cannot-be-read").to_owned(),
            Problem::NotRegular => crate::modules::mt("soc", "it-is-no-regular-file").to_owned(),
            Problem::TooLarge => {
                crate::modules::mt("soc", "the-file-is-larger-than-32-kb").to_owned()
            }
            Problem::NotUtf8 => crate::modules::mt("soc", "the-file-is-not-utf-8-text").to_owned(),
            Problem::Syntax(line) => crate::modules::mta(
                "soc",
                "line-line-is-not-understood",
                &[("line", &line.to_string())],
            ),
            Problem::UnknownKey(name) => key("unknown key {key}", name),
            Problem::WrongType(name) => key("{key} has the wrong type or range", name),
            Problem::DuplicateKey(name) => key("{key} is given twice", name),
            Problem::NoName => crate::modules::mt("soc", "the-set-has-no-name").to_owned(),
            Problem::NoCommands => crate::modules::mt("soc", "the-set-has-no-commands").to_owned(),
            Problem::TooManyCommands => {
                crate::modules::mt("soc", "the-set-has-more-than-100-commands").to_owned()
            }
            Problem::SameName => {
                crate::modules::mt("soc", "a-set-with-this-name-exists-already").to_owned()
            }
            Problem::Command(number, refusal) => crate::modules::mta(
                "soc",
                "command-number-reason",
                &[
                    ("number", &number.to_string()),
                    ("reason", &refusal.message()),
                ],
            ),
        }
    }
}

/// A set file that was refused, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// The file name, shown cleaned.
    pub file: String,
    pub problems: Vec<Problem>,
}

impl Refused {
    /// "Triage set web.toml was not loaded: …".
    pub fn message(&self) -> String {
        let reasons: Vec<String> = self.problems.iter().take(3).map(Problem::message).collect();
        crate::modules::mta(
            "soc",
            "triage-set-file-was-not-loaded-reasons",
            &[("file", &self.file), ("reasons", &reasons.join("; "))],
        )
    }
}

/// A one-line text from a file: cleaned and cut.
fn clean_line(text: &str, max: usize) -> String {
    crate::cleantext::one_line_max(text, max)
}

/// Parses the set `stem` (`builtin`: compiled in) from `text`; every command is checked with
/// `confirm` as the live host guard's rules.
pub fn parse(
    stem: &str,
    text: &str,
    builtin: bool,
    confirm: &[String],
) -> Result<Set, Vec<Problem>> {
    let mut problems = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let (mut name, mut description, mut sudo) = (None, String::new(), false);
    let (mut timeout, mut output) = (DEFAULT_TIMEOUT_SECS, DEFAULT_OUTPUT_KIB);
    let mut commands: Option<Vec<String>> = None;
    config::each_line(text, |number, line, _| match line {
        None | Some(Line::Table(_) | Line::TableArray(_)) => problems.push(Problem::Syntax(number)),
        Some(Line::Blank | Line::ArrayStart(..)) => {}
        Some(Line::Pair(key, value)) => {
            if !seen.insert(key.clone()) {
                problems.push(Problem::DuplicateKey(clean_line(&key, 40)));
                return;
            }
            let wrong = |problems: &mut Vec<Problem>| {
                problems.push(Problem::WrongType(key.clone()));
            };
            match (key.as_str(), value) {
                ("name", Value::Str(text)) => {
                    name = Some(clean_line(&text, MAX_NAME_CHARS)).filter(|name| !name.is_empty());
                }
                ("description", Value::Str(text)) => {
                    description = clean_line(&text, MAX_DESCRIPTION_CHARS);
                }
                ("sudo", Value::Bool(on)) => sudo = on,
                ("timeout", Value::Int(secs))
                    if (MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&secs) =>
                {
                    timeout = secs;
                }
                ("max_output_kib", Value::Int(kib))
                    if (MIN_OUTPUT_KIB..=MAX_OUTPUT_KIB).contains(&kib) =>
                {
                    output = kib;
                }
                ("commands", Value::Array(list)) => commands = Some(list),
                (
                    "name" | "description" | "sudo" | "timeout" | "max_output_kib" | "commands",
                    _,
                ) => {
                    wrong(&mut problems);
                }
                _ => problems.push(Problem::UnknownKey(clean_line(&key, 40))),
            }
        }
    });
    if name.is_none() {
        problems.push(Problem::NoName);
    }
    let commands = commands.unwrap_or_default();
    if commands.is_empty() {
        problems.push(Problem::NoCommands);
    }
    if commands.len() > MAX_COMMANDS {
        problems.push(Problem::TooManyCommands);
    }
    for (index, command) in commands.iter().take(MAX_COMMANDS).enumerate() {
        if let Err(refusal) = check_command(command, sudo, confirm) {
            problems.push(Problem::Command(index + 1, refusal));
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(Set {
        id: format!("{}:{stem}", if builtin { "builtin" } else { "user" }),
        name: name.unwrap_or_default(),
        description,
        sudo,
        timeout: Duration::from_secs(timeout as u64),
        max_output: output as usize * 1024,
        commands: commands
            .iter()
            .map(|command| command.trim().to_owned())
            .collect(),
        builtin,
    })
}

/// The sets there are, and the files that were refused.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    pub sets: Vec<Set>,
    pub refused: Vec<Refused>,
}

/// The built-in sets (they always pass the check: a test makes sure), then those of `folder`
/// (sorted by file name, the first [`MAX_FILES`]).
pub fn load(folder: Option<&Path>, confirm: &[String]) -> Loaded {
    let mut loaded = Loaded::default();
    for (stem, text) in BUILT_IN {
        match parse(stem, text, true, confirm) {
            Ok(set) => loaded.sets.push(set),
            // The user's guard list may call a built-in command dangerous.
            Err(problems) => loaded.refused.push(Refused {
                file: format!("{stem} (built-in)"),
                problems,
            }),
        }
    }
    let Some(folder) = folder else {
        return loaded;
    };
    for path in candidate_files(folder) {
        let file = shown_file(&path);
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let result = read_file(&path)
            .map_err(|problem| vec![problem])
            .and_then(|text| parse(&stem, &text, false, confirm));
        match result {
            Ok(set) => {
                if loaded
                    .sets
                    .iter()
                    .any(|known| crate::cleantext::same_name(&known.name, &set.name))
                {
                    loaded.refused.push(Refused {
                        file,
                        problems: vec![Problem::SameName],
                    });
                } else {
                    loaded.sets.push(set);
                }
            }
            Err(problems) => loaded.refused.push(Refused { file, problems }),
        }
    }
    loaded
}

/// The `.toml` entries of `folder`, sorted, at most [`MAX_FILES`] (links and other kinds are
/// read and refused by [`read_file`], so the user hears of them).
fn candidate_files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .take(MAX_ENTRIES)
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.len() > 5 && name.to_ascii_lowercase().ends_with(".toml"))
        })
        .collect();
    files.sort();
    files.truncate(MAX_FILES);
    files
}

/// A file's name for a message: one plain line.
fn shown_file(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    clean_line(&name, 60)
}

/// The text of a set file: a regular file (no link), at most [`MAX_FILE_BYTES`], UTF-8.
fn read_file(path: &Path) -> Result<String, Problem> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path).map_err(|_| Problem::Unreadable)?;
    if !meta.is_file() {
        return Err(Problem::NotRegular);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(Problem::TooLarge);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| Problem::Unreadable)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Problem::TooLarge);
    }
    String::from_utf8(bytes).map_err(|_| Problem::NotUtf8)
}

#[cfg(test)]
mod tests;
