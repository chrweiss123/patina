// SPDX-License-Identifier: GPL-3.0-or-later
//! The sections "Saved broadcast selections" and "Broadcast input line" on the "Hosts &
//! Broadcast" page.
//!
//! The selections are the application's (`broadcast_saved::Store`, its own file): the page
//! shows a copy and hands every change to the application as the whole new list
//! ([`Request::Selections`]); the application writes the file and gives the page the list
//! back (an error too, see [`State::saved`]). Comparing outputs and the history's file are
//! settings (`broadcast.compare_outputs`, `broadcast.history_file`); clearing the history is
//! a [`Request::ClearHistory`].

use crate::present_view::text;
use iced::widget::{column, row, space};
use iced::{Element, Length};

use crate::config::Settings;
use crate::i18n::tr;
use crate::modules::broadcast::saved::{self as broadcast_saved, Selection};
use crate::overlay;
use crate::settings_pages::{
    button_of, card_row, error_hint, field, muted, section, setting, switch,
};
use crate::settings_ui::{Change, Message};
use crate::theme::{dim, ButtonKind};

const TEXT_FIELD_WIDTH: f32 = 260.0;

/// What the application has to do for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// The selections are now these: write them.
    Selections(Vec<Selection>),
    /// Forget the broadcast history (memory and file).
    ClearHistory,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Add,
    Edit(String),
    Delete(String),
    DeleteConfirm,
    DeleteCancel,
    EditorName(String),
    EditorHosts(String),
    EditorPatterns(String),
    EditorSave,
    EditorCancel,
    ClearHistory,
}

/// The form of one selection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Editor {
    /// The name of the selection being edited; `None` for a new one.
    pub original: Option<String>,
    pub name: String,
    pub hosts: String,
    pub patterns: String,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct State {
    /// The selections as the application has them.
    pub list: Vec<Selection>,
    pub editor: Option<Editor>,
    pub confirm_delete: Option<String>,
    /// Why the last change could not be saved.
    pub error: Option<String>,
    /// The broadcast history was just cleared (says so next to the button).
    pub history_cleared: bool,
}

impl State {
    /// The application's selections (when the page opens, and after a change was saved or the
    /// file changed). An open form stays while the selection it edits is still there.
    pub fn show(&mut self, list: &[Selection]) {
        self.list = list.to_vec();
        self.forget_vanished();
    }

    /// Drops the form and the delete question of a selection that is no longer in the list:
    /// the form is only drawn in that selection's row, and while it is open every other button
    /// of the section is off, so the section would stay frozen.
    fn forget_vanished(&mut self) {
        let vanished = |name: Option<&str>| {
            name.is_some_and(|name| !self.list.iter().any(|selection| selection.name == name))
        };
        if vanished(self.editor.as_ref().and_then(|e| e.original.as_deref())) {
            self.editor = None;
        }
        if vanished(self.confirm_delete.as_deref()) {
            self.confirm_delete = None;
        }
    }

    /// The page is shown again: no form, no question, no old message.
    pub fn open(&mut self, list: &[Selection]) {
        *self = Self {
            list: list.to_vec(),
            ..Self::default()
        };
    }

    /// The page is shown again with the list it has.
    pub fn reopen(&mut self) {
        let list = std::mem::take(&mut self.list);
        self.open(&list);
    }

    /// The answer to a [`Request::Selections`]: `Ok` closes the form.
    pub fn saved(&mut self, result: Result<(), String>, list: &[Selection]) {
        self.list = list.to_vec();
        self.forget_vanished();
        match result {
            Ok(()) => {
                self.editor = None;
                self.error = None;
            }
            Err(err) => match &mut self.editor {
                Some(editor) => editor.error = Some(err),
                None => self.error = Some(err),
            },
        }
    }

