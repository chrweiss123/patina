// SPDX-License-Identifier: GPL-3.0-or-later
//! Bytes to lines of text: UTF-8 (a byte order mark is dropped, bad bytes become U+FFFD),
//! control and invisible characters made visible as U+FFFD, tabs to spaces, and the limits on
//! lines and their length. Binary data is told apart first.

use crate::cleantext::is_hidden;

/// Most lines kept.
pub const MAX_LINES: usize = 100_000;
/// Longest line kept, in characters; a longer one is cut and ends in `…`.
pub const MAX_LINE: usize = 4000;
/// Tab stops are this far apart.
pub const TAB: usize = 4;
/// How much of the start is looked at to tell binary from text.
const SNIFF: usize = 8192;

/// Whether `data` is binary: a NUL byte or many control characters in its start.
pub fn is_binary(data: &[u8]) -> bool {
    let head = &data[..data.len().min(SNIFF)];
    if head.contains(&0) {
        // UTF-16 with a byte order mark is not decoded here either.
        return true;
    }
    let bad = head
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t' | 0x0c | 0x1b | 0x08))
        .count();
    bad * 20 > head.len().max(1)
}

pub struct Text {
    pub lines: Vec<String>,
    /// "UTF-8" or "UTF-8 (lossy)".
    pub lossy: bool,
    /// More lines than [`MAX_LINES`] were there.
    pub more_lines: bool,
    /// Lines cut at [`MAX_LINE`].
    pub cut_lines: usize,
}

/// `data` as text: a byte order mark is dropped, bad bytes become U+FFFD (the flag tells).
/// `data_cut`: the data is the start of a longer file, so an incomplete character at its end is
/// not an error.
pub fn utf8(data: &[u8], data_cut: bool) -> (std::borrow::Cow<'_, str>, bool) {
    let mut data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    if data_cut {
        if let Err(e) = std::str::from_utf8(data) {
            if e.error_len().is_none() {
                data = &data[..e.valid_up_to()];
            }
        }
    }
    match std::str::from_utf8(data) {
        Ok(s) => (std::borrow::Cow::Borrowed(s), false),
        Err(_) => (String::from_utf8_lossy(data), true),
    }
}

/// `data` as lines (see [`utf8`] for `data_cut`).
pub fn decode(data: &[u8], data_cut: bool) -> Text {
    let (text, lossy) = utf8(data, data_cut);
    let mut out = Text {
        lines: Vec::new(),
        lossy,
        more_lines: false,
        cut_lines: 0,
    };
    let mut rest: &str = &text;
    while !rest.is_empty() {
        if out.lines.len() >= MAX_LINES {
            out.more_lines = true;
            break;
        }
        let (line, next) = match rest.find('\n') {
            Some(i) => (&rest[..i], &rest[i + 1..]),
            None => (rest, ""),
        };
        let (clean, cut) = clean_line(line);
        out.cut_lines += usize::from(cut);
        out.lines.push(clean);
        rest = next;
    }
    out
}

/// One line made safe to show: no carriage return, tabs expanded, hidden characters visible as
/// U+FFFD, at most [`MAX_LINE`] characters. The flag tells that it was cut.
fn clean_line(line: &str) -> (String, bool) {
    let mut out = String::with_capacity(line.len().min(MAX_LINE + 4));
    let mut width = 0;
    for c in line.chars() {
        if width >= MAX_LINE {
            out.push('…');
            return (out, true);
        }
        match c {
            '\r' => {}
            '\t' => {
                let n = TAB - width % TAB;
                out.extend(std::iter::repeat_n(' ', n));
                width += n;
            }
            c if is_hidden(c) => {
                out.push('\u{fffd}');
                width += 1;
            }
            c => {
                out.push(c);
                width += 1;
            }
        }
    }
    (out, false)
}

/// The cleaned form of one cell or other short text (no line breaks).
pub fn clean_inline(s: &str) -> String {
    clean_line(&s.replace(['\n', '\r'], " ")).0
}

/// A hex dump of the start of binary data, 16 bytes a line, at most `max` bytes.
pub fn hex_lines(data: &[u8], max: usize) -> Vec<String> {
    data[..data.len().min(max)]
        .chunks(16)
        .enumerate()
        .map(|(i, chunk)| {
            let mut hex = String::new();
            for (j, b) in chunk.iter().enumerate() {
                if j == 8 {
                    hex.push(' ');
                }
                hex.push_str(&format!("{b:02x} "));
            }
            let ascii: String = chunk
                .iter()
                .map(|&b| {
                    if (0x20..0x7f).contains(&b) {
                        b as char
                    } else {
                        '.'
                    }
                })
                .collect();
            format!("{:08x}  {hex:<49} {ascii}", i * 16)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_split_cleaned_and_expanded() {
        let t = decode(b"\xef\xbb\xbfa\tb\r\nc\x1b[31m\x07d\n\nlast", false);
        assert_eq!(t.lines, vec!["a   b", "c\u{fffd}[31m\u{fffd}d", "", "last"]);
        assert!(!t.lossy);
    }

    #[test]
    fn bad_bytes_make_it_lossy_but_a_cut_character_does_not() {
        assert!(decode(b"a\xffb", false).lossy);
        let cut = &"é".as_bytes()[..1];
        let mut data = b"ab".to_vec();
        data.extend_from_slice(cut);
        assert!(!decode(&data, true).lossy);
        assert!(decode(&data, false).lossy);
    }

    #[test]
    fn limits_hold() {
        let many = "x\n".repeat(MAX_LINES + 10);
        let t = decode(many.as_bytes(), false);
        assert_eq!(t.lines.len(), MAX_LINES);
        assert!(t.more_lines);
        let long = "y".repeat(1 << 20);
        let t = decode(long.as_bytes(), false);
        assert_eq!(t.lines[0].chars().count(), MAX_LINE + 1);
        assert_eq!(t.cut_lines, 1);
        // a line of tabs counts its expanded width
        let tabs = "\t".repeat(MAX_LINE);
        assert!(decode(tabs.as_bytes(), false).lines[0].chars().count() <= MAX_LINE + 1);
    }

    #[test]
    fn binary_is_told_from_text() {
        assert!(is_binary(b"abc\0def"));
        assert!(is_binary(&[1u8; 100]));
        assert!(!is_binary("Grüße\n\tline\x1b[0m".as_bytes()));
        assert!(!is_binary(b""));
    }

    #[test]
    fn a_hex_dump_lines_up() {
        let l = hex_lines(b"hello, world!!!!xyz", 64);
        assert_eq!(l.len(), 2);
        assert!(l[0].starts_with("00000000  68 65 6c 6c 6f 2c 20 77  6f 72"));
        assert!(l[0].ends_with("hello, world!!!!"));
    }
}
