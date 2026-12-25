// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Input editor" section of the settings' Terminal page (see `editor/`): whether new
//! panes start with the editor.

use iced::Element;

use crate::config::Settings;
use crate::i18n::{fill, tr};
use crate::keymap::{Action, Keymap};
use crate::settings_pages::{section as page_section, setting, switch};
use crate::settings_ui::{Change, Message};

/// The rows of the section, under its heading.
pub fn section<'a>(settings: &'a Settings, keymap: &'a Keymap) -> Element<'a, Message> {
    let key = keymap.shortcut_label(Action::ToggleEditor);
    let rows = vec![setting(
        tr("Use the input editor in new panes").to_owned(),
        Some(fill(
            tr("A text field under the terminal for the command line: mouse, selection, several lines (Shift+Enter), suggestions. Active only while the shell waits at a recognised prompt, never in full-screen programs or at password prompts. {key} switches it per pane."),
            &[("key", &key)],
        )),
        switch(settings.editor.enabled, Change::EditorEnabled),
    )];
    page_section(Some(tr("Input editor")), rows)
}
