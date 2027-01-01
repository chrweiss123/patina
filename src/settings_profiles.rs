// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Profiles" page of the settings dialog: the list of profiles and the editor of
//! the selected one.
//!
//! Adding, duplicating, deleting, choosing the default and the colour scheme apply at
//! once, like the toggles on the other pages. The free text fields (name, shell,
//! arguments, start directory, variables) are applied after a pause in typing, when
//! another profile or page is chosen and when the dialog closes, so the config file
//! is not rewritten on every keystroke. A field whose text cannot be used (an unclosed
//! quote, a bad variable name) is not applied; the page says why, below the field.

use crate::present_view::text;
use std::time::Instant;

use iced::widget::{column, container, row, space, text_editor};
use iced::{Element, Length, Subscription};

use crate::config::Settings;
use crate::focus;
use crate::i18n::{fill, tr};
use crate::profiles::{self, Profile, Profiles};
use crate::settings_pages::{
    advanced, after_remove, button_of, clamp_selected, confirm_row, error_hint, field, list_row,
    muted, note_hint, page, profile_scheme_pick, section, setting, text_area, SaveTimer,
};
use crate::settings_ui::{Category, Change, Message};
use crate::theme::{dim, ButtonKind};

const FIELD_WIDTH: f32 = 260.0;
const ENV_HEIGHT: f32 = 110.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// A row of the list (`None`: the built-in profile).
    Select(Option<usize>),
    Add,
    Duplicate,
    Delete,
    DeleteConfirm,
    DeleteCancel,
    SetDefault,
    Name(String),
    Shell(String),
    Args(String),
    Cwd(String),
    Env(text_editor::Action),
    /// Timer while a text edit waits to be applied.
    Tick(Instant),
}

/// Which text fields hold edits that are not applied yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Edited {
    name: bool,
    shell: bool,
    args: bool,
    cwd: bool,
    env: bool,
}

#[cfg(test)]
impl Edited {
    fn any(self) -> bool {
        self.name || self.shell || self.args || self.cwd || self.env
    }
}

pub struct State {
    /// The profile being edited: an index into the list; `None`: the built-in profile.
    pub selected: Option<usize>,
    /// The name of that profile as the fields were filled (names are unique). Pending edits
    /// are applied to the profile of this name, not to whatever sits at `selected` after the
    /// config was reloaded from outside.
    editing: Option<String>,
    pub name: String,
    pub shell: String,
    pub args: String,
    pub cwd: String,
    pub env: text_editor::Content,
    /// The lines of `env` that cannot be used, checked after every change of its text.
    env_problems: Vec<profiles::LineProblem>,
    edited: Edited,
    /// When the text edits are applied.
    pub save: SaveTimer,
    /// Whether the shell and the start directory exist (looked up when typed, not on every redraw).
    shell_found: bool,
    cwd_found: bool,
    pub confirm_delete: bool,
}

impl State {
    pub fn new() -> Self {
        Self {
            selected: None,
            editing: None,
            name: String::new(),
            shell: String::new(),
            args: String::new(),
            cwd: String::new(),
            env: text_editor::Content::new(),
            env_problems: Vec::new(),
            edited: Edited::default(),
            save: SaveTimer::default(),
            shell_found: true,
            cwd_found: true,
            confirm_delete: false,
        }
    }

    /// The page is shown: select the default profile (or the first one) and fill the fields.
    pub fn open(&mut self, settings: &Settings) {
        let list = &settings.profiles;
        self.selected = list
            .default_profile()
            .and_then(|profile| list.list.iter().position(|p| p.name == profile.name))
            .or(if list.list.is_empty() { None } else { Some(0) });
        self.load(settings);
    }

    /// Fills the fields from the selected profile.
    fn load(&mut self, settings: &Settings) {
        let profile = self
            .selected
            .and_then(|index| settings.profiles.list.get(index));
        self.editing = profile.map(|profile| profile.name.clone());
        let empty = Profile::default();
        let profile = profile.unwrap_or(&empty);
        self.name = profile.name.clone();
        self.shell = profile.shell.clone();
        self.args = profiles::join_args(&profile.args);
        self.cwd = profile.cwd.clone();
        self.env = text_editor::Content::with_text(&profiles::env_to_text(&profile.env));
        self.check_env();
        self.edited = Edited::default();
        self.save.clear();
        self.confirm_delete = false;
        self.check_paths();
    }

    fn check_env(&mut self) {
        self.env_problems = profiles::env_from_text(&self.env.text()).1;
    }

    fn check_paths(&mut self) {
        let host = profiles::System;
        self.shell_found =
            self.shell.trim().is_empty() || profiles::shell_usable(self.shell.trim(), &host);
        self.cwd_found = self.cwd.trim().is_empty() || profiles::cwd_usable(self.cwd.trim(), &host);
    }