    /// Handles a message of the section; returns what the application has to do.
    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Add => {
                self.confirm_delete = None;
                self.editor = Some(Editor::default());
            }
            Msg::Edit(name) => {
                self.confirm_delete = None;
                if let Some(selection) = self.list.iter().find(|s| s.name == name) {
                    self.editor = Some(Editor {
                        original: Some(name),
                        name: selection.name.clone(),
                        hosts: selection.hosts.join(", "),
                        patterns: selection.patterns.join(", "),
                        error: None,
                    });
                }
            }
            Msg::Delete(name) => {
                self.editor = None;
                self.confirm_delete = Some(name);
            }
            Msg::DeleteCancel => self.confirm_delete = None,
            Msg::DeleteConfirm => {
                let name = self.confirm_delete.take()?;
                let list = self
                    .list
                    .iter()
                    .filter(|selection| selection.name != name)
                    .cloned()
                    .collect();
                return Some(Request::Selections(list));
            }
            Msg::EditorName(name) => self.edit(|editor| editor.name = name),
            Msg::EditorHosts(hosts) => self.edit(|editor| editor.hosts = hosts),
            Msg::EditorPatterns(patterns) => self.edit(|editor| editor.patterns = patterns),
            Msg::EditorCancel => self.editor = None,
            Msg::EditorSave => return self.save_editor(),
            Msg::ClearHistory => {
                self.history_cleared = true;
                return Some(Request::ClearHistory);
            }
        }
        None
    }

    fn edit(&mut self, change: impl FnOnce(&mut Editor)) {
        if let Some(editor) = &mut self.editor {
            change(editor);
            editor.error = None;
        }
    }

    /// The list with the form's selection in it (replacing the one it edits), if it is valid.
    fn save_editor(&mut self) -> Option<Request> {
        let editor = self.editor.as_mut()?;
        let selection =
            match broadcast_saved::from_texts(&editor.name, &editor.hosts, &editor.patterns) {
                Ok(selection) => selection,
                Err(err) => {
                    editor.error = Some(err);
                    return None;
                }
            };
        let original = editor.original.clone();
        // Never another selection replaced by giving this one its name.
        let taken = self.list.iter().any(|known| {
            broadcast_saved::same_name(&known.name, &selection.name)
                && original.as_deref() != Some(known.name.as_str())
        });
        if taken {
            editor.error = Some(crate::i18n::fill(
                tr("A selection named “{name}” already exists."),
                &[("name", &selection.name)],
            ));
            return None;
        }
        let mut list = self.list.clone();
        match original
            .as_deref()
            .and_then(|name| list.iter().position(|known| known.name == name))
        {
            Some(index) => list[index] = selection,
            None => list.push(selection),
        }
        Some(Request::Selections(list))
    }
}

fn msg(msg: Msg) -> Message {
    Message::Selections(msg)
}

/// Both sections, "Saved broadcast selections" and "Broadcast input line" (tests).
#[cfg(test)]
pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    column![selections_view(state), history_view(state, settings)]
        .spacing(dim::space_xxl())
        .width(Length::Fill)
        .into()
}

/// The section "Saved broadcast selections" (the hosts page shows it before its "Advanced"
/// block).
pub fn view_main(state: &State) -> Element<'_, Message> {
    selections_view(state)
}

/// The section "Broadcast input line", in the "Advanced" block of the hosts page: comparing
/// outputs is on by default, keeping the history is an off-by-default privacy option.
pub fn advanced_sections<'a>(
    state: &'a State,
    settings: &'a Settings,
) -> Vec<Element<'a, Message>> {
    vec![history_view(state, settings)]
}

/// The section "Broadcast input line": compare the outputs, keep the history after a
/// restart, clear it.
fn history_view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let mut clear = row![]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
    if state.history_cleared {
        clear = clear.push(muted(tr("History cleared.").to_owned()));
    }
    clear = clear.push(button_of(
        tr("Clear broadcast history"),
        ButtonKind::Secondary,
        Some(msg(Msg::ClearHistory)),
    ));
    section(
        Some(tr("Broadcast input line")),
        vec![
            setting(
                tr("Compare outputs after input line commands").to_owned(),
                Some(
                    tr("Collects each pane's output until it is quiet for 1.5 s (at most 30 s), only in memory, and groups equal outputs. Never runs anything.")
                        .to_owned(),
                ),
                switch(
                    settings.broadcast.compare_outputs,
                    Change::BroadcastCompareOutputs,
                ),
            ),
            setting(
                tr("Keep the broadcast history after a restart").to_owned(),
                Some(
                    tr("Only the commands of the input line with time and hosts, never their output. Stored in a file only you can read.")
                        .to_owned(),
                ),
                switch(settings.broadcast.history_file, Change::BroadcastHistoryFile),
            ),
            row![space::horizontal(), clear].into(),
        ],
    )
}

