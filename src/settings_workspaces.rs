// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Workspaces" section at the end of the "Layouts" page: the list of workspaces (see
//! `workspaces.rs`) and, for the selected one, its name, layout, hosts, host lists, snippets
//! and environment variables.
//!
//! A workspace sits on the Layouts page because it mostly names a layout; a page of its own
//! would add a category for a short list. Adding, deleting and the layout choice apply at once;
//! the name and the editors are applied after a pause in typing, when another workspace or page
//! is chosen and when the dialog closes, like the fields on the "Profiles" page. Text that cannot
//! be used (a name that is taken, a line that is no host or no NAME=value) is not applied; the
//! section says why, below the field.

use crate::present_view::text;
use std::time::Instant;

use iced::widget::{column, row, space, text_editor};
use iced::{Element, Length, Subscription};

use crate::config::Settings;
use crate::focus;
use crate::i18n::{count_text, fill, tr};
use crate::listwindow;
use crate::profiles;
use crate::settings_pages::{
    after_remove, button_of, choice_pick, clamp_selected, confirm_row, error_hint, field, list_row,
    list_row_stop, muted, note_hint, section, setting, text_area, SaveTimer,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};
use crate::workspaces::{self, ItemProblem, Workspace, Workspaces};

/// The id of the name field (the app puts the cursor there after "Save current as workspace…").
pub const NAME_FIELD: &str = "workspace-name";
const FIELD_WIDTH: f32 = 260.0;
const EDITOR_HEIGHT: f32 = 90.0;
/// Id of the box of a long list.
const LIST_ID: &str = "settings-workspace-list";
/// The layout choice of a workspace whose layout no longer exists (it stays until changed).
const MISSING_LAYOUT: usize = usize::MAX;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// A row of the list.
    Select(usize),
    Add,
    Delete,
    DeleteConfirm,
    DeleteCancel,
    Name(String),
    /// The layout choice: 0 none, else the saved layout at index - 1.
    Layout(usize),
    Hosts(text_editor::Action),
    HostLists(text_editor::Action),
    Snippets(text_editor::Action),
    Env(text_editor::Action),
    /// Timer while a text edit waits to be applied.
    Tick(Instant),
    /// The box of a long list was scrolled.
    ListScrolled(listwindow::View),
}

/// Which fields hold edits that are not applied yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Edited {
    name: bool,
    hosts: bool,
    host_lists: bool,
    snippets: bool,
    env: bool,
}

