// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Snippets" page of the settings dialog: the list of snippets and the editor of
//! the selected one.
//!
//! Adding, duplicating, moving, deleting and the "Send Enter" switch apply at once, like
//! the toggles on the other pages. The free text fields (name, description, text) are
//! applied after a pause in typing, when another snippet or page is chosen and when the
//! dialog closes, so `snippets.toml` is not rewritten on every keystroke. Only what was
//! edited is applied. A value that cannot be used (an empty or taken name, an empty or
//! too long text, a host pattern with a blank) is not applied; the page says why, below the field.
//!
//! "Show in" edits the scope of the snippet (see `snippet_scope.rs`) and shows whether it fits
//! the pane that was focused when the dialog opened.

use crate::present_view::text;
use std::time::Instant;

use iced::widget::{column, container, row, space, text_editor};
use iced::{Element, Length, Subscription};

use crate::config::Settings;
use crate::focus;
use crate::i18n::{fill, tr};
use crate::listwindow;
use crate::overlay;
use crate::settings_pages::{
    advanced, after_remove, button_of, clamp_selected, confirm_row, error_hint, field, list_row,
    list_row_stop, muted, note_hint, page, section, setting, switch, text_area, SaveTimer,
};
use crate::settings_ui::{Category, Change, Message};
use crate::snippet_scope::{self, Scope, Target};
use crate::snippets::{self, Snippets};
use crate::theme::{self, dim, ButtonKind};

const FIELD_WIDTH: f32 = 260.0;
/// Id of the box of a long list.
const LIST_ID: &str = "settings-snippet-list";
const TEXT_HEIGHT: f32 = 130.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// A row of the list.
    Select(usize),
    Add,
    Duplicate,
    MoveUp,
    MoveDown,
    Delete,
    DeleteConfirm,
    DeleteCancel,
    Name(String),
    Description(String),
    Text(text_editor::Action),
    /// The host name patterns of the scope (comma-separated).
    Hosts(String),
    /// The host lists or groups of the scope.
    HostLists(String),
    /// The profiles of the scope.
    Profiles(String),
    /// Timer while a text edit waits to be applied.
    Tick(Instant),
    /// The box of a long list was scrolled.
    ListScrolled(listwindow::View),
}

/// Which text fields hold edits that are not applied yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Edited {
    name: bool,
    description: bool,
    text: bool,
    hosts: bool,
    host_lists: bool,
    profiles: bool,
}

impl Edited {
    #[cfg(test)]
    fn any(self) -> bool {
        self.name || self.description || self.text || self.hosts || self.host_lists || self.profiles
    }
}

/// The pane that was focused when the dialog opened, for the preview of a scope.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaneContext {
    /// How it is named: its host, or "local".
    pub label: String,
    pub target: Target,
    /// The saved host lists.
    pub lists: Vec<crate::hosts::lists::HostList>,
}

pub struct State {
    /// The snippet being edited: an index into the list.
    pub selected: Option<usize>,
    /// The name of that snippet as the fields were filled (names are unique). Pending edits
    /// are applied to the snippet of this name, not to whatever sits at `selected` after the
    /// file was reloaded from outside.
    editing: Option<String>,
    pub name: String,
    pub description: String,
    pub text: text_editor::Content,
    /// The scope's fields, as typed (comma-separated).
    pub hosts: String,
    pub host_lists: String,
    pub profiles: String,
    edited: Edited,
    /// When the text edits are applied.
    pub save: SaveTimer,
    pub confirm_delete: bool,
    /// Where the box of a long list is scrolled to.
    pub list_view: listwindow::View,
    /// The focused pane (set by the app whenever the dialog opens).
    pub context: Option<PaneContext>,
}

impl State {
    pub fn new() -> Self {
        Self {
            selected: None,
            editing: None,
            name: String::new(),
            description: String::new(),
            text: text_editor::Content::new(),
            hosts: String::new(),
            host_lists: String::new(),
            profiles: String::new(),
            edited: Edited::default(),
            save: SaveTimer::default(),
            confirm_delete: false,
            list_view: listwindow::View::default(),
            context: None,
        }
    }

    /// The page is shown: select the first snippet and fill the fields.
    pub fn open(&mut self, settings: &Settings) {
        self.selected = (!settings.snippets.list.is_empty()).then_some(0);
        self.load(settings);
    }

    /// Fills the fields from the selected snippet.
    fn load(&mut self, settings: &Settings) {
        let snippet = self
            .selected
            .and_then(|index| settings.snippets.list.get(index))
            .cloned();
        self.editing = snippet.as_ref().map(|snippet| snippet.name.clone());
        let snippet = snippet.unwrap_or_default();
        self.name = snippet.name;
        self.description = snippet.description;
        self.text = text_editor::Content::with_text(&snippet.text);
        self.hosts = snippet_scope::join_list(&snippet.scope.hosts);
        self.host_lists = snippet_scope::join_list(&snippet.scope.host_lists);
        self.profiles = snippet_scope::join_list(&snippet.scope.profiles);
        self.edited = Edited::default();
        self.save.clear();
        self.confirm_delete = false;
    }

