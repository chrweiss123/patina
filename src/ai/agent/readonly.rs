// SPDX-License-Identifier: GPL-3.0-or-later
//! Which commands the AI agent may offer to run: a conservative check that a command line only
//! reads (see `docs/ai-agent.md`).
//!
//! An allow-list, never a deny-list: a line passes only when Patina understands all of it.
//! The line is split the way a POSIX shell would split it, as far as that is needed to refuse
//! what is not plain: no redirections (`<`, `>`), no command substitution or variables (`$`,
//! backquotes), no history expansion (`!`, also in single quotes: csh and tcsh expand it there),
//! no background jobs, subshells or groups (`&`, parentheses, braces), no backslashes (also in
//! single quotes: fish reads `\'` there), no comments, no word that starts with `^` (older fish
//! redirects with it), no assignments before a command, a single line without tabs (a shell without bracketed
//! paste completes at a tab and so may join two words into one). Pipes are allowed
//! between allowed programs; `;`, `&&` and `||` join commands that must each pass. Every program must be on the list by its bare name (no path, so no
//! `sudo`, no `/tmp/ls`), and some programs only with the options that cannot change
//! anything (`find` without `-exec` or `-delete`, `sort` without `-o`, `journalctl` and
//! `systemctl` only to read and with `--no-pager`, `ip` only to show, `ss` only with its
//! listing flags). GNU long options may be abbreviated, so a forbidden long option is
//! refused in every abbreviation too. The programs whose options are checked get no unquoted
//! glob (`*`, `?`, `[`, and `#`, `^`, `~` inside a word for zsh's `extended_glob`): the shell
//! would expand it to words the check never saw.
//!
//! The same check holds for every pane, local or on an ssh host, before the approval dialog
//! opens and again right before the command is written to the pane.
//!
//! Plain Rust: no state, no I/O.

use crate::i18n::{fill, tr};

/// The programs that may run (each still passes [`check_program`]).
const PROGRAMS: [&str; 30] = [
    "cat",
    "cut",
    "date",
    "df",
    "du",
    "egrep",
    "fgrep",
    "find",
    "free",
    "grep",
    "head",
    "hostname",
    "id",
    "ip",
    "journalctl",
    "ls",
    "lsblk",
    "ps",
    "sort",
    "ss",
    "stat",
    "systemctl",
    "tail",
    "tr",
    "uname",
    "uniq",
    "uptime",
    "wc",
    "whoami",
    "zcat",
];

/// The programs whose arguments [`check_program`] checks (the others only read, whatever
/// they get).
const CHECKED: [&str; 9] = [
    "find",
    "sort",
    "uniq",
    "date",
    "hostname",
    "journalctl",
    "systemctl",
    "ip",
    "ss",
];

/// The longest line checked (longer ones are refused).
pub const MAX_LINE: usize = 1000;

/// Why a command line may not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Empty,
    TooLong,
    SeveralLines,
    /// Control, invisible or reordering characters.
    Hidden,
    UnclosedQuote,
    /// `<` or `>`.
    Redirection,
    /// `$`, backquotes or `!`.
    Expansion,
    /// `&`, parentheses or braces.
    Grouping,
    Backslash,
    Comment,
    /// A word that starts with `^` (a redirection in older fish).
    Caret,
    /// `NAME=value` before a command.
    Assignment,
    /// A path instead of a bare program name.
    Path(String),
    Sudo,
    NotListed(String),
    /// An option or argument this program may not get.
    Option {
        program: String,
        option: String,
    },
    /// `journalctl` or `systemctl` without `--no-pager` (a pager can run commands).
    NoPager(String),
    /// `systemctl` with something else than reading the state.
    Systemctl,
    /// `ip` with something else than showing.
    Ip,
    /// A path that may name a device (a `dev` segment, a glob that could match one, or any
    /// operand in a working directory under `/dev`).
    Device,
}

