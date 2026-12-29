// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of plugin views in panes and tabs: shared trees, own UI state, one queue, the session.

use std::sync::Arc;
use std::time::Duration;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use serde_json::{json, Value};

use super::{Msg, Place};
use crate::plugin::ui::Event;
use crate::plugin::{fixtures, CallError, Caller, Right};
use crate::plugin_app::Plugins;
use crate::plugin_panel_app::{self, panel_message, Open};
use crate::session::PaneId;
use crate::session_state::{Layout, PaneSnap, ViewSnap};
use crate::test_env::key_press;
use crate::{App, Message};

/// A plugin of API 3 with two sidebars.
const MANIFEST: &str = "api = 3\nname = \"alarms\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Alarms.\"\nrights = [\"panel\"]\n\n[[panel]]\nid = \"list\"\ntitle = \"Alarms\"\ntitle_de = \"Alarme\"\n\n[[panel]]\nid = \"filters\"\ntitle = \"Filters\"\n";

/// Never answers by itself: the tests hand the answers in.
struct Silent;

impl Caller for Silent {
    fn call(&self, _: &str, _: Vec<u8>, _: Duration) -> Result<Vec<u8>, CallError> {
        Err(CallError::Busy)
    }
}

fn app() -> App {
    let mut app = crate::test_env::app();
    app.plugins = Plugins::with(vec![fixtures::installed_from(MANIFEST)], Arc::new(Silent));
    app
}

fn tree(rows: usize) -> Value {
    let rows: Vec<Value> = (0..rows)
        .map(|index| json!({"key": format!("r{index}"), "cells": [format!("db-{index}.example.com")]}))
        .collect();
    json!({"panel": [
        {"type": "button", "id": "reload", "label": "Reload"},
        {"type": "table", "id": "alarms", "search": true,
         "columns": [{"id": "host", "title": "Host"}], "rows": rows},
    ]})
}

/// The running call of view `list`.
fn calling(app: &App) -> Option<u64> {
    app.plugin_channels
        .get("alarms", "list")
        .and_then(|channel| channel.calling)
}

fn sent(app: &App) -> Vec<Event> {
    app.plugin_channels
        .get("alarms", "list")
        .map(|channel| channel.sent.clone())
        .unwrap_or_default()
}

fn queued(app: &App) -> usize {
    app.plugin_channels
        .get("alarms", "list")
        .map_or(0, |channel| channel.queue.len())
}

/// Answers the running call of view `list` with `answer`.
fn answer(app: &mut App, answer: &Value) {
    let call = calling(app).expect("a call runs");
    let _ = app.update(panel_message(plugin_panel_app::Msg::Answer {
        call,
        plugin: "alarms".into(),
        panel: "list".into(),
        load: app.plugins.generation,
        result: Arc::new(Ok(serde_json::to_vec(answer).unwrap())),
    }));
}

fn view_of(app: &App, id: PaneId) -> &Open {
    app.pane_by_id(id)
        .and_then(|pane| pane.plugin_view.as_deref())
        .expect("a plugin view")
}

fn sidebar(app: &App) -> &Open {
    app.w.plugin_panel.open.as_ref().expect("a sidebar")
}

fn pane_message(id: PaneId, message: plugin_panel_app::Msg) -> Message {
    Message::PluginView(Msg::Pane(id, message))
}

#[test]
fn open_as_pane_and_as_tab() {
    let mut app = app();
    let terminal = app.focused().id;
    let tabs = app.w.tabs.len();
    let _ = app.update(Message::PluginView(Msg::Open {
        plugin: "alarms".into(),
        panel: "list".into(),
        tab: false,
    }));
    // A pane beside the terminal, with the keyboard; it asks the plugin.
    assert_eq!(app.tab().panes.len(), 2);
    let pane = app.focused().id;
    assert!(app.focused().is_plugin_view() && pane != terminal);
    assert_eq!(app.focused().title, "Alarms · alarms");
    assert_eq!(sent(&app), [Event::Open]);
    assert!(!app.focused().status.is_running());
    // As a tab: a tab of its own; its `open` waits for the running call (one queue).
    let _ = app.update(Message::PluginView(Msg::Open {
        plugin: "alarms".into(),
        panel: "list".into(),
        tab: true,
    }));
    assert_eq!(app.w.tabs.len(), tabs + 1);
    assert!(app.focused().is_plugin_view());
    let tabbed = app.focused().id;
    assert_eq!((sent(&app).len(), queued(&app)), (1, 1));
    answer(&mut app, &tree(3));
    // Both show the tree; the waiting `open` went out.
    assert!(view_of(&app, tabbed).tree.is_some());
    let _ = app.update(Message::PluginView(Msg::Focus(pane)));
    assert!(view_of(&app, pane).tree.is_some());
    assert_eq!(sent(&app), [Event::Open, Event::Open]);
    let _ = app.view();
    // Without the right (or a declared view) nothing opens.
    let mut app = self::app();
    let _ = app.open_plugin_view("alarms", "nope", false);
    assert_eq!(app.tab().panes.len(), 1);
    for plugin in app.plugins.list.iter_mut() {
        plugin.installed.grants.rights.remove(&Right::Panel);
    }
    let _ = app.open_plugin_view("alarms", "list", true);
    assert_eq!(app.w.tabs.len(), tabs);
}