/// The section "Saved broadcast selections".
fn selections_view(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    if let Some(err) = &state.error {
        rows.push(error_hint(err.clone()));
    }
    if state.list.is_empty() {
        rows.push(muted(
            tr("No saved selections yet. Save one from the broadcast menu.").to_owned(),
        ));
    }
    for selection in &state.list {
        match &state.editor {
            Some(editor) if editor.original.as_deref() == Some(selection.name.as_str()) => {
                rows.push(editor_view(editor));
            }
            _ => rows.push(selection_row(state, selection)),
        }
    }
    match &state.editor {
        Some(editor) if editor.original.is_none() => rows.push(editor_view(editor)),
        _ => rows.push(
            row![
                space::horizontal(),
                button_of(
                    tr("Add selection"),
                    ButtonKind::Secondary,
                    state.editor.is_none().then_some(msg(Msg::Add)),
                )
            ]
            .into(),
        ),
    }
    section(
        Some(tr("Saved broadcast selections")),
        vec![column(rows).spacing(dim::space_m()).into()],
    )
}

fn selection_row<'a>(state: &'a State, selection: &'a Selection) -> Element<'a, Message> {
    let name = text(crate::hosts::printable(&selection.name)).size(dim::font_ui());
    let mut controls = row![]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
    if state.confirm_delete.as_deref() == Some(selection.name.as_str()) {
        controls = controls
            .push(text(tr("Delete this selection?")).size(dim::font_ui()))
            .push(button_of(
                tr("Cancel"),
                ButtonKind::Secondary,
                Some(msg(Msg::DeleteCancel)),
            ))
            .push(button_of(
                tr("Delete"),
                ButtonKind::Danger,
                Some(msg(Msg::DeleteConfirm)),
            ));
    } else {
        let idle = state.editor.is_none();
        controls = controls
            .push(button_of(
                tr("Edit"),
                ButtonKind::Secondary,
                idle.then(|| msg(Msg::Edit(selection.name.clone()))),
            ))
            .push(button_of(
                tr("Delete"),
                ButtonKind::Danger,
                idle.then(|| msg(Msg::Delete(selection.name.clone()))),
            ));
    }
    card_row(name, selection.summary(), controls)
}

