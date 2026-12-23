// SPDX-License-Identifier: GPL-3.0-or-later
//! Translates key presses and pasted text into bytes for the shell.

use alacritty_terminal::term::TermMode;
use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{Key, Location, Modifiers};

const ESC: u8 = 0x1b;

/// The physical letter keys A..Z (US positions).
const LETTER_CODES: [(Code, char); 26] = [
    (Code::KeyA, 'a'),
    (Code::KeyB, 'b'),
    (Code::KeyC, 'c'),
    (Code::KeyD, 'd'),
    (Code::KeyE, 'e'),
    (Code::KeyF, 'f'),
    (Code::KeyG, 'g'),
    (Code::KeyH, 'h'),
    (Code::KeyI, 'i'),
    (Code::KeyJ, 'j'),
    (Code::KeyK, 'k'),
    (Code::KeyL, 'l'),
    (Code::KeyM, 'm'),
    (Code::KeyN, 'n'),
    (Code::KeyO, 'o'),
    (Code::KeyP, 'p'),
    (Code::KeyQ, 'q'),
    (Code::KeyR, 'r'),
    (Code::KeyS, 's'),
    (Code::KeyT, 't'),
    (Code::KeyU, 'u'),
    (Code::KeyV, 'v'),
    (Code::KeyW, 'w'),
    (Code::KeyX, 'x'),
    (Code::KeyY, 'y'),
    (Code::KeyZ, 'z'),
];

/// The key that shortcuts and the terminal act on.
///
/// iced reports `key` as the layout's base key, ignoring every modifier, NumLock
/// included. So:
/// * On the numeric keypad the key with modifiers (`modified_key`) is used: with
///   NumLock on, KP1 is the digit "1" and not End, and Ctrl+KP0 is Ctrl+0.
/// * With Ctrl or Alt held, a non-Latin letter on one of the keys A..Z stands for
///   the Latin letter of that key (xterm does the same), so Ctrl+С on a Cyrillic
///   layout sends ETX and Ctrl+Shift+С copies.
pub fn effective_key(
    key: Key,
    modified_key: Key,
    physical: Physical,
    location: Location,
    modifiers: Modifiers,
) -> Key {
    if location == Location::Numpad {
        return modified_key;
    }
    if modifiers.control() || modifiers.alt() {
        if let Key::Character(text) = &key {
            let mut chars = text.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                if c.is_alphabetic() && !c.is_ascii() {
                    if let Some((_, latin)) =
                        LETTER_CODES.iter().find(|(code, _)| physical == *code)
                    {
                        return Key::Character(latin.to_string().into());
                    }
                }
            }
        }
    }
    key
}

/// The final byte of the application keypad sequence of a keypad key: `ESC O p`
/// to `y` for 0 to 9, `n` for the decimal key, `k m j o` for + - * /, `M` for
/// Enter and `X` for =. `None` for every other key.
///
/// `key` is the key the press stands for (`effective_key`): the physical key alone
/// does not tell. With NumLock off the keypad sends Home, End, the arrows, Page Up/Down,
/// Insert and Delete; those keep their normal encoding (also in application keypad mode).
/// Only the keypad's characters and its Enter use the keypad sequences.
pub fn keypad_final(physical: Physical, location: Location, key: &Key) -> Option<u8> {
    let Physical::Code(code) = physical else {
        return None;
    };
    if location != Location::Numpad {
        return None;
    }
    let keypad_character = match key {
        Key::Named(named) => *named == Named::Enter,
        Key::Character(text) => text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '+' | '-' | '*' | '/' | '=')),
        Key::Unidentified => false,
    };
    if !keypad_character {
        return None;
    }
    Some(match code {
        Code::Numpad0 => b'p',
        Code::Numpad1 => b'q',
        Code::Numpad2 => b'r',
        Code::Numpad3 => b's',
        Code::Numpad4 => b't',
        Code::Numpad5 => b'u',
        Code::Numpad6 => b'v',
        Code::Numpad7 => b'w',
        Code::Numpad8 => b'x',
        Code::Numpad9 => b'y',
        Code::NumpadDecimal => b'n',
        Code::NumpadAdd => b'k',
        Code::NumpadSubtract => b'm',
        Code::NumpadMultiply => b'j',
        Code::NumpadDivide => b'o',
        Code::NumpadEnter => b'M',
        Code::NumpadEqual => b'X',
        _ => return None,
    })
}

