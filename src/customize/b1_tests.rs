// SPDX-License-Identifier: GPL-3.0-or-later
//! Sessions and layouts with every kind of pane, on the real app (temporary folders only).

use super::rig;
use super::*;
use crate::bars_store::Place;
use crate::pages::Axis;
use crate::test_dir::TempDir;
use crate::{session_state, App};
use patina_ids::PaneKind;

/// The alarm demo with a second pane type that embeds a terminal.
fn demo_script() -> String {
    rig::ALARMS_LUA.replace(
        "opens_with = \"open-board\"}},",
        "opens_with = \"open-board\"}, {kind = \"shell\", title = \"view-board\", embeds_terminal = true, opens_with = \"open-board\"}},",
    )
}

fn place(app: &mut App, view: &str, place: Place) {
    let _ = app.update(crate::Message::Customize(Msg::Place(
        view.to_owned(),
        place,
    )));
}

/// (kind, state) of every leaf of every tab, in order.
fn leaves(snapshot: &session_state::Snapshot) -> Vec<Vec<(String, serde_json::Value)>> {
    snapshot
        .tabs
        .iter()
        .map(|tab| {
            tab.page
                .root
                .leaves()
                .into_iter()
                .map(|l| (l.kind.as_str().to_owned(), l.state.clone()))
                .collect()
        })
        .collect()
}

#[test]
fn every_pane_kind_survives_a_restart_with_and_without_its_plugin() {
    let data = TempDir::sub("patina");
    let dir = TempDir::sub("b1-session");
    let file = dir.0.join("session.json");
    let script = demo_script();
    let docks = rig::ALARMS
        .docks
        .replace("pane = [\"board\"]", "pane = [\"board\", \"shell\"]");
    let demo = rig::Demo {
        script: &script,
        docks: &docks,
        ..rig::ALARMS
    };
    let mut app = crate::test_env::app();
    rig::install_and_start(&mut app, &data, &demo);
    let _ = app.open_plugin_pane_as("alarms", "board", false, false);
    let _ = app.open_plugin_pane_as("alarms", "shell", false, false);
    let _ = app.run_user_command("ui.customize");
    place(&mut app, "plugin.alarms.alarms", Place::Pane);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    let size = crate::grid_size_of(&app.focused().session);
    let foreign = app
        .foreign_pane(
            size,
            PaneKind("x.gone".to_owned()),
            serde_json::json!({"a": [1, 2]}),
        )
        .expect("a pane");
    app.split_in(Axis::Horizontal, foreign);
    let _ = app.open_plugin_pane_as("alarms", "board", true, false);
    let first = app.snapshot();
    let kinds = leaves(&first);
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    assert_eq!(kinds[0].len(), 5, "{kinds:?}");
    session_state::save(&file, &first).unwrap();

    // Plugin gone: the panes come back as they were saved and are saved again unchanged.
    let (back, _task) = App::with_state(Some(crate::test_env::shell()), Some(file.clone()), true);
    assert_eq!(back.w.tabs.len(), 2);
    let again = back.snapshot();
    let strip =
        |l: Vec<Vec<(String, serde_json::Value)>>| -> Vec<Vec<(String, serde_json::Value, bool)>> {
            l.into_iter()
                .map(|t| {
                    t.into_iter()
                        .map(|(k, s)| {
                            let view = s.get("plugin_view").cloned().unwrap_or_default();
                            (k, view, s.get("a").is_some())
                        })
                        .collect()
                })
                .collect()
        };
    assert_eq!(strip(leaves(&again)), strip(kinds));
    let _ = back.view();
}

#[test]
fn splitting_deeper_than_the_layout_allows_leaves_a_readable_session() {
    let dir = TempDir::sub("b1-deep");
    let file = dir.0.join("session.json");
    let mut app = crate::test_env::app();
    for i in 0..40 {
        app.split_focused(if i % 2 == 0 {
            Axis::Vertical
        } else {
            Axis::Horizontal
        });
    }
    let page = app.tab().panes.page().clone();
    patina_layout::Page::from_json(&page.to_json()).expect("a valid page");
    assert_eq!(app.tab().panes.len(), page.panes().len());
    session_state::save(&file, &app.snapshot()).unwrap();
    let loaded = session_state::load(&file).expect("the session reads back");
    assert_eq!(loaded.tabs[0].leaf_count(), app.tab().panes.len());
}

