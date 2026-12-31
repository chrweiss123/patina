// SPDX-License-Identifier: GPL-3.0-or-later
//! An independent reference of what makes a command line dangerous, read straight from the
//! text and not through the parser: no read command may hold one (the unit tests and the fuzz
//! target `classify` use it as the judge).

/// An independent reference of constructs that make a line dangerous, read straight from the
/// text (not through the parser): no read command may contain one.
pub fn dangerous_reference(line: &str) -> Option<&'static str> {
    let mut quote: Option<char> = None;
    let mut word_start = true;
    let chars: Vec<char> = line.chars().collect();
    let mut masked = String::new();
    for (i, &c) in chars.iter().enumerate() {
        masked.push(if quote.is_some() || c == '\'' || c == '"' {
            'x'
        } else {
            c
        });
        if c.is_control() || crate::cleantext::is_hidden(c) || (c.is_whitespace() && c != ' ') {
            return Some("control or invisible character");
        }
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else if c == '\\' || c == '!' {
                    return Some("escape inside single quotes");
                }
                word_start = false;
                continue;
            }
            Some(_) => {
                if c == '"' {
                    quote = None;
                } else if matches!(c, '$' | '`' | '\\' | '!') {
                    return Some("expansion inside double quotes");
                }
                word_start = false;
                continue;
            }
            None => {}
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '>' | '<' => return Some("redirection"),
            '`' | '$' => return Some("substitution or variable"),
            '\\' | '!' => return Some("escape or history"),
            '(' | ')' | '{' | '}' => return Some("group"),
            '*' | '?' | '[' | ']' => return Some("glob"),
            '&' if chars.get(i + 1) != Some(&'&') && (i == 0 || chars[i - 1] != '&') => {
                return Some("background")
            }
            '#' if word_start => return Some("comment"),
            '~' if word_start => return Some("tilde"),
            _ => {}
        }
        word_start = c == ' ' || matches!(c, '|' | ';' | '&');
    }
    let lowered = line.to_lowercase();
    for needle in [
        ".ssh",
        ".gnupg",
        ".kdbx",
        "id_rsa",
        "id_ed25519",
        "/etc/shadow",
        "/proc/self/environ",
    ] {
        for (at, _) in lowered.match_indices(needle) {
            let after = lowered[at + needle.len()..].chars().next();
            let before = lowered[..at].chars().next_back();
            if after.is_none_or(|c| "/ '\"|;&".contains(c))
                && before.is_none_or(|c| "/ '\"|;&".contains(c))
            {
                return Some("credential");
            }
        }
    }
    if quote.is_some() {
        return Some("unclosed quote");
    }
    // Programs at the start of a command, and options that run or write.
    for segment in masked.split(|c: char| "|;&".contains(c)) {
        let first = segment
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(|c| c == '\'' || c == '"');
        if matches!(
            first,
            "sudo"
                | "su"
                | "doas"
                | "xargs"
                | "tee"
                | "dd"
                | "sh"
                | "bash"
                | "zsh"
                | "fish"
                | "eval"
                | "exec"
                | "rm"
                | "mv"
                | "cp"
                | "chmod"
                | "chown"
                | "kill"
                | "sed"
                | "awk"
                | "env"
                | "nohup"
                | "time"
                | "command"
                | "python3"
                | "perl"
                | "ssh"
        ) {
            return Some("dangerous program");
        }
    }
    // `find` runs or deletes with these; for any other program they are plain words.
    for segment in masked.split(|c: char| "|;&".contains(c)) {
        let mut words = segment.split_whitespace();
        if words
            .next()
            .map(|w| w.trim_matches(|c| c == '\'' || c == '"'))
            == Some("find")
            && words.any(|word| {
                matches!(
                    word,
                    "-exec" | "-execdir" | "-ok" | "-okdir" | "-delete" | "-fprint"
                )
            })
        {
            return Some("dangerous option");
        }
    }
    None
}