    /// The snippets file changed from outside: show it unless the user is typing. While an
    /// edit waits, the selection follows the edited snippet to its new place; if that snippet
    /// is gone, the edit is dropped.
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        if self.save.pending() {
            match self.position(settings) {
                Some(index) => {
                    self.selected = Some(index);
                    return;
                }
                None => self.save.clear(),
            }
        }
        self.selected = clamp_selected(self.selected, settings.snippets.list.len());
        self.load(settings);
    }

    /// Where the edited snippet is in `settings`.
    fn position(&self, settings: &Settings) -> Option<usize> {
        let name = self.editing.as_deref()?;
        settings
            .snippets
            .list
            .iter()
            .position(|snippet| snippet.name == name)
    }

    /// The settings with the pending text edits, if there are any (and they change something).
    /// Only what was edited is applied; everything else stays as `current` has it.
    pub fn flush(&mut self, current: &Settings) -> Option<Settings> {
        if !self.save.take() {
            return None;
        }
        let edited = std::mem::take(&mut self.edited);
        let index = self.position(current)?;
        self.selected = Some(index);
        let mut settings = current.clone();
        let list = &mut settings.snippets;
        if edited.name {
            // A name that cannot be used is not applied (the page shows why).
            let _ = list.rename(index, &self.name);
        }
        let snippet = &mut list.list[index];
        if edited.description {
            snippet.description = snippets::sanitize_description(&self.description);
        }
        if edited.text {
            let cleaned = snippets::clean_text(&self.text.text());
            if snippets::check_text(&cleaned).is_ok() {
                snippet.text = cleaned;
            }
        }
        // A field that cannot be used is not applied (the page shows why).
        if edited.hosts {
            if let Ok(items) = hosts_field(&self.hosts) {
                snippet.scope.hosts = items;
            }
        }
        if edited.host_lists {
            if let Ok(items) = names_field(&self.host_lists, crate::hosts::lists::MAX_NAME_CHARS) {
                snippet.scope.host_lists = items;
            }
        }
        if edited.profiles {
            if let Ok(items) = names_field(&self.profiles, crate::profiles::MAX_NAME_CHARS) {
                snippet.scope.profiles = items;
            }
        }
        // A rename was applied: later edits belong to the new name.
        self.editing = Some(snippet.name.clone());
        (settings != *current).then_some(settings)
    }

    /// A timer exists only while an edit waits to be applied.
    pub fn subscription(&self) -> Subscription<Msg> {
        self.save.subscription(Msg::Tick)
    }

    fn edit(&mut self, field: impl FnOnce(&mut Edited)) {
        field(&mut self.edited);
        self.save.touch();
    }

    /// The settings with the pending edits already in them (or a plain copy).
    fn base(&mut self, current: &Settings) -> Settings {
        self.flush(current).unwrap_or_else(|| current.clone())
    }

    /// The list box's id and the offset that shows the selected snippet, if it is out of
    /// view in a list of `count`.
    pub fn reveal(&self, count: usize) -> Option<(&'static str, f32)> {
        let pitch = dim::menu_row_height() + dim::space_xs();
        listwindow::reveal(self.list_view, count, self.selected?, pitch).map(|y| (LIST_ID, y))
    }

    /// Handles a page message; returns new settings to apply, if any.
    pub fn update(&mut self, msg: Msg, current: &Settings) -> Option<Settings> {
        match msg {
            Msg::Select(index) => {
                let flushed = self.flush(current);
                self.selected = Some(index);
                self.load(flushed.as_ref().unwrap_or(current));
                flushed
            }
            Msg::Add => {
                let mut settings = self.base(current);
                if let Some(added) = settings.snippets.add_new() {
                    self.selected = Some(added);
                }
                self.load(&settings);
                (settings != *current).then_some(settings)
            }
            Msg::Duplicate => {
                let mut settings = self.base(current);
                if let Some(copy) = self
                    .selected
                    .and_then(|index| settings.snippets.duplicate(index))
                {
                    self.selected = Some(copy);
                }
                self.load(&settings);
                (settings != *current).then_some(settings)
            }
            Msg::MoveUp | Msg::MoveDown => {
                let mut settings = self.base(current);
                let delta = if msg == Msg::MoveUp { -1 } else { 1 };
                if let Some(moved) = self
                    .selected
                    .and_then(|index| settings.snippets.shift(index, delta))
                {
                    self.selected = Some(moved);
                }
                self.load(&settings);
                (settings != *current).then_some(settings)
            }
            Msg::Delete => {
                self.confirm_delete = self.selected.is_some();
                None
            }
            Msg::DeleteCancel => {
                self.confirm_delete = false;
                None
            }
            Msg::DeleteConfirm => {
                let mut settings = self.base(current);
                if let Some(index) = self.selected.filter(|_| self.confirm_delete) {
                    settings.snippets.remove(index);
                    // The snippet that moved up takes its place, else the one before.
                    self.selected = after_remove(index, settings.snippets.list.len());
                }
                self.load(&settings);
                (settings != *current).then_some(settings)
            }
            Msg::Name(text) => {
                self.name = text;
                self.edit(|edited| edited.name = true);
                None
            }
            Msg::Description(text) => {
                self.description = text;
                self.edit(|edited| edited.description = true);
                None
            }
            Msg::Hosts(text) => {
                self.hosts = text;
                self.edit(|edited| edited.hosts = true);
                None
            }
            Msg::HostLists(text) => {
                self.host_lists = text;
                self.edit(|edited| edited.host_lists = true);
                None
            }
            Msg::Profiles(text) => {
                self.profiles = text;
                self.edit(|edited| edited.profiles = true);
                None
            }
            Msg::Text(action) => {
                let edit = action.is_edit();
                self.text.perform(action);
                if edit {
                    self.edit(|edited| edited.text = true);
                }
                None
            }
            Msg::Tick(now) if self.save.due(now) => self.flush(current),
            Msg::Tick(_) => None,
            Msg::ListScrolled(view) => {
                self.list_view = view;
                None
            }
        }
    }

    /// Whether any text edit is waiting.
    #[cfg(test)]
    pub fn has_pending(&self) -> bool {
        self.edited.any()
    }

    /// The scope as the fields have it now (a field that cannot be used counts as it is saved).
    fn typed_scope(&self, saved: &Scope) -> Scope {
        Scope {
            hosts: hosts_field(&self.hosts).unwrap_or_else(|_| saved.hosts.clone()),
            host_lists: names_field(&self.host_lists, crate::hosts::lists::MAX_NAME_CHARS)
                .unwrap_or_else(|_| saved.host_lists.clone()),
            profiles: names_field(&self.profiles, crate::profiles::MAX_NAME_CHARS)
                .unwrap_or_else(|_| saved.profiles.clone()),
            local: saved.local,
        }
    }
}