impl Refusal {
    /// The reason as the agent's step log and the model are told it.
    pub fn message(&self) -> String {
        match self {
            Refusal::Empty => tr("The command is empty.").to_owned(),
            Refusal::TooLong => tr("The command is too long to be checked.").to_owned(),
            Refusal::SeveralLines => {
                tr("The command has several lines; only one line can be checked.").to_owned()
            }
            Refusal::Hidden => tr("The command holds hidden or control characters.").to_owned(),
            Refusal::UnclosedQuote => tr("The command has an unclosed quote.").to_owned(),
            Refusal::Redirection => {
                tr("Redirections (< and >) are not allowed: they can write files.").to_owned()
            }
            Refusal::Expansion => tr(
                "Command substitution, variables and history expansion ($, `, !) are not allowed.",
            )
            .to_owned(),
            Refusal::Grouping => {
                tr("Background jobs, subshells and groups (&, parentheses, braces) are not allowed.")
                    .to_owned()
            }
            Refusal::Backslash => tr("Backslashes are not allowed.").to_owned(),
            Refusal::Comment => tr("Comments (#) are not allowed.").to_owned(),
            Refusal::Caret => tr(
                "A word that starts with ^ is not allowed: some shells (fish) read it as a redirection.",
            )
            .to_owned(),
            Refusal::Assignment => {
                tr("Setting variables before a command is not allowed.").to_owned()
            }
            Refusal::Path(program) => fill(
                tr("“{program}” is a path; only the bare names of read-only programs are allowed."),
                &[("program", program)],
            ),
            Refusal::Sudo => tr("Commands with sudo, su or doas never run.").to_owned(),
            Refusal::NotListed(program) => fill(
                tr("“{program}” is not on the list of read-only programs."),
                &[("program", program)],
            ),
            Refusal::Option { program, option } => fill(
                tr("“{option}” is not allowed for {program}: it may change something."),
                &[("option", option), ("program", program)],
            ),
            Refusal::NoPager(program) => fill(
                tr("{program} needs --no-pager (a pager can run commands)."),
                &[("program", program)],
            ),
            Refusal::Systemctl => tr(
                "systemctl only with status, is-active, is-enabled, is-failed, list-units, list-unit-files, list-timers or show.",
            )
            .to_owned(),
            Refusal::Ip => tr("ip only to show addresses, routes, rules, links and neighbours.")
                .to_owned(),
            Refusal::Device => tr(
                "Paths that may lead to a device (/dev) are not allowed: opening some devices changes the system.",
            )
            .to_owned(),
        }
    }
}

/// `Ok` if `line` only reads (see the module docs), else why not.
pub fn check(line: &str) -> Result<(), Refusal> {
    check_in(line, false)
}

/// [`check`] for a pane whose working directory is known to be under `/dev` (`in_dev`): there
/// any operand may name a device, so only commands without one pass.
pub fn check_in(line: &str, in_dev: bool) -> Result<(), Refusal> {
    // Before trimming: a tab at the end completes too (`find . -del` + tab: `-delete`).
    if line.contains('\t') {
        return Err(Refusal::Hidden);
    }
    let line = line.trim();
    if line.is_empty() {
        return Err(Refusal::Empty);
    }
    if line.len() > MAX_LINE {
        return Err(Refusal::TooLong);
    }
    if line.contains('\n') || line.contains('\r') {
        return Err(Refusal::SeveralLines);
    }
    if line
        .chars()
        .any(|c| c.is_control() || crate::cleantext::is_invisible_format(c))
    {
        return Err(Refusal::Hidden);
    }
    let commands = split(line)?;
    for pipeline in commands {
        for command in pipeline {
            check_command(&command)?;
            if in_dev && command.len() > 1 {
                return Err(Refusal::Device);
            }
        }
    }
    Ok(())
}

/// Whether `word` may name a device: a path with a `dev` segment, or a glob with a segment
/// that could match `dev` before another one (`/d*/x`, `*/x`). A single glob segment (`*`)
/// names files of the working directory: see [`check_in`].
fn names_device(word: &Word) -> bool {
    let segments: Vec<&str> = word.text.split('/').collect();
    if segments.len() < 2 {
        return false;
    }
    let last = segments.len() - 1;
    segments.iter().enumerate().any(|(index, segment)| {
        *segment == "dev"
            || (word.glob
                && index < last
                && could_be_dev(&segment.chars().collect::<Vec<_>>(), &['d', 'e', 'v']))
    })
}

/// Whether the glob `pattern` could match `name` (`*`, `?`; a class or a zsh pattern is
/// taken as matching).
fn could_be_dev(pattern: &[char], name: &[char]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some(('*', rest)) => (0..=name.len()).any(|at| could_be_dev(rest, &name[at..])),
        Some(('?', rest)) => !name.is_empty() && could_be_dev(rest, &name[1..]),
        Some(('[' | '#' | '^' | '~', _)) => true,
        Some((c, rest)) => name.first() == Some(c) && could_be_dev(rest, &name[1..]),
    }
}

/// A word as the shell passes it on: its text without the quotes, whether any part of it
/// was quoted (a quoted word is never an assignment), and whether it holds an unquoted glob
/// character (`*`, `?`, `[`: the shell may make it several words, or one that starts with `-`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Word {
    text: String,
    quoted: bool,
    glob: bool,
}

