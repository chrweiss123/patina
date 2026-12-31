// SPDX-License-Identifier: GPL-3.0-or-later
//! Cross-checks of the modules `ai`, `agents`, `files`, `blocks`, `clipboard`, `filler` and
//! `secrets` against what their documentation promises (the findings of the P32 bug hunt).

use crate::i18n::{self, Lang};
use crate::modules::probe::*;
use crate::test_env::app;

const OWNERS: [&str; 7] = [
    "ai",
    "agents",
    "files",
    "blocks",
    "clipboard",
    "filler",
    "secrets",
];

#[test]
fn every_command_of_the_modules_has_an_english_and_a_german_title() {
    let _reset = ResetLanguage;
    let app = app();
    let mut seen = 0;
    for id in app.keymap.ids() {
        let owner = &app.keymap.registry().get(id).unwrap().owner.0;
        if !OWNERS.contains(&owner.as_str()) {
            continue;
        }
        seen += 1;
        let mut titles = Vec::new();
        for lang in [Lang::En, Lang::De] {
            i18n::set_language(lang);
            let title = app.keymap.title_of(&id.0);
            assert!(
                !title.is_empty() && title != id.0 && !title.starts_with("cmd-"),
                "{} has no {lang:?} title: {title:?}",
                id.0
            );
            titles.push(title);
        }
        assert_ne!(titles[0], titles[1], "{} is not translated", id.0);
    }
    assert!(seen >= 20, "{seen}");
}

#[test]
fn a_block_command_that_the_palette_lists_runs_when_it_is_chosen() {
    use crate::{blocks, Message};
    let mut app = app();
    let pane = app.focused().id;
    let text = blocks::tests::command_output("ls", "a\r\nb\r\n", 0);
    blocks::tests::feed_session(&app.focused().session, &text);
    let _ = app.update(Message::Term(pane, crate::TermEvent::Wakeup));
    assert!(palette_ids(&app).contains(&"cmd:blocks.select-output".to_owned()));
    assert!(!app.focused().session.has_copyable_selection());
    let _ = app.run_user_command("blocks.select-output");
    assert!(
        app.focused().session.has_copyable_selection(),
        "choosing the palette entry did nothing"
    );
}

#[test]
fn every_panel_of_these_modules_opens_and_draws_in_either_dock_in_both_languages() {
    use crate::bars_store::{Place, Side};
    use crate::customize::docks;
    let _reset = ResetLanguage;
    let mut app = app();
    let _ = app.run_user_command("ui.customize");
    for lang in [Lang::En, Lang::De] {
        i18n::set_language(lang);
        for view in ["files.tree", "ai.chat", "ai.agent", "search.panel"] {
            let panel = docks::builtin_view(view).unwrap().panel;
            for (place, side) in [(Place::Left, Side::Left), (Place::Right, Side::Right)] {
                let _ = app.update(crate::Message::Customize(crate::customize::Msg::Place(
                    view.to_owned(),
                    place,
                )));
                let _ = app.toggle_sidebar(panel);
                assert!(app.w.sidebar.shows(panel), "{view}");
                assert_eq!(app.sidebar_side(&app.w), side, "{view}");
                let _ = app.view();
                let _ = app.toggle_sidebar(panel);
                assert!(app.w.sidebar.open.is_none(), "{view}");
            }
        }
    }
}

#[test]
fn a_command_that_types_into_a_pane_names_the_right_to_do_so() {
    let app = app();
    let right = |name: &str| {
        app.keymap
            .registry()
            .get(&id(name))
            .and_then(|c| c.right.clone())
            .map(|r| r.0)
    };
    // The same right as a paste (`edit.paste`).
    assert_eq!(right("edit.paste").as_deref(), Some("pane.send"));
    assert_eq!(right("blocks.run-again").as_deref(), Some("pane.send"));
    assert_eq!(right("filler.insert").as_deref(), Some("secrets.read"));
}

