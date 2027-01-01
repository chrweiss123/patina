// SPDX-License-Identifier: GPL-3.0-or-later
//! The `ai` module on and off: its commands, shortcut, menu entries, settings page and the AI
//! entries of other features are there while it is on and gone while it is off; what it stored
//! stays. The stop of the requests, the agent and the documentation card is tested beside their
//! code (`chat_app`, `agent::app`, `docs_app`).

use crate::modules::probe::*;
use crate::settings_ui::Category;
use crate::sidebar::Panel;
use crate::test_env::app;

const COMMANDS: [&str; 5] = ["ai.toggle", "ai.log", "ai.docs", "ai.agent", "ai.panic"];

#[test]
fn the_manifest_has_its_commands_and_shortcut_and_needs_nothing() {
    let manifest = super::MODULE.manifest();
    assert!(manifest.needs.is_empty());
    assert!(manifest.default_on);
    let ids: Vec<_> = manifest
        .contributes
        .commands
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    // The two menu-only commands are rows of the command table with this module as owner.
    assert_eq!(&ids[..5], COMMANDS);
    assert_eq!(manifest.contributes.bindings.len(), 2);
    let rows: Vec<_> = crate::keymap::table_parts("ai")
        .0
        .iter()
        .map(|c| c.id.as_str().to_owned())
        .collect();
    assert_eq!(rows, ["ai.ask", "ai.level"]);
}

#[test]
fn off_it_is_gone_from_palette_shortcut_menu_settings_and_other_features() {
    let mut app = app();
    app.ai.config.enabled = true;
    // On.
    let palette = palette_ids(&app);
    for command in COMMANDS {
        assert!(palette.contains(&format!("cmd:{command}")), "{command}");
    }
    assert!(palette.contains(&"cmd:search.semantic.open".to_owned()));
    assert!(palette.contains(&"settings:Providers & models".to_owned()));
    assert_eq!(key_command(&app, "a", CSA), Some(id("ai.toggle")));
    assert!(settings_has_section(&mut app, "ai"));
    assert!(app.w.sidebar.open.is_none());
    let _ = app.run_user_command("ai.toggle");
    assert!(app.w.sidebar.shows(Panel::Ai));

    let _ = app.switch_module("ai", false);
    assert!(!app.modules.is_enabled("ai"));
    let palette = palette_ids(&app);
    assert!(
        palette.iter().all(|id| !id.starts_with("cmd:ai.")),
        "{palette:?}"
    );
    for gone in [
        "cmd:search.semantic.open",
        "cmd:search.semantic.delete",
        "cmd:blocks.ask-ai",
        "settings:Providers & models",
        "settings:Rights & autonomous mode",
        "settings:Classification",
    ] {
        assert!(!palette.contains(&gone.to_owned()), "{gone}");
    }
    assert!(
        palette.contains(&"settings:Presentation mode".to_owned()),
        "the core's pages stay"
    );
    assert_eq!(
        key_command(&app, "a", CSA),
        None,
        "the key reaches the program"
    );
    assert!(!settings_has_section(&mut app, "ai"));
    assert!(!app.w.sidebar.shows(Panel::Ai), "the open panel was closed");
    for command in COMMANDS.into_iter().chain(["ai.ask", "ai.level"]) {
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
    // The pane menu: no AI entries, whatever the settings say; the other entries stay.
    let state = right_click(&mut app);
    assert!(!state.setup.ai && !state.setup.ai_levels);
    for entry in ["ai.ask", "ai.level", "ai.agent", "ai.docs"] {
        assert!(state.hidden.hides(entry), "{entry}");
    }
    assert!(!state.hidden.hides("pane.split.down"));
    // The Privacy page keeps its page but not the AI levels (`levels_sections`), and the
    // settings window follows the switch.
    app.open_settings();
    let dialog = app.settings_dialog.as_mut().expect("the settings open");
    assert!(!dialog.page_on(Category::Ai));
    assert!(dialog.page_on(Category::Privacy));
    app.settings_dialog = None;
    // What the user stored stays.
    assert!(app.ai.config.enabled);

    let _ = app.switch_module("ai", true);
    let palette = palette_ids(&app);
    for command in COMMANDS {
        assert!(palette.contains(&format!("cmd:{command}")), "{command}");
    }
    assert!(palette.contains(&"settings:Providers & models".to_owned()));
    assert!(settings_has_section(&mut app, "ai"));
    assert_eq!(key_command(&app, "a", CSA), Some(id("ai.toggle")));
}

#[test]
fn the_shortcut_of_the_assistant_closes_it_while_it_has_the_keyboard() {
    let mut app = app();
    let _ = app.run_user_command("ai.toggle");
    assert!(app.w.sidebar.shows(Panel::Ai) && app.w.sidebar.focused);
    let _ = app.update(crate::test_env::key_press(
        iced::keyboard::Key::Character("A".into()),
        CSA,
        None,
    ));
    assert!(!app.w.sidebar.shows(Panel::Ai));
}

#[test]
fn the_german_texts_come_from_the_modules_own_catalogue() {
    let _reset = ResetLanguage;
    let mut app = app();
    crate::i18n::set_language(crate::i18n::Lang::De);
    assert_eq!(
        app.keymap.title_of("ai.toggle"),
        "KI-Assistenten zeigen oder ausblenden"
    );
    assert_eq!(app.keymap.title_of("ai.agent"), "KI-Agent");
    let _ = app.switch_module("ai", false);
    assert_eq!(
        toast(&app),
        Some("KI-Assistent und Agent ist ausgeschaltet.")
    );
}

#[test]
fn off_the_docks_list_none_of_its_views_not_even_the_semantic_search() {
    use crate::bars_store::Side;
    let mut app = app();
    let views = |app: &crate::App| -> Vec<String> {
        app.dock_views(Side::Right)
            .into_iter()
            .map(|v| v.id)
            .collect()
    };
    for view in ["ai.chat", "ai.agent", "search.panel"] {
        assert!(views(&app).contains(&view.to_owned()), "{view}");
    }
    let _ = app.switch_module("ai", false);
    let left = views(&app);
    for view in ["ai.chat", "ai.agent", "search.panel"] {
        assert!(!left.contains(&view.to_owned()), "{view}: {left:?}");
    }
    assert!(left.contains(&"hosts.cockpit".to_owned()), "{left:?}");
    let _ = app.switch_module("ai", true);
    assert!(views(&app).contains(&"search.panel".to_owned()));
}
