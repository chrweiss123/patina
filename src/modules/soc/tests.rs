// SPDX-License-Identifier: GPL-3.0-or-later
//! The `soc` module: on and off with the window open, and what "off" means: no command or palette
//! entry, no settings section, no entry in the context menu, no mark in the terminal, no card; a
//! triage set that runs is stopped; the settings and the triage sets of the user stay.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use super::triage::{self, Loaded};
use super::triage_card::{Msg, Stage};
use crate::i18n::{self, Lang};
use crate::menu;
use crate::modules::probe::*;
use crate::session::{PaneId, Shell};
use crate::{App, Message};

const COMMANDS: &[&str] = &[
    "soc.timeline",
    "soc.triage",
    "soc.decode",
    "soc.iocs.find",
    "soc.iocs.block",
    "soc.iocs.copy",
    "soc.iocs.copy-defanged",
];

const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

/// An app whose pane runs `sleep` (no shell): what Patina sends is read back from the session.
fn app() -> App {
    let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
    let mut app = App::with_shell(Some(shell)).0;
    app.w.window = Some(iced::window::Id::unique());
    app
}

fn feed(app: &App, pane: PaneId, text: &str) {
    crate::blocks::tests::feed_session(&app.any_pane(pane).expect("pane").session, text);
}

/// The focused pane shows `text` with all of it selected.
fn select(app: &App, text: &str) {
    feed(app, app.focused().id, &format!("{text}\r\n"));
    app.focused().session.select_all();
}

/// Whether the context menu of a right click has the message `wanted`.
fn menu_offers(app: &mut App, wanted: impl Fn(PaneId) -> menu::Message) -> bool {
    let id = app.focused().id;
    let state = right_click(app);
    menu_rows(app, &state).contains(&wanted(id))
}

#[test]
fn off_takes_the_commands_and_the_settings_away_and_on_brings_them_back() {
    let mut app = app();
    select(&app, "aGVsbG8gd29ybGQ=");
    for command in COMMANDS {
        assert!(app.keymap.ids().contains(&id(command)), "{command}");
    }
    let ids = palette_ids(&app);
    for command in ["soc.timeline", "soc.triage", "soc.decode", "soc.iocs.find"] {
        assert!(ids.contains(&format!("cmd:{command}")), "{command}");
    }
    // The two entries of the menu on a marked indicator are not in the palette.
    assert!(!ids.contains(&"cmd:soc.iocs.copy".to_owned()));
    assert!(!ids.contains(&"cmd:soc.iocs.copy-defanged".to_owned()));
    assert!(settings_has_section(&mut app, "soc"));

    let _ = app.switch_module("soc", false);
    assert!(!app.modules.is_enabled("soc"));
    let ids = palette_ids(&app);
    assert!(!ids.iter().any(|id| id.starts_with("cmd:soc.")), "{ids:?}");
    assert!(!settings_has_section(&mut app, "soc"));
    for command in COMMANDS {
        let result = app.run_command_with(
            &id(command),
            &patina_commands::Args::new(),
            &patina_commands::Caller::User,
            &crate::command_rights::CommandRights,
        );
        assert!(
            matches!(result, Err(patina_commands::RunError::Disabled(_))),
            "{command}: {result:?}"
        );
    }

    let _ = app.switch_module("soc", true);
    assert!(palette_ids(&app).contains(&"cmd:soc.decode".to_owned()));
    assert!(settings_has_section(&mut app, "soc"));
}

#[test]
fn the_context_menu_offers_decode_and_find_only_while_the_module_is_on() {
    let mut app = app();
    select(&app, "aGVsbG8gd29ybGQ=");
    assert!(menu_offers(&mut app, menu::Message::Decode));
    assert!(menu_offers(&mut app, menu::Message::FindIocs));
    let _ = app.switch_module("soc", false);
    assert!(!menu_offers(&mut app, menu::Message::Decode));
    assert!(!menu_offers(&mut app, menu::Message::FindIocs));
    // Not even a message from a menu that was open before opens a card.
    let id = app.focused().id;
    let _ = app.update(Message::Menu(menu::Message::Decode(id)));
    let _ = app.update(Message::Menu(menu::Message::FindIocs(id)));
    assert!(app.w.decoder.is_none() && app.w.iocs.is_none());
    let _ = app.switch_module("soc", true);
    assert!(menu_offers(&mut app, menu::Message::Decode));
}

