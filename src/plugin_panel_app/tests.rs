// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the plugin sidebars in the app.

use std::sync::Arc;
use std::time::Duration;

use iced::advanced::layout::Limits;
use iced::advanced::renderer::Headless;
use iced::advanced::widget::Tree as WidgetTree;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::{Font, Pixels, Size};
use serde_json::{json, Value};

use super::{panel_message, panel_unavailable, FormMessage, Msg, Open};
use crate::cpu_time::CpuInstant;
use crate::plugin::actlog::Outcome;
use crate::plugin::api::{self, Call};
use crate::plugin::form::FormMsg;
use crate::plugin::ui::{Event, Line};
use crate::plugin::{fixtures, CallError, Caller, Right};
use crate::plugin_app::Plugins;
use crate::sidebar::Panel;
use crate::test_dir::TempDir;
use crate::App;

/// A plugin of API 3 with two sidebars and a command.
const MANIFEST: &str = "api = 3\nname = \"alarms\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Alarms.\"\nrights = [\"panel\", \"palette\"]\n\n[[command]]\nid = \"sync\"\ntitle = \"Sync\"\n\n[[panel]]\nid = \"list\"\ntitle = \"Alarms\"\ntitle_de = \"Alarme\"\n\n[[panel]]\nid = \"filters\"\ntitle = \"Filters\"\n";

/// Never answers by itself: the tests hand the answers in.
struct Silent;

impl Caller for Silent {
    fn call(&self, _: &str, _: Vec<u8>, _: Duration) -> Result<Vec<u8>, CallError> {
        Err(CallError::Busy)
    }
}

fn app_with(manifest: &str) -> App {
    let mut app = crate::test_env::app();
    app.plugins = Plugins::with(vec![fixtures::installed_from(manifest)], Arc::new(Silent));
    app
}

fn app() -> App {
    app_with(MANIFEST)
}

fn open(app: &App) -> &Open {
    app.w.plugin_panel.open.as_ref().expect("a sidebar is open")
}

/// Answers the call that runs with `answer`.
fn answer(app: &mut App, answer: &Value) {
    answer_bytes(app, Ok(serde_json::to_vec(answer).unwrap()));
}

/// The call of the open sidebar's view that runs (shared by all instances of the view).
fn calling(app: &App) -> Option<u64> {
    let open = open(app);
    app.plugin_channels
        .get(&open.plugin, &open.panel)
        .and_then(|channel| channel.calling)
}

fn answer_bytes(app: &mut App, result: Result<Vec<u8>, CallError>) {
    let call = calling(app).expect("a call runs");
    let open = open(app);
    let message = Msg::Answer {
        call,
        plugin: open.plugin.clone(),
        panel: open.panel.clone(),
        load: app.plugins.generation,
        result: Arc::new(result),
    };
    let _ = app.update(panel_message(message));
}

fn table(rows: usize) -> Value {
    let rows: Vec<Value> = (0..rows)
        .map(|index| {
            json!({
                "key": format!("r{index}"),
                "cells": [format!("db-{index:04}.example.com"), {"text": if index % 2 == 0 { "open" } else { "ack" }, "color": "danger", "badge": true}, index],
                "color": if index % 5 == 0 { "warning" } else { "default" },
                "group": if index % 2 == 0 { "Critical" } else { "Minor" },
                "detail": [{"label": "Since", "value": "10:42"}],
            })
        })
        .collect();
    json!({
        "type": "table", "id": "alarms", "search": true, "filter_events": true,
        "columns": [{"id": "host", "title": "Host", "width": 3}, {"id": "state", "title": "State", "width": 2}, {"id": "n", "title": "#", "align": "right"}],
        "actions": [{"id": "connect", "label": "Connect", "style": "primary"}, {"id": "ack", "label": "Acknowledge"}],
        "rows": rows,
    })
}

fn tree(rows: usize) -> Value {
    json!({"panel": [
        {"type": "row", "children": [{"type": "button", "id": "reload", "label": "Reload"}, {"type": "badges", "items": [{"text": "3 open", "color": "danger"}]}]},
        table(rows),
    ]})
}

fn sent(app: &App) -> Vec<Event> {
    let open = open(app);
    app.plugin_channels
        .get(&open.plugin, &open.panel)
        .map(|channel| channel.sent.clone())
        .unwrap_or_default()
}

#[test]
fn the_palette_and_the_shortcut_open_the_sidebars_of_running_plugins() {
    let mut app = app();
    let entries = app.plugin_panel_entries();
    assert_eq!(entries.len(), 2);
    assert!(entries
        .iter()
        .all(|entry| entry.panel && entry.plugin == "alarms"));
    // In the palette next to the command.
    assert_eq!(app.plugin_palette_commands().len(), 3);
    let _ = app.toggle_plugin_panel("alarms", "list");
    assert!(app.w.sidebar.shows(Panel::Plugin) && app.w.sidebar.focused);
    assert_eq!(sent(&app), [Event::Open]);
    // The shortcut hides it and shows the one shown last again.
    let _ = app.plugin_panel_shortcut();
    assert!(!app.w.sidebar.shows(Panel::Plugin));
    let _ = app.plugin_panel_shortcut();
    assert!(app.w.sidebar.shows(Panel::Plugin));
    assert_eq!(open(&app).panel, "list");
    // Without the right there is nothing to open.
    let mut app = self::app();
    for plugin in app.plugins.list.iter_mut() {
        plugin.installed.grants.rights.remove(&Right::Panel);
    }
    assert!(app.plugin_panel_entries().is_empty());
    let _ = app.open_plugin_panel("alarms", "list");
    assert!(!app.w.sidebar.shows(Panel::Plugin));
    let _ = app.open_plugin_panel("alarms", "nope");
    assert!(!app.w.sidebar.shows(Panel::Plugin));
}

#[test]
fn the_request_names_the_sidebar_and_the_event() {
    let call = Call::Panel {
        panel: "list".into(),
        event: Event::Click {
            id: "reload".into(),
        },
    };
    let request: Value =
        serde_json::from_slice(&api::request_json(&call, 3, crate::i18n::Lang::En)).unwrap();
    assert_eq!(request["call"], "panel");
    assert_eq!(request["panel"], "list");
    assert_eq!(request["event"], json!({"event": "click", "id": "reload"}));
    // A `fetched` call of a sidebar names it as `panel`, not as a command.
    let fetched = Call::Fetched {
        origin: api::FetchFor::Panel,
        command: Some("list".into()),
        state: Some("s".into()),
        responses: Vec::new(),
    };
    let request: Value =
        serde_json::from_slice(&api::request_json(&fetched, 3, crate::i18n::Lang::En)).unwrap();
    assert_eq!(request["for"], "panel");
    assert_eq!(request["panel"], "list");
    assert!(request.get("command").is_none());
}

#[test]
fn events_wait_for_the_running_call_and_newer_ones_replace_older() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(20));
    assert!(open(&app).tree.is_some() && open(&app).error.is_none());
    let state = &open(&app).tables["alarms"];
    // Two groups and their rows.
    assert_eq!(state.lines.len(), 22);
    let _ = app.update(panel_message(Msg::Click("reload".into())));
    // A button the tree does not have is ignored.
    let _ = app.update(panel_message(Msg::Click("nope".into())));
    // While the click's call runs, three selections wait as one.
    for row in ["r1", "r2", "r3"] {
        let _ = app.update(panel_message(Msg::Select("alarms".into(), row.into())));
    }
    let _ = app.update(panel_message(Msg::RowAction(
        "alarms".into(),
        "r3".into(),
        "ack".into(),
    )));
    // An action the row does not offer is ignored.
    let _ = app.update(panel_message(Msg::RowAction(
        "alarms".into(),
        "r3".into(),
        "delete".into(),
    )));
    assert_eq!(
        sent(&app),
        [
            Event::Open,
            Event::Click {
                id: "reload".into()
            }
        ]
    );
    answer(&mut app, &json!({}));
    answer(&mut app, &json!({}));
    answer(&mut app, &json!({}));
    assert_eq!(
        sent(&app)[2..],
        [
            Event::Select {
                table: "alarms".into(),
                row: "r3".into()
            },
            Event::RowAction {
                table: "alarms".into(),
                row: "r3".into(),
                action: "ack".into()
            }
        ]
    );
    assert!(calling(&app).is_none());
    // An answer without a tree keeps the tree and the selection.
    assert_eq!(open(&app).tables["alarms"].selected.as_deref(), Some("r3"));
    // Every answer is in the action log.
    let log = app.plugin_log();
    assert!(
        log.iter()
            .filter(|entry| entry.right == Right::Panel)
            .count()
            >= 4
    );
}

#[test]
fn sorting_filtering_and_groups_stay_across_new_trees() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(10));
    // Sort by the number column, then turn it round.
    let _ = app.update(panel_message(Msg::Sort("alarms".into(), 2)));
    let _ = app.update(panel_message(Msg::Sort("alarms".into(), 2)));
    let lines = &open(&app).tables["alarms"].lines;
    assert_eq!(lines[1], Line::Row(8));
    // Fold a group.
    let _ = app.update(panel_message(Msg::Group("alarms".into(), "Minor".into())));
    assert_eq!(open(&app).tables["alarms"].lines.len(), 7);
    // The filter narrows down at once; the plugin hears it after the pause.
    let _ = app.update(panel_message(Msg::Filter(
        "alarms".into(),
        "db-0004".into(),
    )));
    assert_eq!(open(&app).tables["alarms"].lines.len(), 2);
    let edit = open(&app).filter_edit;
    let _ = app.update(panel_message(Msg::FilterDue("alarms".into(), edit - 1)));
    assert_eq!(sent(&app).len(), 1, "an older edit is not sent");
    let _ = app.update(panel_message(Msg::FilterDue("alarms".into(), edit)));
    assert_eq!(
        sent(&app).last(),
        Some(&Event::Filter {
            table: "alarms".into(),
            text: "db-0004".into()
        })
    );
    // A new tree keeps the order, the filter and the folded group.
    answer(&mut app, &tree(12));
    let state = &open(&app).tables["alarms"];
    assert_eq!(state.filter, "db-0004");
    assert!(state.collapsed.contains("Minor"));
    assert_eq!(state.sort.map(|sort| sort.descending), Some(true));
    // The same table without its filter field: no filter the user could no longer see or clear.
    let mut quiet = tree(12);
    quiet["panel"][1]["search"] = json!(false);
    let _ = app.update(panel_message(Msg::Reload));
    answer(&mut app, &quiet);
    let state = &open(&app).tables["alarms"];
    assert_eq!(state.filter, "");
    assert_eq!(
        state.lines.len(),
        8,
        "every row but those of the folded group"
    );
    // A filter edit that comes late (from the field of an older tree) is ignored.
    let _ = app.update(panel_message(Msg::Filter(
        "alarms".into(),
        "db-0004".into(),
    )));
    assert_eq!(open(&app).tables["alarms"].filter, "");
}

