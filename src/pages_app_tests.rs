// SPDX-License-Identifier: GPL-3.0-or-later
//! The tabs of the app hold a layout page: what the operations leave is a valid page, the
//! session keeps it, and a hostile file is not used (and does not crash the start).

use patina_layout::Page;

use crate::keymap::Action;
use crate::panelayout::{Side, Zone};
use crate::session::PaneId;
use crate::test_dir::TempDir;
use crate::{menu, panedrag, session_state, App, Message};

fn app_with_panes(n: usize) -> App {
    let mut app = crate::test_env::app();
    for _ in 1..n {
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::SplitBeside)));
    }
    assert_eq!(app.tab().panes.len(), n);
    app
}

fn order(app: &App) -> Vec<PaneId> {
    app.tab().panes.order()
}

/// The page as the layout crate reads it back: valid in every rule it checks.
fn valid(app: &App) -> Page {
    let page = app.tab().panes.page().clone();
    Page::from_json(&page.to_json()).unwrap_or_else(|error| panic!("{error}: {}", page.to_json()))
}

fn drag_onto(app: &mut App, pane: PaneId, onto: PaneId, zone: Zone) {
    let _ = app.update(Message::PaneDragPress(pane));
    let _ = app.update(Message::PaneDragMove(iced::Point::new(100.0, 100.0)));
    let _ = app.update(Message::PaneDragMove(iced::Point::new(300.0, 100.0)));
    let _ = app.update(Message::PaneDrop(panedrag::Msg::Hover(onto, Some(zone))));
    let _ = app.update(Message::PaneDragRelease);
}

#[test]
fn zoom_swap_and_drag_keep_the_page_valid() {
    let mut app = app_with_panes(3);
    let [a, b, c] = order(&app)[..] else {
        panic!("three panes");
    };
    valid(&app);

    // Swap: the two trade places, the page stays valid and keeps its size.
    drag_onto(&mut app, a, c, Zone::Center);
    assert_eq!(order(&app), [c, b, a]);
    valid(&app);

    // Next to a pane: the dragged one leaves its place and sits beside the target.
    drag_onto(&mut app, c, a, Zone::Edge(Side::Bottom));
    assert_eq!(app.tab().panes.len(), 3);
    let page = valid(&app);
    assert_eq!(page.root.leaves().len(), 3);
    let mut found = order(&app);
    found.sort_unstable();
    let mut expected = vec![a, b, c];
    expected.sort_unstable();
    assert_eq!(found, expected, "no pane lost, none twice");

    // Zoom: the page names the zoomed pane; leaving it clears the name.
    let focused = app.focused().id;
    app.toggle_maximise();
    assert_eq!(app.tab().panes.maximized(), Some(focused));
    assert_eq!(valid(&app).zoom.map(|id| id.0), Some(focused));
    app.toggle_maximise();
    assert_eq!(valid(&app).zoom, None);

    // Closing a pane leaves a valid page whose focus is a pane that is there.
    let handle = app.locate(focused).unwrap().1;
    let _ = app.close_pane(handle);
    let page = valid(&app);
    assert_eq!(page.root.leaves().len(), 2);
    assert!(order(&app).contains(&app.focused().id));
}

#[test]
fn tabs_open_close_and_reorder_with_a_page_each() {
    let mut app = app_with_panes(2);
    app.new_tab();
    app.new_tab();
    assert_eq!(app.w.tabs.len(), 3);
    let ids: Vec<_> = app.w.tabs.iter().map(|tab| tab.id).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 3, "every tab has its own id");
    let _ = app.close_tab(1);
    assert_eq!(app.w.tabs.len(), 2);
    for tab in &app.w.tabs {
        Page::from_json(&tab.panes.page().to_json()).unwrap();
    }
}