fn editor_view(editor: &Editor) -> Element<'_, Message> {
    let width = Length::Fixed(dim::scaled(TEXT_FIELD_WIDTH));
    let mut content = column![
        setting(
            tr("Name").to_owned(),
            None,
            field(
                "selection-name",
                tr("e.g. DNS live"),
                &editor.name,
                |text| msg(Msg::EditorName(text)),
                width
            )
        ),
        setting(
            tr("Hosts").to_owned(),
            Some(tr("Separated by commas or spaces").to_owned()),
            field(
                "selection-hosts",
                "dns-live-01, dns-live-02",
                &editor.hosts,
                |text| msg(Msg::EditorHosts(text)),
                width
            )
        ),
        setting(
            tr("Patterns").to_owned(),
            Some(tr("Globs on host and pane names, e.g. *-live-*, dns-*").to_owned()),
            field(
                "selection-patterns",
                "*-live-*, dns-*",
                &editor.patterns,
                |text| msg(Msg::EditorPatterns(text)),
                width
            )
        ),
    ]
    .spacing(dim::space_s());
    if let Some(err) = &editor.error {
        content = content.push(error_hint(err.clone()));
    }
    content = content.push(
        row![
            space::horizontal(),
            button_of(
                tr("Cancel"),
                ButtonKind::Secondary,
                Some(msg(Msg::EditorCancel))
            ),
            button_of(tr("Save"), ButtonKind::Copper, Some(msg(Msg::EditorSave))),
        ]
        .spacing(dim::space_m()),
    );
    overlay::inset(content)
        .padding([dim::space_m(), dim::space_l()])
        .width(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(name: &str, hosts: &[&str]) -> Selection {
        Selection {
            name: name.into(),
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            patterns: Vec::new(),
        }
    }

    #[test]
    fn adding_editing_and_deleting_hand_the_new_list_to_the_application() {
        let mut state = State::default();
        state.open(&[selection("DNS", &["dns01"]), selection("Web", &["web01"])]);
        // Add.
        assert_eq!(state.update(Msg::Add), None);
        state.update(Msg::EditorName("DB".into()));
        state.update(Msg::EditorHosts("db01 db02".into()));
        let Some(Request::Selections(list)) = state.update(Msg::EditorSave) else {
            panic!("a new list")
        };
        assert_eq!(list.len(), 3);
        assert_eq!(list[2], selection("DB", &["db01", "db02"]));
        state.saved(Ok(()), &list);
        assert!(state.editor.is_none());
        // Edit: a name that another one has is refused; its own name is fine.
        state.update(Msg::Edit("Web".into()));
        assert_eq!(state.editor.as_ref().unwrap().hosts, "web01");
        state.update(Msg::EditorName("dns".into()));
        assert_eq!(state.update(Msg::EditorSave), None);
        assert_eq!(
            state.editor.as_ref().unwrap().error.as_deref(),
            Some("A selection named “dns” already exists.")
        );
        state.update(Msg::EditorName("WEB".into()));
        let Some(Request::Selections(list)) = state.update(Msg::EditorSave) else {
            panic!("an edited list")
        };
        assert_eq!(list[1], selection("WEB", &["web01"]));
        // An error of the save stays in the form.
        state.saved(Err("disk full".into()), &state.list.clone());
        assert_eq!(
            state.editor.as_ref().unwrap().error.as_deref(),
            Some("disk full")
        );
        state.update(Msg::EditorCancel);
        // Delete asks first.
        assert_eq!(state.update(Msg::Delete("DNS".into())), None);
        assert_eq!(state.update(Msg::DeleteCancel), None);
        assert_eq!(state.update(Msg::DeleteConfirm), None);
        state.update(Msg::Delete("DNS".into()));
        let Some(Request::Selections(list)) = state.update(Msg::DeleteConfirm) else {
            panic!("a shorter list")
        };
        assert_eq!(list.len(), 2);
    }

    /// The file changed while a selection was being edited and that selection is gone: the
    /// form (drawn only in its row) and a delete question for it go too, so the section's
    /// buttons work again. A form for a selection that is still there stays.
    #[test]
    fn a_vanished_selection_takes_its_form_and_question_along() {
        let mut state = State::default();
        state.open(&[selection("DNS", &["dns01"]), selection("Web", &["web01"])]);
        state.update(Msg::Edit("Web".into()));
        state.update(Msg::EditorHosts("web02".into()));
        state.show(&[selection("DNS", &["dns01"]), selection("Web", &["web01"])]);
        assert_eq!(
            state.editor.as_ref().unwrap().hosts,
            "web02",
            "still there: kept"
        );
        state.show(&[selection("DNS", &["dns01"])]);
        assert!(state.editor.is_none());
        // A new selection's form has no original and stays.
        state.update(Msg::Add);
        state.show(&[selection("Other", &["x"])]);
        assert!(state.editor.is_some());
        state.update(Msg::EditorCancel);
        state.update(Msg::Delete("Other".into()));
        state.show(&[selection("DNS", &["dns01"])]);
        assert_eq!(state.confirm_delete, None);
        // A failed save for a form whose selection is gone shows the error on the section.
        state.update(Msg::Edit("DNS".into()));
        state.saved(Err("disk full".into()), &[]);
        assert!(state.editor.is_none());
        assert_eq!(state.error.as_deref(), Some("disk full"));
    }

    #[test]
    fn clearing_the_history_is_handed_to_the_application_and_said() {
        let mut state = State::default();
        assert!(!state.history_cleared);
        assert_eq!(state.update(Msg::ClearHistory), Some(Request::ClearHistory));
        assert!(state.history_cleared);
        // Shown again: the message is gone.
        state.reopen();
        assert!(!state.history_cleared);
    }

    #[test]
    fn the_section_builds_in_both_languages() {
        let _ = crate::view::measure_cell(14.0);
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            let settings = Settings::default();
            let mut state = State::default();
            let _ = view(&state, &settings);
            state.open(&[selection("DNS", &["dns01"])]);
            state.update(Msg::Add);
            state.error = Some("x".into());
            let _ = view(&state, &settings);
            state.update(Msg::EditorCancel);
            state.update(Msg::Edit("DNS".into()));
            let _ = view(&state, &settings);
            state.update(Msg::Delete("DNS".into()));
            state.update(Msg::ClearHistory);
            let _ = view(&state, &settings);
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
