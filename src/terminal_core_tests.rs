// SPDX-License-Identifier: GPL-3.0-or-later
//! The terminal as a user feels it, with the rebuilt shell around it: what keys, pastes and
//! program output do with every module on and with every module off.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use crate::modules::BUILTINS;
use crate::test_env::{app, key_press};
use crate::{App, Message};

fn sent(app: &App) -> Vec<u8> {
    app.focused().session.take_sent()
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        let s = c.to_string();
        let _ = app.update(key_press(
            Key::Character(s.as_str().into()),
            Modifiers::empty(),
            Some(&s),
        ));
    }
}

fn all_off(app: &mut App) {
    for module in BUILTINS {
        let _ = app.switch_module(module.id, false);
    }
}

#[test]
fn keys_and_pastes_reach_the_shell_with_every_module_on_and_off() {
    for off in [false, true] {
        let mut app = app();
        if off {
            all_off(&mut app);
        }
        let _ = sent(&app);
        type_text(&mut app, "ls");
        assert_eq!(sent(&app), b"ls", "off={off}");
        let _ = app.update(key_press(
            Key::Character("c".into()),
            Modifiers::CTRL,
            Some("\u{3}"),
        ));
        assert_eq!(sent(&app), b"\x03", "off={off}");
        let _ = app.update(key_press(
            Key::Named(Named::Enter),
            Modifiers::empty(),
            None,
        ));
        assert_eq!(sent(&app), b"\r", "off={off}");
        let _ = app.update(Message::Paste(Some("echo one".into())));
        assert_eq!(sent(&app), b"echo one", "off={off}");
        let _ = app.update(Message::Paste(Some("echo a\necho b\n".into())));
        assert_eq!(sent(&app), b"echo a\recho b\r", "off={off}");
        let _ = app.update(key_press(
            Key::Named(Named::ArrowLeft),
            Modifiers::CTRL,
            None,
        ));
        assert_eq!(sent(&app), b"\x1bb", "off={off}");
    }
}

/// The word keys type into the shell prompt; with a dock panel holding the keyboard they would
/// delete or move over words of a command line the user is not looking at.
#[test]
fn word_keys_stay_in_a_dock_panel_that_has_the_keyboard() {
    use crate::sidebar::Panel;
    for panel in [Panel::Files, Panel::Hosts, Panel::Runbooks] {
        let mut app = app();
        let _ = app.toggle_sidebar(panel);
        assert!(app.w.sidebar.focused, "{panel:?}");
        let _ = sent(&app);
        for (key, text) in [
            (Named::Backspace, Some("\u{8}")),
            (Named::Delete, None),
            (Named::ArrowLeft, None),
            (Named::ArrowRight, None),
        ] {
            let _ = app.update(key_press(Key::Named(key), Modifiers::CTRL, text));
            assert_eq!(sent(&app), b"", "{panel:?} {key:?}");
        }
        // Escape gives the keyboard back: the keys type again.
        let _ = app.update(key_press(
            Key::Named(Named::Escape),
            Modifiers::empty(),
            None,
        ));
        let _ = sent(&app);
        let _ = app.update(key_press(
            Key::Named(Named::ArrowLeft),
            Modifiers::CTRL,
            None,
        ));
        assert_eq!(sent(&app), b"\x1bb", "{panel:?}");
    }
}
