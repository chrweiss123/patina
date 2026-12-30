// SPDX-License-Identifier: GPL-3.0-or-later
//! Key chords: `ctrl+shift+t`, `ctrl+pageup`, `alt+left`, `ctrl+comma`.
//!
//! The syntax, the normal form and the reserved-chord rules are those of Patina 2.x.
//!
//! # Chord syntax
//! Case-insensitive. Modifiers: `ctrl` (or `control`), `shift`, `alt`. Keys: a letter or digit,
//! a symbol name (`comma`, `period`, `plus`, `minus`, `slash`, `backslash`, `semicolon`, `quote`,
//! `bracketleft`, `bracketright`, `backtick`), any other single character (`#`, `<`, `ü`, ...) or
//! a named key (`left`, `right`, `up`, `down`, `pageup`, `pagedown`, `home`, `end`, `insert`,
//! `delete`, `backspace`, `space`, `tab`, `enter`, `escape`, `f1`..`f12`).
//!
//! # Normal form
//! * `=` is the same key as `+`, `_` the same as `-` (layout quirks).
//! * Letters are lower case.
//! * Shift is dropped for every character that is not a letter (the shifted character depends on
//!   the layout), so a chord never has Shift with a symbol or digit.
//!
//! # Reserved chords
//! A chord cannot be assigned if it
//! * uses Escape or Enter (they close menus and drive the search bar),
//! * is Alt+C (toggles case sensitivity in the search bar),
//! * has neither Ctrl nor Alt (normal typing must never be hijacked; only F1..F12 are exempt),
//! * is Ctrl without Shift or Alt plus a letter, Space, a digit 2..8 or one of `@ [ \ ] ^ / ?`
//!   (those are terminal control codes such as Ctrl+C).
//! * cannot be written as text and read back (see [`Reserved::Unwritable`]).

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// The longest chord text that is read.
pub const MAX_CHORD_TEXT: usize = 64;

/// Keys that are not a single character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NamedKey {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Insert,
    Delete,
    Backspace,
    Space,
    Tab,
    Enter,
    Escape,
    /// Function key F1..F12.
    F(u8),
}

impl NamedKey {
    /// (key, config name, display name) for all keys except F-keys.
    const NAMES: [(NamedKey, &'static str, &'static str); 15] = [
        (NamedKey::Left, "left", "Left"),
        (NamedKey::Right, "right", "Right"),
        (NamedKey::Up, "up", "Up"),
        (NamedKey::Down, "down", "Down"),
        (NamedKey::PageUp, "pageup", "PageUp"),
        (NamedKey::PageDown, "pagedown", "PageDown"),
        (NamedKey::Home, "home", "Home"),
        (NamedKey::End, "end", "End"),
        (NamedKey::Insert, "insert", "Insert"),
        (NamedKey::Delete, "delete", "Delete"),
        (NamedKey::Backspace, "backspace", "Backspace"),
        (NamedKey::Space, "space", "Space"),
        (NamedKey::Tab, "tab", "Tab"),
        (NamedKey::Enter, "enter", "Enter"),
        (NamedKey::Escape, "escape", "Escape"),
    ];

    fn parse(name: &str) -> Option<NamedKey> {
        if let Some(number) = name.strip_prefix('f') {
            if let Ok(n @ 1..=12) = number.parse::<u8>() {
                return Some(NamedKey::F(n));
            }
        }
        Self::NAMES
            .iter()
            .find(|(_, config, _)| *config == name)
            .map(|(key, _, _)| *key)
    }

    /// An F-key outside 1..=12 has no text form.
    fn writable(self) -> bool {
        !matches!(self, NamedKey::F(n) if !(1..=12).contains(&n))
    }

    fn config_name(self) -> String {
        match self {
            NamedKey::F(n) => format!("f{n}"),
            other => Self::NAMES
                .iter()
                .find(|(key, _, _)| *key == other)
                .map_or("", |(_, c, _)| c)
                .to_owned(),
        }
    }

    fn display_name(self) -> String {
        match self {
            NamedKey::F(n) => format!("F{n}"),
            other => Self::NAMES
                .iter()
                .find(|(key, _, _)| *key == other)
                .map_or("", |(_, _, d)| d)
                .to_owned(),
        }
    }
}