/// The line as lists (`;`, `&&`, `||`) of pipelines (`|`) of commands (words).
fn split(line: &str) -> Result<Vec<Vec<Vec<Word>>>, Refusal> {
    let mut lists: Vec<Vec<Vec<Word>>> = Vec::new();
    let mut pipeline: Vec<Vec<Word>> = Vec::new();
    let mut command: Vec<Word> = Vec::new();
    let mut word: Option<Word> = None;
    let mut chars = line.chars().peekable();
    // Ends the word under way.
    fn end_word(word: &mut Option<Word>, command: &mut Vec<Word>) {
        if let Some(word) = word.take() {
            command.push(word);
        }
    }
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => end_word(&mut word, &mut command),
            '\'' => {
                let current = word.get_or_insert(Word {
                    text: String::new(),
                    quoted: true,
                    glob: false,
                });
                current.quoted = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        // fish ends no quote at `\'`: the words would differ from the check's.
                        Some('\\') => return Err(Refusal::Backslash),
                        // csh and tcsh expand history even inside single quotes.
                        Some('!') => return Err(Refusal::Expansion),
                        Some(c) => current.text.push(c),
                        None => return Err(Refusal::UnclosedQuote),
                    }
                }
            }
            '"' => {
                let current = word.get_or_insert(Word {
                    text: String::new(),
                    quoted: true,
                    glob: false,
                });
                current.quoted = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('$' | '`' | '!') => return Err(Refusal::Expansion),
                        Some('\\') => return Err(Refusal::Backslash),
                        Some(c) => current.text.push(c),
                        None => return Err(Refusal::UnclosedQuote),
                    }
                }
            }
            '<' | '>' => return Err(Refusal::Redirection),
            '$' | '`' | '!' => return Err(Refusal::Expansion),
            '(' | ')' | '{' | '}' => return Err(Refusal::Grouping),
            '\\' => return Err(Refusal::Backslash),
            '#' if word.is_none() => return Err(Refusal::Comment),
            '^' if word.is_none() => return Err(Refusal::Caret),
            '|' | '&' | ';' => {
                end_word(&mut word, &mut command);
                let ends_list = match c {
                    '|' if chars.peek() == Some(&'|') => {
                        chars.next();
                        true
                    }
                    '|' => false,
                    '&' if chars.peek() == Some(&'&') => {
                        chars.next();
                        true
                    }
                    '&' => return Err(Refusal::Grouping),
                    _ => true,
                };
                if command.is_empty() {
                    return Err(Refusal::Empty);
                }
                pipeline.push(std::mem::take(&mut command));
                if ends_list {
                    lists.push(std::mem::take(&mut pipeline));
                }
            }
            c => {
                let current = word.get_or_insert(Word {
                    text: String::new(),
                    quoted: false,
                    glob: false,
                });
                // zsh's `extended_glob` adds `#`, `^` and `~` (but at the start of a word,
                // where `~` is the home directory and the others are refused above).
                current.glob |= matches!(c, '*' | '?' | '[')
                    || (matches!(c, '#' | '^' | '~') && !current.text.is_empty());
                current.text.push(c);
            }
        }
    }
    end_word(&mut word, &mut command);
    if command.is_empty() {
        return Err(Refusal::Empty);
    }
    pipeline.push(command);
    lists.push(pipeline);
    Ok(lists)
}

