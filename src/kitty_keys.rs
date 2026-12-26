// SPDX-License-Identifier: GPL-3.0-or-later
//! Keys in the kitty keyboard protocol (<https://sw.kovidgoyal.net/kitty/keyboard-protocol/>),
//! for programs that ask for it.
//!
//! A program pushes the enhancements it wants (`CSI > flags u`); the terminal core keeps them
//! per screen and shows the active ones in its mode (see `kbd_guard.rs` for the limit on the
//! stack). Without any of them every key is encoded as before (`keys.rs`, the xterm way): this
//! module then answers [`Encoded::Legacy`] for every press and repeat and [`Encoded::Nothing`]
//! for every release. With them, [`encode`] gives the bytes the protocol prescribes where they
//! differ, and `Legacy` where the protocol keeps the old bytes.
//!
//! The flags: 1 disambiguate escape codes, 2 report event types (repeat, release), 4 report
//! alternate keys (shifted, base layout), 8 report all keys as escape codes, 16 report the
//! associated text (with 8). Modifiers: Shift, Alt, Ctrl and Super (the toolkit does not tell
//! Caps Lock or Num Lock, so they are never reported). The text field never carries a control
//! character.

use alacritty_terminal::term::TermMode;
use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{Key, Location, Modifiers};

/// A key event as the protocol needs it (the raw event, before Patina's own key handling).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stroke {
    /// The key of the layout, without modifiers (not `keys::effective_key`).
    pub key: Key,
    /// The key with the modifiers applied except Ctrl (the shifted key).
    pub modified_key: Key,
    /// Where the key is: gives the key of the base (US) layout and the keypad keys.
    pub physical: Physical,
    pub location: Location,
    pub modifiers: Modifiers,
    /// The text the key produced (press and repeat).
    pub text: Option<String>,
    pub kind: Kind,
}

/// What happened to the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Press,
    Repeat,
    Release,
}

/// What a pane's program gets for a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Encoded {
    /// The bytes of the classic (xterm) encoding, exactly as without the protocol.
    Legacy,
    /// These bytes instead.
    Bytes(Vec<u8>),
    /// Nothing (a release the program did not ask for).
    Nothing,
}

const DISAMBIGUATE: u8 = 1;
const EVENT_TYPES: u8 = 2;
const ALTERNATES: u8 = 4;
const ALL_KEYS: u8 = 8;
const TEXT: u8 = 16;

/// The protocol's flags active in `mode` (0: none, the classic encoding).
pub fn flags(mode: TermMode) -> u8 {
    [
        (TermMode::DISAMBIGUATE_ESC_CODES, DISAMBIGUATE),
        (TermMode::REPORT_EVENT_TYPES, EVENT_TYPES),
        (TermMode::REPORT_ALTERNATE_KEYS, ALTERNATES),
        (TermMode::REPORT_ALL_KEYS_AS_ESC, ALL_KEYS),
        (TermMode::REPORT_ASSOCIATED_TEXT, TEXT),
    ]
    .into_iter()
    .filter(|(mode_flag, _)| mode.contains(*mode_flag))
    .fold(0, |flags, (_, flag)| flags | flag)
}

/// What kind of key a stroke is, for the rules of the protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// A key that types its character: the code is the unshifted key of the layout.
    Text(u32),
    /// Enter, Tab and Backspace (13, 9, 127): classic bytes unless modified or flag 8.
    Basic(u32),
    /// Escape (27).
    Escape,
    /// A key without text in `CSI number ; mods trailer` form (`CSI 1;mods A` for the arrows,
    /// `CSI 3;mods ~` for Delete, `CSI 57376;mods u` for F13); with flag 1 always in that form
    /// (`CSI A` also in application cursor mode, `CSI P` for F1).
    Function(u32, u8),
    /// A keypad key: its code, and whether it types a character (Num Lock on).
    Keypad(u32, bool),
    /// The keypad's Enter (57414), treated like Enter.
    KeypadEnter,
    /// A modifier or lock key: reported only with flag 8.
    Modifier(u32),
}

/// The protocol's modifier value: 1 + Shift 1, Alt 2, Ctrl 4, Super 8.
fn modifier_value(modifiers: Modifiers) -> u32 {
    1 + u32::from(modifiers.shift())
        + 2 * u32::from(modifiers.alt())
        + 4 * u32::from(modifiers.control())
        + 8 * u32::from(modifiers.logo())
}