#[test]
fn the_cards_close_and_the_marks_go_when_it_goes_off_and_the_settings_stay() {
    let mut app = app();
    app.settings.terminal.mark_iocs = true;
    assert!(app.ioc_marker(app.focused()).is_some());
    select(&app, "198.51.100.7");
    let id = app.focused().id;
    let _ = app.update(Message::Menu(menu::Message::Decode(id)));
    assert!(app.w.decoder.is_some());
    let _ = app.update(Message::Menu(menu::Message::FindIocs(id)));
    assert!(app.w.iocs.is_some());
    let _ = app.open_timeline();
    assert!(app.w.timeline.is_some());

    let _ = app.switch_module("soc", false);
    assert!(app.w.decoder.is_none());
    assert!(app.w.iocs.is_none());
    assert!(app.w.timeline.is_none());
    assert!(app.w.triage.is_none());
    // No marks in the terminal, no card by any way in; the setting stays as it was.
    assert!(app.ioc_marker(app.focused()).is_none());
    assert!(app.settings.terminal.mark_iocs);
    let _ = app.open_timeline();
    let _ = app.open_triage();
    assert!(app.w.timeline.is_none() && app.w.triage.is_none());

    let _ = app.switch_module("soc", true);
    assert!(app.ioc_marker(app.focused()).is_some());
    let _ = app.open_timeline();
    assert!(app.w.timeline.is_some());
}

#[test]
fn a_triage_set_that_runs_is_stopped_with_ctrl_c_when_the_module_goes_off() {
    let mut app = app();
    let dir = crate::test_dir::TempDir::new();
    app.settings.recording.folder = dir.path().display().to_string();
    let pane = app.focused().id;
    let _ = app.open_triage();
    app.w.triage.as_mut().expect("card").loaded = Loaded {
        sets: vec![triage::parse(
            "test",
            "name = \"ops-day look\"\ntimeout = 5\ncommands = [\"who\", \"uptime\"]",
            false,
            &[],
        )
        .expect("set")],
        refused: Vec::new(),
    };
    feed(&app, pane, PROMPT);
    let _ = app.triage_event(super::triage_app::Event::Ui(Msg::Approve));
    let _ = app.triage_key(&Key::Named(Named::Enter), Modifiers::CTRL, false);
    let card = app.w.triage.as_ref().expect("card");
    assert_eq!(card.stage, Stage::Running);
    let sent = |app: &App| {
        String::from_utf8_lossy(&app.any_pane(pane).expect("pane").session.take_sent()).into_owned()
    };
    assert_eq!(sent(&app), "who\r");

    let _ = app.switch_module("soc", false);
    // Ctrl+C went to the pane, the card is gone, nothing more is sent.
    assert_eq!(sent(&app), "\x03");
    assert!(app.w.triage.is_none());
    let _ = app.triage_event(super::triage_app::Event::Next(1, 1));
    assert_eq!(sent(&app), "");
}

#[test]
fn the_texts_are_in_german_and_english() {
    let _reset = ResetLanguage;
    let app = app();
    assert_eq!(app.keymap.title_of("soc.decode"), "Decode selection");
    i18n::set_language(Lang::De);
    assert_eq!(app.keymap.title_of("soc.decode"), "Auswahl dekodieren");
    assert_eq!(
        app.keymap.title_of("soc.timeline"),
        "Zeitleiste aller Panes …"
    );
    assert_eq!(
        app.keymap.title_of("soc.iocs.block"),
        "Befehlsblock: IOCs in der Ausgabe suchen"
    );
    assert_eq!(
        crate::modules::mt("soc", "triage-stopped-off"),
        "Angehalten: die SOC-Werkzeuge wurden ausgeschaltet."
    );
    // The palette offers the German title (the other language is searched too).
    select(&app, "aGVsbG8gd29ybGQ=");
    let entries = crate::palette_entries::build(&app.palette_snapshot());
    let entry = entries
        .iter()
        .find(|entry| entry.id == "cmd:soc.decode")
        .expect("offered with a selection");
    assert_eq!(entry.title, "Auswahl dekodieren");
    assert_eq!(entry.alt_title.as_deref(), Some("Decode selection"));
}

#[test]
fn log_highlighting_and_the_timestamp_hover_go_with_the_module_and_its_ioc_lists_are_not_read() {
    let dir = crate::test_dir::TempDir::new();
    let list = dir.0.join("iocs.txt");
    std::fs::write(&list, "evil.example\n198.51.100.9\n").unwrap();
    let mut app = app();
    app.settings.terminal.log_highlight = true;
    app.settings.terminal.ioc_files = vec![list.display().to_string()];
    app.apply_log_highlight();
    assert!(app.log_highlighter(app.focused()).is_some());
    assert_eq!(app.loghl.highlighter.iocs().len(), 2);
    assert!(app.time_hover_on());

    let _ = app.switch_module("soc", false);
    assert!(app.log_highlighter(app.focused()).is_none());
    assert!(!app.time_hover_on());
    assert!(
        app.loghl.highlighter.iocs().is_empty(),
        "the lists are dropped and not read while it is off"
    );
    // A profile that asks for the highlighting gets none either; the settings stay.
    app.settings.profiles.list.push(crate::profiles::Profile {
        name: "Logs".to_owned(),
        log_highlight: Some(true),
        ..Default::default()
    });
    app.apply_log_highlight();
    assert!(app.loghl.highlighter.iocs().is_empty());
    assert!(app.settings.terminal.log_highlight && app.settings.terminal.time_hover);

    let _ = app.switch_module("soc", true);
    assert!(app.log_highlighter(app.focused()).is_some());
    assert_eq!(app.loghl.highlighter.iocs().len(), 2);
    assert!(app.time_hover_on());
}