#[test]
fn keys_choose_rows_and_type_into_the_filter() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(6));
    let press = |app: &mut App, key: Key, text: Option<&str>| {
        let _ = app.update(crate::test_env::key_press(key, Modifiers::empty(), text));
    };
    press(&mut app, Key::Named(Named::ArrowDown), None);
    assert_eq!(open(&app).tables["alarms"].selected.as_deref(), Some("r0"));
    press(&mut app, Key::Named(Named::End), None);
    assert_eq!(open(&app).tables["alarms"].selected.as_deref(), Some("r5"));
    press(&mut app, Key::Character("x".into()), Some("x"));
    assert_eq!(open(&app).tables["alarms"].filter, "x");
    // Typing goes on when no row matches any more.
    press(&mut app, Key::Character("q".into()), Some("q"));
    press(&mut app, Key::Character("u".into()), Some("u"));
    assert_eq!(open(&app).tables["alarms"].filter, "xqu");
}

#[test]
fn a_new_filter_scrolls_the_table_to_its_top() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    let mut quiet = tree(500);
    quiet["panel"][1]["filter_events"] = json!(false);
    answer(&mut app, &quiet);
    let _ = app.update(panel_message(Msg::Scrolled("alarms".into(), 5_000, 700)));
    // A filter that every row holds leaves the height as it was: the table itself must be
    // scrolled to where its rows are now laid out, or it shows an empty stretch.
    let task = app.plugin_panel_message(Msg::Filter("alarms".into(), "db-".into()));
    assert_eq!(open(&app).tables["alarms"].offset, 0.0);
    assert_eq!(task.units(), 1, "the scroll to the top");
}

#[test]
fn bad_trees_and_failures_show_why_and_never_break_the_sidebar() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(3));
    let _ = app.update(panel_message(Msg::Reload));
    answer(&mut app, &json!({"panel": [{"type": "marquee"}]}));
    let error = open(&app).error.clone().unwrap_or_default();
    assert!(error.contains("panel[0].type"), "{error}");
    // The last good tree stays.
    assert_eq!(open(&app).tables["alarms"].lines.len(), 5);
    let _ = app.update(panel_message(Msg::Reload));
    answer_bytes(&mut app, Err(CallError::Timeout));
    assert!(open(&app).error.is_some());
    let _ = app.update(panel_message(Msg::Reload));
    answer(&mut app, &json!({"error": "server down"}));
    assert_eq!(open(&app).error.as_deref(), Some("server down"));
    let _ = app.view();
    // Answers of an older call or another sidebar are dropped.
    let _ = app.update(panel_message(Msg::Reload));
    let running = calling(&app).unwrap();
    let _ = app.update(panel_message(Msg::Answer {
        call: running + 7,
        plugin: "alarms".into(),
        panel: "list".into(),
        load: app.plugins.generation,
        result: Arc::new(Ok(b"{}".to_vec())),
    }));
    assert_eq!(calling(&app), Some(running));
}

#[test]
fn a_sidebar_of_a_removed_plugin_never_hangs_in_a_call() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(3));
    // Removed while its sidebar is shown: reading it again is refused, nothing waits.
    app.plugins.list.clear();
    let _ = app.update(panel_message(Msg::Reload));
    assert_eq!(calling(&app), None);
    assert!(open(&app).error.is_some());
    let _ = app.view();
    // Installed again: the sidebar is read again.
    app.plugins = Plugins::with(vec![fixtures::installed_from(MANIFEST)], Arc::new(Silent));
    let _ = app.open_plugin_panel("alarms", "list");
    assert!(calling(&app).is_some());
    assert_eq!(sent(&app).last(), Some(&Event::Open));
    answer(&mut app, &tree(1));
    assert!(open(&app).error.is_none());
}

#[test]
fn a_shown_sidebar_says_why_it_cannot_be_read() {
    use crate::plugin_app::State;
    use crate::policy::{self, Policy};
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(3));
    let why = |app: &App| panel_unavailable(app.plugins.find("alarms"));
    assert_eq!(why(&app), None);
    // A running plugin whose right was taken back is not called "not running".
    app.plugins.list[0]
        .installed
        .grants
        .rights
        .remove(&Right::Panel);
    assert_eq!(
        why(&app),
        Some("The plugin may no longer show sidebars (Settings → Plugins).")
    );
    let _ = app.view();
    app.plugins.list[0]
        .installed
        .grants
        .rights
        .insert(Right::Panel);
    policy::set_policy_for_test(Policy {
        denied_rights: [Right::Panel].into(),
        ..Policy::unrestricted()
    });
    assert_eq!(
        why(&app),
        Some("The system policy does not allow plugin sidebars.")
    );
    policy::set_policy_for_test(Policy::unrestricted());
    app.plugins.list[0].state = State::Disabled;
    assert_eq!(why(&app), Some("The plugin is not running."));
    let _ = app.view();
    app.plugins.list.clear();
    assert_eq!(why(&app), Some("This plugin is not installed."));
    let _ = app.view();
}

#[test]
fn a_host_opens_the_way_of_the_host_picker() {
    let dir = TempDir::sub("plugin-panel-host");
    let mut app = crate::test_env::app_with_config(&dir);
    app.plugins = Plugins::with(vec![fixtures::installed_from(MANIFEST)], Arc::new(Silent));
    app.launch_program = Some(crate::Shell::new(
        "sh".to_owned(),
        vec!["-c".into(), "sleep 60".into()],
    ));
    let _ = app.open_plugin_panel("alarms", "list");
    let panes = app.tab().panes.len();
    answer(
        &mut app,
        &json!({"actions": [{"open_host": {"name": "db-1.example.com", "user": "ops"}}]}),
    );
    assert_eq!(app.tab().panes.len(), panes + 1);
    let started = app.mux.started.borrow().last().cloned().unwrap_or_default();
    assert_eq!(started[started.len() - 2..], ["--", "db-1.example.com"]);
    assert!(started.contains(&"ops".to_owned()), "{started:?}");
    assert!(!app.w.sidebar.focused, "the keyboard went to the new pane");
    // A host that is not valid never reaches the picker's way: the whole answer is refused.
    let _ = app.update(panel_message(Msg::Reload));
    answer(
        &mut app,
        &json!({"actions": [{"open_host": {"name": "-oProxyCommand=evil"}}]}),
    );
    assert_eq!(app.tab().panes.len(), panes + 1);
    assert!(open(&app).error.is_some());
}

#[test]
fn a_host_opens_only_in_answer_to_what_the_user_did() {
    let dir = TempDir::sub("plugin-panel-host-user");
    let mut app = crate::test_env::app_with_config(&dir);
    app.plugins = Plugins::with(vec![fixtures::installed_from(MANIFEST)], Arc::new(Silent));
    app.launch_program = Some(crate::Shell::new(
        "sh".to_owned(),
        vec!["-c".into(), "sleep 60".into()],
    ));
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(3));
    let (panes, started) = (app.tab().panes.len(), app.mux.started.borrow().len());
    let host = json!({"actions": [{"open_host": {"name": "db-1.example.com"}}]});
    // Moving through the rows or typing a filter starts no ssh connection.
    let _ = app.update(panel_message(Msg::Select("alarms".into(), "r1".into())));
    answer(&mut app, &host);
    assert_eq!(app.tab().panes.len(), panes);
    assert_eq!(app.mux.started.borrow().len(), started);
    // A click does.
    let _ = app.update(panel_message(Msg::Click("reload".into())));
    answer(&mut app, &host);
    assert_eq!(app.tab().panes.len(), panes + 1);
}

#[test]
fn a_selection_cannot_open_a_sidebar_whose_open_runs_what_only_the_user_may() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(3));
    // The `open` of a sidebar shown this way would count as the user's and could put a line
    // into the editor, open a host or run a command.
    let _ = app.update(panel_message(Msg::Select("alarms".into(), "r1".into())));
    answer(
        &mut app,
        &json!({"actions": [{"open_panel": {"id": "filters"}}]}),
    );
    assert_eq!(open(&app).panel, "list");
    assert_eq!(calling(&app), None);
}

#[test]
fn an_answer_after_the_right_was_revoked_does_nothing() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    // The user takes the right back while the call runs.
    app.plugins
        .find_mut("alarms")
        .expect("installed")
        .installed
        .grants
        .rights
        .remove(&Right::Panel);
    answer(
        &mut app,
        &json!({"actions": [{"input": {"text": "journalctl -u alarmd"}}]}),
    );
    assert!(app.focused().editor.is_none());
}

#[test]
fn text_goes_into_the_input_editor_and_never_presses_enter() {
    let mut app = app();
    let pane = app.focused().id;
    assert!(app.focused().editor.is_none());
    let _ = app.open_plugin_panel("alarms", "list");
    answer(
        &mut app,
        &json!({"actions": [{"input": {"text": "journalctl -u alarmd"}}]}),
    );
    let editor = app
        .focused()
        .editor
        .as_ref()
        .expect("the editor was switched on");
    assert_eq!(editor.text(), "journalctl -u alarmd");
    assert_eq!(app.focused().id, pane);
    // A text with a line break (an Enter) is refused whole.
    let _ = app.update(panel_message(Msg::Reload));
    answer(
        &mut app,
        &json!({"actions": [{"input": {"text": "reboot\n"}}]}),
    );
    assert_eq!(
        app.focused().editor.as_ref().unwrap().text(),
        "journalctl -u alarmd"
    );
    // Selecting or filtering is no request for a line: what the user typed stays.
    let _ = app.update(panel_message(Msg::Reload));
    answer(&mut app, &tree(3));
    let refused = |app: &App| {
        app.plugin_log()
            .iter()
            .filter(|entry| entry.right == Right::Panel && entry.outcome == Outcome::Refused)
            .count()
    };
    let before = refused(&app);
    let _ = app.update(panel_message(Msg::Select("alarms".into(), "r1".into())));
    answer(
        &mut app,
        &json!({"actions": [{"input": {"text": "rm -rf ~"}}]}),
    );
    assert_eq!(
        app.focused().editor.as_ref().unwrap().text(),
        "journalctl -u alarmd"
    );
    assert_eq!(refused(&app), before + 1, "logged");
    // Another sidebar of its own; a command of its own runs with the command's rights.
    let _ = app.update(panel_message(Msg::Reload));
    answer(
        &mut app,
        &json!({"actions": [{"open_panel": {"id": "filters"}}]}),
    );
    assert_eq!(open(&app).panel, "filters");
    assert_eq!(sent(&app), [Event::Open]);
    // The sidebar shown itself: not read again (an answer to `open` that names its own
    // sidebar would ask again and again, and take the keyboard each time).
    let own = json!({"actions": [{"open_panel": {"id": "filters"}}]});
    answer(&mut app, &own);
    assert_eq!(calling(&app), None);
    assert_eq!(sent(&app), [Event::Open]);
}

