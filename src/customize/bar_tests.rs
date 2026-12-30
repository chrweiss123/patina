// SPDX-License-Identifier: GPL-3.0-or-later
//! The bars on the real app: the clock items, the pane header that asks no room when nothing
//! is in it, and the plugins' header items in the same row. Temporary data folders only.

use patina_docks::{Bar, ItemRef};
use patina_ids::ModuleId;

use super::rig;
use crate::test_dir::TempDir;

fn app() -> crate::App {
    crate::test_env::app()
}

fn r(owner: &str, item: &str) -> ItemRef {
    ItemRef {
        owner: ModuleId(owner.to_owned()),
        item: item.to_owned(),
    }
}

/// Puts the item at the front of `bar`, as a drop in customise mode does.
fn put(app: &mut crate::App, bar: Bar, item: ItemRef) {
    let at = app.bars.stored.layout.resolve(&app.bars.active).layout;
    app.bars.stored.layout = at;
    let active = app.bars.active.clone();
    app.bars
        .stored
        .layout
        .insert(&active, bar, item, 0)
        .unwrap();
    app.bars_changed();
}

/// Takes the item out of `bar`.
fn take(app: &mut crate::App, bar: Bar, item: &ItemRef) {
    let at = app.bars.stored.layout.resolve(&app.bars.active).layout;
    app.bars.stored.layout = at;
    let pos = app
        .bars
        .stored
        .layout
        .bar(bar)
        .iter()
        .position(|r| r == item)
        .expect("it is in the bar");
    app.bars.stored.layout.remove(bar, pos).unwrap();
    app.bars_changed();
}

#[test]
fn the_clock_is_off_until_it_is_put_into_the_head_bar_or_the_status_bar() {
    let mut app = app();
    assert!(!app
        .top_entries(&app.w)
        .contains(&crate::titlebar::TopEntry::Clock));
    assert!(
        app.status_bar(&app.w).is_none(),
        "the status bar starts empty"
    );
    let text = app.clock_text();
    let b = text.as_bytes();
    assert!(
        b.len() == 5 && b[2] == b':' && b.iter().filter(|c| c.is_ascii_digit()).count() == 4,
        "HH:MM, not {text:?}"
    );
    put(&mut app, Bar::TopBar, r("core", "clock"));
    assert_eq!(app.top_entries(&app.w)[0], crate::titlebar::TopEntry::Clock);
    put(&mut app, Bar::StatusBar, r("core", "clock-status"));
    assert!(app.status_bar(&app.w).is_some());
    let _ = app.view();
    // Taken out again: gone, and the bar asks no room.
    take(&mut app, Bar::StatusBar, &r("core", "clock-status"));
    assert!(app.status_bar(&app.w).is_none());
}

#[test]
fn a_pane_header_with_every_item_taken_out_asks_for_no_row() {
    let mut app = app();
    app.focused_mut().area = iced::Size::new(800.0, 600.0);
    app.focused_mut().note = Some("the db host".to_owned());
    assert!(app.focused().has_strip(false), "the note is in the header");
    let with = app.focused().area.height;
    take(&mut app, Bar::PaneHeader, &r("core", "host-note"));
    assert!(!app.focused().has_strip(false), "no empty strip");
    assert_eq!(
        app.focused().area.height,
        with + crate::panename::strip_height(),
        "the terminal gets the room of the row"
    );
    // Put back: the row, and the terminal's room, come back.
    put(&mut app, Bar::PaneHeader, r("core", "host-note"));
    assert!(app.focused().has_strip(false));
    assert_eq!(app.focused().area.height, with);
    let _ = app.view();
}

#[test]
fn a_header_item_of_a_plugin_stands_in_the_row_of_the_core_items() {
    let data = TempDir::sub("patina");
    let mut app = app();
    rig::install_and_start(&mut app, &data, &rig::ALARMS);
    app.focused_mut().note = Some("the db host".to_owned());
    let win = &app.w;
    let pane = win.focused();
    // Its own items only (the core's are drawn by the strip), and in the strip they are one row.
    assert!(app
        .bar_row(patina_docks::Bar::PaneHeader, win, Some(pane), true)
        .is_some());
    assert!(pane.has_strip(false));
    let _ = app.view();
    // With no core item in the strip the plugin's items keep a row of their own.
    take(&mut app, Bar::PaneHeader, &r("core", "host-note"));
    assert!(!app.focused().has_strip(false));
    let _ = app.view();
}
