// SPDX-License-Identifier: GPL-3.0-or-later
//! Keys in the kitty keyboard protocol (`kitty_keys.rs`): any key, modifiers, event type,
//! typed text and flags. Without flags every key keeps its classic bytes; with them every
//! sequence is well formed and reads back to the key's modifiers and event type, and its
//! text never carries a control character.

use alacritty_terminal::term::TermMode;
use iced::keyboard::key::{Code, Named, NativeCode, Physical};
use iced::keyboard::{Key, Location, Modifiers};

use crate::kitty_keys::{self, Encoded, Kind, Stroke};

/// Keys of every class (text, Enter/Tab/Backspace, Escape, functional, modifiers, locks,
/// keys without a number).
const NAMED: [Named; 24] = [
    Named::Enter,
    Named::Tab,
    Named::Backspace,
    Named::Escape,
    Named::Space,
    Named::ArrowUp,
    Named::Home,
    Named::End,
    Named::Insert,
    Named::Delete,
    Named::PageDown,
    Named::F1,
    Named::F3,
    Named::F12,
    Named::F13,
    Named::F35,
    Named::PrintScreen,
    Named::MediaPlay,
    Named::Shift,
    Named::Control,
    Named::CapsLock,
    Named::AltGraph,
    Named::Clear,
    Named::Help,
];

/// Where keys are: letters, a digit, the keypad, nothing known.
const CODES: [Code; 12] = [
    Code::KeyA,
    Code::KeyC,
    Code::Digit1,
    Code::Slash,
    Code::Numpad0,
    Code::Numpad5,
    Code::NumpadDecimal,
    Code::NumpadEnter,
    Code::NumpadAdd,
    Code::NumpadComma,
    Code::ShiftRight,
    Code::Fn,
];

/// A key from a byte and the text: a named key, or a character key from the text's first
/// character (also more than one character, or a control character).
fn key(byte: u8, text: &str) -> Key {
    match usize::from(byte) {
        n if n < NAMED.len() => Key::Named(NAMED[n]),
        n if n < NAMED.len() + 4 => {
            let mut chars = text.chars();
            match (n - NAMED.len(), chars.next()) {
                (0, Some(c)) => Key::Character(c.to_string().into()),
                (1, Some(c)) => Key::Character(c.to_uppercase().collect::<String>().into()),
                (2, _) => Key::Character(text.chars().take(3).collect::<String>().into()),
                _ => Key::Character("a".into()),
            }
        }
        _ => Key::Unidentified,
    }
}

/// The protocol's flags as terminal modes, with some other modes.
fn mode(byte: u8) -> TermMode {
    let mut mode = TermMode::empty();
    for (bit, flag) in [
        (1, TermMode::DISAMBIGUATE_ESC_CODES),
        (2, TermMode::REPORT_EVENT_TYPES),
        (4, TermMode::REPORT_ALTERNATE_KEYS),
        (8, TermMode::REPORT_ALL_KEYS_AS_ESC),
        (16, TermMode::REPORT_ASSOCIATED_TEXT),
        (32, TermMode::APP_CURSOR),
        (64, TermMode::APP_KEYPAD),
        (128, TermMode::ALT_SCREEN),
    ] {
        if byte & bit != 0 {
            mode |= flag;
        }
    }
    mode
}