/// A keypad key in application keypad mode (DECKPAM): `ESC O <final>`, with
/// modifiers `ESC O <m> <final>` like xterm. `None` in numeric keypad mode (the
/// key then sends what the normal encoding gives it: digits, `.`, `+`, ...).
pub fn encode_keypad(final_byte: u8, modifiers: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    if !mode.contains(TermMode::APP_KEYPAD) {
        return None;
    }
    let m = modifier_param(modifiers);
    let mut bytes = vec![ESC, b'O'];
    if m > 1 {
        bytes.extend_from_slice(m.to_string().as_bytes());
    }
    bytes.push(final_byte);
    Some(bytes)
}

/// The byte of `text` if it is exactly one C0 control character or DEL, as the
/// keyboard produces it with Ctrl (Ctrl+` = NUL, Ctrl+_ = 0x1f, Ctrl+{ = ESC).
pub fn control_char(text: Option<&str>) -> Option<u8> {
    let mut chars = text?.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_control() => Some(c as u8),
        _ => None,
    }
}

/// Text that can be sent as typed: non-empty and free of control characters.
fn printable(text: Option<&str>) -> Option<&str> {
    text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
}

/// Encodes a key press like xterm. `text` is the text produced by the keyboard
/// (taking Shift, Ctrl, Compose and dead keys into account).
pub fn encode(
    key: &Key,
    modifiers: Modifiers,
    text: Option<&str>,
    mode: TermMode,
) -> Option<Vec<u8>> {
    let text = text.filter(|t| !t.is_empty());
    match key {
        Key::Named(named) => encode_named(named, modifiers, mode, text),
        Key::Character(character) => encode_character(character, modifiers, text),
        // E.g. a dead key pressed twice ("^^" gives "^").
        Key::Unidentified => encode_text(modifiers, text),
    }
}

/// A key without a meaning of its own: its printable text, or the control code
/// that Ctrl produced.
fn encode_text(modifiers: Modifiers, text: Option<&str>) -> Option<Vec<u8>> {
    if let Some(text) = printable(text) {
        return Some(with_alt(modifiers, text.as_bytes().to_vec()));
    }
    if modifiers.control() {
        return control_char(text).map(|byte| with_alt(modifiers, vec![byte]));
    }
    None
}

/// xterm modifier value: 1 + Shift (1) + Alt (2) + Ctrl (4).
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

/// `ESC [ <final>` or `ESC O <final>`; with modifiers `ESC [ 1 ; <m> <final>`.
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

/// `ESC [ <n> ~`; with modifiers `ESC [ <n> ; <m> ~`.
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
    // A dead key followed by a named key produces the accent itself: "^" then
    // Space arrives as Space with the text "^". Text other than the key's own
    // (Space: " ") wins, unless Ctrl asks for the key's control code.
    if !modifiers.control() {
        let own_text = matches!(named, Named::Space).then_some(" ");
        if let Some(text) = printable(text).filter(|text| Some(*text) != own_text) {
            return Some(with_alt(modifiers, text.as_bytes().to_vec()));
        }
    }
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

        // Everything else (Shift, Ctrl, Caps Lock, ...) only sends the text it produces.
        _ => return encode_text(modifiers, text),
    };
    Some(bytes)
}

/// F1-F4: `ESC O P`, or with modifiers `ESC [ 1 ; <m> P`.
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
        if let Some(byte) = control.or_else(|| control_char(text)) {
            return Some(with_alt(modifiers, vec![byte]));
        }
    }
    // Produced text takes precedence (capitalisation, umlauts, compose); otherwise the key itself.
    let produced = text.unwrap_or(character);
    if produced.chars().any(char::is_control) {
        return None;
    }
    Some(with_alt(modifiers, produced.as_bytes().to_vec()))
}

/// Is `c` a control character a paste never sends? All C0 controls except tab, line feed and
/// carriage return, DEL and the C1 controls: an escape character could start a sequence that ends
/// a bracketed paste early or, without bracketed paste, act as a key (ESC, Ctrl+C, Ctrl+D).
fn dropped_from_paste(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\n' | '\r')
}

