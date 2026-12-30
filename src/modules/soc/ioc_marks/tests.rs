// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the IOC marks: the marks of a row, the viewport through the cache and its bounds,
//! the setting, the context menu entries and their copies (also in presentation mode).

use super::*;
use crate::search::tests::{feed, term_with_history};
use crate::test_env::app;
use crate::view::ViewEvent;
use crate::{menu, App, Message};
use iced::Point;

fn chars(text: &str) -> Vec<char> {
    text.chars().collect()
}

fn kinds(text: &str) -> Vec<(usize, usize, Kind)> {
    row_marks(&chars(text))
        .iter()
        .map(|mark| (mark.first, mark.last, mark.kind))
        .collect()
}

#[test]
fn a_row_marks_what_the_ioc_search_takes() {
    assert_eq!(
        kinds("login from 192.0.2.7 to db-1.example.net, see https://intel.example.com/x"),
        [
            (11, 20, Kind::Ipv4),
            (24, 40, Kind::Domain),
            (46, 73, Kind::Url),
        ]
    );
    assert_eq!(
        kinds("mail ops@example.org sha256 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 [2001:db8::1]:22"),
        [
            (5, 20, Kind::Email),
            (28, 92, Kind::Sha256),
            (94, 105, Kind::Ipv6),
        ]
    );
    // File names, versions and times are not marked; defanged forms are left to the card.
    assert!(kinds("main.rs setup.py v1.2.3 12:30:45 evil[.]example[.]com").is_empty());
    assert!(marked(&row_marks(&chars("at 192.0.2.7")), 3));
    assert!(!marked(&row_marks(&chars("at 192.0.2.7")), 2));
    // Only the first columns of a very long row are scanned.
    let long = format!("{} 192.0.2.9", "x".repeat(MAX_ROW_CHARS));
    assert!(row_marks(&chars(&long)).is_empty());
}

#[test]
fn the_viewport_goes_through_the_cache_and_a_click_gets_the_value() {
    let mut term = term_with_history(4, 60, 100, "");
    feed(
        &mut term,
        "ok\r\nfrom 198.51.100.23 failed\r\n\u{4e2d}d41d8cd98f00b204e9800998ecf8427e",
    );
    let marker = Marker::default();
    let rows = marker.rows(&term);
    assert_eq!(rows.len(), 4);
    assert!(rows[0].is_empty());
    assert_eq!(rows[1][0].kind, Kind::Ipv4);
    // A wide character before the hash: two cells, the hash still a whole word.
    assert_eq!((rows[2][0].first, rows[2][0].kind), (2, Kind::Md5));
    assert_eq!(marker.cached(), 4);
    assert_eq!(
        marker.value_at(&term, 1, 8),
        Some((Kind::Ipv4, "198.51.100.23".to_owned()))
    );
    assert_eq!(marker.value_at(&term, 1, 2), None);
    assert_eq!(
        marker.value_at(&term, 2, 5),
        Some((Kind::Md5, "d41d8cd98f00b204e9800998ecf8427e".to_owned()))
    );
    assert_eq!(marker.value_at(&term, 99, 0), None);
    assert_eq!(marker.value_at(&term, -500, 0), None);
}

#[test]
fn scanning_is_bounded_per_drawing_and_the_cache_stays_bounded() {
    let rows = MAX_SCANS_PER_FRAME + 44;
    let mut term = term_with_history(rows, 40, 10, "");
    let text: Vec<String> = (0..rows)
        .map(|n| format!("row {n} host{n}.example.com"))
        .collect();
    feed(&mut term, &text.join("\r\n"));
    let marker = Marker::default();
    let first = marker.rows(&term);
    assert_eq!(marker.cached(), MAX_SCANS_PER_FRAME);
    assert!(first[..MAX_SCANS_PER_FRAME]
        .iter()
        .all(|row| row.len() == 1));
    assert!(first[MAX_SCANS_PER_FRAME..].iter().all(Vec::is_empty));
    // The next drawing scans the rest and takes the others from the cache.
    let second = marker.rows(&term);
    assert_eq!(marker.cached(), rows);
    assert!(second.iter().all(|row| row.len() == 1));

    let marker = Marker::default();
    let mut term = term_with_history(2, 30, 10_000, "");
    for n in 0..MAX_CACHED_ROWS + 10 {
        feed(&mut term, &format!("\r\nrow {n} 192.0.2.1"));
        marker.rows(&term);
        assert!(marker.cached() <= MAX_CACHED_ROWS);
    }
}

