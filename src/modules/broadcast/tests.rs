// SPDX-License-Identifier: GPL-3.0-or-later
//! The `broadcast` module: on and off with the window open, and what "off" means: no command,
//! shortcut, button, palette entry or settings section, no way into a broadcast, and a running one
//! ends in every window, while the data (saved selections, history, settings) stays.

use super::ring::Origin;
use crate::i18n::{self, Lang};
use crate::modules::probe::*;
use crate::pages::Axis;
use crate::session::PaneId;
use crate::App;

fn app() -> App {
    crate::test_env::app()
}

/// An app with three panes in the tab and a broadcast over the first two.
fn app_with_broadcast() -> (App, [PaneId; 3]) {
    let mut app = app();
    app.split_focused(Axis::Vertical);
    app.split_focused(Axis::Vertical);
    let ids = app
        .tab()
        .ordered_panes()
        .map(|pane| pane.id)
        .collect::<Vec<_>>();
    // The focused pane and one more take part; the third does not.
    let focused = app.focused().id;
    let mut ids = ids;
    ids.sort_by_key(|id| *id != focused);
    let _ = app.start_ring(&ids[..2], false);
    (app, [ids[0], ids[1], ids[2]])
}

const COMMANDS: &[&str] = &[
    "broadcast.menu",
    "broadcast.input.toggle",
    "broadcast.start.tab",
    "broadcast.start.group",
    "broadcast.stop",
    "broadcast.pick",
    "broadcast.click",
    "broadcast.result",
    "broadcast.copy-hosts",
    "broadcast.pane.toggle",
];

#[test]
fn off_takes_commands_shortcuts_palette_entries_the_button_and_the_settings_away_and_on_brings_them_back(
) {
    let mut app = app();
    for command in COMMANDS {
        assert!(app.keymap.ids().contains(&id(command)), "{command}");
    }
    assert_eq!(key_command(&app, "b", CS), Some(id("broadcast.menu")));
    assert_eq!(
        key_command(&app, "i", CS),
        Some(id("broadcast.input.toggle"))
    );
    assert!(palette_ids(&app).contains(&"cmd:broadcast.menu".to_owned()));
    assert!(palette_ids(&app).contains(&"cmd:broadcast.pick".to_owned()));
    assert!(settings_has_section(&mut app, "broadcast"));
    let with_button = crate::titlebar::presentation_space(1400.0);
    let wide = crate::titlebar::broadcast_anchor(1400.0, false);

    let _ = app.switch_module("broadcast", false);
    assert!(!app.modules.is_enabled("broadcast"));
    assert_eq!(
        key_command(&app, "b", CS),
        None,
        "the key reaches the program"
    );
    assert_eq!(key_command(&app, "i", CS), None);
    let ids = palette_ids(&app);
    assert!(
        !ids.iter().any(|id| id.starts_with("cmd:broadcast.")),
        "{ids:?}"
    );
    assert!(!settings_has_section(&mut app, "broadcast"));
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
    // The button and the room for it leave the header bar, and the presentation button moves up.
    assert_eq!(crate::titlebar::presentation_space(1400.0), with_button);
    // The presentation button takes the place the broadcast button had.
    let presentation = crate::titlebar::presentation_anchor(1400.0, false);
    assert_eq!(presentation.x, wide.x);

    let _ = app.switch_module("broadcast", true);
    assert_eq!(key_command(&app, "b", CS), Some(id("broadcast.menu")));
    assert!(palette_ids(&app).contains(&"cmd:broadcast.pick".to_owned()));
    assert!(settings_has_section(&mut app, "broadcast"));
    assert_eq!(crate::titlebar::broadcast_anchor(1400.0, false), wide);
}

#[test]
fn a_running_broadcast_ends_everywhere_when_the_module_goes_off_and_nothing_starts_a_new_one() {
    let (mut app, ids) = app_with_broadcast();
    let mut members = app.input_targets(Origin::Typed(ids[0]));
    members.sort_unstable();
    let mut expected = vec![ids[0], ids[1]];
    expected.sort_unstable();
    assert_eq!(members, expected);
    // An input line, the menu and the context menu entry exist while it runs.
    let _ = app.run_user_command("broadcast.input.toggle");
    assert!(app.tab().input_line.is_some());
    let _ = app.run_user_command("broadcast.menu");
    assert!(app.w.broadcast_menu.is_some());
    app.any_pane_mut(ids[1]).unwrap().broadcast_excluded = true;

    let _ = app.switch_module("broadcast", false);
    // No ring is left in any pane, typing reaches the focused pane alone, the lines and menus closed.
    for id in ids {
        assert!(app.any_pane(id).unwrap().ring.is_none(), "{id}");
        assert_eq!(app.input_targets(Origin::Typed(id)), [id]);
    }
    assert!(!app.tab().broadcasting());
    assert!(app.tab().input_line.is_none());
    assert!(app.w.broadcast_menu.is_none());
    assert!(app.w.broadcast_pick.is_none());
    // Its data stays: the mark of a pane that was left out.
    assert!(app.any_pane(ids[1]).unwrap().broadcast_excluded);
    // Nothing starts one, not the command, not the code behind it.
    let _ = app.run_user_command("broadcast.start.tab");
    app.set_broadcast(app.w.active, true);
    let _ = app.start_ring(&ids, true);
    assert!(!app.tab().broadcasting());
    assert_eq!(app.input_targets(Origin::Typed(ids[0])), [ids[0]]);
    // A group that wants to broadcast by default does not.
    app.settings.broadcast.groups_default = true;
    let _ = app.open_group(
        "DNS".to_owned(),
        (1..=2)
            .map(|i| crate::group::Member {
                title: format!("host-{i}"),
                program: crate::test_env::sh(),
                args: Vec::new(),
                live: false,
                host: None,
                launch: None,
            })
            .collect(),
        crate::group::DEFAULT_PER_TAB,
        crate::group::Layout::Distributed,
        true,
    );
    assert!(!app.tab().broadcasting());

    // On again: it can start again (the broadcast itself does not come back).
    let _ = app.switch_module("broadcast", true);
    assert!(!app.tab().broadcasting());
    app.set_broadcast(app.w.active, true);
    assert!(app.tab().broadcasting());
}