/// A one-per-line editor and the lines of it that cannot be used.
#[derive(Default)]
struct Lines {
    content: text_editor::Content,
    problems: Vec<(usize, &'static str)>,
}

impl Lines {
    fn load(&mut self, text: &str, check: fn(&str) -> Vec<(usize, &'static str)>) {
        self.content = text_editor::Content::with_text(text);
        self.problems = check(text);
    }

    /// Performs `action`; whether it changed the text (the problems are checked again then).
    fn perform(
        &mut self,
        action: text_editor::Action,
        check: fn(&str) -> Vec<(usize, &'static str)>,
    ) -> bool {
        let edit = action.is_edit();
        self.content.perform(action);
        if edit {
            self.problems = check(&self.content.text());
        }
        edit
    }
}

fn item_problems(text: &str, hosts: bool) -> Vec<(usize, &'static str)> {
    workspaces::items_from_text(text, hosts)
        .1
        .into_iter()
        .map(|(line, problem): (usize, ItemProblem)| (line, problem.message()))
        .collect()
}

fn host_problems(text: &str) -> Vec<(usize, &'static str)> {
    item_problems(text, true)
}

fn name_problems(text: &str) -> Vec<(usize, &'static str)> {
    item_problems(text, false)
}

fn env_problems(text: &str) -> Vec<(usize, &'static str)> {
    profiles::env_from_text(text)
        .1
        .into_iter()
        .map(|(line, problem)| (line, problem.message()))
        .collect()
}

#[derive(Default)]
pub struct State {
    /// The workspace being edited: an index into the list.
    pub selected: Option<usize>,
    /// The name of that workspace as the fields were filled (names are unique): pending edits go
    /// to the workspace of this name, even when the list changed meanwhile.
    editing: Option<String>,
    pub name: String,
    hosts: Lines,
    host_lists: Lines,
    snippets: Lines,
    env: Lines,
    edited: Edited,
    /// When the text edits are applied.
    pub save: SaveTimer,
    pub confirm_delete: bool,
    /// "New workspace" found the list full.
    full: bool,
    /// Where the box of a long list is scrolled to.
    pub list_view: listwindow::View,
}

impl State {
    pub fn new() -> Self {
        Self::default()
    }

    /// The list box's id and the offset that shows the selected workspace, if it is out of
    /// view in a list of `count`.
    pub fn reveal(&self, count: usize) -> Option<(&'static str, f32)> {
        let pitch = dim::menu_row_height() + dim::space_xs();
        listwindow::reveal(self.list_view, count, self.selected?, pitch).map(|y| (LIST_ID, y))
    }

    /// The page is shown: select the first workspace and fill the fields.
    pub fn open(&mut self, settings: &Settings) {
        self.selected = (!settings.workspaces.list.is_empty()).then_some(0);
        self.full = false;
        self.load(settings);
    }

    /// Selects the workspace at `index` (one that was just saved, to be named).
    pub fn select(&mut self, index: usize, settings: &Settings) {
        self.selected = (index < settings.workspaces.list.len()).then_some(index);
        self.load(settings);
    }

    /// Fills the fields from the selected workspace.
    fn load(&mut self, settings: &Settings) {
        let space = self
            .selected
            .and_then(|index| settings.workspaces.list.get(index));
        self.editing = space.map(|space| space.name.clone());
        let empty = Workspace::default();
        let space = space.unwrap_or(&empty);
        self.name = space.name.clone();
        self.hosts
            .load(&workspaces::items_to_text(&space.hosts), host_problems);
        self.host_lists
            .load(&workspaces::items_to_text(&space.host_lists), name_problems);
        self.snippets
            .load(&workspaces::items_to_text(&space.snippets), name_problems);
        self.env
            .load(&profiles::env_to_text(&space.env), env_problems);
        self.edited = Edited::default();
        self.save.clear();
        self.confirm_delete = false;
    }

    /// Where the edited workspace is in `settings`.
    fn position(&self, settings: &Settings) -> Option<usize> {
        let name = self.editing.as_deref()?;
        settings
            .workspaces
            .list
            .iter()
            .position(|space| space.name == name)
    }

    /// The workspaces file changed from outside: show it unless the user is typing (then the
    /// selection follows the workspace being edited; if it is gone, so is the edit).
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        if self.save.pending() {
            match self.position(settings) {
                Some(index) => {
                    self.selected = Some(index);
                    return;
                }
                None => self.selected = None,
            }
        }
        self.selected = clamp_selected(self.selected, settings.workspaces.list.len());
        self.load(settings);
    }

    /// The settings with the pending text edits, if there are any (and they change something).
    pub fn flush(&mut self, current: &Settings) -> Option<Settings> {
        if !self.save.take() {
            return None;
        }
        let edited = std::mem::take(&mut self.edited);
        let index = self.position(current)?;
        self.selected = Some(index);
        let mut settings = current.clone();
        let list = &mut settings.workspaces;
        if edited.name {
            // A name that cannot be used is not applied (the section shows why).
            let _ = list.rename(index, &self.name);
        }
        let space = &mut list.list[index];
        // Text with a line that cannot be used is not applied (the section shows the lines).
        let items = |lines: &Lines, hosts: bool| {
            let (items, problems) = workspaces::items_from_text(&lines.content.text(), hosts);
            problems.is_empty().then_some(items)
        };
        if edited.hosts {
            if let Some(items) = items(&self.hosts, true) {
                space.hosts = items;
            }
        }
        if edited.host_lists {
            if let Some(items) = items(&self.host_lists, false) {
                space.host_lists = items;
            }
        }
        if edited.snippets {
            if let Some(items) = items(&self.snippets, false) {
                space.snippets = items;
            }
        }
        if edited.env {
            let (pairs, problems) = profiles::env_from_text(&self.env.content.text());
            if problems.is_empty() {
                space.env = pairs;
            }
        }
        // A rename was applied: later edits belong to the new name.
        self.editing = Some(space.name.clone());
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

    /// Handles a section message; returns new settings to apply, if any.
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
                let added = settings.workspaces.add(Workspace {
                    name: tr("Workspace").to_owned(),
                    ..Workspace::default()
                });
                self.full = added.is_none();
                if added.is_some() {
                    self.selected = added;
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
                    settings.workspaces.remove(index);
                    // The workspace that moved up takes its place, else the one before.
                    self.selected = after_remove(index, settings.workspaces.list.len());
                    self.full = false;
                }
                self.load(&settings);
                (settings != *current).then_some(settings)
            }
            Msg::Name(text) => {
                self.name = text;
                self.edit(|edited| edited.name = true);
                None
            }
            // After the pending edits, so it changes the workspace as it is called now.
            Msg::Layout(choice) => {
                let mut settings = self.base(current);
                let layout = match choice {
                    0 => Some(String::new()),
                    MISSING_LAYOUT => None,
                    index => settings
                        .layouts
                        .list
                        .get(index - 1)
                        .map(|layout| layout.name.clone()),
                };
                if let (Some(layout), Some(index)) = (layout, self.position(&settings)) {
                    settings.workspaces.list[index].layout = layout;
                }
                (settings != *current).then_some(settings)
            }
            Msg::Hosts(action) => {
                if self.hosts.perform(action, host_problems) {
                    self.edit(|edited| edited.hosts = true);
                }
                None
            }
            Msg::HostLists(action) => {
                if self.host_lists.perform(action, name_problems) {
                    self.edit(|edited| edited.host_lists = true);
                }
                None
            }
            Msg::Snippets(action) => {
                if self.snippets.perform(action, name_problems) {
                    self.edit(|edited| edited.snippets = true);
                }
                None
            }
            Msg::Env(action) => {
                if self.env.perform(action, env_problems) {
                    self.edit(|edited| edited.env = true);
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
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn msg(msg: Msg) -> Message {
    Message::Workspaces(msg)
}

fn action_button<'a>(
    label: &'static str,
    on_press: Option<Msg>,
    kind: ButtonKind,
) -> Element<'a, Message> {
    button_of(tr(label), kind, on_press.map(msg))
}

/// The sections, appended to the "Layouts" page.
pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Vec<Element<'a, Message>> {
    let mut sections = vec![list_section(state, &settings.workspaces)];
    if let Some((index, space)) = state.selected.and_then(|index| {
        settings
            .workspaces
            .list
            .get(index)
            .map(|space| (index, space))
    }) {
        sections.push(editor_section(state, settings, index, space));
    }
    sections
}

fn list_section<'a>(state: &'a State, list: &'a Workspaces) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if list.list.is_empty() {
        rows.push(muted(
            tr("No workspaces yet. Add one here or use “Save current as workspace…” in the command palette (Ctrl+Shift+P).").to_owned(),
        ));
    }
    if state.full {
        rows.push(error_hint(workspaces::full_text()));
    }
    let group = focus::new_group();
    let shown = listwindow::page_list(
        LIST_ID,
        list.list.len(),
        state.list_view,
        dim::menu_row_height(),
        dim::space_xs(),
        |index| {
            let space = &list.list[index];
            list_row(
                group,
                msg(Msg::Select(index)),
                space.name.clone(),
                None,
                space.summary(),
                state.selected == Some(index),
            )
        },
        |index| list_row_stop(group, msg(Msg::Select(index))),
        |view| msg(Msg::ListScrolled(view)),
    );
    let selected = state.selected.filter(|index| *index < list.list.len());
    let delete: Element<'a, Message> = if state.confirm_delete {
        confirm_row(
            tr("Delete this workspace?"),
            msg(Msg::DeleteCancel),
            tr("Delete"),
            msg(Msg::DeleteConfirm),
        )
    } else {
        action_button("Delete", selected.map(|_| Msg::Delete), ButtonKind::Danger)
    };
    let buttons = row![
        action_button("New workspace", Some(Msg::Add), ButtonKind::Secondary),
        space::horizontal(),
        delete
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    let hint = muted(
        tr("A workspace opens its layout next to the tabs there are, puts its hosts into the “Open hosts” dialog (nothing connects before you press Open), offers only its snippets and gives new local shells its environment variables. Switch with Ctrl+Shift+Alt+W.").to_owned(),
    );
    section(
        Some(tr("Workspaces")),
        vec![
            column![hint, column(rows).spacing(dim::space_xs()), shown, buttons]
                .spacing(dim::space_m())
                .into(),
        ],
    )
}

