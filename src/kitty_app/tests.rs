// SPDX-License-Identifier: GPL-3.0-or-later
//! The kitty keyboard protocol in the application: classic bytes without flags, per-pane
//! encodings with them, and the guard and line buffers on the classic bytes.

use iced::keyboard::key::{Code, Named, NativeCode, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::widget::pane_grid::Axis;

use crate::kitty_keys;
use crate::session::PaneId;
use crate::test_env::app;
use crate::{guard, keys, App, Message};

/// A key event as the toolkit reports it.
struct Press {
    key: Key,
    modified: Key,
    physical: Physical,
    location: Location,
    modifiers: Modifiers,
    text: Option<&'static str>,
}

impl Press {
    fn new(key: Key, modifiers: Modifiers, text: Option<&'static str>) -> Self {
        Self {
            modified: key.clone(),
            key,
            physical: Physical::Unidentified(NativeCode::Unidentified),
            location: Location::Standard,
            modifiers,
            text,
        }
    }

    fn at(self, physical: Code) -> Self {
        Self {
            physical: Physical::Code(physical),
            ..self
        }
    }

    fn event(&self, repeat: bool) -> keyboard::Event {
        keyboard::Event::KeyPressed {
            key: self.key.clone(),
            modified_key: self.modified.clone(),
            physical_key: self.physical,
            location: self.location,
            modifiers: self.modifiers,
            text: self.text.map(Into::into),
            repeat,
        }
    }

    fn release(&self) -> keyboard::Event {
        keyboard::Event::KeyReleased {
            key: self.key.clone(),
            modified_key: self.modified.clone(),
            physical_key: self.physical,
            location: self.location,
            modifiers: Modifiers::empty(),
        }
    }
}

fn character(c: &str) -> Key {
    Key::Character(c.into())
}

fn send(app: &mut App, press: &Press) {
    let _ = app.update(Message::Key(press.event(false)));
}

fn release(app: &mut App, press: &Press) {
    let _ = app.update(Message::Key(press.release()));
}

/// Output of a program in pane `id` (straight into its terminal).
fn feed(app: &App, id: PaneId, text: &str) {
    crate::blocks::tests::feed_session(&app.pane_by_id(id).expect("pane").session, text);
}

/// The bytes written to pane `id` since the last look.
fn sent(app: &App, id: PaneId) -> Vec<u8> {
    app.pane_by_id(id).expect("pane").session.take_sent()
}

fn flags(app: &App, id: PaneId) -> u8 {
    kitty_keys::flags(app.pane_by_id(id).expect("pane").session.mode())
}

/// Keys of every kind, with and without modifiers (some are Patina's shortcuts; the test
/// leaves those out).
fn sample() -> Vec<Press> {
    let mut presses = Vec::new();
    let characters: [(&str, &'static str, Option<Code>); 6] = [
        ("a", "a", Some(Code::KeyA)),
        ("1", "1", Some(Code::Digit1)),
        ("ä", "ä", None),
        ("/", "/", Some(Code::Slash)),
        ("[", "[", Some(Code::BracketLeft)),
        ("с", "с", Some(Code::KeyC)),
    ];
    let modifier_sets = [
        Modifiers::empty(),
        Modifiers::SHIFT,
        Modifiers::CTRL,
        Modifiers::ALT,
        Modifiers::CTRL | Modifiers::ALT,
        Modifiers::LOGO,
    ];
    for (key, text, code) in characters {
        for modifiers in modifier_sets {
            let text = (!modifiers.control()).then_some(text);
            let press = Press::new(character(key), modifiers, text);
            presses.push(match code {
                Some(code) => press.at(code),
                None => press,
            });
        }
    }
    let named = [
        Named::Enter,
        Named::Tab,
        Named::Backspace,
        Named::Escape,
        Named::Space,
        Named::ArrowUp,
        Named::ArrowLeft,
        Named::Home,
        Named::End,
        Named::Insert,
        Named::Delete,
        Named::PageUp,
        Named::F1,
        Named::F3,
        Named::F5,
        Named::F12,
        Named::F13,
        Named::Shift,
        Named::Control,
        Named::CapsLock,
    ];
    for key in named {
        for modifiers in modifier_sets {
            let text = match key {
                Named::Space if !modifiers.control() => Some(" "),
                _ => None,
            };
            presses.push(Press::new(Key::Named(key), modifiers, text));
        }
    }
    // The keypad with Num Lock on and off.
    for (code, on, off, text) in [
        (Code::Numpad1, character("1"), Key::Named(Named::End), "1"),
        (Code::NumpadAdd, character("+"), character("+"), "+"),
        (
            Code::NumpadEnter,
            Key::Named(Named::Enter),
            Key::Named(Named::Enter),
            "\r",
        ),
    ] {
        for (modified, text) in [(on, Some(text)), (off, None)] {
            presses.push(Press {
                key: Key::Named(Named::End),
                modified,
                physical: Physical::Code(code),
                location: Location::Numpad,
                modifiers: Modifiers::empty(),
                text,
            });
        }
    }
    presses
}

#[test]
fn without_flags_every_key_sends_exactly_the_classic_bytes() {
    let mut app = app();
    let id = app.focused().id;
    let mut written = 0;
    // Also with the application cursor and keypad modes.
    for modes in ["", "\x1b[?1h\x1b="] {
        feed(&app, id, modes);
        assert_eq!(flags(&app, id), 0);
        let _ = sent(&app, id);
        for press in sample() {
            let key = crate::pressed_key(
                press.key.clone(),
                press.modified.clone(),
                press.physical,
                press.location,
                press.modifiers,
            );
            if app.key_action(&key, press.modifiers, press.text).is_some() {
                // A shortcut of Patina's: not for the program.
                continue;
            }
            let mode = app.focused().session.mode();
            let keypad = keys::keypad_final(press.physical, press.location, &key);
            let classic = keypad
                .and_then(|last| keys::encode_keypad(last, press.modifiers, mode))
                .or_else(|| keys::encode(&key, press.modifiers, press.text, mode))
                .unwrap_or_default();
            for repeat in [false, true] {
                let _ = app.update(Message::Key(press.event(repeat)));
                let new_way = sent(&app, id);
                // The way before the protocol: no stroke at all.
                let _ = app.key_pressed(&key, press.modifiers, press.text, keypad, None);
                let old_way = sent(&app, id);
                assert_eq!(new_way, old_way, "{:?} {:?}", press.key, press.modifiers);
                assert_eq!(new_way, classic, "{:?} {:?}", press.key, press.modifiers);
                written += usize::from(!new_way.is_empty());
                // A release sends nothing.
                release(&mut app, &press);
                assert_eq!(sent(&app, id), b"", "{:?}", press.key);
            }
        }
    }
    assert!(written > 200, "only {written} keys wrote anything");
}

#[test]
fn a_broadcast_gives_each_pane_the_encoding_its_program_asked_for() {
    let mut app = app();
    let a = app.focused().id;
    app.split_focused(Axis::Vertical);
    let b = app.focused().id;
    assert_ne!(a, b);
    let _ = app.start_ring(&[a, b], false);
    feed(&app, b, "\x1b[>1u");
    assert_eq!((flags(&app, a), flags(&app, b)), (0, 1));
    let (_, _) = (sent(&app, a), sent(&app, b));
    for c in ["l", "s"] {
        send(
            &mut app,
            &Press::new(character(c), Modifiers::empty(), Some(c)),
        );
    }
    // Text is text for both.
    assert_eq!(sent(&app, a), b"ls");
    assert_eq!(sent(&app, b), b"ls");
    assert_eq!(app.pane_by_id(a).unwrap().line.line(), "ls");
    assert_eq!(app.pane_by_id(b).unwrap().line.line(), "ls");
    // Ctrl+C: ETX for the classic pane, `CSI 99;5u` for the other; both line buffers read
    // the ETX and are empty again.
    send(
        &mut app,
        &Press::new(character("c"), Modifiers::CTRL, Some("\u{3}")),
    );
    assert_eq!(sent(&app, a), b"\x03");
    assert_eq!(sent(&app, b), b"\x1b[99;5u");
    assert_eq!(app.pane_by_id(a).unwrap().line.line(), "");
    assert_eq!(app.pane_by_id(b).unwrap().line.line(), "");
    // Escape: ESC and `CSI 27u`.
    send(
        &mut app,
        &Press::new(Key::Named(Named::Escape), Modifiers::empty(), None),
    );
    assert_eq!(sent(&app, a), b"\x1b");
    assert_eq!(sent(&app, b), b"\x1b[27u");
}

#[test]
fn word_keys_in_a_broadcast_reach_full_screen_programs_as_keys() {
    let mut app = app();
    let a = app.focused().id;
    app.split_focused(Axis::Vertical);
    let b = app.focused().id;
    let _ = app.start_ring(&[a, b], false);
    // vim in insert mode in `a`; the focus is on the shell in `b`, so the word keys apply.
    feed(&app, a, "\x1b[?1049h");
    let (_, _) = (sent(&app, a), sent(&app, b));
    let keys_and_readline: [(Named, Option<&'static str>, &[u8]); 4] = [
        (Named::Delete, None, b"\x1bd"),
        (Named::ArrowLeft, None, b"\x1bb"),
        (Named::ArrowRight, None, b"\x1bf"),
        (Named::Backspace, Some("\u{8}"), b"\x1b\x7f"),
    ];
    for (named, text, readline) in keys_and_readline {
        send(
            &mut app,
            &Press::new(Key::Named(named), Modifiers::CTRL, text),
        );
        assert_eq!(sent(&app, b), readline, "{named:?} for the shell");
        let mode = app.pane_by_id(a).unwrap().session.mode();
        let key = keys::encode(&Key::Named(named), Modifiers::CTRL, text, mode).unwrap();
        assert!(!key.is_empty());
        assert_ne!(key, readline);
        // ESC d would leave insert mode and start a delete: vim gets the key itself.
        assert_eq!(sent(&app, a), key, "{named:?} for the full-screen program");
    }
    assert_eq!(
        sent(&app, a).len() + sent(&app, b).len(),
        0,
        "nothing else was written"
    );
    // A full-screen program that asked for the protocol gets its encoding.
    feed(&app, a, "\x1b[>1u");
    assert_eq!(flags(&app, a), 1);
    send(
        &mut app,
        &Press::new(Key::Named(Named::Delete), Modifiers::CTRL, None),
    );
    assert_eq!(sent(&app, b), b"\x1bd");
    assert_eq!(sent(&app, a), b"\x1b[3;5~");
}

#[test]
fn the_live_host_guard_reads_the_classic_bytes_of_every_key() {
    let mut app = app();
    let id = app.focused().id;
    {
        let pane = app.pane_mut(id).expect("pane");
        pane.live = true;
        pane.host = Some("web-live-1".to_owned());
    }
    // All keys as escape codes: the program gets no plain text and no CR at all.
    feed(&app, id, "\x1b[>9u");
    assert_eq!(flags(&app, id), 9);
    let _ = sent(&app, id);
    for c in "rm -rf /tmp/patina-guard-none".chars() {
        let text: &'static str = Box::leak(c.to_string().into_boxed_str());
        send(
            &mut app,
            &Press::new(character(text), Modifiers::empty(), Some(text)),
        );
    }
    let typed = sent(&app, id);
    assert!(typed.starts_with(b"\x1b[114u\x1b[109u"), "{typed:?}");
    assert_eq!(
        app.focused().line.line(),
        "rm -rf /tmp/patina-guard-none",
        "the line buffer read the classic bytes"
    );
    send(
        &mut app,
        &Press::new(Key::Named(Named::Enter), Modifiers::empty(), None),
    );
    let pending = app.w.pending_run.clone().expect("Enter is held back");
    assert_eq!(pending.bytes, b"\r");
    assert_eq!(sent(&app, id), b"", "nothing went out");
    let _ = app.update(Message::Guard(guard::Msg::Run));
    assert!(app.w.pending_run.is_none());
    assert_eq!(sent(&app, id), b"\r", "Run sends the held Enter");
}

/// A live pane whose remote line editor pushed flag 1 only (reedline, crossterm REPLs), with
/// a dangerous command typed into it.
fn live_pane_on_flag_1() -> (App, PaneId) {
    let mut app = app();
    let id = app.focused().id;
    {
        let pane = app.pane_mut(id).expect("pane");
        pane.live = true;
        pane.host = Some("db-live-1".to_owned());
    }
    feed(&app, id, "\x1b[>1u");
    assert_eq!(flags(&app, id), 1);
    for c in "rm -rf /tmp/patina-guard-none".chars() {
        let text: &'static str = Box::leak(c.to_string().into_boxed_str());
        send(
            &mut app,
            &Press::new(character(text), Modifiers::empty(), Some(text)),
        );
    }
    assert_eq!(app.focused().line.line(), "rm -rf /tmp/patina-guard-none");
    let _ = sent(&app, id);
    (app, id)
}

#[test]
fn a_remapped_ctrl_key_under_flags_keeps_the_line_for_the_guard() {
    // Ctrl+С, Ctrl+Г and Ctrl+Ц on a Cyrillic layout: the classic way reads them as Ctrl+C,
    // Ctrl+U and Ctrl+W, the program gets the layout's own letter and may keep its line.
    // Ctrl+Ь and Ctrl+О read as Ctrl+M and Ctrl+J (CR and LF): no Enter for the guard either,
    // so the dangerous line is not asked about until a real Enter.
    for (letter, code, number) in [
        ("с", Code::KeyC, 1089),
        ("г", Code::KeyU, 1075),
        ("ц", Code::KeyW, 1094),
        ("ь", Code::KeyM, 1100),
        ("о", Code::KeyJ, 1086),
    ] {
        let (mut app, id) = live_pane_on_flag_1();
        send(
            &mut app,
            &Press::new(character(letter), Modifiers::CTRL, None).at(code),
        );
        assert_eq!(
            sent(&app, id),
            format!("\x1b[{number};5u").as_bytes(),
            "{letter}"
        );
        let line = &app.focused().line;
        assert_eq!(line.line(), "rm -rf /tmp/patina-guard-none", "{letter}");
        assert!(line.uncertain(), "{letter}");
        send(
            &mut app,
            &Press::new(Key::Named(Named::Enter), Modifiers::empty(), None),
        );
        let pending = app.w.pending_run.clone().expect("Enter is held back");
        assert!(pending.warning.uncertain, "{letter}");
        assert_eq!(sent(&app, id), b"", "{letter}: nothing went out");
    }
}

#[test]
fn a_remapped_enter_under_flags_does_not_reset_the_line() {
    // Ctrl+Ь (Ctrl+M) and Ctrl+О (Ctrl+J) by mistake in the middle of a command: the program
    // gets the layout's letter and keeps "shut", so the buffer must keep it too.
    for (letter, code, number) in [("ь", Code::KeyM, 1100), ("о", Code::KeyJ, 1086)] {
        let mut app = app();
        let id = app.focused().id;
        {
            let pane = app.pane_mut(id).expect("pane");
            pane.live = true;
            pane.host = Some("db-live-1".to_owned());
        }
        feed(&app, id, "\x1b[>1u");
        let type_text = |app: &mut App, text: &str| {
            for c in text.chars() {
                let text: &'static str = Box::leak(c.to_string().into_boxed_str());
                send(
                    app,
                    &Press::new(character(text), Modifiers::empty(), Some(text)),
                );
            }
        };
        type_text(&mut app, "shut");
        let _ = sent(&app, id);
        send(
            &mut app,
            &Press::new(character(letter), Modifiers::CTRL, None).at(code),
        );
        assert_eq!(
            sent(&app, id),
            format!("\x1b[{number};5u").as_bytes(),
            "{letter}"
        );
        assert!(app.w.pending_run.is_none(), "{letter}: not an Enter");
        let line = &app.focused().line;
        assert_eq!(line.line(), "shut", "{letter}");
        assert!(line.uncertain(), "{letter}");
        type_text(&mut app, "down -h now");
        let _ = sent(&app, id);
        send(
            &mut app,
            &Press::new(Key::Named(Named::Enter), Modifiers::empty(), None),
        );
        let pending = app.w.pending_run.clone().expect("Enter is held back");
        assert!(pending.warning.uncertain, "{letter}");
        assert_eq!(sent(&app, id), b"", "{letter}: nothing went out");
    }
}

#[test]
fn a_latin_ctrl_c_under_flags_still_clears_the_line() {
    let (mut app, id) = live_pane_on_flag_1();
    send(
        &mut app,
        &Press::new(character("c"), Modifiers::CTRL, None).at(Code::KeyC),
    );
    assert_eq!(sent(&app, id), b"\x1b[99;5u");
    assert_eq!(app.focused().line.line(), "");
    assert!(!app.focused().line.uncertain());
    send(
        &mut app,
        &Press::new(Key::Named(Named::Enter), Modifiers::empty(), None),
    );
    assert!(app.w.pending_run.is_none(), "an empty line does not ask");
    assert_eq!(sent(&app, id), b"\r");
}

#[test]
fn releases_go_only_to_panes_that_got_the_press() {
    let mut app = app();
    let id = app.focused().id;
    feed(&app, id, "\x1b[>3u");
    let _ = sent(&app, id);
    let a = Press::new(character("a"), Modifiers::empty(), Some("a")).at(Code::KeyA);
    send(&mut app, &a);
    assert_eq!(sent(&app, id), b"a");
    let _ = app.update(Message::Key(a.event(true)));
    assert_eq!(sent(&app, id), b"a", "a repeat of a text key is text");
    release(&mut app, &a);
    assert_eq!(sent(&app, id), b"\x1b[97;1:3u");
    // Released twice: the second has no press.
    release(&mut app, &a);
    assert_eq!(sent(&app, id), b"");
    // A shortcut (Copy) never reaches the program: neither its press nor its release.
    let copy = Press::new(character("C"), Modifiers::CTRL | Modifiers::SHIFT, None).at(Code::KeyC);
    send(&mut app, &copy);
    release(&mut app, &copy);
    assert_eq!(sent(&app, id), b"");
    // The window lost the focus between press and release: the release goes out then, and
    // the real one later finds nothing.
    send(&mut app, &a);
    assert_eq!(sent(&app, id), b"a");
    let _ = app.update(Message::WindowFocus(false));
    assert_eq!(sent(&app, id), b"\x1b[97;1:3u");
    release(&mut app, &a);
    assert_eq!(sent(&app, id), b"");
    let _ = app.update(Message::WindowFocus(true));
    // A key without a physical code is not followed (it could not be told from another).
    let unknown = Press::new(character("b"), Modifiers::empty(), Some("b"));
    send(&mut app, &unknown);
    assert_eq!(sent(&app, id), b"b");
    release(&mut app, &unknown);
    let _ = app.update(Message::WindowFocus(false));
    assert_eq!(sent(&app, id), b"");
    let _ = app.update(Message::WindowFocus(true));
}

#[test]
fn losing_the_focus_releases_a_held_modifier() {
    let mut app = app();
    let id = app.focused().id;
    // All keys and event types (key viewers, games, crossterm programs).
    feed(&app, id, "\x1b[>10u");
    let _ = sent(&app, id);
    let alt = Press {
        key: Key::Named(Named::Alt),
        modified: Key::Named(Named::Alt),
        physical: Physical::Code(Code::AltLeft),
        location: Location::Left,
        modifiers: Modifiers::ALT,
        text: None,
    };
    send(&mut app, &alt);
    assert_eq!(sent(&app, id), b"\x1b[57443;3u");
    // Alt+Tab to another window: its release goes there, so the program gets one now.
    let _ = app.update(Message::WindowFocus(false));
    assert_eq!(sent(&app, id), b"\x1b[57443;1:3u");
    let _ = app.update(Message::WindowFocus(true));
    release(&mut app, &alt);
    assert_eq!(sent(&app, id), b"", "released once");
}

#[test]
fn a_shortcut_shows_a_program_only_the_modifiers_of_its_chord() {
    let mut app = app();
    let id = app.focused().id;
    feed(&app, id, "\x1b[>10u");
    let _ = sent(&app, id);
    let ctrl = Press {
        key: Key::Named(Named::Control),
        modified: Key::Named(Named::Control),
        physical: Physical::Code(Code::ControlLeft),
        location: Location::Left,
        modifiers: Modifiers::CTRL,
        text: None,
    };
    let shift = Press {
        key: Key::Named(Named::Shift),
        modified: Key::Named(Named::Shift),
        physical: Physical::Code(Code::ShiftLeft),
        location: Location::Left,
        modifiers: Modifiers::CTRL | Modifiers::SHIFT,
        text: None,
    };
    // Ctrl+Shift+C: Copy, a shortcut of Patina's.
    let c = Press::new(character("C"), Modifiers::CTRL | Modifiers::SHIFT, None).at(Code::KeyC);
    send(&mut app, &ctrl);
    send(&mut app, &shift);
    send(&mut app, &c);
    release(&mut app, &c);
    release(&mut app, &shift);
    release(&mut app, &ctrl);
    let got = String::from_utf8(sent(&app, id)).expect("text");
    assert_eq!(
        got, "\x1b[57442;5u\x1b[57441;6u\x1b[57441;1:3u\x1b[57442;1:3u",
        "only the modifiers of the chord, never its C (99)"
    );
}

#[test]
fn modifier_keys_reach_only_programs_that_ask_for_all_keys() {
    let mut app = app();
    let id = app.focused().id;
    let shift = Press::new(Key::Named(Named::Shift), Modifiers::SHIFT, None);
    feed(&app, id, "\x1b[>1u");
    let _ = sent(&app, id);
    send(&mut app, &shift);
    assert_eq!(sent(&app, id), b"");
    feed(&app, id, "\x1b[>8u");
    send(&mut app, &shift);
    assert_eq!(sent(&app, id), b"\x1b[57441;2u");
    assert_eq!(app.focused().line.line(), "", "nothing for the line buffer");
}

#[test]
fn the_screens_keep_their_own_flags() {
    let mut app = app();
    let id = app.focused().id;
    let escape = Press::new(Key::Named(Named::Escape), Modifiers::empty(), None);
    feed(&app, id, "\x1b[>1u");
    let _ = sent(&app, id);
    send(&mut app, &escape);
    assert_eq!(sent(&app, id), b"\x1b[27u");
    // A full-screen program that did not ask: classic keys there.
    feed(&app, id, "\x1b[?1049h");
    assert_eq!(flags(&app, id), 0);
    send(&mut app, &escape);
    assert_eq!(sent(&app, id), b"\x1b");
    feed(&app, id, "\x1b[?1049l");
    send(&mut app, &escape);
    assert_eq!(sent(&app, id), b"\x1b[27u");
    // A reset forgets everything.
    feed(&app, id, "\x1bc");
    send(&mut app, &escape);
    assert_eq!(sent(&app, id), b"\x1b");
}

#[test]
fn switching_the_protocol_off_gives_every_program_the_classic_keys() {
    let mut app = app();
    let id = app.focused().id;
    feed(&app, id, "\x1b[>1u");
    assert_eq!(flags(&app, id), 1);
    let mut settings = app.settings.clone();
    settings.terminal.kitty_keyboard = false;
    let _ = app.update(Message::settings_changed(settings.clone()));
    assert_eq!(flags(&app, id), 0, "the running program's flags are gone");
    feed(&app, id, "\x1b[>1u");
    assert_eq!(flags(&app, id), 0, "and cannot be set again");
    let _ = sent(&app, id);
    send(
        &mut app,
        &Press::new(character("c"), Modifiers::CTRL, Some("\u{3}")),
    );
    assert_eq!(sent(&app, id), b"\x03");
    // On again: programs may ask again.
    settings.terminal.kitty_keyboard = true;
    let _ = app.update(Message::settings_changed(settings));
    feed(&app, id, "\x1b[>1u");
    assert_eq!(flags(&app, id), 1);
}

#[test]
fn a_paste_into_a_pane_with_all_flags_is_a_paste() {
    let mut app = app();
    let id = app.focused().id;
    feed(&app, id, "\x1b[>31u\x1b[?2004h");
    let _ = sent(&app, id);
    let _ = app.update(Message::Paste(Some("echo a".to_owned())));
    assert_eq!(
        sent(&app, id),
        b"\x1b[200~echo a\x1b[201~",
        "bracketed text, no key codes"
    );
}
