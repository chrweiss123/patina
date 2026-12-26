// SPDX-License-Identifier: GPL-3.0-or-later
//! The terminfo entry `patina` (packaging/terminfo/patina.terminfo) against the keys Patina
//! sends: every key capability must be the bytes of that key (in the keypad transmit mode
//! `smkx` that programs using terminfo switch on), and the capabilities Patina deliberately
//! leaves out must stay out. Runs in the normal test run (no programs needed).

use alacritty_terminal::term::TermMode;
use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{Key, Location, Modifiers};

use crate::keys;

/// The source of the entry.
pub(crate) const SOURCE: &str = include_str!("../../packaging/terminfo/patina.terminfo");

/// The capabilities of a terminfo source: name and value (`None` for a flag; numbers keep their
/// `#`), escapes decoded. Only the first entry is read; comments are skipped.
pub(crate) fn capabilities(source: &str) -> Vec<(String, Option<String>)> {
    let mut caps = Vec::new();
    let mut names_seen = false;
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !names_seen {
            names_seen = true;
            continue;
        }
        for field in split_fields(line) {
            let field = field.trim();
            if field.is_empty() {
                continue;
            }
            match field.split_once('=') {
                Some((name, value)) => caps.push((name.to_owned(), Some(decode(value)))),
                None => caps.push((field.to_owned(), None)),
            }
        }
    }
    caps
}

/// The fields of a line, split at commas that are not escaped.
fn split_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                field.push(c);
                if let Some(next) = chars.next() {
                    field.push(next);
                }
            }
            ',' => fields.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    fields.push(field);
    fields
}

/// A string capability's value as bytes (as text): `\E`, `^X`, octal, `\:` and the like.
pub(crate) fn decode(value: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = value.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        index += 1;
        match c {
            '\\' if index < chars.len() => {
                let next = chars[index];
                index += 1;
                match next {
                    'E' | 'e' => out.push('\x1b'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\x08'),
                    'f' => out.push('\x0c'),
                    's' => out.push(' '),
                    '0'..='7' => {
                        let mut digits = next.to_string();
                        while digits.len() < 3 && index < chars.len() && chars[index].is_digit(8) {
                            digits.push(chars[index]);
                            index += 1;
                        }
                        let code = u32::from_str_radix(&digits, 8).unwrap_or(0);
                        // terminfo writes NUL as \0 and means \200.
                        out.push(
                            char::from_u32(if code == 0 { 0o200 } else { code }).unwrap_or('?'),
                        );
                    }
                    other => out.push(other),
                }
            }
            '^' if index < chars.len() => {
                let next = chars[index];
                index += 1;
                out.push(if next == '?' {
                    '\x7f'
                } else {
                    char::from(next.to_ascii_uppercase() as u8 & 0x1f)
                });
            }
            other => out.push(other),
        }
    }
    out
}

/// xterm's modifier parameter as iced's modifiers (2 Shift, 3 Alt, 5 Ctrl, ...).
fn modifiers(code: u8) -> Modifiers {
    let bits = code - 1;
    let mut modifiers = Modifiers::empty();
    if bits & 1 != 0 {
        modifiers |= Modifiers::SHIFT;
    }
    if bits & 2 != 0 {
        modifiers |= Modifiers::ALT;
    }
    if bits & 4 != 0 {
        modifiers |= Modifiers::CTRL;
    }
    modifiers
}