    /// The config file changed from outside: show it unless the user is typing. While an
    /// edit waits, the selection follows the edited profile to its new place; if that profile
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
        self.selected = clamp_selected(self.selected, settings.profiles.list.len());
        self.load(settings);
    }

    /// Where the edited profile is in `settings`.
    fn position(&self, settings: &Settings) -> Option<usize> {
        let name = self.editing.as_deref()?;
        settings
            .profiles
            .list
            .iter()
            .position(|profile| profile.name == name)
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
        let list = &mut settings.profiles;
        if edited.name {
            // A name that cannot be used is not applied (the page shows why).
            let old = list.list[index].name.clone();
            if list.rename(index, &self.name).is_ok() {
                // Snippets meant for the profile and the panes of saved layouts follow its
                // new name.
                let new = list.list[index].name.clone();
                settings.snippets.rename_profile(&old, &new);
                crate::layouts::rename_profile(&mut settings.layouts.list, &old, &new);
            }
        }
        let list = &mut settings.profiles;
        let profile = &mut list.list[index];
        if edited.shell && path_ok(self.shell.trim()) {
            profile.shell = self.shell.trim().to_owned();
        }
        if edited.args {
            if let Ok(args) = parse_args(&self.args) {
                profile.args = args;
            }
        }
        if edited.cwd && path_ok(self.cwd.trim()) {
            profile.cwd = self.cwd.trim().to_owned();
        }
        if edited.env {
            let (pairs, problems) = profiles::env_from_text(&self.env.text());
            if problems.is_empty() {
                profile.env = pairs;
            }
        }
        // A rename was applied: later edits belong to the new name.
        self.editing = Some(profile.name.clone());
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

    /// Handles a page message; returns new settings to apply, if any.
    pub fn update(&mut self, msg: Msg, current: &Settings) -> Option<Settings> {
        match msg {
            Msg::Select(index) => {
                let flushed = self.flush(current);
                self.selected = index;
                self.load(flushed.as_ref().unwrap_or(current));
                flushed
            }
            Msg::Add => {
                let mut settings = self.base(current);
                let added = settings.profiles.add_new();
                if added.is_some() {
                    self.selected = added;
                }
                self.load(&settings);
                (settings != *current).then_some(settings)
            }
            Msg::Duplicate => {
                let mut settings = self.base(current);
                if let Some(copy) = self
                    .selected
                    .and_then(|index| settings.profiles.duplicate(index))
                {
                    self.selected = Some(copy);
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
                    settings.profiles.remove(index);
                    // The profile that moved up takes its place, else the one before; none left: the built-in one.
                    self.selected = after_remove(index, settings.profiles.list.len());
                }
                self.load(&settings);
                (settings != *current).then_some(settings)
            }
            Msg::SetDefault => {
                let mut settings = self.base(current);
                settings.profiles.set_default(self.selected);
                self.load(&settings);
                (settings != *current).then_some(settings)
            }
            Msg::Name(text) => {
                self.name = text;
                self.edit(|edited| edited.name = true);
                None
            }
            Msg::Shell(text) => {
                self.shell = text;
                self.check_paths();
                self.edit(|edited| edited.shell = true);
                None
            }
            Msg::Args(text) => {
                self.args = text;
                self.edit(|edited| edited.args = true);
                None
            }
            Msg::Cwd(text) => {
                self.cwd = text;
                self.check_paths();
                self.edit(|edited| edited.cwd = true);
                None
            }
            Msg::Env(action) => {
                let edit = action.is_edit();
                self.env.perform(action);
                if edit {
                    self.check_env();
                    self.edit(|edited| edited.env = true);
                }
                None
            }
            Msg::Tick(now) if self.save.due(now) => self.flush(current),
            Msg::Tick(_) => None,
        }
    }

    /// Whether any text edit is waiting.
    #[cfg(test)]
    pub fn has_pending(&self) -> bool {
        self.edited.any()
    }
}

/// A shell path or directory the config file can hold.
fn path_ok(text: &str) -> bool {
    text.chars().count() <= profiles::MAX_PATH_CHARS && !text.chars().any(char::is_control)
}