/// The host patterns in a field, if they can be used.
fn hosts_field(text: &str) -> Result<Vec<String>, snippet_scope::ScopeProblem> {
    let items = snippet_scope::split_list(text);
    snippet_scope::check_hosts(&items).map(|()| items)
}

/// The names in a field, if they can be used.
fn names_field(text: &str, max: usize) -> Result<Vec<String>, snippet_scope::ScopeProblem> {
    let items = snippet_scope::split_list(text);
    snippet_scope::check_names(&items, max).map(|()| items)
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn msg(msg: Msg) -> Message {
    Message::Snippets(msg)
}

fn action_button<'a>(
    label: &'static str,
    on_press: Option<Msg>,
    kind: ButtonKind,
) -> Element<'a, Message> {
    button_of(tr(label), kind, on_press.map(msg))
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let mut sections = vec![list_section(state, &settings.snippets)];
    if let Some((index, snippet)) = state.selected.and_then(|index| {
        settings
            .snippets
            .list
            .get(index)
            .map(|snippet| (index, snippet))
    }) {
        sections.push(editor_section(state, &settings.snippets, index, snippet));
        sections.push(advanced(Category::Snippets, changed(snippet), || {
            vec![scope_section(state, settings, index, snippet)]
        }));
    }
    page(sections)
}

/// How many options of the editor's "Advanced" block are set for `snippet`: its scope.
pub(crate) fn changed(snippet: &snippets::Snippet) -> usize {
    usize::from(!snippet.scope.is_everywhere())
}

/// "Show in": the scope of the snippet, and whether it fits the focused pane.
fn scope_section<'a>(
    state: &'a State,
    settings: &'a Settings,
    index: usize,
    snippet: &'a snippets::Snippet,
) -> Element<'a, Message> {
    let width = Length::Fixed(dim::scaled(FIELD_WIDTH));
    let mut rows: Vec<Element<'a, Message>> = vec![muted(
        tr("Leave everything empty to offer the snippet everywhere. A pane fits if it matches any of these.")
            .to_owned(),
    )];
    rows.push(setting(
        tr("Host names").to_owned(),
        Some(
            tr("Patterns with * and ?, separated by commas, e.g. web-*, db?.example.com")
                .to_owned(),
        ),
        field(
            "snippet-hosts",
            "web-*, db?.example.com",
            &state.hosts,
            |text| msg(Msg::Hosts(text)),
            width,
        ),
    ));
    if let Err(problem) = hosts_field(&state.hosts) {
        rows.push(error_hint(problem.message().to_owned()));
    }
    rows.push(setting(
        tr("Host lists or groups").to_owned(),
        Some(tr("Names separated by commas: panes whose host is in the list, and tabs of a group with this name.").to_owned()),
        field(
            "snippet-lists",
            tr("optional"),
            &state.host_lists,
            |text| msg(Msg::HostLists(text)),
            width,
        ),
    ));
    match names_field(&state.host_lists, crate::hosts::lists::MAX_NAME_CHARS) {
        Err(problem) => rows.push(error_hint(problem.message().to_owned())),
        Ok(names) => {
            // Without the pane context the lists are not known: nothing is flagged.
            if let Some(context) = &state.context {
                let unknown: Vec<String> = names
                    .into_iter()
                    .filter(|name| {
                        !context
                            .lists
                            .iter()
                            .any(|list| list.name.to_lowercase() == name.to_lowercase())
                    })
                    .collect();
                if !unknown.is_empty() {
                    rows.push(unknown_names(
                        &unknown,
                        tr("No saved host list with these names (a group may still fit): {names}"),
                    ));
                }
            }
        }
    }
    rows.push(setting(
        tr("Profiles").to_owned(),
        Some(tr("Profile names separated by commas.").to_owned()),
        field(
            "snippet-profiles",
            tr("optional"),
            &state.profiles,
            |text| msg(Msg::Profiles(text)),
            width,
        ),
    ));
    match names_field(&state.profiles, crate::profiles::MAX_NAME_CHARS) {
        Err(problem) => rows.push(error_hint(problem.message().to_owned())),
        Ok(names) => {
            let unknown: Vec<String> = names
                .into_iter()
                .filter(|name| {
                    let name = name.to_lowercase();
                    name != crate::profiles::BUILTIN_NAME.to_lowercase()
                        && !settings
                            .profiles
                            .list
                            .iter()
                            .any(|profile| profile.name.to_lowercase() == name)
                })
                .collect();
            if !unknown.is_empty() {
                rows.push(unknown_names(&unknown, tr("Unknown names: {names}")));
            }
        }
    }
    rows.push(setting(
        tr("Local panes").to_owned(),
        Some(tr("Panes without a remote host (no ssh/tsh connection; the prompt shows this computer).").to_owned()),
        switch(snippet.scope.local, move |on| Change::SnippetLocal(index, on)),
    ));
    let t = theme::tokens();
    let typed = state.typed_scope(&snippet.scope);
    if typed.is_everywhere() {
        rows.push(muted(tr("Offered in every pane.").to_owned()));
    } else if let (Some(context), Some(fits)) = (&state.context, fits_current(state, &typed)) {
        let (template, color) = if fits {
            (
                tr("Matches the current pane ({pane}): yes"),
                t.verdigris_text,
            )
        } else {
            (tr("Matches the current pane ({pane}): no"), t.copper_text)
        };
        rows.push(overlay::hint_colored(
            fill(
                template,
                &[("pane", &crate::palette_entries::plain(&context.label))],
            ),
            color,
        ));
    }
    section(Some(tr("Show in")), rows)
}