#[test]
fn sidebars_that_open_each_other_never_loop() {
    let refused = |app: &App| {
        app.plugin_log()
            .iter()
            .filter(|entry| entry.right == Right::Panel && entry.outcome == Outcome::Refused)
            .count()
    };
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    // A sends the user on to B: that works.
    answer(
        &mut app,
        &json!({"actions": [{"open_panel": {"id": "filters"}}]}),
    );
    assert_eq!(open(&app).panel, "filters");
    // B, opened that way, sends on to A: not followed (logged), no loop.
    let before = refused(&app);
    let back = json!({"panel": [{"type": "button", "id": "b", "label": "Back"}], "actions": [{"open_panel": {"id": "list"}}]});
    answer(&mut app, &back);
    assert_eq!(open(&app).panel, "filters");
    assert_eq!(calling(&app), None);
    assert_eq!(refused(&app), before + 1);
    // A click of the user in B may open A again.
    let _ = app.update(panel_message(Msg::Click("b".into())));
    answer(&mut app, &back);
    assert_eq!(open(&app).panel, "list");
}

#[test]
fn only_answers_to_what_the_user_did_run_commands() {
    let refused = |app: &App| {
        app.plugin_log()
            .iter()
            .filter(|entry| entry.right == Right::Palette && entry.outcome == Outcome::Refused)
            .count()
    };
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(3));
    let run = json!({"actions": [{"command": {"id": "sync"}}]});
    // A selection is no request to run anything.
    let _ = app.update(panel_message(Msg::Select("alarms".into(), "r1".into())));
    answer(&mut app, &run);
    assert_eq!(refused(&app), 1);
    // A button is.
    let _ = app.update(panel_message(Msg::Click("reload".into())));
    answer(&mut app, &run);
    assert_eq!(refused(&app), 1);
}

#[test]
fn a_form_in_a_sidebar_keeps_its_values_and_submits_them() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "filters");
    let form = json!({"panel": [{"type": "form", "id": "f", "submit": "Apply", "fields": [
        {"id": "name", "type": "text", "label": "Name"},
        {"id": "loud", "type": "switch", "label": "Loud", "value": false},
    ]}]});
    answer(&mut app, &form);
    assert!(open(&app).forms.contains_key("f"));
    let _ = app.view();
    // Fields by their place in the form.
    let (name, loud) = (vec![0], vec![1]);
    let _ = app.update(panel_message(Msg::Form(
        "f".into(),
        FormMessage(FormMsg::Edit(name, "north".into())),
    )));
    let _ = app.update(panel_message(Msg::Form(
        "f".into(),
        FormMessage(FormMsg::Switch(loud, true)),
    )));
    // Not live: nothing went out yet. A new tree keeps what was typed.
    assert_eq!(sent(&app), [Event::Open]);
    let _ = app.update(panel_message(Msg::Reload));
    answer(&mut app, &form);
    let _ = app.update(panel_message(Msg::Form(
        "f".into(),
        FormMessage(FormMsg::Submit),
    )));
    let Some(Event::Form(event)) = sent(&app).last().cloned() else {
        panic!("no form event: {:?}", sent(&app));
    };
    assert_eq!(event["event"], "form_submit");
    assert_eq!(event["form"], "f");
    assert_eq!(event["values"], json!({"name": "north", "loud": true}));
}

/// Shows a sidebar whose every text holds `sample` (the presentation mode test).
pub(crate) fn show_sample(app: &mut App, sample: &str) {
    app.plugins = Plugins::with(vec![fixtures::installed_from(MANIFEST)], Arc::new(Silent));
    let _ = app.open_plugin_panel("alarms", "list");
    let value = json!({"panel": [
        {"type": "text", "text": format!("Alarms of {sample}"), "style": "title"},
        {"type": "badges", "items": [sample]},
        {"type": "properties", "items": [{"label": sample, "value": sample}]},
        {"type": "section", "title": sample, "children": [{"type": "button", "id": "b", "label": sample}]},
        {"type": "form", "id": "f", "fields": [{"id": "n", "type": "text", "placeholder": sample}]},
        {"type": "table", "id": "t", "search": true, "placeholder": sample,
            "columns": [{"id": "a", "title": sample}, {"id": "b", "title": "State"}],
            "actions": [{"id": "x", "label": sample}],
            "selected": "k",
            "rows": [{"key": "k", "group": sample, "cells": [sample, {"text": sample, "badge": true}], "detail": [{"label": sample, "value": sample}]}]},
    ]});
    answer(app, &value);
    let _ = app.update(panel_message(Msg::Filter("t".into(), format!("{sample} "))));
    let _ = app.update(panel_message(Msg::Filter("t".into(), String::new())));
}

/// [`show_sample`] with the parts of API 4: tiles, clickable badges, coloured buttons, cells
/// with a second line, an unfolded row and the choices of API 4 forms.
pub(crate) fn show_sample_4(app: &mut App, sample: &str) {
    app.plugins = Plugins::with(vec![fixtures::installed_from(MANIFEST_4)], Arc::new(Silent));
    let _ = app.open_plugin_panel("alarms", "list");
    let value = json!({"panel": [
        {"type": "tiles", "items": [{"id": "t1", "label": sample, "value": sample, "color": "purple"}]},
        {"type": "badges", "items": [{"text": sample, "id": "b1", "color": "orange"}]},
        {"type": "button", "id": "b2", "label": sample, "color": "yellow", "variant": "soft"},
        {"type": "form", "id": "f", "fields": [
            {"id": "s", "type": "segment", "options": [{"value": "a", "label": sample, "color": "danger"}]},
            {"id": "m", "type": "multiselect", "inline": true, "options": [{"value": "a", "label": sample}], "value": ["a"]},
        ]},
        {"type": "table", "id": "t", "expandable": true,
            "columns": [{"id": "a", "title": sample}, {"id": "b", "title": "State"}],
            "actions": [{"id": "x", "label": sample, "color": "purple"}],
            "rows": [{"key": "k", "cells": [{"text": sample, "style": "mono", "sub": sample}, {"text": sample, "badge": true}],
                "detail": [{"label": sample, "value": sample, "color": "yellow"}]}]},
    ]});
    answer(app, &value);
    let _ = app.update(panel_message(Msg::Expand("t".into(), "k".into())));
}

/// The room of the content of the window's plugin sidebar.
fn width(app: &App) -> f32 {
    app.plugin_sidebar_body_width(&app.w)
}

/// Lays out the whole window once.
fn layout(app: &App, renderer: &iced::Renderer) {
    let mut element = app.view();
    let mut tree = WidgetTree::new(&element);
    let limits = Limits::new(Size::ZERO, Size::new(1400.0, 900.0));
    let _ = element.as_widget_mut().layout(&mut tree, renderer, &limits);
}

#[test]
fn a_table_of_2000_rows_stays_fluid() {
    let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        Font::DEFAULT,
        Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    let start = CpuInstant::now();
    answer(&mut app, &tree(2_000));
    let adopted = start.elapsed();
    assert_eq!(open(&app).tables["alarms"].lines.len(), 2_002);
    layout(&app, &renderer);
    // A frame: the whole window built and laid out, the table showing only its visible rows.
    let frames = 5;
    let start = CpuInstant::now();
    for _ in 0..frames {
        layout(&app, &renderer);
    }
    let frame = start.elapsed() / frames;
    // Scrolling to the end and sorting again.
    let start = CpuInstant::now();
    let _ = app.update(panel_message(Msg::Scrolled("alarms".into(), 55_000, 700)));
    layout(&app, &renderer);
    let scrolled = start.elapsed();
    let start = CpuInstant::now();
    let _ = app.update(panel_message(Msg::Sort("alarms".into(), 0)));
    let sorted = start.elapsed();
    let start = CpuInstant::now();
    let _ = app.update(panel_message(Msg::Filter("alarms".into(), "db-01".into())));
    let filtered = start.elapsed();
    eprintln!(
        "2000 rows: answer read and arranged {adopted:?}, frame {frame:?}, scrolled frame {scrolled:?}, sort {sorted:?}, filter {filtered:?}"
    );
    // Generous bounds (a debug build; CPU time, so a busy machine does not count); a frame
    // that laid out every row would take far longer.
    assert!(adopted < Duration::from_secs(5), "{adopted:?}");
    assert!(frame < Duration::from_millis(500), "{frame:?}");
    assert!(scrolled < Duration::from_millis(500), "{scrolled:?}");
    assert!(sorted < Duration::from_millis(500), "{sorted:?}");
    assert!(filtered < Duration::from_millis(500), "{filtered:?}");
    // Only the rows in view are laid out.
    let state = &open(&app).tables["alarms"];
    let (first, last) = super::visible_range(state, state.lines.len(), super::line_height());
    assert!(last - first < 100, "{first}..{last}");
}

#[test]
fn only_an_event_the_user_started_may_ask_for_a_file() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    // A selection is no request of the user: its answer may not open the dialog.
    answer(&mut app, &tree(20));
    let _ = app.update(panel_message(Msg::Select("alarms".into(), "r1".into())));
    let save = json!({"file": {"save": {"name": "alarms.json", "text": "[]"}}});
    answer(&mut app, &save);
    assert!(app.w.plugin_file.is_none());
    assert!(open(&app).error.is_some(), "refused as an invalid answer");
    // A button is.
    let _ = app.update(panel_message(Msg::Click("reload".into())));
    answer(&mut app, &save);
    assert!(app.w.plugin_file.is_some());
}

#[test]
fn sidebar_answers_show_notices_header_and_notifications_and_set_timers() {
    let manifest = MANIFEST.replace(
        "rights = [\"panel\", \"palette\"]",
        "rights = [\"panel\", \"palette\", \"status\", \"notify\"]\ntimer_min_interval = 10",
    );
    let mut app = app_with(&manifest);
    let recorder = crate::notify::tests::Recorder::default();
    app.notifier = Arc::new(recorder.clone());
    let _ = app.toggle_plugin_panel("alarms", "list");
    answer(
        &mut app,
        &json!({"panel": [{"type": "divider"}], "actions": [
            {"notice": {"text": "3 new alarms", "level": "warning"}},
            {"header": {"text": "3 alarms", "level": "error"}},
            {"notify": {"title": "Alarm", "body": "Rack 4"}}
        ], "timers": [{"name": "poll", "every_secs": 30}]}),
    );
    assert!(open(&app).error.is_none());
    assert_eq!(
        app.w.toast.as_ref().map(|toast| toast.text.as_str()),
        Some("3 new alarms")
    );
    assert_eq!(
        app.w.plugin_items.first().map(|item| item.text.as_str()),
        Some("3 alarms")
    );
    assert_eq!(recorder.sent().len(), 1);
    assert_eq!(
        app.plugins.find("alarms").unwrap().timers.intervals(),
        [("poll", 30)]
    );
    // Stopped by a later answer; one below the manifest's minimum refuses the whole answer.
    let _ = app.update(panel_message(Msg::Reload));
    answer(
        &mut app,
        &json!({"timers": [{"name": "poll", "every_secs": 0}]}),
    );
    assert!(app.plugins.find("alarms").unwrap().timers.is_empty());
    let _ = app.update(panel_message(Msg::Reload));
    answer(
        &mut app,
        &json!({"panel": [], "timers": [{"name": "fast", "every_secs": 5}]}),
    );
    assert!(open(&app)
        .error
        .as_deref()
        .is_some_and(|error| error.contains("10")));
    assert!(app.plugins.find("alarms").unwrap().timers.is_empty());
    // Without the rights the header and the notification are refused (and logged), the notice
    // needs none.
    let mut app = self::app();
    app.notifier = Arc::new(recorder.clone());
    let _ = app.toggle_plugin_panel("alarms", "list");
    answer(
        &mut app,
        &json!({"actions": [
            {"notice": {"text": "hello"}},
            {"header": {"text": "x"}},
            {"notify": {"title": "y"}}
        ]}),
    );
    assert!(app.w.toast.is_some());
    assert!(app.w.plugin_items.is_empty());
    assert_eq!(recorder.sent().len(), 1, "no second notification");
    let refused = |right| {
        app.plugin_log()
            .into_iter()
            .any(|entry| entry.right == right && entry.outcome == Outcome::Refused)
    };
    assert!(refused(Right::Status) && refused(Right::Notify));
}