#[test]
fn a_saved_page_comes_back_with_its_panes_and_focus() {
    let dir = TempDir::sub("pages-restore");
    let file = dir.0.join("session.json");
    let mut app = app_with_panes(3);
    let focus = order(&app)[1];
    app.set_focus(focus);
    let snapshot = app.snapshot();
    session_state::save(&file, &snapshot).unwrap();
    // The file holds the page of the layout crate, in its own JSON.
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"format\": 1"), "{text}");
    assert!(!text.contains("\"layout\""), "{text}");

    let (restored, _task) = App::with_state(Some(crate::test_env::shell()), Some(file), true);
    assert_eq!(restored.tab().panes.len(), 3);
    let leaves = session_state::leaf_handles(restored.tab().panes.layout());
    assert_eq!(restored.tab().focus(), leaves[1]);
}

/// Session files of a hostile or foreign hand: none is used, each starts one fresh tab.
#[test]
fn a_hostile_page_in_the_session_is_not_used() {
    let dir = TempDir::sub("pages-hostile");
    let file = dir.0.join("session.json");
    let good = {
        let app = app_with_panes(2);
        let snapshot = app.snapshot();
        serde_json::to_value(&snapshot).unwrap()
    };
    let page_of = |value: &serde_json::Value| value["tabs"][0]["page"].clone();
    let with_page = |page: serde_json::Value| {
        let mut value = good.clone();
        value["tabs"][0]["page"] = page;
        value
    };
    let mut cases = Vec::new();
    // Wrong format number, no format, a pane twice, a focus outside, not an object.
    let mut page = page_of(&good);
    page["format"] = 7.into();
    cases.push(with_page(page));
    let mut page = page_of(&good);
    page.as_object_mut().unwrap().remove("format");
    cases.push(with_page(page));
    let text = page_of(&good).to_string();
    let first = text.matches("\"id\":").count();
    assert!(first >= 3, "{text}");
    let twice = text.replacen("\"id\":2", "\"id\":1", 1);
    cases.push(with_page(serde_json::from_str(&twice).unwrap()));
    let mut page = page_of(&good);
    page["focus"] = 99_999.into();
    cases.push(with_page(page));
    cases.push(with_page(serde_json::json!([1, 2, 3])));
    cases.push(with_page(serde_json::json!("page")));
    // A split nested far beyond the limit.
    let mut deep = serde_json::json!({"id": 1, "kind": "terminal", "type": "leaf"});
    for _ in 0..200 {
        deep = serde_json::json!({"type": "split", "axis": "vertical",
            "parts": [{"weight": 1.0, "node": deep}]});
    }
    let mut page = page_of(&good);
    page["root"] = deep;
    cases.push(with_page(page));
    // An old file of 2.x: tabs with `layout` and `focus`, no page.
    let mut old = good.clone();
    old["tabs"][0].as_object_mut().unwrap().remove("page");
    old["tabs"][0]["focus"] = 0.into();
    old["tabs"][0]["layout"] = serde_json::json!({"type": "pane", "cwd": "/tmp"});
    cases.push(old);

    for case in cases {
        std::fs::write(&file, serde_json::to_vec(&case).unwrap()).unwrap();
        assert!(session_state::load(&file).is_none(), "{case}");
        let (app, _task) =
            App::with_state(Some(crate::test_env::shell()), Some(file.clone()), true);
        assert_eq!(app.w.tabs.len(), 1, "{case}");
        assert_eq!(app.tab().panes.len(), 1, "{case}");
    }
}

