// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: what the tests of a module ask about the running app (the palette, a shortcut, the
//! context menu, the settings window), so each module's tests read the same way.

use iced::keyboard::{Key, Modifiers};
use patina_ids::CommandId;

use crate::i18n::{self, Lang};
use crate::view::ViewEvent;
use crate::App;

/// Puts the language back at the end of a test that sets another.
pub(crate) struct ResetLanguage;
impl Drop for ResetLanguage {
    fn drop(&mut self) {
        i18n::set_language(Lang::En);
    }
}

pub(crate) const CS: Modifiers = Modifiers::CTRL.union(Modifiers::SHIFT);
pub(crate) const CSA: Modifiers = CS.union(Modifiers::ALT);

pub(crate) fn id(text: &str) -> CommandId {
    CommandId(text.to_owned())
}

/// The keymap of the modules that are on (the core table plus what the modules bring), as the
/// app builds it.
pub(crate) fn keymap() -> crate::keymap::Keymap {
    let mut keymap = crate::keymap::Keymap::default();
    let _ = crate::modules::ModulesApp::open(None).apply(&mut keymap);
    keymap
}

/// The ids of the entries the command palette offers now.
pub(crate) fn palette_ids(app: &App) -> Vec<String> {
    crate::palette_entries::build(&app.palette_snapshot())
        .into_iter()
        .map(|entry| entry.id)
        .collect()
}

/// The command the key `key` with `modifiers` runs (`None`: the key reaches the program).
pub(crate) fn key_command(app: &App, key: &str, modifiers: Modifiers) -> Option<CommandId> {
    app.key_command(&Key::Character(key.into()), modifiers, None)
        .map(|(id, _)| id)
}

/// The menu a right click on the focused pane opens.
pub(crate) fn right_click(app: &mut App) -> crate::menu::State {
    let pane = app.focused().id;
    let _ = app.update(crate::Message::View(
        pane,
        ViewEvent::ContextMenu {
            position: iced::Point::new(10.0, 20.0),
            block: None,
        },
    ));
    app.w.menu.take().expect("the menu opens")
}

/// What the rows of a context menu send.
pub(crate) fn menu_rows(app: &App, state: &crate::menu::State) -> Vec<crate::menu::Message> {
    crate::menu::choices(state, &app.keymap)
        .into_iter()
        .flatten()
        .collect()
}

/// Whether the settings window has the section `section` (opens it, closes it again).
pub(crate) fn settings_has_section(app: &mut App, section: &str) -> bool {
    app.open_settings();
    let has = app
        .settings_dialog
        .as_ref()
        .expect("the settings open")
        .schema
        .sections
        .iter()
        .any(|s| s.id == section);
    app.settings_dialog = None;
    has
}

/// The text of the notice shown now.
pub(crate) fn toast(app: &App) -> Option<&str> {
    app.w.toast.as_ref().map(|t| t.text.as_str())
}