#[test]
fn every_instance_shows_the_tree_of_one_answer_and_keeps_its_own_state() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(5));
    // A further instance shows what the sidebar shows at once, and reads the view again.
    let _ = app.open_plugin_view("alarms", "list", false);
    let pane = app.focused().id;
    assert!(Arc::ptr_eq(
        view_of(&app, pane).tree.as_ref().unwrap(),
        sidebar(&app).tree.as_ref().unwrap()
    ));
    assert_eq!(sent(&app), [Event::Open, Event::Open]);
    answer(&mut app, &tree(7));
    // One answer, the same tree in both.
    let rows = |open: &Open| {
        open.tree
            .as_ref()
            .unwrap()
            .table("alarms")
            .unwrap()
            .rows
            .len()
    };
    assert_eq!((rows(sidebar(&app)), rows(view_of(&app, pane))), (7, 7));
    assert!(Arc::ptr_eq(
        view_of(&app, pane).tree.as_ref().unwrap(),
        sidebar(&app).tree.as_ref().unwrap()
    ));
    // Each keeps its own selection and filter.
    let _ = app.update(pane_message(
        pane,
        plugin_panel_app::Msg::Select("alarms".into(), "r2".into()),
    ));
    let _ = app.update(panel_message(plugin_panel_app::Msg::Filter(
        "alarms".into(),
        "db-1".into(),
    )));
    let state = |open: &Open| {
        let table = &open.tables["alarms"];
        (table.selected.clone(), table.filter.clone())
    };
    assert_eq!(
        state(view_of(&app, pane)),
        (Some("r2".into()), String::new())
    );
    assert_eq!(state(sidebar(&app)), (None, "db-1".into()));
    // The selection went to the plugin through the one queue (it waits for the running call
    // of nobody: the answer above ended it).
    assert_eq!(
        sent(&app).last(),
        Some(&Event::Select {
            table: "alarms".into(),
            row: "r2".into()
        })
    );
    // A new tree keeps both states.
    answer(&mut app, &tree(7));
    assert_eq!(state(view_of(&app, pane)).0, Some("r2".into()));
    assert_eq!(state(sidebar(&app)).1, "db-1");
    // Their widget ids differ, so scrolling one never moves the other.
    assert_ne!(view_of(&app, pane).scope, sidebar(&app).scope);
}

#[test]
fn calls_of_one_view_never_overlap_however_many_instances() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    let _ = app.open_plugin_view("alarms", "list", false);
    let first = app.focused().id;
    let _ = app.open_plugin_view("alarms", "list", true);
    // One call runs; the other instances' `open` waits once (a newer one replaces it).
    assert_eq!(sent(&app).len(), 1);
    assert_eq!(queued(&app), 1);
    let running = calling(&app);
    // Clicks of two instances wait in the same queue, in order.
    answer(&mut app, &tree(2));
    let _ = app.update(panel_message(plugin_panel_app::Msg::Click("reload".into())));
    let _ = app.update(pane_message(
        first,
        plugin_panel_app::Msg::Click("reload".into()),
    ));
    assert_ne!(calling(&app), running);
    assert_eq!(queued(&app), 2);
    // An answer of an older call is dropped, the running one stays.
    let now = calling(&app);
    let _ = app.update(panel_message(plugin_panel_app::Msg::Answer {
        call: running.unwrap(),
        plugin: "alarms".into(),
        panel: "list".into(),
        load: app.plugins.generation,
        result: Arc::new(Ok(b"{}".to_vec())),
    }));
    assert_eq!(calling(&app), now);
    answer(&mut app, &tree(2));
    answer(&mut app, &tree(2));
    answer(&mut app, &tree(2));
    assert_eq!(calling(&app), None);
    assert_eq!(sent(&app).len(), 4);
}