/// Whether the scope as typed (`typed`, see `State::typed_scope`) fits the focused pane
/// (`None`: everywhere, or no pane known).
fn fits_current(state: &State, typed: &Scope) -> Option<bool> {
    let context = state.context.as_ref()?;
    (!typed.is_everywhere()).then(|| snippet_scope::matches(typed, &context.target, &context.lists))
}

/// "Unknown names: a, b" (shortened).
fn unknown_names<'a>(names: &[String], template: &str) -> Element<'a, Message> {
    let names = crate::palette_entries::plain(&names.join(", "));
    note_hint(fill(template, &[("names", &names)]))
}

/// The hint of a list row: the description or first line, and the scope if there is one.
fn row_hint(snippet: &snippets::Snippet) -> String {
    let hint = snippets::hint_of(snippet);
    if snippet.scope.is_everywhere() {
        hint
    } else if hint.is_empty() {
        snippet.scope.describe()
    } else {
        format!("{hint} · {}", snippet.scope.describe())
    }
}

fn list_section<'a>(state: &'a State, snippets: &'a Snippets) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if snippets.list.is_empty() {
        rows.push(muted(
            tr("No snippets yet. “New snippet” adds one.").to_owned(),
        ));
    }
    let group = focus::new_group();
    let list = listwindow::page_list(
        LIST_ID,
        snippets.list.len(),
        state.list_view,
        dim::menu_row_height(),
        dim::space_xs(),
        |index| {
            let snippet = &snippets.list[index];
            let badge = crate::library::badge(crate::library::Kind::Snippet, &snippet.name);
            list_row(
                group,
                msg(Msg::Select(index)),
                snippet.name.clone(),
                badge.as_deref(),
                row_hint(snippet),
                state.selected == Some(index),
            )
        },
        |index| list_row_stop(group, msg(Msg::Select(index))),
        |view| msg(Msg::ListScrolled(view)),
    );
    let selected = state.selected.filter(|index| *index < snippets.list.len());
    let can_add = snippets.list.len() < snippets::MAX_SNIPPETS;
    let delete: Element<'a, Message> = if state.confirm_delete {
        confirm_row(
            tr("Delete this snippet?"),
            msg(Msg::DeleteCancel),
            tr("Delete"),
            msg(Msg::DeleteConfirm),
        )
    } else {
        action_button("Delete", selected.map(|_| Msg::Delete), ButtonKind::Danger)
    };
    let buttons = row![
        action_button(
            "New snippet",
            can_add.then_some(Msg::Add),
            ButtonKind::Secondary
        ),
        action_button(
            "Duplicate",
            (selected.is_some() && can_add).then_some(Msg::Duplicate),
            ButtonKind::Secondary
        ),
        action_button(
            "Move up",
            selected.filter(|index| *index > 0).map(|_| Msg::MoveUp),
            ButtonKind::Secondary
        ),
        action_button(
            "Move down",
            selected
                .filter(|index| index + 1 < snippets.list.len())
                .map(|_| Msg::MoveDown),
            ButtonKind::Secondary
        ),
        space::horizontal(),
        delete,
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center)
    .wrap();
    let hint = muted(
        tr("Snippets are inserted from the command palette (Ctrl+Shift+P) or the context menu; they go through the same checks as pasted text.").to_owned(),
    );
    let secrets = note_hint(
        tr("Do not put secrets (passwords, tokens) into snippets — they are stored in plain text in snippets.toml.").to_owned(),
    );
    section(
        Some(tr("Snippets")),
        vec![column![
            hint,
            secrets,
            column(rows).spacing(dim::space_xs()),
            list,
            buttons
        ]
        .spacing(dim::space_m())
        .into()],
    )
}

fn editor_section<'a>(
    state: &'a State,
    snippets: &'a Snippets,
    index: usize,
    snippet: &'a snippets::Snippet,
) -> Element<'a, Message> {
    let width = Length::Fixed(dim::scaled(FIELD_WIDTH));
    let mut rows: Vec<Element<'a, Message>> = vec![setting(
        tr("Name").to_owned(),
        Some(tr("Shown in the palette. Must be different from the other names.").to_owned()),
        field(
            "snippet-name",
            tr("e.g. Disk usage"),
            &state.name,
            |text| msg(Msg::Name(text)),
            width,
        ),
    )];
    if let Some(problem) = name_problem(state, snippets, index) {
        rows.push(error_hint(problem.message().to_owned()));
    }
    rows.push(setting(
        tr("Description").to_owned(),
        Some(tr("Optional. Shown under the name in the palette.").to_owned()),
        field(
            "snippet-description",
            tr("optional"),
            &state.description,
            |text| msg(Msg::Description(text)),
            width,
        ),
    ));

    // The text, with the placeholders it holds.
    let typed = state.text.text();
    let cleaned = snippets::clean_text(&typed);
    let found = snippets::placeholders(&cleaned);
    let mut text_column = column![
        text(tr("Text")).size(dim::font_ui()),
        muted(tr("Use {{name}} for a value that is asked for before inserting. The text may have several lines.").to_owned()),
        text_area(
            "snippet-text",
            &state.text,
            Some("ls -la {{folder}}"),
            TEXT_HEIGHT,
            |action| msg(Msg::Text(action)),
        ),
    ]
    .spacing(dim::space_s());
    if let Err(problem) = snippets::check_text(&cleaned) {
        text_column = text_column.push(error_hint(problem.message().to_owned()));
        if state.save.pending() || typed != snippet.text {
            text_column = text_column.push(muted(
                tr("The text is applied once it is valid.").to_owned(),
            ));
        }
    }
    text_column = text_column.push(if found.is_empty() {
        muted(tr("No placeholders.").to_owned())
    } else {
        muted(fill(
            tr("Placeholders: {names}"),
            &[("names", &found.join(", "))],
        ))
    });
    rows.push(container(text_column).padding([dim::space_l(), 0.0]).into());

    // Send Enter.
    rows.push(setting(
        tr("Send Enter").to_owned(),
        Some(tr("Press Enter after the text, so the command runs at once. Live hosts still ask first for dangerous commands.").to_owned()),
        switch(snippet.enter, move |on| Change::SnippetEnter(index, on)),
    ));
    let title = fill(tr("Snippet “{name}”"), &[("name", &snippet.name)]);
    section(Some(&title), rows)
}

