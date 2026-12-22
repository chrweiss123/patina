// SPDX-License-Identifier: GPL-3.0-or-later
//! Text from files, programs or other people, made safe to show: the one set of characters
//! that reorder or hide text, and the one-line cleaner built on it.

/// Characters that change the direction of text: the bidi marks (U+061C, U+200E, U+200F),
/// embeddings and overrides (U+202A–U+202E) and isolates (U+2066–U+2069). With them a
/// text can be shown in another order than it is stored (`gpj.exe` for `exe.jpg`).
pub fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Characters that reorder text ([`is_bidi_control`]) or are not seen at all: zero-width
/// space, non-joiner and joiner (U+200B–U+200D), the Mongolian vowel separator (U+180E),
/// word joiner and invisible operators (U+2060–U+2064), the deprecated format characters
/// (U+206A–U+206F, U+2065 is reserved among them) and the byte order mark (U+FEFF).
/// This is the set every text from outside loses (or gets escaped) before it is shown.
pub fn is_invisible_format(c: char) -> bool {
    is_bidi_control(c)
        || matches!(c, '\u{180E}' | '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2065}' | '\u{206A}'..='\u{206F}' | '\u{FEFF}')
}

/// Whether a character is dropped from text shown on one line: control characters and
/// [`is_invisible_format`] ones.
pub fn is_hidden(c: char) -> bool {
    c.is_control() || is_invisible_format(c)
}

/// Text as one plain line: runs of white space (line breaks and tabs included) become one
/// space between words, [`is_hidden`] characters are removed, nothing is left at either end.
pub fn one_line(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut space = false;
    for c in raw.chars() {
        if c.is_whitespace() {
            space = !out.is_empty();
        } else if !is_hidden(c) {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    out
}

/// A name for one line: [`one_line`], at most `max` characters; `None` if nothing is left.
pub fn name(raw: &str, max: usize) -> Option<String> {
    let name = one_line(raw)
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_owned();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character of the set, in one text.
    fn all_invisible() -> String {
        (0..=0x10FFFFu32)
            .filter_map(char::from_u32)
            .filter(|c| is_invisible_format(*c))
            .collect()
    }

    #[test]
    fn the_set_covers_bidi_controls_and_invisible_characters() {
        for c in [
            '\u{061C}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202E}', '\u{2066}', '\u{2069}',
        ] {
            assert!(is_bidi_control(c) && is_invisible_format(c), "{c:?}");
        }
        for c in [
            '\u{200B}', '\u{200D}', '\u{2060}', '\u{2064}', '\u{206F}', '\u{FEFF}',
        ] {
            assert!(!is_bidi_control(c) && is_invisible_format(c), "{c:?}");
        }
        for c in ['a', 'ü', ' ', '…', '\u{2070}', '\u{2029}', '😀'] {
            assert!(!is_invisible_format(c), "{c:?}");
        }
        assert_eq!(
            all_invisible().chars().count(),
            3 + 5 + 4 + 1 + 3 + 6 + 6 + 1
        );
    }

    #[test]
    fn one_line_collapses_space_and_drops_hidden_characters() {
        assert_eq!(
            one_line("  a \n\t b\u{202e}c\u{200b} \u{2066} d\x1b "),
            "a bc d"
        );
        assert_eq!(one_line("\u{061C}x"), "x");
        assert_eq!(one_line(" \u{200b} "), "");
        assert_eq!(name("  Work  \u{2067}", 64).as_deref(), Some("Work"));
        assert_eq!(name("abc def", 4).as_deref(), Some("abc"));
        assert_eq!(name("\u{202e}\n", 64), None);
    }

    #[test]
    fn every_cleaner_of_outside_text_uses_the_set() {
        let raw = format!("a{}b", all_invisible());
        assert_eq!(crate::palette_entries::plain(&raw), "ab");
        assert_eq!(crate::profiles::sanitize_name(&raw).as_deref(), Some("ab"));
        assert_eq!(crate::snippets::sanitize_name(&raw).as_deref(), Some("ab"));
        assert_eq!(crate::snippets::sanitize_description(&raw), "ab");
        assert_eq!(crate::notify::clean(&raw, 80), "ab");
        assert_eq!(crate::session::sanitize_title(&raw), "ab");
        assert_eq!(crate::panename::sanitize_name(&raw).as_deref(), Some("ab"));
        assert_eq!(
            crate::hosts::printable(&raw),
            format!("a{}b", "?".repeat(29))
        );
        // URLs with such a character are refused; shown, they are escaped.
        assert!(crate::links::validate_link("https://a\u{061C}b.example/").is_err());
        assert_eq!(crate::urlhost::printable("a\u{061C}b"), "a\\u{61c}b");
    }
}