/// The bytes for `stroke` in a pane whose terminal is in `mode` (see the module description).
pub fn encode(stroke: &Stroke, mode: TermMode) -> Encoded {
    let flags = flags(mode);
    let events = flags & EVENT_TYPES != 0;
    let all = flags & ALL_KEYS != 0;
    let disambiguate = flags & DISAMBIGUATE != 0;
    // A repeat without event types is a press like before.
    let kind = match stroke.kind {
        Kind::Repeat if !events => Kind::Press,
        kind => kind,
    };
    if kind == Kind::Release && !events {
        return Encoded::Nothing;
    }
    if flags == 0 {
        return Encoded::Legacy;
    }
    let Some(class) = classify(stroke) else {
        // A key the protocol has no number for (a dead key, an unknown key): its text as before.
        return if kind == Kind::Release {
            Encoded::Nothing
        } else {
            Encoded::Legacy
        };
    };
    let mods = modifier_value(stroke.modifiers);
    // Modifiers that change what a text key means (Shift only gives the other character).
    let chorded = stroke.modifiers.control() || stroke.modifiers.alt() || stroke.modifiers.logo();
    // The event type has to be told (a repeat or a release): only escape codes can.
    let typed_event = events && kind != Kind::Press;
    let escape = match class {
        Class::Text(_) => all || (disambiguate && chorded) || kind == Kind::Release,
        Class::Basic(_) | Class::KeypadEnter => {
            if kind == Kind::Release {
                // So that `reset` can still be typed after a program left its flags behind.
                all
            } else {
                all || (disambiguate && mods > 1)
            }
        }
        Class::Escape => all || disambiguate || typed_event,
        Class::Function(..) => all || disambiguate || typed_event,
        Class::Keypad(_, true) => all || (disambiguate && chorded) || kind == Kind::Release,
        Class::Keypad(_, false) => all || disambiguate || typed_event,
        Class::Modifier(_) => all,
    };
    if !escape {
        return if kind == Kind::Release {
            Encoded::Nothing
        } else {
            Encoded::Legacy
        };
    }
    let (number, trailer) = match class {
        Class::Text(code) | Class::Basic(code) | Class::Modifier(code) | Class::Keypad(code, _) => {
            (code, b'u')
        }
        Class::KeypadEnter => (57414, b'u'),
        Class::Escape => (27, b'u'),
        Class::Function(number, trailer) => (number, trailer),
    };
    let alternates = match class {
        Class::Text(code) if flags & ALTERNATES != 0 => alternate_keys(stroke, code),
        _ => (None, None),
    };
    // The text a key typed, as code points (never on a release, never a control character).
    let text: Vec<u32> = match class {
        Class::Text(_) | Class::Keypad(_, true)
            if all && flags & TEXT != 0 && kind != Kind::Release =>
        {
            stroke
                .text
                .as_deref()
                .filter(|text| !text.chars().any(char::is_control))
                .map(|text| text.chars().map(u32::from).collect())
                .unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let event = match kind {
        Kind::Press => 1,
        Kind::Repeat => 2,
        Kind::Release => 3,
    };
    Encoded::Bytes(sequence(
        number,
        alternates,
        mods,
        typed_event.then_some(event),
        &text,
        trailer,
    ))
}

/// `CSI number[:shifted[:base]] [; mods[:event]] [; text] trailer`, leaving out what the
/// protocol lets go (the number 1 of `CSI 1;mods A` when nothing follows, the modifiers when
/// there are none, no event type and no text).
fn sequence(
    number: u32,
    (shifted, base): (Option<u32>, Option<u32>),
    mods: u32,
    event: Option<u32>,
    text: &[u32],
    trailer: u8,
) -> Vec<u8> {
    let alternates = shifted.is_some() || base.is_some();
    let second = mods > 1 || event.is_some();
    let third = !text.is_empty();
    let mut out = String::from("\x1b[");
    if number != 1 || alternates || second || third {
        out += &number.to_string();
    }
    if alternates {
        out.push(':');
        if let Some(shifted) = shifted {
            out += &shifted.to_string();
        }
        if let Some(base) = base {
            out.push(':');
            out += &base.to_string();
        }
    }
    if second || third {
        out.push(';');
        if second {
            out += &mods.to_string();
        }
        if let Some(event) = event {
            out.push(':');
            out += &event.to_string();
        }
    }
    if third {
        let points: Vec<String> = text.iter().map(u32::to_string).collect();
        out.push(';');
        out += &points.join(":");
    }
    let mut bytes = out.into_bytes();
    bytes.push(trailer);
    bytes
}

/// The shifted key (only with Shift held, if it differs) and the key of the base (US) layout
/// (if it differs) of a text key with the code `code`.
fn alternate_keys(stroke: &Stroke, code: u32) -> (Option<u32>, Option<u32>) {
    let shifted = if stroke.modifiers.shift() {
        single_char(&stroke.modified_key)
            .map(u32::from)
            .filter(|&shifted| shifted != code)
    } else {
        None
    };
    let base = base_layout(stroke.physical)
        .map(u32::from)
        .filter(|&base| base != code);
    (shifted, base)
}

/// The character of a key that stands for exactly one character.
fn single_char(key: &Key) -> Option<char> {
    let Key::Character(text) = key else {
        return None;
    };
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// The unshifted character of a physical key in the US layout (letters, digits, punctuation).
fn base_layout(physical: Physical) -> Option<char> {
    let Physical::Code(code) = physical else {
        return None;
    };
    Some(match code {
        Code::KeyA => 'a',
        Code::KeyB => 'b',
        Code::KeyC => 'c',
        Code::KeyD => 'd',
        Code::KeyE => 'e',
        Code::KeyF => 'f',
        Code::KeyG => 'g',
        Code::KeyH => 'h',
        Code::KeyI => 'i',
        Code::KeyJ => 'j',
        Code::KeyK => 'k',
        Code::KeyL => 'l',
        Code::KeyM => 'm',
        Code::KeyN => 'n',
        Code::KeyO => 'o',
        Code::KeyP => 'p',
        Code::KeyQ => 'q',
        Code::KeyR => 'r',
        Code::KeyS => 's',
        Code::KeyT => 't',
        Code::KeyU => 'u',
        Code::KeyV => 'v',
        Code::KeyW => 'w',
        Code::KeyX => 'x',
        Code::KeyY => 'y',
        Code::KeyZ => 'z',
        Code::Digit0 => '0',
        Code::Digit1 => '1',
        Code::Digit2 => '2',
        Code::Digit3 => '3',
        Code::Digit4 => '4',
        Code::Digit5 => '5',
        Code::Digit6 => '6',
        Code::Digit7 => '7',
        Code::Digit8 => '8',
        Code::Digit9 => '9',
        Code::Backquote => '`',
        Code::Minus => '-',
        Code::Equal => '=',
        Code::BracketLeft => '[',
        Code::BracketRight => ']',
        Code::Backslash => '\\',
        Code::Semicolon => ';',
        Code::Quote => '\'',
        Code::Comma => ',',
        Code::Period => '.',
        Code::Slash => '/',
        Code::Space => ' ',
        _ => return None,
    })
}

/// The class and number of a stroke's key; `None` for keys the protocol has no number for.
fn classify(stroke: &Stroke) -> Option<Class> {
    if stroke.location == Location::Numpad {
        if let Some(class) = keypad(stroke) {
            return Some(class);
        }
    }
    let right = stroke.location == Location::Right;
    let side = |left: u32| if right { left + 6 } else { left };
    let named = match &stroke.key {
        Key::Character(_) => {
            let c = single_char(&stroke.key)?;
            // The unshifted key: lower case where that is one character.
            let mut lower = c.to_lowercase();
            let code = match (lower.next(), lower.next()) {
                (Some(lower), None) => lower,
                _ => c,
            };
            if code.is_control() {
                return None;
            }
            return Some(Class::Text(u32::from(code)));
        }
        Key::Named(named) => *named,
        Key::Unidentified => return None,
    };
    Some(match named {
        Named::Space => Class::Text(32),
        Named::Enter => Class::Basic(13),
        Named::Tab => Class::Basic(9),
        Named::Backspace => Class::Basic(127),
        Named::Escape => Class::Escape,
        Named::Insert => Class::Function(2, b'~'),
        Named::Delete => Class::Function(3, b'~'),
        Named::PageUp => Class::Function(5, b'~'),
        Named::PageDown => Class::Function(6, b'~'),
        Named::ArrowUp => Class::Function(1, b'A'),
        Named::ArrowDown => Class::Function(1, b'B'),
        Named::ArrowRight => Class::Function(1, b'C'),
        Named::ArrowLeft => Class::Function(1, b'D'),
        Named::Home => Class::Function(1, b'H'),
        Named::End => Class::Function(1, b'F'),
        Named::F1 => Class::Function(1, b'P'),
        Named::F2 => Class::Function(1, b'Q'),
        // Not `CSI R`: that is also the answer to a cursor position request.
        Named::F3 => Class::Function(13, b'~'),
        Named::F4 => Class::Function(1, b'S'),
        Named::F5 => Class::Function(15, b'~'),
        Named::F6 => Class::Function(17, b'~'),
        Named::F7 => Class::Function(18, b'~'),
        Named::F8 => Class::Function(19, b'~'),
        Named::F9 => Class::Function(20, b'~'),
        Named::F10 => Class::Function(21, b'~'),
        Named::F11 => Class::Function(23, b'~'),
        Named::F12 => Class::Function(24, b'~'),
        Named::F13 => Class::Function(57376, b'u'),
        Named::F14 => Class::Function(57377, b'u'),
        Named::F15 => Class::Function(57378, b'u'),
        Named::F16 => Class::Function(57379, b'u'),
        Named::F17 => Class::Function(57380, b'u'),
        Named::F18 => Class::Function(57381, b'u'),
        Named::F19 => Class::Function(57382, b'u'),
        Named::F20 => Class::Function(57383, b'u'),
        Named::F21 => Class::Function(57384, b'u'),
        Named::F22 => Class::Function(57385, b'u'),
        Named::F23 => Class::Function(57386, b'u'),
        Named::F24 => Class::Function(57387, b'u'),
        Named::F25 => Class::Function(57388, b'u'),
        Named::F26 => Class::Function(57389, b'u'),
        Named::F27 => Class::Function(57390, b'u'),
        Named::F28 => Class::Function(57391, b'u'),
        Named::F29 => Class::Function(57392, b'u'),
        Named::F30 => Class::Function(57393, b'u'),
        Named::F31 => Class::Function(57394, b'u'),
        Named::F32 => Class::Function(57395, b'u'),
        Named::F33 => Class::Function(57396, b'u'),
        Named::F34 => Class::Function(57397, b'u'),
        Named::F35 => Class::Function(57398, b'u'),
        Named::PrintScreen => Class::Function(57361, b'u'),
        Named::Pause => Class::Function(57362, b'u'),
        Named::ContextMenu => Class::Function(57363, b'u'),
        Named::MediaPlay => Class::Function(57428, b'u'),
        Named::MediaPause => Class::Function(57429, b'u'),
        Named::MediaPlayPause => Class::Function(57430, b'u'),
        Named::MediaStop => Class::Function(57432, b'u'),
        Named::MediaFastForward => Class::Function(57433, b'u'),
        Named::MediaRewind => Class::Function(57434, b'u'),
        Named::MediaTrackNext => Class::Function(57435, b'u'),
        Named::MediaTrackPrevious => Class::Function(57436, b'u'),
        Named::MediaRecord => Class::Function(57437, b'u'),
        Named::AudioVolumeDown => Class::Function(57438, b'u'),
        Named::AudioVolumeUp => Class::Function(57439, b'u'),
        Named::AudioVolumeMute => Class::Function(57440, b'u'),
        Named::CapsLock => Class::Modifier(57358),
        Named::ScrollLock => Class::Modifier(57359),
        Named::NumLock => Class::Modifier(57360),
        Named::Shift => Class::Modifier(side(57441)),
        Named::Control => Class::Modifier(side(57442)),
        Named::Alt => Class::Modifier(side(57443)),
        Named::Super => Class::Modifier(side(57444)),
        Named::Hyper => Class::Modifier(side(57445)),
        Named::Meta => Class::Modifier(side(57446)),
        Named::AltGraph => Class::Modifier(57453),
        _ => return None,
    })
}

/// A key of the numeric keypad: its own number (57399 to 57427), whether it types a character
/// (with Num Lock on, from the key with modifiers), or the keypad's Enter.
fn keypad(stroke: &Stroke) -> Option<Class> {
    let Physical::Code(code) = stroke.physical else {
        return None;
    };
    let typed = single_char(&stroke.modified_key);
    let named = match &stroke.modified_key {
        Key::Named(named) => Some(*named),
        _ => None,
    };
    let digit = |n: u32| match typed {
        Some(c) if c.is_ascii_digit() => Some(Class::Keypad(57399 + n, true)),
        _ => None,
    };
    let moved = |class: u32| Some(Class::Keypad(class, false));
    let class = match code {
        Code::Numpad0 => digit(0).or_else(|| moved(57425)),
        Code::Numpad1 => digit(1).or_else(|| moved(57424)),
        Code::Numpad2 => digit(2).or_else(|| moved(57420)),
        Code::Numpad3 => digit(3).or_else(|| moved(57422)),
        Code::Numpad4 => digit(4).or_else(|| moved(57417)),
        Code::Numpad5 => digit(5).or_else(|| moved(57427)),
        Code::Numpad6 => digit(6).or_else(|| moved(57418)),
        Code::Numpad7 => digit(7).or_else(|| moved(57423)),
        Code::Numpad8 => digit(8).or_else(|| moved(57419)),
        Code::Numpad9 => digit(9).or_else(|| moved(57421)),
        Code::NumpadDecimal => match named {
            Some(Named::Delete) => moved(57426),
            _ => Some(Class::Keypad(57409, true)),
        },
        Code::NumpadDivide => Some(Class::Keypad(57410, true)),
        Code::NumpadMultiply => Some(Class::Keypad(57411, true)),
        Code::NumpadSubtract => Some(Class::Keypad(57412, true)),
        Code::NumpadAdd => Some(Class::Keypad(57413, true)),
        Code::NumpadEnter => Some(Class::KeypadEnter),
        Code::NumpadEqual => Some(Class::Keypad(57415, true)),
        Code::NumpadComma => Some(Class::Keypad(57416, true)),
        _ => None,
    };
    // A keypad key that types nothing (for example Num Lock off and a key without a second
    // meaning) is no text key.
    class.map(|class| match class {
        Class::Keypad(number, true) if typed.is_none() => Class::Keypad(number, false),
        class => class,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character(c: &str) -> Key {
        Key::Character(c.into())
    }

    fn named(named: Named) -> Key {
        Key::Named(named)
    }

    /// A press of `key` (`modified_key` the same, US position for letters) with `text`.
    fn press(key: Key, modifiers: Modifiers, text: Option<&str>) -> Stroke {
        let physical = match &key {
            Key::Character(c) => match c.as_str() {
                "a" | "A" => Physical::Code(Code::KeyA),
                "c" | "C" => Physical::Code(Code::KeyC),
                "1" => Physical::Code(Code::Digit1),
                _ => Physical::Code(Code::Fn),
            },
            _ => Physical::Code(Code::Fn),
        };
        Stroke {
            modified_key: key.clone(),
            key,
            physical,
            location: Location::Standard,
            modifiers,
            text: text.map(str::to_owned),
            kind: Kind::Press,
        }
    }

    fn with(stroke: Stroke, kind: Kind) -> Stroke {
        Stroke { kind, ..stroke }
    }

    /// The mode with the protocol flags `flags` (plus `extra` modes).
    fn mode(flags: u8, extra: TermMode) -> TermMode {
        let mut mode = extra;
        for (flag, mode_flag) in [
            (DISAMBIGUATE, TermMode::DISAMBIGUATE_ESC_CODES),
            (EVENT_TYPES, TermMode::REPORT_EVENT_TYPES),
            (ALTERNATES, TermMode::REPORT_ALTERNATE_KEYS),
            (ALL_KEYS, TermMode::REPORT_ALL_KEYS_AS_ESC),
            (TEXT, TermMode::REPORT_ASSOCIATED_TEXT),
        ] {
            if flags & flag != 0 {
                mode |= mode_flag;
            }
        }
        mode
    }

    fn bytes(stroke: &Stroke, flags: u8) -> Encoded {
        encode(stroke, mode(flags, TermMode::empty()))
    }

    fn csi(text: &str) -> Encoded {
        Encoded::Bytes(format!("\x1b[{text}").into_bytes())
    }

    const CTRL: Modifiers = Modifiers::CTRL;
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const ALT: Modifiers = Modifiers::ALT;
    const NONE: Modifiers = Modifiers::empty();

    /// A sample of every kind of key with and without modifiers.
    fn sample() -> Vec<Stroke> {
        let keys = [
            character("a"),
            character("1"),
            character("ä"),
            character("с"),
            named(Named::Space),
            named(Named::Enter),
            named(Named::Tab),
            named(Named::Backspace),
            named(Named::Escape),
            named(Named::ArrowUp),
            named(Named::Home),
            named(Named::Delete),
            named(Named::PageDown),
            named(Named::F1),
            named(Named::F3),
            named(Named::F5),
            named(Named::F13),
            named(Named::Shift),
            named(Named::CapsLock),
            named(Named::PrintScreen),
            named(Named::MediaPlay),
            Key::Unidentified,
        ];
        let mut strokes = Vec::new();
        for key in keys {
            for modifiers in [
                NONE,
                SHIFT,
                CTRL,
                ALT,
                CTRL | SHIFT,
                CTRL | ALT,
                Modifiers::LOGO,
            ] {
                let text = match &key {
                    Key::Character(_) if modifiers.control() => None,
                    Key::Character(c) => Some(c.as_str()),
                    Key::Named(Named::Space) => Some(" "),
                    Key::Named(Named::Enter) => Some("\r"),
                    _ => None,
                }
                .map(str::to_owned);
                strokes.push(Stroke {
                    text,
                    ..press(key.clone(), modifiers, None)
                });
            }
        }
        // The keypad, with Num Lock on and off.
        for (code, on, off) in [
            (Code::Numpad1, character("1"), named(Named::End)),
            (Code::Numpad5, character("5"), named(Named::Clear)),
            (Code::NumpadDecimal, character("."), named(Named::Delete)),
            (Code::NumpadEnter, named(Named::Enter), named(Named::Enter)),
            (Code::NumpadAdd, character("+"), character("+")),
        ] {
            for modified in [on, off] {
                strokes.push(Stroke {
                    key: named(Named::End),
                    text: single_char(&modified).map(String::from),
                    modified_key: modified,
                    physical: Physical::Code(code),
                    location: Location::Numpad,
                    modifiers: NONE,
                    kind: Kind::Press,
                });
            }
        }
        strokes
    }

    #[test]
    fn without_flags_every_key_is_encoded_as_before() {
        for extra in [
            TermMode::empty(),
            TermMode::APP_CURSOR | TermMode::APP_KEYPAD,
            TermMode::ALT_SCREEN | TermMode::BRACKETED_PASTE,
        ] {
            for stroke in sample() {
                let press = encode(&stroke, extra);
                assert_eq!(press, Encoded::Legacy, "{stroke:?}");
                assert_eq!(
                    encode(&with(stroke.clone(), Kind::Repeat), extra),
                    Encoded::Legacy
                );
                assert_eq!(
                    encode(&with(stroke.clone(), Kind::Release), extra),
                    Encoded::Nothing
                );
            }
        }
        assert_eq!(flags(TermMode::ANY & !TermMode::KITTY_KEYBOARD_PROTOCOL), 0);
        assert_eq!(flags(TermMode::KITTY_KEYBOARD_PROTOCOL), 31);
    }

    #[test]
    fn disambiguate_reports_escape_and_chorded_keys_as_csi_u() {
        let f = DISAMBIGUATE;
        assert_eq!(
            bytes(&press(named(Named::Escape), NONE, None), f),
            csi("27u")
        );
        assert_eq!(
            bytes(&press(character("c"), CTRL, Some("\u{3}")), f),
            csi("99;5u")
        );
        assert_eq!(
            bytes(&press(character("a"), ALT, Some("a")), f),
            csi("97;3u")
        );
        assert_eq!(
            bytes(&press(character("a"), CTRL | SHIFT, None), f),
            csi("97;6u"),
            "the unshifted key"
        );
        assert_eq!(
            bytes(&press(character("A"), ALT | SHIFT, Some("A")), f),
            csi("97;4u"),
            "lower case"
        );
        assert_eq!(
            bytes(&press(character("a"), Modifiers::LOGO, None), f),
            csi("97;9u")
        );
        assert_eq!(
            bytes(&press(named(Named::Space), CTRL, None), f),
            csi("32;5u")
        );
        // Plain and shifted text stays text.
        assert_eq!(
            bytes(&press(character("a"), NONE, Some("a")), f),
            Encoded::Legacy
        );
        assert_eq!(
            bytes(&press(character("a"), SHIFT, Some("A")), f),
            Encoded::Legacy
        );
        assert_eq!(
            bytes(&press(named(Named::Space), NONE, Some(" ")), f),
            Encoded::Legacy
        );
    }

    #[test]
    fn enter_tab_and_backspace_stay_classic_unless_modified() {
        let f = DISAMBIGUATE;
        for (key, code) in [(Named::Enter, 13), (Named::Tab, 9), (Named::Backspace, 127)] {
            assert_eq!(bytes(&press(named(key), NONE, None), f), Encoded::Legacy);
            assert_eq!(
                bytes(&press(named(key), SHIFT, None), f),
                csi(&format!("{code};2u"))
            );
            assert_eq!(
                bytes(&press(named(key), CTRL, None), f),
                csi(&format!("{code};5u"))
            );
            // With all keys as escape codes, also plain; releases only then.
            assert_eq!(
                bytes(&press(named(key), NONE, None), ALL_KEYS),
                csi(&format!("{code}u"))
            );
            let release = with(press(named(key), NONE, None), Kind::Release);
            assert_eq!(
                bytes(&release, DISAMBIGUATE | EVENT_TYPES),
                Encoded::Nothing
            );
            assert_eq!(
                bytes(&release, ALL_KEYS | EVENT_TYPES),
                csi(&format!("{code};1:3u"))
            );
        }
    }

    #[test]
    fn functional_keys_use_their_numbers_and_letters() {
        let f = DISAMBIGUATE;
        // Unmodified: `CSI A`, `CSI P` (also in application cursor mode).
        let up = press(named(Named::ArrowUp), NONE, None);
        assert_eq!(bytes(&up, f), csi("A"));
        assert_eq!(encode(&up, mode(f, TermMode::APP_CURSOR)), csi("A"));
        assert_eq!(bytes(&press(named(Named::F1), NONE, None), f), csi("P"));
        assert_eq!(bytes(&press(named(Named::F3), NONE, None), f), csi("13~"));
        // Event types alone keep the classic bytes of a press.
        assert_eq!(bytes(&up, EVENT_TYPES), Encoded::Legacy);
        // Modified: the protocol's forms (with Super too).
        assert_eq!(
            bytes(&press(named(Named::ArrowUp), CTRL, None), f),
            csi("1;5A")
        );
        assert_eq!(
            bytes(&press(named(Named::End), SHIFT, None), f),
            csi("1;2F")
        );
        assert_eq!(
            bytes(&press(named(Named::Delete), ALT, None), f),
            csi("3;3~")
        );
        assert_eq!(
            bytes(&press(named(Named::F3), SHIFT, None), f),
            csi("13;2~")
        );
        assert_eq!(
            bytes(&press(named(Named::F12), CTRL, None), f),
            csi("24;5~")
        );
        assert_eq!(
            bytes(&press(named(Named::PageUp), Modifiers::LOGO, None), f),
            csi("5;9~")
        );
        // All keys as escape codes: plain ones too, the number 1 left out.
        let all = ALL_KEYS;
        assert_eq!(
            bytes(&press(named(Named::ArrowUp), NONE, None), all),
            csi("A")
        );
        assert_eq!(bytes(&press(named(Named::F1), NONE, None), all), csi("P"));
        assert_eq!(bytes(&press(named(Named::F3), NONE, None), all), csi("13~"));
        assert_eq!(
            bytes(&press(named(Named::Insert), NONE, None), all),
            csi("2~")
        );
        assert_eq!(
            bytes(&press(named(Named::F13), NONE, None), f),
            csi("57376u")
        );
        assert_eq!(
            bytes(&press(named(Named::F35), NONE, None), f),
            csi("57398u")
        );
        assert_eq!(
            bytes(&press(named(Named::MediaPlay), NONE, None), f),
            csi("57428u")
        );
        assert_eq!(
            bytes(&press(named(Named::AudioVolumeMute), NONE, None), f),
            csi("57440u")
        );
    }

    #[test]
    fn event_types_report_repeats_and_releases() {
        let f = DISAMBIGUATE | EVENT_TYPES;
        let up = press(named(Named::ArrowUp), NONE, None);
        assert_eq!(bytes(&up, f), csi("A"));
        assert_eq!(bytes(&with(up.clone(), Kind::Repeat), f), csi("1;1:2A"));
        assert_eq!(bytes(&with(up.clone(), Kind::Release), f), csi("1;1:3A"));
        // Without event types a repeat is a press and a release is nothing.
        assert_eq!(
            bytes(&with(up.clone(), Kind::Repeat), DISAMBIGUATE),
            csi("A")
        );
        assert_eq!(
            bytes(&with(up, Kind::Release), DISAMBIGUATE),
            Encoded::Nothing
        );
        // Text keys: repeats stay text, releases are escape codes.
        let a = press(character("a"), NONE, Some("a"));
        assert_eq!(bytes(&with(a.clone(), Kind::Repeat), f), Encoded::Legacy);
        assert_eq!(bytes(&with(a.clone(), Kind::Release), f), csi("97;1:3u"));
        assert_eq!(
            bytes(&with(a.clone(), Kind::Repeat), f | ALL_KEYS),
            csi("97;1:2u")
        );
        let ctrl_c = press(character("c"), CTRL, None);
        assert_eq!(bytes(&with(ctrl_c, Kind::Release), f), csi("99;5:3u"));
        // Event types alone (no disambiguation): presses as before.
        assert_eq!(bytes(&a, EVENT_TYPES), Encoded::Legacy);
        assert_eq!(
            bytes(&press(named(Named::Escape), NONE, None), EVENT_TYPES),
            Encoded::Legacy
        );
        assert_eq!(
            bytes(
                &with(press(named(Named::Escape), NONE, None), Kind::Release),
                EVENT_TYPES
            ),
            csi("27;1:3u")
        );
    }

    #[test]
    fn all_keys_as_escape_codes_with_alternates_and_text() {
        let all = ALL_KEYS;
        let a = press(character("a"), NONE, Some("a"));
        assert_eq!(bytes(&a, all), csi("97u"));
        let shifted = Stroke {
            key: character("a"),
            modified_key: character("A"),
            ..press(character("a"), SHIFT, Some("A"))
        };
        assert_eq!(bytes(&shifted, all), csi("97;2u"));
        assert_eq!(bytes(&shifted, all | ALTERNATES), csi("97:65;2u"));
        assert_eq!(bytes(&shifted, all | ALTERNATES | TEXT), csi("97:65;2;65u"));
        assert_eq!(bytes(&a, all | TEXT), csi("97;;97u"));
        // Text only together with all keys as escape codes.
        assert_eq!(bytes(&a, DISAMBIGUATE | TEXT), Encoded::Legacy);
        // A Cyrillic layout: the layout's key, the base (US) key as alternate.
        let cyrillic = Stroke {
            physical: Physical::Code(Code::KeyC),
            ..press(character("с"), CTRL, None)
        };
        assert_eq!(bytes(&cyrillic, DISAMBIGUATE), csi("1089;5u"));
        assert_eq!(
            bytes(&cyrillic, DISAMBIGUATE | ALTERNATES),
            csi("1089::99;5u")
        );
        // Several code points; the text never carries a control character.
        let composed = press(character("e"), NONE, Some("e\u{301}"));
        assert_eq!(bytes(&composed, all | TEXT), csi("101;;101:769u"));
        let control = press(character("c"), CTRL, Some("\u{3}"));
        assert_eq!(bytes(&control, all | TEXT), csi("99;5u"));
        // No text on a release.
        assert_eq!(
            bytes(&with(a, Kind::Release), all | TEXT | EVENT_TYPES),
            csi("97;1:3u")
        );
    }

    #[test]
    fn modifier_and_lock_keys_only_with_all_keys() {
        let shift = press(named(Named::Shift), SHIFT, None);
        assert_eq!(bytes(&shift, DISAMBIGUATE), Encoded::Legacy);
        assert_eq!(bytes(&shift, ALL_KEYS), csi("57441;2u"));
        let right = Stroke {
            location: Location::Right,
            ..press(named(Named::Control), CTRL, None)
        };
        assert_eq!(bytes(&right, ALL_KEYS), csi("57448;5u"));
        assert_eq!(
            bytes(&press(named(Named::CapsLock), NONE, None), ALL_KEYS),
            csi("57358u")
        );
        assert_eq!(
            bytes(
                &with(press(named(Named::Shift), NONE, None), Kind::Release),
                ALL_KEYS | EVENT_TYPES
            ),
            csi("57441;1:3u")
        );
        assert_eq!(
            bytes(
                &with(press(named(Named::Shift), NONE, None), Kind::Release),
                DISAMBIGUATE | EVENT_TYPES
            ),
            Encoded::Nothing
        );
    }

    #[test]
    fn keypad_keys_have_their_own_numbers() {
        let key = |code: Code, modified: Key| Stroke {
            key: named(Named::End),
            text: single_char(&modified).map(String::from),
            modified_key: modified,
            physical: Physical::Code(code),
            location: Location::Numpad,
            modifiers: NONE,
            kind: Kind::Press,
        };
        // Num Lock on: digits are text (as before unless all keys are escape codes).
        let one = key(Code::Numpad1, character("1"));
        assert_eq!(bytes(&one, DISAMBIGUATE), Encoded::Legacy);
        assert_eq!(bytes(&one, ALL_KEYS), csi("57400u"));
        assert_eq!(bytes(&one, ALL_KEYS | TEXT), csi("57400;;49u"));
        // Num Lock off: the keypad's own End, also with disambiguation only.
        let end = key(Code::Numpad1, named(Named::End));
        assert_eq!(bytes(&end, DISAMBIGUATE), csi("57424u"));
        assert_eq!(
            bytes(
                &key(Code::NumpadDecimal, named(Named::Delete)),
                DISAMBIGUATE
            ),
            csi("57426u")
        );
        assert_eq!(
            bytes(&key(Code::Numpad5, named(Named::Clear)), DISAMBIGUATE),
            csi("57427u")
        );
        assert_eq!(
            bytes(&key(Code::NumpadAdd, character("+")), ALL_KEYS),
            csi("57413u")
        );
        // The keypad's Enter is like Enter.
        let enter = key(Code::NumpadEnter, named(Named::Enter));
        assert_eq!(bytes(&enter, DISAMBIGUATE), Encoded::Legacy);
        assert_eq!(bytes(&enter, ALL_KEYS), csi("57414u"));
        assert_eq!(
            bytes(
                &Stroke {
                    modifiers: CTRL,
                    ..enter
                },
                DISAMBIGUATE
            ),
            csi("57414;5u")
        );
    }

    #[test]
    fn keys_without_a_number_keep_their_classic_bytes() {
        let dead = press(Key::Unidentified, NONE, Some("^"));
        for flags in [DISAMBIGUATE, ALL_KEYS | TEXT, 31] {
            assert_eq!(bytes(&dead, flags), Encoded::Legacy);
            assert_eq!(
                bytes(&with(dead.clone(), Kind::Release), flags | EVENT_TYPES),
                Encoded::Nothing
            );
        }
    }

    /// Reads a `CSI … u|~|A-S` sequence back: number, modifiers, event type, text.
    fn parse(bytes: &[u8]) -> (u32, u32, u32, Vec<u32>) {
        let text = std::str::from_utf8(bytes).unwrap();
        let body = text.strip_prefix("\x1b[").expect("a CSI");
        let trailer = body.chars().last().unwrap();
        let body = &body[..body.len() - 1];
        let mut fields = body.split(';');
        let first = fields.next().unwrap_or("");
        let number = first
            .split(':')
            .next()
            .filter(|n| !n.is_empty())
            .map_or(1, |n| n.parse().unwrap());
        let (mods, event) = match fields.next() {
            Some(second) => {
                let mut parts = second.split(':');
                let mods = parts
                    .next()
                    .filter(|m| !m.is_empty())
                    .map_or(1, |m| m.parse().unwrap());
                let event = parts.next().map_or(1, |e| e.parse().unwrap());
                (mods, event)
            }
            None => (1, 1),
        };
        let points = fields
            .next()
            .map(|t| t.split(':').map(|p| p.parse().unwrap()).collect())
            .unwrap_or_default();
        assert!(trailer == 'u' || trailer == '~' || trailer.is_ascii_uppercase());
        (number, mods, event, points)
    }

    #[test]
    fn every_sequence_reads_back_to_its_modifiers_and_event() {
        for stroke in sample() {
            for flags in 1..=31u8 {
                for kind in [Kind::Press, Kind::Repeat, Kind::Release] {
                    let stroke = with(stroke.clone(), kind);
                    let Encoded::Bytes(out) = bytes(&stroke, flags) else {
                        continue;
                    };
                    let (_, mods, event, text) = parse(&out);
                    assert_eq!(mods, modifier_value(stroke.modifiers), "{stroke:?} {flags}");
                    let expected = match kind {
                        Kind::Press => 1,
                        Kind::Repeat if flags & EVENT_TYPES != 0 => 2,
                        Kind::Repeat => 1,
                        Kind::Release => 3,
                    };
                    assert_eq!(event, expected, "{stroke:?} {flags}");
                    assert!(
                        text.iter()
                            .all(|&p| !char::from_u32(p).unwrap().is_control()),
                        "{stroke:?} {flags}"
                    );
                }
            }
        }
    }
}
