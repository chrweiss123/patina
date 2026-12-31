// SPDX-License-Identifier: GPL-3.0-or-later
//! The docks of customise mode on the real app: where a view stands, the tabs of a dock, the
//! width handle, a plugin view as a pane or a tab, and what is stored. Temporary data folders
//! only; no network, no keyring.

use super::rig;
use super::*;
use crate::bars_store::{self, Place, Side};
use crate::sidebar::{self, Panel};
use crate::test_dir::TempDir;

fn app() -> crate::App {
    crate::test_env::app()
}

/// An app with the alarm demo plugin running.
fn with_plugin() -> (crate::App, TempDir) {
    let data = TempDir::sub("patina");
    let mut app = app();
    rig::install_and_start(&mut app, &data, &rig::ALARMS);
    (app, data)
}

fn place(app: &mut crate::App, view: &str, place: Place) {
    let _ = app.update(crate::Message::Customize(Msg::Place(
        view.to_owned(),
        place,
    )));
}

#[test]
fn a_built_in_panel_stands_where_the_user_put_it() {
    let mut app = app();
    let _ = app.run_user_command("ui.customize");
    let _ = app.toggle_sidebar(Panel::Hosts);
    assert_eq!(app.sidebar_side(&app.w), Side::Right, "as it always was");
    place(&mut app, "hosts.cockpit", Place::Left);
    assert_eq!(app.sidebar_side(&app.w), Side::Left);
    assert_eq!(app.bars.place_of("hosts.cockpit"), Some(Place::Left));
    // A panel is a sidebar: not a pane, not a tab. The place stays.
    place(&mut app, "hosts.cockpit", Place::Pane);
    place(&mut app, "hosts.cockpit", Place::Tab);
    assert_eq!(app.bars.place_of("hosts.cockpit"), Some(Place::Left));
    let _ = app.view();
}

