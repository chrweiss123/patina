// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether a command of the AI agent only reads (see `docs/ai-agent.md#read-commands`).
//!
//! A parser, not a pattern on the string: the line is split into words the way a POSIX shell
//! would, and it counts as a read command only when Patina understands **all** of it. In
//! doubt it is a writing command (which asks first). The result is a [`Plan`]: the argument
//! vectors of the pipelines, which Patina runs itself without a shell (this computer) or
//! writes back as a canonical line (`Plan::line`, only plain words in single quotes where
//! needed), so what runs is exactly what was checked, in every shell.
//!
//! - **Syntax**: words, single and double quotes (no `$`, backquote, `\` or `!` inside either:
//!   fish, csh and tcsh read some of them even in single quotes), `|`, `&&`, `||`, `;`.
//!   Everything else is writing: redirections (also here-documents and process substitution),
//!   `&`, parentheses, braces, command substitution, variables, history expansion, comments,
//!   unquoted globs and `~`, assignments before a command, several lines, control and
//!   invisible characters.
//! - **Programs**: bare names on a list, each with the options that cannot write or run
//!   something (an allow-list per program; GNU abbreviations of long options are not
//!   accepted). `sudo`, `xargs`, `env`, `sed`, `awk`, `tee`, `dd`, shells, builtins and
//!   everything else unknown are writing.
//! - **Credentials**: a word that names a credential (`.ssh`, `.gnupg`, `.kdbx`, tokens,
//!   Patina's own folders, `/proc/*/environ`, ...) makes the command [`Class::Denied`], also
//!   when it would be writing and also in autonomous mode. Checked on the raw line first.
//!
//! Plain Rust: no state, no I/O (compiled in the fuzz crate).

use crate::cleantext::is_hidden;

/// The longest line classified.
pub const MAX_LINE: usize = 1000;
/// The most commands (all stages of all pipelines) in one line.
pub const MAX_COMMANDS: usize = 12;

/// What a command line is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Class {
    /// It only reads: this is what runs.
    Read(Plan),
    /// It may change something, or Patina cannot tell: it asks first.
    Write(Why),
    /// It names a credential: it never runs, at no level.
    Denied(Why),
}

/// How a pipeline joins the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// `;` (also the first one).
    Seq,
    /// `&&`.
    And,
    /// `||`.
    Or,
}

/// The pipelines of a line, each with the link to the one before.
pub type Parts = Vec<(Link, Vec<Vec<String>>)>;

/// Pipelines (each a list of argument vectors joined by `|`) and how they join.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub parts: Parts,
}

impl Plan {
    /// The canonical line: plain words bare, everything else in single quotes.
    pub fn line(&self) -> String {
        self.render("")
    }

    /// [`Plan::line`] for a shell that may have aliases or functions: every command goes
    /// through `command`, which skips them.
    pub fn line_for_pane(&self) -> String {
        self.render("command ")
    }

    fn render(&self, prefix: &str) -> String {
        let mut out = String::new();
        for (index, (link, stages)) in self.parts.iter().enumerate() {
            if index > 0 {
                out.push_str(match link {
                    Link::Seq => " ; ",
                    Link::And => " && ",
                    Link::Or => " || ",
                });
            }
            for (number, argv) in stages.iter().enumerate() {
                if number > 0 {
                    out.push_str(" | ");
                }
                out.push_str(prefix);
                let words: Vec<String> = argv.iter().map(|word| quote(word)).collect();
                out.push_str(&words.join(" "));
            }
        }
        out
    }

    /// The names of the programs, in order.
    #[cfg(any(test, fuzzing))]
    pub fn programs(&self) -> Vec<String> {
        self.parts
            .iter()
            .flat_map(|(_, stages)| stages.iter())
            .filter_map(|argv| argv.first().cloned())
            .collect()
    }
}

/// `word` as one shell word: bare if it holds only safe characters, else in single quotes
/// (a word never holds a quote or a backslash, see [`words`]).
fn quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
        && !word.starts_with('=');
    if plain {
        word.to_owned()
    } else {
        format!("'{word}'")
    }
}

/// Why a line is not a read command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    Empty,
    TooLong,
    /// Control, invisible or reordering characters, or several lines.
    Hidden,
    UnclosedQuote,
    /// `<` or `>` (also `<<` and `<(`).
    Redirection,
    /// `$`, backquotes or `!`.
    Expansion,
    /// `&`, parentheses or braces.
    Grouping,
    Backslash,
    Comment,
    /// A word that starts with `^` (a redirection in older fish).
    Caret,
    /// An unquoted `*`, `?`, `[`, `]` or a leading `~`: the shell would make other words.
    Glob,
    /// `NAME=value` before a command.
    Assignment,
    /// A quote inside a word, an empty command, a trailing operator, too many commands.
    Syntax,
    /// A path instead of a bare program name.
    Path(String),
    NotListed(String),
    /// An option this program may not get (or not understood).
    Option {
        program: String,
        option: String,
    },
    /// More or other arguments than the program may get for reading.
    Operands(String),
    /// A path that may name a device.
    Device,
    /// A credential (only for [`Class::Denied`]).
    Credential,
}