/// The key part of a chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChordKey {
    /// A character key, lower case; `=` is stored as `+` and `_` as `-`.
    Char(char),
    Named(NamedKey),
}

/// Symbol keys with their config and display names.
const SYMBOLS: [(char, &str, &str); 11] = [
    (',', "comma", "Comma"),
    ('.', "period", "Period"),
    ('+', "plus", "Plus"),
    ('-', "minus", "Minus"),
    ('/', "slash", "Slash"),
    ('\\', "backslash", "Backslash"),
    (';', "semicolon", "Semicolon"),
    ('\'', "quote", "Quote"),
    ('[', "bracketleft", "BracketLeft"),
    (']', "bracketright", "BracketRight"),
    ('`', "backtick", "Backtick"),
];

/// Characters that can be the key of a chord: everything visible. (`+` is written as `plus`, so
/// it never clashes with the separator.)
fn is_char_key(c: char) -> bool {
    !c.is_whitespace() && !c.is_control()
}

/// Only letters keep their Shift state.
fn is_letter(c: char) -> bool {
    c.is_alphabetic()
}

/// The upper-case form of a letter for the display text, when it reads back as the same key
/// (`ß` has two letters as capital, `µ` a capital that is another letter).
fn upper(c: char) -> String {
    let mut up = c.to_uppercase();
    match (up.next(), up.next()) {
        (Some(u), None) if u.to_lowercase().eq(std::iter::once(c)) => u.to_string(),
        _ => c.to_string(),
    }
}

/// A key together with its modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: ChordKey,
}

/// Why a chord text could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    /// Longer than [`MAX_CHORD_TEXT`].
    TooLong,
    /// Only modifiers, no key.
    ModifierOnly,
    UnknownKey(String),
    DuplicateModifier(String),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Empty => f.write_str("empty shortcut"),
            ParseError::TooLong => write!(f, "shortcut longer than {MAX_CHORD_TEXT} characters"),
            ParseError::ModifierOnly => f.write_str("shortcut has no key"),
            ParseError::UnknownKey(key) => write!(f, "unknown key \"{key}\""),
            ParseError::DuplicateModifier(m) => write!(f, "modifier \"{m}\" given twice"),
        }
    }
}
impl std::error::Error for ParseError {}

/// Why a chord can never be assigned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reserved {
    /// Escape, Enter, or Alt+C (search bar).
    FixedKey,
    /// No Ctrl or Alt: normal typing would be hijacked.
    NeedsModifier,
    /// Ctrl plus a letter, Space, 2..8 or `@ [ \ ] ^ / ?` without Shift/Alt: terminal control code.
    ControlCode,
    /// A key with no text form (a control character, white space, F13 and above): it could not
    /// be saved and read back.
    Unwritable,
}

impl fmt::Display for Reserved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Reserved::FixedKey => "This key is reserved and cannot be used.",
            Reserved::NeedsModifier => "Shortcuts need Ctrl or Alt.",
            Reserved::ControlCode => {
                "This combination is a terminal control code and cannot be used."
            }
            Reserved::Unwritable => "This key cannot be written as a shortcut.",
        })
    }
}
impl std::error::Error for Reserved {}

impl Chord {
    /// Builds a chord in normal form: `=`/`_` become `+`/`-`, letters are lower case, and Shift
    /// is dropped for characters that are not letters.
    pub fn new(ctrl: bool, shift: bool, alt: bool, key: ChordKey) -> Chord {
        let (key, shift) = match key {
            ChordKey::Char(c) => {
                let c = match c {
                    '=' => '+',
                    '_' => '-',
                    other => other.to_lowercase().next().unwrap_or(other),
                };
                (ChordKey::Char(c), shift && is_letter(c))
            }
            named => (named, shift),
        };
        Chord {
            ctrl,
            shift,
            alt,
            key,
        }
    }

    /// The chord of a character key; `None` for a space (use `NamedKey::Space`), a control
    /// character or white space.
    pub fn of_char(ctrl: bool, shift: bool, alt: bool, c: char) -> Option<Chord> {
        is_char_key(c).then(|| Chord::new(ctrl, shift, alt, ChordKey::Char(c)))
    }