/// A one-per-line editor with its title, hint and problems.
fn lines_block<'a>(
    title: &'static str,
    hint: &'static str,
    id: &'static str,
    placeholder: &'static str,
    lines: &'a Lines,
    on_action: fn(text_editor::Action) -> Msg,
) -> Element<'a, Message> {
    let mut block = column![
        text(tr(title)).size(dim::font_ui()),
        note_hint(tr(hint).to_owned()),
        text_area(
            id,
            &lines.content,
            Some(placeholder),
            EDITOR_HEIGHT,
            move |action| { msg(on_action(action)) }
        ),
    ]
    .spacing(dim::space_s());
    for (line, problem) in lines.problems.iter().take(5) {
        block = block.push(error_hint(fill(
            tr("Line {line}: {problem}."),
            &[("line", &line.to_string()), ("problem", problem)],
        )));
    }
    if lines.problems.len() > 5 {
        block = block.push(error_hint(tr("…and more.").to_owned()));
    }
    if !lines.problems.is_empty() {
        block = block.push(muted(
            tr("The list is applied once every line is valid.").to_owned(),
        ));
    }
    block.into()
}

fn editor_section<'a>(
    state: &'a State,
    settings: &'a Settings,
    index: usize,
    space: &'a Workspace,
) -> Element<'a, Message> {
    let width = Length::Fixed(dim::scaled(FIELD_WIDTH));
    let mut rows: Vec<Element<'a, Message>> = vec![setting(
        tr("Name").to_owned(),
        Some(tr("Shown in the palette. Must be different from the other names.").to_owned()),
        field(
            NAME_FIELD,
            tr("e.g. Lab"),
            &state.name,
            |text| msg(Msg::Name(text)),
            width,
        ),
    )];
    if let Some(problem) = name_problem(state, &settings.workspaces, index) {
        rows.push(error_hint(problem.message().to_owned()));
    }
    // The layout choice: "None", the saved layouts, and a layout that is gone (kept until changed).
    let mut options = vec![(0, tr("None").to_owned())];
    options.extend(
        settings
            .layouts
            .list
            .iter()
            .enumerate()
            .map(|(index, layout)| (index + 1, layout.name.clone())),
    );
    let chosen = if space.layout.is_empty() {
        0
    } else {
        match settings.layouts.get(&space.layout) {
            Some(layout) => settings
                .layouts
                .list
                .iter()
                .position(|known| known.id == layout.id)
                .map_or(0, |index| index + 1),
            None => {
                options.push((MISSING_LAYOUT, space.layout.clone()));
                MISSING_LAYOUT
            }
        }
    };
    rows.push(setting(
        tr("Layout").to_owned(),
        Some(
            tr("Its tabs open next to the ones there are when you switch to the workspace.")
                .to_owned(),
        ),
        choice_pick(
            options,
            chosen,
            |choice| msg(Msg::Layout(choice)),
            FIELD_WIDTH,
        ),
    ));
    if chosen == MISSING_LAYOUT {
        rows.push(error_hint(fill(
            tr("The layout “{name}” no longer exists."),
            &[("name", &crate::palette_entries::plain(&space.layout))],
        )));
    }
    rows.push(lines_block(
        "Hosts",
        "One host or user@host per line. They fill the “Open hosts” dialog; nothing connects before you press Open.",
        "workspace-hosts",
        "web01",
        &state.hosts,
        Msg::Hosts,
    ));
    rows.push(lines_block(
        "Host lists",
        "One host list name per line; their hosts join the ones above.",
        "workspace-host-lists",
        "Lab",
        &state.host_lists,
        Msg::HostLists,
    ));
    rows.push(lines_block(
        "Snippets",
        "One snippet name per line: only these are offered while the workspace is active. Empty: all snippets.",
        "workspace-snippets",
        "Disk usage",
        &state.snippets,
        Msg::Snippets,
    ));
    let unknown = space
        .snippets
        .iter()
        .filter(|name| settings.snippets.get(name).is_none())
        .count();
    if unknown > 0 {
        rows.push(muted(count_text(
            unknown,
            "1 snippet named here does not exist.",
            "{count} snippets named here do not exist.",
        )));
    }
    rows.push(lines_block(
        "Environment variables",
        "One NAME=value per line, for new local shells started while the workspace is active. Plain text: do not store secrets here.",
        "workspace-env",
        "KUBECONFIG=~/.kube/lab",
        &state.env,
        Msg::Env,
    ));
    let title = fill(tr("Workspace “{name}”"), &[("name", &space.name)]);
    section(Some(&title), rows)
}