/// The scrollables of a laid-out window: their id, height and content height.
#[derive(Default)]
pub(crate) struct Scrollables(pub Vec<(Option<iced::advanced::widget::Id>, f32, f32)>);

impl Scrollables {
    /// Lays `element` out in `limits` and collects its scrollables.
    pub(crate) fn of<M>(
        element: &mut iced::Element<'_, M>,
        renderer: &iced::Renderer,
        limits: Limits,
    ) -> (Self, Size) {
        let mut widgets = WidgetTree::new(&*element);
        let node = element
            .as_widget_mut()
            .layout(&mut widgets, renderer, &limits);
        let mut found = Scrollables::default();
        element.as_widget_mut().operate(
            &mut widgets,
            iced::advanced::Layout::new(&node),
            renderer,
            &mut found,
        );
        (found, node.size())
    }

    /// The height and content height of the scrollable `id`.
    pub(crate) fn get(&self, id: &str) -> Option<(f32, f32)> {
        let id = iced::advanced::widget::Id::from(id.to_owned());
        self.0
            .iter()
            .find(|(found, ..)| found.as_ref() == Some(&id))
            .map(|(_, height, content)| (*height, *content))
    }
}

/// A renderer for layouts without a GPU.
pub(crate) fn renderer() -> iced::Renderer {
    iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        Font::DEFAULT,
        Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU")
}

impl iced::advanced::widget::Operation for Scrollables {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&iced::advanced::widget::Id>,
        bounds: iced::Rectangle,
        content_bounds: iced::Rectangle,
        _translation: iced::Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.0
            .push((id.cloned(), bounds.height, content_bounds.height));
    }
}

#[test]
fn a_tall_form_beside_a_table_scrolls() {
    let renderer = renderer();
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    let fields: Vec<Value> = (0..60)
        .map(|i| json!({"id": format!("f{i}"), "type": "text", "label": "Field"}))
        .collect();
    let mut value = tree(20);
    value["panel"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "form", "id": "edit", "fields": fields}));
    answer(&mut app, &value);
    let mut element = app.view();
    let limits = Limits::new(Size::ZERO, Size::new(1400.0, 900.0));
    let (found, _) = Scrollables::of(&mut element, &renderer, limits);
    let (height, content) = found
        .get("plugin-panel-form-edit")
        .expect("the form scrolls");
    assert!(
        content > height,
        "taller than its place: {height} for {content}"
    );
    // It leaves the table room.
    assert!(height <= crate::theme::dim::scaled(super::FORM_MAX_HEIGHT) + 0.5);
    let (table, _) = found.get("plugin-panel-table-alarms").expect("the table");
    assert!(table > 100.0, "{table}");
}

#[test]
fn a_sidebar_named_like_its_plugin_says_the_name_once() {
    let manifest = MANIFEST.replace("version = ", "title = \"Alarms\"\nversion = ");
    let mut app = app_with(&manifest);
    let _ = app.open_plugin_panel("alarms", "list");
    assert_eq!(app.plugin_panel_view(&app.w).title, "Alarms");
    let _ = app.open_plugin_panel("alarms", "filters");
    assert_eq!(app.plugin_panel_view(&app.w).title, "Filters · Alarms");
}

#[test]
fn short_forms_and_nested_tables_take_their_own_height() {
    let renderer = renderer();
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    let mut value = tree(20);
    let panel = value["panel"].as_array_mut().unwrap();
    panel.push(json!({"type": "form", "id": "edit", "fields": [
        {"id": "a", "type": "text", "label": "Name"},
        {"id": "b", "type": "switch", "label": "Loud"},
    ]}));
    let mut nested = table(2);
    nested["id"] = json!("few");
    panel.push(json!({"type": "section", "title": "Few", "children": [nested]}));
    answer(&mut app, &value);
    let mut element = app.view();
    let limits = Limits::new(Size::ZERO, Size::new(1400.0, 900.0));
    let (found, _) = Scrollables::of(&mut element, &renderer, limits);
    // The form as high as its fields: no room below them that the table could use.
    let (height, content) = found.get("plugin-panel-form-edit").expect("the form");
    assert!((height - content).abs() < 1.0, "{height} for {content}");
    assert!(height < crate::theme::dim::scaled(super::FORM_MAX_HEIGHT));
    // Two rows in two groups: the nested table is four lines high, not the most it may take.
    let (height, _) = found
        .get("plugin-panel-table-few")
        .expect("the nested table");
    assert_eq!(open(&app).tables["few"].lines.len(), 4);
    let lines = 4.0 * super::line_height();
    assert!((height - lines).abs() < 1.0, "{height} for {lines}");
    // The top-level table takes the rest.
    let (height, _) = found.get("plugin-panel-table-alarms").expect("the table");
    assert!(height > 200.0, "{height}");
}

/// Lays `element` out at most `width` wide; its size.
fn size_in<M>(element: iced::Element<'_, M>, renderer: &iced::Renderer, width: f32) -> Size {
    let mut element = element;
    let limits = Limits::new(Size::ZERO, Size::new(width, 10_000.0));
    Scrollables::of(&mut element, renderer, limits).1
}

#[test]
fn a_badge_never_wraps() {
    use crate::theme::PillKind;
    let renderer = renderer();
    let one = size_in(
        crate::overlay::chip::<()>("open", PillKind::Live),
        &renderer,
        300.0,
    );
    let long = size_in(
        crate::overlay::chip::<()>("acknowledged by the night shift", PillKind::Live),
        &renderer,
        60.0,
    );
    assert_eq!(one.height, long.height, "one line, cut where the room ends");
}

#[test]
fn buttons_flow_side_by_side_and_wrap_only_without_room() {
    let renderer = renderer();
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    let button = |id: &str| json!({"type": "button", "id": id, "label": "Go"});
    answer(
        &mut app,
        &json!({"panel": [button("a"), button("b"), button("c"), {"type": "divider"}, button("d")]}),
    );
    let open = open(&app);
    let elements = &open.tree.as_ref().unwrap().elements;
    let groups: Vec<usize> = elements
        .chunk_by(super::both_buttons)
        .map(<[_]>::len)
        .collect();
    assert_eq!(groups, [3, 1, 1]);
    let one = size_in(
        super::group_view(open, &elements[4..], None, 300.0),
        &renderer,
        300.0,
    );
    let three = size_in(
        super::group_view(open, &elements[..3], None, 300.0),
        &renderer,
        300.0,
    );
    assert_eq!(three.height, one.height, "one line");
    assert!(three.width > 2.0 * one.width);
    let narrow = size_in(
        super::group_view(open, &elements[..3], None, 300.0),
        &renderer,
        one.width * 1.5,
    );
    assert!(narrow.height > 2.0 * one.height, "one per line: {narrow:?}");
}

fn column(width: u16, align: crate::plugin::ui::Align) -> crate::plugin::ui::Column {
    crate::plugin::ui::Column {
        id: String::new(),
        title: String::new(),
        width,
        sortable: false,
        align,
    }
}

#[test]
fn short_columns_take_what_they_need_and_the_last_text_column_the_rest() {
    use crate::plugin::ui::Align::{Left, Right};
    let columns = [column(3, Left), column(2, Left), column(1, Right)];
    // Host names, badges only, small numbers.
    let widths = super::widths_in(
        &columns,
        &[400.0, 50.0, 20.0],
        &[true, false, true],
        300.0,
        40.0,
    );
    assert_eq!(widths.rest, 0, "the badge column is no text column");
    assert_eq!(widths.px, [210.0, 50.0, 40.0], "at least the minimum");
    // Wide cells in a short column get its share of the room at most.
    let widths = super::widths_in(
        &columns,
        &[100.0, 500.0, 20.0],
        &[true, true, true],
        300.0,
        40.0,
    );
    assert_eq!(widths.rest, 1, "the last left-aligned text column");
    assert_eq!(widths.px, [100.0, 160.0, 40.0]);
    // Too many columns: the others shrink evenly, the rest column keeps the minimum.
    let many: Vec<_> = (0..8).map(|_| column(1, Left)).collect();
    let widths = super::widths_in(&many, &[100.0; 8], &[true; 8], 300.0, 40.0);
    assert_eq!(widths.rest, 7);
    assert!(
        (widths.px.iter().sum::<f32>() - 300.0).abs() < 0.01,
        "{widths:?}"
    );
    assert_eq!(widths.px[7], 40.0);
    assert!(super::widths_in(&[], &[], &[], 300.0, 40.0).px.is_empty());
}

#[test]
fn cells_are_cut_with_an_ellipsis_at_their_end_only() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    let long = "db-0001.a-very-long-subdomain.of-a-data-centre.example.com";
    let mut value = tree(3);
    value["panel"][1]["rows"][1]["cells"][0] = json!(long);
    answer(&mut app, &value);
    crate::present_view::start_recording();
    drop(app.view());
    let shown = crate::present_view::take_shown();
    // A name that fits stays whole, a long one keeps its start and ends in "…".
    assert!(
        shown.iter().any(|text| text == "db-0000.example.com"),
        "{shown:?}"
    );
    let cut = shown
        .iter()
        .find(|text| text.starts_with("db-0001.a-very") && text.ends_with('…'))
        .expect("the long name cut");
    assert!(cut.len() < long.len());
    assert!(!shown.iter().any(|text| text == long));
    assert_eq!(super::fit_shown("short", 300.0), "short");
    assert_eq!(super::fit_shown(long, 0.0), "…");
}