fn weights(app: &App) -> Vec<f32> {
    match app.tab().panes.layout() {
        patina_layout::Node::Split { parts, .. } => parts.iter().map(|p| p.weight).collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_dividers_of_the_shell_change_the_weights_and_build_the_view() {
    use crate::shell::ShellMsg;
    let mut app = app_with_panes(3);
    let before = weights(&app);
    let _ = app.update(Message::Shell(ShellMsg::Resize {
        path: vec![],
        index: 0,
        delta: 0.1,
    }));
    let after = weights(&app);
    assert!(after[0] > before[0] && after[1] < before[1], "{after:?}");
    let _ = app.view();
    // A double click gives every part the same share; a path that is no split does nothing.
    let _ = app.update(Message::Shell(ShellMsg::Equalize { path: vec![] }));
    let equal = weights(&app);
    assert!(
        equal.iter().all(|w| (w - equal[0]).abs() < 1e-5),
        "{equal:?}"
    );
    let _ = app.update(Message::Shell(ShellMsg::Equalize { path: vec![9] }));
    assert_eq!(weights(&app), equal);
    // Messages of widgets this build does not use yet change nothing.
    let _ = app.update(Message::Shell(ShellMsg::DragCancel));
    assert_eq!(weights(&app), equal);
    valid(&app);
}

#[test]
fn a_zoomed_pane_and_a_split_tab_both_draw() {
    let mut app = app_with_panes(3);
    let _ = app.view();
    app.toggle_maximise();
    let _ = app.view();
}

/// A session whose first tab holds a terminal and a pane of a kind this build does not draw.
fn session_with_a_foreign_pane(dir: &TempDir) -> std::path::PathBuf {
    let file = dir.0.join("session.json");
    let app = app_with_panes(2);
    let mut value = serde_json::to_value(app.snapshot()).unwrap();
    let leaves = &mut value["tabs"][0]["page"]["root"]["parts"];
    leaves[1]["node"]["kind"] = "plugin.demo.board".into();
    leaves[1]["node"]["state"] = serde_json::json!({"rows": 3, "title": "Board"});
    std::fs::write(&file, serde_json::to_vec(&value).unwrap()).unwrap();
    file
}

#[test]
fn a_pane_of_an_unknown_kind_is_a_placeholder_and_is_saved_as_it_was() {
    let dir = TempDir::sub("pages-foreign");
    let file = session_with_a_foreign_pane(&dir);
    let (mut app, _task) = App::with_state(Some(crate::test_env::shell()), Some(file), true);
    assert_eq!(app.tab().panes.len(), 2);
    let foreign: Vec<_> = app
        .tab()
        .panes
        .iter()
        .filter(|(_, pane)| pane.foreign.is_some())
        .map(|(id, _)| id)
        .collect();
    assert_eq!(foreign.len(), 1);
    // It draws, in both languages, and is no terminal: nothing is typed into it.
    let _ = app.view();
    crate::i18n::set_language(crate::i18n::Lang::De);
    let _ = app.view();
    crate::i18n::set_language(crate::i18n::Lang::En);
    assert!(app.tab().panes.get(foreign[0]).unwrap().is_content_only());
    // Saved again with the kind and the state it had.
    let snapshot = app.snapshot();
    let json = serde_json::to_value(&snapshot).unwrap();
    let node = &json["tabs"][0]["page"]["root"]["parts"][1]["node"];
    assert_eq!(node["kind"], "plugin.demo.board");
    assert_eq!(node["state"]["title"], "Board");
    // It can take the focus, be zoomed and be closed like any pane.
    let _ = app.update(Message::FocusPane(foreign[0]));
    assert_eq!(app.focused().id, foreign[0]);
    app.toggle_maximise();
    let _ = app.view();
    app.toggle_maximise();
    let handle = app.locate(foreign[0]).unwrap().1;
    let _ = app.close_pane(handle);
    assert_eq!(app.tab().panes.len(), 1);
    valid(&app);
}

#[test]
fn a_tab_of_only_unknown_panes_still_opens() {
    let dir = TempDir::sub("pages-foreign-only");
    let file = dir.0.join("session.json");
    let app = app_with_panes(1);
    let mut value = serde_json::to_value(app.snapshot()).unwrap();
    value["tabs"][0]["page"]["root"]["kind"] = "plugin.gone.board".into();
    std::fs::write(&file, serde_json::to_vec(&value).unwrap()).unwrap();
    let (app, _task) = App::with_state(Some(crate::test_env::shell()), Some(file), true);
    assert_eq!(app.tab().panes.len(), 1);
    assert!(app.focused().foreign.is_some());
    let _ = app.view();
}

#[test]
fn a_kind_that_is_no_id_refuses_the_file() {
    let dir = TempDir::sub("pages-bad-kind");
    let file = dir.0.join("session.json");
    let app = app_with_panes(2);
    for kind in ["", "Bad Kind", "a..b", "../etc"] {
        let mut value = serde_json::to_value(app.snapshot()).unwrap();
        value["tabs"][0]["page"]["root"]["parts"][1]["node"]["kind"] = kind.into();
        std::fs::write(&file, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(session_state::load(&file).is_none(), "{kind:?}");
    }
}
