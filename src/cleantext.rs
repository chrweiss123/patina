// SPDX-License-Identifier: GPL-3.0-or-later
//! Text from files, programs or other people, made safe to show: the one set of characters
//! that reorder or hide text, and the one-line cleaner built on it.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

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

/// [`one_line`] with at most `max` characters; a longer line is cut and ends in '…'.
pub fn one_line_max(raw: &str, max: usize) -> String {
    ellipsize_after(&one_line(raw), max)
}

/// The characters of `text` without the [`is_hidden`] ones.
pub fn strip_hidden(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter(|c| !is_hidden(*c))
}

/// The first `max` characters of `text`, followed by '…' when there were more.
pub fn ellipsize_after(text: &str, max: usize) -> String {
    let mut shown: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        shown.push('…');
    }
    shown
}

/// Whether `c` belongs to a right-to-left script (Hebrew, Arabic and its relatives, Thaana, N'Ko,
/// Syriac and the historic ones): a text with one is cut only at ASCII punctuation, so no
/// run of letters is split and the text cannot end up looking like another one.
fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

/// A place where text with right-to-left letters may be cut: next to ASCII punctuation or blank.
fn is_break(grapheme: &str) -> bool {
    grapheme
        .chars()
        .all(|c| c.is_ascii_punctuation() || c == ' ')
}

/// The longest start of `text` that is at most `cells` columns wide, cut only between grapheme
/// clusters (and, for text with right-to-left letters, only before punctuation).
pub fn take_cells(text: &str, cells: usize) -> &str {
    let rtl = text.chars().any(is_rtl);
    let mut used = 0;
    let mut end = 0;
    for (at, grapheme) in text.grapheme_indices(true) {
        used += grapheme.width();
        if used > cells {
            break;
        }
        // The cut sits before the next grapheme: allowed when that one is a break (or the end).
        let next = at + grapheme.len();
        if !rtl || next == text.len() || text[next..].graphemes(true).next().is_some_and(is_break) {
            end = next;
        }
    }
    &text[..end]
}

/// The longest end of `text` that is at most `cells` columns wide; the mirror of [`take_cells`]
/// (for right-to-left text the cut sits after punctuation).
pub fn take_cells_end(text: &str, cells: usize) -> &str {
    let rtl = text.chars().any(is_rtl);
    let mut used = 0;
    let mut start = text.len();
    for (at, grapheme) in text.grapheme_indices(true).rev() {
        used += grapheme.width();
        if used > cells {
            break;
        }
        if !rtl || at == 0 || text[..at].graphemes(true).next_back().is_some_and(is_break) {
            start = at;
        }
    }
    &text[start..]
}

/// The characters of a line of screen text as Patina shows or copies them: a tab becomes a
/// space, [`is_hidden`] characters are dropped.
pub fn screen_line(line: &str) -> impl Iterator<Item = char> + '_ {
    line.chars().filter_map(|c| match c {
        '\t' => Some(' '),
        c if is_hidden(c) => None,
        c => Some(c),
    })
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

/// One or more ASCII digits and nothing else (`cpu3`'s `3`, a release number, a port).
pub fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// What a typographic character becomes when pasted with "Clean up pasted text": `Some("")`
/// removes it, `None` keeps it. The en dash depends on its neighbours (see [`clean_paste`]).
fn plain_form(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' => "'",
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' => "\"",
        // Word processors turn `--` into an em dash.
        '\u{2014}' | '\u{2015}' => "--",
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2212}' | '\u{FE63}' | '\u{FF0D}' => "-",
        '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' => " ",
        '\u{2026}' => "...",
        '\u{2028}' | '\u{2029}' => "\n",
        '\u{00AD}' => "",
        c if is_invisible_format(c) => "",
        _ => return None,
    })
}

/// Pasted text with typographic characters made plain, for the command line: curly quotes,
/// dashes, special spaces, the ellipsis and line separators become their ASCII forms;
/// soft hyphens and invisible characters ([`is_invisible_format`]) are removed. An en dash
/// becomes `--` where it starts a long option (at the start of a line or after a space,
/// tab, `=`, `(` or quote, and before two ASCII letters or digits), elsewhere `-`.
/// Guillemets, the ideographic space, tabs and line ends stay as they are.
///
/// Returns the text and how many characters of the input were replaced or removed. (Removing
/// zero-width joiners breaks emoji sequences: acceptable for a command-line cleaner that is
/// off by default.)
pub fn clean_paste(text: &str) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut replaced = 0;
    for (i, &c) in chars.iter().enumerate() {
        let plain = if c == '\u{2013}' {
            let starts_option = out
                .chars()
                .next_back()
                .is_none_or(|before| matches!(before, ' ' | '\t' | '\n' | '=' | '(' | '"' | '\''));
            let before_word = chars
                .get(i + 1..i + 3)
                .is_some_and(|next| next.iter().all(char::is_ascii_alphanumeric));
            Some(if starts_option && before_word {
                "--"
            } else {
                "-"
            })
        } else {
            plain_form(c)
        };
        match plain {
            Some(plain) => {
                out.push_str(plain);
                replaced += 1;
            }
            None => out.push(c),
        }
    }
    (out, replaced)
}