impl Why {
    pub fn message(&self) -> String {
        use crate::modules::ai::{t, ta};
        match self {
            Why::Empty => t("classify-empty").to_owned(),
            Why::TooLong => t("classify-too-long").to_owned(),
            Why::Hidden => t("classify-hidden").to_owned(),
            Why::UnclosedQuote => t("classify-unclosed-quote").to_owned(),
            Why::Redirection => t("classify-redirection").to_owned(),
            Why::Expansion => t("classify-expansion").to_owned(),
            Why::Grouping => t("classify-grouping").to_owned(),
            Why::Backslash => t("classify-backslash").to_owned(),
            Why::Comment => t("classify-comment").to_owned(),
            Why::Caret => t("classify-caret").to_owned(),
            Why::Glob => t("classify-glob").to_owned(),
            Why::Assignment => t("classify-assignment").to_owned(),
            Why::Syntax => t("classify-syntax").to_owned(),
            Why::Path(program) => ta("classify-path", &[("program", program)]),
            Why::NotListed(program) => ta("classify-not-listed", &[("program", program)]),
            Why::Option { program, option } => ta(
                "classify-option",
                &[("program", program), ("option", option)],
            ),
            Why::Operands(program) => ta("classify-operands", &[("program", program)]),
            Why::Device => t("classify-device").to_owned(),
            Why::Credential => t("classify-credential").to_owned(),
        }
    }
}

/// Folders and files that are credentials beyond the built-in names (Patina's own folders on
/// this computer): absolute paths, checked as prefixes of absolute words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Guard {
    pub deny: Vec<String>,
}

/// [`classify_with`] without extra folders.
pub fn classify(line: &str) -> Class {
    classify_with(line, &Guard::default())
}

/// What `line` is. Total: never panics, whatever the bytes.
pub fn classify_with(line: &str, guard: &Guard) -> Class {
    if credential(line, guard) {
        return Class::Denied(Why::Credential);
    }
    match plan(line) {
        Ok(plan) => {
            // The words of the plan are the ones that run: check them again as words.
            let named = plan
                .parts
                .iter()
                .flat_map(|(_, stages)| stages.iter().flatten())
                .any(|word| credential(word, guard));
            if named {
                Class::Denied(Why::Credential)
            } else if plan.line_for_pane().len() > MAX_LINE {
                // What is typed (quotes, spaces, `command `, git's options) is longer than
                // what was read: it must fit the limit too.
                Class::Write(Why::TooLong)
            } else {
                Class::Read(plan)
            }
        }
        Err(why) => Class::Write(why),
    }
}

// ---------------------------------------------------------------------------------------------
// Credentials

/// Segments (folder or file names) that are credentials wherever they stand.
const SEGMENTS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".kube",
    ".azure",
    ".docker",
    ".password-store",
    ".netrc",
    "_netrc",
    ".pgpass",
    ".my.cnf",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
    ".dockercfg",
    ".htpasswd",
    "htpasswd",
    "shadow",
    "shadow-",
    "gshadow",
    "gshadow-",
    "kubeconfig",
    "master.key",
    "wallet.dat",
    "secring.gpg",
    ".vault-token",
    ".boto",
    ".s3cfg",
    ".terraformrc",
    ".msmtprc",
    ".fetchmailrc",
    ".mbsyncrc",
    ".authinfo",
    ".vault-pass",
    ".vault_pass",
    "wp-config.php",
    "logins.json",
    "key3.db",
    "key4.db",
    "cookies.sqlite",
    // Whole folders: tokens, private keys, saved logins and sessions.
    ".mozilla",
    ".thunderbird",
    "wireguard",
    "openvpn",
    "system-connections",
    "keyrings",
    "kwalletd",
];

/// Folders below `.config` that hold tokens, saved logins or sessions of a program.
const CONFIG_FOLDERS: &[&str] = &[
    "gh",
    "glab-cli",
    "hub",
    "rclone",
    "gcloud",
    "doctl",
    "op",
    "helm",
    "google-chrome",
    "chromium",
    "bravesoftware",
    "microsoft-edge",
    "vivaldi",
    "signal",
    "discord",
    "slack",
    "bitwarden",
    "keepassxc",
];

/// Whether `raw` (a whole line or one word) names a credential. Read as pieces split at every
/// character a path cannot hold, then segment by segment.
pub fn credential(raw: &str, guard: &Guard) -> bool {
    let lowered = raw.to_lowercase();
    lowered
        .split(|c: char| {
            c.is_whitespace() || "'\"`;|&<>(){}$=,:*?[]#!^\\".contains(c) || is_hidden(c)
        })
        .filter(|piece| !piece.is_empty())
        .any(|piece| {
            piece_is_credential(piece, guard)
                || glued_values(piece).any(|value| piece_is_credential(value, guard))
        })
}

/// The values a short option may hold glued to its flags (`-f.ssh/x`, `-nf/proc/1/environ`):
/// every end of the word after the dash. A long option and a plain word have none.
pub fn glued_values(word: &str) -> impl Iterator<Item = &str> {
    let short = word.starts_with('-') && !word.starts_with("--");
    word.char_indices()
        .skip(2)
        .filter(move |_| short)
        .map(|(at, _)| &word[at..])
}

