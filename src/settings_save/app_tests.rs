// SPDX-License-Identifier: GPL-3.0-or-later
//! The save rules in the running application: what is written when, and what asks first.

use super::*;
use crate::settings_app::items;
use crate::settings_ui::{Message as Msg, State};
use crate::test_dir::TempDir;
use crate::test_env::{app_with_config, key_press};
use crate::{titlebar, App, Message as AppMessage};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

/// An immediate page's item and a confirm page's item (both plain bools).
const IMMEDIATE: &str = "general.animations";
const CONFIRM: &str = "search.enabled";

fn file(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("patina").join("config.toml")
}

fn on_disk(dir: &TempDir) -> Settings {
    config::load_from(&file(dir)).settings
}

fn opened() -> (TempDir, App) {
    let dir = TempDir::new();
    let mut app = app_with_config(&dir);
    let _ = app.update(AppMessage::Title(titlebar::Event::OpenSettings));
    (dir, app)
}

fn send(app: &mut App, message: Msg) {
    let _ = app.update(AppMessage::Settings(message));
}

fn toggle(app: &mut App, key: &'static str, to: bool) {
    send(app, Msg::Item(items::Msg::Set(key, Value::Bool(to))));
}

fn dialog(app: &App) -> &State {
    app.settings_dialog.as_ref().expect("the dialog is open")
}

fn press(app: &mut App, named: Named) {
    let _ = app.update(key_press(Key::Named(named), Modifiers::empty(), None));
}

fn animations(settings: &Settings) -> bool {
    settings.general.animations
}

fn search_enabled(settings: &Settings) -> bool {
    settings.search.enabled
}

#[test]
fn a_normal_page_applies_at_once_says_so_and_undo_takes_it_back() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::General));
    assert_eq!(dialog(&app).category.mode(), PageMode::Immediate);
    let before = animations(&app.settings);
    toggle(&mut app, IMMEDIATE, !before);
    assert_eq!(animations(&app.settings), !before, "applied at once");
    assert_eq!(animations(&on_disk(&dir)), !before, "and written");
    let toast = dialog(&app).toast.clone().expect("the toast");
    assert!(toast.text.contains("Animations"), "{}", toast.text);
    assert!(dialog(&app).pending.is_empty());
    // Leaving a normal page never asks.
    send(&mut app, Msg::Select(Category::Terminal));
    assert!(!dialog(&app).is_leaving());
    assert_eq!(dialog(&app).category, Category::Terminal);

    send(&mut app, Msg::Select(Category::General));
    toggle(&mut app, IMMEDIATE, before);
    toggle(&mut app, IMMEDIATE, !before);
    send(&mut app, Msg::Undo);
    assert_eq!(animations(&app.settings), before, "undo restores");
    assert_eq!(animations(&on_disk(&dir)), before, "and writes");
    assert!(dialog(&app).toast.is_none());
}

#[test]
fn a_changed_field_goes_back_to_its_default_and_the_toast_names_it() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::General));
    let default = animations(&Settings::default());
    toggle(&mut app, IMMEDIATE, !default);
    assert_eq!(animations(&on_disk(&dir)), !default);
    send(&mut app, Msg::Item(items::Msg::ResetGroup(vec![IMMEDIATE])));
    assert_eq!(animations(&app.settings), default);
    assert_eq!(animations(&on_disk(&dir)), default);
    assert!(dialog(&app).toast.is_some());
}

#[test]
fn a_toast_goes_away_with_time_or_the_close_button() {
    let (_dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::General));
    let on = animations(&app.settings);
    toggle(&mut app, IMMEDIATE, !on);
    assert!(dialog(&app).toast.is_some());
    send(&mut app, Msg::DismissToast);
    assert!(dialog(&app).toast.is_none());
    let on = animations(&app.settings);
    toggle(&mut app, IMMEDIATE, !on);
    let later = Instant::now() + TOAST_FOR + Duration::from_secs(1);
    send(&mut app, Msg::Tick(later));
    assert!(dialog(&app).toast.is_none());
}

#[test]
fn a_sensitive_page_writes_nothing_before_apply() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Ai));
    assert_eq!(dialog(&app).category, Category::Ai);
    assert_eq!(dialog(&app).category.mode(), PageMode::Confirm);
    let before = search_enabled(&app.settings);
    toggle(&mut app, CONFIRM, !before);
    assert!(!dialog(&app).pending.is_empty());
    assert_eq!(search_enabled(&app.settings), before, "not applied");
    assert_eq!(search_enabled(&on_disk(&dir)), before, "not written");
    assert!(dialog(&app).toast.is_none(), "the bar speaks, not a toast");
    assert!(dialog(&app)
        .pending
        .keyed()
        .iter()
        .any(|(_, k)| k == CONFIRM));

    send(&mut app, Msg::ApplyPending);
    assert!(dialog(&app).pending.is_empty());
    assert_eq!(search_enabled(&app.settings), !before, "applied");
    assert_eq!(search_enabled(&on_disk(&dir)), !before, "and written");
}