#[test]
fn keys_in_a_plugin_view_never_reach_a_session() {
    let mut app = app();
    let terminal = app.focused().id;
    let _ = app.open_plugin_view("alarms", "list", false);
    let pane = app.focused().id;
    answer(&mut app, &tree(3));
    let _ = app.pane_by_id(terminal).unwrap().session.take_sent();
    for (key, text) in [
        (Key::Character("x".into()), Some("x")),
        (Key::Named(Named::Enter), None),
        (Key::Named(Named::Backspace), None),
        (Key::Character("d".into()), Some("d")),
    ] {
        let _ = app.update(key_press(key, Modifiers::empty(), text));
    }
    let _ = app.update(key_press(
        Key::Character("d".into()),
        Modifiers::CTRL,
        Some("\u{4}"),
    ));
    for id in [pane, terminal] {
        assert!(app.pane_by_id(id).unwrap().session.take_sent().is_empty());
    }
    // Typed text went into the view's filter; the arrows choose rows of its table.
    assert_eq!(view_of(&app, pane).tables["alarms"].filter, "xd");
    let _ = app.update(pane_message(
        pane,
        plugin_panel_app::Msg::Filter("alarms".into(), String::new()),
    ));
    let _ = app.update(key_press(
        Key::Named(Named::ArrowDown),
        Modifiers::empty(),
        None,
    ));
    assert_eq!(
        view_of(&app, pane).tables["alarms"].selected.as_deref(),
        Some("r0")
    );
    // Nothing of a terminal opens on it: search, rename, input editor.
    let _ = app.open_search();
    let _ = app.open_rename();
    let _ = app.toggle_editor(pane);
    let focused = app.focused();
    assert!(focused.search.is_none() && focused.rename.is_none() && focused.editor.is_none());
    // An answer's line goes to the terminal focused last, never to the view.
    assert_eq!(app.plugin_view_terminal(pane), Some(terminal));
    assert!(app.plugin_view_to_terminal());
    assert_eq!(app.focused().id, terminal);
}

#[test]
fn a_broadcast_leaves_plugin_views_out() {
    let mut app = app();
    let terminal = app.focused().id;
    let _ = app.open_plugin_view("alarms", "list", false);
    let pane = app.focused().id;
    let _ = app.start_ring(&[terminal, pane], true);
    assert!(app.pane_by_id(terminal).unwrap().ring.is_some());
    assert!(app.pane_by_id(pane).unwrap().ring.is_none());
    // Its idle session never runs: no input of any kind is written to it.
    assert!(!app.pane_by_id(pane).unwrap().status.is_running());
}

#[test]
fn the_session_keeps_plugin_views_and_brings_them_back() {
    let mut app = app();
    let _ = app.open_plugin_view("alarms", "filters", false);
    let _ = app.open_plugin_view("alarms", "list", true);
    let snapshot = app.snapshot();
    fn views_of(layout: &Layout, out: &mut Vec<ViewSnap>) {
        match layout {
            Layout::Split { a, b, .. } => {
                views_of(a, out);
                views_of(b, out);
            }
            leaf => out.extend(leaf.pane().plugin_view),
        }
    }
    let mut views = Vec::new();
    for tab in &snapshot.tabs {
        views_of(&tab.layout, &mut views);
    }
    assert_eq!(
        views,
        [
            ViewSnap {
                plugin: "alarms".into(),
                panel: "filters".into()
            },
            ViewSnap {
                plugin: "alarms".into(),
                panel: "list".into()
            }
        ]
    );
    // Through the file format and back.
    let json = serde_json::to_string(&snapshot).unwrap();
    assert!(json.contains("\"plugin_view\":{\"plugin\":\"alarms\",\"panel\":\"list\"}"));
    let loaded: crate::session_state::Snapshot = serde_json::from_str(&json).unwrap();
    let mut restored = self::app();
    let before = restored.w.tabs.len();
    assert!(restored.append_snapshot(&loaded).is_some());
    let shown: Vec<(PaneId, String)> = restored
        .w
        .tabs
        .iter()
        .skip(before)
        .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
        .filter_map(|pane| Some((pane.id, pane.plugin_view.as_deref()?.panel.clone())))
        .collect();
    assert_eq!(shown.len(), 2);
    // Each reads its view again after the next message.
    let _ = restored.update(Message::PluginView(Msg::Focus(shown[0].0)));
    let opened = |app: &App, panel: &str| {
        app.plugin_channels
            .get("alarms", panel)
            .is_some_and(|channel| channel.sent == [Event::Open])
    };
    assert!(opened(&restored, "list") && opened(&restored, "filters"));
    let _ = restored.view();
}