/// The argument field's text as a list; `Err` carries the text to show.
pub fn parse_args(text: &str) -> Result<Vec<String>, String> {
    let args = profiles::split_args(text).map_err(|problem| problem.message().to_owned())?;
    if args.len() > profiles::MAX_ARGS {
        return Err(fill(
            tr("At most {count} arguments."),
            &[("count", &profiles::MAX_ARGS.to_string())],
        ));
    }
    if args.iter().any(|arg| !profiles::arg_ok(arg)) {
        return Err(tr("An argument is too long or contains a control character.").to_owned());
    }
    Ok(args)
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn msg(msg: Msg) -> Message {
    Message::Profiles(msg)
}

fn action_button<'a>(
    label: &'static str,
    on_press: Option<Msg>,
    kind: ButtonKind,
) -> Element<'a, Message> {
    button_of(tr(label), kind, on_press.map(msg))
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let mut sections = vec![list_section(state, settings)];
    sections.push(
        match state.selected.and_then(|index| {
            settings
                .profiles
                .list
                .get(index)
                .map(|profile| (index, profile))
        }) {
            Some((index, profile)) => editor_section(state, &settings.profiles, index, profile),
            None => builtin_section(&settings.profiles),
        },
    );
    if let Some(profile) = state
        .selected
        .and_then(|index| settings.profiles.list.get(index))
    {
        sections.push(advanced(Category::Profiles, changed(profile), || {
            vec![section(Some(tr("More options")), advanced_rows(state))]
        }));
    }
    page(sections)
}

/// How many options of the editor's "Advanced" block are set for `profile`.
pub(crate) fn changed(profile: &Profile) -> usize {
    usize::from(!profile.args.is_empty()) + usize::from(!profile.env.is_empty())
}

/// The rarely needed fields of a profile: arguments and environment variables.
fn advanced_rows(state: &State) -> Vec<Element<'_, Message>> {
    let width = Length::Fixed(dim::scaled(FIELD_WIDTH));
    let mut rows: Vec<Element<'_, Message>> = vec![setting(
        tr("Arguments").to_owned(),
        Some(tr("Separated by spaces; use quotes for spaces. Nothing is expanded. With arguments the shell starts exactly as given, without the shell integration.").to_owned()),
        field("profile-args", "-l", &state.args, |text| msg(Msg::Args(text)), width),
    )];
    if let Err(problem) = parse_args(&state.args) {
        rows.push(error_hint(problem));
    }
    let problems = &state.env_problems;
    let mut env = column![
        text(tr("Environment variables")).size(dim::font_ui()),
        note_hint(tr("One NAME=value per line. Do not put secrets here — they are stored in plain text in the config file.").to_owned()),
        text_area("profile-env", &state.env, Some("EDITOR=vim"), ENV_HEIGHT, |action| msg(
            Msg::Env(action)
        )),
    ]
    .spacing(dim::space_s());
    for (line, problem) in problems.iter().take(5) {
        env = env.push(error_hint(fill(
            tr("Line {line}: {problem}."),
            &[("line", &line.to_string()), ("problem", problem.message())],
        )));
    }
    if problems.len() > 5 {
        env = env.push(error_hint(tr("…and more.").to_owned()));
    }
    if !problems.is_empty() {
        env = env.push(muted(
            tr("The variables are applied once every line is valid.").to_owned(),
        ));
    }
    rows.push(container(env).padding([dim::space_l(), 0.0]).into());
    rows
}

fn list_section<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let profiles = &settings.profiles;
    let default = profiles.default_name();
    let group = focus::new_group();
    let badge = |is_default: bool| is_default.then(|| tr("default"));
    let mut rows: Vec<Element<'a, Message>> = vec![list_row(
        group,
        msg(Msg::Select(None)),
        profiles::builtin_label().to_owned(),
        badge(default == profiles::BUILTIN_NAME),
        tr("Your usual shell").to_owned(),
        state.selected.is_none(),
    )];
    for (index, profile) in profiles.list.iter().enumerate() {
        let detail = if profile.shell.is_empty() {
            tr("Your usual shell").to_owned()
        } else {
            profile.shell.clone()
        };
        rows.push(list_row(
            group,
            msg(Msg::Select(Some(index))),
            profile.name.clone(),
            badge(profile.name == default),
            detail,
            state.selected == Some(index),
        ));
    }
    let can_edit = state.selected.is_some();
    let can_add = profiles.list.len() < profiles::MAX_PROFILES;
    let delete: Element<'a, Message> = if state.confirm_delete {
        confirm_row(
            tr("Delete this profile?"),
            msg(Msg::DeleteCancel),
            tr("Delete"),
            msg(Msg::DeleteConfirm),
        )
    } else {
        action_button(
            "Delete",
            can_edit.then_some(Msg::Delete),
            ButtonKind::Danger,
        )
    };
    let buttons = row![
        action_button(
            "New profile",
            can_add.then_some(Msg::Add),
            ButtonKind::Secondary
        ),
        action_button(
            "Duplicate",
            (can_edit && can_add).then_some(Msg::Duplicate),
            ButtonKind::Secondary
        ),
        space::horizontal(),
        delete,
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    let hint = muted(
        tr("New tabs use the default profile; the arrow next to + opens a tab with another one. Profiles are stored in the config file.")
            .to_owned(),
    );
    section(
        Some(tr("Profiles")),
        vec![
            column![hint, column(rows).spacing(dim::space_xs()), buttons]
                .spacing(dim::space_m())
                .into(),
        ],
    )
}