/// The pixel at `(x, y)` of the window `app` draws at 1440 x 900.
fn pixel(app: &crate::App, x: usize, y: usize) -> [u8; 4] {
    let size = iced::Size::new(1440.0, 900.0);
    let pixels = crate::shots::raster(app, size);
    let at = (y * 1440 + x) * 4;
    [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
}

#[test]
fn a_built_in_panel_put_at_the_left_is_drawn_at_the_left() {
    let mut app = app();
    app.w.window_width = 1440.0;
    app.w.window_height = 900.0;
    let _ = app.toggle_sidebar(Panel::Remote);
    // The panel at the right (as it always was): empty room of the dock, the terminal at the left.
    let (dock, terminal) = (pixel(&app, 1250, 450), pixel(&app, 150, 450));
    assert_ne!(dock, terminal, "the dock and the terminal differ");
    let _ = app.run_user_command("ui.customize");
    place(&mut app, "remote.panel", Place::Left);
    let _ = app.update(crate::Message::Customize(Msg::Done));
    assert_eq!(app.sidebar_side(&app.w), Side::Left);
    assert_eq!(pixel(&app, 150, 450), dock, "the dock is at the left");
    assert_eq!(
        pixel(&app, 1250, 450),
        terminal,
        "the terminal at the right"
    );
}

#[test]
fn the_handle_sets_the_width_and_it_is_stored_within_the_limits() {
    let mut app = app();
    let _ = app.toggle_sidebar(Panel::Hosts);
    app.w.window_width = 3000.0;
    let start = app.sidebar_width(&app.w);
    assert_eq!(start, sidebar::WIDTH);
    // The right dock grows to the left.
    let drag = |app: &mut crate::App, delta: i32| {
        let _ = app.update(crate::Message::Sidebar(sidebar::Msg::Resize(
            Side::Right,
            delta,
        )));
    };
    drag(&mut app, -100);
    assert_eq!(app.sidebar_width(&app.w), start + 100.0);
    drag(&mut app, -100_000);
    assert_eq!(app.sidebar_width(&app.w), bars_store::MAX_WIDTH as f32);
    drag(&mut app, 100_000);
    assert_eq!(app.sidebar_width(&app.w), bars_store::MIN_WIDTH as f32);
    // Let go: it is in the file now; a double click gives the usual width back.
    drag(&mut app, -160);
    let _ = app.update(crate::Message::Sidebar(sidebar::Msg::Resized));
    assert_eq!(app.bars.stored.width[Side::Right.index()], Some(400));
    let text = bars_store::serialize(&app.bars.stored);
    assert!(
        text.contains("[dock_width]") && text.contains("right = 400"),
        "{text}"
    );
    let _ = app.update(crate::Message::Sidebar(sidebar::Msg::ResetWidth(
        Side::Right,
    )));
    assert_eq!(app.bars.stored.width, [None, None]);
    assert_eq!(app.sidebar_width(&app.w), start);
    let _ = app.view();
}

#[test]
fn two_views_in_one_dock_get_tabs_and_a_click_on_a_tab_shows_that_view() {
    let mut app = app();
    let _ = app.run_user_command("ui.customize");
    let _ = app.toggle_sidebar(Panel::Hosts);
    let views: Vec<String> = app
        .dock_views(Side::Right)
        .into_iter()
        .map(|v| v.id)
        .collect();
    assert!(views.len() >= 3, "{views:?}");
    assert!(app.dock_tabs(&app.w).is_some());
    // The left dock holds the files only; the views past the first two move there.
    assert_eq!(app.dock_views(Side::Left).len(), 1);
    for v in views.iter().skip(2) {
        place(&mut app, v, Place::Left);
    }
    assert_eq!(app.dock_views(Side::Left).len(), views.len() - 1);
    assert_eq!(app.dock_views(Side::Right).len(), 2);
    // A click on the tab of the other view of the dock shows that view and only it.
    let other = views
        .iter()
        .find(|v| docks::builtin_view(v).is_some_and(|b| !app.w.sidebar.shows(b.panel)))
        .expect("another view")
        .clone();
    let panel = docks::builtin_view(&other).unwrap().panel;
    let _ = app.update(crate::Message::Sidebar(sidebar::Msg::Show(other.clone())));
    assert!(app.w.sidebar.shows(panel));
    // A tab of the other dock opens beside it: both docks are open then.
    let away = views[2].clone();
    let _ = app.update(crate::Message::Sidebar(sidebar::Msg::Show(away.clone())));
    assert!(app.w.sidebar.shows(panel));
    assert!(app
        .w
        .sidebar
        .shows(docks::builtin_view(&away).unwrap().panel));
    let _ = app.view();
}

#[test]
fn a_plugin_view_can_stand_left_or_right_and_is_a_tab_of_the_dock() {
    let (mut app, _data) = with_plugin();
    let global = "plugin.alarms.alarms";
    let _ = app.run_user_command("ui.customize");
    assert_eq!(
        app.dock_views(Side::Right)
            .iter()
            .map(|v| v.id.as_str())
            .filter(|id| *id == global)
            .count(),
        1,
        "it asks for the right dock"
    );
    place(&mut app, global, Place::Left);
    assert!(app.dock_views(Side::Left).iter().any(|v| v.id == global));
    assert!(!app.dock_views(Side::Right).iter().any(|v| v.id == global));
    // Opened, it stands at the left.
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    assert!(app.w.sidebar.shows(Panel::Plugin));
    assert_eq!(app.sidebar_side(&app.w), Side::Left);
    rig::fetch_trees(&mut app);
    let _ = app.view();
}

#[test]
fn a_plugin_view_made_a_pane_or_a_tab_opens_as_that_and_not_in_the_sidebar() {
    let (mut app, _data) = with_plugin();
    let global = "plugin.alarms.alarms";
    let _ = app.run_user_command("ui.customize");
    let panes = |app: &crate::App| {
        app.w
            .tabs
            .iter()
            .flat_map(|t| t.panes.iter())
            .filter(|(_, p)| p.plugin_view.as_ref().is_some_and(|o| o.view))
            .count()
    };
    assert_eq!(panes(&app), 0);
    place(&mut app, global, Place::Pane);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    assert_eq!(panes(&app), 1, "a leaf of the layout tree");
    assert!(
        !app.w.sidebar.shows(Panel::Plugin),
        "the sidebar stays shut"
    );
    let tabs = app.w.tabs.len();
    place(&mut app, global, Place::Tab);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    // The pane exists already: it is shown, no second one opens.
    assert_eq!(panes(&app), 1);
    assert_eq!(app.w.tabs.len(), tabs, "no tab of its own");
    // It draws the plugin's tree like the sidebar does, with no head of its own in the strip.
    rig::fetch_trees(&mut app);
    let _ = app.view();
    // It is not in a dock any more.
    assert!(!app.dock_views(Side::Right).iter().any(|v| v.id == global));
    assert!(!app.dock_views(Side::Left).iter().any(|v| v.id == global));
}

#[test]
fn a_left_and_a_right_dock_stand_open_at_once_and_each_closes_alone() {
    let mut app = app();
    app.w.window_width = 1440.0;
    app.w.window_height = 900.0;
    // The files stand at the left as the mockups show, everything else at the right.
    let _ = app.toggle_sidebar(Panel::Files);
    let _ = app.toggle_sidebar(Panel::Hosts);
    assert!(app.w.sidebar.shows(Panel::Files) && app.w.sidebar.shows(Panel::Hosts));
    assert_eq!(app.dock_panel(&app.w, Side::Left), Some(Panel::Files));
    assert_eq!(app.dock_panel(&app.w, Side::Right), Some(Panel::Hosts));
    assert_eq!(
        app.w.sidebar.open,
        Some(Panel::Hosts),
        "the last one is active"
    );
    let _ = app.view();
    // Another panel of the right dock takes its place; the left one stays.
    let _ = app.toggle_sidebar(Panel::Runbooks);
    assert!(app.w.sidebar.shows(Panel::Files) && app.w.sidebar.shows(Panel::Runbooks));
    assert!(!app.w.sidebar.shows(Panel::Hosts));
    // A click into the other frame hands it the keyboard.
    let _ = app.update(crate::Message::Sidebar(sidebar::Msg::FocusPanel(
        Panel::Files,
    )));
    assert_eq!(app.w.sidebar.open, Some(Panel::Files));
    assert!(app.w.sidebar.focused);
    assert!(
        app.w.sidebar.shows(Panel::Runbooks),
        "still open at the right"
    );
    // The close button of one frame closes that dock only.
    let _ = app.update(crate::Message::Sidebar(sidebar::Msg::ClosePanel(
        Panel::Files,
    )));
    assert!(!app.w.sidebar.shows(Panel::Files) && app.w.sidebar.shows(Panel::Runbooks));
    assert_eq!(app.w.sidebar.open, Some(Panel::Runbooks));
    // A second press of its shortcut closes the last one.
    let _ = app.toggle_sidebar(Panel::Runbooks);
    assert!(app.w.sidebar.open.is_none() && app.w.sidebar.back.is_none());
}

#[test]
fn both_docks_are_drawn_and_a_move_to_one_edge_keeps_a_single_panel_there() {
    let mut app = app();
    app.w.window_width = 1440.0;
    app.w.window_height = 900.0;
    let _ = app.toggle_sidebar(Panel::Files);
    let _ = app.toggle_sidebar(Panel::Hosts);
    // The room of the panes: each dock keeps to two fifths of the window.
    let both = app.dock_width(&app.w, Side::Left);
    assert!(both <= 1440.0 * 0.4);
    let (left, middle, right) = (
        pixel(&app, 150, 450),
        pixel(&app, 720, 450),
        pixel(&app, 1300, 450),
    );
    assert_ne!(left, middle, "a dock at the left");
    assert_ne!(right, middle, "a dock at the right");
    // The user moves the hosts to the left: only one panel can stand there.
    let _ = app.run_user_command("ui.customize");
    place(&mut app, "hosts.cockpit", Place::Left);
    assert!(app.w.sidebar.shows(Panel::Hosts));
    assert!(
        !app.w.sidebar.shows(Panel::Files),
        "the other left panel went"
    );
    let _ = app.view();
}

#[test]
fn a_plugin_view_and_a_built_in_panel_share_the_window_in_two_docks() {
    let (mut app, _data) = with_plugin();
    let _ = app.toggle_sidebar(Panel::Files);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    assert!(app.w.sidebar.shows(Panel::Files) && app.w.sidebar.shows(Panel::Plugin));
    assert_eq!(app.dock_panel(&app.w, Side::Right), Some(Panel::Plugin));
    rig::fetch_trees(&mut app);
    let _ = app.view();
    // Closing the plugin view leaves the files.
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    assert!(app.w.sidebar.shows(Panel::Files) && !app.w.sidebar.shows(Panel::Plugin));
}

#[test]
fn a_view_made_a_pane_or_a_tab_is_shown_again_instead_of_opened_again() {
    let (mut app, _data) = with_plugin();
    let global = "plugin.alarms.alarms";
    let _ = app.run_user_command("ui.customize");
    let panes = |app: &crate::App| {
        app.w
            .tabs
            .iter()
            .flat_map(|t| t.panes.iter())
            .filter(|(_, p)| p.plugin_view.as_ref().is_some_and(|o| o.view))
            .count()
    };
    place(&mut app, global, Place::Pane);
    for _ in 0..3 {
        let _ = app.toggle_plugin_panel("alarms", "alarms");
    }
    assert_eq!(panes(&app), 1, "one pane after three toggles");
    // It lives in the first tab; another tab is in front when the toggle comes: that tab is shown.
    let first = app.w.active;
    let _ = app.run_action(crate::keymap::Action::NewTab);
    assert_ne!(app.w.active, first);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    assert_eq!(panes(&app), 1);
    assert_eq!(app.w.active, first, "the tab of the pane is shown");
    // As a tab of its own (in a window without the pane): one tab, however often it is toggled.
    let (mut app, _data) = with_plugin();
    let _ = app.run_user_command("ui.customize");
    let tabs = app.w.tabs.len();
    place(&mut app, global, Place::Tab);
    for _ in 0..2 {
        let _ = app.toggle_plugin_panel("alarms", "alarms");
    }
    assert_eq!(app.w.tabs.len(), tabs + 1);
    assert_eq!(panes(&app), 1);
}

#[test]
fn switching_the_tab_by_a_shortcut_takes_the_keyboard_out_of_a_dock() {
    let mut app = app();
    let _ = app.run_action(crate::keymap::Action::NewTab);
    let _ = app.toggle_sidebar(Panel::Files);
    assert!(app.w.sidebar.focused, "the dock has the keyboard");
    let _ = app.run_action(crate::keymap::Action::NextTab);
    assert!(!app.w.sidebar.focused, "the keyboard went with the tab");
    assert!(app.w.sidebar.shows(Panel::Files), "the dock stays open");
    let _ = app.update(crate::Message::Sidebar(sidebar::Msg::FocusPanel(
        Panel::Files,
    )));
    assert!(app.w.sidebar.focused);
    let _ = app.run_action(crate::keymap::Action::PrevTab);
    assert!(!app.w.sidebar.focused);
}
