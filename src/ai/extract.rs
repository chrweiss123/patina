// SPDX-License-Identifier: GPL-3.0-or-later
//! The commands in an AI answer: the shell code blocks of its Markdown, each offered with a button
//! that puts it into the input line (never with Enter).
//!
//! A fenced code block (```` ``` ```` or `~~~`) without a language or with a shell one (`sh`,
//! `bash`, `zsh`, `console` …) is a command; other languages (Python, JSON, YAML …) are not. In a
//! `console` block only the lines after a `$ ` or `# ` prompt are commands, one each (the rest is
//! output). An unclosed block at the end is no command.
//!
//! Limits, because the text comes from a server: at most [`MAX_REPLY`] bytes are read, at most
//! [`MAX_COMMANDS`] commands of at most [`MAX_COMMAND_BYTES`] bytes and [`MAX_COMMAND_LINES`]
//! lines each are kept. Control characters (but line breaks and tabs) and invisible or reordering
//! characters are removed from a one-line command; a command of several lines that has any of
//! them is refused whole (removing them could change what the lines do together).
//!
//! Plain Rust (compiled in the fuzz crate too, target `ai_reply`).

/// The most of an answer read.
pub const MAX_REPLY: usize = 256 << 10;
/// The most commands kept from one answer.
pub const MAX_COMMANDS: usize = 16;
/// The longest command, in bytes.
pub const MAX_COMMAND_BYTES: usize = 4096;
/// The most lines of one command.
pub const MAX_COMMAND_LINES: usize = 20;

/// The info strings of code blocks that hold shell commands.
const SHELLS: [&str; 10] = [
    "",
    "sh",
    "bash",
    "shell",
    "zsh",
    "fish",
    "ksh",
    "console",
    "shell-session",
    "terminal",
];
/// The info strings whose lines start with a prompt.
const SESSIONS: [&str; 3] = ["console", "shell-session", "terminal"];

/// The commands of an answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extracted {
    pub commands: Vec<String>,
    /// Code blocks that looked like commands but were refused (too long, too many lines,
    /// hidden characters in several lines) or were over [`MAX_COMMANDS`].
    pub refused: usize,
}

/// A character that must never reach a shell unseen: control characters (C0 but line break and
/// tab, DEL, C1) and invisible or reordering ones.
fn dangerous(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t') || crate::cleantext::is_invisible_format(c)
}

/// One command from the lines of a block; `Err(())`: refused.
fn clean(lines: &[&str]) -> Result<Option<String>, ()> {
    let mut lines: Vec<&str> = lines.iter().map(|line| line.trim_end()).collect();
    while lines.first().is_some_and(|line| line.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return Ok(None);
    }
    if lines.len() > MAX_COMMAND_LINES {
        return Err(());
    }
    let text = if lines.len() == 1 {
        let kept: String = lines[0].chars().filter(|&c| !dangerous(c)).collect();
        kept.trim().to_owned()
    } else {
        if lines.iter().any(|line| line.chars().any(dangerous)) {
            return Err(());
        }
        // The first line's indentation would make the command start with a blank (which also
        // keeps it out of a shell's history with `ignorespace`).
        lines.join("\n").trim_start().to_owned()
    };
    if text.len() > MAX_COMMAND_BYTES {
        return Err(());
    }
    Ok((!text.is_empty()).then_some(text))
}

/// The fence of a line that opens or closes a block: its character and length, and the rest.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let trimmed = line.trim_start();
    // At most three spaces of indentation, as in Markdown.
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let c = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let count = trimmed.chars().take_while(|&x| x == c).count();
    (count >= 3).then(|| (c, count, &trimmed[count..]))
}

/// The commands in `reply` (see the module docs).
pub fn commands(reply: &str) -> Extracted {
    let reply = crate::cleantext::cut_bytes(reply, MAX_REPLY);
    let mut out = Extracted::default();
    let mut open: Option<(char, usize, String)> = None;
    let mut body: Vec<&str> = Vec::new();
    for line in reply.lines() {
        match &open {
            None => {
                if let Some((c, count, info)) = fence(line) {
                    // A backtick fence's info string has no backtick.
                    if c == '`' && info.contains('`') {
                        continue;
                    }
                    let language = info
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .trim_start_matches('{')
                        .trim_end_matches('}')
                        .trim_start_matches('.')
                        .to_ascii_lowercase();
                    open = Some((c, count, language));
                    body.clear();
                }
            }
            Some((c, count, language)) => {
                let closes = fence(line)
                    .is_some_and(|(x, n, rest)| x == *c && n >= *count && rest.trim().is_empty());
                if !closes {
                    body.push(line);
                    continue;
                }
                if SHELLS.contains(&language.as_str()) {
                    let session = SESSIONS.contains(&language.as_str());
                    take_block(&body, session, &mut out);
                }
                open = None;
            }
        }
    }
    out
}