fn piece_is_credential(piece: &str, guard: &Guard) -> bool {
    let path = normalize(piece);
    if guard.deny.iter().any(|deny| {
        let deny = deny.to_lowercase();
        let deny = deny.trim_end_matches('/');
        !deny.is_empty() && (path == deny || path.starts_with(&format!("{deny}/")))
    }) {
        return true;
    }
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if path.starts_with("/proc/")
        && segments
            .iter()
            .any(|s| matches!(*s, "environ" | "mem" | "kcore" | "kmem"))
    {
        return true;
    }
    if path.starts_with("/dev/") && matches!(segments.last(), Some(&"mem" | &"kmem" | &"port")) {
        return true;
    }
    // Patina's own folders by their usual places (the guard names the real ones).
    let own = segments.windows(2).any(|pair| {
        matches!(pair[0], ".config" | ".cache" | "share" | "state") && pair[1].starts_with("patina")
    });
    let program_config = segments
        .windows(2)
        .any(|pair| pair[0] == ".config" && CONFIG_FOLDERS.contains(&pair[1]));
    // The words as written count too: `link/..` is not the folder above `link` when `link` is
    // a symbolic link, so a credential's name before a `..` is no way out of the check.
    let written: Vec<&str> = piece
        .split('/')
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .collect();
    own || program_config
        || segments_name_credential(&segments)
        || segments_name_credential(&written)
}

fn segments_name_credential(segments: &[&str]) -> bool {
    segments.iter().any(|segment| {
        SEGMENTS.contains(segment)
            || segment.starts_with("id_")
            || segment.starts_with("ssh_host_")
            || segment.starts_with(".env")
            || segment.contains("credentials")
            || [
                "keyfile",
                "key-file",
                "key_file",
                "recovery-code",
                "recovery_code",
            ]
            .iter()
            .any(|name| segment.contains(name))
            || segment.ends_with("_history")
            || segment.starts_with("patina-protokolle")
            || segment.contains("secret")
            || segment.contains("private")
            || [
                ".kdbx",
                ".kdb",
                ".pem",
                ".key",
                ".p12",
                ".pfx",
                ".jks",
                ".keystore",
                ".gpg",
                ".pgp",
                ".token",
                ".keyx",
                ".keytab",
                ".ovpn",
                ".ppk",
                ".tfstate",
                ".tfvars",
                ".keyring",
                ".psafe3",
            ]
            .iter()
            .any(|ext| segment.ends_with(ext))
    })
}

/// `path` without `.` and `..` segments (an absolute path cannot climb above `/`); a relative
/// one keeps the `..` it cannot resolve.
fn normalize(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for segment in path.split('/').filter(|s| !s.is_empty() && *s != ".") {
        if segment == ".." {
            match out.last() {
                Some(&"..") => out.push(segment),
                Some(_) => {
                    out.pop();
                }
                None if absolute => {}
                None => out.push(segment),
            }
        } else {
            out.push(segment);
        }
    }
    let joined = out.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

/// [`device`] for a word and for the path inside it: the value of `--file=/dev/zero` or of an
/// option with its value attached (`-O/dev/zero`).
fn names_device(word: &str) -> bool {
    let attached = word
        .strip_prefix('-')
        .and_then(|rest| rest.find('/').map(|at| &rest[at..]));
    device(word)
        || word.split_once('=').is_some_and(|(_, value)| device(value))
        || attached.is_some_and(device)
}

/// Whether a word may name a device (`/dev/...`, or a relative path that climbs and then
/// enters a `dev` folder).
fn device(word: &str) -> bool {
    let path = normalize(word);
    if path == "/dev" || path.starts_with("/dev/") {
        return true;
    }
    if path.starts_with('/') {
        return false;
    }
    let mut climbed = false;
    for segment in path.split('/') {
        match segment {
            ".." => climbed = true,
            "dev" if climbed => return true,
            _ => {}
        }
    }
    false
}

// ---------------------------------------------------------------------------------------------
// Lexer

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Word(String),
    Pipe,
    Op(Link),
}

/// The words and operators of `line`, or why they cannot be trusted.
fn lex(line: &str) -> Result<Vec<Token>, Why> {
    let chars: Vec<char> = line.chars().collect();
    let mut tokens = Vec::new();
    let mut word: Option<String> = None;
    let mut i = 0;
    macro_rules! flush {
        () => {
            if let Some(done) = word.take() {
                tokens.push(Token::Word(done));
            }
        };
    }
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if is_hidden(c) || (c.is_whitespace() && c != ' ') {
            return Err(Why::Hidden);
        }
        match c {
            ' ' => flush!(),
            '\'' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    let Some(&q) = chars.get(i) else {
                        return Err(Why::UnclosedQuote);
                    };
                    i += 1;
                    match q {
                        '\'' => break,
                        '!' => return Err(Why::Expansion),
                        '\\' => return Err(Why::Backslash),
                        _ if is_hidden(q) || (q.is_whitespace() && q != ' ') => {
                            return Err(Why::Hidden)
                        }
                        _ => current.push(q),
                    }
                }
            }
            '"' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    let Some(&q) = chars.get(i) else {
                        return Err(Why::UnclosedQuote);
                    };
                    i += 1;
                    match q {
                        '"' => break,
                        '$' | '`' | '!' => return Err(Why::Expansion),
                        '\\' => return Err(Why::Backslash),
                        _ if is_hidden(q) || (q.is_whitespace() && q != ' ') => {
                            return Err(Why::Hidden)
                        }
                        _ => current.push(q),
                    }
                }
            }
            '\\' => return Err(Why::Backslash),
            '$' | '`' | '!' => return Err(Why::Expansion),
            '<' | '>' => return Err(Why::Redirection),
            '(' | ')' | '{' | '}' => return Err(Why::Grouping),
            '&' => {
                if chars.get(i) == Some(&'&') {
                    i += 1;
                    flush!();
                    tokens.push(Token::Op(Link::And));
                } else if chars.get(i) == Some(&'>') {
                    return Err(Why::Redirection);
                } else {
                    return Err(Why::Grouping);
                }
            }
            '|' => match chars.get(i) {
                Some('|') => {
                    i += 1;
                    flush!();
                    tokens.push(Token::Op(Link::Or));
                }
                Some('&') => return Err(Why::Redirection),
                _ => {
                    flush!();
                    tokens.push(Token::Pipe);
                }
            },
            ';' => {
                flush!();
                tokens.push(Token::Op(Link::Seq));
            }
            '#' if word.is_none() => return Err(Why::Comment),
            '^' if word.is_none() => return Err(Why::Caret),
            '~' if word.is_none() => return Err(Why::Glob),
            '*' | '?' | '[' | ']' => return Err(Why::Glob),
            _ => word.get_or_insert_with(String::new).push(c),
        }
    }
    flush!();
    Ok(tokens)
}