/// The keys of the entry: capability, key and xterm modifier parameter.
fn key_cases() -> Vec<(String, Named, u8)> {
    use Named::*;
    let mut cases: Vec<(String, Named, u8)> = [
        ("kcuu1", ArrowUp, 1),
        ("kcud1", ArrowDown, 1),
        ("kcuf1", ArrowRight, 1),
        ("kcub1", ArrowLeft, 1),
        ("khome", Home, 1),
        ("kend", End, 1),
        ("kich1", Insert, 1),
        ("kdch1", Delete, 1),
        ("kpp", PageUp, 1),
        ("knp", PageDown, 1),
        ("kbs", Backspace, 1),
        ("kcbt", Tab, 2),
        ("kri", ArrowUp, 2),
        ("kind", ArrowDown, 2),
        ("kUP", ArrowUp, 2),
        ("kDN", ArrowDown, 2),
        ("kRIT", ArrowRight, 2),
        ("kLFT", ArrowLeft, 2),
        ("kHOM", Home, 2),
        ("kEND", End, 2),
        ("kIC", Insert, 2),
        ("kDC", Delete, 2),
        ("kPRV", PageUp, 2),
        ("kNXT", PageDown, 2),
    ]
    .into_iter()
    .map(|(cap, key, code)| (cap.to_owned(), key, code))
    .collect();
    for (base, key) in [
        ("kUP", ArrowUp),
        ("kDN", ArrowDown),
        ("kRIT", ArrowRight),
        ("kLFT", ArrowLeft),
        ("kHOM", Home),
        ("kEND", End),
        ("kIC", Insert),
        ("kDC", Delete),
        ("kPRV", PageUp),
        ("kNXT", PageDown),
    ] {
        for code in 3..=7 {
            cases.push((format!("{base}{code}"), key, code));
        }
    }
    let functions = [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12];
    // kf1–kf12 plain, then twelve each with Shift, Ctrl, Ctrl+Shift, Alt, Alt+Shift (to kf63).
    for (block, code) in [1u8, 2, 5, 6, 3, 4].into_iter().enumerate() {
        for (index, key) in functions.iter().enumerate() {
            let number = block * 12 + index + 1;
            if number <= 63 {
                cases.push((format!("kf{number}"), *key, code));
            }
        }
    }
    cases
}

/// The keypad keys of the entry: capability, physical key, the character with NumLock on.
const KEYPAD: [(&str, Code, &str); 16] = [
    ("ka1", Code::Numpad7, "7"),
    ("ka2", Code::Numpad8, "8"),
    ("ka3", Code::Numpad9, "9"),
    ("kb1", Code::Numpad4, "4"),
    ("kb2", Code::Numpad5, "5"),
    ("kb3", Code::Numpad6, "6"),
    ("kc1", Code::Numpad1, "1"),
    ("kc2", Code::Numpad2, "2"),
    ("kc3", Code::Numpad3, "3"),
    ("kpZRO", Code::Numpad0, "0"),
    ("kpDOT", Code::NumpadDecimal, "."),
    ("kpADD", Code::NumpadAdd, "+"),
    ("kpSUB", Code::NumpadSubtract, "-"),
    ("kpMUL", Code::NumpadMultiply, "*"),
    ("kpDIV", Code::NumpadDivide, "/"),
    ("kent", Code::NumpadEnter, ""),
];

/// Key capabilities not compared with the key encoder, and why.
const NOT_KEYS: [(&str, &str); 6] = [
    ("km", "a flag: the terminal has a meta key"),
    ("kmous", "the start of a mouse report (checked below)"),
    ("kxIN", "the focus report (checked below)"),
    ("kxOUT", "the focus report (checked below)"),
    ("kbeg", "keypad 5 without NumLock: no key of its own"),
    ("kp5", "keypad 5 without NumLock: no key of its own"),
];

/// Key capabilities Patina has no key for.
const NO_KEY: [(&str, &str); 1] = [("kpCMA", "the keypad comma: Patina's keypad has none")];

fn value<'a>(caps: &'a [(String, Option<String>)], name: &str) -> Option<&'a str> {
    caps.iter()
        .find(|(cap, _)| cap == name)
        .and_then(|(_, value)| value.as_deref())
}

#[test]
fn key_capabilities_are_the_keys_patina_sends() {
    let caps = capabilities(SOURCE);
    let mode = TermMode::APP_CURSOR | TermMode::APP_KEYPAD;
    let mut checked = Vec::new();
    for (cap, key, code) in key_cases() {
        let want = value(&caps, &cap).unwrap_or_else(|| panic!("{cap} is missing"));
        let sent = keys::encode(&Key::Named(key), modifiers(code), None, mode)
            .unwrap_or_else(|| panic!("{cap}: Patina sends nothing for {key:?}"));
        assert_eq!(
            sent.escape_ascii().to_string(),
            want.as_bytes().escape_ascii().to_string(),
            "{cap} ({key:?}, modifier {code})"
        );
        checked.push(cap);
    }
    for (cap, code, text) in KEYPAD {
        let want = value(&caps, cap).unwrap_or_else(|| panic!("{cap} is missing"));
        let key = if text.is_empty() {
            Key::Named(Named::Enter)
        } else {
            Key::Character(text.into())
        };
        let last = keys::keypad_final(Physical::Code(code), Location::Numpad, &key)
            .unwrap_or_else(|| panic!("{cap}: not a keypad key for Patina"));
        let sent = keys::encode_keypad(last, Modifiers::empty(), mode).expect("keypad mode");
        assert_eq!(sent, want.as_bytes(), "{cap}");
        checked.push(cap.to_owned());
    }
    // Every key capability of the entry is checked or named with its reason.
    for (cap, _) in &caps {
        if cap.starts_with('k') {
            assert!(
                checked.contains(cap)
                    || NOT_KEYS.iter().chain(&NO_KEY).any(|(name, _)| name == cap),
                "{cap} is neither checked nor explained"
            );
        }
    }
    assert_eq!(value(&caps, "kmous"), Some("\x1b[<"));
    let report = crate::mouse_report::encode(
        TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE,
        crate::mouse_report::Event::Press(crate::mouse_report::Button::Left),
        Modifiers::empty(),
        1,
        1,
    )
    .expect("a report");
    assert!(report.starts_with(b"\x1b[<"));
    for (cap, focused) in [("kxIN", true), ("kxOUT", false)] {
        let sent = crate::mouse_report::focus_report(TermMode::FOCUS_IN_OUT, focused);
        assert_eq!(sent, value(&caps, cap).map(str::as_bytes), "{cap}");
    }
}