/// A plugin of API 4 with a sidebar, the clipboard and a channel.
const MANIFEST_4: &str = "api = 4\nname = \"alarms\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Alarms.\"\nrights = [\"panel\", \"palette\", \"clipboard\", \"channel.publish\"]\n\n[[command]]\nid = \"sync\"\ntitle = \"Sync\"\n\n[[panel]]\nid = \"list\"\ntitle = \"Alarms\"\n\n[[channel]]\nname = \"alarms\"\ndescription = \"Open alarms\"\n";

/// A tree with the parts of API 4 that the view draws.
fn tree_4(rows: usize) -> Value {
    let rows: Vec<Value> = (0..rows)
        .map(|index| {
            json!({
                "key": format!("r{index}"),
                "cells": [{"text": format!("db-{index:04}.example.com"), "style": ["bold"], "sub": format!("10.0.{}.{}", index / 250, index % 250)}, {"text": "open", "color": "orange", "badge": true}],
                "detail": [{"label": "Since", "value": "10:42"}, {"label": "Rack", "value": "4", "color": "purple"}, {"label": "Owner", "value": "ops"}],
            })
        })
        .collect();
    json!({"panel": [
        {"type": "tiles", "items": [{"id": "critical", "label": "Critical", "value": 3, "color": "orange"}, {"label": "Minor", "value": 12, "color": "yellow"}]},
        {"type": "badges", "items": [{"text": "only open", "id": "only-open", "color": "purple"}]},
        {"type": "row", "children": [
            {"type": "button", "id": "ack", "label": "Ack all", "color": "purple", "variant": "soft"},
            {"type": "button", "id": "off", "label": "Off", "disabled": true},
        ]},
        {"type": "table", "id": "alarms", "expandable": true, "detail_columns": 2,
            "columns": [{"id": "host", "title": "Host", "width": 3}, {"id": "state", "title": "State"}],
            "actions": [{"id": "connect", "label": "Connect", "color": "accent"}, {"id": "ack", "label": "Ack", "disabled": true}],
            "rows": rows},
    ]})
}

#[test]
fn api_4_tiles_badges_and_buttons_click_and_dimmed_ones_do_not() {
    let mut app = app_with(MANIFEST_4);
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree_4(3));
    layout(&app, &renderer());
    for id in ["critical", "only-open", "ack", "off", "nothing"] {
        let _ = app.update(panel_message(Msg::Click(id.into())));
        if calling(&app).is_some() {
            answer(&mut app, &json!({}));
        }
    }
    let clicks: Vec<String> = sent(&app)
        .into_iter()
        .filter_map(|event| match event {
            Event::Click { id } => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(clicks, ["critical", "only-open", "ack"]);
    // A dimmed row action does nothing either.
    let _ = app.update(panel_message(Msg::RowAction(
        "alarms".into(),
        "r0".into(),
        "ack".into(),
    )));
    let _ = app.update(panel_message(Msg::RowAction(
        "alarms".into(),
        "r0".into(),
        "connect".into(),
    )));
    assert!(matches!(
        sent(&app).last(),
        Some(Event::RowAction { action, .. }) if action == "connect"
    ));
    assert_eq!(
        sent(&app)
            .iter()
            .filter(|event| matches!(event, Event::RowAction { .. }))
            .count(),
        1
    );
}

#[test]
fn api_4_rows_unfold_in_place_and_the_table_still_lays_out_only_what_is_in_view() {
    let mut app = app_with(MANIFEST_4);
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree_4(2_000));
    for key in ["r1", "r5", "r1999"] {
        let _ = app.update(panel_message(Msg::Expand("alarms".into(), key.into())));
    }
    let _ = app.update(panel_message(Msg::Expand("alarms".into(), "r5".into())));
    let _ = app.update(panel_message(Msg::Expand("alarms".into(), "nope".into())));
    let state = &open(&app).tables["alarms"];
    let mut expanded: Vec<&str> = state.expanded.iter().map(String::as_str).collect();
    expanded.sort_unstable();
    assert_eq!(expanded, ["r1", "r1999"]);
    let renderer = renderer();
    layout(&app, &renderer);
    // The room above and below and the lines laid out add up to the whole table, wherever it
    // is scrolled to.
    let table = open(&app)
        .tree
        .as_ref()
        .and_then(|shown| shown.table("alarms"))
        .unwrap()
        .clone();
    let table = &table;
    let height = super::row_height(table);
    assert!(table.tall && height > super::line_height());
    let unfolded = super::unfolded_height(table, &table.rows[1], width(&app));
    let whole = 2_000.0 * height + 2.0 * unfolded;
    for offset in [0, 600, 40_000, 200_000] {
        let _ = app.update(panel_message(Msg::Scrolled("alarms".into(), offset, 700)));
        layout(&app, &renderer);
        let state = &open(&app).tables["alarms"];
        let (first, last, above, below) = super::window(table, state, height, width(&app));
        assert!(first <= last && last - first < 100, "{first}..{last}");
        let shown: f32 = state.lines[first..last]
            .iter()
            .map(|line| match line {
                Line::Row(index) if state.expanded.contains(&table.rows[*index].key) => {
                    height + unfolded
                }
                _ => height,
            })
            .sum();
        assert!(
            (above + shown + below - whole).abs() < 0.5,
            "{offset}: {above} + {shown} + {below} != {whole}"
        );
    }
    // Rows that are gone are folded; a table that no longer unfolds forgets them all.
    let _ = app.update(panel_message(Msg::Reload));
    answer(&mut app, &tree_4(3));
    assert_eq!(
        open(&app).tables["alarms"]
            .expanded
            .iter()
            .collect::<Vec<_>>(),
        [&"r1".to_owned()]
    );
    let _ = app.update(panel_message(Msg::Reload));
    answer(&mut app, &tree(3));
    assert!(open(&app).tables["alarms"].expanded.is_empty());
}

#[test]
fn api_4_a_chosen_row_below_unfolded_rows_is_scrolled_into_view() {
    let mut app = app_with(MANIFEST_4);
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree_4(100));
    for index in 0..10 {
        let _ = app.update(panel_message(Msg::Expand(
            "alarms".into(),
            format!("r{index}"),
        )));
    }
    let _ = app.update(panel_message(Msg::Scrolled("alarms".into(), 0, 300)));
    let table = open(&app)
        .tree
        .as_ref()
        .and_then(|shown| shown.table("alarms"))
        .unwrap()
        .clone();
    let height = super::row_height(&table);
    let unfolded = super::unfolded_height(&table, &table.rows[0], width(&app));
    for (key, top) in [
        ("r12", 12.0 * height + 10.0 * unfolded),
        ("r3", 3.0 * height + 3.0 * unfolded),
    ] {
        let _ = app.update(panel_message(Msg::Select("alarms".into(), key.into())));
        let state = &open(&app).tables["alarms"];
        assert!(
            state.offset <= top && top + height <= state.offset + 300.0,
            "{key} at {top} is out of view at {}",
            state.offset
        );
        if calling(&app).is_some() {
            answer(&mut app, &json!({}));
        }
    }
}

/// The texts of a laid-out window with their left edges.
#[derive(Default)]
struct Placed(Vec<(String, f32)>);

impl iced::advanced::widget::Operation for Placed {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        operate(self);
    }

    fn text(
        &mut self,
        _: Option<&iced::advanced::widget::Id>,
        bounds: iced::Rectangle,
        text: &str,
    ) {
        self.0.push((text.to_owned(), bounds.x));
    }
}

#[test]
fn api_4_columns_stand_below_their_titles_in_rows_that_unfold_and_rows_that_do_not() {
    let mut app = app_with(MANIFEST_4);
    let _ = app.open_plugin_panel("alarms", "list");
    // The first row unfolds (▸), the second has nothing to unfold.
    answer(
        &mut app,
        &json!({"panel": [{"type": "table", "id": "t", "expandable": true,
        "columns": [{"id": "host", "title": "Host", "width": 3}, {"id": "state", "title": "State"}],
        "rows": [
            {"key": "a", "cells": ["db-1", {"text": "open", "badge": true}], "detail": [{"label": "Rack", "value": "4"}]},
            {"key": "b", "cells": ["db-2", {"text": "done", "badge": true}]},
        ]}]}),
    );
    let renderer = renderer();
    let mut element = app.view();
    let mut widgets = WidgetTree::new(&element);
    let limits = Limits::new(Size::ZERO, Size::new(1400.0, 900.0));
    let node = element
        .as_widget_mut()
        .layout(&mut widgets, &renderer, &limits);
    let mut placed = Placed::default();
    element.as_widget_mut().operate(
        &mut widgets,
        iced::advanced::Layout::new(&node),
        &renderer,
        &mut placed,
    );
    let x = |wanted: &str| {
        placed
            .0
            .iter()
            .find(|(text, _)| text == wanted)
            .map(|(_, x)| *x)
            .unwrap_or_else(|| panic!("{wanted} in {:?}", placed.0))
    };
    let dim = crate::theme::dim::scaled;
    assert!((x("open") - x("done")).abs() < 0.5, "the rows agree");
    let title = x("State") - crate::theme::dim::space_xs();
    let badge = x("open") - dim(super::BADGE_PADDING);
    assert!(
        (title - badge).abs() < 0.5,
        "title at {title}, cells at {badge}"
    );
}

#[test]
fn api_4_a_row_with_nothing_to_unfold_any_more_takes_no_room_for_it() {
    let mut app = app_with(MANIFEST_4);
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree_4(100));
    for index in 0..10 {
        let _ = app.update(panel_message(Msg::Expand(
            "alarms".into(),
            format!("r{index}"),
        )));
    }
    // The first row stays unfolded, but it has no details and the table no actions any more.
    let mut bare = tree_4(100);
    bare["panel"][3]["rows"][0]["detail"] = json!([]);
    bare["panel"][3]["actions"] = json!([]);
    let _ = app.update(panel_message(Msg::Reload));
    answer(&mut app, &bare);
    // Scrolled past it: the room above the lines laid out holds it.
    let _ = app.update(panel_message(Msg::Scrolled("alarms".into(), 3_000, 300)));
    let table = open(&app)
        .tree
        .as_ref()
        .and_then(|shown| shown.table("alarms"))
        .unwrap()
        .clone();
    let height = super::row_height(&table);
    let state = &open(&app).tables["alarms"];
    let unfolded = super::unfolded_height(&table, &table.rows[1], width(&app));
    let (first, last, above, below) = super::window(&table, state, height, width(&app));
    let shown = state.lines.len() as f32 * height + 9.0 * unfolded;
    let laid: f32 = state.lines[first..last]
        .iter()
        .map(|line| match line {
            Line::Row(index)
                if state.expanded.contains(&table.rows[*index].key)
                    && super::unfolds(&table, &table.rows[*index]) =>
            {
                height + unfolded
            }
            _ => height,
        })
        .sum();
    assert!(
        (above + laid + below - shown).abs() < 0.5,
        "{above} + {laid} + {below} != {shown}"
    );
}