/// What to show for the built-in profile: it cannot be edited, only made the default.
fn builtin_section<'a>(profiles: &'a Profiles) -> Element<'a, Message> {
    let is_default = profiles.default_profile().is_none();
    section(
        Some(profiles::builtin_label()),
        vec![
            muted(tr("The built-in profile starts your usual shell as Patina always did. It cannot be changed or deleted.").to_owned()),
            row![space::horizontal(), action_button("Use for new tabs", (!is_default).then_some(Msg::SetDefault), ButtonKind::Primary)].into(),
        ],
    )
}

fn editor_section<'a>(
    state: &'a State,
    profiles: &'a Profiles,
    index: usize,
    profile: &'a Profile,
) -> Element<'a, Message> {
    let width = Length::Fixed(dim::scaled(FIELD_WIDTH));
    let is_default = profiles.default == profile.name;

    // Name.
    let mut rows: Vec<Element<'a, Message>> = vec![setting(
        tr("Name").to_owned(),
        None,
        field(
            "profile-name",
            tr("e.g. Work"),
            &state.name,
            |text| msg(Msg::Name(text)),
            width,
        ),
    )];
    if let Some(problem) = name_problem(state, profiles, index) {
        rows.push(error_hint(problem.message().to_owned()));
    }
    rows.push(muted(
        tr("Name and color scheme apply to open panes at once; shell, arguments, start directory and variables to new panes.")
            .to_owned(),
    ));

    // Shell (arguments and variables are in the "Advanced" block below).
    rows.push(setting(
        tr("Shell").to_owned(),
        Some(tr("A program name or an absolute path. Empty: your usual shell.").to_owned()),
        field(
            "profile-shell",
            tr("e.g. /usr/bin/zsh"),
            &state.shell,
            |text| msg(Msg::Shell(text)),
            width,
        ),
    ));
    if !state.shell_found {
        rows.push(error_hint(
            tr("Not found or not executable: your usual shell is started instead.").to_owned(),
        ));
    }

    // Start directory.
    rows.push(setting(
        tr("Start directory").to_owned(),
        Some(tr("An absolute path or one starting with ~/. Empty: the directory of the current pane.").to_owned()),
        field("profile-cwd", "~/projects", &state.cwd, |text| msg(Msg::Cwd(text)), width),
    ));
    let cwd = state.cwd.trim();
    let cwd_usable = cwd.is_empty() || cwd.starts_with('/') || cwd == "~" || cwd.starts_with("~/");
    if !cwd_usable {
        rows.push(error_hint(
            tr("Use an absolute path or one starting with ~/.").to_owned(),
        ));
    } else if !state.cwd_found {
        rows.push(error_hint(
            tr("This directory does not exist: the usual directory is used instead.").to_owned(),
        ));
    }

    // Colour scheme of the terminal area.
    rows.push(setting(
        tr("Color scheme").to_owned(),
        Some(tr("Colors of the terminal text area of its panes. Global: the scheme from Appearance.").to_owned()),
        profile_scheme_pick(profile.scheme, move |scheme| Change::ProfileScheme(index, scheme)),
    ));

    rows.push(
        row![
            space::horizontal(),
            action_button(
                "Use for new tabs",
                (!is_default).then_some(Msg::SetDefault),
                ButtonKind::Primary
            ),
        ]
        .into(),
    );
    let title = fill(tr("Profile “{name}”"), &[("name", &profile.name)]);
    section(Some(&title), rows)
}