/// Prepares pasted text. Control characters are dropped in both modes (see
/// [`dropped_from_paste`]). In bracketed-paste mode the text is wrapped in the paste markers;
/// otherwise line breaks become carriage returns.
pub fn prepare_paste(text: &str, mode: TermMode) -> Vec<u8> {
    let clean: String = text.chars().filter(|&c| !dropped_from_paste(c)).collect();
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let mut bytes = b"\x1b[200~".to_vec();
        bytes.extend_from_slice(clean.as_bytes());
        bytes.extend_from_slice(b"\x1b[201~");
        bytes
    } else {
        clean.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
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
        assert_eq!(
            press(key("ü"), Modifiers::empty(), Some("ü")),
            "ü".as_bytes()
        );
    }

    #[test]
    fn control_combinations() {
        assert_eq!(press(key("c"), Modifiers::CTRL, Some("\u{3}")), [3]);
        assert_eq!(
            press(key("C"), Modifiers::CTRL | Modifiers::SHIFT, None),
            [3]
        );
        assert_eq!(press(key("d"), Modifiers::CTRL, None), [4]);
        assert_eq!(press(key("["), Modifiers::CTRL, None), [0x1b]);
        assert_eq!(press(key("\\"), Modifiers::CTRL, None), [0x1c]);
        assert_eq!(press(Key::Named(Named::Space), Modifiers::CTRL, None), [0]);
    }

    #[test]
    fn alt_prefixes_escape() {
        assert_eq!(press(key("x"), Modifiers::ALT, Some("x")), b"\x1bx");
        assert_eq!(
            press(key("b"), Modifiers::ALT | Modifiers::CTRL, None),
            [0x1b, 2]
        );
        assert_eq!(
            press(Key::Named(Named::Backspace), Modifiers::ALT, None),
            [0x1b, 0x7f]
        );
    }

    #[test]
    fn editing_keys() {
        let none = Modifiers::empty();
        assert_eq!(press(Key::Named(Named::Enter), none, None), b"\r");
        assert_eq!(press(Key::Named(Named::Backspace), none, None), [0x7f]);
        assert_eq!(press(Key::Named(Named::Tab), none, None), b"\t");
        assert_eq!(
            press(Key::Named(Named::Tab), Modifiers::SHIFT, None),
            b"\x1b[Z"
        );
        assert_eq!(press(Key::Named(Named::Escape), none, None), [0x1b]);
        assert_eq!(press(Key::Named(Named::Delete), none, None), b"\x1b[3~");
        assert_eq!(press(Key::Named(Named::PageUp), none, None), b"\x1b[5~");
    }

    #[test]
    fn arrows_and_function_keys() {
        let none = Modifiers::empty();
        assert_eq!(press(Key::Named(Named::ArrowUp), none, None), b"\x1b[A");
        let app = encode(
            &Key::Named(Named::ArrowUp),
            none,
            None,
            TermMode::APP_CURSOR,
        );
        assert_eq!(app.unwrap(), b"\x1bOA");
        assert_eq!(
            press(Key::Named(Named::ArrowRight), Modifiers::CTRL, None),
            b"\x1b[1;5C"
        );
        assert_eq!(
            press(
                Key::Named(Named::ArrowLeft),
                Modifiers::SHIFT | Modifiers::ALT,
                None
            ),
            b"\x1b[1;4D"
        );
        assert_eq!(press(Key::Named(Named::Home), none, None), b"\x1b[H");
        assert_eq!(press(Key::Named(Named::F1), none, None), b"\x1bOP");
        assert_eq!(press(Key::Named(Named::F5), none, None), b"\x1b[15~");
        assert_eq!(
            press(Key::Named(Named::F12), Modifiers::SHIFT, None),
            b"\x1b[24;2~"
        );
    }

    #[test]
    fn dead_keys_send_the_accent() {
        let none = Modifiers::empty();
        let space = Key::Named(Named::Space);
        // German layout: "^" then Space, Shift+"´" then Space.
        assert_eq!(press(space.clone(), none, Some("^")), b"^");
        assert_eq!(press(space.clone(), Modifiers::SHIFT, Some("`")), b"`");
        assert_eq!(press(space.clone(), Modifiers::ALT, Some("^")), b"\x1b^");
        // A plain space and Ctrl+Space are unchanged.
        assert_eq!(press(space.clone(), none, Some(" ")), b" ");
        assert_eq!(press(space.clone(), none, None), b" ");
        assert_eq!(press(space.clone(), Modifiers::ALT, Some(" ")), b"\x1b ");
        assert_eq!(press(space, Modifiers::CTRL, Some("^")), [0]);
        // "^^": the second press is an unidentified key with the text "^".
        assert_eq!(press(Key::Unidentified, none, Some("^")), b"^");
        assert_eq!(
            press(Key::Unidentified, Modifiers::ALT, Some("´")),
            "\x1b´".as_bytes()
        );
        assert!(encode(&Key::Unidentified, none, None, TermMode::empty()).is_none());
        assert!(encode(&Key::Unidentified, none, Some("\u{7}"), TermMode::empty()).is_none());
        // Compose / dead key on a letter: the text wins.
        assert_eq!(press(key("a"), none, Some("â")), "â".as_bytes());
    }

    #[test]
    fn control_text_is_sent() {
        // Ctrl+` (NUL) and Ctrl+Shift+- on US (Ctrl+_, readline undo).
        assert_eq!(press(key("`"), Modifiers::CTRL, Some("\0")), [0]);
        assert_eq!(
            press(key("-"), Modifiers::CTRL | Modifiers::SHIFT, Some("\u{1f}")),
            [0x1f]
        );
        assert_eq!(
            press(key("-"), Modifiers::CTRL | Modifiers::ALT, Some("\u{1f}")),
            [0x1b, 0x1f]
        );
        assert_eq!(
            press(Key::Unidentified, Modifiers::CTRL, Some("\u{1e}")),
            [0x1e]
        );
        // Without Ctrl a control character in the text is never sent.
        assert!(encode(
            &key("x"),
            Modifiers::empty(),
            Some("\u{1}"),
            TermMode::empty()
        )
        .is_none());
        // Ctrl with a key that has no control code still sends its text.
        assert_eq!(press(key("1"), Modifiers::CTRL, Some("1")), b"1");
        assert_eq!(control_char(Some("ab")), None);
        assert_eq!(control_char(Some("\u{7f}")), Some(0x7f));
    }

    fn effective(
        key: Key,
        modified: Key,
        code: Code,
        location: Location,
        modifiers: Modifiers,
    ) -> Key {
        effective_key(key, modified, Physical::Code(code), location, modifiers)
    }

    #[test]
    fn numpad_uses_the_key_with_numlock() {
        let none = Modifiers::empty();
        // NumLock on: KP1 has End as base key but is the digit "1".
        let kp1 = effective(
            Key::Named(Named::End),
            key("1"),
            Code::Numpad1,
            Location::Numpad,
            none,
        );
        assert_eq!(kp1, key("1"));
        assert_eq!(press(kp1, none, Some("1")), b"1");
        let kp5 = effective(
            Key::Unidentified,
            key("5"),
            Code::Numpad5,
            Location::Numpad,
            none,
        );
        assert_eq!(press(kp5, none, Some("5")), b"5");
        let decimal = effective(
            Key::Named(Named::Delete),
            key(","),
            Code::NumpadDecimal,
            Location::Numpad,
            none,
        );
        assert_eq!(press(decimal, none, Some(",")), b",");
        // Ctrl+KP0 is Ctrl+0 (zoom reset).
        let ctrl_kp0 = effective(
            Key::Named(Named::Insert),
            key("0"),
            Code::Numpad0,
            Location::Numpad,
            Modifiers::CTRL,
        );
        assert_eq!(ctrl_kp0, key("0"));
        // NumLock off: the navigation keys stay.
        let end = effective(
            Key::Named(Named::End),
            Key::Named(Named::End),
            Code::Numpad1,
            Location::Numpad,
            none,
        );
        assert_eq!(press(end, none, None), b"\x1b[F");
        // The normal End key is untouched.
        let end = effective(
            Key::Named(Named::End),
            key("1"),
            Code::End,
            Location::Standard,
            none,
        );
        assert_eq!(end, Key::Named(Named::End));
    }

    /// The key a keypad key stands for with NumLock on.
    fn keypad_key(code: Code) -> Key {
        match code {
            Code::NumpadEnter => Key::Named(Named::Enter),
            Code::NumpadDecimal => key("."),
            Code::NumpadAdd => key("+"),
            Code::NumpadSubtract => key("-"),
            Code::NumpadMultiply => key("*"),
            Code::NumpadDivide => key("/"),
            Code::NumpadEqual => key("="),
            Code::Numpad0 => key("0"),
            Code::Numpad1 => key("1"),
            Code::Numpad2 => key("2"),
            Code::Numpad3 => key("3"),
            Code::Numpad4 => key("4"),
            Code::Numpad5 => key("5"),
            Code::Numpad6 => key("6"),
            Code::Numpad7 => key("7"),
            Code::Numpad8 => key("8"),
            Code::Numpad9 => key("9"),
            _ => Key::Unidentified,
        }
    }

    fn keypad(
        code: Code,
        location: Location,
        modifiers: Modifiers,
        mode: TermMode,
    ) -> Option<Vec<u8>> {
        keypad_final(Physical::Code(code), location, &keypad_key(code))
            .and_then(|f| encode_keypad(f, modifiers, mode))
    }

    #[test]
    fn keypad_navigation_keys_of_a_numlock_off_keypad_keep_their_normal_encoding() {
        let app = TermMode::APP_KEYPAD;
        let none = Modifiers::empty();
        // NumLock off: KP7 is Home, KP1 End, KP8 Up, KP9 Page Up, KP0 Insert, KP Decimal Delete.
        for (code, named) in [
            (Code::Numpad7, Named::Home),
            (Code::Numpad1, Named::End),
            (Code::Numpad8, Named::ArrowUp),
            (Code::Numpad2, Named::ArrowDown),
            (Code::Numpad4, Named::ArrowLeft),
            (Code::Numpad6, Named::ArrowRight),
            (Code::Numpad9, Named::PageUp),
            (Code::Numpad3, Named::PageDown),
            (Code::Numpad0, Named::Insert),
            (Code::NumpadDecimal, Named::Delete),
        ] {
            let logical = Key::Named(named);
            assert_eq!(
                keypad_final(Physical::Code(code), Location::Numpad, &logical),
                None,
                "{code:?} as {named:?}"
            );
            // The same press with NumLock on is a keypad key of the application keypad.
            assert!(
                keypad(code, Location::Numpad, none, app).is_some(),
                "{code:?}"
            );
        }
        // KP Enter and the operators stay keypad keys whatever NumLock says.
        assert_eq!(
            keypad_final(
                Physical::Code(Code::NumpadEnter),
                Location::Numpad,
                &Key::Named(Named::Enter)
            ),
            Some(b'M')
        );
        assert_eq!(
            keypad_final(Physical::Code(Code::NumpadAdd), Location::Numpad, &key("+")),
            Some(b'k')
        );
        // The key then reaches the normal encoding.
        assert_eq!(
            encode(&Key::Named(Named::Home), none, None, app),
            Some(b"\x1b[H".to_vec())
        );
        assert_eq!(
            encode(&Key::Named(Named::PageUp), none, None, app),
            Some(b"\x1b[5~".to_vec())
        );
    }

    #[test]
    fn application_keypad_sends_ss3_sequences() {
        let none = Modifiers::empty();
        let app = TermMode::APP_KEYPAD;
        let digits = [
            Code::Numpad0,
            Code::Numpad1,
            Code::Numpad2,
            Code::Numpad3,
            Code::Numpad4,
            Code::Numpad5,
            Code::Numpad6,
            Code::Numpad7,
            Code::Numpad8,
            Code::Numpad9,
        ];
        for (n, code) in digits.into_iter().enumerate() {
            let expected = vec![ESC, b'O', b'p' + n as u8];
            assert_eq!(
                keypad(code, Location::Numpad, none, app),
                Some(expected),
                "KP{n}"
            );
        }
        for (code, last) in [
            (Code::NumpadDecimal, 'n'),
            (Code::NumpadAdd, 'k'),
            (Code::NumpadSubtract, 'm'),
            (Code::NumpadMultiply, 'j'),
            (Code::NumpadDivide, 'o'),
            (Code::NumpadEnter, 'M'),
            (Code::NumpadEqual, 'X'),
        ] {
            assert_eq!(
                keypad(code, Location::Numpad, none, app),
                Some(format!("\x1bO{last}").into_bytes()),
                "{code:?}"
            );
        }
        // Modifiers go in front of the final byte, as in xterm.
        assert_eq!(
            keypad(Code::Numpad5, Location::Numpad, Modifiers::SHIFT, app),
            Some(b"\x1bO2u".to_vec())
        );
        assert_eq!(
            keypad(Code::NumpadEnter, Location::Numpad, Modifiers::CTRL, app),
            Some(b"\x1bO5M".to_vec())
        );
    }

    #[test]
    fn numeric_keypad_keeps_the_plain_characters() {
        let none = Modifiers::empty();
        // Without DECKPAM the keypad is not special: the normal encoding applies.
        for mode in [
            TermMode::empty(),
            TermMode::APP_CURSOR | TermMode::ALT_SCREEN,
        ] {
            assert_eq!(keypad(Code::Numpad7, Location::Numpad, none, mode), None);
            assert_eq!(
                keypad(Code::NumpadEnter, Location::Numpad, none, mode),
                None
            );
        }
        assert_eq!(press(key("7"), none, Some("7")), b"7");
        assert_eq!(press(Key::Named(Named::Enter), none, Some("\r")), b"\r");
        assert_eq!(press(key("+"), none, Some("+")), b"+");
    }

    #[test]
    fn only_keypad_keys_are_application_keys() {
        let app = TermMode::APP_KEYPAD;
        let none = Modifiers::empty();
        // The same codes elsewhere (never reported by a real keyboard, but a layout may
        // map the main keys' location oddly) and the rest of the keyboard.
        assert_eq!(keypad(Code::Numpad1, Location::Standard, none, app), None);
        assert_eq!(keypad(Code::Digit1, Location::Standard, none, app), None);
        assert_eq!(keypad(Code::Enter, Location::Standard, none, app), None);
        assert_eq!(keypad(Code::NumpadComma, Location::Numpad, none, app), None);
        assert_eq!(
            keypad_final(
                Physical::Unidentified(iced::keyboard::key::NativeCode::Unidentified),
                Location::Numpad,
                &key("5")
            ),
            None
        );
    }

    #[test]
    fn non_latin_letters_use_the_physical_key_with_ctrl_or_alt() {
        let es = || key("с"); // Cyrillic es on the C key
        let ctrl_c = effective(es(), es(), Code::KeyC, Location::Standard, Modifiers::CTRL);
        assert_eq!(ctrl_c, key("c"));
        assert_eq!(press(ctrl_c, Modifiers::CTRL, Some("с")), [3]);
        assert_eq!(
            effective(es(), es(), Code::KeyC, Location::Standard, Modifiers::ALT),
            key("c")
        );
        // Typing is unchanged, and Latin or non-letter keys are never replaced.
        assert_eq!(
            effective(
                es(),
                es(),
                Code::KeyC,
                Location::Standard,
                Modifiers::empty()
            ),
            es()
        );
        assert_eq!(
            effective(
                key("q"),
                key("q"),
                Code::KeyA,
                Location::Standard,
                Modifiers::CTRL
            ),
            key("q")
        );
        assert_eq!(
            effective(
                key("ü"),
                key("ü"),
                Code::BracketLeft,
                Location::Standard,
                Modifiers::CTRL
            ),
            key("ü")
        );
        // Alt still sends the typed letter.
        let alt = effective(es(), es(), Code::KeyC, Location::Standard, Modifiers::ALT);
        assert_eq!(press(alt, Modifiers::ALT, Some("с")), "\x1bс".as_bytes());
    }

    #[test]
    fn modifier_keys_alone_send_nothing() {
        let none = Modifiers::empty();
        assert!(encode(&Key::Named(Named::Shift), none, None, TermMode::empty()).is_none());
        assert!(encode(
            &Key::Named(Named::Control),
            Modifiers::CTRL,
            None,
            TermMode::empty()
        )
        .is_none());
    }

    #[test]
    fn paste_plain_and_bracketed() {
        assert_eq!(prepare_paste("a\nb\r\nc", TermMode::empty()), b"a\rb\rc");
        let bracketed = prepare_paste("x\x1b[201~y\nz", TermMode::BRACKETED_PASTE);
        assert_eq!(bracketed, b"\x1b[200~x[201~y\nz\x1b[201~");
    }

    #[test]
    fn a_paste_never_sends_control_characters_in_either_mode() {
        let text = "a\x1b[2J\x03b\x04\x7f\u{9b}31m\x08\tc\r\nd";
        // Without bracketed paste ESC, Ctrl+C, Ctrl+D, DEL, CSI and backspace would act as keys.
        assert_eq!(prepare_paste(text, TermMode::empty()), b"a[2Jb31m\tc\rd");
        assert_eq!(
            prepare_paste(text, TermMode::BRACKETED_PASTE),
            b"\x1b[200~a[2Jb31m\tc\r\nd\x1b[201~"
        );
        // Text without controls (umlauts, CJK, emoji) is untouched.
        let plain = "grüße 日本 🦀";
        assert_eq!(prepare_paste(plain, TermMode::empty()), plain.as_bytes());
    }
}
