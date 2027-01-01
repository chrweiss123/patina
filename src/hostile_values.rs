// SPDX-License-Identifier: GPL-3.0-or-later
//! Hostile and odd states across the app shell: wrong values for every key the settings writer
//! writes, palette entries of modules that went off, panes of a kind this build does not draw.

use crate::config::{parse, serialize, Settings};

#[test]
fn every_written_key_survives_every_kind_of_wrong_value() {
    let text = serialize(&Settings::default());
    let mut table = String::new();
    let mut keys = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            table = if name.starts_with('[') {
                String::new()
            } else {
                name.to_owned()
            };
        } else if !table.is_empty() && !line.starts_with('#') {
            if let Some((key, _)) = line.split_once(" = ") {
                keys.push((table.clone(), key.trim().to_owned()));
            }
        }
    }
    assert!(keys.len() > 100, "{}", keys.len());
    let values = [
        "0",
        "-1",
        "99999999999999999999",
        "9223372036854775807",
        "-9223372036854775808",
        "nan",
        "inf",
        "1e400",
        "1.5",
        "\"\"",
        "\"   \"",
        "\"../../etc\"",
        "\"/tab\\there\"",
        "\"\\u202e/x\"",
        "[]",
        "[\"../x\", \"ok\", \"ok\"]",
        "[1, 2]",
        "true",
        "{ a = 1 }",
        "\"\"\"\nmulti\n\"\"\"",
        "\"\\u0000\"",
    ];
    let mut bad = Vec::new();
    for (table, key) in &keys {
        for value in values {
            let text = format!("[{table}]\n{key} = {value}\n");
            let first = parse(&text);
            let settings = first.settings.clone();
            if settings.clone().clamped() != settings {
                bad.push(format!("{table}.{key} = {value}: not clamped"));
                continue;
            }
            let again = parse(&serialize(&settings));
            if again.settings != settings {
                bad.push(format!("{table}.{key} = {value}: does not settle"));
            } else if !again.notices.is_empty() {
                bad.push(format!(
                    "{table}.{key} = {value}: second read notices {:?}",
                    again.notices
                ));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} problems:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// What a command can change that the user sees, as one line.
fn digest(app: &crate::App) -> String {
    format!(
        "tabs {} panes {} settings {} picker {} menu {} windows {} sidebar {:?}",
        app.w.tabs.len(),
        app.w
            .tabs
            .iter()
            .map(|t| t.panes.iter().count())
            .sum::<usize>(),
        app.settings_dialog.is_some(),
        app.w.picker.is_some(),
        app.w.menu.is_some(),
        app.window_count(),
        app.w.sidebar,
    )
}

#[test]
fn a_palette_entry_of_a_module_that_went_off_does_nothing() {
    let mut app = crate::test_env::app();
    let entries = crate::palette_entries::build(&app.palette_snapshot());
    let owners: Vec<&str> = crate::modules::BUILTINS.iter().map(|b| b.id).collect();
    for owner in &owners {
        let _ = app.switch_module(owner, false);
    }
    let mut changed = Vec::new();
    let mut n = 0;
    for entry in entries {
        if !owners
            .iter()
            .any(|o| entry.id.starts_with(&format!("cmd:{o}.")))
        {
            continue;
        }
        n += 1;
        let before = digest(&app);
        let _ = app.run_palette_command(entry.command.clone());
        let after = digest(&app);
        if before != after {
            changed.push(format!("{}: {before} -> {after}", entry.id));
        }
        app.settings_dialog = None;
    }
    assert!(changed.is_empty(), "{}", changed.join("\n"));
    assert!(n > 20, "only {n} entries");
}

#[test]
fn a_pane_of_an_unknown_kind_survives_restore_undo_of_its_tab_and_a_second_save() {
    let mut app = crate::test_env::app();
    let _ = app.run_action(crate::keymap::Action::SplitBeside);
    let _ = app.run_action(crate::keymap::Action::SplitBelow);
    let mut snapshot = app.snapshot();
    let state = serde_json::json!({"keep": [1, 2, {"deep": "yes"}]});
    let mut first = true;
    crate::pages::map_leaves(&mut snapshot.tabs[0].page.root, &mut |leaf| {
        if std::mem::take(&mut first) {
            leaf.kind = patina_ids::PaneKind("plugin.gone.view".to_owned());
            leaf.state = state.clone();
        }
    });
    let kinds = |s: &crate::session_state::Snapshot| -> Vec<(String, serde_json::Value)> {
        s.tabs
            .iter()
            .flat_map(|t| {
                t.page
                    .root
                    .leaves()
                    .into_iter()
                    .map(|l| (l.kind.as_str().to_owned(), l.state.clone()))
            })
            .filter(|(k, _)| k != "terminal")
            .collect()
    };
    assert_eq!(kinds(&snapshot).len(), 1);
    let size = crate::session::GridSize {
        columns: 80,
        lines: 24,
    };
    let mut restored = crate::test_env::app();
    restored.w.tabs.clear();
    restored.w.active = 0;
    restored.restore_tabs(&snapshot, size);
    let again = restored.snapshot();
    assert_eq!(kinds(&again), kinds(&snapshot), "restored and saved again");
    // Close the tab with it and open it again.
    let _ = restored.run_action(crate::keymap::Action::NewTab);
    restored.select_tab(0);
    let _ = restored.run_action(crate::keymap::Action::CloseTab);
    let _ = restored.run_action(crate::keymap::Action::ReopenClosed);
    let third = restored.snapshot();
    assert_eq!(kinds(&third), kinds(&snapshot), "closed and reopened");
    // A pane closed alone comes back as a pane of a kind it was: the session keeps its data.
    let foreign = restored
        .w
        .tabs
        .iter()
        .flat_map(|t| t.panes.iter())
        .find(|(_, p)| p.foreign.is_some())
        .map(|(h, _)| h);
    assert!(foreign.is_some());
}

#[test]
fn the_sharing_patterns_of_a_file_are_read_as_the_page_applies_them() {
    let hidden = parse("[sharing]\nhint_hosts = \"prod-*,\u{202e} *.corp\u{200b}\"\n");
    assert_eq!(hidden.settings.sharing.hint_hosts, "prod-*, *.corp");
    assert_eq!(
        parse(&serialize(&hidden.settings)).settings,
        hidden.settings
    );
}