#[test]
fn a_restored_view_of_a_missing_or_switched_off_plugin_says_so() {
    let mut app = app();
    let size = crate::grid_size_of(&app.focused().session);
    let view = ViewSnap {
        plugin: "gone".into(),
        panel: "list".into(),
    };
    let pane = app.plugin_view_restored(size, &view, None).unwrap();
    let id = pane.id;
    app.split_in(iced::widget::pane_grid::Axis::Vertical, pane);
    let _ = app.update(Message::PluginView(Msg::Focus(id)));
    // Nothing is called (no such plugin), nothing breaks.
    assert!(app
        .plugin_channels
        .get("gone", "list")
        .is_some_and(|channel| channel.calling.is_none() && channel.sent.is_empty()));
    let _ = app.view();
    // Switched off: its `open` is refused and the pane says why.
    for plugin in app.plugins.list.iter_mut() {
        plugin.installed.grants.rights.remove(&Right::Panel);
    }
    let view = ViewSnap {
        plugin: "alarms".into(),
        panel: "list".into(),
    };
    let pane = app.plugin_view_restored(size, &view, None).unwrap();
    let id = pane.id;
    app.split_in(iced::widget::pane_grid::Axis::Vertical, pane);
    let _ = app.update(Message::PluginView(Msg::Focus(id)));
    assert!(calling(&app).is_none() && sent(&app).is_empty());
    assert!(view_of(&app, id).error.is_some());
    let _ = app.view();
}

#[test]
fn the_session_reads_plugin_views_leniently() {
    // A value of the wrong shape counts as absent; names a manifest never allows are dropped.
    let json = r#"{"type": "pane", "cwd": "/tmp", "plugin_view": 5}"#;
    let layout: Layout = serde_json::from_str(json).unwrap();
    assert_eq!(layout.pane().plugin_view, None);
    let bad = PaneSnap {
        plugin_view: Some(ViewSnap {
            plugin: "../etc".into(),
            panel: "list".into(),
        }),
        ..PaneSnap::default()
    };
    assert_eq!(crate::session_state::clean_pane(bad).plugin_view, None);
    let good = PaneSnap {
        plugin_view: Some(ViewSnap {
            plugin: "alarms".into(),
            panel: "list".into(),
        }),
        ..PaneSnap::default()
    };
    assert!(crate::session_state::clean_pane(good.clone())
        .plugin_view
        .is_some());
    // A terminal pane writes no such key (older files stay byte for byte the same).
    let plain = serde_json::to_string(&Layout::from(PaneSnap::default())).unwrap();
    assert!(!plain.contains("plugin_view"));
    let with = serde_json::to_string(&Layout::from(good)).unwrap();
    assert!(with.contains("plugin_view"));
}

#[test]
fn a_pane_view_closes_and_a_sidebar_keeps_working_alone() {
    let mut app = app();
    let _ = app.open_plugin_view("alarms", "list", false);
    let pane = app.focused().id;
    answer(&mut app, &tree(2));
    let _ = app.update(Message::PluginView(Msg::Close(pane)));
    assert!(app.pane_by_id(pane).is_none());
    assert_eq!(app.tab().panes.len(), 1);
    // An answer for a view nobody shows any more is dropped (its queue too).
    let _ = app.open_plugin_view("alarms", "list", false);
    let pane = app.focused().id;
    let _ = app.update(pane_message(pane, plugin_panel_app::Msg::Reload));
    let _ = app.update(Message::PluginView(Msg::Close(pane)));
    answer(&mut app, &tree(2));
    assert_eq!((calling(&app), queued(&app)), (None, 0));
    // The sidebar alone works as before.
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(4));
    assert!(sidebar(&app).tree.is_some());
    assert_eq!(app.plugin_open(Place::Sidebar).unwrap().panel, "list");
}

/// The sidebar sample of the presentation mode test (every text holds `sample`) in a pane of
/// its own, the sidebar closed.
pub(crate) fn show_sample_in_pane(app: &mut App, sample: &str) {
    crate::plugin_panel_app::tests::show_sample(app, sample);
    let _ = app.open_plugin_view("alarms", "list", false);
    app.close_sidebar();
    assert!(app.focused().is_plugin_view());
}