#[test]
fn the_level_for_scripts_is_never_loosened_while_the_vault_is_locked() {
    use crate::modules::secrets::vault::Approval;
    use crate::settings_app::items::Msg;
    use crate::settings_ui::Message as Ui;
    let mut app = app();
    app.open_settings();
    assert_eq!(app.settings.secrets.script_access, Approval::Confirm);
    assert!(!app.secrets.is_unlocked());
    // The settings page sets the key like any other (`secrets.script_access`).
    let _ = app.update(crate::Message::Settings(Ui::Item(Msg::Set(
        "secrets.script_access",
        patina_settings::Value::Text("free".to_owned()),
    ))));
    assert_eq!(app.settings.secrets.script_access, Approval::Confirm);
    // Stricter is always allowed.
    let _ = app.update(crate::Message::Settings(Ui::Item(Msg::Set(
        "secrets.script_access",
        patina_settings::Value::Text("blocked".to_owned()),
    ))));
    assert_eq!(app.settings.secrets.script_access, Approval::Blocked);
    // With the vault unlocked the level may be loosened.
    let dir = crate::test_dir::TempDir::sub("script-level");
    let path = dir.join("vault");
    let vault = crate::modules::secrets::vault::Vault::create(
        &path,
        &crate::modules::secrets::vault::SecretValue::new(b"correct horse battery"),
        crate::modules::secrets::vault::SecondFactor::None,
    )
    .unwrap();
    app.secrets = crate::modules::secrets::vault::Secrets::new(Some(path));
    app.secrets.opened(vault);
    let _ = app.update(crate::Message::Settings(Ui::Item(Msg::Set(
        "secrets.script_access",
        patina_settings::Value::Text("free".to_owned()),
    ))));
    assert_eq!(app.settings.secrets.script_access, Approval::Free);
}

#[test]
fn started_with_all_of_them_off_nothing_of_them_shows_and_one_by_one_they_come_back() {
    use crate::bars_store::Side;
    let _reset = ResetLanguage;
    let dir = crate::test_dir::TempDir::new();
    let folder = dir.path().join("patina");
    std::fs::create_dir_all(&folder).unwrap();
    let mut toml = String::from("version = 1\n[modules]\n");
    for owner in OWNERS {
        toml.push_str(&format!("\"{owner}\" = false\n"));
    }
    std::fs::write(folder.join("modules.toml"), toml).unwrap();
    let mut app = crate::test_env::app_with_config(dir.path());
    assert!(
        app.modules.notices().is_empty(),
        "{:?}",
        app.modules.notices()
    );
    for lang in [Lang::En, Lang::De] {
        i18n::set_language(lang);
        for owner in OWNERS {
            assert!(!app.modules.is_enabled(owner), "{owner}");
        }
        let palette = palette_ids(&app);
        for owner in OWNERS {
            let prefix = format!("cmd:{owner}.");
            assert!(
                !palette.iter().any(|p| p.starts_with(&prefix)),
                "{owner}: {palette:?}"
            );
        }
        for key in ["a", "f", "k", "v"] {
            assert_eq!(key_command(&app, key, CSA), None, "{key}");
        }
        let docks: Vec<_> = app
            .dock_views(Side::Right)
            .into_iter()
            .map(|v| v.id)
            .collect();
        for view in ["files.tree", "ai.chat", "ai.agent", "search.panel"] {
            assert!(!docks.contains(&view.to_owned()), "{view}");
        }
        for section in ["ai", "agents", "clipboard", "files", "blocks", "secrets"] {
            assert!(!settings_has_section(&mut app, section), "{section}");
        }
        let _ = right_click(&mut app);
        let _ = app.view();
    }
    // Back on one by one (the filler needs the secrets): every shortcut works again.
    for owner in [
        "secrets",
        "filler",
        "ai",
        "agents",
        "files",
        "blocks",
        "clipboard",
    ] {
        let _ = app.switch_module(owner, true);
        assert!(app.modules.is_enabled(owner), "{owner}");
    }
    for (key, command) in [
        ("a", "ai.toggle"),
        ("f", "files.toggle"),
        ("v", "clipboard.history"),
    ] {
        assert_eq!(key_command(&app, key, CSA), Some(id(command)), "{command}");
    }
    let _ = app.view();
}