/// Why the name in the field cannot be applied, if it cannot.
fn name_problem(state: &State, profiles: &Profiles, index: usize) -> Option<profiles::NameProblem> {
    let name = match profiles::check_name(&state.name) {
        Ok(name) => name,
        Err(problem) => return Some(problem),
    };
    if profiles::is_reserved(&name) {
        return Some(profiles::NameProblem::Reserved);
    }
    profiles
        .name_taken(&name, Some(index))
        .then_some(profiles::NameProblem::Taken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SchemeSetting;
    use crate::keymap::Keymap;
    use crate::settings_ui::{Message as UiMessage, Outcome, State as UiState};

    fn settings_with(names: &[&str]) -> Settings {
        let mut settings = Settings::default();
        for name in names {
            settings.profiles.list.push(Profile {
                name: (*name).to_owned(),
                ..Profile::default()
            });
        }
        settings
    }

    fn type_env(state: &mut State, text: &str, settings: &Settings) {
        use iced::widget::text_editor::{Action, Edit};
        for action in [
            Action::SelectAll,
            Action::Edit(Edit::Delete),
            Action::Edit(Edit::Paste(std::sync::Arc::new(text.into()))),
        ] {
            assert_eq!(state.update(Msg::Env(action), settings), None);
        }
    }

    #[test]
    fn adding_duplicating_and_deleting_keep_the_selection_sensible() {
        let mut state = State::new();
        let mut settings = Settings::default();
        state.open(&settings);
        assert_eq!(state.selected, None, "only the built-in profile exists");
        // Delete and duplicate need a stored profile.
        assert_eq!(state.update(Msg::Delete, &settings), None);
        assert!(!state.confirm_delete);
        assert_eq!(state.update(Msg::Duplicate, &settings), None);

        settings = state.update(Msg::Add, &settings).unwrap();
        assert_eq!(settings.profiles.list.len(), 1);
        assert_eq!(state.selected, Some(0));
        assert_eq!(state.name, "New profile");
        settings = state.update(Msg::Add, &settings).unwrap();
        assert_eq!(state.selected, Some(1));
        assert_eq!(settings.profiles.list[1].name, "New profile 2");
        settings = state.update(Msg::Duplicate, &settings).unwrap();
        assert_eq!(state.selected, Some(2));
        assert_eq!(settings.profiles.list[2].name, "New profile 2 copy");

        // Deleting asks first.
        assert_eq!(state.update(Msg::Delete, &settings), None);
        assert!(state.confirm_delete);
        assert_eq!(state.update(Msg::DeleteCancel, &settings), None);
        assert!(!state.confirm_delete);
        // Without asking nothing is deleted.
        assert_eq!(state.update(Msg::DeleteConfirm, &settings), None);
        let _ = state.update(Msg::Delete, &settings);
        settings = state.update(Msg::DeleteConfirm, &settings).unwrap();
        assert_eq!(settings.profiles.list.len(), 2);
        assert_eq!(state.selected, Some(1), "the one before takes its place");
        // Deleting everything ends at the built-in profile.
        for _ in 0..2 {
            let _ = state.update(Msg::Delete, &settings);
            settings = state.update(Msg::DeleteConfirm, &settings).unwrap();
        }
        assert!(settings.profiles.list.is_empty());
        assert_eq!(state.selected, None);
    }

    #[test]
    fn the_default_can_be_set_and_falls_back_when_the_default_is_deleted() {
        let mut state = State::new();
        let mut settings = settings_with(&["Work", "Play"]);
        state.open(&settings);
        assert_eq!(
            state.selected,
            Some(0),
            "the first profile when the built-in one is the default"
        );
        settings = state
            .update(Msg::Select(Some(1)), &settings)
            .map_or(settings, |s| s);
        settings = state.update(Msg::SetDefault, &settings).unwrap();
        assert_eq!(settings.profiles.default, "Play");
        // Setting it again changes nothing.
        assert_eq!(state.update(Msg::SetDefault, &settings), None);
        // Opening the page selects the default.
        state.open(&settings);
        assert_eq!(state.selected, Some(1));
        // Deleting the default falls back to the built-in profile.
        let _ = state.update(Msg::Delete, &settings);
        settings = state.update(Msg::DeleteConfirm, &settings).unwrap();
        assert_eq!(settings.profiles.default, "");
        assert_eq!(settings.profiles.default_name(), profiles::BUILTIN_NAME);
        // The built-in profile can be chosen as the default again.
        settings = state
            .update(Msg::Select(Some(0)), &settings)
            .map_or(settings, |s| s);
        settings = state.update(Msg::SetDefault, &settings).unwrap();
        assert_eq!(settings.profiles.default, "Work");
        let _ = state.update(Msg::Select(None), &settings);
        let settings = state.update(Msg::SetDefault, &settings).unwrap();
        assert_eq!(settings.profiles.default, "");
    }

    #[test]
    fn a_profile_rename_updates_the_panes_of_saved_layouts() {
        use crate::session_state::testing::Layout as Tree;
        let pane = |profile: Option<&str>| Tree::Pane {
            cwd: None,
            name: None,
            launch: None,
            excluded: false,
            profile: profile.map(str::to_owned),
            agent: None,
            plugin_view: None,
        };
        let mut settings = settings_with(&["Work", "Play"]);
        let tree = Tree::Split {
            axis: crate::session_state::testing::SplitAxis::Vertical,
            ratio: 0.5,
            a: Box::new(pane(Some("work"))),
            b: Box::new(Tree::Split {
                axis: crate::session_state::testing::SplitAxis::Horizontal,
                ratio: 0.5,
                a: Box::new(pane(Some("Play"))),
                b: Box::new(pane(None)),
            }),
        };
        settings.layouts.list.push(crate::layouts::SavedLayout {
            id: crate::layouts::LayoutId::fresh(),
            name: "Day".into(),
            active: 0,
            tabs: vec![crate::layouts::SavedTab {
                options: Default::default(),
                page: crate::session_state::testing::page(tree, 0),
            }],
            windows: Vec::new(),
            shown: Vec::new(),
        });
        let mut state = State::new();
        state.open(&settings);
        let _ = state.update(Msg::Name("Office".into()), &settings);
        let settings = state.flush(&settings).unwrap();
        let mut profiles = Vec::new();
        let tree =
            crate::session_state::testing::Layout::of(&settings.layouts.list[0].tabs[0].page.root);
        let mut stack = vec![&tree];
        while let Some(node) = stack.pop() {
            match node {
                Tree::Split { a, b, .. } => {
                    stack.push(b);
                    stack.push(a);
                }
                Tree::Pane { profile, .. } => profiles.push(profile.clone()),
            }
        }
        assert_eq!(
            profiles,
            [Some("Office".to_owned()), Some("Play".to_owned()), None]
        );
    }

    #[test]
    fn text_fields_apply_on_flush_and_follow_the_rules() {
        let mut state = State::new();
        let mut settings = settings_with(&["Work", "Play"]);
        state.open(&settings);
        // Name: renamed, the default follows.
        settings = state.update(Msg::SetDefault, &settings).unwrap();
        assert_eq!(state.update(Msg::Name("Office".into()), &settings), None);
        assert!(state.save.pending());
        settings = state.flush(&settings).unwrap();
        assert_eq!(settings.profiles.list[0].name, "Office");
        assert_eq!(settings.profiles.default, "Office");
        assert_eq!(state.flush(&settings), None, "nothing is pending any more");

        // A name that is taken, empty or reserved is not applied.
        for bad in ["play", "", "   ", "Default"] {
            let _ = state.update(Msg::Name(bad.into()), &settings);
            assert_eq!(state.flush(&settings), None, "{bad:?}");
        }
        assert!(name_problem(&state, &settings.profiles, 0).is_some());

        // Shell, arguments, directory and variables.
        state.open(&settings);
        let _ = state.update(Msg::Shell("/bin/sh".into()), &settings);
        let _ = state.update(Msg::Args("-l 'a b'".into()), &settings);
        let _ = state.update(Msg::Cwd("/tmp".into()), &settings);
        type_env(&mut state, "FOO=bar\nBAZ=1", &settings);
        settings = state.flush(&settings).unwrap();
        let profile = &settings.profiles.list[0];
        assert_eq!(profile.shell, "/bin/sh");
        assert_eq!(profile.args, ["-l", "a b"]);
        assert_eq!(profile.cwd, "/tmp");
        assert_eq!(
            profile.env,
            [
                ("FOO".to_owned(), "bar".to_owned()),
                ("BAZ".to_owned(), "1".to_owned())
            ]
        );

        // Bad arguments or variables are not applied; the other fields still are.
        let _ = state.update(Msg::Args("-l 'unclosed".into()), &settings);
        let _ = state.update(Msg::Cwd("~/x".into()), &settings);
        type_env(&mut state, "FOO=bar\nLD_PRELOAD=/evil.so", &settings);
        settings = state.flush(&settings).unwrap();
        let profile = &settings.profiles.list[0];
        assert_eq!(profile.args, ["-l", "a b"]);
        assert_eq!(profile.cwd, "~/x");
        assert_eq!(profile.env.len(), 2, "the old variables stay");
        assert!(parse_args("-l 'unclosed").is_err());
        let (_, problems) = profiles::env_from_text(&state.env.text());
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn choosing_another_profile_applies_what_was_typed_first() {
        let mut state = State::new();
        let mut settings = settings_with(&["Work", "Play"]);
        state.open(&settings);
        let _ = state.update(Msg::Shell("/bin/sh".into()), &settings);
        let flushed = state
            .update(Msg::Select(Some(1)), &settings)
            .expect("the edit is handed over");
        assert_eq!(flushed.profiles.list[0].shell, "/bin/sh");
        settings = flushed;
        assert_eq!(state.selected, Some(1));
        assert_eq!(state.shell, "");
        assert!(!state.has_pending());
        // Selecting without edits hands over nothing.
        assert_eq!(state.update(Msg::Select(Some(0)), &settings), None);
        assert_eq!(state.shell, "/bin/sh");
        // A change from outside is shown unless the user is typing.
        let mut changed = settings.clone();
        changed.profiles.list[0].shell = "/bin/bash".into();
        state.settings_reloaded(&changed);
        assert_eq!(state.shell, "/bin/bash");
        let _ = state.update(Msg::Shell("/bin/dash".into()), &changed);
        state.settings_reloaded(&settings);
        assert_eq!(state.shell, "/bin/dash");
        // A list that got shorter does not leave a dangling selection.
        let _ = state.flush(&changed);
        state.selected = Some(1);
        let mut shorter = changed.clone();
        shorter.profiles.list.truncate(1);
        state.settings_reloaded(&shorter);
        assert_eq!(state.selected, Some(0));
        shorter.profiles.list.clear();
        state.settings_reloaded(&shorter);
        assert_eq!(state.selected, None);
    }

    /// The config is reloaded from outside while an edit waits: the edit still goes to the
    /// profile it was typed for, never to the one that now sits at the old position; if that
    /// profile is gone, the edit is dropped.
    #[test]
    fn a_pending_edit_follows_its_profile_through_a_reload() {
        let mut state = State::new();
        let settings = settings_with(&["A", "B", "C"]);
        state.open(&settings);
        let _ = state.update(Msg::Select(Some(1)), &settings);
        let _ = state.update(Msg::Shell("/bin/sh".into()), &settings);
        let _ = state.update(Msg::Name("B2".into()), &settings);
        // A was removed outside.
        let shorter = settings_with(&["B", "C"]);
        state.settings_reloaded(&shorter);
        assert_eq!(state.selected, Some(0));
        assert_eq!(state.shell, "/bin/sh", "the typed text stays");
        let saved = state.flush(&shorter).expect("the edit is applied");
        assert_eq!(saved.profiles.list[0].name, "B2");
        assert_eq!(saved.profiles.list[0].shell, "/bin/sh");
        assert_eq!(
            saved.profiles.list[1], shorter.profiles.list[1],
            "C untouched"
        );
        // After the rename, later edits belong to the new name.
        let _ = state.update(Msg::Args("-l".into()), &saved);
        let again = state.flush(&saved).expect("applied to B2");
        assert_eq!(again.profiles.list[0].args, ["-l"]);

        // The edited profile is gone: the edit is dropped and C keeps its shell.
        let mut state = State::new();
        state.open(&settings);
        let _ = state.update(Msg::Select(Some(1)), &settings);
        let _ = state.update(Msg::Shell("/bin/sh".into()), &settings);
        let without_b = settings_with(&["A", "C"]);
        state.settings_reloaded(&without_b);
        assert_eq!(state.selected, Some(1));
        assert_eq!(state.shell, "", "C is shown as it is");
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
                UiMessage::Select(Category::Profiles),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        settings = apply(&mut ui, UiMessage::Profiles(Msg::Add), &settings);
        assert_eq!(settings.profiles.list.len(), 1);
        // The scheme applies at once; pending text goes along and is not undone.
        assert_eq!(
            ui.update(
                UiMessage::Profiles(Msg::Shell("/bin/sh".into())),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        settings = apply(
            &mut ui,
            UiMessage::Set(Change::ProfileScheme(0, Some(SchemeSetting::PatinaLight))),
            &settings,
        );
        assert_eq!(
            settings.profiles.list[0].scheme,
            Some(SchemeSetting::PatinaLight)
        );
        assert_eq!(settings.profiles.list[0].shell, "/bin/sh");
        assert_eq!(
            Change::ProfileScheme(5, None).applied_to(&settings),
            settings,
            "an index that is gone changes nothing"
        );
        // A timer runs while an edit is pending; leaving the page applies it.
        let _ = ui.update(
            UiMessage::Profiles(Msg::Cwd("/tmp".into())),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(ui.subscription().units(), 1);
        settings = apply(&mut ui, UiMessage::Select(Category::General), &settings);
        assert_eq!(settings.profiles.list[0].cwd, "/tmp");
        assert_eq!(ui.subscription().units(), 0);
        // Closing hands over what is still pending.
        let _ = ui.update(
            UiMessage::Select(Category::Profiles),
            &settings,
            &Keymap::default(),
        );
        let _ = ui.update(
            UiMessage::Profiles(Msg::Args("-l".into())),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(
            ui.finish(&settings)
                .map(|s| s.profiles.list[0].args.clone()),
            Some(vec!["-l".to_owned()])
        );
    }

    #[test]
    fn the_page_builds_in_every_scheme_scales_and_languages() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let mut settings = settings_with(&["Work", "Play"]);
        settings.profiles.list[0].shell = "/nonexistent/shell".into();
        settings.profiles.list[0].env = vec![("A".into(), "b".into())];
        settings.profiles.default = "Play".into();
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            for scheme in crate::schemes::BUILT_IN {
                colors::set_scheme(scheme);
                for scale in [70, 200] {
                    dim::with_ui_scale(scale, || {
                        let mut state = State::new();
                        for selected in [None, Some(0), Some(1)] {
                            state.open(&settings);
                            state.selected = selected;
                            state.load(&settings);
                            crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                        }
                        // With problems showing and the confirmation open.
                        state.selected = Some(0);
                        let _ = state.update(Msg::Name("play".into()), &settings);
                        let _ = state.update(Msg::Args("'x".into()), &settings);
                        let _ = state.update(Msg::Cwd("relative".into()), &settings);
                        type_env(&mut state, "bad\nLD_PRELOAD=x", &settings);
                        state.confirm_delete = true;
                        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                    });
                }
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn the_scheme_list_of_a_profile_steps_through_every_scheme_with_the_arrow_keys() {
        use crate::focus::Scope;
        use crate::settings_ui::Category;
        let mut settings = settings_with(&["Work"]);
        let choices = crate::settings_pages::scheme_choices();
        for position in 0..=choices.len() {
            // Position 0 is "Global" (no scheme of its own), the others follow the cards.
            settings.profiles.list[0].scheme = position.checked_sub(1).map(|i| choices[i].0);
            let mut ui = state();
            ui.category = Category::Profiles;
            ui.profiles.open(&settings);
            ui.profiles.selected = Some(0);
            ui.profiles.load(&settings);
            ui.rebuild(&settings, &Keymap::default());
            let slots = focus::slots(Scope::Settings);
            let steps: Vec<(usize, Option<UiMessage>, Option<UiMessage>)> = (0..slots.len())
                .filter(|&i| slots[i].kind == focus::Kind::Adjust)
                .map(|i| {
                    (
                        i,
                        focus::adjust::<UiMessage>(Scope::Settings, i, -1),
                        focus::adjust::<UiMessage>(Scope::Settings, i, 1),
                    )
                })
                .filter(|(_, less, more)| {
                    [less, more].into_iter().flatten().any(|message| {
                        matches!(message, UiMessage::Set(Change::ProfileScheme(0, _)))
                    })
                })
                .collect();
            assert_eq!(steps.len(), 1, "one scheme list on the page");
            let (_, less, more) = &steps[0];
            let message = |value: Option<crate::config::SchemeSetting>| {
                Some(UiMessage::Set(Change::ProfileScheme(0, value)))
            };
            let at = |i: usize| if i == 0 { None } else { Some(choices[i - 1].0) };
            assert_eq!(
                *less,
                if position == 0 {
                    None
                } else {
                    message(at(position - 1))
                },
                "left from {position}"
            );
            assert_eq!(
                *more,
                if position == choices.len() {
                    None
                } else {
                    message(at(position + 1))
                },
                "right from {position}"
            );
        }
    }

    #[test]
    fn tab_visits_every_control_of_the_page_in_order_and_wraps() {
        use crate::focus::Scope;
        use crate::settings_ui::Category;
        use iced::keyboard::key::Named;
        use iced::keyboard::{Key, Modifiers};
        let mut settings = settings_with(&["Work", "Play"]);
        settings.profiles.default = "Play".into();
        for selected in [None, Some(0), Some(1)] {
            let mut ui = state();
            ui.category = Category::Profiles;
            ui.profiles.open(&settings);
            ui.profiles.selected = selected;
            ui.profiles.load(&settings);
            // The "Advanced" block open: arguments and variables are stops too.
            ui.advanced.insert(Category::Profiles);
            ui.rebuild(&settings, &Keymap::default());
            let slots = focus::slots(Scope::Settings);
            let stops: Vec<usize> = (0..slots.len())
                .filter(|&i| slots[i].tab_stop && slots[i].enabled)
                .collect();
            // The sidebar's chosen category, the three profile rows... down to the close button.
            assert!(
                stops.len() >= if selected.is_some() { 14 } else { 7 },
                "{selected:?}: {} stops",
                stops.len()
            );
            let kinds: Vec<_> = stops.iter().map(|&i| slots[i].kind).collect();
            if selected.is_some() {
                assert_eq!(
                    kinds
                        .iter()
                        .filter(|kind| **kind == focus::Kind::Text)
                        .count(),
                    6,
                    "the settings search, name, shell, arguments, directory, variables"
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
    fn the_list_rows_choose_a_profile_from_the_keyboard() {
        use crate::focus::Scope;
        use crate::settings_ui::Category;
        use iced::keyboard::key::Named;
        use iced::keyboard::{Key, Modifiers};
        let settings = settings_with(&["Work", "Play"]);
        let mut ui = state();
        ui.category = Category::Profiles;
        ui.profiles.open(&settings);
        ui.rebuild(&settings, &Keymap::default());
        let slots = focus::slots(Scope::Settings);
        let rows: Vec<usize> = (0..slots.len())
            .filter(|&i| {
                matches!(
                    focus::press::<UiMessage>(Scope::Settings, i),
                    Some(UiMessage::Profiles(Msg::Select(_)))
                )
            })
            .collect();
        assert_eq!(rows.len(), 3, "the built-in profile and two more");
        ui.focus.set(rows[2], &slots);
        let (message, _) = ui.key(&Key::Named(Named::Enter), Modifiers::empty());
        assert_eq!(message, Some(UiMessage::Profiles(Msg::Select(Some(1)))));
        // Up and Down move within the list, like in the snippets list.
        ui.focus.set(rows[0], &slots);
        let _ = ui.key(&Key::Named(Named::ArrowDown), Modifiers::empty());
        assert_eq!(ui.focus.current(), Some(rows[1]));
        let _ = ui.key(&Key::Named(Named::ArrowUp), Modifiers::empty());
        assert_eq!(ui.focus.current(), Some(rows[0]));
    }
}