/// The commands of `line`: operators checked, every word free of quotes.
fn words(line: &str) -> Result<Parts, Why> {
    if line.trim().is_empty() {
        return Err(Why::Empty);
    }
    if line.len() > MAX_LINE {
        return Err(Why::TooLong);
    }
    let mut parts: Parts = Vec::new();
    let mut link = Link::Seq;
    let mut stages: Vec<Vec<String>> = Vec::new();
    let mut argv: Vec<String> = Vec::new();
    let mut count = 0;
    for token in lex(line)? {
        match token {
            Token::Word(word) => {
                // A quote inside a word (from `"it's"`) cannot be written back safely.
                if word.contains('\'') {
                    return Err(Why::Syntax);
                }
                argv.push(word);
            }
            Token::Pipe | Token::Op(_) => {
                if argv.is_empty() {
                    return Err(Why::Syntax);
                }
                count += 1;
                stages.push(std::mem::take(&mut argv));
                if let Token::Op(next) = token {
                    parts.push((link, std::mem::take(&mut stages)));
                    link = next;
                }
            }
        }
    }
    if argv.is_empty() {
        return Err(Why::Syntax);
    }
    count += 1;
    stages.push(argv);
    parts.push((link, stages));
    if count > MAX_COMMANDS {
        return Err(Why::Syntax);
    }
    Ok(parts)
}

// ---------------------------------------------------------------------------------------------
// Programs

/// The options of one program: what it may get and still only read.
struct Spec {
    name: &'static str,
    /// Short flags without a value (`-l`, clusters such as `-la`).
    short: &'static str,
    /// Short flags that take a value (`-n 5`, `-n5`).
    short_val: &'static str,
    /// Long flags without a value.
    long: &'static [&'static str],
    /// Long flags with a value (`--lines=5` or `--lines 5`).
    long_val: &'static [&'static str],
    /// Long flags with an optional value (`--color`, `--color=auto`).
    long_opt: &'static [&'static str],
    /// The most operands (files, patterns, names).
    max_operands: usize,
    /// The first operand must be one of these (`systemctl status`).
    sub: &'static [&'static str],
    /// Words put right after the program.
    inject: &'static [&'static str],
}

const NONE: &[&str] = &[];

const fn spec(name: &'static str) -> Spec {
    Spec {
        name,
        short: "",
        short_val: "",
        long: NONE,
        long_val: NONE,
        long_opt: NONE,
        max_operands: usize::MAX,
        sub: NONE,
        inject: NONE,
    }
}

const GREP_LONG: &[&str] = &[
    "ignore-case",
    "no-ignore-case",
    "invert-match",
    "word-regexp",
    "line-regexp",
    "count",
    "files-with-matches",
    "files-without-match",
    "only-matching",
    "quiet",
    "silent",
    "no-messages",
    "line-number",
    "with-filename",
    "no-filename",
    "text",
    "extended-regexp",
    "fixed-strings",
    "basic-regexp",
    "perl-regexp",
    "null",
    "null-data",
    "byte-offset",
    "initial-tab",
];
const GREP_LONG_VAL: &[&str] = &[
    "after-context",
    "before-context",
    "context",
    "max-count",
    "regexp",
    "file",
    "binary-files",
];

