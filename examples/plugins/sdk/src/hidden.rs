// SPDX-License-Identifier: MIT OR Apache-2.0
//! The characters Patina refuses in text to send. Patina's own tests read this file, too, and
//! check it against the host's set (`cleantext::is_invisible_format`), so the two stay equal.

/// Characters that change the order or the visibility of text: bidi controls (U+061C,
/// U+200E/U+200F, U+202A–U+202E, U+2066–U+2069), zero-width marks (U+200B–U+200D), the
/// Mongolian vowel separator (U+180E), the word joiner and invisible operators
/// (U+2060–U+2065), the deprecated format characters (U+206A–U+206F) and the byte order mark.
pub(crate) fn hidden(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{206A}'..='\u{206F}'
            | '\u{FEFF}'
    )
}
