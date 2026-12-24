// SPDX-License-Identifier: GPL-3.0-or-later
//! Comparing the outputs of a broadcast input-line command: what each pane printed (captured
//! by `capture.rs`) is cut down to the command's output, normalised and grouped, so panes
//! whose output differs stand out. Pure functions only: the application collects, this module
//! decides. Nothing here writes to a pane, starts a process or looks anything up.
//!
//! - [`extract`]: the output between the echo of the command and the next prompt. With
//!   Patina's shell integration the OSC 133 marks say exactly where it is (from `C` to the
//!   next `D` or `A`); otherwise the echo line is dropped (if found among the first three
//!   lines) and the unfinished last line, the new prompt, is never part of the text.
//! - [`normalise`]: what naturally differs between hosts becomes a placeholder (`‹host›`,
//!   `‹ip›`, `‹date›`, `‹time›`, `‹pid›`, `‹n›`): the pane's own host names and addresses,
//!   dates, times and process ids always, other addresses and numbers on request. No regular
//!   expressions: a small scanner, and running it twice changes nothing.
//! - [`evaluate`]: two panes share a group when their outputs are equal after normalising
//!   with their own names replaced, or equal after normalising without that step (so the same
//!   output stays one group even when it names some of the hosts); cut outputs are compared
//!   only with cut ones, on the lines they all have. The largest group is the reference.
//!   Panes that did not answer properly go to special groups that are never the reference.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;

use crate::i18n::{fill, tr};
use crate::recorder::{Stripper, ALT_SCREEN_MARKER};
use crate::session::PaneId;

/// Most lines of a pane's text that are compared.
pub const MAX_LINES: usize = 2000;
/// Longest line compared, in characters.
pub const MAX_LINE_CHARS: usize = 4096;
/// Lines of a group's excerpt.
pub const EXCERPT_LINES: usize = 12;
/// Longest excerpt line, in characters.
pub const EXCERPT_CHARS: usize = 160;

const OSC_C: &[u8] = b"\x1b]133;C";
const OSC_D: &[u8] = b"\x1b]133;D";
const OSC_A: &[u8] = b"\x1b]133;A";

const OPEN: char = '\u{2039}';
const CLOSE: char = '\u{203a}';
const HOST: &str = "\u{2039}host\u{203a}";
const IP: &str = "\u{2039}ip\u{203a}";
const DATE: &str = "\u{2039}date\u{203a}";
const TIME: &str = "\u{2039}time\u{203a}";
const PID: &str = "\u{2039}pid\u{203a}";
const NUMBER: &str = "\u{2039}n\u{203a}";

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// The comparison's switches (in the result card; memory only).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Options {
    /// Every number becomes `‹n›`.
    pub numbers: bool,
    /// Every IPv4 and IPv6 address becomes `‹ip›`.
    pub ips: bool,
}

/// A pane's own names and addresses, which become `‹host›` and `‹ip›` in its output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Own {
    /// Lowercase, at least two characters, longest first.
    names: Vec<Vec<char>>,
    /// Lowercase address literals.
    ips: Vec<Vec<char>>,
}

impl Own {
    /// From the pane's host candidates (`host`, `user@host`, an address): the full names,
    /// their first labels, the `user@host` forms; address literals go to the addresses.
    pub fn new<'a>(candidates: impl IntoIterator<Item = &'a str>) -> Self {
        let mut names: Vec<String> = Vec::new();
        let mut ips: Vec<String> = Vec::new();
        for raw in candidates {
            let lower = raw.trim().to_lowercase();
            if lower.is_empty() || lower.chars().any(|c| c.is_whitespace() || c.is_control()) {
                continue;
            }
            let host = match lower.rsplit_once('@') {
                Some((_, host)) => {
                    names.push(lower.clone());
                    host
                }
                None => lower.as_str(),
            };
            let host = host
                .strip_prefix('[')
                .and_then(|inner| inner.strip_suffix(']'))
                .unwrap_or(host);
            let host = host.strip_suffix('.').unwrap_or(host);
            if host.parse::<IpAddr>().is_ok() {
                ips.push(host.to_owned());
                continue;
            }
            names.push(host.to_owned());
            if let Some((first, _)) = host.split_once('.') {
                names.push(first.to_owned());
            }
        }
        names.retain(|name| name.chars().count() >= 2);
        names.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()).then(a.cmp(b)));
        names.dedup();
        ips.sort();
        ips.dedup();
        Self {
            names: names.iter().map(|name| name.chars().collect()).collect(),
            ips: ips.iter().map(|ip| ip.chars().collect()).collect(),
        }
    }

    /// The names, longest first (for tests).
    #[cfg(test)]
    pub fn names(&self) -> Vec<String> {
        self.names
            .iter()
            .map(|name| name.iter().collect())
            .collect()
    }
}

/// What [`extract`] found in a pane's bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extracted {
    /// The command's output, line by line, plain text.
    pub text: String,
    /// A prompt came after it (or the shell integration marked its end).
    pub prompt_seen: bool,
    /// A full-screen program took over the screen (the text is what came before).
    pub full_screen: bool,
    /// Lines of the output, also those beyond `MAX_LINES`.
    pub lines: usize,
    /// Lines beyond `MAX_LINES` or characters beyond `MAX_LINE_CHARS` were left out.
    pub cut: bool,
}

/// The output of `command` in `raw` (see the module comment). `prompt_row` is the text of
/// the row above the cursor when the command was sent (the first line of a two-line prompt).
pub fn extract(raw: &[u8], command: &str, prompt_row: Option<&str>) -> Extracted {
    let marked = marked_output(raw);
    let mut stripper = Stripper::new(false);
    let mut out = String::new();
    let prompt_seen = match marked {
        Some((body, ended)) => {
            stripper.feed(body, &mut out);
            // The end is marked: the last line belongs to the output even without its end.
            if ended {
                stripper.finish(&mut out);
            }
            ended
        }
        None => {
            stripper.feed(raw, &mut out);
            !stripper.pending_is_blank() || has_end_mark(raw)
        }
    };
    let (out, full_screen) = match out.find(ALT_SCREEN_MARKER) {
        Some(at) => (&out[..at], true),
        None => (out.as_str(), false),
    };
    // Each line with whether characters were cut off its end.
    let mut rest = out.lines();
    let mut lines: Vec<(String, bool)> =
        rest.by_ref().take(MAX_LINES + 3).map(clean_line).collect();
    // The lines beyond those are only counted, up to the last one with text.
    let mut beyond = 0;
    for (index, line) in rest.enumerate() {
        if !clean_line(line).0.is_empty() {
            beyond = index + 1;
        }
    }
    if marked.is_none() {
        let command = command.trim();
        if !command.is_empty() {
            // The line as it came too: a long echo is cut in `lines`.
            let echo = out
                .lines()
                .zip(&lines)
                .take(3)
                .position(|(raw, (line, _))| {
                    line.trim_end().ends_with(command) || raw.trim_end().ends_with(command)
                });
            if let Some(echo) = echo {
                lines.drain(..=echo);
            }
        }
        let row = prompt_row.map(str::trim_end).unwrap_or_default();
        if !row.is_empty()
            && beyond == 0
            && lines.last().is_some_and(|(last, _)| {
                last.trim_end() == row
                    && crate::userhost::parse_prompt(&last.chars().collect::<Vec<_>>()).is_some()
            })
        {
            lines.pop();
        }
    }
    while beyond == 0 && lines.last().is_some_and(|(line, _)| line.is_empty()) {
        lines.pop();
    }
    let total = lines.len() + beyond;
    lines.truncate(MAX_LINES);
    let cut = total > MAX_LINES || lines.iter().any(|(_, cut)| *cut);
    Extracted {
        text: lines
            .into_iter()
            .map(|(line, _)| line)
            .collect::<Vec<_>>()
            .join("\n"),
        prompt_seen,
        full_screen,
        lines: total,
        cut,
    }
}

/// With shell integration marks: the bytes from after `OSC 133 ; C` to the next `D` or `A`
/// mark, and whether that end came.
fn marked_output(raw: &[u8]) -> Option<(&[u8], bool)> {
    let at = memchr::memmem::find(raw, OSC_C)?;
    let rest = &raw[at + OSC_C.len()..];
    let start = match (
        memchr::memchr(0x07, rest),
        memchr::memmem::find(rest, b"\x1b\\"),
    ) {
        (Some(bel), Some(st)) if st < bel => st + 2,
        (Some(bel), _) => bel + 1,
        (None, Some(st)) => st + 2,
        (None, None) => return Some((&[], false)),
    };
    let body = &rest[start..];
    let end = [OSC_D, OSC_A]
        .iter()
        .filter_map(|mark| memchr::memmem::find(body, mark))
        .min();
    Some(match end {
        Some(end) => (&body[..end], true),
        None => (body, false),
    })
}

fn has_end_mark(bytes: &[u8]) -> bool {
    memchr::memmem::find(bytes, OSC_D).is_some() || memchr::memmem::find(bytes, OSC_A).is_some()
}

/// Whether the end of a pane's output shows a prompt (or anything else waiting at the end
/// of an unfinished line), or the shell integration marked the command's end.
pub fn prompt_seen(tail: &[u8]) -> bool {
    if has_end_mark(tail) {
        return true;
    }
    let mut stripper = Stripper::new(false);
    stripper.feed(tail, &mut String::new());
    !stripper.pending_is_blank()
}