const SPECS: &[Spec] = &[
    Spec {
        short: "1aAbBcCdDfFgGhHiklLmnNopqQrRsStuUvxXZ",
        short_val: "IwT",
        long: &[
            "all",
            "almost-all",
            "classify",
            "directory",
            "human-readable",
            "inode",
            "dereference",
            "numeric-uid-gid",
            "reverse",
            "recursive",
            "size",
            "si",
            "group-directories-first",
            "no-group",
            "author",
            "time",
        ],
        long_val: &["sort", "time-style", "width", "ignore", "hide"],
        long_opt: &["color", "indicator-style", "format"],
        ..spec("ls")
    },
    Spec {
        short: "AbeEnstTuv",
        long: &[
            "show-all",
            "number-nonblank",
            "show-ends",
            "number",
            "squeeze-blank",
            "show-tabs",
            "show-nonprinting",
        ],
        ..spec("cat")
    },
    Spec {
        short: "AbeEnstTuv",
        ..spec("zcat")
    },
    Spec {
        short: "qvz0123456789",
        short_val: "nc",
        long: &["quiet", "silent", "verbose", "zero-terminated"],
        long_val: &["lines", "bytes"],
        ..spec("head")
    },
    // No `-f`, `-F`, `--follow`: they never end.
    Spec {
        short: "qvz0123456789",
        short_val: "nc",
        long: &["quiet", "silent", "verbose", "zero-terminated"],
        long_val: &["lines", "bytes"],
        ..spec("tail")
    },
    Spec {
        short: "clmwL",
        long: &["bytes", "chars", "lines", "words", "max-line-length"],
        ..spec("wc")
    },
    // No `-o`, `-T`, `--output`, `--compress-program`, `--files0-from`.
    Spec {
        short: "bcCdfghimMnrRsuVz",
        short_val: "ktS",
        long: &[
            "reverse",
            "numeric-sort",
            "unique",
            "ignore-case",
            "stable",
            "version-sort",
            "human-numeric-sort",
            "month-sort",
            "dictionary-order",
            "ignore-leading-blanks",
            "general-numeric-sort",
            "check",
            "merge",
            "zero-terminated",
        ],
        long_val: &["key", "field-separator", "buffer-size"],
        ..spec("sort")
    },
    // One file only: the second operand of `uniq` is its output file.
    Spec {
        short: "cdDiuz",
        short_val: "fsw",
        long: &[
            "count",
            "repeated",
            "unique",
            "ignore-case",
            "zero-terminated",
        ],
        long_val: &["skip-fields", "skip-chars", "check-chars"],
        max_operands: 1,
        ..spec("uniq")
    },
    Spec {
        short: "nsz",
        short_val: "bcdf",
        long: &["complement", "only-delimited", "zero-terminated"],
        long_val: &[
            "bytes",
            "characters",
            "delimiter",
            "fields",
            "output-delimiter",
        ],
        ..spec("cut")
    },
    Spec {
        short: "cdsC",
        max_operands: 2,
        long: &["complement", "delete", "squeeze-repeats"],
        ..spec("tr")
    },
    Spec {
        short: "EeinvwxcFHhLqsTyIl",
        short_val: "ABCefm",
        long: GREP_LONG,
        long_val: GREP_LONG_VAL,
        long_opt: &["color"],
        ..spec("grep")
    },
    Spec {
        short: "EeinvwxcFHhLqsTyIl",
        short_val: "ABCefm",
        long: GREP_LONG,
        long_val: GREP_LONG_VAL,
        long_opt: &["color"],
        ..spec("egrep")
    },
    Spec {
        short: "EeinvwxcFHhLqsTyIl",
        short_val: "ABCefm",
        long: GREP_LONG,
        long_val: GREP_LONG_VAL,
        long_opt: &["color"],
        ..spec("fgrep")
    },
    Spec {
        short: "Lft",
        short_val: "c",
        long: &["dereference", "file-system", "terse"],
        long_val: &["format", "printf"],
        ..spec("stat")
    },
    Spec {
        short: "aHhiklPTv",
        short_val: "tx",
        long: &[
            "all",
            "human-readable",
            "si",
            "inodes",
            "local",
            "portability",
            "print-type",
            "total",
        ],
        long_val: &["type", "exclude-type", "block-size"],
        ..spec("df")
    },
    Spec {
        short: "abchHkLmsSxX",
        short_val: "dtB",
        long: &[
            "all",
            "apparent-size",
            "bytes",
            "total",
            "human-readable",
            "si",
            "summarize",
            "separate-dirs",
            "one-file-system",
            "dereference",
        ],
        long_val: &["max-depth", "threshold", "block-size", "exclude"],
        ..spec("du")
    },
    // No `-s` and `-c`: they repeat without end.
    Spec {
        short: "bhklmtvw",
        long: &[
            "bytes", "kilo", "mega", "giga", "tera", "human", "si", "lohi", "total", "wide",
            "kibi", "mebi", "gibi", "tebi",
        ],
        ..spec("free")
    },
    Spec {
        short: "ps",
        long: &["pretty", "since"],
        max_operands: 0,
        ..spec("uptime")
    },
    Spec {
        short: "gGnruzZ",
        long: &["group", "groups", "name", "real", "user", "zero", "context"],
        max_operands: 1,
        ..spec("id")
    },
    Spec {
        max_operands: 0,
        ..spec("whoami")
    },
    Spec {
        short: "asnrvmpio",
        long: &[
            "all",
            "kernel-name",
            "nodename",
            "kernel-release",
            "kernel-version",
            "machine",
            "processor",
            "hardware-platform",
            "operating-system",
        ],
        max_operands: 0,
        ..spec("uname")
    },
    // No operand (it would set the name) and no `-F`.
    Spec {
        short: "fsiIdAay",
        long: &[
            "fqdn",
            "short",
            "ip-address",
            "all-ip-addresses",
            "domain",
            "all-fqdns",
            "alias",
            "yp",
        ],
        max_operands: 0,
        ..spec("hostname")
    },
    // The only operand is a `+format`: no `-s`, no `-f`, no setting.
    Spec {
        short: "uR",
        long: &["utc", "universal", "rfc-email"],
        max_operands: 1,
        ..spec("date")
    },
    Spec {
        short: "abdDfhiJlnOPprstSzmM",
        short_val: "oIEex",
        long: &[
            "all",
            "bytes",
            "nodeps",
            "discard",
            "fs",
            "noheadings",
            "json",
            "list",
            "paths",
            "pairs",
            "raw",
            "topology",
            "ascii",
        ],
        long_val: &["output", "exclude", "include", "sort"],
        ..spec("lsblk")
    },
    Spec {
        short: "lnrPJ",
        short_val: "tosS",
        long: &["list", "noheadings", "raw", "pairs", "json", "real", "df"],
        long_val: &["types", "output", "source", "target"],
        max_operands: 2,
        ..spec("findmnt")
    },
    Spec {
        max_operands: 0,
        ..spec("pwd")
    },
    Spec {
        max_operands: 0,
        ..spec("lscpu")
    },
    Spec {
        short: "neE",
        ..spec("echo")
    },
    // `ps` is checked on its own (BSD letters), see `check_ps`.
    Spec {
        short: "AadefFHjlLmMTwXyZ",
        short_val: "oOpCgGuUst",
        long: &["forest", "headers", "no-headers", "cumulative", "info"],
        long_val: &[
            "sort", "pid", "ppid", "user", "group", "format", "cols", "width",
        ],
        max_operands: 1,
        ..spec("ps")
    },
    Spec {
        short: "aeklqrxb",
        long: &[
            "no-pager",
            "no-hostname",
            "utc",
            "reverse",
            "dmesg",
            "catalog",
            "all",
            "quiet",
            "list-boots",
            "disk-usage",
            "pager-end",
            "no-tail",
        ],
        short_val: "unpSUtgoFc",
        long_val: &[
            "unit",
            "user-unit",
            "lines",
            "priority",
            "since",
            "until",
            "identifier",
            "grep",
            "output",
            "cursor",
            "field",
            "facility",
        ],
        long_opt: &["boot"],
        inject: &["--no-pager"],
        ..spec("journalctl")
    },
    Spec {
        short: "alqt",
        short_val: "tonp",
        long: &[
            "no-pager",
            "no-legend",
            "full",
            "all",
            "failed",
            "plain",
            "system",
            "user",
            "quiet",
            "no-ask-password",
            "show-types",
            "recursive",
            "reverse",
        ],
        long_val: &["type", "state", "property", "output", "lines"],
        sub: &[
            "status",
            "is-active",
            "is-enabled",
            "is-failed",
            "is-system-running",
            "list-units",
            "list-unit-files",
            "list-timers",
            "list-sockets",
            "list-dependencies",
            "list-jobs",
            "show",
            "cat",
        ],
        inject: &["--no-pager"],
        ..spec("systemctl")
    },
    // No `-K`, `-D`, `-F`, `-N`.
    Spec {
        short: "tulnpaesomiH46rxwOAS0",
        long: &[
            "tcp",
            "udp",
            "listening",
            "numeric",
            "processes",
            "all",
            "summary",
            "extended",
            "timers",
            "memory",
            "info",
            "ipv4",
            "ipv6",
            "resolve",
            "unix",
            "no-header",
            "raw",
            "packet",
            "sctp",
            "vsock",
            "options",
            "oneline",
        ],
        ..spec("ss")
    },
];