/// Input: key, modified key and position, modifiers and event type, modes, then the typed
/// text (UTF-8).
pub fn kitty_keys(data: &[u8]) {
    let [key_byte, place, held, modes, rest @ ..] = data else {
        return;
    };
    let Ok(text) = std::str::from_utf8(rest) else {
        return;
    };
    let text: String = text.chars().take(16).collect();
    let key = key(*key_byte, &text);
    let modified_key = match place & 3 {
        0 => key.clone(),
        1 => Key::Character(text.chars().rev().take(1).collect::<String>().into()),
        2 => Key::Named(NAMED[usize::from(place >> 2) % NAMED.len()]),
        _ => Key::Unidentified,
    };
    let physical = match usize::from(place >> 4) {
        n if n < CODES.len() => Physical::Code(CODES[n]),
        _ => Physical::Unidentified(NativeCode::Unidentified),
    };
    let location = match (place >> 2) & 3 {
        0 => Location::Standard,
        1 => Location::Left,
        2 => Location::Right,
        _ => Location::Numpad,
    };
    let mut modifiers = Modifiers::empty();
    for (bit, modifier) in [
        (1, Modifiers::SHIFT),
        (2, Modifiers::ALT),
        (4, Modifiers::CTRL),
        (8, Modifiers::LOGO),
    ] {
        if held & bit != 0 {
            modifiers |= modifier;
        }
    }
    let kind = match (held >> 4) % 3 {
        0 => Kind::Press,
        1 => Kind::Repeat,
        _ => Kind::Release,
    };
    let stroke = Stroke {
        key,
        modified_key,
        physical,
        location,
        modifiers,
        text: (held & 0x40 != 0).then_some(text),
        kind,
    };
    let mode = mode(*modes);
    let flags = kitty_keys::flags(mode);
    let encoded = kitty_keys::encode(&stroke, mode);
    let events = flags & 2 != 0;
    match encoded {
        Encoded::Legacy => {
            assert!(
                kind != Kind::Release,
                "a release has no classic bytes: {stroke:?}"
            );
        }
        Encoded::Nothing => {
            assert!(
                flags != 0 || kind == Kind::Release,
                "a press without flags must keep its classic bytes: {stroke:?}"
            );
        }
        Encoded::Bytes(bytes) => {
            assert!(flags != 0, "a sequence without flags: {stroke:?}");
            assert!(
                kind != Kind::Release || events,
                "a release nobody asked for: {stroke:?}"
            );
            let (mods, event, text) = read_back(&bytes);
            let expected_mods = 1
                + u32::from(modifiers.shift())
                + 2 * u32::from(modifiers.alt())
                + 4 * u32::from(modifiers.control())
                + 8 * u32::from(modifiers.logo());
            assert_eq!(mods, expected_mods, "modifiers of {bytes:?}");
            let expected_event = match kind {
                Kind::Press => 1,
                Kind::Repeat if events => 2,
                Kind::Repeat => 1,
                Kind::Release => 3,
            };
            assert_eq!(event, expected_event, "event type of {bytes:?}");
            assert!(
                text.iter()
                    .all(|&point| char::from_u32(point).is_some_and(|c| !c.is_control())),
                "a control character in the text of {bytes:?}"
            );
            assert!(
                text.is_empty() || flags & 24 == 24,
                "text without flags 8 and 16: {bytes:?}"
            );
        }
    }
}

/// Reads `CSI number[:shifted[:base]] [; mods[:event]] [; text] trailer` back: modifiers,
/// event type and text code points. Panics on anything else.
fn read_back(bytes: &[u8]) -> (u32, u32, Vec<u32>) {
    let text = std::str::from_utf8(bytes).expect("ASCII");
    assert!(text.is_ascii(), "not ASCII: {text:?}");
    let body = text.strip_prefix("\x1b[").expect("a CSI");
    let trailer = body.chars().last().expect("a final byte");
    assert!(
        matches!(
            trailer,
            'u' | '~' | 'A' | 'B' | 'C' | 'D' | 'H' | 'F' | 'P' | 'Q' | 'S'
        ),
        "final byte {trailer:?}"
    );
    let body = &body[..body.len() - 1];
    assert!(
        body.chars()
            .all(|c| c.is_ascii_digit() || c == ';' || c == ':'),
        "parameters {body:?}"
    );
    let fields: Vec<&str> = body.split(';').collect();
    assert!(fields.len() <= 3, "too many fields: {body:?}");
    let number = |field: &str| -> u32 {
        if field.is_empty() {
            1
        } else {
            field.parse().expect("a number")
        }
    };
    let keys: Vec<&str> = fields[0].split(':').collect();
    assert!(keys.len() <= 3, "too many key fields: {body:?}");
    let code = number(keys[0]);
    assert!(code > 0, "key code 0: {body:?}");
    if trailer != 'u' && trailer != '~' {
        assert_eq!(code, 1, "a letter key with a number: {body:?}");
    }
    let (mods, event) = match fields.get(1) {
        Some(second) => {
            let parts: Vec<&str> = second.split(':').collect();
            assert!(parts.len() <= 2, "too many modifier fields: {body:?}");
            let event = parts.get(1).map_or(1, |event| number(event));
            assert!((1..=3).contains(&event), "event type {event}");
            (number(parts[0]), event)
        }
        None => (1, 1),
    };
    let text = fields
        .get(2)
        .map(|points| points.split(':').map(number).collect())
        .unwrap_or_default();
    (mods, event, text)
}