/// A line as it is compared and shown: hidden and reordering characters removed, tabs as
/// blanks to the next column of eight, no blanks at the end, at most `MAX_LINE_CHARS`; and
/// whether text beyond that was left out.
fn clean_line(line: &str) -> (String, bool) {
    let mut out = String::with_capacity(line.len().min(4 * MAX_LINE_CHARS));
    let mut column = 0;
    for c in line.chars() {
        if crate::cleantext::is_hidden(c) && c != '\t' {
            continue;
        }
        if column >= MAX_LINE_CHARS {
            if !c.is_whitespace() {
                out.truncate(out.trim_end().len());
                return (out, true);
            }
            continue;
        }
        if c == '\t' {
            let next = (column / 8 + 1) * 8;
            while column < next {
                out.push(' ');
                column += 1;
            }
        } else {
            out.push(c);
            column += 1;
        }
    }
    out.truncate(out.trim_end().len());
    (out, false)
}

// ---------------------------------------------------------------------------
// Normalisation
// ---------------------------------------------------------------------------

/// The text with what naturally differs between hosts replaced (see the module comment).
/// The number of lines stays the same.
pub fn normalise(text: &str, own: &Own, options: Options) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        // Blanks first, so a rule never sees a run of them that a second pass would not.
        let mut blanks_collapsed = String::with_capacity(line.len());
        collapse_blanks(&line.chars().collect::<Vec<_>>(), &mut blanks_collapsed);
        let chars: Vec<char> = blanks_collapsed.chars().collect();
        let named = replace_own(&chars, own);
        let scanned = scan(&named, options);
        collapse_blanks(&scanned, &mut out);
    }
    out
}

/// The end of a placeholder starting at `at` (`‹` + lowercase letters + `›`): placeholders
/// are copied as they are, so normalising twice changes nothing.
fn placeholder_end(line: &[char], at: usize) -> Option<usize> {
    if line.get(at) != Some(&OPEN) {
        return None;
    }
    let inner = line[at + 1..]
        .iter()
        .take(7)
        .take_while(|c| c.is_ascii_lowercase())
        .count();
    (inner > 0 && line.get(at + 1 + inner) == Some(&CLOSE)).then_some(at + inner + 2)
}

/// The characters of host and user names, for the boundaries of a name. A placeholder
/// counts as a word.
fn is_name_char(c: char) -> bool {
    is_word(c) || c == '_' || c == '-'
}

/// A letter or digit, or the end of a placeholder: what a token must not follow. The rules
/// look at what came out so far (not at what was there before a placeholder replaced it),
/// so normalising twice decides the same.
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == OPEN || c == CLOSE
}

/// Whether `word` (lowercase) is at `at`, ignoring case.
fn word_at(line: &[char], at: usize, word: &[char]) -> bool {
    line.len() >= at + word.len()
        && line[at..at + word.len()]
            .iter()
            .zip(word)
            .all(|(c, w)| c.to_ascii_lowercase() == *w)
}

fn push_str(out: &mut Vec<char>, text: &str) {
    out.extend(text.chars());
}

/// Step 1: the pane's own names (at name boundaries) and addresses (whole tokens).
fn replace_own(line: &[char], own: &Own) -> Vec<char> {
    let mut out = Vec::with_capacity(line.len());
    let mut i = 0;
    while i < line.len() {
        if let Some(end) = placeholder_end(line, i) {
            out.extend_from_slice(&line[i..end]);
            i = end;
            continue;
        }
        let prev = out.last().copied();
        if !prev.is_some_and(is_name_char) {
            let name = own.names.iter().find(|name| {
                word_at(line, i, name)
                    && !line.get(i + name.len()).is_some_and(|c| is_name_char(*c))
            });
            if let Some(name) = name {
                push_str(&mut out, HOST);
                i += name.len();
                continue;
            }
        }
        if !prev.is_some_and(|p| is_word(p) || p == '.' || p == ':') {
            let ip = own
                .ips
                .iter()
                .find(|ip| word_at(line, i, ip) && token_ends(line, i + ip.len()));
            if let Some(ip) = ip {
                push_str(&mut out, IP);
                i += ip.len();
                continue;
            }
        }
        out.push(line[i]);
        i += 1;
    }
    out
}

/// Whether an address ends at `at`: no letter or digit follows, nor a `.` or `:` that
/// continues it.
fn token_ends(line: &[char], at: usize) -> bool {
    match line.get(at) {
        None => true,
        Some(c) if is_word(*c) => false,
        Some('.' | ':') => !line.get(at + 1).is_some_and(|c| is_word(*c)),
        Some(_) => true,
    }
}

fn digit(line: &[char], at: usize) -> bool {
    line.get(at).is_some_and(char::is_ascii_digit)
}