const GIT_CONFIG: &[&str] = &[
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.pager=cat",
    "-c",
    "gpg.program=false",
    "-c",
    "gpg.ssh.program=false",
    "-c",
    "gpg.x509.program=false",
    "-c",
    "protocol.ext.allow=never",
    // A submodule has a configuration of its own, which the check of `exec.rs` does not read.
    "-c",
    "status.ignoreSubmodules=all",
    "-c",
    "diff.ignoreSubmodules=all",
    "--no-pager",
    "--no-optional-locks",
];

/// Long options of git that write a file or run a program (also their abbreviations).
const GIT_DENY: &[&str] = &[
    "output",
    "ext-diff",
    "textconv",
    "exec",
    "exec-path",
    "open-files-in-pager",
    "show-signature",
    "upload-pack",
    "receive-pack",
    "config-env",
    "git-dir",
    "work-tree",
    "namespace",
    "super-prefix",
    "html-path",
    "man-path",
    "info-path",
    "edit",
    // The `ignore` of a submodule in the repository's own `.gitmodules` beats the `-c` below
    // and then `status`, `diff` and `describe --dirty` run the submodule's filter programs
    // (its configuration is not read by `exec.rs`): Patina passes `--ignore-submodules=all`.
    "ignore-submodules",
    "dirty",
    "broken",
];

const GIT_SUB: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "branch",
    "rev-parse",
    "ls-files",
    "describe",
    "shortlog",
];