    /// Parses `ctrl+shift+t` style text (case-insensitive).
    pub fn parse(text: &str) -> Result<Chord, ParseError> {
        if text.len() > MAX_CHORD_TEXT {
            return Err(ParseError::TooLong);
        }
        let text = text.trim().to_lowercase();
        if text.is_empty() {
            return Err(ParseError::Empty);
        }
        // A trailing "++" (or a lone "+") is the plus key itself ("ctrl++").
        let (modifier_part, key_part) = if text == "+" {
            ("", "+")
        } else if let Some(rest) = text.strip_suffix("++") {
            (rest, "+")
        } else if text.ends_with('+') {
            return Err(ParseError::ModifierOnly);
        } else if let Some((modifiers, key)) = text.rsplit_once('+') {
            (modifiers, key)
        } else {
            ("", text.as_str())
        };
        let (mut ctrl, mut shift, mut alt) = (false, false, false);
        let parts: Vec<&str> = if modifier_part.is_empty() {
            Vec::new()
        } else {
            modifier_part.split('+').map(str::trim).collect()
        };
        for part in parts {
            let flag = match part {
                "ctrl" | "control" => &mut ctrl,
                "shift" => &mut shift,
                "alt" => &mut alt,
                other => return Err(ParseError::UnknownKey(other.to_owned())),
            };
            if *flag {
                return Err(ParseError::DuplicateModifier(part.to_owned()));
            }
            *flag = true;
        }
        let key_part = key_part.trim();
        if key_part.is_empty() || matches!(key_part, "ctrl" | "control" | "shift" | "alt") {
            return Err(ParseError::ModifierOnly);
        }
        let key = if let Some(named) = NamedKey::parse(key_part) {
            ChordKey::Named(named)
        } else if let Some((symbol, _, _)) =
            SYMBOLS.iter().find(|(_, config, _)| *config == key_part)
        {
            ChordKey::Char(*symbol)
        } else if key_part == "equals" {
            ChordKey::Char('+')
        } else if key_part == "underscore" {
            ChordKey::Char('-')
        } else {
            // Any single character a layout can produce (Ctrl+# on German, Ctrl+$ on AZERTY).
            let mut chars = key_part.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if is_char_key(c) => ChordKey::Char(c),
                _ => return Err(ParseError::UnknownKey(key_part.to_owned())),
            }
        };
        Ok(Chord::new(ctrl, shift, alt, key))
    }

    /// Config form: `ctrl+shift+t`.
    pub fn to_config_string(self) -> String {
        self.format(false)
    }

    fn format(&self, display: bool) -> String {
        let names = if display {
            ["Ctrl", "Shift", "Alt"]
        } else {
            ["ctrl", "shift", "alt"]
        };
        let mut parts: Vec<String> = [self.ctrl, self.shift, self.alt]
            .into_iter()
            .zip(names)
            .filter(|(set, _)| *set)
            .map(|(_, name)| name.to_owned())
            .collect();
        parts.push(match self.key {
            ChordKey::Named(named) if display => named.display_name(),
            ChordKey::Named(named) => named.config_name(),
            ChordKey::Char(c) => match SYMBOLS.iter().find(|(s, _, _)| *s == c) {
                Some((_, config, shown)) => (if display { *shown } else { *config }).to_owned(),
                None if display => upper(c),
                None => c.to_string(),
            },
        });
        parts.join("+")
    }

    /// Checks the reservation rules of the module docs. Reading the text of a chord is no
    /// check: only this tells whether a binding may use it.
    pub fn check_assignable(&self) -> Result<(), Reserved> {
        let writable = match self.key {
            ChordKey::Named(named) => named.writable(),
            ChordKey::Char(c) => is_char_key(c),
        };
        if !writable {
            return Err(Reserved::Unwritable);
        }
        match self.key {
            ChordKey::Named(NamedKey::Escape | NamedKey::Enter) => return Err(Reserved::FixedKey),
            ChordKey::Char('c') if self.alt && !self.ctrl && !self.shift => {
                return Err(Reserved::FixedKey)
            }
            _ => {}
        }
        if !self.ctrl && !self.alt && !matches!(self.key, ChordKey::Named(NamedKey::F(_))) {
            return Err(Reserved::NeedsModifier);
        }
        // The keys a terminal turns into a control code with Ctrl alone.
        let control_code = match self.key {
            ChordKey::Char(c) => {
                is_letter(c) || matches!(c, '2'..='8' | '@' | '[' | '\\' | ']' | '^' | '/' | '?')
            }
            ChordKey::Named(named) => named == NamedKey::Space,
        };
        if self.ctrl && !self.shift && !self.alt && control_code {
            return Err(Reserved::ControlCode);
        }
        Ok(())
    }
}