/// The number of digits at `at` (at most `max`, then no further digit may follow).
fn digits(line: &[char], at: usize, min: usize, max: usize) -> Option<usize> {
    let count = line[at.min(line.len())..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    (min..=max).contains(&count).then_some(count)
}

/// Step 2: dates, times, process ids, and with the options addresses and numbers.
fn scan(line: &[char], options: Options) -> Vec<char> {
    let mut out = Vec::with_capacity(line.len());
    let mut i = 0;
    while i < line.len() {
        if let Some(end) = placeholder_end(line, i) {
            out.extend_from_slice(&line[i..end]);
            i = end;
            continue;
        }
        let c = line[i];
        let prev = out.last().copied();
        let after_digit = prev.is_some_and(|p| p.is_ascii_digit());
        if c.is_ascii_digit() && !after_digit {
            if let Some(len) = iso_date(line, i) {
                push_str(&mut out, DATE);
                i += len;
                continue;
            }
        }
        if c.is_ascii_alphabetic() && !prev.is_some_and(is_word) {
            if let Some(len) = weekday_date(line, i).or_else(|| month_date(line, i)) {
                push_str(&mut out, DATE);
                i += len;
                continue;
            }
            if let Some((keep, len)) = pid_word(line, i) {
                out.extend_from_slice(&line[i..i + keep]);
                push_str(&mut out, PID);
                i += len;
                continue;
            }
        }
        if c == '[' && prev.is_some_and(is_name_char) {
            if let Some(len) =
                digits(line, i + 1, 1, 10).filter(|n| line.get(i + 1 + n) == Some(&']'))
            {
                push_str(&mut out, "[");
                push_str(&mut out, PID);
                push_str(&mut out, "]");
                i += len + 2;
                continue;
            }
        }
        if options.ips
            && (c.is_ascii_hexdigit() || c == ':')
            && !prev.is_some_and(|p| is_word(p) || p == '.' || p == ':')
        {
            if let Some(len) = ipv4(line, i).or_else(|| ipv6(line, i)) {
                push_str(&mut out, IP);
                i += len;
                continue;
            }
        }
        if c.is_ascii_digit() && !after_digit && prev != Some(':') && prev != Some('.') {
            if let Some(len) = time(line, i) {
                push_str(&mut out, TIME);
                i += len + year_after_time(line, i + len);
                continue;
            }
        }
        if options.numbers && c.is_ascii_digit() && !prev.is_some_and(|p| is_word(p) || p == '_') {
            let mut len = digits(line, i, 1, usize::MAX).unwrap_or(1);
            if line.get(i + len) == Some(&'.') && digit(line, i + len + 1) {
                len += 1 + digits(line, i + len + 1, 1, usize::MAX).unwrap_or(0);
            }
            push_str(&mut out, NUMBER);
            i += len;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// `2026-12-23`, with a time after `T` or a blank taken in: its length.
fn iso_date(line: &[char], at: usize) -> Option<usize> {
    digits(line, at, 4, 4)?;
    let shape = [(4, '-'), (7, '-')];
    if !shape
        .iter()
        .all(|(offset, c)| line.get(at + offset) == Some(c))
    {
        return None;
    }
    digits(line, at + 5, 2, 2)?;
    digits(line, at + 8, 2, 2)?;
    let len = 10;
    if matches!(line.get(at + len), Some('T' | ' ')) {
        if let Some(time) = time(line, at + len + 1) {
            return Some(len + 1 + time);
        }
    }
    Some(len)
}

/// `19:49`, `19:49:00`, `3:05`, `19:49:00.123`, with `Z` or `+01:00` / `-0500` after it.
fn time(line: &[char], at: usize) -> Option<usize> {
    let mut len = digits(line, at, 1, 2)?;
    let mut parts = 0;
    while line.get(at + len) == Some(&':') && parts < 2 {
        len += 1 + digits(line, at + len + 1, 2, 2)?;
        parts += 1;
    }
    if parts == 0 {
        return None;
    }
    if line.get(at + len) == Some(&'.') && digit(line, at + len + 1) {
        len += 1 + digits(line, at + len + 1, 1, 9)?;
    }
    if matches!(line.get(at + len), Some(':')) || digit(line, at + len) {
        return None;
    }
    match line.get(at + len) {
        Some('Z') if !line.get(at + len + 1).is_some_and(|c| is_word(*c)) => {
            len += 1;
        }
        Some('+' | '-') => {
            let zone = at + len + 1;
            let zone_len = if digits(line, zone, 2, 2).is_some() && line.get(zone + 2) == Some(&':')
            {
                digits(line, zone + 3, 2, 2).map(|_| 5)
            } else {
                digits(line, zone, 4, 4)
            };
            if let Some(zone_len) = zone_len {
                len += 1 + zone_len;
            }
        }
        _ => {}
    }
    Some(len)
}

/// After a time: ` UTC 2026` or ` 2026` (the end of `date` output), as its length.
fn year_after_time(line: &[char], at: usize) -> usize {
    let mut i = at;
    if line.get(i) != Some(&' ') {
        return 0;
    }
    i += 1;
    let zone = line[i.min(line.len())..]
        .iter()
        .take_while(|c| c.is_ascii_uppercase())
        .count();
    if (2..=5).contains(&zone) && line.get(i + zone) == Some(&' ') {
        i += zone + 1;
    }
    match digits(line, i, 4, 4) {
        Some(_) => i + 4 - at,
        None => 0,
    }
}

/// `Dec 23` (a month, blanks, a day): its length.
fn month_date(line: &[char], at: usize) -> Option<usize> {
    let word: String = line.get(at..at + 3)?.iter().collect();
    if !MONTHS.contains(&word.as_str()) || line.get(at + 3).is_some_and(|c| c.is_alphabetic()) {
        return None;
    }
    let blanks = line[at + 3..].iter().take_while(|c| **c == ' ').count();
    if blanks == 0 {
        return None;
    }
    let day = digits(line, at + 3 + blanks, 1, 2)?;
    Some(3 + blanks + day)
}

/// `Wed Dec 23` (a weekday before a month and a day): its length.
fn weekday_date(line: &[char], at: usize) -> Option<usize> {
    let word: String = line.get(at..at + 3)?.iter().collect();
    if !WEEKDAYS.contains(&word.as_str()) || line.get(at + 3).is_some_and(|c| c.is_alphabetic()) {
        return None;
    }
    let blanks = line[at + 3..].iter().take_while(|c| **c == ' ').count();
    if blanks == 0 {
        return None;
    }
    month_date(line, at + 3 + blanks).map(|len| 3 + blanks + len)
}

/// `pid=42`, `PID: 7`, `pid 9`: the length to keep (the word and its separator) and the
/// whole length.
fn pid_word(line: &[char], at: usize) -> Option<(usize, usize)> {
    if !word_at(line, at, &['p', 'i', 'd']) || line.get(at + 3).is_some_and(|c| c.is_alphanumeric())
    {
        return None;
    }
    let mut keep = 3;
    match line.get(at + keep) {
        Some('=') => keep += 1,
        Some(':') => {
            keep += 1;
            if line.get(at + keep) == Some(&' ') {
                keep += 1;
            }
        }
        Some(' ') => keep += 1,
        _ => return None,
    }
    let number = digits(line, at + keep, 1, 10)?;
    Some((keep, keep + number))
}

/// A dotted IPv4 address (each part at most 255) that is not part of a longer dotted number.
fn ipv4(line: &[char], at: usize) -> Option<usize> {
    let mut len = 0;
    for part in 0..4 {
        if part > 0 {
            if line.get(at + len) != Some(&'.') {
                return None;
            }
            len += 1;
        }
        let count = digits(line, at + len, 1, 3)?;
        let value: u32 = line[at + len..at + len + count]
            .iter()
            .collect::<String>()
            .parse()
            .ok()?;
        if value > 255 {
            return None;
        }
        len += count;
    }
    let continues = line.get(at + len) == Some(&'.') && digit(line, at + len + 1);
    (!continues && !line.get(at + len).is_some_and(|c| is_word(*c))).then_some(len)
}

/// An IPv6 address: hexadecimal digits and at least two colons that make a valid address.
fn ipv6(line: &[char], at: usize) -> Option<usize> {
    let run = line[at..]
        .iter()
        .take_while(|c| c.is_ascii_hexdigit() || **c == ':')
        .count();
    if line.get(at + run).is_some_and(|c| is_word(*c)) {
        return None;
    }
    let mut len = run;
    // A colon right after the address (`fe80::1: up`) is not part of it.
    if len > 0 && line[at + len - 1] == ':' && (len < 2 || line[at + len - 2] != ':') {
        len -= 1;
    }
    let token: String = line[at..at + len].iter().collect();
    let valid = token.matches(':').count() >= 2
        && token.chars().any(|c| c.is_ascii_hexdigit())
        && token.parse::<Ipv6Addr>().is_ok();
    valid.then_some(len)
}

/// Step 3: runs of blanks become one, none at either end.
fn collapse_blanks(line: &[char], out: &mut String) {
    let start = out.len();
    let mut blank = false;
    for &c in line {
        if c == ' ' || c == '\t' {
            blank = out.len() > start;
        } else {
            if blank {
                out.push(' ');
                blank = false;
            }
            out.push(c);
        }
    }
}

// ---------------------------------------------------------------------------
// Grouping
// ---------------------------------------------------------------------------

/// How a pane's capture ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Quiet after a prompt.
    Done,
    /// The time ran out; whether a prompt was seen at the end.
    Timeout { prompt_seen: bool },
    /// The pane's program ended.
    Ended,
    /// The pane was closed.
    Closed,
}

/// Panes that did not answer properly; never the reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Special {
    /// Still running when the time ran out.
    Running,
    /// The pane ended or was closed.
    NoAnswer,
    /// A full-screen program had the screen.
    FullScreen,
}

/// A pane of the run, with what its capture collected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub pane: PaneId,
    pub label: String,
    pub own: Own,
    pub end: End,
    pub bytes: Vec<u8>,
    pub truncated: bool,
    /// A full-screen program had the screen when the command was sent.
    pub full_screen: bool,
    /// The row above the cursor when the command was sent.
    pub prompt_row: Option<String>,
}

/// A pane's output, extracted (kept for grouping again with other options).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub pane: PaneId,
    pub label: String,
    pub own: Own,
    pub text: Arc<str>,
    /// Lines of the output, also those not compared.
    pub lines: usize,
    /// The capture or the comparison's limits cut the output.
    pub truncated: bool,
    pub special: Option<Special>,
}

/// A pane as a group lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub pane: PaneId,
    pub label: String,
}

/// Panes with the same output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// `A`, `B`, …, `Z`, `AA`, …; `A` is the reference.
    pub letter: String,
    pub members: Vec<Member>,
    /// The first lines of the first member's output (not normalised).
    pub excerpt: Vec<String>,
    /// Lines of the first member's output, also those not compared.
    pub lines: usize,
    /// The first line (from 1) where it differs from the reference; `None` for the reference.
    pub first_diff: Option<usize>,
    /// The members' outputs were cut (at the capture's or the comparison's limit): they are
    /// compared on the lines all cut outputs of the run have.
    pub truncated: bool,
}

/// The result of a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub run: u64,
    pub command: String,
    /// When the command was sent: seconds since 1970, UTC.
    pub at_unix: u64,
    pub options: Options,
    /// Every pane, in the order of the targets.
    pub panes: Vec<Prepared>,
    /// Largest first (ties: the earliest pane); `groups[0]` is the reference.
    pub groups: Vec<Group>,
    /// The panes that did not answer properly, by kind, in a fixed order.
    pub special: Vec<(Special, Vec<Member>)>,
}

impl Outcome {
    /// The group of a pane (`None`: a special one, or not in the run).
    pub fn group_of(&self, pane: PaneId) -> Option<&Group> {
        self.groups
            .iter()
            .find(|group| group.members.iter().any(|member| member.pane == pane))
    }

    /// The special group of a pane.
    pub fn special_of(&self, pane: PaneId) -> Option<Special> {
        self.special
            .iter()
            .find(|(_, members)| members.iter().any(|member| member.pane == pane))
            .map(|(special, _)| *special)
    }

    /// How many panes took part.
    pub fn pane_count(&self) -> usize {
        self.panes.len()
    }

    /// The same panes grouped with other options.
    pub fn regrouped(&self, options: Options) -> Self {
        let (groups, special) = group(&self.panes, options);
        Self {
            options,
            groups,
            special,
            ..self.clone()
        }
    }
}

/// The panes outside the reference group that can still take input, for "Select only
/// outliers": the members of every other group plus the panes still running or showing a
/// full-screen program, never those that ended or were closed. In target order, each once.
pub fn outliers(outcome: &Outcome) -> Vec<PaneId> {
    let panes_of = |members: &[Member]| members.iter().map(|member| member.pane).collect();
    let reference: HashSet<PaneId> = outcome
        .groups
        .first()
        .map(|group| panes_of(&group.members))
        .unwrap_or_default();
    let mut others: HashSet<PaneId> = HashSet::new();
    let mut gone: HashSet<PaneId> = HashSet::new();
    for group in outcome.groups.iter().skip(1) {
        others.extend(group.members.iter().map(|member| member.pane));
    }
    for (kind, members) in &outcome.special {
        let set = if *kind == Special::NoAnswer {
            &mut gone
        } else {
            &mut others
        };
        set.extend(members.iter().map(|member| member.pane));
    }
    let mut seen = HashSet::new();
    outcome
        .panes
        .iter()
        .map(|pane| pane.pane)
        .filter(|id| {
            others.contains(id) && !reference.contains(id) && !gone.contains(id) && seen.insert(*id)
        })
        .collect()
}

/// `A` … `Z`, `AA`, `AB`, … for the group at `index`.
pub fn letter(index: usize) -> String {
    let mut n = index + 1;
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(char::from(b'A' + (n % 26) as u8));
        n /= 26;
    }
    out.iter().rev().collect()
}