#[test]
fn api_4_typing_reaches_the_plugin_after_a_pause() {
    let form = json!({"panel": [{"type": "form", "id": "f", "live": true, "fields": [
        {"id": "q", "type": "text", "label": "Search"},
        {"id": "state", "type": "select", "label": "State", "inline": true, "options": [{"value": "open", "label": "Open"}, {"value": "all", "label": "All"}]},
    ]}]});
    let changes = |app: &App| {
        sent(app)
            .iter()
            .filter(|event| matches!(event, Event::Form(value) if value["event"] == "form_change"))
            .count()
    };
    let mut app = app_with(MANIFEST_4);
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &form);
    for typed in ["d", "db", "db-"] {
        let _ = app.update(panel_message(Msg::Form(
            "f".into(),
            FormMessage(FormMsg::Edit(vec![0], typed.into())),
        )));
    }
    assert_eq!(changes(&app), 0, "nothing while typing");
    // Only the pause after the last key counts.
    let last = open(&app).form_edit;
    let _ = app.update(panel_message(Msg::FormDue(last - 1)));
    assert_eq!(changes(&app), 0);
    let _ = app.update(panel_message(Msg::FormDue(last)));
    assert_eq!(changes(&app), 1);
    answer(&mut app, &json!({}));
    let Some(Event::Form(event)) = sent(&app).last().cloned() else {
        panic!("no form event");
    };
    assert_eq!(event["values"]["q"], "db-");
    let _ = app.update(panel_message(Msg::FormDue(last)));
    assert_eq!(changes(&app), 1, "once");
    // A choice goes out at once and takes the place of the typing before it.
    let _ = app.update(panel_message(Msg::Form(
        "f".into(),
        FormMessage(FormMsg::Edit(vec![0], "db-1".into())),
    )));
    let _ = app.update(panel_message(Msg::Form(
        "f".into(),
        FormMessage(FormMsg::Select(vec![1], 1)),
    )));
    assert_eq!(changes(&app), 2);
    let _ = app.update(panel_message(Msg::FormDue(open(&app).form_edit)));
    assert_eq!(changes(&app), 2, "the typing went out with the choice");
}

#[test]
fn api_4_typing_in_one_form_is_not_lost_to_a_change_in_another() {
    let forms = json!({"panel": [
        {"type": "form", "id": "f", "live": true, "fields": [{"id": "q", "type": "text", "label": "Search"}]},
        {"type": "form", "id": "g", "live": true, "fields": [
            {"id": "on", "type": "switch", "label": "On"},
            {"id": "name", "type": "text", "label": "Name"},
        ]},
    ]});
    let changes = |app: &App, form: &str| -> Vec<Value> {
        sent(app)
            .into_iter()
            .filter_map(|event| match event {
                Event::Form(value) if value["event"] == "form_change" && value["form"] == form => {
                    Some(value["values"].clone())
                }
                _ => None,
            })
            .collect()
    };
    let edit = |app: &mut App, form: &str, message: FormMsg| {
        let _ = app.update(panel_message(Msg::Form(form.into(), FormMessage(message))));
        while calling(app).is_some() {
            answer(app, &json!({}));
        }
    };
    let mut app = app_with(MANIFEST_4);
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &forms);
    // Typing in one form, then a switch in the other before the pause is over.
    edit(&mut app, "f", FormMsg::Edit(vec![0], "db-".into()));
    edit(&mut app, "g", FormMsg::Switch(vec![0], true));
    assert_eq!(
        changes(&app, "f"),
        [json!({"q": "db-"})],
        "the typing still goes out"
    );
    assert_eq!(changes(&app, "g"), [json!({"on": true, "name": ""})]);
    // Typing in one form, then in the other: each form's last typing reaches the plugin.
    edit(&mut app, "f", FormMsg::Edit(vec![0], "db-1".into()));
    edit(&mut app, "g", FormMsg::Edit(vec![1], "x".into()));
    let _ = app.update(panel_message(Msg::FormDue(open(&app).form_edit)));
    while calling(&app).is_some() {
        answer(&mut app, &json!({}));
    }
    assert_eq!(changes(&app, "f").last(), Some(&json!({"q": "db-1"})));
    assert_eq!(
        changes(&app, "g").last(),
        Some(&json!({"on": true, "name": "x"}))
    );
}

/// API 1 to 3 plugins run as before: the keys of API 4 in a tree are not read, its colours and
/// actions are refused, and typing in a live form goes out at once.
#[test]
fn an_api_3_sidebar_renders_and_runs_unchanged() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    let old = json!({"panel": [
        {"type": "badges", "items": [{"text": "open", "id": "x", "color": "danger"}]},
        {"type": "button", "id": "b", "label": "B", "disabled": true, "color": "nope"},
        {"type": "table", "id": "alarms", "expandable": true,
            "columns": [{"id": "a", "title": "A"}],
            "actions": [{"id": "go", "label": "Go", "disabled": true}],
            "rows": [{"key": "k", "cells": [{"text": "x", "style": "bold", "sub": "y"}], "detail": [{"label": "L", "value": "V"}]}]},
        {"type": "form", "id": "f", "live": true, "fields": [{"id": "q", "type": "text", "inline": true}]},
    ]});
    answer(&mut app, &old);
    assert!(open(&app).error.is_none());
    layout(&app, &renderer());
    let tree = open(&app).tree.as_ref().unwrap();
    let table = tree.table("alarms").unwrap();
    assert!(!table.expandable && !table.tall);
    // The "dimmed" button is a button, the badge is no button, the row action works.
    let _ = app.update(panel_message(Msg::Click("x".into())));
    let _ = app.update(panel_message(Msg::Click("b".into())));
    answer(&mut app, &json!({}));
    let _ = app.update(panel_message(Msg::RowAction(
        "alarms".into(),
        "k".into(),
        "go".into(),
    )));
    answer(&mut app, &json!({}));
    let _ = app.update(panel_message(Msg::Expand("alarms".into(), "k".into())));
    assert!(open(&app).tables["alarms"].expanded.is_empty());
    let _ = app.update(panel_message(Msg::Form(
        "f".into(),
        FormMessage(FormMsg::Edit(vec![0], "d".into())),
    )));
    let events = sent(&app);
    assert!(
        matches!(&events[1], Event::Click { id } if id == "b"),
        "{events:?}"
    );
    assert!(matches!(&events[2], Event::RowAction { action, .. } if action == "go"));
    assert!(matches!(&events[3], Event::Form(value) if value["event"] == "form_change"));
    assert_eq!(events.len(), 4);
    // Colours and actions of API 4 are unknown to it: the answer is refused whole.
    for refused in [
        json!({"panel": [{"type": "text", "text": "x", "color": "purple"}]}),
        json!({"panel": [{"type": "tiles", "items": []}]}),
        json!({"actions": [{"copy": {"text": "x"}}]}),
        json!({"actions": [{"open_host": {"name": "db-1.example.com", "target": "tab"}}]}),
    ] {
        let mut app = super::tests::app();
        let _ = app.open_plugin_panel("alarms", "list");
        answer(&mut app, &refused);
        assert!(open(&app).error.is_some(), "{refused}");
    }
}

/// The clipboard only after a click in the sidebar, as the consent text says: not in the answer
/// to its opening (also one an `open_panel` led to), a selection, a filter or typing.
#[test]
fn api_4_copies_only_after_a_click_a_row_action_or_a_submit() {
    let mut app = app_with(MANIFEST_4);
    let copy = json!({"actions": [{"copy": {"text": "db-1.example.com"}}]});
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &copy);
    assert!(app.present.copies.borrow().is_empty(), "not when it opens");
    assert_eq!(
        fixtures::outcomes(&app, Right::Clipboard),
        [Outcome::Refused]
    );
    let form = json!({"panel": [{"type": "form", "id": "f", "live": true, "fields": [{"id": "q", "type": "text"}]}],
        "actions": [{"copy": {"text": "db-1.example.com"}}]});
    let _ = app.update(panel_message(Msg::Reload));
    answer(&mut app, &form);
    // Typing (after its pause) copies nothing; the submit does.
    let _ = app.update(panel_message(Msg::Form(
        "f".into(),
        FormMessage(FormMsg::Edit(vec![0], "db".into())),
    )));
    let _ = app.update(panel_message(Msg::FormDue(open(&app).form_edit)));
    answer(&mut app, &copy);
    assert!(app.present.copies.borrow().is_empty(), "not after typing");
    let _ = app.update(panel_message(Msg::Form(
        "f".into(),
        FormMessage(FormMsg::Submit),
    )));
    answer(&mut app, &copy);
    assert_eq!(app.present.copies.borrow().len(), 1, "after the submit");
    // A row action copies too.
    answer_tree_then(&mut app, &tree_4(3));
    let _ = app.update(panel_message(Msg::RowAction(
        "alarms".into(),
        "r0".into(),
        "connect".into(),
    )));
    answer(&mut app, &copy);
    assert_eq!(app.present.copies.borrow().len(), 2, "after a row action");
    assert_eq!(
        fixtures::outcomes(&app, Right::Clipboard),
        [
            Outcome::Refused,
            Outcome::Refused,
            Outcome::Refused,
            Outcome::Ok,
            Outcome::Ok
        ]
    );
}

/// Reads the sidebar again and answers with `tree`.
fn answer_tree_then(app: &mut App, tree: &Value) {
    let _ = app.update(panel_message(Msg::Reload));
    answer(app, tree);
}

#[test]
fn api_4_answers_copy_open_the_settings_publish_and_place_hosts() {
    let dir = TempDir::sub("plugin-panel-v4-actions");
    let mut app = crate::test_env::app_with_config(&dir);
    app.plugins = Plugins::with(vec![fixtures::installed_from(MANIFEST_4)], Arc::new(Silent));
    app.launch_program = Some(crate::Shell::new(
        "sh".to_owned(),
        vec!["-c".into(), "sleep 60".into()],
    ));
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree_4(3));
    let copy = json!({"actions": [{"copy": {"text": "db-1.example.com"}}]});
    // Only after a click: a selection copies nothing.
    let _ = app.update(panel_message(Msg::Select("alarms".into(), "r1".into())));
    answer(&mut app, &copy);
    assert!(app.present.copies.borrow().is_empty());
    assert_eq!(
        fixtures::outcomes(&app, Right::Clipboard),
        [Outcome::Refused]
    );
    let _ = app.update(panel_message(Msg::Click("ack".into())));
    answer(&mut app, &copy);
    assert_eq!(*app.present.copies.borrow(), ["db-1.example.com"]);
    // Without the right nothing is copied.
    app.plugins
        .find_mut("alarms")
        .expect("installed")
        .installed
        .grants
        .rights
        .remove(&Right::Clipboard);
    let _ = app.update(panel_message(Msg::Click("ack".into())));
    answer(&mut app, &copy);
    assert_eq!(app.present.copies.borrow().len(), 1);
    // Publishing from a sidebar: with the right and the rate of every publish.
    let _ = app.update(panel_message(Msg::Click("ack".into())));
    answer(
        &mut app,
        &json!({"actions": [{"publish": {"channel": "alarms", "data": {"count": 3}}}]}),
    );
    assert_eq!(
        fixtures::outcomes(&app, Right::ChannelPublish),
        [Outcome::Ok]
    );
    // A host in a tab of its own, protected as live although its name is not.
    let (tabs, panes) = (app.w.tabs.len(), app.tab().panes.len());
    let _ = app.update(panel_message(Msg::Click("ack".into())));
    answer(
        &mut app,
        &json!({"actions": [{"open_host": {"name": "db-1.example.com", "target": "tab", "live": true}}]}),
    );
    assert_eq!(app.w.tabs.len(), tabs + 1);
    assert!(app.focused().live, "protected as a live host");
    // Below the focused pane, not live.
    let panes_before = app.tab().panes.len();
    let _ = app.update(panel_message(Msg::Click("ack".into())));
    answer(
        &mut app,
        &json!({"actions": [{"open_host": {"name": "db-2.example.com", "target": "split"}}]}),
    );
    assert_eq!(app.tab().panes.len(), panes_before + 1);
    assert!(!app.focused().live);
    assert!(panes >= 1);
    // Its own settings page, after a click only.
    let _ = app.update(panel_message(Msg::Select("alarms".into(), "r2".into())));
    answer(&mut app, &json!({"actions": [{"open_settings": {}}]}));
    assert!(app.settings_dialog.is_none());
    let _ = app.update(panel_message(Msg::Click("ack".into())));
    answer(&mut app, &json!({"actions": [{"open_settings": {}}]}));
    let dialog = app.settings_dialog.as_ref().expect("the settings are open");
    assert!(dialog.plugins.form.is_some(), "on the plugin's own page");
}