#[test]
fn the_window_draws_at_tiny_sizes_with_a_dock_and_customise_mode() {
    let data = TempDir::sub("patina");
    let mut app = crate::test_env::app();
    rig::install_and_start(&mut app, &data, &rig::ALARMS);
    for _ in 0..3 {
        app.split_focused(Axis::Vertical);
        app.split_focused(Axis::Horizontal);
    }
    let _ = app.open_plugin_pane_as("alarms", "board", false, false);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    rig::fetch_trees(&mut app);
    for customise in [false, true] {
        if customise {
            let _ = app.run_user_command("ui.customize");
        }
        for (w, h) in [
            (1u32, 1u32),
            (2, 40),
            (40, 2),
            (120, 80),
            (321, 199),
            (700, 300),
        ] {
            app.w.window_width = w as f32;
            app.w.window_height = h as f32;
            let pixels = super::tests::render(app.view(), iced::Size::new(w as f32, h as f32), 1.0);
            assert_eq!(pixels.len(), (w * h * 4) as usize);
        }
    }
}

#[test]
fn a_preview_pane_comes_back_when_its_module_is_switched_on_again() {
    let dir = TempDir::sub("b1-preview");
    let text = dir.0.join("note.txt");
    std::fs::write(&text, "hello\n").unwrap();
    let mut app = crate::test_env::app();
    let _ = app.open_preview(text.to_str().unwrap(), None);
    let id = app.focused().id;
    assert!(app.previews.contains_key(&id));
    let _ = app.switch_module("preview", false);
    assert!(app.previews.is_empty());
    // The pane keeps its place and its path while the module is off.
    let kept = app.snapshot();
    let state = &kept.tabs[0].page.root.leaves().last().unwrap().state;
    assert_eq!(state["path"], text.to_str().unwrap());
    let _ = app.switch_module("preview", true);
    assert!(
        app.previews.contains_key(&id),
        "the pane shows its file again, not the placeholder"
    );
}

/// An app with the demo plugin running and a board pane, a pane with a terminal and a sidebar
/// view as a pane in the first tab.
fn app_with_plugin_panes(data: &TempDir) -> App {
    let script = demo_script();
    let docks = rig::ALARMS
        .docks
        .replace("pane = [\"board\"]", "pane = [\"board\", \"shell\"]");
    let demo = rig::Demo {
        script: &script,
        docks: &docks,
        ..rig::ALARMS
    };
    let mut app = crate::test_env::app();
    rig::install_and_start(&mut app, data, &demo);
    let _ = app.open_plugin_pane_as("alarms", "board", false, false);
    let _ = app.open_plugin_pane_as("alarms", "shell", false, false);
    let _ = app.run_user_command("ui.customize");
    place(&mut app, "plugin.alarms.alarms", Place::Pane);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    app
}

fn draw(app: &App) {
    let size = (900u32, 600u32);
    let pixels = super::tests::render(
        app.view(),
        iced::Size::new(size.0 as f32, size.1 as f32),
        1.0,
    );
    assert_eq!(pixels.len(), (size.0 * size.1 * 4) as usize);
}

#[test]
fn panes_of_a_plugin_that_stops_and_runs_again_keep_their_place_and_get_their_trees() {
    let data = TempDir::sub("patina");
    let mut app = app_with_plugin_panes(&data);
    let before = app.snapshot();
    assert_eq!(app.plugin_pane_keys().len(), 3);
    rig::fetch_trees(&mut app);
    draw(&app);
    app.plugins.stop("alarms");
    app.plugin_drop_gone_views();
    app.bars_refresh();
    assert_eq!(app.plugin_pane_keys().len(), 3, "the panes stay");
    draw(&app);
    // What is saved while the plugin is off is what was saved while it ran.
    assert_eq!(leaves(&app.snapshot()), leaves(&before));
    // It runs again: the panes ask for their trees again.
    let job = app.plugins.prepare_load("alarms").expect("it loads");
    let result = job.run();
    app.plugins.finish_load("alarms", result);
    for request in app.plugins.take_requests() {
        let _ = app.plugin_request_handle(request);
    }
    app.bars_refresh();
    assert_eq!(
        app.plugin_wanted_trees().len(),
        3,
        "{:?}",
        app.plugin_wanted_trees()
    );
    rig::fetch_trees(&mut app);
    draw(&app);
}

#[test]
fn a_closed_tab_with_plugin_panes_and_shells_opens_again_as_it_was() {
    let data = TempDir::sub("patina");
    let mut app = app_with_plugin_panes(&data);
    app.new_tab();
    let before = leaves(&app.snapshot());
    let _ = app.close_tab(0);
    assert_eq!(app.w.tabs.len(), 1);
    let _ = app.run_user_command("reopen.closed");
    assert_eq!(app.w.tabs.len(), 2);
    let after = leaves(&app.snapshot());
    assert_eq!(after[1], before[0]);
    draw(&app);
}