/// Whether two names are the same, ignoring case: the rule for the names of snippets, layouts,
/// profiles and saved selections.
pub fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// `text` cut to at most `max` characters for a narrow place: a longer one keeps up to
/// `max - 1` characters (without a blank at the cut) and ends in "…"; whether it was cut.
pub fn ellipsize(text: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_owned(), false);
    }
    let mut shown: String = text.chars().take(max.saturating_sub(1)).collect();
    shown.truncate(shown.trim_end().len());
    shown.push('…');
    (shown, true)
}

/// The longest start of `text` of at most `max` bytes that ends on a character boundary.
pub fn cut_bytes(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The first free name of `base`, `base 2`, `base 3`, ... that `taken` does not refuse; `base`
/// is cut so that every name has at most `max` characters.
pub fn free_name(base: &str, max: usize, taken: impl Fn(&str) -> bool) -> String {
    let fits = |number: usize| -> String {
        let suffix = if number == 1 {
            String::new()
        } else {
            format!(" {number}")
        };
        let room = max.saturating_sub(suffix.chars().count());
        let head: String = base.chars().take(room).collect();
        format!("{}{suffix}", head.trim_end())
    };
    (1..)
        .map(fits)
        .find(|name| !taken(name))
        .expect("a number is free")
}

#[cfg(test)]
mod tests {
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn a_cut_by_cells_falls_between_graphemes_and_fits() {
        use super::{take_cells, take_cells_end};
        assert_eq!(take_cells("abcdef", 3), "abc");
        assert_eq!(take_cells_end("abcdef", 3), "def");
        assert_eq!(take_cells("abc", 10), "abc");
        assert_eq!(take_cells("abc", 0), "");
        // Wide characters count two cells and are never cut in half.
        assert_eq!(take_cells("日本語", 5), "日本");
        assert_eq!(take_cells_end("日本語", 5), "本語");
        // An accent, a flag, a family and a skin tone are one grapheme each.
        for cluster in ["e\u{301}", "🇩🇪", "👨\u{200D}👩\u{200D}👧", "👍🏽"] {
            let text = format!("a{cluster}b");
            for cells in 0..6 {
                for cut in [take_cells(&text, cells), take_cells_end(&text, cells)] {
                    assert!(cut.width() <= cells, "{text:?} {cells} {cut:?}");
                    assert!(
                        cut.is_empty()
                            || cut == text
                            || cut == "a"
                            || cut == "b"
                            || cut.contains(cluster),
                        "{text:?} {cells} cut a cluster: {cut:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn right_to_left_text_is_cut_only_at_punctuation() {
        use super::{take_cells, take_cells_end};
        // Hebrew letters next to ASCII: the run stays whole.
        let text = "/שלום/abc1";
        assert_eq!(take_cells(text, 3), "");
        assert_eq!(take_cells(text, 6), "/שלום");
        // "abc1" is one run: no cut between its letters and its digit.
        assert_eq!(take_cells(text, 8), "/שלום");
        assert_eq!(take_cells(text, 10), text);
        assert_eq!(take_cells_end(text, 5), "abc1");
        assert_eq!(take_cells_end(text, 3), "");
        // Arabic with digits.
        assert_eq!(take_cells("مرحبا.123", 8), "مرحبا");
        // Without right-to-left letters the same width cuts anywhere.
        assert_eq!(take_cells("/abcd/abc1", 8), "/abcd/ab");
    }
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
    fn strip_hidden_keeps_everything_else() {
        let text = format!("a{}b\t\u{1b}c dé", all_invisible());
        assert_eq!(strip_hidden(&text).collect::<String>(), "abc dé");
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
    fn one_line_max_cuts_after_max_characters() {
        assert_eq!(one_line_max(" a\n b ", 3), "a b");
        assert_eq!(one_line_max("äöüß\u{200b}x", 4), "äöüß…");
        assert_eq!(one_line_max("abc", 0), "…");
        assert_eq!(ellipsize_after("", 2), "");
        assert_eq!(ellipsize_after("abc", 2), "ab…");
        let line: String = screen_line("a\tb\u{202e}c").collect();
        assert_eq!(line, "a bc");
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

    #[test]
    fn pasted_text_follows_the_table_one_character_each() {
        let table: &[(&str, &str)] = &[
            ("\u{2018}\u{2019}\u{201A}\u{201B}\u{2032}", "'"),
            ("\u{201C}\u{201D}\u{201E}\u{201F}\u{2033}", "\""),
            ("\u{2014}\u{2015}", "--"),
            ("\u{2010}\u{2011}\u{2012}\u{2212}\u{FE63}\u{FF0D}", "-"),
            ("\u{00A0}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200A}\u{202F}\u{205F}", " "),
            ("\u{2026}", "..."),
            ("\u{2028}\u{2029}", "\n"),
            ("\u{00AD}\u{200B}\u{200C}\u{200D}\u{2060}\u{2061}\u{2064}\u{180E}\u{FEFF}\u{202E}\u{2066}\u{206A}\u{206F}", ""),
        ];
        for (inputs, expected) in table {
            for c in inputs.chars() {
                let input = format!("a{c}b");
                assert_eq!(
                    clean_paste(&input),
                    (format!("a{expected}b"), 1),
                    "U+{:04X}",
                    u32::from(c)
                );
            }
        }
    }

    #[test]
    fn dashes_and_quotes_in_commands() {
        assert_eq!(
            clean_paste("\u{201C}rm \u{2014}force\u{201D}"),
            ("\"rm --force\"".to_owned(), 3)
        );
        assert_eq!(clean_paste("\u{2013}force"), ("--force".to_owned(), 1));
        assert_eq!(clean_paste("ls \u{2013}la"), ("ls --la".to_owned(), 1));
        assert_eq!(clean_paste("\u{2013}f x"), ("-f x".to_owned(), 1));
        assert_eq!(clean_paste("1\u{2013}5"), ("1-5".to_owned(), 1));
        assert_eq!(clean_paste("a=\u{2013}name"), ("a=--name".to_owned(), 1));
        assert_eq!(clean_paste("x\n\u{2013}all"), ("x\n--all".to_owned(), 1));
        assert_eq!(clean_paste("(\u{2013}v)"), ("(-v)".to_owned(), 1));
    }

    #[test]
    fn plain_and_other_text_stays_as_it_is() {
        for text in [
            "",
            "ls -la | grep \"x\" > 'y' && echo $((1+2))\n\tdone\r\n",
            "\u{AB}Zitat\u{BB} \u{2039}x\u{203A}",
            "\u{3000}",
            "äöü ß € 日本",
        ] {
            assert_eq!(clean_paste(text), (text.to_owned(), 0), "{text:?}");
        }
    }

    #[test]
    fn cleaned_text_is_clean_and_cleaning_twice_changes_nothing() {
        let all: String = (0..=0x3000u32)
            .chain(0xFE00..=0xFFFF)
            .filter_map(char::from_u32)
            .collect();
        let (once, _) = clean_paste(&all);
        assert!(
            once.chars()
                .all(|c| plain_form(c).is_none() && c != '\u{2013}'),
            "a table character survived"
        );
        assert_eq!(clean_paste(&once), (once.clone(), 0));
    }

    #[test]
    fn ellipsize_cuts_without_a_blank_before_the_ellipsis() {
        assert_eq!(ellipsize("abc def", 5), ("abc…".to_owned(), true));
        assert_eq!(ellipsize("abc", 3), ("abc".to_owned(), false));
        assert_eq!(ellipsize("äöü", 2), ("ä…".to_owned(), true));
        assert_eq!(ellipsize("x", 0), ("…".to_owned(), true));
        assert_eq!(ellipsize("", 0), (String::new(), false));
    }

    #[test]
    fn cut_bytes_ends_on_a_character_boundary() {
        assert_eq!(cut_bytes("abc", 5), "abc");
        assert_eq!(cut_bytes("abc", 2), "ab");
        // "ä" is two bytes: a cut inside it leaves it out.
        assert_eq!(cut_bytes("aä", 2), "a");
        assert_eq!(cut_bytes("aä", 3), "aä");
        assert_eq!(cut_bytes("€", 1), "");
        assert_eq!(cut_bytes("", 0), "");
    }
}