#[test]
fn the_setting_is_off_by_default_and_redraws_when_switched() {
    let mut app = app();
    assert!(!app.settings.terminal.mark_iocs, "off by default");
    assert!(app.ioc_marker(app.focused()).is_none());
    app.settings.terminal.mark_iocs = true;
    app.apply_ioc_marks();
    assert!(app.ioc_marker(app.focused()).is_some());
    assert_eq!(app.ioc_marks.applied, Some(true));
}

/// The focused pane shows `text` from its top left corner; the window position of its cell
/// (`row`, `col`).
fn show(app: &App, text: &str, row: usize, col: usize) -> Point {
    let pane = app.focused();
    crate::blocks::tests::feed_session(&pane.session, text);
    pane.origin.set(Some(Point::ORIGIN));
    let metrics = pane.metrics(app.metrics);
    Point::new(
        (col as f32 + 0.5) * metrics.width,
        (row as f32 + 0.5) * metrics.height,
    )
}

fn right_click(app: &mut App, position: Point) {
    let id = app.focused().id;
    let _ = app.update(Message::View(
        id,
        ViewEvent::ContextMenu {
            position,
            block: None,
        },
    ));
}

fn extras(app: &App) -> Vec<&'static str> {
    app.w
        .menu
        .as_ref()
        .map(|state| {
            menu::extras(state)
                .iter()
                .map(|extra| extra.label)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_right_click_on_a_marked_value_offers_its_copies() {
    let mut app = app();
    let at = show(&app, "beacon to c2.example.net:443\r\n", 0, 12);
    let id = app.focused().id;
    // Off: no entries.
    right_click(&mut app, at);
    assert!(!extras(&app).contains(&"Copy IOC"));
    assert!(app.w.ioc_mark_menu.is_none());

    app.settings.terminal.mark_iocs = true;
    right_click(&mut app, at);
    let labels = extras(&app);
    assert!(labels.contains(&"Copy IOC") && labels.contains(&"Copy IOC defanged"));
    // "Find IOCs" is one of the regular entries of the pane's menu.
    let state = app.w.menu.as_ref().expect("menu");
    assert!(menu::choices(state, &app.keymap).contains(&Some(menu::Message::FindIocs(id))));
    let _ = app.update(Message::Menu(menu::Message::CopyIocDefanged(id)));
    right_click(&mut app, at);
    let _ = app.update(Message::Menu(menu::Message::CopyIoc(id)));
    assert_eq!(
        app.present.copies.borrow().clone(),
        ["c2[.]example[.]net", "c2.example.net"]
    );
    // The kept value belongs to that menu only.
    let _ = app.update(Message::Menu(menu::Message::CopyIoc(id)));
    assert_eq!(app.present.copies.borrow().len(), 2);

    // Beside the value: no entries.
    let beside = show(&app, "", 0, 3);
    right_click(&mut app, beside);
    assert!(!extras(&app).contains(&"Copy IOC"));
}

#[test]
fn presentation_mode_masks_a_marked_value_before_it_is_defanged() {
    let mut app = app();
    app.settings.terminal.mark_iocs = true;
    app.settings.presentation.mask = crate::modules::case::evidence::redact::Category::ALL.to_vec();
    let at = show(&app, "db-prod-7.example.net 10.20.30.40\r\n", 0, 4);
    let id = app.focused().id;
    let _ = app.present_toggle();
    assert!(app.present_masker().is_some());
    right_click(&mut app, at);
    let _ = app.update(Message::Menu(menu::Message::CopyIocDefanged(id)));
    let at = show(&app, "", 0, 25);
    right_click(&mut app, at);
    let _ = app.update(Message::Menu(menu::Message::CopyIocDefanged(id)));
    let copies = app.present.copies.borrow().clone();
    assert_eq!(copies.len(), 2, "{copies:?}");
    for copy in &copies {
        let plain = iocs::refang(copy);
        for secret in ["db-prod-7", "10.20.30.40"] {
            assert!(!plain.contains(secret), "{secret} in {copy:?}");
        }
    }
}