/// A plugin of API 5 whose sidebar asks for its widths.
const MANIFEST_5: &str = "api = 5\nname = \"alarms\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Alarms.\"\nrights = [\"panel\"]\n\n[[panel]]\nid = \"list\"\ntitle = \"Alarms\"\nmin_width = 400\npreferred_width = 560\n\n[[panel]]\nid = \"filters\"\ntitle = \"Filters\"\n";

/// The drag message of the sidebar's handle.
fn resize(app: &mut App, msg: crate::plugin_sidebar_width::Msg) {
    let _ = app.update(panel_message(Msg::Resize(msg)));
}

/// Moves the pointer to where it drags the sidebar to `width` (at the interface scale 100 %).
fn drag_to(app: &mut App, width: f32) {
    let right = app.w.window_width - crate::theme::dim::pane_gap();
    let x = (right - width - crate::plugin_sidebar_width::HANDLE / 2.0).round() as i32;
    resize(app, crate::plugin_sidebar_width::Msg::Move(x));
}

#[test]
fn a_plugin_sidebar_starts_at_its_preferred_width_and_keeps_the_dragged_one() {
    use crate::plugin_sidebar_width::Msg as Drag;
    let mut app = app_with(MANIFEST_5);
    app.w.window_width = 1440.0;
    // Nothing open: the width of every sidebar.
    assert_eq!(app.plugin_sidebar_width(&app.w), crate::sidebar::WIDTH);
    let _ = app.open_plugin_panel("alarms", "list");
    assert_eq!(app.plugin_sidebar_width(&app.w), 560.0);
    // Moving without the button down on the handle does nothing.
    drag_to(&mut app, 700.0);
    assert_eq!(app.plugin_sidebar_width(&app.w), 560.0);
    resize(&mut app, Drag::Start);
    assert!(app.w.plugin_panel.resize.dragging);
    drag_to(&mut app, 700.0);
    assert_eq!(app.plugin_sidebar_width(&app.w), 700.0);
    // Not wider than the window leaves for the terminal, not narrower than its minimum.
    resize(&mut app, Drag::Move(0));
    assert_eq!(app.plugin_sidebar_width(&app.w), 1440.0 - 360.0);
    resize(&mut app, Drag::Move(1430));
    assert_eq!(app.plugin_sidebar_width(&app.w), 400.0);
    drag_to(&mut app, 640.0);
    resize(&mut app, Drag::End);
    assert!(!app.w.plugin_panel.resize.dragging);
    drag_to(&mut app, 900.0);
    assert_eq!(app.plugin_sidebar_width(&app.w), 640.0);
    assert_eq!(app.sidebar_widths.get("alarms", "list"), Some(640.0));
    // Per sidebar: the other one has the defaults of older plugins.
    let _ = app.open_plugin_panel("alarms", "filters");
    assert_eq!(app.plugin_sidebar_width(&app.w), 340.0);
    let _ = app.open_plugin_panel("alarms", "list");
    assert_eq!(app.plugin_sidebar_width(&app.w), 640.0);
    // A narrower window narrows it; the choice stays.
    app.w.window_width = 900.0;
    assert_eq!(app.plugin_sidebar_width(&app.w), 540.0);
    app.w.window_width = 1440.0;
    // A double click gives it the preferred width again.
    resize(&mut app, Drag::Reset);
    assert_eq!(app.plugin_sidebar_width(&app.w), 560.0);
    assert_eq!(app.sidebar_widths.get("alarms", "list"), None);
    // The hover shows the handle.
    resize(&mut app, Drag::Hover(true));
    assert!(app.w.plugin_panel.resize.hovered);
    resize(&mut app, Drag::Hover(false));
    assert!(!app.w.plugin_panel.resize.hovered);
}

#[test]
fn older_plugins_start_at_340_and_can_be_dragged_too() {
    use crate::plugin_sidebar_width::Msg as Drag;
    let mut app = app();
    app.w.window_width = 1440.0;
    let _ = app.open_plugin_panel("alarms", "list");
    assert_eq!(app.plugin_sidebar_width(&app.w), 340.0);
    resize(&mut app, Drag::Start);
    resize(&mut app, Drag::Move(1430));
    resize(&mut app, Drag::End);
    assert_eq!(app.plugin_sidebar_width(&app.w), 280.0);
    // The window is laid out with the sidebar at that width.
    layout(&app, &renderer());
}

/// The bounds of every container, text and scrollable of a laid-out element, but not of what
/// is inside a scrollable (that may be taller than its view).
#[derive(Default)]
struct Bounds {
    bounds: Vec<iced::Rectangle>,
    skip: bool,
}

impl iced::advanced::widget::Operation for Bounds {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        if !std::mem::take(&mut self.skip) {
            operate(self);
        }
    }

    fn container(&mut self, _id: Option<&iced::advanced::widget::Id>, bounds: iced::Rectangle) {
        self.bounds.push(bounds);
    }

    fn text(&mut self, _id: Option<&iced::advanced::widget::Id>, bounds: iced::Rectangle, _: &str) {
        self.bounds.push(bounds);
    }

    fn scrollable(
        &mut self,
        _id: Option<&iced::advanced::widget::Id>,
        bounds: iced::Rectangle,
        _content_bounds: iced::Rectangle,
        _translation: iced::Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.bounds.push(bounds);
        // Its content is the next thing traversed.
        self.skip = true;
    }
}

/// Lays `element` out in `size`: the bounds of what it shows (see [`Bounds`]).
fn placed(
    element: &mut iced::Element<'_, crate::Message>,
    renderer: &iced::Renderer,
    size: Size,
) -> Vec<iced::Rectangle> {
    let mut widgets = WidgetTree::new(&*element);
    let node =
        element
            .as_widget_mut()
            .layout(&mut widgets, renderer, &Limits::new(Size::ZERO, size));
    let mut found = Bounds::default();
    element.as_widget_mut().operate(
        &mut widgets,
        iced::advanced::Layout::new(&node),
        renderer,
        &mut found,
    );
    found.bounds
}

#[test]
fn the_body_never_reaches_past_its_bounds_and_under_the_key_hint() {
    let renderer = renderer();
    let mut app = app_with(MANIFEST_4);
    let _ = app.open_plugin_panel("alarms", "list");
    let fields: Vec<Value> = (0..30)
        .map(|i| json!({"id": format!("f{i}"), "type": "text", "label": "Field"}))
        .collect();
    let properties: Vec<Value> = (0..40)
        .map(|i| json!({"label": format!("Label {i}"), "value": "a value"}))
        .collect();
    let mut table = table(200);
    table["selected"] = json!("r3");
    for row in table["rows"].as_array_mut().unwrap() {
        row["detail"] = json!(properties.clone());
    }
    let value = json!({"panel": [
        {"type": "tiles", "items": (0..5).map(|i| json!({"label": format!("L{i}"), "value": "12"})).collect::<Vec<_>>()},
        {"type": "text", "text": "34 of 1840 · updated 3 s ago", "style": "dim"},
        {"type": "properties", "items": properties},
        {"type": "form", "id": "edit", "fields": fields},
        table,
        {"type": "button", "id": "a", "label": "Acknowledge all"},
        {"type": "button", "id": "b", "label": "Escalate"},
        {"type": "section", "title": "More", "children": [{"type": "text", "text": "Below the table"}]},
    ]});
    answer(&mut app, &value);
    assert!(app.w.plugin_panel.open.as_ref().unwrap().error.is_none());
    for sidebar in [340.0, 560.0] {
        for height in [400.0, 900.0] {
            let width = crate::plugin_sidebar_width::body_width(sidebar);
            let mut body = super::panel_body(open(&app), None, false, width, height);
            let parts = placed(&mut body, &renderer, Size::new(width, height));
            assert!(parts.len() > 10, "{parts:?}");
            for part in &parts {
                assert!(
                    part.y >= -0.5 && part.y + part.height <= height + 0.5,
                    "{sidebar}×{height}: {part:?}"
                );
                assert!(part.x + part.width <= width + 0.5, "{sidebar}: {part:?}");
            }
            // The table keeps room for its rows.
            let (table, _) = Scrollables::of(
                &mut super::panel_body(open(&app), None, false, width, height),
                &renderer,
                Limits::new(Size::ZERO, Size::new(width, height)),
            )
            .0
            .get("plugin-panel-table-alarms")
            .expect("the table");
            assert!(table > 40.0, "{sidebar}×{height}: {table}");
        }
    }
}

#[test]
fn columns_take_the_real_width_and_narrow_ones_stay_narrow() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(9));
    let open = open(&app);
    let table = open.tree.as_ref().unwrap().table("alarms").unwrap();
    let widest = &open.tables["alarms"].widest;
    let narrow = super::column_widths(table, widest, 300.0);
    let wide = super::column_widths(table, widest, 520.0);
    let sum = |widths: &super::Widths| widths.px.iter().sum::<f32>();
    // The room grows with the width, and the rest column takes it.
    assert!(
        (sum(&wide) - sum(&narrow) - 220.0).abs() < 0.5,
        "{narrow:?} {wide:?}"
    );
    assert_eq!(wide.px[2], narrow.px[2]);
    // The column of one-digit numbers is as narrow as its title, below the old 48 px.
    assert!(
        wide.px[2] < crate::theme::dim::scaled(48.0),
        "{:?}",
        wide.px
    );
    assert!(wide.px[2] >= crate::theme::dim::scaled(super::MIN_COLUMN));
}