#[test]
fn a_shortcut_of_the_user_for_a_command_of_a_module_that_is_off_waits_for_the_module() {
    let dir = crate::test_dir::TempDir::new();
    let folder = dir.path().join("patina");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("modules.toml"),
        "version = 1\n[modules]\n\"ai\" = false\n\"files\" = false\n",
    )
    .unwrap();
    std::fs::write(
        folder.join("config.toml"),
        "version = 1\n[keys]\n\"ai.toggle\" = \"ctrl+alt+x\"\n\"files.toggle\" = \"\"\n",
    )
    .unwrap();
    let mut app = crate::test_env::app_with_config(dir.path());
    let ctrl_alt = iced::keyboard::Modifiers::CTRL | iced::keyboard::Modifiers::ALT;
    assert_eq!(key_command(&app, "x", ctrl_alt), None, "off: no command");
    let _ = app.switch_module("ai", true);
    let _ = app.switch_module("files", true);
    assert_eq!(
        key_command(&app, "x", ctrl_alt),
        Some(id("ai.toggle")),
        "the user's chord came back with the module (notices: {:?})",
        app.modules.notices()
    );
    assert_eq!(
        key_command(&app, "f", CSA),
        None,
        "the user cleared this one"
    );
}

#[test]
fn a_pane_of_an_ssh_host_with_a_port_of_its_own_is_an_ssh_pane_for_the_commands() {
    use crate::hosts::Connect;
    use patina_when::Value;
    let mut app = app();
    for (connect, ssh) in [
        (Connect::Ssh, true),
        (Connect::SshPort(2222), true),
        (Connect::Tsh, false),
    ] {
        app.focused_mut().launch = Some(crate::connection::Launch {
            host: "web01".into(),
            user: Some("admin".into()),
            connect,
        });
        let ctx = app.command_context(false);
        assert_eq!(
            ctx.get("pane.is_ssh"),
            Some(&Value::Bool(ssh)),
            "{connect:?}"
        );
        assert_eq!(app.command_ssh_host().is_some(), ssh, "{connect:?}");
    }
}

#[test]
fn switching_the_modules_in_every_order_with_everything_open_never_breaks_the_window() {
    use crate::sidebar::Panel;
    let mut app = app();
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let panels = [
        Panel::Files,
        Panel::Ai,
        Panel::Agent,
        Panel::Search,
        Panel::Hosts,
    ];
    for round in 0..120 {
        match next(6) {
            0 | 1 => {
                let owner = OWNERS[next(OWNERS.len())];
                let on = next(2) == 0;
                let _ = app.switch_module(owner, on);
            }
            2 => {
                // Only what the user can reach: a view of a module that is off has no tab.
                let panel = panels[next(panels.len())];
                let reachable = crate::customize::docks::builtin_of(panel)
                    .is_none_or(|b| b.module.is_empty() || app.modules.is_enabled(b.module));
                if reachable {
                    let _ = app.toggle_sidebar(panel);
                }
            }
            3 => {
                if app.settings_dialog.is_some() {
                    app.settings_dialog = None;
                } else {
                    app.open_settings();
                }
            }
            4 => {
                let _ = right_click(&mut app);
            }
            _ => {
                let _ = app.run_user_command(
                    [
                        "ai.toggle",
                        "files.toggle",
                        "clipboard.history",
                        "secrets.details",
                        "ai.log",
                        "ai.docs",
                    ][next(6)],
                );
            }
        }
        let _ = app.view();
        for owner in OWNERS {
            let on = app.modules.is_enabled(owner);
            if !on {
                let palette = palette_ids(&app);
                let prefix = format!("cmd:{owner}.");
                assert!(
                    !palette.iter().any(|p| p.starts_with(&prefix)),
                    "round {round}: {owner}"
                );
            }
        }
        if !app.modules.is_enabled("ai") {
            assert!(!app.w.sidebar.shows(Panel::Ai) && !app.w.sidebar.shows(Panel::Agent));
            assert!(!app.w.sidebar.shows(Panel::Search), "round {round}");
        }
        if !app.modules.is_enabled("files") {
            assert!(!app.w.sidebar.shows(Panel::Files), "round {round}");
        }
    }
}