/// Whether `word` (unquoted) sets a variable: `NAME=…` with a valid name.
fn is_assignment(word: &Word) -> bool {
    if word.quoted {
        return false;
    }
    let Some((name, _)) = word.text.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The programs `line` starts (the first word of each command), as the shell would split it;
/// empty when the line cannot be split. Stop uses them to tell the agent's command from
/// anything else in the pane's foreground (`app.rs`).
pub fn programs(line: &str) -> Vec<String> {
    split(line.trim())
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .filter_map(|command| command.into_iter().next().map(|word| word.text))
        .collect()
}

fn check_command(words: &[Word]) -> Result<(), Refusal> {
    let Some(first) = words.first() else {
        return Err(Refusal::Empty);
    };
    if is_assignment(first) {
        return Err(Refusal::Assignment);
    }
    let program = first.text.as_str();
    if program.contains('/') {
        return Err(Refusal::Path(program.to_owned()));
    }
    if matches!(program, "sudo" | "su" | "doas" | "pkexec" | "run0") {
        return Err(Refusal::Sudo);
    }
    if !PROGRAMS.contains(&program) {
        return Err(Refusal::NotListed(program.to_owned()));
    }
    if words[1..].iter().any(names_device) {
        return Err(Refusal::Device);
    }
    // The options and operands of these programs are checked: a glob would expand to others.
    if CHECKED.contains(&program) {
        if let Some(word) = words[1..].iter().find(|word| word.glob) {
            return Err(option(program, &word.text));
        }
    }
    let args: Vec<&str> = words[1..].iter().map(|word| word.text.as_str()).collect();
    check_program(program, &args)
}

/// A refusal of `option` for `program`.
fn option(program: &str, option: &str) -> Refusal {
    Refusal::Option {
        program: program.to_owned(),
        option: option.to_owned(),
    }
}

/// Whether `arg` is a long option that names one of `forbidden` (GNU long options may be
/// shortened to any unambiguous start, so `--out` is `--output`).
fn long_forbidden(arg: &str, forbidden: &[&str]) -> bool {
    let Some(name) = arg.strip_prefix("--") else {
        return false;
    };
    let name = name.split('=').next().unwrap_or_default();
    !name.is_empty() && forbidden.iter().any(|full| full.starts_with(name))
}

/// Whether `arg` is a cluster of short options (`-uo`) that holds one of `letters`.
fn short_holds(arg: &str, letters: &[char]) -> bool {
    arg.strip_prefix('-')
        .filter(|rest| !rest.starts_with('-'))
        .is_some_and(|rest| rest.chars().any(|c| letters.contains(&c)))
}

/// The options and arguments of a listed program.
fn check_program(program: &str, args: &[&str]) -> Result<(), Refusal> {
    match program {
        "find" => {
            const ACTIONS: [&str; 9] = [
                "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf",
                "-fls",
            ];
            match args.iter().find(|arg| ACTIONS.contains(arg)) {
                Some(arg) => Err(option(program, arg)),
                None => Ok(()),
            }
        }
        "sort" => {
            const LONG: [&str; 4] = [
                "output",
                "compress-program",
                "temporary-directory",
                "random-source",
            ];
            // cmd.exe's `sort` (an ssh host on Windows) writes with `/O[UTPUT]` and
            // `/T[EMPORARY]`, abbreviated at will and in any case.
            let windows = |arg: &str| {
                let arg = arg.to_ascii_lowercase();
                arg.len() > 1
                    && ["/output", "/temporary"]
                        .iter()
                        .any(|o| o.starts_with(&arg))
            };
            match args.iter().find(|arg| {
                long_forbidden(arg, &LONG) || short_holds(arg, &['o', 'T']) || windows(arg)
            }) {
                Some(arg) => Err(option(program, arg)),
                None => Ok(()),
            }
        }
        "uniq" => {
            // `uniq in out` writes `out`: only flags without values and one file.
            let mut operands = 0;
            for arg in args {
                let flag = arg.strip_prefix('-').is_some_and(|rest| {
                    !rest.is_empty() && rest.chars().all(|c| "cdiuDz".contains(c))
                }) || matches!(
                    *arg,
                    "--count" | "--repeated" | "--unique" | "--ignore-case" | "--zero-terminated"
                );
                if flag {
                    continue;
                }
                if arg.starts_with('-') {
                    return Err(option(program, arg));
                }
                operands += 1;
                if operands > 1 {
                    return Err(option(program, arg));
                }
            }
            Ok(())
        }
        "date" => {
            // `date -s` sets the clock: only formats and the display options.
            match args.iter().find(|arg| {
                !(arg.starts_with('+')
                    || matches!(**arg, "-u" | "--utc" | "--universal" | "-R" | "--rfc-email")
                    || arg.starts_with("-I")
                    || arg.starts_with("--iso-8601")
                    || arg.starts_with("--rfc-3339="))
            }) {
                Some(arg) => Err(option(program, arg)),
                None => Ok(()),
            }
        }
        "hostname" => {
            // `hostname NAME` and `hostname -F` set the name.
            const FLAGS: [&str; 11] = [
                "-f",
                "-s",
                "-i",
                "-I",
                "-d",
                "-A",
                "--fqdn",
                "--short",
                "--ip-address",
                "--all-ip-addresses",
                "--domain",
            ];
            match args.iter().find(|arg| !FLAGS.contains(arg)) {
                Some(arg) => Err(option(program, arg)),
                None => Ok(()),
            }
        }
        "journalctl" => {
            const LONG: [&str; 12] = [
                "vacuum-size",
                "vacuum-time",
                "vacuum-files",
                "rotate",
                "flush",
                "sync",
                "relinquish-var",
                "smart-relinquish-var",
                "setup-keys",
                "update-catalog",
                "cursor-file",
                "new-id128",
            ];
            if let Some(arg) = args.iter().find(|arg| long_forbidden(arg, &LONG)) {
                return Err(option(program, arg));
            }
            if !journalctl_pager_off(args) {
                return Err(Refusal::NoPager(program.to_owned()));
            }
            Ok(())
        }
        "systemctl" => check_systemctl(args),
        "ip" => check_ip(args),
        "ss" => {
            // Only listing flags (`-K` kills sockets), no filters.
            const LONG: [&str; 14] = [
                "--tcp",
                "--udp",
                "--listening",
                "--processes",
                "--numeric",
                "--all",
                "--summary",
                "--extended",
                "--info",
                "--memory",
                "--options",
                "--unix",
                "--ipv4",
                "--ipv6",
            ];
            match args.iter().find(|arg| {
                let short = arg.strip_prefix('-').is_some_and(|rest| {
                    !rest.is_empty() && rest.chars().all(|c| "tulpnax46semoiHrw".contains(c))
                });
                !(short || LONG.contains(arg))
            }) {
                Some(arg) => Err(option(program, arg)),
                None => Ok(()),
            }
        }
        // Programs that only read and write to the terminal, whatever their options.
        _ => Ok(()),
    }
}

/// Whether `journalctl` gets `--no-pager` as an option: not after `--` and not as the value of
/// the option before it (`-u --no-pager` names a unit and leaves the pager on).
fn journalctl_pager_off(args: &[&str]) -> bool {
    // The short options that take a value, and the long ones (any start of their names counts).
    const SHORT: &str = "oDpgcSUtTuFMi";
    const LONG: [&str; 22] = [
        "unit",
        "user-unit",
        "identifier",
        "exclude-identifier",
        "priority",
        "facility",
        "grep",
        "cursor",
        "after-cursor",
        "since",
        "until",
        "output",
        "output-fields",
        "field",
        "directory",
        "file",
        "root",
        "image",
        "image-policy",
        "machine",
        "namespace",
        "interval",
    ];
    let takes_next = |arg: &str| match arg.strip_prefix("--") {
        Some(name) => !name.contains('=') && long_forbidden(arg, &LONG),
        // In a cluster the first letter with a value takes the rest, or the next word if none.
        None => arg.strip_prefix('-').is_some_and(|letters| {
            letters
                .char_indices()
                .find(|(_, c)| SHORT.contains(*c))
                .is_some_and(|(at, c)| at + c.len_utf8() == letters.len())
        }),
    };
    let options = args
        .iter()
        .position(|arg| *arg == "--")
        .map_or(args, |end| &args[..end]);
    options
        .iter()
        .enumerate()
        .any(|(i, arg)| *arg == "--no-pager" && (i == 0 || !takes_next(options[i - 1])))
}

/// `systemctl`: only reading verbs, only options without a separate value (so the first word
/// that is no option is the verb), and `--no-pager` but for the `is-*` verbs.
fn check_systemctl(args: &[&str]) -> Result<(), Refusal> {
    const PROGRAM: &str = "systemctl";
    const FLAGS: [&str; 14] = [
        "--no-pager",
        "--all",
        "-a",
        "--full",
        "-l",
        "--failed",
        "--plain",
        "--no-legend",
        "-q",
        "--quiet",
        "--user",
        "--system",
        "--no-ask-password",
        "-r",
    ];
    const VALUED: [&str; 5] = [
        "--type=",
        "--state=",
        "--lines=",
        "--property=",
        "--output=",
    ];
    const VERBS: [&str; 8] = [
        "status",
        "is-active",
        "is-enabled",
        "is-failed",
        "list-units",
        "list-unit-files",
        "list-timers",
        "show",
    ];
    let mut verb = None;
    for arg in args {
        if arg.starts_with('-') {
            if !(FLAGS.contains(arg) || VALUED.iter().any(|prefix| arg.starts_with(prefix))) {
                return Err(option(PROGRAM, arg));
            }
        } else if verb.is_none() {
            verb = Some(*arg);
        }
    }
    let verb = verb.unwrap_or("list-units");
    if !VERBS.contains(&verb) {
        return Err(Refusal::Systemctl);
    }
    if !verb.starts_with("is-") && !args.contains(&"--no-pager") {
        return Err(Refusal::NoPager(PROGRAM.to_owned()));
    }
    Ok(())
}

/// `ip`: known display flags, an object that shows (`ip` takes any start of an object's name,
/// in the order of its own table: address, route and rule come first for their letters), and
/// no verb but a showing one.
fn check_ip(args: &[&str]) -> Result<(), Refusal> {
    const FLAGS: [&str; 18] = [
        "-4",
        "-6",
        "-s",
        "-stats",
        "-statistics",
        "-d",
        "-details",
        "-br",
        "-brief",
        "-c",
        "-color",
        "-j",
        "-json",
        "-p",
        "-pretty",
        "-o",
        "-oneline",
        "-h",
    ];
    const OBJECTS: [&str; 6] = ["address", "route", "rule", "neighbor", "neighbour", "link"];
    const VERBS: [&str; 5] = ["show", "list", "lst", "ls", "sh"];
    let mut rest = args.iter();
    let object = loop {
        match rest.next() {
            Some(arg) if arg.starts_with('-') => {
                if !FLAGS.contains(arg) {
                    return Err(option("ip", arg));
                }
            }
            Some(arg) => break *arg,
            None => return Err(Refusal::Ip),
        }
    };
    if !OBJECTS.iter().any(|name| name.starts_with(object)) {
        return Err(Refusal::Ip);
    }
    match rest.next() {
        None => Ok(()),
        Some(verb) if VERBS.contains(verb) => Ok(()),
        Some(_) => Err(Refusal::Ip),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_the_first_words_of_each_command() {
        assert_eq!(
            programs(" df -h | sort -n; tail -f 'a b' && uptime "),
            ["df", "sort", "tail", "uptime"]
        );
        assert_eq!(programs("sleep 300"), ["sleep"]);
        assert!(programs("cat 'open").is_empty());
    }

    fn passes(line: &str) -> bool {
        check(line).is_ok()
    }

    #[test]
    fn plain_reading_commands_pass() {
        for line in [
            "ls -la /var/log",
            "cat /etc/os-release",
            "head -n 50 app.log",
            "tail -n 200 /var/log/syslog",
            "grep -i 'error|fail' /var/log/app.log",
            "grep -c \"timeout\" a.log b.log",
            "find /var/log -name '*.log' -mtime -1",
            "stat app.log",
            "df -h",
            "du -sh /var/log",
            "ps aux",
            "uptime",
            "journalctl --no-pager -u nginx -n 100",
            "journalctl --no-pager --since today -p err",
            "systemctl status nginx --no-pager",
            "systemctl is-active nginx",
            "systemctl --no-pager list-units --type=service --state=failed",
            "ip addr show",
            "ip -br a",
            "ip route",
            "ip r show",
            "ss -tulpn",
            "uname -a",
            "id",
            "whoami",
            "wc -l app.log",
            "sort app.log | uniq -c | sort -rn | head -20",
            "grep ERROR app.log | cut -d' ' -f1 | sort | uniq -c",
            "uptime; df -h && free -m || whoami",
            "date",
            "date +%s",
            "hostname -f",
            "zcat old.log.gz | grep -c error",
            "ls *.log",
            "sort /var/log/app.log /opt/app/out.log",
        ] {
            assert_eq!(check(line), Ok(()), "{line}");
        }
    }

    #[test]
    fn writing_running_and_hidden_things_are_refused() {
        for (line, refusal) in [
            ("", Refusal::Empty),
            ("ls\nrm -rf /", Refusal::SeveralLines),
            ("ls > out", Refusal::Redirection),
            ("cat < /etc/passwd", Refusal::Redirection),
            ("grep x a.log 2>&1", Refusal::Redirection),
            ("echo $(id)", Refusal::Expansion),
            ("ls `id`", Refusal::Expansion),
            ("cat $HOME/x", Refusal::Expansion),
            ("cat \"$HOME\"", Refusal::Expansion),
            ("ls !!", Refusal::Expansion),
            ("ls & rm x", Refusal::Grouping),
            ("(ls)", Refusal::Grouping),
            ("{ ls; }", Refusal::Grouping),
            ("ls a\\ b", Refusal::Backslash),
            ("# just a comment", Refusal::Comment),
            ("ls 'unclosed", Refusal::UnclosedQuote),
            ("PAGER=sh journalctl --no-pager", Refusal::Assignment),
            ("/tmp/ls", Refusal::Path("/tmp/ls".into())),
            ("sudo ls", Refusal::Sudo),
            ("rm -rf /tmp/x", Refusal::NotListed("rm".into())),
            ("ls | sh", Refusal::NotListed("sh".into())),
            ("ls; rm x", Refusal::NotListed("rm".into())),
            ("ls && reboot", Refusal::NotListed("reboot".into())),
            ("ls | xargs rm", Refusal::NotListed("xargs".into())),
            ("ls | tee out", Refusal::NotListed("tee".into())),
            ("awk '{print}' a", Refusal::NotListed("awk".into())),
            ("sed -i s/a/b/ f", Refusal::NotListed("sed".into())),
            ("less app.log", Refusal::NotListed("less".into())),
            ("ls\u{202e}", Refusal::Hidden),
            // Typed into a shell without bracketed paste a tab completes, mostly to nothing,
            // and joins the words around it: `find . -delete`, `sort -o out in`.
            ("find . -\tdelete", Refusal::Hidden),
            ("sort -\to out in", Refusal::Hidden),
            ("ls\t-l", Refusal::Hidden),
            ("find . -del\t", Refusal::Hidden),
            ("ls ;", Refusal::Empty),
            ("| ls", Refusal::Empty),
        ] {
            assert_eq!(check(line), Err(refusal), "{line}");
        }
    }

    #[test]
    fn options_that_change_something_are_refused_in_every_spelling() {
        for line in [
            "find . -delete",
            "find . -name x -exec rm {} ;",
            "find . -fprint out",
            "sort -o out in",
            "sort -uo out in",
            "sort --output=out in",
            "sort --out=out in",
            "sort --compress-program=sh in",
            // The `sort` of Windows' cmd.exe (an ssh host may run it) writes with `/O`.
            "sort in /O out",
            "sort in /o out",
            "sort /OUTPUT out in",
            "sort /out out in",
            "sort in /T x",
            "sort in /temporary x",
            "uniq in out",
            "uniq -f 1 in",
            "date -s 2020-01-01",
            "date --set=now",
            "hostname evil",
            "hostname -F /tmp/name",
            "journalctl --no-pager --vacuum-size=1M",
            "journalctl --no-pager --vacuum-t=1s",
            "journalctl --no-pager --rotate",
            "journalctl --no-pager --rot",
            "journalctl --no-pager --flush",
            "journalctl --no-pager --cursor-file=x",
            "journalctl -u nginx",
            "systemctl stop nginx",
            "systemctl restart nginx --no-pager",
            "systemctl -n status stop nginx",
            "systemctl --no-pager -H host status",
            "systemctl status nginx",
            "systemctl",
            "ip link set eth0 down",
            "ip addr add 10.0.0.1/24 dev eth0",
            "ip route flush all",
            "ip -batch file",
            "ip netns exec x sh",
            "ip addrlabel",
            "ip",
            "ss -K dst 1.2.3.4",
            "ss --kill",
            "ss state established",
        ] {
            assert!(!passes(line), "{line}");
        }
    }

    #[test]
    fn reasons_name_the_program_and_option() {
        assert_eq!(
            check("sort -o out in"),
            Err(Refusal::Option {
                program: "sort".into(),
                option: "-o".into()
            })
        );
        assert_eq!(
            check("journalctl -u x"),
            Err(Refusal::NoPager("journalctl".into()))
        );
        assert_eq!(check("systemctl stop x"), Err(Refusal::Systemctl));
        for refusal in [
            Refusal::NotListed("rm".into()),
            Refusal::Systemctl,
            Refusal::Ip,
            Refusal::NoPager("journalctl".into()),
        ] {
            assert!(!refusal.message().is_empty());
        }
        assert!(Refusal::NotListed("rm".into()).message().contains("“rm”"));
    }

    #[test]
    fn quoted_operators_are_text_and_never_split() {
        // Inside single quotes everything but `!` and `\\` is text; the program is still `grep`.
        assert_eq!(check("grep 'a; rm -rf / | sh > x' f"), Ok(()));
        assert_eq!(check("grep '$(id)' f"), Ok(()));
        // A quoted name is no assignment, but still no listed program.
        assert_eq!(check("'A=1' ls"), Err(Refusal::NotListed("A=1".into())));
        // Quotes around a program change nothing.
        assert_eq!(check("'rm' x"), Err(Refusal::NotListed("rm".into())));
        assert!(check("\"find\" . -delete").is_err());
    }

    #[test]
    fn no_pager_taken_as_the_value_of_an_option_keeps_the_pager() {
        for line in [
            "journalctl -u --no-pager",
            "journalctl -fu --no-pager",
            "journalctl --unit --no-pager",
            "journalctl --un --no-pager",
            "journalctl -n 5 --since --no-pager",
            "journalctl -- --no-pager",
        ] {
            assert_eq!(
                check(line),
                Err(Refusal::NoPager("journalctl".into())),
                "{line}"
            );
        }
        for line in [
            "journalctl -u nginx --no-pager",
            "journalctl -f --no-pager",
            "journalctl -b --no-pager",
            "journalctl --unit=nginx --no-pager",
            "journalctl -unginx --no-pager",
        ] {
            assert_eq!(check(line), Ok(()), "{line}");
        }
    }

    #[test]
    fn history_expansion_is_refused_inside_single_quotes_too() {
        // csh and tcsh expand `!` even inside single quotes (`!rm` runs the last `rm` again).
        assert_eq!(check("grep '!rm' f"), Err(Refusal::Expansion));
        assert_eq!(check("grep -v 'a!b' f"), Err(Refusal::Expansion));
    }

    #[test]
    fn a_backslash_in_single_quotes_is_refused() {
        // fish reads `\'` inside single quotes as a quote that does not end them: there the
        // quoted words below run `touch` between two `cat`s, while a POSIX shell sees text.
        assert_eq!(
            check("cat 'a\\' ' ; touch /tmp/x ; cat \\'"),
            Err(Refusal::Backslash)
        );
        assert_eq!(check("grep 'a\\.b' f"), Err(Refusal::Backslash));
    }

    #[test]
    fn globs_never_reach_a_program_whose_arguments_are_checked() {
        // The shell expands `*.log` to several words, or to a file named `-delete`: what the
        // check saw is not what runs (`uniq a.log b.log` writes b.log).
        for line in [
            "uniq *.log",
            "uniq -c app.?og",
            "find * -name x",
            "sort *",
            "sort [a-z]*",
            "date *",
            "systemctl --no-pager status *",
            "journalctl --no-pager *",
            "ip link show *",
            // zsh with `extended_glob`: `x#` (any number of x), `a~b` (a but not b) and `a^b`
            // are patterns too: `-delete~zzz` and `-delet#e` expand to a file named `-delete`.
            "find . -delete~zzz",
            "find . -delet#e",
            "find . x^y",
            "sort -t~ in",
        ] {
            assert!(!passes(line), "{line}");
        }
        // A tilde at the start is the home directory.
        assert_eq!(check("find ~/logs -name '*.log'"), Ok(()));
        assert_eq!(check("find ~ -name 'a~b#c'"), Ok(()));
        // Quoted, a glob is text; programs that only read may still get one.
        assert_eq!(check("find . -name '*.log'"), Ok(()));
        assert_eq!(check("uniq -c 'a*.log'"), Ok(()));
        assert_eq!(check("grep -c error *.log"), Ok(()));
        assert_eq!(check("ls -la /var/log/*.gz"), Ok(()));
    }

    #[test]
    fn paths_that_may_name_a_device_are_refused() {
        // Opening some devices changes the system (`/dev/watchdog` arms the watchdog, a tape
        // rewinds, a serial port drops DTR).
        for line in [
            "cat /dev/watchdog",
            "head -c 10 /dev/st0",
            "cat ../dev/ttyS0",
            "cat ../../dev/x",
            "cat dev/watchdog",
            "grep -f /dev/watchdog app.log",
            "wc --files0-from=/dev/watchdog",
            "ls -l /dev/",
            "cat ~/dev/notes.txt",
            // Globs that could reach one.
            "cat /d*/watchdog",
            "cat /?ev/x",
            "cat /[d]ev/x",
            "cat */watchdog",
            "head ../*/st0",
            "cat /var/*/x.log",
        ] {
            assert_eq!(check(line), Err(Refusal::Device), "{line}");
        }
        for line in [
            "grep dev app.log",
            "cat /var/log/devices.log",
            "cat /srv/development/x",
            "grep -c error *.log",
            "ls -la /var/log/*.gz",
            "ls *",
        ] {
            assert_eq!(check(line), Ok(()), "{line}");
        }
        // With the working directory under /dev, no operand at all.
        assert_eq!(check_in("cat watchdog", true), Err(Refusal::Device));
        assert_eq!(check_in("ls -l", true), Err(Refusal::Device));
        assert_eq!(check_in("uptime", true), Ok(()));
        assert_eq!(check_in("cat x", false), Ok(()));
        assert_eq!(check_in("rm x", true), Err(Refusal::NotListed("rm".into())));
    }

    #[test]
    fn a_word_starting_with_a_caret_is_refused() {
        // fish before 3.3 reads `^file` as a redirection of the error output.
        for line in ["ls ^/tmp/out", "grep x a.log ^err", "ls; ^x"] {
            assert!(!passes(line), "{line}");
        }
        assert_eq!(check("ls ^x"), Err(Refusal::Caret));
        // Quoted, or inside a word, it is text.
        assert_eq!(check("grep '^error' app.log"), Ok(()));
        assert_eq!(check("grep a^b app.log"), Ok(()));
    }

    #[test]
    fn nothing_odd_ever_passes() {
        // Every character that has a meaning to a shell refuses a line when it stands unquoted
        // in the middle of an otherwise allowed command.
        for c in [
            '<', '>', '$', '`', '!', '&', '(', ')', '{', '}', '\\', '\n', '\u{7}',
        ] {
            let line = format!("ls a{c}b");
            assert!(!passes(&line), "{line:?}");
        }
        // Long lines are not checked.
        assert_eq!(check(&"ls ".repeat(400)), Err(Refusal::TooLong));
    }
}