#[test]
fn discard_drops_the_pending_changes_without_a_trace() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Ai));
    let before = app.settings.clone();
    toggle(&mut app, CONFIRM, !search_enabled(&before));
    assert!(!dialog(&app).pending.is_empty());
    send(&mut app, Msg::DiscardPending);
    assert!(dialog(&app).pending.is_empty());
    assert_eq!(app.settings, before);
    assert_eq!(search_enabled(&on_disk(&dir)), search_enabled(&before));
}

#[test]
fn a_change_back_to_the_old_value_leaves_nothing_pending() {
    let (_dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Ai));
    let before = search_enabled(&app.settings);
    toggle(&mut app, CONFIRM, !before);
    toggle(&mut app, CONFIRM, before);
    assert!(dialog(&app).pending.is_empty());
}

#[test]
fn changing_the_page_with_pending_changes_asks_first() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Ai));
    let before = search_enabled(&app.settings);
    toggle(&mut app, CONFIRM, !before);
    send(&mut app, Msg::Select(Category::Terminal));
    assert!(dialog(&app).is_leaving());
    assert_eq!(dialog(&app).category, Category::Ai, "still here");
    // Cancel: stays, the changes wait.
    send(&mut app, Msg::Leave(Choice::Cancel));
    assert!(!dialog(&app).is_leaving());
    assert_eq!(dialog(&app).category, Category::Ai);
    assert!(!dialog(&app).pending.is_empty());
    // Discard: goes on without the changes.
    send(&mut app, Msg::Select(Category::Terminal));
    send(&mut app, Msg::Leave(Choice::Discard));
    assert_eq!(dialog(&app).category, Category::Terminal);
    assert!(dialog(&app).pending.is_empty());
    assert_eq!(search_enabled(&on_disk(&dir)), before);
    // Apply: goes on with the changes written.
    send(&mut app, Msg::Select(Category::Ai));
    toggle(&mut app, CONFIRM, !before);
    send(&mut app, Msg::Select(Category::Terminal));
    send(&mut app, Msg::Leave(Choice::Apply));
    assert_eq!(dialog(&app).category, Category::Terminal);
    assert_eq!(search_enabled(&app.settings), !before);
    assert_eq!(search_enabled(&on_disk(&dir)), !before);
}

#[test]
fn closing_with_pending_changes_asks_and_each_answer_does_what_it_says() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Ai));
    let before = search_enabled(&app.settings);
    toggle(&mut app, CONFIRM, !before);

    send(&mut app, Msg::Close);
    assert!(dialog(&app).is_leaving());
    send(&mut app, Msg::Leave(Choice::Cancel));
    assert!(app.settings_dialog.is_some() && !dialog(&app).pending.is_empty());

    send(&mut app, Msg::Close);
    send(&mut app, Msg::Leave(Choice::Discard));
    assert!(app.settings_dialog.is_none());
    assert_eq!(search_enabled(&on_disk(&dir)), before);

    let _ = app.update(AppMessage::Title(titlebar::Event::OpenSettings));
    send(&mut app, Msg::Select(Category::Ai));
    toggle(&mut app, CONFIRM, !before);
    send(&mut app, Msg::Close);
    send(&mut app, Msg::Leave(Choice::Apply));
    assert!(app.settings_dialog.is_none());
    assert_eq!(search_enabled(&on_disk(&dir)), !before);
}

#[test]
fn escape_cancels_the_question_and_closes_the_dialog_otherwise() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Ai));
    let before = search_enabled(&app.settings);
    toggle(&mut app, CONFIRM, !before);
    // The first Escape asks, the second answers "Cancel": the dialog stays with its changes.
    press(&mut app, Named::Escape);
    assert!(dialog(&app).is_leaving());
    press(&mut app, Named::Escape);
    assert!(!dialog(&app).is_leaving());
    assert!(!dialog(&app).pending.is_empty());
    assert_eq!(search_enabled(&on_disk(&dir)), before);
    // Without pending changes Escape just closes.
    send(&mut app, Msg::DiscardPending);
    press(&mut app, Named::Escape);
    assert!(app.settings_dialog.is_none());
}

