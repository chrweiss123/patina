// SPDX-License-Identifier: GPL-3.0-or-later
//! Übersetzt Tastendrücke und Einfügetext in Bytes für die Shell.

use alacritty_terminal::term::TermMode;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

const ESC: u8 = 0x1b;

/// Kodiert einen Tastendruck wie xterm. `text` ist der von der Tastatur erzeugte Text
/// (berücksichtigt Umschalt, Compose und Tottasten).
pub fn encode(key: &Key, modifiers: Modifiers, text: Option<&str>, mode: TermMode) -> Option<Vec<u8>> {
    let bytes = match key {
        Key::Named(named) => encode_named(named, modifiers, mode, text)?,
        Key::Character(character) => encode_character(character, modifiers, text)?,
        Key::Unidentified => return None,
    };
    Some(bytes)
}

/// xterm-Modifikatorwert: 1 + Shift (1) + Alt (2) + Strg (4).
fn modifier_param(modifiers: Modifiers) -> u8 {
    1 + u8::from(modifiers.shift())
        + 2 * u8::from(modifiers.alt())
        + 4 * u8::from(modifiers.control())
}

fn with_alt(modifiers: Modifiers, mut bytes: Vec<u8>) -> Vec<u8> {
    if modifiers.alt() {
        bytes.insert(0, ESC);
    }
    bytes
}

/// `ESC [ <final>` bzw. `ESC O <final>`; mit Modifikatoren `ESC [ 1 ; <m> <final>`.
fn cursor_sequence(final_byte: char, modifiers: Modifiers, application: bool) -> Vec<u8> {
    let m = modifier_param(modifiers);
    if m > 1 {
        format!("\x1b[1;{m}{final_byte}").into_bytes()
    } else if application {
        format!("\x1bO{final_byte}").into_bytes()
    } else {
        format!("\x1b[{final_byte}").into_bytes()
    }
}

/// `ESC [ <n> ~`; mit Modifikatoren `ESC [ <n> ; <m> ~`.
fn tilde_sequence(number: u8, modifiers: Modifiers) -> Vec<u8> {
    let m = modifier_param(modifiers);
    if m > 1 {
        format!("\x1b[{number};{m}~").into_bytes()
    } else {
        format!("\x1b[{number}~").into_bytes()
    }
}

fn encode_named(
    named: &Named,
    modifiers: Modifiers,
    mode: TermMode,
    text: Option<&str>,
) -> Option<Vec<u8>> {
    let application = mode.contains(TermMode::APP_CURSOR);
    let bytes = match named {
        Named::Enter => with_alt(modifiers, vec![b'\r']),
        Named::Escape => with_alt(modifiers, vec![ESC]),
        Named::Backspace => {
            let byte = if modifiers.control() { 0x08 } else { 0x7f };
            with_alt(modifiers, vec![byte])
        }
        Named::Tab if modifiers.shift() => b"\x1b[Z".to_vec(),
        Named::Tab => with_alt(modifiers, vec![b'\t']),
        Named::Space if modifiers.control() => with_alt(modifiers, vec![0]),
        Named::Space => with_alt(modifiers, vec![b' ']),

        Named::ArrowUp => cursor_sequence('A', modifiers, application),
        Named::ArrowDown => cursor_sequence('B', modifiers, application),
        Named::ArrowRight => cursor_sequence('C', modifiers, application),
        Named::ArrowLeft => cursor_sequence('D', modifiers, application),
        Named::Home => cursor_sequence('H', modifiers, application),
        Named::End => cursor_sequence('F', modifiers, application),

        Named::Insert => tilde_sequence(2, modifiers),
        Named::Delete => tilde_sequence(3, modifiers),
        Named::PageUp => tilde_sequence(5, modifiers),
        Named::PageDown => tilde_sequence(6, modifiers),

        Named::F1 => function_low('P', modifiers),
        Named::F2 => function_low('Q', modifiers),
        Named::F3 => function_low('R', modifiers),
        Named::F4 => function_low('S', modifiers),
        Named::F5 => tilde_sequence(15, modifiers),
        Named::F6 => tilde_sequence(17, modifiers),
        Named::F7 => tilde_sequence(18, modifiers),
        Named::F8 => tilde_sequence(19, modifiers),
        Named::F9 => tilde_sequence(20, modifiers),
        Named::F10 => tilde_sequence(21, modifiers),
        Named::F11 => tilde_sequence(23, modifiers),
        Named::F12 => tilde_sequence(24, modifiers),

        // Alles andere (Shift, Strg, Feststelltaste …) erzeugt keine Zeichen;
        // Zifferblock u. Ä. liefert Text.
        _ => return text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
            .map(|t| with_alt(modifiers, t.as_bytes().to_vec())),
    };
    Some(bytes)
}

/// F1–F4: `ESC O P` bzw. mit Modifikatoren `ESC [ 1 ; <m> P`.
fn function_low(final_byte: char, modifiers: Modifiers) -> Vec<u8> {
    let m = modifier_param(modifiers);
    if m > 1 {
        format!("\x1b[1;{m}{final_byte}").into_bytes()
    } else {
        format!("\x1bO{final_byte}").into_bytes()
    }
}