/// English display form: `Ctrl+Shift+T`, `Alt+Left`, `Ctrl+Comma`. [`Chord::parse`] reads it back.
impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format(true))
    }
}

impl std::str::FromStr for Chord {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, ParseError> {
        Chord::parse(s)
    }
}

/// A chord is stored as its config text.
impl Serialize for Chord {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_config_string())
    }
}

impl<'de> Deserialize<'de> for Chord {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Chord::parse(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).unwrap_or_else(|err| panic!("{text}: {err}"))
    }

    #[test]
    fn parse_and_format_round_trip() {
        for text in [
            "ctrl+shift+t",
            "ctrl+pageup",
            "alt+left",
            "ctrl+comma",
            "ctrl+plus",
            "ctrl+minus",
            "ctrl+0",
            "alt+f5",
            "ctrl+alt+x",
            "f12",
            "shift+alt+up",
        ] {
            assert_eq!(chord(text).to_config_string(), text);
            // Display is the English form and reads back as well.
            assert_eq!(chord(&chord(text).to_string()), chord(text), "{text}");
        }
        assert_eq!(chord("Ctrl+Shift+T").to_config_string(), "ctrl+shift+t");
        assert_eq!(
            chord(" CTRL + SHIFT + PageUp ").to_config_string(),
            "ctrl+shift+pageup"
        );
        assert_eq!(chord("control+x"), chord("ctrl+x"));
        assert_eq!(chord("ctrl++"), chord("ctrl+plus"));
        assert_eq!(chord("ctrl+equals"), chord("ctrl+plus"));
        assert_eq!(chord("ctrl+,"), chord("ctrl+comma"));
        assert_eq!("ctrl+x".parse::<Chord>(), Ok(chord("ctrl+x")));
    }

    #[test]
    fn display_form_is_english() {
        assert_eq!(chord("ctrl+shift+t").to_string(), "Ctrl+Shift+T");
        assert_eq!(chord("alt+left").to_string(), "Alt+Left");
        assert_eq!(chord("ctrl+comma").to_string(), "Ctrl+Comma");
        assert_eq!(chord("ctrl+pagedown").to_string(), "Ctrl+PageDown");
        assert_eq!(chord("ctrl+f5").to_string(), "Ctrl+F5");
    }

    #[test]
    fn layout_symbols_are_accepted() {
        // Ctrl+# and Ctrl+< (German), Ctrl+$ ! ( : (AZERTY).
        for c in ["#", "<", "$", "!", "(", ":", "§", "\"", "~"] {
            let text = format!("ctrl+{c}");
            let parsed = chord(&text);
            assert_eq!(parsed.check_assignable(), Ok(()), "{text}");
            assert_eq!(chord(&parsed.to_config_string()), parsed, "{text}");
        }
        assert_eq!(chord("ctrl+alt+ü").to_config_string(), "ctrl+alt+ü");
        assert_eq!(chord("ctrl+shift+Ü"), chord("ctrl+shift+ü"));
        assert_eq!(chord("ctrl+shift+#"), chord("ctrl+#"));
    }

    #[test]
    fn parse_rejects_garbage() {
        assert_eq!(Chord::parse(""), Err(ParseError::Empty));
        assert_eq!(Chord::parse("   "), Err(ParseError::Empty));
        assert_eq!(Chord::parse("ctrl"), Err(ParseError::ModifierOnly));
        assert_eq!(Chord::parse("ctrl+shift"), Err(ParseError::ModifierOnly));
        assert_eq!(Chord::parse(&"ctrl+".repeat(100)), Err(ParseError::TooLong));
        for bad in [
            "ctrl+",
            "ctrl+shift+",
            "ctrl++x",
            "ctrl+ctrl+x",
            "ctrl+banana",
            "ctrl+f13",
            "ctrl+f0",
            "ctrl+ab",
            "foo+x",
            "ctrl+shift+alt",
            "ctrl+ ",
            "ctrl+\u{0}",
            "ctrl+\t",
        ] {
            assert!(Chord::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn shift_is_dropped_for_symbols_and_digits_only() {
        assert_eq!(chord("ctrl+shift+plus"), chord("ctrl+plus"));
        assert_eq!(chord("ctrl+shift+0"), chord("ctrl+0"));
        assert!(chord("ctrl+shift+t").shift);
        assert!(chord("ctrl+shift+pageup").shift);
        assert_eq!(
            Chord::new(false, true, false, ChordKey::Char('=')),
            Chord::new(false, false, false, ChordKey::Char('+'))
        );
    }

    #[test]
    fn every_character_chord_survives_format_and_parse() {
        let mut checked = 0;
        for c in (0x20u32..0x3000).filter_map(char::from_u32) {
            for bits in 0..8u8 {
                let Some(chord) = Chord::of_char(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, c)
                else {
                    continue;
                };
                let text = chord.to_config_string();
                assert_eq!(Chord::parse(&text), Ok(chord), "{c:?} {bits} -> {text:?}");
                assert_eq!(Chord::parse(&chord.to_string()), Ok(chord), "{c:?} {bits}");
                checked += 1;
            }
        }
        assert!(checked > 8 * 1000, "{checked}");
        for n in 1..=12 {
            let chord = Chord::new(true, false, false, ChordKey::Named(NamedKey::F(n)));
            assert_eq!(Chord::parse(&chord.to_config_string()), Ok(chord));
        }
    }

    #[test]
    fn reserved_chords_are_refused() {
        let reserved = |text: &str| chord(text).check_assignable();
        assert_eq!(reserved("escape"), Err(Reserved::FixedKey));
        assert_eq!(reserved("ctrl+escape"), Err(Reserved::FixedKey));
        assert_eq!(reserved("enter"), Err(Reserved::FixedKey));
        assert_eq!(reserved("ctrl+shift+enter"), Err(Reserved::FixedKey));
        assert_eq!(reserved("alt+c"), Err(Reserved::FixedKey));
        assert_eq!(reserved("tab"), Err(Reserved::NeedsModifier));
        assert_eq!(reserved("shift+tab"), Err(Reserved::NeedsModifier));
        assert_eq!(reserved("x"), Err(Reserved::NeedsModifier));
        assert_eq!(reserved("shift+x"), Err(Reserved::NeedsModifier));
        assert_eq!(reserved("left"), Err(Reserved::NeedsModifier));
        assert_eq!(reserved("ctrl+c"), Err(Reserved::ControlCode));
        assert_eq!(reserved("ctrl+bracketleft"), Err(Reserved::ControlCode));
        for text in [
            "ctrl+space",
            "ctrl+2",
            "ctrl+5",
            "ctrl+8",
            "ctrl+slash",
            "ctrl+@",
            "ctrl+^",
            "ctrl+?",
            "ctrl+backslash",
            "ctrl+bracketright",
            "ctrl+z",
        ] {
            assert_eq!(reserved(text), Err(Reserved::ControlCode), "{text}");
        }
        for text in [
            "ctrl+shift+space",
            "ctrl+alt+space",
            "ctrl+alt+2",
            "ctrl+1",
            "ctrl+9",
            "ctrl+0",
            "ctrl+#",
            "ctrl+<",
            "f5",
            "f1",
            "shift+f10",
            "ctrl+tab",
            "alt+x",
            "ctrl+shift+x",
            "ctrl+period",
            "ctrl+backspace",
            "ctrl+delete",
            "ctrl+left",
            "ctrl+right",
            "alt+left",
        ] {
            assert_eq!(reserved(text), Ok(()), "{text}");
        }
        // Not writable: built by hand, never by parsing.
        for chord in [
            Chord::new(true, false, false, ChordKey::Named(NamedKey::F(13))),
            Chord::new(true, false, false, ChordKey::Char(' ')),
            Chord::new(true, false, false, ChordKey::Char('\n')),
        ] {
            assert_eq!(chord.check_assignable(), Err(Reserved::Unwritable));
        }
        assert!(!Reserved::FixedKey.to_string().is_empty());
    }

    #[test]
    fn chord_is_stored_as_text() {
        let c = chord("ctrl+shift+t");
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(json, "\"ctrl+shift+t\"");
        assert_eq!(serde_json::from_str::<Chord>(&json).unwrap(), c);
        assert!(serde_json::from_str::<Chord>("\"ctrl+\"").is_err());
        assert!(serde_json::from_str::<Chord>("7").is_err());
    }
}