/// `smkx` switches on what the key capabilities assume, `rmkx` switches it off again.
#[test]
fn keypad_transmit_mode_is_application_cursor_and_keypad() {
    let caps = capabilities(SOURCE);
    let both = TermMode::APP_CURSOR | TermMode::APP_KEYPAD;
    let mut term = crate::search::tests::term_with(24, 80, value(&caps, "smkx").expect("smkx"));
    assert!(term.mode().contains(both));
    crate::search::tests::feed(&mut term, value(&caps, "rmkx").expect("rmkx"));
    assert!(!term.mode().intersects(both));
}

#[test]
fn the_entry_has_patinas_extensions_and_leaves_out_what_patina_lacks() {
    let caps = capabilities(SOURCE);
    let has = |name: &str| caps.iter().any(|(cap, _)| cap == name);
    let first = SOURCE
        .lines()
        .find(|line| !line.starts_with('#') && !line.trim().is_empty())
        .unwrap_or_default();
    assert!(first.starts_with("patina|"), "{first}");
    assert!(
        !SOURCE
            .lines()
            .filter(|line| !line.starts_with('#'))
            .any(|line| line.contains("use=")),
        "self-contained"
    );
    for name in ["Tc", "am", "bce", "xenl", "ccc"] {
        assert!(has(name), "{name} is missing");
    }
    assert_eq!(value(&caps, "kbs"), Some("\x7f"));
    assert_eq!(value(&caps, "Se"), Some("\x1b[0 q"));
    assert_eq!(value(&caps, "Smulx"), Some("\x1b[4:%p1%dm"));
    assert_eq!(value(&caps, "Sync"), Some("\x1b[?2026%?%p1%{1}%-%tl%eh%;"));
    assert_eq!(value(&caps, "E3"), Some("\x1b[3J"));
    assert_eq!(value(&caps, "colors"), None);
    assert!(has("colors#0x100"));
    // OSC 52 stays off; direct colour and underline colours are not drawn; no cursor colour,
    // version reports, left and right margins, visual bell or printer.
    for name in [
        "Ms", "RGB", "Setulc", "Cs", "Cr", "XR", "xr", "RV", "rv", "smglr", "smglp", "smgrp",
        "mgc", "flash", "mc0", "mc4", "mc5", "mc5i", "meml", "memu",
    ] {
        assert!(!has(name), "{name} must stay out");
    }
}

#[test]
fn terminfo_escapes_are_decoded() {
    assert_eq!(decode(r"\E[A"), "\x1b[A");
    assert_eq!(decode(r"^?"), "\x7f");
    assert_eq!(decode(r"^G"), "\x07");
    assert_eq!(decode(r"\177"), "\x7f");
    assert_eq!(decode(r"\054"), ",");
    assert_eq!(decode(r"\:"), ":");
    assert_eq!(decode(r"\\"), "\\");
    assert_eq!(decode(r"\0"), "\u{80}");
    let caps = capabilities("# c\nname|x,\n\tam, cols#80,\n\tkey=a\\,b,\n");
    assert_eq!(
        caps,
        [
            ("am".to_owned(), None),
            ("cols#80".to_owned(), None),
            ("key".to_owned(), Some("a,b".to_owned())),
        ]
    );
}