fn encode_character(character: &str, modifiers: Modifiers, text: Option<&str>) -> Option<Vec<u8>> {
    if modifiers.control() {
        let first = character.chars().next()?;
        let control = match first.to_ascii_lowercase() {
            letter @ 'a'..='z' => Some(letter as u8 - b'a' + 1),
            '@' | '2' => Some(0),
            '[' | '3' => Some(0x1b),
            '\\' | '4' => Some(0x1c),
            ']' | '5' => Some(0x1d),
            '^' | '6' => Some(0x1e),
            '_' | '/' | '7' => Some(0x1f),
            '?' | '8' => Some(0x7f),
            _ => None,
        };
        if let Some(byte) = control {
            return Some(with_alt(modifiers, vec![byte]));
        }
    }
    // Erzeugter Text hat Vorrang (Großschreibung, Umlaute, Compose); sonst die Taste selbst.
    let produced = text.filter(|t| !t.is_empty()).unwrap_or(character);
    if produced.chars().any(char::is_control) {
        return None;
    }
    Some(with_alt(modifiers, produced.as_bytes().to_vec()))
}

/// Bereitet Einfügetext auf. Mit Bracketed-Paste-Modus wird der Text eingerahmt
/// und von Escape-Zeichen befreit (verhindert das vorzeitige Beenden des Einfügens
/// durch eingeschmuggelte Sequenzen); sonst werden Zeilenumbrüche zu Wagenrückläufen.
pub fn prepare_paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let clean: String = text.chars().filter(|&c| c != '\x1b' && c != '\x03').collect();
        let mut bytes = b"\x1b[200~".to_vec();
        bytes.extend_from_slice(clean.as_bytes());
        bytes.extend_from_slice(b"\x1b[201~");
        bytes
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(c: &str) -> Key {
        Key::Character(c.into())
    }

    fn press(key: Key, modifiers: Modifiers, text: Option<&str>) -> Vec<u8> {
        encode(&key, modifiers, text, TermMode::empty()).unwrap()
    }

    #[test]
    fn plain_and_shifted_text() {
        assert_eq!(press(key("a"), Modifiers::empty(), Some("a")), b"a");
        assert_eq!(press(key("a"), Modifiers::SHIFT, Some("A")), b"A");
        assert_eq!(press(key("ü"), Modifiers::empty(), Some("ü")), "ü".as_bytes());
    }

    #[test]
    fn control_combinations() {
        assert_eq!(press(key("c"), Modifiers::CTRL, Some("\u{3}")), [3]);
        assert_eq!(press(key("C"), Modifiers::CTRL | Modifiers::SHIFT, None), [3]);
        assert_eq!(press(key("d"), Modifiers::CTRL, None), [4]);
        assert_eq!(press(key("["), Modifiers::CTRL, None), [0x1b]);
        assert_eq!(press(key("\\"), Modifiers::CTRL, None), [0x1c]);
        assert_eq!(press(Key::Named(Named::Space), Modifiers::CTRL, None), [0]);
    }

    #[test]
    fn alt_prefixes_escape() {
        assert_eq!(press(key("x"), Modifiers::ALT, Some("x")), b"\x1bx");
        assert_eq!(press(key("b"), Modifiers::ALT | Modifiers::CTRL, None), [0x1b, 2]);
        assert_eq!(press(Key::Named(Named::Backspace), Modifiers::ALT, None), [0x1b, 0x7f]);
    }

    #[test]
    fn editing_keys() {
        let none = Modifiers::empty();
        assert_eq!(press(Key::Named(Named::Enter), none, None), b"\r");
        assert_eq!(press(Key::Named(Named::Backspace), none, None), [0x7f]);
        assert_eq!(press(Key::Named(Named::Tab), none, None), b"\t");
        assert_eq!(press(Key::Named(Named::Tab), Modifiers::SHIFT, None), b"\x1b[Z");
        assert_eq!(press(Key::Named(Named::Escape), none, None), [0x1b]);
        assert_eq!(press(Key::Named(Named::Delete), none, None), b"\x1b[3~");
        assert_eq!(press(Key::Named(Named::PageUp), none, None), b"\x1b[5~");
    }

    #[test]
    fn arrows_and_function_keys() {
        let none = Modifiers::empty();
        assert_eq!(press(Key::Named(Named::ArrowUp), none, None), b"\x1b[A");
        let app = encode(&Key::Named(Named::ArrowUp), none, None, TermMode::APP_CURSOR);
        assert_eq!(app.unwrap(), b"\x1bOA");
        assert_eq!(press(Key::Named(Named::ArrowRight), Modifiers::CTRL, None), b"\x1b[1;5C");
        assert_eq!(press(Key::Named(Named::ArrowLeft), Modifiers::SHIFT | Modifiers::ALT, None), b"\x1b[1;4D");
        assert_eq!(press(Key::Named(Named::Home), none, None), b"\x1b[H");
        assert_eq!(press(Key::Named(Named::F1), none, None), b"\x1bOP");
        assert_eq!(press(Key::Named(Named::F5), none, None), b"\x1b[15~");
        assert_eq!(press(Key::Named(Named::F12), Modifiers::SHIFT, None), b"\x1b[24;2~");
    }

    #[test]
    fn modifier_keys_alone_send_nothing() {
        let none = Modifiers::empty();
        assert!(encode(&Key::Named(Named::Shift), none, None, TermMode::empty()).is_none());
        assert!(encode(&Key::Named(Named::Control), Modifiers::CTRL, None, TermMode::empty()).is_none());
    }

    #[test]
    fn paste_plain_and_bracketed() {
        assert_eq!(prepare_paste("a\nb\r\nc", TermMode::empty()), b"a\rb\rc");
        let bracketed = prepare_paste("x\x1b[201~y\nz", TermMode::BRACKETED_PASTE);
        assert_eq!(bracketed, b"\x1b[200~x[201~y\nz\x1b[201~");
    }
}
