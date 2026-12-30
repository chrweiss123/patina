// SPDX-License-Identifier: GPL-3.0-or-later
//! The `presentation` module: on and off with the window open, what is gone while it is off, and
//! the rule that the masking is never left running, nor dropped silently.

use super::*;
use crate::i18n::{self, Lang};
use crate::modules::probe::*;
use crate::modules::{mt_in, ModulesApp};

fn app() -> crate::App {
    crate::test_env::app()
}

#[test]
fn off_takes_the_command_shortcut_palette_entry_and_settings_section_away_and_on_brings_them_back()
{
    let mut app = app();
    assert!(palette_ids(&app).contains(&"cmd:presentation.toggle".to_owned()));
    assert_eq!(
        key_command(&app, "p", CSA),
        Some(id("presentation.toggle")),
        "the chord of 2.x did not change"
    );
    assert_eq!(
        app.keymap.title_of("presentation.toggle"),
        "Presentation mode on or off"
    );
    assert!(settings_has_section(&mut app, "presentation"));
    assert!(
        crate::titlebar::presentation_space(1400.0) > 0.0,
        "the button has its room"
    );

    let _ = app.switch_module("presentation", false);
    assert!(!app.modules.is_enabled("presentation"));
    assert!(!palette_ids(&app).contains(&"cmd:presentation.toggle".to_owned()));
    assert_eq!(
        key_command(&app, "p", CSA),
        None,
        "the key reaches the program"
    );
    assert!(!settings_has_section(&mut app, "presentation"));
    assert_eq!(
        crate::titlebar::presentation_space(1400.0),
        0.0,
        "no button, no room for it"
    );
    // A caller that asks for the command is refused, and nothing turns the mode on.
    let _ = app.run_user_command("presentation.toggle");
    assert!(!app.present.on);
    let _ = app.present_toggle();
    assert!(
        !app.present.on,
        "nothing switches the mode on while the module is off"
    );
    let _ = app.present_open_menu();
    assert!(app.present.menu.is_none(), "no menu either");

    let _ = app.switch_module("presentation", true);
    assert!(palette_ids(&app).contains(&"cmd:presentation.toggle".to_owned()));
    assert_eq!(key_command(&app, "p", CSA), Some(id("presentation.toggle")));
    assert!(settings_has_section(&mut app, "presentation"));
    assert!(crate::titlebar::presentation_space(1400.0) > 0.0);
    let _ = app.run_user_command("presentation.toggle");
    assert!(app.present.on, "the command works again");
}

#[test]
fn switching_the_module_off_while_the_mode_is_on_ends_the_mode_and_says_so() {
    let mut app = app();
    app.present_know(&["db1.example.org"], &["alice"]);
    let _ = app.run_user_command("presentation.toggle");
    assert!(app.present.on);
    assert!(app.present_masker().is_some());
    assert!(!app
        .present_text("alice@db1.example.org".to_owned())
        .contains("alice"));
    app.present.menu = Some((app.w.key, iced::Point::ORIGIN));

    let _ = app.switch_module("presentation", false);
    // Ended, not hidden-but-on: no mode, no masking object, no menu.
    assert!(!app.present.on);
    assert!(app.present_masker().is_none());
    assert!(app.present.menu.is_none());
    assert_eq!(
        app.present_text("alice@db1.example.org".to_owned()),
        "alice@db1.example.org"
    );
    assert!(
        app.notices.iter().any(|n| n.contains("was ended")),
        "the user is told: {:?}",
        app.notices
    );
    // Switching the module on again does not bring the mode back: it is never saved.
    let _ = app.switch_module("presentation", true);
    assert!(!app.present.on);
}

#[test]
fn the_choice_of_what_is_masked_stays_while_the_module_is_off() {
    let mut app = app();
    app.settings.presentation.mask = vec![crate::modules::case::evidence::redact::Category::Ip];
    let _ = app.switch_module("presentation", false);
    assert_eq!(
        app.settings.presentation.mask,
        vec![crate::modules::case::evidence::redact::Category::Ip]
    );
    let _ = app.switch_module("presentation", true);
    assert_eq!(
        app.settings.presentation.mask,
        vec![crate::modules::case::evidence::redact::Category::Ip]
    );
}

#[test]
fn the_texts_are_in_german_and_english() {
    let _reset = ResetLanguage;
    let modules = ModulesApp::open(None);
    let id = patina_ids::ModuleId("presentation".to_owned());
    for msg in [
        "module-title",
        "module-summary",
        "module-short",
        "module-adds",
    ] {
        for lang in [Lang::En, Lang::De] {
            let text = modules.text(lang, &id, &patina_ids::MsgRef::new(msg));
            assert_ne!(text, msg);
        }
    }
    assert_eq!(
        mt_in(Lang::De, ID, "toast-off"),
        "Präsentationsmodus ist aus."
    );
    assert_eq!(
        mt_in(Lang::En, ID, "toast-off"),
        "Presentation mode is off."
    );
    // The plural of the skipped patterns.
    i18n::set_language(Lang::De);
    assert_eq!(
        crate::modules::mtn(ID, "skipped", 1),
        "1 eigenes Muster ist nicht verwendbar und wird übersprungen."
    );
    assert!(crate::modules::mtn(ID, "skipped", 3).starts_with("3 eigene Muster"));
    // The toast of a switch comes in German.
    let mut app = app();
    i18n::set_language(Lang::De);
    let _ = app.run_user_command("presentation.toggle");
    assert_eq!(
        toast(&app),
        Some("Präsentationsmodus ist an: Bildschirm und Kopien sind maskiert.")
    );
    let _ = app.switch_module("presentation", false);
    assert!(app.notices.contains(
        &"Der Präsentationsmodus wurde beendet, weil sein Modul abgeschaltet wurde.".to_owned()
    ));
}