/// A pane's capture as it is compared.
pub fn prepare(input: Input, command: &str) -> Prepared {
    let extracted = extract(&input.bytes, command, input.prompt_row.as_deref());
    let special = match input.end {
        End::Ended | End::Closed => Some(Special::NoAnswer),
        _ if input.full_screen || extracted.full_screen => Some(Special::FullScreen),
        End::Timeout { prompt_seen: false } => Some(Special::Running),
        _ => None,
    };
    Prepared {
        pane: input.pane,
        label: input.label,
        own: input.own,
        text: Arc::from(extracted.text),
        lines: extracted.lines,
        truncated: input.truncated || extracted.cut,
        special,
    }
}

/// Groups equal normalised outputs (see [`Outcome::groups`]). Two panes belong together when
/// their outputs are equal with their own names replaced, or without that (the same bytes
/// stay together even when they name one of the hosts, as a shared `/etc/hosts` does). Cut
/// outputs are compared only with cut ones, on the lines every cut output with text has.
pub fn group(panes: &[Prepared], options: Options) -> (Vec<Group>, Vec<(Special, Vec<Member>)>) {
    let mut special: Vec<(Special, Vec<Member>)> = Vec::new();
    // The panes that answered, by position, with their keys: own names replaced, and not.
    let mut answered: Vec<usize> = Vec::new();
    let mut keys: Vec<[String; 2]> = Vec::new();
    for (position, pane) in panes.iter().enumerate() {
        if let Some(kind) = pane.special {
            let member = Member {
                pane: pane.pane,
                label: pane.label.clone(),
            };
            match special.iter_mut().find(|(known, _)| *known == kind) {
                Some((_, list)) => list.push(member),
                None => special.push((kind, vec![member])),
            }
            continue;
        }
        answered.push(position);
        keys.push([
            normalise(&pane.text, &pane.own, options),
            normalise(&pane.text, &Own::default(), options),
        ]);
    }
    special.sort_by_key(|(kind, _)| *kind);
    let cut = |at: usize| panes[answered[at]].truncated;
    let shortest = (0..answered.len())
        .filter(|at| cut(*at))
        .map(|at| line_count(&keys[at][0]))
        .filter(|count| *count > 0)
        .min();
    if let Some(shortest) = shortest {
        for at in (0..answered.len()).filter(|at| cut(*at)) {
            for key in &mut keys[at] {
                let keep = first_lines(key, shortest).len();
                key.truncate(keep);
            }
        }
    }
    // Union-find over both keys; a set's root is its earliest pane.
    let mut parent: Vec<usize> = (0..answered.len()).collect();
    fn root(parent: &mut [usize], mut at: usize) -> usize {
        while parent[at] != at {
            parent[at] = parent[parent[at]];
            at = parent[at];
        }
        at
    }
    for which in 0..2 {
        let mut first: HashMap<(bool, &str), usize> = HashMap::new();
        for (at, key) in keys.iter().enumerate() {
            match first.entry((cut(at), key[which].as_str())) {
                std::collections::hash_map::Entry::Occupied(known) => {
                    let (a, b) = (root(&mut parent, *known.get()), root(&mut parent, at));
                    parent[a.max(b)] = a.min(b);
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(at);
                }
            }
        }
    }
    // The sets in the order of their first pane: `members` holds indices into `answered`.
    let mut members: Vec<Vec<usize>> = Vec::new();
    let mut set_of: HashMap<usize, usize> = HashMap::new();
    for at in 0..answered.len() {
        let top = root(&mut parent, at);
        let set = *set_of.entry(top).or_insert_with(|| {
            members.push(Vec::new());
            members.len() - 1
        });
        members[set].push(at);
    }
    // Largest first; ties keep the order of their first pane.
    let mut order: Vec<usize> = (0..members.len()).collect();
    order.sort_by(|a, b| {
        members[*b]
            .len()
            .cmp(&members[*a].len())
            .then(members[*a][0].cmp(&members[*b][0]))
    });
    let reference = order.first().map(|first| &keys[members[*first][0]]);
    let groups = order
        .iter()
        .enumerate()
        .map(|(rank, &set)| {
            let first = &panes[answered[members[set][0]]];
            Group {
                letter: letter(rank),
                members: members[set]
                    .iter()
                    .map(|&at| Member {
                        pane: panes[answered[at]].pane,
                        label: panes[answered[at]].label.clone(),
                    })
                    .collect(),
                excerpt: first
                    .text
                    .split('\n')
                    .take(if first.text.is_empty() {
                        0
                    } else {
                        EXCERPT_LINES
                    })
                    .map(excerpt_line)
                    .collect(),
                lines: first.lines,
                first_diff: reference
                    .filter(|_| rank > 0)
                    .map(|reference| first_difference(reference, &keys[members[set][0]])),
                truncated: members[set].iter().any(|&at| cut(at)),
            }
        })
        .collect();
    (groups, special)
}

/// The number of lines of a text (none for an empty one).
fn line_count(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.split('\n').count()
    }
}

/// The first `count` lines of a text.
fn first_lines(text: &str, count: usize) -> &str {
    match text.match_indices('\n').nth(count.saturating_sub(1)) {
        Some((at, _)) if count > 0 => &text[..at],
        _ if count == 0 => "",
        _ => text,
    }
}

fn excerpt_line(line: &str) -> String {
    let mut shown: String = line.chars().take(EXCERPT_CHARS).collect();
    if line.chars().count() > EXCERPT_CHARS {
        shown.push('…');
    }
    shown
}

/// The first line (from 1) where a text differs from the reference, both as keys with own
/// names replaced and not: the first line that differs in both, else the first that differs
/// with own names replaced, else the line after the shorter one.
fn first_difference(reference: &[String; 2], keys: &[String; 2]) -> usize {
    fn split(key: &str) -> Vec<&str> {
        key.split('\n').collect()
    }
    let (own_ref, raw_ref) = (split(&reference[0]), split(&reference[1]));
    let (own, raw) = (split(&keys[0]), split(&keys[1]));
    let common = own_ref.len().min(own.len());
    let both = (0..common).find(|&at| own_ref[at] != own[at] && raw_ref[at] != raw[at]);
    let named = (0..common).find(|&at| own_ref[at] != own[at]);
    both.or(named).unwrap_or(common) + 1
}

// ---------------------------------------------------------------------------
// Headings and the report
// ---------------------------------------------------------------------------

/// "1 pane" / "{count} panes".
pub fn panes_text(count: usize) -> String {
    if count == 1 {
        tr("1 pane").to_owned()
    } else {
        fill(tr("{count} panes"), &[("count", &count.to_string())])
    }
}

/// The heading of a group: "A · 3 panes · Reference" / "B · 1 pane · differs from line 2 on".
pub fn group_heading(group: &Group) -> String {
    let what = match group.first_diff {
        None => tr("Reference").to_owned(),
        Some(line) => fill(
            tr("differs from line {line} on"),
            &[("line", &line.to_string())],
        ),
    };
    format!(
        "{} · {} · {what}",
        group.letter,
        panes_text(group.members.len())
    )
}

/// The heading of a special group.
pub fn special_heading(kind: Special) -> &'static str {
    match kind {
        Special::Running => tr("Still running"),
        Special::NoAnswer => tr("No answer"),
        Special::FullScreen => tr("Full-screen program"),
    }
}

