// SPDX-License-Identifier: GPL-3.0-or-later
//! The `files` module on and off: its command, shortcut and settings are there while it is on and
//! gone while it is off, the panel closes and drops what it held, and what it stored stays.

use iced::keyboard::{Key, Modifiers};
use patina_commands::{Args, Caller, RunError};
use patina_ids::CommandId;

use crate::sidebar::Panel;
use crate::App;

fn app() -> App {
    crate::test_env::app()
}

fn id(text: &str) -> CommandId {
    CommandId(text.to_owned())
}

fn shortcut() -> (Key, Modifiers) {
    (
        Key::Character("f".into()),
        Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT,
    )
}

fn palette_has(app: &App) -> bool {
    crate::palette_entries::build(&app.palette_snapshot())
        .iter()
        .any(|entry| entry.id == "cmd:files.toggle")
}

fn settings_have_files(app: &mut App) -> bool {
    app.open_settings();
    let dialog = app.settings_dialog.as_ref().expect("the settings open");
    let section = dialog.schema.sections.iter().any(|s| s.id == "files");
    let row = dialog.schema.item("terminal.files_follow").is_some();
    assert_eq!(section, row, "the section and its row come and go together");
    app.settings_dialog = None;
    section
}

#[test]
fn the_manifest_has_the_toggle_with_its_shortcut_and_needs_nothing() {
    let manifest = super::MODULE.manifest();
    assert!(manifest.needs.is_empty());
    assert!(manifest.default_on);
    let commands: Vec<_> = manifest
        .contributes
        .commands
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(commands, ["files.toggle"]);
    assert_eq!(manifest.contributes.bindings.len(), 1);
    assert!(
        crate::keymap::table_parts("files").0.is_empty(),
        "no row of the command table is left"
    );
}

#[test]
fn off_it_is_gone_from_palette_shortcut_and_settings_and_on_brings_it_back() {
    let mut app = app();
    let (key, mods) = shortcut();
    assert!(palette_has(&app));
    assert_eq!(
        app.key_command(&key, mods, None).map(|(id, _)| id),
        Some(id("files.toggle"))
    );
    assert!(settings_have_files(&mut app));
    let _ = app.run_user_command("files.toggle");
    assert!(
        app.w.sidebar.shows(Panel::Files),
        "the shortcut's command opens the panel"
    );

    let _ = app.switch_module("files", false);
    assert!(!app.modules.is_enabled("files"));
    assert!(!palette_has(&app));
    assert_eq!(
        app.key_command(&key, mods, None),
        None,
        "the key reaches the program"
    );
    assert!(!settings_have_files(&mut app));
    let result = app.run_command_with(
        &id("files.toggle"),
        &Args::new(),
        &Caller::User,
        &crate::command_rights::CommandRights,
    );
    assert!(matches!(result, Err(RunError::Disabled(_))), "{result:?}");
    assert!(
        !app.w.sidebar.shows(Panel::Files),
        "the open panel was closed"
    );
    // A message of the panel that is still on its way does nothing.
    let _ = app.files_message(super::app::Msg::Reload);
    assert!(!app.w.files.busy);
    // The follow timer is not subscribed.
    assert!(!app.files_enabled());

    // What the user stored stays; on again, everything is back.
    assert!(app.settings.terminal.files_follow);
    let _ = app.switch_module("files", true);
    assert!(palette_has(&app));
    assert!(settings_have_files(&mut app));
    let _ = app.run_user_command("files.toggle");
    assert!(app.w.sidebar.shows(Panel::Files));
}

#[test]
fn off_the_panel_drops_its_state_in_every_window_and_stops_the_follow_timer() {
    let mut app = app();
    let _ = app.run_user_command("files.toggle");
    app.w.files.local_dir = Some("/x".to_owned());
    app.w.files.error = Some("an old error".to_owned());
    assert!(app.files_follow_wanted());
    let _ = app.switch_module("files", false);
    assert!(app.w.files.local_dir.is_none());
    assert!(app.w.files.error.is_none());
    assert!(!app.files_follow_wanted());
}

#[test]
fn the_preview_button_needs_the_preview_module() {
    let mut app = app();
    assert!(app.preview_enabled());
    let _ = app.switch_module("preview", false);
    assert!(!app.preview_enabled());
    // The browser itself still works.
    assert!(app.files_enabled());
}

/// Puts the language back at the end of a test that sets another.
struct ResetLanguage;
impl Drop for ResetLanguage {
    fn drop(&mut self) {
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}

#[test]
fn the_german_texts_come_from_the_modules_own_catalogue() {
    let _reset = ResetLanguage;
    let mut app = app();
    crate::i18n::set_language(crate::i18n::Lang::De);
    assert_eq!(
        app.keymap.title_of("files.toggle"),
        "Dateibrowser ein- oder ausblenden"
    );
    let entries = crate::palette_entries::build(&app.palette_snapshot());
    let entry = entries
        .iter()
        .find(|e| e.id == "cmd:files.toggle")
        .expect("the palette entry");
    assert_eq!(entry.title, "Dateibrowser ein- oder ausblenden");
    assert_eq!(
        entry.alt_title.as_deref(),
        Some("Show or hide the file browser")
    );
    let _ = app.switch_module("files", false);
    assert_eq!(
        app.w.toast.as_ref().unwrap().text,
        "Dateibaum ist ausgeschaltet."
    );
}