/// The command's argument vector with checked options, or why not.
fn check_command(argv: &[String]) -> Result<Vec<String>, Why> {
    let name = argv[0].as_str();
    if let Some((first, _)) = name.split_once('=') {
        if !first.is_empty()
            && first.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !first.starts_with(|c: char| c.is_ascii_digit())
        {
            return Err(Why::Assignment);
        }
    }
    if name.contains('/') {
        return Err(Why::Path(name.to_owned()));
    }
    let args = &argv[1..];
    match name {
        "find" => {
            check_find(args)?;
            return Ok(argv.to_vec());
        }
        "ip" => {
            check_ip(args)?;
            return Ok(argv.to_vec());
        }
        "git" => return check_git(args),
        "kubectl" => return check_kubectl(args),
        _ => {}
    }
    let Some(spec) = SPECS.iter().find(|s| s.name == name) else {
        return Err(Why::NotListed(name.to_owned()));
    };
    let operands = check_spec(spec, args)?;
    match name {
        "ps" => check_ps(&operands)?,
        "date" => check_date(&operands)?,
        _ => {}
    }
    let mut out = vec![name.to_owned()];
    out.extend(
        spec.inject
            .iter()
            .filter(|extra| !args.iter().any(|a| a == *extra))
            .map(|s| (*s).to_owned()),
    );
    out.extend(args.iter().cloned());
    Ok(out)
}

fn option_error(program: &str, option: &str) -> Why {
    Why::Option {
        program: program.to_owned(),
        option: option.chars().take(40).collect(),
    }
}

/// GNU-style options of `spec`: exact long names only.
fn check_spec(spec: &Spec, args: &[String]) -> Result<Vec<String>, Why> {
    let mut operands: Vec<String> = Vec::new();
    let mut first_operand = true;
    let mut i = 0;
    let mut options = true;
    while i < args.len() {
        let arg = args[i].as_str();
        i += 1;
        if options && arg == "--" {
            options = false;
            continue;
        }
        if options && arg.starts_with("--") {
            let (name, value) = match arg[2..].split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (&arg[2..], None),
            };
            if (spec.long.contains(&name) && value.is_none()) || spec.long_opt.contains(&name) {
                // A flag, or one whose value is optional and must be given with `=`.
            } else if spec.long_val.contains(&name) {
                if value.is_none() {
                    if i >= args.len() {
                        return Err(option_error(spec.name, arg));
                    }
                    i += 1;
                }
            } else {
                return Err(option_error(spec.name, arg));
            }
            continue;
        }
        if options && arg.len() > 1 && arg.starts_with('-') {
            let cluster: Vec<char> = arg[1..].chars().collect();
            for (index, flag) in cluster.iter().enumerate() {
                if spec.short.contains(*flag) {
                    continue;
                }
                if spec.short_val.contains(*flag) {
                    if index + 1 == cluster.len() {
                        if i >= args.len() {
                            return Err(option_error(spec.name, arg));
                        }
                        i += 1;
                    }
                    break;
                }
                return Err(option_error(spec.name, arg));
            }
            continue;
        }
        if first_operand && !spec.sub.is_empty() {
            if !spec.sub.contains(&arg) {
                return Err(option_error(spec.name, arg));
            }
            first_operand = false;
            continue;
        }
        first_operand = false;
        operands.push(arg.to_owned());
        if operands.len() > spec.max_operands {
            return Err(Why::Operands(spec.name.to_owned()));
        }
    }
    if !spec.sub.is_empty() && first_operand {
        // `systemctl` alone would list nothing useful and `systemctl --user` is no command.
        return Err(Why::Operands(spec.name.to_owned()));
    }
    Ok(operands)
}

/// `find` may print and test, never run or write.
fn check_find(args: &[String]) -> Result<(), Why> {
    const DENIED: &[&str] = &[
        "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf", "-fls",
        "-fdebug",
    ];
    for arg in args {
        if DENIED.contains(&arg.as_str()) {
            return Err(option_error("find", arg));
        }
    }
    Ok(())
}

/// `ip` only shows.
fn check_ip(args: &[String]) -> Result<(), Why> {
    const FLAGS: &[&str] = &[
        "-4", "-6", "-s", "-d", "-o", "-j", "-p", "-c", "-br", "-brief", "-json", "-stats",
        "-details", "-oneline", "-color", "-a", "-all", "-h", "-human",
    ];
    const OBJECTS: &[&str] = &[
        "a",
        "addr",
        "address",
        "r",
        "route",
        "l",
        "link",
        "n",
        "neigh",
        "neighbor",
        "neighbour",
        "rule",
        "maddr",
        "maddress",
    ];
    // No `s`: `ip` takes an abbreviation of the first command that fits, and `ip link s` is
    // `ip link set`.
    const SHOW: &[&str] = &["show", "list", "ls", "sh", "lst", "get"];
    let mut rest = args;
    while let Some(first) = rest.first() {
        if FLAGS.contains(&first.as_str()) {
            rest = &rest[1..];
        } else {
            break;
        }
    }
    let Some(object) = rest.first() else {
        return Err(Why::Operands("ip".to_owned()));
    };
    if !OBJECTS.contains(&object.as_str()) {
        return Err(option_error("ip", object));
    }
    match rest.get(1) {
        None => {}
        Some(action) if SHOW.contains(&action.as_str()) => {}
        Some(action) => return Err(option_error("ip", action)),
    }
    if rest.iter().skip(2).any(|word| word.starts_with('-')) {
        return Err(option_error("ip", "-"));
    }
    Ok(())
}