#[test]
fn unfolded_rows_put_labels_above_values_that_wrap_and_actions_wrap() {
    let mut app = app_with(MANIFEST_4);
    let _ = app.open_plugin_panel("alarms", "list");
    let long = "the disk of db-0001.example.com is 97 % full since the backup of the night ran";
    answer(
        &mut app,
        &json!({"panel": [{"type": "table", "id": "t", "expandable": true, "detail_columns": 2,
        "columns": [{"id": "a", "title": "Host"}],
        "actions": [
            {"id": "c", "label": "Connect", "style": "primary"},
            {"id": "h", "label": "Insert host"},
            {"id": "m", "label": "Insert message"},
            {"id": "f", "label": "All fields"},
        ],
        "rows": [
            {"key": "short", "cells": ["a"], "detail": [{"label": "Team", "value": "ops-day"}]},
            {"key": "long", "cells": ["b"], "detail": [{"label": "Team", "value": "ops-day"}, {"label": "Message", "value": long}]},
        ]}]}),
    );
    let table = open(&app)
        .tree
        .as_ref()
        .unwrap()
        .table("t")
        .unwrap()
        .clone();
    let line = super::small_line();
    // One short field: its label, then its value, below each other.
    let room = super::unfolded_room(500.0);
    let short = &table.rows[0].detail;
    let one = super::field_line_height(short, super::field_width(&table, room));
    assert!((one - (2.0 * line + crate::theme::dim::space_xxs())).abs() < 0.01);
    // A long value wraps: more lines where the room is narrow, at most VALUE_LINES.
    let long_row = &table.rows[1];
    let narrow = super::unfolded_height(&table, long_row, 300.0);
    let wide = super::unfolded_height(&table, long_row, 1200.0);
    assert!(narrow > wide, "{narrow} {wide}");
    assert_eq!(super::value_lines(long, 10.0), super::VALUE_LINES);
    assert_eq!(super::value_lines("ops-day", 200.0), 1);
    // The four actions: one line when wide, more when narrow.
    let labels = ["Connect", "Insert host", "Insert message", "All fields"];
    assert_eq!(super::button_lines(labels, 1200.0), 1);
    assert!(super::button_lines(labels, 260.0) >= 2);
    assert_eq!(super::button_lines([], 260.0), 0);
    // A single button wider than the room still takes one line.
    assert_eq!(super::button_lines(["x".repeat(200).as_str()], 100.0), 1);
    // Laid out, the unfolded row is as high as it says.
    let renderer = renderer();
    let size = size_in(
        super::unfolded_view(&table, long_row, 300.0),
        &renderer,
        300.0,
    );
    assert!((size.height - narrow).abs() < 0.5, "{size:?} {narrow}");
}

/// The answer of a command, menu entry, shortcut or card button with `actions`.
fn command_answer(app: &mut App, actions: &Value) {
    let pane = Some(app.focused().id);
    let _ = app.update(crate::Message::Plugin(crate::plugin_app::Msg::Reply {
        plugin: "alarms".into(),
        load: app.plugins.generation,
        kind: crate::plugin_app::Kind::Command,
        pane,
        result: Ok(serde_json::to_vec(actions).unwrap()),
    }));
}

fn busy(app: &App) -> bool {
    app.plugins.find("alarms").is_some_and(|plugin| plugin.busy)
}

/// Review regression (P30 F1): a command's `open_panel` opened the sidebar with an `open` that
/// counted as the user's; its answer ran the command again, whose answer opened the sidebar
/// again, without end after one click.
#[test]
fn a_command_and_a_sidebar_never_call_each_other_without_the_user() {
    let refused = |app: &App, right: Right| {
        app.plugin_log()
            .iter()
            .filter(|entry| entry.right == right && entry.outcome == Outcome::Refused)
            .count()
    };
    let mut app = app_with(&MANIFEST.replace("api = 3", "api = 5"));
    let pane = app.focused().id;
    // The user runs the command once; its answer opens the sidebar.
    let _ = app.run_plugin_command("alarms", "sync");
    assert!(busy(&app));
    command_answer(
        &mut app,
        &json!({"actions": [{"open_panel": {"id": "list"}}]}),
    );
    assert!(!busy(&app));
    assert_eq!(open(&app).panel, "list");
    assert_eq!(sent(&app), [Event::Open]);
    // Its `open` answers with a command, a line for the editor and another sidebar: none of it
    // is the user's, so nothing runs. Its tree shows.
    let (palette, panel) = (refused(&app, Right::Palette), refused(&app, Right::Panel));
    let mut run = tree(2);
    run["actions"] = json!([{"command": {"id": "sync"}}, {"input": {"text": "uptime"}},
        {"open_panel": {"id": "filters"}}]);
    answer(&mut app, &run);
    assert!(!busy(&app), "no command ran");
    assert_eq!(refused(&app, Right::Palette), palette + 1);
    assert_eq!(refused(&app, Right::Panel), panel + 2);
    assert!(app.pane_by_id(pane).unwrap().editor.is_none());
    assert_eq!(open(&app).panel, "list");
    assert!(open(&app).tree.is_some());
    assert_eq!(calling(&app), None);
    // The same loop as the review's probe, five rounds: at most the one open the plugin caused.
    for _ in 0..5 {
        let _ = app.run_plugin_command("alarms", "sync");
        command_answer(
            &mut app,
            &json!({"actions": [{"open_panel": {"id": "list"}}]}),
        );
        // Shown already: brought up, not read again.
        assert_eq!(calling(&app), None);
    }
    let opens = sent(&app)
        .iter()
        .filter(|event| **event == Event::Open)
        .count();
    assert_eq!(opens, 1);
    // The sidebar the user opens (or reads again) keeps every right.
    let _ = app.update(panel_message(Msg::Reload));
    answer(&mut app, &json!({"actions": [{"command": {"id": "sync"}}]}));
    assert!(busy(&app), "the user's own open may run the command");
}

/// A view a plugin opens that shows already (here in a pane) is brought up where it is, never
/// read again for the plugin.
#[test]
fn a_view_open_elsewhere_is_brought_up_not_read_again() {
    let channel = |app: &App| {
        let channel = app.plugin_channels.get("alarms", "filters").unwrap();
        (channel.calling, channel.sent.len(), channel.queue.len())
    };
    let mut app = app_with(&MANIFEST.replace("api = 3", "api = 5"));
    let _ = app.open_plugin_view("alarms", "filters", false);
    let view = app.focused().id;
    let (call, sent, _) = channel(&app);
    let _ = app.update(panel_message(Msg::Answer {
        call: call.expect("the pane's open runs"),
        plugin: "alarms".into(),
        panel: "filters".into(),
        load: app.plugins.generation,
        result: Arc::new(Ok(serde_json::to_vec(&tree(1)).unwrap())),
    }));
    assert_eq!(sent, 1);
    // The keyboard goes back to the terminal; a command's answer names the pane's view.
    assert!(app.plugin_view_to_terminal());
    assert_ne!(app.focused().id, view);
    let _ = app.run_plugin_command("alarms", "sync");
    command_answer(
        &mut app,
        &json!({"actions": [{"open_panel": {"id": "filters"}}]}),
    );
    assert_eq!(app.focused().id, view, "the pane has the keyboard");
    assert!(app.w.plugin_panel.open.is_none(), "no sidebar for it");
    assert_eq!(channel(&app), (None, 1, 0), "not read again");
}

/// The answer of a timer with `actions`.
fn timer_answer(app: &mut App, actions: &Value) {
    let _ = app.update(crate::Message::Plugin(crate::plugin_app::Msg::Reply {
        plugin: "alarms".into(),
        load: app.plugins.generation,
        kind: crate::plugin_app::Kind::Timer,
        pane: None,
        result: Ok(serde_json::to_vec(actions).unwrap()),
    }));
}

/// API 5: a timer's `refresh_panel` reads an open sidebar again with a `refresh` the user did
/// not start; one waiting refresh is enough.
#[test]
fn a_timer_refreshes_an_open_sidebar_with_the_plugins_rights_only() {
    let refresh = json!({"actions": [{"refresh_panel": {"id": "list"}}]});
    let idle = |app: &App| {
        app.plugin_channels
            .get("alarms", "list")
            .is_none_or(|channel| channel.calling.is_none() && channel.queue.is_empty())
    };
    let mut app = app_with(&MANIFEST.replace("api = 3", "api = 5"));
    // Not open anywhere: nothing is asked.
    timer_answer(&mut app, &refresh);
    assert!(idle(&app));
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(2));
    timer_answer(&mut app, &refresh);
    assert_eq!(sent(&app).last(), Some(&Event::Refresh));
    assert!(calling(&app).is_some());
    assert_eq!(Event::Refresh.to_json(), json!({"event": "refresh"}));
    // More refreshes while it runs: one waits.
    timer_answer(&mut app, &refresh);
    timer_answer(&mut app, &refresh);
    assert_eq!(
        app.plugin_channels
            .get("alarms", "list")
            .unwrap()
            .queue
            .len(),
        1
    );
    // Its answer shows the view but acts for nobody: the command is refused.
    let refused = |app: &App| {
        app.plugin_log()
            .iter()
            .filter(|entry| entry.right == Right::Palette && entry.outcome == Outcome::Refused)
            .count()
    };
    let before = refused(&app);
    let mut run = tree(3);
    run["actions"] = json!([{"command": {"id": "sync"}}]);
    answer(&mut app, &run);
    assert!(!busy(&app));
    assert_eq!(refused(&app), before + 1);
    let rows = open(&app).tree.as_ref().unwrap().tables()[0].rows.len();
    assert_eq!(rows, 3, "the tree of the refresh shows");
    // The waiting refresh went out next.
    assert_eq!(sent(&app).last(), Some(&Event::Refresh));
    answer(&mut app, &tree(1));
    assert!(idle(&app));
    // A sidebar the manifest does not declare refuses the whole answer.
    timer_answer(
        &mut app,
        &json!({"actions": [{"refresh_panel": {"id": "list"}}, {"refresh_panel": {"id": "nope"}}]}),
    );
    assert!(idle(&app), "not even the declared one is read");
}

#[test]
fn api_4_answers_cannot_refresh_a_sidebar() {
    let mut app = app_with(MANIFEST_4);
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(2));
    let before = sent(&app).len();
    timer_answer(
        &mut app,
        &json!({"actions": [{"refresh_panel": {"id": "list"}}]}),
    );
    assert_eq!(sent(&app).len(), before);
    assert_eq!(calling(&app), None);
    // Parsed as before: no action of its API.
    let call = Call::Timer {
        name: "poll".into(),
    };
    assert!(api::parse_output(
        &call,
        br#"{"actions":[{"refresh_panel":{"id":"list"}}]}"#,
        "alarms",
        "Alarms",
        4
    )
    .is_err());
}