fn layout_with(id: &str) -> crate::plugin::layout::Layout {
    use crate::plugin::layout::{Kind, Layout, Node};
    Layout {
        root: Node {
            id: Some(id.to_owned()),
            size: Default::default(),
            kind: Kind::Spacer,
        },
    }
}

#[test]
fn all_instances_hold_the_one_tree_and_updates_change_it_for_all() {
    use crate::plugin::layout::{Change, Kind, Node, Patch};
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    let _ = app.open_plugin_view("alarms", "list", false);
    let pane = app.focused().id;
    // A new layout tree (API 5): the channel and every instance hold the same one.
    let shared = app
        .plugin_view_change(
            "alarms",
            "list",
            None,
            Some(Change::Full(Box::new(layout_with("a")))),
        )
        .unwrap();
    let _ = app.plugin_view_share("alarms", "list", shared);
    let one = app
        .plugin_channels
        .get("alarms", "list")
        .and_then(|channel| channel.layout.clone())
        .unwrap();
    assert!(Arc::ptr_eq(sidebar(&app).layout.as_ref().unwrap(), &one));
    assert!(Arc::ptr_eq(
        view_of(&app, pane).layout.as_ref().unwrap(),
        &one
    ));
    // A further instance starts from that one tree.
    let _ = app.open_plugin_view("alarms", "list", true);
    let third = app.focused().id;
    assert!(Arc::ptr_eq(
        view_of(&app, third).layout.as_ref().unwrap(),
        &one
    ));
    let _ = app.view();
    // An update applies to the tree the plugin sent last, once, for all instances: an update
    // answering instance A (the pane) changes the tree of instance B (the sidebar) too.
    let replace = Patch::Replace(Node {
        id: Some("a".into()),
        size: Default::default(),
        kind: Kind::Separator,
    });
    let changed = app
        .plugin_view_change("alarms", "list", None, Some(Change::Update(vec![replace])))
        .unwrap();
    let _ = app.plugin_view_share("alarms", "list", changed);
    let kind = |open: &Open| open.layout.as_ref().unwrap().root.kind.clone();
    assert_eq!(kind(sidebar(&app)), Kind::Separator);
    assert_eq!(kind(view_of(&app, pane)), Kind::Separator);
    assert!(Arc::ptr_eq(
        sidebar(&app).layout.as_ref().unwrap(),
        view_of(&app, third).layout.as_ref().unwrap()
    ));
    // The tree the plugin sent before is left as it was (the update went to a copy).
    assert_eq!(one.root.kind, Kind::Spacer);
    // A full tree of elements replaces the layout tree in all instances.
    let tree = crate::plugin::ui::parse_answer(&serde_json::to_vec(&tree(2)).unwrap(), 3)
        .unwrap()
        .tree;
    let shared = app
        .plugin_view_change("alarms", "list", tree, None)
        .unwrap();
    let _ = app.plugin_view_share("alarms", "list", shared);
    for open in [sidebar(&app), view_of(&app, pane), view_of(&app, third)] {
        assert!(open.layout.is_none() && open.tree.is_some());
    }
    // An update without a layout tree is refused.
    assert!(app
        .plugin_view_change("alarms", "list", None, Some(Change::Update(Vec::new())))
        .is_err());
}

#[test]
fn a_refused_answer_shows_in_every_instance_and_keeps_the_tree() {
    let mut app = app();
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &tree(3));
    let _ = app.open_plugin_view("alarms", "list", false);
    let pane = app.focused().id;
    let before = sidebar(&app).tree.clone().unwrap();
    // The answer to the pane's `open` breaks the rules.
    answer(&mut app, &json!({"panel": [{"type": "nope"}]}));
    for open in [sidebar(&app), view_of(&app, pane)] {
        assert!(open.error.is_some());
        assert!(Arc::ptr_eq(open.tree.as_ref().unwrap(), &before));
    }
}