/// `ps` takes BSD letters as an operand: never `e` (it prints the environment).
fn check_ps(operands: &[String]) -> Result<(), Why> {
    match operands
        .iter()
        .find(|op| !op.chars().all(|c| "aAxuwfljHmTLrhZ".contains(c)))
    {
        Some(bad) => Err(option_error("ps", bad)),
        None => Ok(()),
    }
}

/// `date` only shows: its one operand is a `+format`.
fn check_date(operands: &[String]) -> Result<(), Why> {
    match operands.iter().find(|op| !op.starts_with('+')) {
        Some(bad) => Err(option_error("date", bad)),
        None => Ok(()),
    }
}

/// `git` reads the repository: a few subcommands, global options fixed by Patina, no option
/// that writes a file or runs a program, and the programs a repository may configure
/// switched off.
fn check_git(args: &[String]) -> Result<Vec<String>, Why> {
    let mut rest = args;
    let mut directory: Option<&String> = None;
    loop {
        match rest.first().map(String::as_str) {
            Some("--no-pager" | "--no-optional-locks") => rest = &rest[1..],
            Some("-C") if rest.len() > 1 => {
                directory = rest.get(1);
                rest = &rest[2..];
            }
            _ => break,
        }
    }
    let Some(sub) = rest.first() else {
        return Err(Why::Operands("git".to_owned()));
    };
    if !GIT_SUB.contains(&sub.as_str()) {
        return Err(option_error("git", sub));
    }
    let mut flags_ok = true;
    let mut operands = 0;
    let mut listing = false;
    let mut writes_branch = false;
    for (at, arg) in rest[1..].iter().enumerate() {
        if arg == "--" {
            // What follows are operands (`git branch -- name` makes a branch), no options.
            operands += rest.len() - 2 - at;
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or("");
            // An abbreviation of a denied option is that option for git.
            if name.is_empty() || GIT_DENY.iter().any(|denied| denied.starts_with(name)) {
                flags_ok = false;
            }
            if matches!(
                name,
                "list" | "show-current" | "contains" | "merged" | "no-merged"
            ) {
                listing = true;
            }
            if sub == "branch"
                && !matches!(
                    name,
                    "list"
                        | "all"
                        | "remotes"
                        | "verbose"
                        | "show-current"
                        | "contains"
                        | "merged"
                        | "no-merged"
                        | "sort"
                        | "format"
                        | "no-color"
                        | "color"
                        | "abbrev"
                        | "points-at"
                        | "ignore-case"
                )
            {
                writes_branch = true;
            }
        } else if arg.starts_with('-') && arg.len() > 1 {
            if sub == "branch" {
                if arg == "-l" {
                    listing = true;
                } else if !arg[1..].chars().all(|c| "arvi".contains(c)) {
                    writes_branch = true;
                }
            }
            // `-O<file>` and `-c`-like clusters hold no option that writes.
        } else {
            operands += 1;
        }
    }
    if !flags_ok || writes_branch || (sub == "branch" && operands > 0 && !listing) {
        return Err(option_error("git", sub));
    }
    let mut out = vec!["git".to_owned()];
    out.extend(GIT_CONFIG.iter().map(|s| (*s).to_owned()));
    if let Some(directory) = directory {
        out.push("-C".to_owned());
        out.push(directory.clone());
    }
    out.push(sub.clone());
    if matches!(sub.as_str(), "diff" | "log" | "show") {
        out.push("--no-ext-diff".to_owned());
        out.push("--no-textconv".to_owned());
    }
    if matches!(sub.as_str(), "status" | "diff" | "log" | "show") {
        out.push("--ignore-submodules=all".to_owned());
    }
    out.extend(rest[1..].iter().cloned());
    Ok(out)
}

/// `kubectl` reads: a few subcommands, no secrets, no watching.
fn check_kubectl(args: &[String]) -> Result<Vec<String>, Why> {
    const SPEC: Spec = Spec {
        short: "A",
        short_val: "nolc",
        long: &[
            "all-namespaces",
            "show-labels",
            "no-headers",
            "all-containers",
            "previous",
            "timestamps",
            "ignore-not-found",
            "show-kind",
            "client",
        ],
        long_val: &[
            "namespace",
            "output",
            "selector",
            "container",
            "tail",
            "since",
            "since-time",
            "field-selector",
            "sort-by",
            "limit-bytes",
            "chunk-size",
        ],
        sub: &[
            "get",
            "describe",
            "logs",
            "top",
            "version",
            "api-resources",
            "api-versions",
            "events",
        ],
        ..spec("kubectl")
    };
    check_spec(&SPEC, args)?;
    if args.iter().any(|arg| arg.to_lowercase().contains("secret")) {
        return Err(option_error("kubectl", "secret"));
    }
    let mut out = vec!["kubectl".to_owned()];
    out.extend(args.iter().cloned());
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// The plan

/// The plan of a line that only reads.
pub fn plan(line: &str) -> Result<Plan, Why> {
    let mut parts = Vec::new();
    for (link, stages) in words(line)? {
        let mut checked = Vec::new();
        for argv in stages {
            let argv = check_command(&argv)?;
            for word in &argv[1..] {
                if names_device(word) {
                    return Err(Why::Device);
                }
            }
            checked.push(argv);
        }
        parts.push((link, checked));
    }
    Ok(Plan { parts })
}

#[cfg(any(test, fuzzing))]
pub mod reference;
#[cfg(test)]
mod tests;