/// `2026-12-23 19:49:00 UTC` (the report's time never depends on the time zone).
pub fn utc_time(unix: u64) -> String {
    let (year, month, day, hour, minute, second) = crate::clock::civil(unix);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

/// A label as the report shows it: one line, without hidden or reordering characters.
fn plain(label: &str) -> String {
    crate::cleantext::one_line(label)
}

fn hosts_line(members: &[Member]) -> String {
    members
        .iter()
        .map(|member| plain(&member.label))
        .collect::<Vec<_>>()
        .join(", ")
}

/// "… 3 more lines" after an excerpt that does not show all of the output.
fn more_lines(group: &Group) -> Option<String> {
    (group.lines > group.excerpt.len()).then(|| {
        let more = group.lines - group.excerpt.len();
        let template = if more == 1 {
            tr("… 1 more line")
        } else {
            tr("… {count} more lines")
        };
        fill(template, &[("count", &more.to_string())])
    })
}

/// The label of a `"Label: {value}"` template (the part before the value), for Markdown.
fn label_of(template: &str, value: &str) -> String {
    template
        .split(value)
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_owned()
}

/// The result as plain text (headings in the UI language). `hosts_only` leaves out the
/// output excerpts.
pub fn report_text(outcome: &Outcome, hosts_only: bool) -> String {
    let mut out = String::new();
    out.push_str(tr("Broadcast result"));
    out.push('\n');
    out.push_str(&fill(
        tr("Command: {command}"),
        &[("command", &plain(&outcome.command))],
    ));
    out.push('\n');
    out.push_str(&fill(
        tr("Time: {time}"),
        &[("time", &utc_time(outcome.at_unix))],
    ));
    out.push('\n');
    out.push_str(&counts(outcome, false));
    out.push('\n');
    for group in &outcome.groups {
        out.push('\n');
        out.push_str(&group_heading(group));
        out.push('\n');
        out.push_str(&fill(
            tr("Hosts: {hosts}"),
            &[("hosts", &hosts_line(&group.members))],
        ));
        out.push('\n');
        if hosts_only {
            continue;
        }
        if group.excerpt.is_empty() {
            out += "    ";
            out.push_str(tr("No output"));
            out.push('\n');
        }
        for line in &group.excerpt {
            out += "    ";
            out.push_str(line);
            out.push('\n');
        }
        if let Some(more) = more_lines(group) {
            out += "    ";
            out.push_str(&more);
            out.push('\n');
        }
        if group.truncated {
            out += "    ";
            out.push_str(tr("Output cut: only its start is compared"));
            out.push('\n');
        }
    }
    if !outcome.special.is_empty() {
        out.push('\n');
    }
    for (kind, members) in &outcome.special {
        out.push_str(&format!(
            "{}: {}\n",
            special_heading(*kind),
            hosts_line(members)
        ));
    }
    out
}

/// "Panes: 9 · Groups: 3", the labels in bold for Markdown.
fn counts(outcome: &Outcome, markdown: bool) -> String {
    let part = |template: &str, value: usize| {
        let value = value.to_string();
        if markdown {
            format!("**{}** {value}", label_of(template, "{"))
        } else {
            fill(template, &[("panes", &value), ("groups", &value)])
        }
    };
    format!(
        "{} · {}",
        part(tr("Panes: {panes}"), outcome.pane_count()),
        part(tr("Groups: {groups}"), outcome.groups.len())
    )
}

/// Markdown's special characters in a label get a backslash.
pub fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '|' | '#'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A Markdown line that starts with an (escaped) label: a marker at its start would make it
/// a list item (`- `, `+ `, `1. `, `1) `), a rule or heading underline (`---`, `===`) or a
/// code fence (`~~~`), so that gets a backslash too and the label stays text.
fn escape_line_start(line: &str) -> String {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) && line[digits..].starts_with(['.', ')']) {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    if line.starts_with(['-', '+', '=', '~']) {
        return format!("\\{line}");
    }
    line.to_owned()
}

/// Inline code that no backtick in `text` can end early: the fence is one backtick longer
/// than the longest run inside.
fn inline_code(text: &str) -> String {
    let (mut longest, mut run) = (0, 0);
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    if text.starts_with('`') || text.ends_with('`') {
        format!("{fence} {text} {fence}")
    } else {
        format!("{fence}{text}{fence}")
    }
}

/// The result as Markdown (headings in the UI language). `hosts_only` leaves out the output
/// excerpts.
pub fn report_markdown(outcome: &Outcome, hosts_only: bool) -> String {
    let mut out = String::new();
    out += "## ";
    out.push_str(tr("Broadcast result"));
    out += "\n\n";
    let command_label = label_of(tr("Command: {command}"), "{command}");
    let command = crate::cleantext::one_line(&outcome.command);
    if outcome.command.trim_end().contains(['\n', '\r']) {
        out.push_str(&format!("- **{command_label}**\n\n"));
        let lines: Vec<String> = outcome
            .command
            .lines()
            .map(|line| {
                line.chars()
                    .map(|c| if c == '\t' { ' ' } else { c })
                    .filter(|c| !crate::cleantext::is_hidden(*c))
                    .collect()
            })
            .collect();
        let block = crate::copyfmt::markdown_block(&lines.join("\n"), "");
        for line in block.lines() {
            out += "  ";
            out.push_str(line);
            out.push('\n');
        }
        out.push('\n');
    } else {
        out.push_str(&format!(
            "- **{command_label}** {}\n",
            inline_code(&command)
        ));
    }
    out.push_str(&format!(
        "- **{}** {}\n",
        label_of(tr("Time: {time}"), "{time}"),
        utc_time(outcome.at_unix)
    ));
    out.push_str(&format!("- {}\n", counts(outcome, true)));
    for group in &outcome.groups {
        out.push_str(&format!("\n### {}\n", group_heading(group)));
        let hosts: Vec<String> = group
            .members
            .iter()
            .map(|member| escape_markdown(&plain(&member.label)))
            .collect();
        out.push_str(&escape_line_start(&hosts.join(", ")));
        out.push('\n');
        if hosts_only {
            continue;
        }
        out.push('\n');
        if group.excerpt.is_empty() {
            out.push_str(&format!("_{}_\n", escape_markdown(tr("No output"))));
        } else {
            out.push_str(&crate::copyfmt::markdown_block(
                &group.excerpt.join("\n"),
                "text",
            ));
            out.push('\n');
        }
        let notes: Vec<String> = more_lines(group)
            .into_iter()
            .chain(
                group
                    .truncated
                    .then(|| tr("Output cut: only its start is compared").to_owned()),
            )
            .map(|note| escape_markdown(&note))
            .collect();
        if !notes.is_empty() {
            out.push('\n');
            out.push_str(&notes.join(" · "));
            out.push('\n');
        }
    }
    if !outcome.special.is_empty() {
        out.push('\n');
    }
    for (kind, members) in &outcome.special {
        let hosts: Vec<String> = members
            .iter()
            .map(|member| escape_markdown(&plain(&member.label)))
            .collect();
        out.push_str(&format!(
            "- **{}:** {}\n",
            special_heading(*kind),
            hosts.join(", ")
        ));
    }
    out
}

/// Extracts and groups the panes of a run (the work of the background task).
pub fn evaluate(
    run: u64,
    command: &str,
    at_unix: u64,
    inputs: Vec<Input>,
    options: Options,
) -> Outcome {
    let panes: Vec<Prepared> = inputs
        .into_iter()
        .map(|input| prepare(input, command))
        .collect();
    let (groups, special) = group(&panes, options);
    Outcome {
        run,
        command: command.to_owned(),
        at_unix,
        options,
        panes,
        groups,
        special,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(candidates: &[&str]) -> Own {
        Own::new(candidates.iter().copied())
    }

    fn norm(text: &str) -> String {
        normalise(text, &Own::default(), Options::default())
    }

    fn norm_with(text: &str, options: Options) -> String {
        normalise(text, &Own::default(), options)
    }

    // ---- extract ----

    #[test]
    fn the_echo_and_the_new_prompt_are_not_output() {
        let raw = b"uptime\r\n 19:49:00 up 3 days\r\n$ ";
        let found = extract(raw, "uptime", None);
        assert_eq!(found.text, " 19:49:00 up 3 days".trim_end());
        assert!(found.prompt_seen);
        assert!(!found.full_screen);
        // Still running: no prompt yet.
        let found = extract(b"sleep 3; echo x\r\n", "sleep 3; echo x", None);
        assert_eq!(found.text, "");
        assert!(!found.prompt_seen);
        // The echo redrawn after a carriage return, with the prompt in front.
        let raw = b"\r$ uptime\r\nload 0.1\r\n$ ";
        assert_eq!(extract(raw, "uptime", None).text, "load 0.1");
        // Colours are stripped, tabs become blanks.
        let raw = b"ls\r\n\x1b[01;34mbin\x1b[0m\tetc\r\n$ ";
        assert_eq!(extract(raw, "ls", None).text, "bin     etc");
    }

    #[test]
    fn without_an_echo_nothing_is_dropped() {
        let raw = b"first\r\nsecond\r\nthird\r\nfourth\r\n$ ";
        assert_eq!(
            extract(raw, "cat x", None).text,
            "first\nsecond\nthird\nfourth"
        );
        // The echo is looked for in the first three lines only.
        let raw = b"a\r\nb\r\nc\r\nls\r\nd\r\n$ ";
        assert_eq!(extract(raw, "ls", None).text, "a\nb\nc\nls\nd");
    }

    #[test]
    fn a_two_line_prompt_is_left_out() {
        let raw = b"df\r\n/dev/sda1 50%\r\nalice@web01:~$\r\n> ";
        let found = extract(raw, "df", Some("alice@web01:~$"));
        assert_eq!(found.text, "/dev/sda1 50%");
        // A last line that only looks like the old row stays when it is no prompt.
        let raw = b"echo done\r\ndone\r\n$ ";
        assert_eq!(extract(raw, "echo done", Some("done")).text, "done");
    }

    #[test]
    fn shell_integration_marks_say_where_the_output_is() {
        let raw = b"uptime\r\n\x1b]133;C\x07up 3 days\r\nusers 2\x1b]133;D;0\x07\x1b]133;A\x07$ ";
        let found = extract(raw, "uptime", None);
        assert_eq!(found.text, "up 3 days\nusers 2");
        assert!(found.prompt_seen);
        // With ST as terminator, and still running.
        let raw = b"x\r\n\x1b]133;C\x1b\\line\r\n";
        let found = extract(raw, "x", None);
        assert_eq!(found.text, "line");
        assert!(!found.prompt_seen);
    }

    #[test]
    fn a_full_screen_program_is_noticed() {
        let raw = b"top\r\nbefore\r\n\x1b[?1049h\x1b[Hlots of screen";
        let found = extract(raw, "top", None);
        assert!(found.full_screen);
        assert_eq!(found.text, "before");
    }

    #[test]
    fn hidden_characters_never_reach_the_text() {
        let raw = b"cat x\r\nsafe\xe2\x80\xae evil\xe2\x80\x8b\r\n$ ";
        assert_eq!(extract(raw, "cat x", None).text, "safe evil");
    }

    #[test]
    fn a_prompt_at_the_end_of_the_tail() {
        assert!(!prompt_seen(b""));
        assert!(!prompt_seen(b"uptime\r\n"));
        assert!(prompt_seen(b"out\r\n$ "));
        assert!(!prompt_seen(b"working 50%\r"));
        assert!(prompt_seen(b"\x1b]133;D;0\x07"));
        assert!(prompt_seen(b"\x1b]133;A\x07"));
    }

    // ---- normalise ----

    #[test]
    fn own_names_become_host_only_at_name_boundaries() {
        let mine = own(&["alice@web01.example.com", "web01"]);
        assert_eq!(
            mine.names(),
            ["alice@web01.example.com", "web01.example.com", "web01"]
        );
        let options = Options::default();
        assert_eq!(
            normalise("Welcome to web01.example.com", &mine, options),
            "Welcome to ‹host›"
        );
        assert_eq!(normalise("WEB01 up", &mine, options), "‹host› up");
        assert_eq!(
            normalise("web010 web01-x", &mine, options),
            "web010 web01-x"
        );
        assert_eq!(
            normalise("alice@web01.example.com:~", &mine, options),
            "‹host›:~"
        );
        let short = own(&["web01"]);
        assert_eq!(
            normalise("web01.example.com", &short, options),
            "‹host›.example.com"
        );
        // Own addresses as whole tokens only.
        let ip = own(&["10.0.0.1"]);
        assert_eq!(normalise("inet 10.0.0.1/24", &ip, options), "inet ‹ip›/24");
        assert_eq!(normalise("10.0.0.12", &ip, options), "10.0.0.12");
        // A name that is a placeholder's word never touches the placeholder.
        let host = own(&["host"]);
        assert_eq!(normalise("host ‹host›", &host, options), "‹host› ‹host›");
        // Too short to be safe: one character.
        assert!(own(&["a"]).names().is_empty());
    }

    #[test]
    fn dates_and_times_always_become_placeholders() {
        assert_eq!(norm("at 2026-12-23T19:49:00Z ok"), "at ‹date› ok");
        assert_eq!(norm("2026-12-23 19:49:00.123+01:00"), "‹date›");
        assert_eq!(
            norm("Dec 23 19:49:00 web01 sshd"),
            "‹date› ‹time› web01 sshd"
        );
        assert_eq!(norm("Wed Dec 23 19:49:00 UTC 2026"), "‹date› ‹time›");
        assert_eq!(norm("Wed Dec 23 19:49:00 2026"), "‹date› ‹time›");
        assert_eq!(
            norm(" 19:49:00 up 3:05, 2 users"),
            "‹time› up ‹time›, 2 users"
        );
        assert_eq!(norm("Dec  3 build"), "‹date› build");
        // Not times: MAC addresses, ratios of long numbers, version numbers.
        assert_eq!(norm("00:11:22:33:44:55"), "00:11:22:33:44:55");
        assert_eq!(norm("123:45 1.2.3"), "123:45 1.2.3");
        assert_eq!(norm("Decimal 23"), "Decimal 23");
    }

    #[test]
    fn process_ids_always_become_placeholders() {
        assert_eq!(norm("sshd[1234]: Accepted"), "sshd[‹pid›]: Accepted");
        assert_eq!(
            norm("pid=42 PID: 7 pid 9"),
            "pid=‹pid› PID: ‹pid› pid ‹pid›"
        );
        assert_eq!(norm("PID TTY"), "PID TTY");
        assert_eq!(norm("rapid 5 [12]"), "rapid 5 [12]");
    }

    #[test]
    fn addresses_and_numbers_only_with_their_option() {
        let text = "from 192.168.1.20 and fe80::1 port 22, 0.5 load";
        assert_eq!(norm(text), text);
        let ips = Options {
            ips: true,
            ..Options::default()
        };
        assert_eq!(norm_with(text, ips), "from ‹ip› and ‹ip› port 22, 0.5 load");
        assert_eq!(norm_with("2001:db8::1: up", ips), "‹ip›: up");
        assert_eq!(norm_with("1.2.3.4.5 300.1.1.1", ips), "1.2.3.4.5 300.1.1.1");
        assert_eq!(norm_with("std::vector", ips), "std::vector");
        let numbers = Options {
            numbers: true,
            ..Options::default()
        };
        assert_eq!(
            norm_with(text, numbers),
            "from ‹n›.‹n› and fe80::‹n› port ‹n›, ‹n› load"
        );
        assert_eq!(norm_with("sda1 -5 x_2", numbers), "sda1 -‹n› x_2");
    }

    #[test]
    fn blanks_collapse_and_normalising_twice_changes_nothing() {
        assert_eq!(norm("  a \t  b   "), "a b");
        assert_eq!(norm("one\n\ntwo"), "one\n\ntwo", "lines stay");
        let mine = own(&["web01", "10.1.1.1"]);
        let all = Options {
            numbers: true,
            ips: true,
        };
        for text in [
            "web01 2026-12-23T19:49:00Z sshd[12]: from 10.1.1.1 port 22",
            "Wed Dec 23 19:49:00 UTC 2026 pid=4 ::1 3.14",
            "‹weird› ‹ ›‹host› text",
            // Found by the fuzz target `compare_output`: a rule must not see the end of a
            // token another rule replaced as a letter or digit the second time only.
            "2026-12-23 19:49:00.1234Dec 23 19:56+01:00",
            "pid  42 and PID:  7",
            "web01ab2026-12-23 x",
            "b8::42ine/6 and fe80::1x",
        ] {
            for options in [Options::default(), all] {
                let once = normalise(text, &mine, options);
                assert_eq!(normalise(&once, &mine, options), once, "{text}");
            }
        }
        // A month right after a replaced time is no date; double blanks are no obstacle.
        assert_eq!(
            norm("2026-12-23 19:49:00.1234Dec 23 19:56+01:00"),
            "‹date›Dec 23 ‹time›"
        );
        assert_eq!(norm("pid  42"), "pid ‹pid›");
        // An own address that a placeholder follows stays (as before the placeholder).
        let hex = own(&["::a"]);
        let once = normalise("::a2026-12-23", &hex, Options::default());
        assert_eq!(once, "::a‹date›");
        assert_eq!(normalise(&once, &hex, Options::default()), once);
    }

    // ---- group ----

    fn input(pane: PaneId, host: &str, text: &str, end: End) -> Input {
        Input {
            pane,
            label: host.to_owned(),
            own: own(&[host]),
            end,
            bytes: format!("cmd\r\n{text}\r\n$ ").into_bytes(),
            truncated: false,
            full_screen: false,
            prompt_row: None,
        }
    }

    #[test]
    fn the_largest_group_is_the_reference() {
        let inputs = vec![
            input(1, "web01", "version 1.2\nweb01 ok", End::Done),
            input(2, "web02", "version 1.3\nweb02 ok", End::Done),
            input(3, "web03", "version 1.3\nweb03 ok", End::Done),
            input(4, "web04", "version 1.3\nextra", End::Done),
        ];
        let outcome = evaluate(9, "cmd", 100, inputs, Options::default());
        assert_eq!(outcome.groups.len(), 3);
        let reference = &outcome.groups[0];
        assert_eq!(reference.letter, "A");
        assert_eq!(
            reference.members.iter().map(|m| m.pane).collect::<Vec<_>>(),
            [2, 3]
        );
        assert_eq!(reference.first_diff, None);
        assert_eq!(reference.excerpt, ["version 1.3", "web02 ok"]);
        assert_eq!(reference.lines, 2);
        // Ties: the earlier pane first.
        assert_eq!(outcome.groups[1].members[0].pane, 1);
        assert_eq!(outcome.groups[1].letter, "B");
        assert_eq!(outcome.groups[1].first_diff, Some(1));
        assert_eq!(outcome.groups[2].first_diff, Some(2));
        assert_eq!(outcome.group_of(4).unwrap().letter, "C");
        assert!(outcome.special.is_empty());
        // With numbers ignored, 1.2 and 1.3 are the same.
        let regrouped = outcome.regrouped(Options {
            numbers: true,
            ..Options::default()
        });
        assert_eq!(regrouped.groups.len(), 2);
        assert_eq!(regrouped.groups[0].members.len(), 3);
        assert_eq!(regrouped.run, 9);
    }

    #[test]
    fn panes_without_a_proper_answer_are_never_the_reference() {
        let mut full = input(5, "web05", "x", End::Done);
        full.full_screen = true;
        let inputs = vec![
            input(1, "web01", "same", End::Done),
            input(2, "web02", "", End::Timeout { prompt_seen: false }),
            input(3, "web03", "", End::Ended),
            input(4, "web04", "", End::Closed),
            full,
            input(6, "web06", "late", End::Timeout { prompt_seen: true }),
        ];
        let outcome = evaluate(1, "cmd", 0, inputs, Options::default());
        assert_eq!(outcome.groups.len(), 2);
        assert_eq!(outcome.groups[0].members[0].pane, 1);
        assert_eq!(
            outcome.special,
            [
                (
                    Special::Running,
                    vec![Member {
                        pane: 2,
                        label: "web02".into()
                    }]
                ),
                (
                    Special::NoAnswer,
                    vec![
                        Member {
                            pane: 3,
                            label: "web03".into()
                        },
                        Member {
                            pane: 4,
                            label: "web04".into()
                        }
                    ]
                ),
                (
                    Special::FullScreen,
                    vec![Member {
                        pane: 5,
                        label: "web05".into()
                    }]
                ),
            ]
        );
        assert_eq!(outcome.special_of(4), Some(Special::NoAnswer));
        assert_eq!(outcome.special_of(1), None);
        assert_eq!(outcome.pane_count(), 6);
        // Only special panes: no groups at all.
        let outcome = evaluate(
            2,
            "cmd",
            0,
            vec![input(1, "a1", "", End::Closed)],
            Options::default(),
        );
        assert!(outcome.groups.is_empty());
    }

    #[test]
    fn outliers_are_the_panes_outside_the_reference_that_can_still_take_input() {
        let mut full = input(7, "web07", "x", End::Done);
        full.full_screen = true;
        let inputs = vec![
            input(1, "web01", "one", End::Done),
            input(2, "web02", "same", End::Done),
            input(3, "web03", "", End::Timeout { prompt_seen: false }),
            input(4, "web04", "same", End::Done),
            input(5, "web05", "", End::Closed),
            input(6, "web06", "two", End::Done),
            full,
            input(8, "web08", "same", End::Done),
            input(9, "web09", "one", End::Done),
            input(10, "web10", "", End::Ended),
        ];
        let outcome = evaluate(1, "cmd", 0, inputs, Options::default());
        assert_eq!(outcome.groups.len(), 3);
        // Group A = 2, 4, 8; B = 1, 9; C = 6; running 3, full screen 7; 5 and 10 gone.
        assert_eq!(outliers(&outcome), [1, 3, 6, 7, 9]);
        // All alike: no outliers.
        let alike = evaluate(
            2,
            "cmd",
            0,
            vec![input(1, "a", "x", End::Done), input(2, "b", "x", End::Done)],
            Options::default(),
        );
        assert!(outliers(&alike).is_empty());
        // Without any group the panes still running are the outliers, never the closed ones.
        let specials = evaluate(
            3,
            "cmd",
            0,
            vec![
                input(1, "a", "", End::Closed),
                input(2, "b", "", End::Timeout { prompt_seen: false }),
            ],
            Options::default(),
        );
        assert!(specials.groups.is_empty());
        assert_eq!(outliers(&specials), [2]);
    }

    #[test]
    fn own_host_names_make_outputs_equal() {
        let inputs = vec![
            input(1, "web01", "Welcome to web01", End::Done),
            input(2, "web02", "Welcome to web02", End::Done),
        ];
        let outcome = evaluate(1, "cmd", 0, inputs, Options::default());
        assert_eq!(outcome.groups.len(), 1);
        assert_eq!(outcome.groups[0].excerpt, ["Welcome to web01"]);
    }

    #[test]
    fn letters_go_on_after_z() {
        assert_eq!(letter(0), "A");
        assert_eq!(letter(25), "Z");
        assert_eq!(letter(26), "AA");
        assert_eq!(letter(27), "AB");
        assert_eq!(letter(26 * 27), "AAA");
    }

    #[test]
    fn excerpts_and_differences_are_bounded() {
        let long = "x".repeat(500);
        let text = (0..30)
            .map(|n| format!("{n} {long}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut cut = input(1, "a1", &text, End::Done);
        cut.truncated = true;
        let outcome = evaluate(1, "cmd", 0, vec![cut], Options::default());
        let group = &outcome.groups[0];
        assert_eq!(group.excerpt.len(), EXCERPT_LINES);
        assert_eq!(group.excerpt[0].chars().count(), EXCERPT_CHARS + 1);
        assert_eq!(group.lines, 30);
        assert!(group.truncated);
        let keys = |text: &str| [text.to_owned(), text.to_owned()];
        assert_eq!(first_difference(&keys("a\nb"), &keys("a\nb\nc")), 3);
        assert_eq!(first_difference(&keys("a\nb\nc"), &keys("a\nb")), 3);
        assert_eq!(first_difference(&keys("a"), &keys("b")), 1);
        // A line equal without own names replaced is no difference yet.
        let reference = ["x ‹host›\ny".to_owned(), "x web01\ny".to_owned()];
        let other = ["x web01\nz".to_owned(), "x web01\nz".to_owned()];
        assert_eq!(first_difference(&reference, &other), 2);
        // Each line equal one way or the other: the first that differs with them replaced.
        let reference = [
            "‹host› a\nweb02 b".to_owned(),
            "web01 a\nweb02 b".to_owned(),
        ];
        let other = [
            "web01 a\n‹host› b".to_owned(),
            "web01 a\nweb02 b".to_owned(),
        ];
        assert_eq!(first_difference(&reference, &other), 1);
    }

    #[test]
    fn the_same_bytes_stay_together_when_they_name_the_hosts() {
        // A shared /etc/hosts names every host: with its own name replaced, each pane's text
        // would differ from the others.
        let hosts = "10.0.0.1 web01\n10.0.0.2 web02\n10.0.0.3 web03";
        let mut inputs = vec![
            input(1, "web01", hosts, End::Done),
            input(2, "web02", hosts, End::Done),
            input(3, "web03", hosts, End::Done),
            input(
                4,
                "web04",
                "10.0.0.1 web01\n10.0.0.2 web02\n10.0.0.9 web09",
                End::Done,
            ),
        ];
        let outcome = evaluate(1, "cmd", 0, inputs.clone(), Options::default());
        assert_eq!(outcome.groups.len(), 2, "{outcome:?}");
        assert_eq!(outcome.groups[0].members.len(), 3);
        assert_eq!(outcome.groups[1].members[0].pane, 4);
        assert_eq!(outcome.groups[1].first_diff, Some(3));
        // The first label of a host name is an ordinary word for the others.
        for (pane, host) in [
            (1, "log.example.com"),
            (2, "app1.example.com"),
            (3, "app2.example.com"),
        ] {
            inputs[pane - 1] = input(pane as PaneId, host, "lib\nlog\nmail", End::Done);
        }
        inputs.truncate(3);
        let outcome = evaluate(2, "cmd", 0, inputs, Options::default());
        assert_eq!(outcome.groups.len(), 1, "{outcome:?}");
    }

    #[test]
    fn output_beyond_the_limits_is_noted_as_cut() {
        let many = |last: &str| {
            let mut lines: Vec<String> = (0..2500).map(|n| format!("/usr/bin/tool{n}")).collect();
            lines.push(last.to_owned());
            lines.join("\r\n")
        };
        let raw = format!("ls\r\n{}\r\n$ ", many("zz"));
        let found = extract(raw.as_bytes(), "ls", None);
        assert!(found.cut);
        assert_eq!(found.lines, 2501);
        assert_eq!(found.text.lines().count(), MAX_LINES);
        // Blank lines after the last line with text are no cut.
        let lines: Vec<String> = (0..MAX_LINES).map(|n| format!("l{n}")).collect();
        let raw = format!("ls\r\n{}\r\n\r\n\r\n\r\n\r\n\r\n$ ", lines.join("\r\n"));
        let found = extract(raw.as_bytes(), "ls", None);
        assert!(!found.cut);
        assert_eq!(found.lines, MAX_LINES);
        // A line longer than the limit, also when only its end differs.
        let long = "x".repeat(MAX_LINE_CHARS + 10);
        let found = extract(format!("curl\r\n{long}\r\n$ ").as_bytes(), "curl", None);
        assert!(found.cut);
        assert_eq!(found.text.chars().count(), MAX_LINE_CHARS);
        let blanks = format!("{}   \t ", "x".repeat(MAX_LINE_CHARS));
        assert!(!extract(format!("c\r\n{blanks}\r\n$ ").as_bytes(), "c", None).cut);
        // A long echo line that is dropped cuts nothing.
        let command = format!("echo {}", "y".repeat(MAX_LINE_CHARS));
        let found = extract(format!("{command}\r\nok\r\n$ ").as_bytes(), &command, None);
        assert_eq!((found.text.as_str(), found.cut), ("ok", false));
        // In the result: the group says so and counts every line.
        let inputs = vec![
            Input {
                bytes: format!("ls\r\n{}\r\n$ ", many("a")).into_bytes(),
                ..input(1, "web01", "", End::Done)
            },
            Input {
                bytes: format!("ls\r\n{}\r\n$ ", many("b")).into_bytes(),
                ..input(2, "web02", "", End::Done)
            },
        ];
        let outcome = evaluate(1, "ls", 0, inputs, Options::default());
        assert_eq!(outcome.groups.len(), 1);
        assert!(outcome.groups[0].truncated);
        assert_eq!(outcome.groups[0].lines, 2501);
        let text = report_text(&outcome, false);
        assert!(text.contains("… 2489 more lines\n"), "{text}");
        assert!(
            text.contains("Output cut: only its start is compared\n"),
            "{text}"
        );
    }

    #[test]
    fn cut_outputs_are_compared_on_the_lines_they_all_have() {
        // The same log, cut at the same byte count: the longer host name leaves fewer lines.
        let log = |host: &str, count: usize| {
            (0..count)
                .map(|n| format!("{host} sshd: event {n}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let cut = |pane, host: &str, count| Input {
            truncated: true,
            ..input(pane, host, &log(host, count), End::Done)
        };
        let inputs = vec![
            cut(1, "web1", 120),
            cut(2, "webserver-prod-01", 90),
            // Not cut, with the same first lines: the others printed more, so it differs.
            input(3, "web3", &log("web3", 90), End::Done),
            // Cut, but differs within the lines all of them have.
            Input {
                truncated: true,
                ..input(
                    4,
                    "web4",
                    &format!("{}\nother\n{}", log("web4", 10), log("web4", 100)),
                    End::Done,
                )
            },
            // Cut before its first full line: no lines, so it does not shorten the others.
            Input {
                truncated: true,
                ..input(5, "web5", "", End::Done)
            },
        ];
        let outcome = evaluate(1, "cmd", 0, inputs, Options::default());
        assert_eq!(outcome.groups.len(), 4, "{outcome:?}");
        let reference = &outcome.groups[0];
        assert_eq!(
            reference.members.iter().map(|m| m.pane).collect::<Vec<_>>(),
            [1, 2]
        );
        assert!(reference.truncated);
        assert_eq!(reference.lines, 120);
        assert!(!outcome.group_of(3).unwrap().truncated);
        assert_eq!(outcome.group_of(4).unwrap().first_diff, Some(11));
        assert_ne!(outcome.group_of(5), outcome.group_of(1));
    }

    // ---- report ----

    /// `uptime` on four panes at 2026-12-23 19:49:00 UTC: two equal, one different, one closed.
    fn report_outcome() -> Outcome {
        let inputs = vec![
            input(1, "web01", "load 0.10\nok", End::Done),
            input(2, "web02", "load 0.10\nok", End::Done),
            input(3, "db01", "load 0.10\nfailed", End::Done),
            input(4, "dns03", "", End::Closed),
        ];
        let mut outcome = evaluate(1, "cmd", 1_798_055_340, inputs, Options::default());
        outcome.command = "uptime".into();
        outcome
    }

    #[test]
    fn the_report_as_text() {
        let outcome = report_outcome();
        assert_eq!(
            report_text(&outcome, false),
            "Broadcast result\n\
             Command: uptime\n\
             Time: 2026-12-23 19:49:00 UTC\n\
             Panes: 4 · Groups: 2\n\
             \n\
             A · 2 panes · Reference\n\
             Hosts: web01, web02\n\
             \x20   load 0.10\n\
             \x20   ok\n\
             \n\
             B · 1 pane · differs from line 2 on\n\
             Hosts: db01\n\
             \x20   load 0.10\n\
             \x20   failed\n\
             \n\
             No answer: dns03\n"
        );
        assert_eq!(
            report_text(&outcome, true),
            "Broadcast result\n\
             Command: uptime\n\
             Time: 2026-12-23 19:49:00 UTC\n\
             Panes: 4 · Groups: 2\n\
             \n\
             A · 2 panes · Reference\n\
             Hosts: web01, web02\n\
             \n\
             B · 1 pane · differs from line 2 on\n\
             Hosts: db01\n\
             \n\
             No answer: dns03\n"
        );
    }

    #[test]
    fn the_report_as_markdown() {
        let outcome = report_outcome();
        assert_eq!(
            report_markdown(&outcome, false),
            "## Broadcast result\n\
             \n\
             - **Command:** `uptime`\n\
             - **Time:** 2026-12-23 19:49:00 UTC\n\
             - **Panes:** 4 · **Groups:** 2\n\
             \n\
             ### A · 2 panes · Reference\n\
             web01, web02\n\
             \n\
             ```text\n\
             load 0.10\n\
             ok\n\
             ```\n\
             \n\
             ### B · 1 pane · differs from line 2 on\n\
             db01\n\
             \n\
             ```text\n\
             load 0.10\n\
             failed\n\
             ```\n\
             \n\
             - **No answer:** dns03\n"
        );
        assert_eq!(
            report_markdown(&outcome, true),
            "## Broadcast result\n\
             \n\
             - **Command:** `uptime`\n\
             - **Time:** 2026-12-23 19:49:00 UTC\n\
             - **Panes:** 4 · **Groups:** 2\n\
             \n\
             ### A · 2 panes · Reference\n\
             web01, web02\n\
             \n\
             ### B · 1 pane · differs from line 2 on\n\
             db01\n\
             \n\
             - **No answer:** dns03\n"
        );
    }

    #[test]
    fn the_report_headings_follow_the_language() {
        use crate::i18n::{set_language, Lang};
        let outcome = report_outcome();
        set_language(Lang::De);
        let text = report_text(&outcome, false);
        let markdown = report_markdown(&outcome, false);
        set_language(Lang::En);
        for part in [
            "Broadcast-Ergebnis\n",
            "Befehl: uptime\n",
            "Zeit: 2026-12-23 19:49:00 UTC\n",
            "Panes: 4 · Gruppen: 2\n",
            "A · 2 Panes · Referenz\n",
            "B · 1 Pane · weicht ab Zeile 2 ab\n",
            "Keine Antwort: dns03\n",
        ] {
            assert!(text.contains(part), "{part:?} in {text}");
        }
        for part in [
            "## Broadcast-Ergebnis\n",
            "- **Befehl:** `uptime`\n",
            "- **Zeit:** 2026-12-23 19:49:00 UTC\n",
            "- **Panes:** 4 · **Gruppen:** 2\n",
        ] {
            assert!(markdown.contains(part), "{part:?} in {markdown}");
        }
    }

    #[test]
    fn the_report_time_is_utc() {
        assert_eq!(utc_time(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc_time(1_798_055_340), "2026-12-23 19:49:00 UTC");
        assert_eq!(utc_time(951_782_400), "2000-02-29 00:00:00 UTC");
    }

    #[test]
    fn labels_are_escaped_and_commands_stay_code_in_markdown() {
        let mut outcome = report_outcome();
        outcome.groups[0].members[0].label = "web*01 `x` [a]_<b>|#\\".into();
        outcome.groups[0].members[1].label = "web\u{202e}02\nnext".into();
        outcome.command = "echo `uname` ``x``".into();
        let markdown = report_markdown(&outcome, true);
        assert!(
            markdown.contains("\nweb\\*01 \\`x\\` \\[a\\]\\_\\<b\\>\\|\\#\\\\, web02 next\n"),
            "{markdown}"
        );
        // The fence is longer than any backtick run; a backtick at an end gets a space.
        assert!(
            markdown.contains("- **Command:** ``` echo `uname` ``x`` ```\n"),
            "{markdown}"
        );
        outcome.command = "a ``b`` c".into();
        assert!(report_markdown(&outcome, true).contains("- **Command:** ```a ``b`` c```\n"));
        // A command that starts with a backtick keeps a space inside the fence.
        outcome.command = "`date`".into();
        assert!(report_markdown(&outcome, true).contains("- **Command:** `` `date` ``\n"));
        // A command with a line break becomes a fenced block in the list item.
        outcome.command = "for h in a b\ndo echo $h; done".into();
        let markdown = report_markdown(&outcome, true);
        assert!(
            markdown
                .contains("- **Command:**\n\n  ```\n  for h in a b\n  do echo $h; done\n  ```\n\n"),
            "{markdown}"
        );
        // The text report keeps the command on one line.
        assert!(report_text(&outcome, true).contains("Command: for h in a b do echo $h; done\n"));
    }

    #[test]
    fn a_label_at_the_start_of_a_line_never_becomes_a_list_or_a_rule() {
        let mut outcome = report_outcome();
        outcome.groups[0].members[0].label = "- staging".into();
        outcome.groups[1].members[0].label = "1. prod".into();
        let markdown = report_markdown(&outcome, true);
        assert!(markdown.contains("\n\\- staging, web02\n"), "{markdown}");
        assert!(markdown.contains("\n1\\. prod\n"), "{markdown}");
        for (label, line) in [
            ("+ x", "\\+ x"),
            ("12) y", "12\\) y"),
            ("===", "\\==="),
            ("~~~", "\\~~~"),
            ("2026 web", "2026 web"),
            ("1234567890. z", "1234567890. z"),
        ] {
            outcome.groups[1].members[0].label = label.into();
            let markdown = report_markdown(&outcome, true);
            assert!(
                markdown.contains(&format!("\n{line}\n")),
                "{label}: {markdown}"
            );
        }
        // The text report shows them as they are.
        assert!(report_text(&outcome, true).contains("Hosts: - staging, web02\n"));
        // One line more than the excerpt shows is one line.
        outcome.groups[1].lines = outcome.groups[1].excerpt.len() + 1;
        assert!(report_text(&outcome, false).contains("    … 1 more line\n"));
    }

    #[test]
    fn excerpt_fences_stay_balanced() {
        let mut outcome = report_outcome();
        outcome.groups[0].excerpt = vec!["```".into(), "````rust".into(), "x".into()];
        outcome.groups[0].lines = 5;
        outcome.groups[1].excerpt.clear();
        outcome.groups[1].lines = 0;
        outcome.groups[1].truncated = true;
        let markdown = report_markdown(&outcome, false);
        assert!(
            markdown.contains("\n`````text\n```\n````rust\nx\n`````\n\n… 2 more lines\n"),
            "{markdown}"
        );
        assert!(
            markdown.contains("db01\n\n_No output_\n\nOutput cut: only its start is compared\n"),
            "{markdown}"
        );
        let text = report_text(&outcome, false);
        assert!(text.contains("    x\n    … 2 more lines\n"), "{text}");
        assert!(
            text.contains(
                "Hosts: db01\n    No output\n    Output cut: only its start is compared\n"
            ),
            "{text}"
        );
        // Every fence opened is closed: an even count of fence lines of each length.
        let fences: Vec<&str> = markdown
            .lines()
            .filter(|line| line.starts_with("`````"))
            .collect();
        assert_eq!(fences.len() % 2, 0, "{markdown}");
    }
}