/// Why the name in the field cannot be applied, if it cannot.
fn name_problem(state: &State, snippets: &Snippets, index: usize) -> Option<snippets::NameProblem> {
    let name = match snippets::sanitize_name(&state.name) {
        Some(name) => name,
        None => return Some(snippets::NameProblem::Empty),
    };
    snippets
        .name_taken(&name, Some(index))
        .then_some(snippets::NameProblem::Taken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Keymap;
    use crate::settings_ui::{Message as UiMessage, Outcome, State as UiState};
    use crate::snippets::Snippet;

    fn settings_with(names: &[&str]) -> Settings {
        let mut settings = Settings::default();
        for name in names {
            settings.snippets.list.push(Snippet {
                name: (*name).to_owned(),
                description: String::new(),
                text: format!("echo {name}"),
                enter: false,
                scope: Default::default(),
            });
        }
        settings
    }

    fn type_text(state: &mut State, text: &str, settings: &Settings) {
        use iced::widget::text_editor::{Action, Edit};
        for action in [
            Action::SelectAll,
            Action::Edit(Edit::Delete),
            Action::Edit(Edit::Paste(std::sync::Arc::new(text.into()))),
        ] {
            assert_eq!(state.update(Msg::Text(action), settings), None);
        }
    }

    #[test]
    fn adding_duplicating_moving_and_deleting_keep_the_selection_sensible() {
        let mut state = State::new();
        let mut settings = Settings::default();
        state.open(&settings);
        assert_eq!(state.selected, None);
        // Delete, duplicate and move need a snippet.
        for msg in [Msg::Delete, Msg::Duplicate, Msg::MoveUp, Msg::MoveDown] {
            assert_eq!(state.update(msg, &settings), None);
        }
        assert!(!state.confirm_delete);

        settings = state.update(Msg::Add, &settings).unwrap();
        assert_eq!(
            (state.selected, state.name.as_str()),
            (Some(0), "New snippet")
        );
        assert_eq!(state.text.text(), "echo \"Hello, {{name}}\"");
        settings = state.update(Msg::Add, &settings).unwrap();
        assert_eq!(state.selected, Some(1));
        assert_eq!(settings.snippets.list[1].name, "New snippet 2");
        settings = state.update(Msg::Duplicate, &settings).unwrap();
        assert_eq!(
            (state.selected, settings.snippets.list[2].name.as_str()),
            (Some(2), "New snippet 2 copy")
        );

        // Moving follows the snippet; the ends do nothing.
        assert_eq!(state.update(Msg::MoveDown, &settings), None);
        settings = state.update(Msg::MoveUp, &settings).unwrap();
        assert_eq!(
            (state.selected, settings.snippets.list[1].name.as_str()),
            (Some(1), "New snippet 2 copy")
        );
        settings = state.update(Msg::MoveUp, &settings).unwrap();
        assert_eq!(state.selected, Some(0));
        assert_eq!(state.update(Msg::MoveUp, &settings), None);

        // Deleting asks first.
        assert_eq!(state.update(Msg::Delete, &settings), None);
        assert!(state.confirm_delete);
        assert_eq!(state.update(Msg::DeleteCancel, &settings), None);
        assert!(!state.confirm_delete);
        assert_eq!(
            state.update(Msg::DeleteConfirm, &settings),
            None,
            "without asking nothing is deleted"
        );
        let _ = state.update(Msg::Delete, &settings);
        settings = state.update(Msg::DeleteConfirm, &settings).unwrap();
        assert_eq!(settings.snippets.list.len(), 2);
        assert_eq!(
            state.selected,
            Some(0),
            "the one that moved up takes its place"
        );
        for _ in 0..2 {
            let _ = state.update(Msg::Delete, &settings);
            settings = state.update(Msg::DeleteConfirm, &settings).unwrap();
        }
        assert!(settings.snippets.list.is_empty());
        assert_eq!(state.selected, None);
    }

    #[test]
    fn text_fields_apply_on_flush_and_follow_the_rules() {
        let mut state = State::new();
        let mut settings = settings_with(&["Work", "Play"]);
        state.open(&settings);
        assert_eq!(state.update(Msg::Name("Office".into()), &settings), None);
        assert!(state.save.pending());
        settings = state.flush(&settings).unwrap();
        assert_eq!(settings.snippets.list[0].name, "Office");
        assert_eq!(state.flush(&settings), None, "nothing is pending any more");

        // A name that is taken or empty is not applied.
        for bad in ["play", "PLAY ", "", "   "] {
            let _ = state.update(Msg::Name(bad.into()), &settings);
            assert_eq!(state.flush(&settings), None, "{bad:?}");
        }
        assert!(name_problem(&state, &settings.snippets, 0).is_some());

        // Description and text.
        state.open(&settings);
        let _ = state.update(Msg::Description("a\nb".into()), &settings);
        type_text(&mut state, "ls {{dir}}\r\nwc -l\u{1b}", &settings);
        settings = state.flush(&settings).unwrap();
        assert_eq!(settings.snippets.list[0].description, "a b");
        assert_eq!(settings.snippets.list[0].text, "ls {{dir}}\nwc -l");

        // An empty text and a text that is too long are not applied; the other field still is.
        let _ = state.update(Msg::Description("kept".into()), &settings);
        type_text(&mut state, "   ", &settings);
        settings = state.flush(&settings).unwrap();
        assert_eq!(settings.snippets.list[0].description, "kept");
        assert_eq!(settings.snippets.list[0].text, "ls {{dir}}\nwc -l");
        type_text(
            &mut state,
            &"x".repeat(snippets::MAX_TEXT_BYTES + 1),
            &settings,
        );
        assert_eq!(state.flush(&settings), None);
        assert_eq!(settings.snippets.list[0].text, "ls {{dir}}\nwc -l");
    }

    #[test]
    fn only_what_was_edited_is_flushed() {
        // The stage-17 slip: flushing wrote the page's stale copy of the other fields over newer values.
        let mut state = State::new();
        let settings = settings_with(&["Work"]);
        state.open(&settings);
        let _ = state.update(Msg::Description("typed".into()), &settings);
        // Meanwhile the snippet's text was changed elsewhere (the file was edited by hand).
        let mut changed = settings.clone();
        changed.snippets.list[0].text = "echo from the file".into();
        changed.snippets.list[0].enter = true;
        let flushed = state.flush(&changed).unwrap();
        assert_eq!(flushed.snippets.list[0].description, "typed");
        assert_eq!(
            flushed.snippets.list[0].text, "echo from the file",
            "the text was not edited: not touched"
        );
        assert_eq!(flushed.snippets.list[0].name, "Work");
        assert!(
            flushed.snippets.list[0].enter,
            "the switch was not edited: not touched"
        );
        // Renamed outside meanwhile: the edit can no longer be told to belong to it (the
        // entry at the old place may be another snippet now), so it is dropped, never
        // written over another snippet.
        let _ = state.update(Msg::Description("typed again".into()), &flushed);
        let mut renamed = flushed.clone();
        renamed.snippets.list[0].name = "Renamed outside".into();
        assert_eq!(state.flush(&renamed), None);
    }

    #[test]
    fn the_scope_fields_apply_on_flush_and_bad_ones_are_not_applied() {
        let mut state = State::new();
        let mut settings = settings_with(&["Work"]);
        state.open(&settings);
        assert_eq!((state.hosts.as_str(), state.host_lists.as_str()), ("", ""));
        let _ = state.update(
            Msg::Hosts(" web-*, db?.example.com ,web-*".into()),
            &settings,
        );
        let _ = state.update(Msg::HostLists("Production".into()), &settings);
        let _ = state.update(Msg::Profiles("Work, Home".into()), &settings);
        settings = state.flush(&settings).unwrap();
        let scope = &settings.snippets.list[0].scope;
        assert_eq!(scope.hosts, ["web-*", "db?.example.com"]);
        assert_eq!(scope.host_lists, ["Production"]);
        assert_eq!(scope.profiles, ["Work", "Home"]);
        // The fields show what was saved.
        state.open(&settings);
        assert_eq!(state.hosts, "web-*, db?.example.com");
        // A pattern with a blank is not applied; the other field still is.
        let _ = state.update(Msg::Hosts("web 01".into()), &settings);
        let _ = state.update(Msg::Profiles(String::new()), &settings);
        settings = state.flush(&settings).unwrap();
        let scope = &settings.snippets.list[0].scope;
        assert_eq!(scope.hosts, ["web-*", "db?.example.com"]);
        assert!(scope.profiles.is_empty());
        assert!(hosts_field("web 01").is_err());
        let many = (0..=snippet_scope::MAX_SCOPE_ITEMS)
            .map(|i| format!("p{i}"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(names_field(&many, 40).is_err());
        // "Local panes" is a switch.
        let local = Change::SnippetLocal(0, true).applied_to(&settings);
        assert!(local.snippets.list[0].scope.local);
        assert_eq!(
            Change::SnippetLocal(9, true).applied_to(&settings),
            settings
        );
    }

    #[test]
    fn the_preview_says_whether_the_focused_pane_fits() {
        let mut state = State::new();
        let settings = settings_with(&["Work"]);
        state.open(&settings);
        let snippet = settings.snippets.list[0].clone();
        assert_eq!(
            fits_current(&state, &state.typed_scope(&snippet.scope)),
            None,
            "everywhere"
        );
        let _ = state.update(Msg::Hosts("web-*".into()), &settings);
        assert_eq!(
            fits_current(&state, &state.typed_scope(&snippet.scope)),
            None,
            "no pane known"
        );
        let mut target = Target::default();
        target.add_host("web-01");
        state.context = Some(PaneContext {
            label: "web-01".into(),
            target,
            lists: Vec::new(),
        });
        assert_eq!(
            fits_current(&state, &state.typed_scope(&snippet.scope)),
            Some(true),
            "as typed, before saving"
        );
        let _ = state.update(Msg::Hosts("db-*".into()), &settings);
        assert_eq!(
            fits_current(&state, &state.typed_scope(&snippet.scope)),
            Some(false)
        );
        let _ = state.update(Msg::Hosts("db 1".into()), &settings);
        assert_eq!(
            fits_current(&state, &state.typed_scope(&snippet.scope)),
            None,
            "a bad field counts as saved (empty)"
        );
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            for hosts in ["web-*", "db-*", "db 1"] {
                let _ = state.update(Msg::Hosts(hosts.into()), &settings);
                let _ = state.update(Msg::HostLists("Nope".into()), &settings);
                let _ = state.update(Msg::Profiles("Default, Ghost".into()), &settings);
                crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
            }
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn a_profile_rename_updates_the_snippet_scopes() {
        let mut settings = settings_with(&["A"]);
        settings.profiles.list.push(crate::profiles::Profile {
            name: "Work".into(),
            ..Default::default()
        });
        settings.snippets.list[0].scope.profiles = vec!["Work".into()];
        let mut page = crate::settings_profiles::State::new();
        page.open(&settings);
        page.selected = Some(0);
        let _ = page.update(
            crate::settings_profiles::Msg::Name("Office".into()),
            &settings,
        );
        let renamed = page.flush(&settings).expect("renamed");
        assert_eq!(renamed.profiles.list[0].name, "Office");
        assert_eq!(renamed.snippets.list[0].scope.profiles, ["Office"]);
    }

    #[test]
    fn choosing_another_snippet_applies_what_was_typed_first() {
        let mut state = State::new();
        let mut settings = settings_with(&["Work", "Play"]);
        state.open(&settings);
        let _ = state.update(Msg::Description("first".into()), &settings);
        let flushed = state
            .update(Msg::Select(1), &settings)
            .expect("the edit is handed over");
        assert_eq!(flushed.snippets.list[0].description, "first");
        settings = flushed;
        assert_eq!((state.selected, state.description.as_str()), (Some(1), ""));
        assert!(!state.has_pending());
        assert_eq!(
            state.update(Msg::Select(0), &settings),
            None,
            "nothing to hand over"
        );
        assert_eq!(state.description, "first");
        // A change from outside is shown unless the user is typing.
        let mut changed = settings.clone();
        changed.snippets.list[0].description = "outside".into();
        state.settings_reloaded(&changed);
        assert_eq!(state.description, "outside");
        let _ = state.update(Msg::Description("typing".into()), &changed);
        state.settings_reloaded(&settings);
        assert_eq!(state.description, "typing");
        // A list that got shorter does not leave a dangling selection.
        let _ = state.flush(&changed);
        state.selected = Some(1);
        let mut shorter = changed.clone();
        shorter.snippets.list.truncate(1);
        state.settings_reloaded(&shorter);
        assert_eq!(state.selected, Some(0));
        shorter.snippets.list.clear();
        state.settings_reloaded(&shorter);
        assert_eq!(state.selected, None);
    }

    /// The file is reloaded from outside while an edit waits: the edit still goes to the
    /// snippet it was typed for, never to the one that now sits at the old position; if that
    /// snippet is gone, the edit is dropped.
    #[test]
    fn a_pending_edit_follows_its_snippet_through_a_reload() {
        let mut state = State::new();
        let settings = settings_with(&["A", "B", "C"]);
        state.open(&settings);
        let _ = state.update(Msg::Select(1), &settings);
        let _ = state.update(Msg::Description("for B".into()), &settings);
        let _ = state.update(Msg::Name("B2".into()), &settings);
        // A was removed outside.
        let shorter = settings_with(&["B", "C"]);
        state.settings_reloaded(&shorter);
        assert_eq!(state.selected, Some(0));
        assert_eq!(state.description, "for B", "the typed text stays");
        let saved = state.flush(&shorter).expect("the edit is applied");
        assert_eq!(saved.snippets.list[0].name, "B2");
        assert_eq!(saved.snippets.list[0].description, "for B");
        assert_eq!(
            saved.snippets.list[1], shorter.snippets.list[1],
            "C untouched"
        );
        // After the rename, later edits belong to the new name.
        let _ = state.update(Msg::Description("again".into()), &saved);
        let again = state.flush(&saved).expect("applied to B2");
        assert_eq!(again.snippets.list[0].description, "again");

        // The edited snippet is gone: the edit is dropped and C keeps its text.
        let mut state = State::new();
        state.open(&settings);
        let _ = state.update(Msg::Select(1), &settings);
        let _ = state.update(Msg::Description("for B".into()), &settings);
        let without_b = settings_with(&["A", "C"]);
        state.settings_reloaded(&without_b);
        assert_eq!(state.selected, Some(1));
        assert_eq!(state.description, "", "C is shown as it is");
        assert_eq!(state.flush(&without_b), None);
    }

    fn state() -> UiState {
        UiState::with_hosts(crate::settings_hosts::State::with_paths(None, None))
    }

    fn apply(state: &mut UiState, message: UiMessage, settings: &Settings) -> Settings {
        match state.update(message, settings, &Keymap::default()) {
            Outcome::Apply(new) => new,
            other => panic!("expected Apply, got {other:?}"),
        }
    }

    #[test]
    fn the_dialog_wires_the_page_in() {
        use crate::settings_ui::Category;
        let mut ui = state();
        let mut settings = Settings::default();
        assert_eq!(
            ui.update(
                UiMessage::Select(Category::Snippets),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        settings = apply(&mut ui, UiMessage::Snippets(Msg::Add), &settings);
        assert_eq!(settings.snippets.list.len(), 1);
        // The switch applies at once; pending text goes along and is not undone.
        assert_eq!(
            ui.update(
                UiMessage::Snippets(Msg::Description("d".into())),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        settings = apply(
            &mut ui,
            UiMessage::Set(Change::SnippetEnter(0, true)),
            &settings,
        );
        assert!(settings.snippets.list[0].enter);
        assert_eq!(settings.snippets.list[0].description, "d");
        assert_eq!(
            Change::SnippetEnter(5, true).applied_to(&settings),
            settings,
            "an index that is gone changes nothing"
        );
        // A timer runs while an edit is pending; leaving the page applies it.
        let _ = ui.update(
            UiMessage::Snippets(Msg::Name("Renamed".into())),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(ui.subscription().units(), 1);
        settings = apply(&mut ui, UiMessage::Select(Category::General), &settings);
        assert_eq!(settings.snippets.list[0].name, "Renamed");
        assert_eq!(ui.subscription().units(), 0);
        // Closing hands over what is still pending.
        let _ = ui.update(
            UiMessage::Select(Category::Snippets),
            &settings,
            &Keymap::default(),
        );
        let _ = ui.update(
            UiMessage::Snippets(Msg::Description("closing".into())),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(
            ui.finish(&settings)
                .map(|s| s.snippets.list[0].description.clone()),
            Some("closing".to_owned())
        );
        // Reloads reach the page.
        let mut outside = settings.clone();
        outside.snippets.list[0].description = "from the file".into();
        ui.settings_reloaded(&outside);
        assert_eq!(ui.snippets.description, "from the file");
    }

    #[test]
    fn the_page_builds_in_every_scheme_scales_and_languages() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let mut settings = settings_with(&["Work", "Play"]);
        settings.snippets.list[0].text = "scp {{file}} {{host}}:~\nsecond".into();
        settings.snippets.list[0].description = "long ".repeat(30);
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            for scheme in crate::schemes::BUILT_IN {
                colors::set_scheme(scheme);
                for scale in [70, 200] {
                    theme::dim::with_ui_scale(scale, || {
                        let mut state = State::new();
                        for selected in [None, Some(0), Some(1)] {
                            state.open(&settings);
                            state.selected = selected;
                            state.load(&settings);
                            crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                        }
                        // With problems showing and the confirmation open; with an empty list.
                        state.selected = Some(0);
                        let _ = state.update(Msg::Name("play".into()), &settings);
                        type_text(&mut state, "", &settings);
                        state.confirm_delete = true;
                        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                        crate::settings_pages::with_all_open(|| {
                            drop(view(&State::new(), &Settings::default()))
                        });
                    });
                }
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn tab_visits_every_control_of_the_page_in_order_and_wraps() {
        use crate::focus::Scope;
        use crate::settings_ui::Category;
        use iced::keyboard::key::Named;
        use iced::keyboard::{Key, Modifiers};
        let settings = settings_with(&["Work", "Play"]);
        for selected in [None, Some(0), Some(1)] {
            let mut ui = state();
            ui.category = Category::Snippets;
            ui.snippets.open(&settings);
            ui.snippets.selected = selected;
            ui.snippets.load(&settings);
            // The "Advanced" block open: the scope fields are stops too.
            ui.advanced.insert(Category::Snippets);
            ui.rebuild(&settings, &Keymap::default());
            let slots = focus::slots(Scope::Settings);
            let stops: Vec<usize> = (0..slots.len())
                .filter(|&i| slots[i].tab_stop && slots[i].enabled)
                .collect();
            let kinds: Vec<_> = stops.iter().map(|&i| slots[i].kind).collect();
            if selected.is_some() {
                assert_eq!(
                    kinds
                        .iter()
                        .filter(|kind| **kind == focus::Kind::Text)
                        .count(),
                    7,
                    "the settings search, name, description, text, host names, host lists, \
                     profiles"
                );
            }
            ui.focus.reset();
            let mut seen = Vec::new();
            for _ in 0..stops.len() {
                let _ = ui.key(&Key::Named(Named::Tab), Modifiers::empty());
                seen.push(ui.focus.current().unwrap());
                ui.rebuild(&settings, &Keymap::default());
            }
            assert_eq!(seen, stops, "{selected:?}");
            let _ = ui.key(&Key::Named(Named::Tab), Modifiers::empty());
            assert_eq!(ui.focus.current(), Some(stops[0]), "wraps");
            let _ = ui.key(&Key::Named(Named::Tab), Modifiers::SHIFT);
            assert_eq!(ui.focus.current(), stops.last().copied());
        }
    }

    #[test]
    fn the_list_rows_choose_a_snippet_and_the_switch_works_from_the_keyboard() {
        use crate::focus::Scope;
        use crate::settings_ui::Category;
        use iced::keyboard::key::Named;
        use iced::keyboard::{Key, Modifiers};
        let settings = settings_with(&["Work", "Play"]);
        let mut ui = state();
        ui.category = Category::Snippets;
        ui.snippets.open(&settings);
        ui.rebuild(&settings, &Keymap::default());
        let slots = focus::slots(Scope::Settings);
        let rows: Vec<usize> = (0..slots.len())
            .filter(|&i| {
                matches!(
                    focus::press::<UiMessage>(Scope::Settings, i),
                    Some(UiMessage::Snippets(Msg::Select(_)))
                )
            })
            .collect();
        assert_eq!(rows.len(), 2);
        ui.focus.set(rows[1], &slots);
        let (message, _) = ui.key(&Key::Named(Named::Enter), Modifiers::empty());
        assert_eq!(message, Some(UiMessage::Snippets(Msg::Select(1))));
        // Down moves to the next row, like in the other lists.
        ui.focus.set(rows[0], &slots);
        let _ = ui.key(&Key::Named(Named::ArrowDown), Modifiers::empty());
        assert_eq!(ui.focus.current(), Some(rows[1]));
        // The switch.
        let switch = (0..slots.len())
            .find(|&i| {
                matches!(
                    focus::press::<UiMessage>(Scope::Settings, i),
                    Some(UiMessage::Set(Change::SnippetEnter(0, true)))
                )
            })
            .expect("the Send Enter switch");
        ui.focus.set(switch, &slots);
        let (message, _) = ui.key(&Key::Named(Named::Space), Modifiers::empty());
        assert_eq!(message, Some(UiMessage::Set(Change::SnippetEnter(0, true))));
    }
}