#[test]
fn an_api_5_update_answering_a_pane_changes_the_sidebar_too() {
    let mut app = crate::test_env::app();
    app.plugins = Plugins::with(
        vec![fixtures::installed_from(
            &MANIFEST.replace("api = 3", "api = 5"),
        )],
        Arc::new(Silent),
    );
    let _ = app.open_plugin_panel("alarms", "list");
    answer(
        &mut app,
        &json!({"layout": {"type": "column", "children": [
            {"type": "text", "id": "t", "text": "one"},
            {"type": "input", "id": "q", "value": ""}]}}),
    );
    let _ = app.open_plugin_view("alarms", "list", false);
    let pane = app.focused().id;
    assert!(view_of(&app, pane).layout.is_some());
    // Each instance names its widgets apart (one tree, its own fields and lists).
    assert_ne!(
        sidebar(&app).layout_state.scope,
        view_of(&app, pane).layout_state.scope
    );
    // The pane's `open` goes out; its answer is an update of the one tree.
    answer(
        &mut app,
        &json!({"update": [{"replace": {"type": "text", "id": "t", "text": "two"}}]}),
    );
    for open in [sidebar(&app), view_of(&app, pane)] {
        assert!(open.error.is_none(), "{:?}", open.error);
        let text = open
            .layout
            .as_ref()
            .unwrap()
            .find("t")
            .map(|node| node.kind.clone());
        assert!(
            matches!(&text, Some(crate::plugin::layout::Kind::Text(_))),
            "{text:?}"
        );
        assert!(format!("{text:?}").contains("two"), "{text:?}");
    }
    assert!(Arc::ptr_eq(
        sidebar(&app).layout.as_ref().unwrap(),
        view_of(&app, pane).layout.as_ref().unwrap()
    ));
    // An update that does not apply is refused whole, in every instance: its timers too.
    let _ = app.update(pane_message(pane, plugin_panel_app::Msg::Reload));
    answer(
        &mut app,
        &json!({"update": [{"replace": {"type": "text", "id": "gone", "text": "x"}}],
            "timers": [{"name": "poll", "every_secs": 30}]}),
    );
    for open in [sidebar(&app), view_of(&app, pane)] {
        assert!(open.error.is_some());
        assert!(format!("{:?}", open.layout.as_ref().unwrap().find("t")).contains("two"));
    }
    assert!(app.plugins.find("alarms").unwrap().timers.is_empty());
    // The same timers with an update that applies are taken.
    let _ = app.update(pane_message(pane, plugin_panel_app::Msg::Reload));
    answer(
        &mut app,
        &json!({"update": [{"replace": {"type": "text", "id": "t", "text": "three"}}],
            "timers": [{"name": "poll", "every_secs": 30}]}),
    );
    assert!(!app.plugins.find("alarms").unwrap().timers.is_empty());
    let _ = app.view();
}

#[test]
fn escape_in_a_view_pane_goes_back_to_the_terminal_used_last() {
    let mut app = app();
    let terminal = app.focused().id;
    let _ = app.open_plugin_view("alarms", "list", false);
    let view = app.focused().id;
    assert_ne!(view, terminal);
    let _ = app.pane_by_id(terminal).unwrap().session.take_sent();
    let _ = app.update(key_press(
        Key::Named(Named::Escape),
        Modifiers::empty(),
        None,
    ));
    assert_eq!(app.focused().id, terminal);
    // The Esc itself reached no session.
    assert!(app
        .pane_by_id(terminal)
        .unwrap()
        .session
        .take_sent()
        .is_empty());
    // A tab of plugin views only: the view keeps the keyboard.
    let _ = app.open_plugin_view("alarms", "list", true);
    let alone = app.focused().id;
    let _ = app.plugin_view_key(&Key::Named(Named::Escape), Modifiers::default(), None);
    assert_eq!(app.focused().id, alone);
}

#[test]
fn only_the_user_gives_a_view_pane_the_keyboard() {
    use crate::plugin_layout_view::LayoutMsg;
    let mut app = app();
    let terminal = app.focused().id;
    let _ = app.open_plugin_view("alarms", "list", false);
    let view = app.focused().id;
    answer(&mut app, &tree(3));
    let _ = app.update(Message::PluginView(Msg::Focus(terminal)));
    let _ = app.update(key_press(
        Key::Named(Named::Escape),
        Modifiers::empty(),
        None,
    ));
    assert_eq!(app.focused().id, terminal);
    // What iced or the plugin's pauses send by themselves leaves the keyboard where it is.
    for message in [
        plugin_panel_app::Msg::Layout(LayoutMsg::Scrolled("alarms".into(), 0, 400)),
        plugin_panel_app::Msg::Layout(LayoutMsg::Tick),
        plugin_panel_app::Msg::Scrolled("t".into(), 0, 400),
        plugin_panel_app::Msg::FilterDue("t".into(), 1),
        plugin_panel_app::Msg::FormDue(1),
    ] {
        let _ = app.update(pane_message(view, message));
        assert_eq!(app.focused().id, terminal);
    }
    // A click in the view gives it the keyboard.
    let _ = app.update(pane_message(view, plugin_panel_app::Msg::Click("x".into())));
    assert_eq!(app.focused().id, view);
}