#[test]
fn enter_applies_only_when_the_button_has_the_focus() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Ai));
    let before = search_enabled(&app.settings);
    toggle(&mut app, CONFIRM, !before);
    press(&mut app, Named::Escape);
    assert!(dialog(&app).is_leaving());
    press(&mut app, Named::Enter);
    assert!(dialog(&app).is_leaving(), "no button had the focus");
    assert_eq!(search_enabled(&on_disk(&dir)), before);
    // Tab x3 reaches "Apply" (Cancel, Discard, Apply).
    for _ in 0..3 {
        press(&mut app, Named::Tab);
    }
    press(&mut app, Named::Enter);
    assert!(app.settings_dialog.is_none());
    assert_eq!(search_enabled(&on_disk(&dir)), !before);
}

#[test]
fn closing_the_window_with_pending_changes_asks_before_patina_ends() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Ai));
    let before = search_enabled(&app.settings);
    toggle(&mut app, CONFIRM, !before);
    let _ = app.request_close_window();
    assert!(dialog(&app).is_leaving(), "the dialog asks first");
    assert!(!dialog(&app).pending.is_empty());
    assert_eq!(search_enabled(&on_disk(&dir)), before);
    send(&mut app, Msg::Leave(Choice::Cancel));
    assert!(app.settings_dialog.is_some());
    assert_eq!(search_enabled(&on_disk(&dir)), before);
}

#[test]
fn the_pending_set_is_per_page_visit_and_does_not_leak_to_normal_pages() {
    let (_dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Ai));
    let on = search_enabled(&app.settings);
    toggle(&mut app, CONFIRM, !on);
    send(&mut app, Msg::Select(Category::General));
    send(&mut app, Msg::Leave(Choice::Discard));
    assert_eq!(dialog(&app).category, Category::General);
    assert!(dialog(&app).pending.is_empty());
    assert!(!dialog(&app).is_leaving());
}

#[test]
fn quitting_with_text_typed_on_a_confirm_page_writes_nothing() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Remote));
    assert_eq!(dialog(&app).category.mode(), PageMode::Confirm);
    let before = app.settings.sharing.hint_hosts.clone();
    send(
        &mut app,
        Msg::Item(items::Msg::Text(
            "sharing.hint_hosts",
            "typed.example.org".to_owned(),
        )),
    );
    // A quit that does not ask (a signal, the end of the session) closes the dialog for good.
    let _ = app.close_settings_now();
    assert!(app.settings_dialog.is_none());
    assert_eq!(app.settings.sharing.hint_hosts, before, "not applied");
    assert_eq!(on_disk(&dir).sharing.hint_hosts, before, "and not written");
}

#[test]
fn a_reload_of_the_file_neither_applies_nor_drops_what_waits_and_apply_keeps_the_hand_edit() {
    let (dir, mut app) = opened();
    send(&mut app, Msg::Select(Category::Ai));
    let before = search_enabled(&app.settings);
    toggle(&mut app, CONFIRM, !before);
    // The file is edited by hand meanwhile (another key) and the poll reloads it.
    let path = file(&dir).with_file_name("settings.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "[general]\nanimations = false\n").unwrap();
    let _ = app.update(AppMessage::ConfigPoll);
    assert_eq!(search_enabled(&app.settings), before, "still not applied");
    assert_eq!(search_enabled(&on_disk(&dir)), before, "still not written");
    assert!(!dialog(&app).pending.is_empty(), "still waiting");
    send(&mut app, Msg::ApplyPending);
    assert_eq!(search_enabled(&app.settings), !before);
    assert!(!animations(&app.settings), "the hand edit is kept");
    let disk = on_disk(&dir);
    assert_eq!(search_enabled(&disk), !before);
    assert!(!animations(&disk));
}

#[test]
fn the_undo_of_a_toast_leaves_what_waits_on_a_confirm_page_alone() {
    let (dir, mut app) = opened();
    let animated = animations(&app.settings);
    toggle(&mut app, IMMEDIATE, !animated);
    assert!(dialog(&app).toast.is_some());
    send(&mut app, Msg::Select(Category::Ai));
    let before = search_enabled(&app.settings);
    toggle(&mut app, CONFIRM, !before);
    send(&mut app, Msg::Undo);
    assert_eq!(animations(&app.settings), animated, "undone");
    assert_eq!(search_enabled(&app.settings), before);
    assert_eq!(search_enabled(&on_disk(&dir)), before);
    assert!(!dialog(&app).pending.is_empty());
    send(&mut app, Msg::DiscardPending);
    assert_eq!(search_enabled(&on_disk(&dir)), before);
}