#[test]
fn saved_selections_history_and_settings_stay_while_it_is_off() {
    let mut app = app();
    app.settings.broadcast.confirm_commands = vec!["rm *".to_owned()];
    let selection = super::saved::from_texts("DNS live", "dns-1", "dns-*").expect("a selection");
    app.selections.upsert(selection).expect("kept in memory");
    let before = app.selections.list.clone();
    assert_eq!(before.len(), 1);
    assert!(palette_ids(&app)
        .iter()
        .any(|id| id.starts_with("broadcast:sel:")));
    let _ = app.switch_module("broadcast", false);
    assert_eq!(app.selections.list, before);
    assert_eq!(app.settings.broadcast.confirm_commands, ["rm *"]);
    assert!(
        !palette_ids(&app)
            .iter()
            .any(|id| id.starts_with("broadcast:")),
        "its saved selections are not offered"
    );
    let _ = app.switch_module("broadcast", true);
    assert!(palette_ids(&app)
        .iter()
        .any(|id| id.starts_with("broadcast:sel:")));
    assert_eq!(app.selections.list, before);
}

#[test]
fn the_context_menu_entry_of_the_broadcast_follows_the_module() {
    let (mut app, _) = app_with_broadcast();
    let state = right_click(&mut app);
    assert!(
        menu_rows(&app, &state)
            .iter()
            .any(|row| matches!(row, crate::menu::Message::ToggleBroadcastPane(_))),
        "a member can leave"
    );
    let _ = app.switch_module("broadcast", false);
    let state = right_click(&mut app);
    assert!(
        !menu_rows(&app, &state)
            .iter()
            .any(|row| matches!(row, crate::menu::Message::ToggleBroadcastPane(_))),
        "the entry is gone"
    );
}

#[test]
fn the_texts_are_in_german_and_english() {
    let _reset = ResetLanguage;
    let (mut app, _) = app_with_broadcast();
    assert_eq!(app.keymap.title_of("broadcast.stop"), "Stop broadcast");
    i18n::set_language(Lang::De);
    assert_eq!(app.keymap.title_of("broadcast.stop"), "Broadcast beenden");
    assert_eq!(app.keymap.title_of("broadcast.menu"), "Broadcast-Menü");
    // The title of the pane entry follows the state, in both languages.
    let title = |app: &App| {
        crate::palette_entries::build(&app.palette_snapshot())
            .into_iter()
            .find(|entry| entry.id == "cmd:broadcast.pane.toggle")
            .map(|entry| (entry.title, entry.alt_title))
    };
    let (german, english) = title(&app).expect("a member is focused");
    assert_eq!(german, "Dieses Pane vom Broadcast ausnehmen");
    assert_eq!(english.as_deref(), Some("Exclude this pane from broadcast"));
    app.focused_mut().broadcast_excluded = true;
    assert_eq!(
        title(&app).map(|titles| titles.0).as_deref(),
        Some("Dieses Pane wieder in den Broadcast aufnehmen")
    );
    // Texts of its cards and notices come from its own catalogue.
    assert_eq!(
        crate::modules::mta("broadcast", "saved-name", &[("name", "DNS")]),
        "„DNS“ gespeichert."
    );
    let _ = app.switch_module("broadcast", false);
}

/// The live host pattern and the commands that need confirmation guard a single live pane as well
/// (`docs/live-hosts.md`), so their rows stay on the page while the module is off, and the guard
/// still takes the pattern.
#[test]
fn the_live_host_settings_stay_while_the_module_is_off() {
    let mut app = app();
    app.settings.broadcast.live_pattern = "prod-*".to_owned();
    let _ = app.switch_module("broadcast", false);
    app.open_settings();
    let schema = &app
        .settings_dialog
        .as_ref()
        .expect("the settings open")
        .schema;
    for key in ["broadcast.live_pattern", "broadcast.confirm_commands"] {
        assert!(schema.item(key).is_some(), "{key} is gone with the module");
    }
    for key in ["broadcast.groups_default", "broadcast.history_file"] {
        assert!(schema.item(key).is_none(), "{key} is the module's");
    }
    assert!(app.is_live_host("prod-web") && !app.is_live_host("dev-web"));
}