/// Why the name in the field cannot be applied, if it cannot.
fn name_problem(state: &State, list: &Workspaces, index: usize) -> Option<workspaces::NameProblem> {
    let Some(name) = workspaces::sanitize_name(&state.name) else {
        return Some(workspaces::NameProblem::Empty);
    };
    list.name_taken(&name, Some(index))
        .then_some(workspaces::NameProblem::Taken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layouts::SavedLayout;

    fn settings_with(names: &[&str]) -> Settings {
        let mut settings = Settings::default();
        settings.workspaces.list = names
            .iter()
            .map(|name| Workspace {
                name: (*name).to_owned(),
                ..Workspace::default()
            })
            .collect();
        settings
    }

    fn typed(text: &str) -> [text_editor::Action; 3] {
        use iced::widget::text_editor::{Action, Edit};
        [
            Action::SelectAll,
            Action::Edit(Edit::Delete),
            Action::Edit(Edit::Paste(std::sync::Arc::new(text.into()))),
        ]
    }

    fn type_into(
        state: &mut State,
        settings: &Settings,
        text: &str,
        to: fn(text_editor::Action) -> Msg,
    ) {
        for action in typed(text) {
            assert_eq!(state.update(to(action), settings), None);
        }
    }

    #[test]
    fn new_workspaces_get_a_free_name_and_are_selected() {
        let mut state = State::new();
        let mut settings = Settings::default();
        state.open(&settings);
        assert_eq!(state.selected, None);
        settings = state.update(Msg::Add, &settings).unwrap();
        settings = state.update(Msg::Add, &settings).unwrap();
        let names: Vec<&str> = settings
            .workspaces
            .list
            .iter()
            .map(|space| space.name.as_str())
            .collect();
        assert_eq!(names, ["Workspace", "Workspace 2"]);
        assert_eq!(
            (state.selected, state.name.as_str()),
            (Some(1), "Workspace 2")
        );
        // A full list adds nothing and says so.
        let mut full = settings_with(&[]);
        full.workspaces.list = (0..workspaces::MAX_WORKSPACES)
            .map(|index| Workspace {
                name: format!("W{index}"),
                ..Workspace::default()
            })
            .collect();
        assert_eq!(state.update(Msg::Add, &full), None);
        assert!(state.full);
    }

    #[test]
    fn deleting_asks_first() {
        let mut state = State::new();
        let mut settings = settings_with(&["Lab", "Prod", "Home"]);
        state.open(&settings);
        state.select(1, &settings);
        assert_eq!(state.update(Msg::DeleteConfirm, &settings), None);
        assert_eq!(state.update(Msg::Delete, &settings), None);
        assert_eq!(state.update(Msg::DeleteCancel, &settings), None);
        assert!(!state.confirm_delete);
        let _ = state.update(Msg::Delete, &settings);
        settings = state.update(Msg::DeleteConfirm, &settings).unwrap();
        assert_eq!(settings.workspaces.list.len(), 2);
        assert_eq!((state.selected, state.name.as_str()), (Some(1), "Home"));
    }

    #[test]
    fn names_and_lines_with_problems_are_not_applied() {
        let mut state = State::new();
        let mut settings = settings_with(&["Lab", "Prod"]);
        state.open(&settings);
        for bad in ["prod", "", "  "] {
            let _ = state.update(Msg::Name(bad.into()), &settings);
            assert_eq!(state.flush(&settings), None, "{bad:?}");
        }
        type_into(&mut state, &settings, "web1\n-oProxyCommand=x", Msg::Hosts);
        type_into(&mut state, &settings, "A=1\nLD_PRELOAD=/x.so", Msg::Env);
        assert_eq!(state.flush(&settings), None, "nothing usable");
        assert_eq!(state.hosts.problems.len(), 1);
        assert_eq!(state.env.problems.len(), 1);
        // Fixed, everything is applied after the pause.
        let _ = state.update(Msg::Name("Lab west".into()), &settings);
        type_into(&mut state, &settings, "web1\nroot@db.lab", Msg::Hosts);
        type_into(&mut state, &settings, "Lab hosts", Msg::HostLists);
        type_into(&mut state, &settings, "Disk usage", Msg::Snippets);
        type_into(&mut state, &settings, "KUBECONFIG=/k\nSTAGE=lab", Msg::Env);
        assert!(state.save.pending());
        settings = state.flush(&settings).unwrap();
        let space = &settings.workspaces.list[0];
        assert_eq!(space.name, "Lab west");
        assert_eq!(space.hosts, ["web1", "root@db.lab"]);
        assert_eq!(space.host_lists, ["Lab hosts"]);
        assert_eq!(space.snippets, ["Disk usage"]);
        assert_eq!(
            space.env,
            [
                ("KUBECONFIG".to_owned(), "/k".to_owned()),
                ("STAGE".into(), "lab".into())
            ]
        );
        assert_eq!(state.flush(&settings), None, "nothing is pending any more");
    }

    #[test]
    fn the_layout_is_chosen_from_the_saved_ones() {
        let mut state = State::new();
        let mut settings = settings_with(&["Lab"]);
        settings.layouts.list = vec![
            SavedLayout::new("Ops".into(), 0, Vec::new()),
            SavedLayout::new("Dev".into(), 0, Vec::new()),
        ];
        state.open(&settings);
        settings = state.update(Msg::Layout(2), &settings).unwrap();
        assert_eq!(settings.workspaces.list[0].layout, "Dev");
        // A layout that is gone stays until another one is chosen.
        settings.workspaces.list[0].layout = "Gone".into();
        assert_eq!(state.update(Msg::Layout(MISSING_LAYOUT), &settings), None);
        settings = state.update(Msg::Layout(0), &settings).unwrap();
        assert!(settings.workspaces.list[0].layout.is_empty());
        assert_eq!(state.update(Msg::Layout(9), &settings), None);
    }

    #[test]
    fn the_sections_build_in_every_state() {
        let mut settings = settings_with(&["Lab", "Prod"]);
        settings.layouts.list = vec![SavedLayout::new("Ops".into(), 0, Vec::new())];
        settings.workspaces.list[0].layout = "Gone".into();
        settings.workspaces.list[0].snippets = vec!["Nowhere".into()];
        settings.workspaces.list[1].layout = "Ops".into();
        let mut state = State::new();
        assert_eq!(view(&state, &Settings::default()).len(), 1);
        for selected in [0, 1] {
            state.open(&settings);
            state.select(selected, &settings);
            assert_eq!(view(&state, &settings).len(), 2);
        }
        let _ = state.update(Msg::Name("lab".into()), &settings);
        type_into(&mut state, &settings, "a\nb\nc\nd\ne\nf\ng", Msg::Env);
        state.confirm_delete = true;
        state.full = true;
        assert_eq!(view(&state, &settings).len(), 2);
    }

    #[test]
    fn a_reload_keeps_the_selection_and_a_pending_edit() {
        let mut state = State::new();
        let settings = settings_with(&["Lab", "Prod", "Home"]);
        state.open(&settings);
        state.select(1, &settings);
        let _ = state.update(Msg::Name("Production".into()), &settings);
        // Another window deleted "Lab" meanwhile.
        let reloaded = settings_with(&["Prod", "Home"]);
        state.settings_reloaded(&reloaded);
        assert_eq!(
            state.selected,
            Some(0),
            "the selection follows the workspace"
        );
        let renamed = state.flush(&reloaded).expect("the edit is applied");
        assert_eq!(renamed.workspaces.list[0].name, "Production");
        // Without a pending edit a reload shows the file.
        let mut outside = renamed.clone();
        outside.workspaces.list[0].name = "Outside".into();
        state.settings_reloaded(&outside);
        assert_eq!(state.name, "Outside");
        state.settings_reloaded(&settings_with(&[]));
        assert_eq!(state.selected, None);
    }
}