/// Adds the commands of one closed block.
fn take_block(body: &[&str], session: bool, out: &mut Extracted) {
    let mut found: Vec<Result<Option<String>, ()>> = Vec::new();
    if session {
        for line in body {
            let line = line.trim_start();
            if let Some(command) = line.strip_prefix("$ ").or_else(|| line.strip_prefix("# ")) {
                found.push(clean(&[command]));
            }
        }
    } else {
        found.push(clean(body));
    }
    for command in found {
        match command {
            Ok(Some(command)) => {
                if out.commands.contains(&command) {
                    continue;
                }
                if out.commands.len() < MAX_COMMANDS {
                    out.commands.push(command);
                } else {
                    out.refused += 1;
                }
            }
            Ok(None) => {}
            Err(()) => out.refused += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(reply: &str) -> Vec<String> {
        commands(reply).commands
    }

    #[test]
    fn shell_blocks_are_commands_other_languages_are_not() {
        let reply = "Try this:\n\n```bash\nls -la /var/log\n```\n\nor in Python:\n\
                     ```python\nprint(1)\n```\n~~~\ndf -h\n~~~\n```sh title=\"x\"\nfree -m\n```\n";
        assert_eq!(found(reply), ["ls -la /var/log", "df -h", "free -m"]);
        // A console session: the prompted lines, one command each.
        let session = "```console\n$ uname -a\nLinux box 6.1\n# systemctl status sshd\n```";
        assert_eq!(found(session), ["uname -a", "systemctl status sshd"]);
        // Several lines stay one command.
        let multi = "```\nfor f in *.log; do\n  gzip \"$f\"\ndone\n```";
        assert_eq!(found(multi), ["for f in *.log; do\n  gzip \"$f\"\ndone"]);
        // It never starts with a blank (an indented first line).
        assert_eq!(
            found("```bash\n  ls /tmp\n# id\nout\n```"),
            ["ls /tmp\n# id\nout"]
        );
        // An unclosed block (still streaming, or cut) and inline code are no commands.
        assert!(found("Run `rm -rf /` now\n```bash\nreboot\n").is_empty());
        // A longer closing fence closes; a shorter one is part of the block.
        assert_eq!(found("````\nls\n```\npwd\n````"), ["ls\n```\npwd"]);
        // Duplicates once; CRLF line ends.
        assert_eq!(found("```\nls\n```\r\n```sh\r\nls\r\n```\r\n"), ["ls"]);
    }

    #[test]
    fn hidden_and_control_characters_never_reach_the_input() {
        // One line: removed.
        assert_eq!(
            found("```\nrm\u{1b}[2K -i x\u{200b}\u{202e}\r\n```"),
            ["rm[2K -i x"]
        );
        // Several lines with one of them: refused whole.
        let refused = commands("```\necho a\necho \u{1b}]52;c;x\u{7}\n```");
        assert!(refused.commands.is_empty());
        assert_eq!(refused.refused, 1);
        // A lone carriage return in a line is Enter for a shell: refused in several lines.
        assert_eq!(commands("```\necho a\recho b\nls\n```").refused, 1);
    }

    #[test]
    fn the_limits_hold() {
        let long = format!("```\necho {}\n```", "x".repeat(MAX_COMMAND_BYTES));
        assert_eq!(commands(&long).refused, 1);
        let tall = format!("```\n{}```", "ls\n".repeat(MAX_COMMAND_LINES + 1));
        assert_eq!(commands(&tall).refused, 1);
        let many: String = (0..MAX_COMMANDS + 3)
            .map(|n| format!("```\necho {n}\n```\n"))
            .collect();
        let extracted = commands(&many);
        assert_eq!(extracted.commands.len(), MAX_COMMANDS);
        assert_eq!(extracted.refused, 3);
        // Past MAX_REPLY nothing is read.
        let late = format!("{}\n```\nls\n```", "a".repeat(MAX_REPLY));
        assert!(found(&late).is_empty());
    }
}
