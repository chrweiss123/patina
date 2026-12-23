// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Layouts" page of the settings dialog: what the first window opens at start, the
//! list of saved layouts and, for the selected one, its name and whether it opens at start.
//!
//! Layouts are made from the command palette ("Save tab as layout…", "Save window as
//! layout…"); here they are renamed and deleted. Deleting and the switches apply at once;
//! the name is applied after a pause in typing, when another layout or page is chosen and
//! when the dialog closes, like the names on the "Snippets" page. A name that cannot be
//! used (empty or taken) is not applied; the page says why, below the field.

use std::time::Instant;

use iced::widget::{column, row, space, text};
use iced::{Element, Length, Subscription};

use crate::config::{OnStart, Settings};
use crate::focus;
use crate::i18n::{fill, tr};
use crate::layouts::{self, LayoutId, Layouts};
use crate::listwindow;
use crate::settings_pages::{
    button_of, error_hint, field, list_row, list_row_stop, muted, page, section, segmented,
    setting, switch_with, SaveTimer,
};
use crate::settings_ui::{Change, Message};
use crate::theme::{dim, ButtonKind};

/// The id of the name field (the app puts the cursor there after saving a new layout).
pub const NAME_FIELD: &str = "layout-name";
const FIELD_WIDTH: f32 = 260.0;
/// Id of the box of a long list.
const LIST_ID: &str = "settings-layout-list";

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// A row of the list.
    Select(usize),
    Name(String),
    /// The "Open at start" switch of the selected layout.
    StartLayout(bool),
    Delete,
    DeleteConfirm,
    DeleteCancel,
    /// Timer while a name edit waits to be applied.
    Tick(Instant),
    /// The box of a long list was scrolled.
    ListScrolled(listwindow::View),
}

pub struct State {
    /// The layout being edited: an index into the list.
    pub selected: Option<usize>,
    /// The same layout by its id, which a reload of the file does not change: a name edit
    /// goes to this layout even when the list changed meanwhile.
    editing: Option<LayoutId>,
    pub name: String,
    /// The name field holds an edit that is not applied yet.
    edited: bool,
    /// When the name edit is applied.
    pub save: SaveTimer,
    pub confirm_delete: bool,
    /// Where the box of a long list is scrolled to.
    pub list_view: listwindow::View,
}

impl State {
    pub fn new() -> Self {
        Self {
            selected: None,
            editing: None,
            name: String::new(),
            edited: false,
            save: SaveTimer::default(),
            confirm_delete: false,
            list_view: listwindow::View::default(),
        }
    }

    /// The list box's id and the offset that shows the selected layout, if it is out of
    /// view in a list of `count`.
    pub fn reveal(&self, count: usize) -> Option<(&'static str, f32)> {
        let pitch = dim::menu_row_height() + dim::space_xs();
        listwindow::reveal(self.list_view, count, self.selected?, pitch).map(|y| (LIST_ID, y))
    }

    /// The page is shown: select the first layout and fill the field.
    pub fn open(&mut self, settings: &Settings) {
        self.selected = (!settings.layouts.list.is_empty()).then_some(0);
        self.load(settings);
    }

    /// Selects the layout at `index` (a layout that was just saved, to be named).
    pub fn select(&mut self, index: usize, settings: &Settings) {
        self.selected = (index < settings.layouts.list.len()).then_some(index);
        self.load(settings);
    }

    /// Fills the field from the selected layout.
    fn load(&mut self, settings: &Settings) {
        let layout = self
            .selected
            .and_then(|index| settings.layouts.list.get(index));
        self.editing = layout.map(|layout| layout.id);
        self.name = layout.map(|layout| layout.name.clone()).unwrap_or_default();
        self.edited = false;
        self.save.clear();
        self.confirm_delete = false;
    }

    /// The layouts file changed from outside: show it unless the user is typing (then the
    /// selection follows the layout being edited; if it is gone, so is the edit).
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        if self.save.pending() {
            match self.editing.and_then(|id| settings.layouts.index_of(id)) {
                Some(index) => {
                    self.selected = Some(index);
                    return;
                }
                None => self.selected = None,
            }
        }
        if self
            .selected
            .is_some_and(|index| index >= settings.layouts.list.len())
        {
            self.selected = settings.layouts.list.len().checked_sub(1);
        }
        self.load(settings);
    }

    /// The settings with the pending name edit, if there is one (and it changes something).
    pub fn flush(&mut self, current: &Settings) -> Option<Settings> {
        if !self.save.take() || !std::mem::take(&mut self.edited) {
            return None;
        }
        let index = self.editing.and_then(|id| current.layouts.index_of(id))?;
        let mut settings = current.clone();
        // A name that cannot be used is not applied (the page shows why).
        let _ = settings.layouts.rename(index, &self.name);
        (settings != *current).then_some(settings)
    }

    /// A timer exists only while an edit waits to be applied.
    pub fn subscription(&self) -> Subscription<Msg> {
        self.save.subscription(Msg::Tick)
    }

    /// The settings with the pending edit already in them (or a plain copy).
    fn base(&mut self, current: &Settings) -> Settings {
        self.flush(current).unwrap_or_else(|| current.clone())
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
                    settings.layouts.remove(index);
                    // The layout that moved up takes its place, else the one before.
                    let left = settings.layouts.list.len();
                    self.selected = left.checked_sub(1).map(|last| index.min(last));
                }
                self.load(&settings);
                (settings != *current).then_some(settings)
            }
            Msg::Name(text) => {
                self.name = text;
                self.edited = true;
                self.save.touch();
                None
            }
            // After the pending name edit, so the switch names the layout as it is called now.
            Msg::StartLayout(on) => {
                let mut settings = self.base(current);
                let name = self
                    .editing
                    .and_then(|id| settings.layouts.index_of(id))
                    .map(|index| settings.layouts.list[index].name.clone());
                match (on, name) {
                    (true, Some(name)) => settings.layouts.start = name,
                    (true, None) => {}
                    (false, _) => settings.layouts.start.clear(),
                }
                (settings != *current).then_some(settings)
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
    Message::Layouts(msg)
}

fn action_button<'a>(
    label: &'static str,
    on_press: Option<Msg>,
    kind: ButtonKind,
) -> Element<'a, Message> {
    button_of(tr(label), kind, on_press.map(msg))
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let mut sections = vec![
        start_section(settings),
        list_section(state, &settings.layouts),
    ];
    if let Some((index, layout)) = state.selected.and_then(|index| {
        settings
            .layouts
            .list
            .get(index)
            .map(|layout| (index, layout))
    }) {
        sections.push(editor_section(state, &settings.layouts, index, layout));
    }
    page(sections)
}

fn start_section(settings: &Settings) -> Element<'_, Message> {
    let modes = vec![
        (OnStart::Session, tr("Last session").to_owned()),
        (OnStart::Layout, tr("Start layout").to_owned()),
        (OnStart::Both, tr("Both").to_owned()),
    ];
    let mode = settings.general.on_start;
    let mut rows = vec![setting(
        tr("On start").to_owned(),
        Some(tr("Start layout: only the start layout. Both: the start layout, then the other tabs of the last session. Starting Patina again while it runs opens one new window with a fresh tab.").to_owned()),
        segmented(modes, mode, Change::OnStart),
    )];
    if mode != OnStart::Session && settings.layouts.start_layout().is_none() {
        let problem = if settings.layouts.start.is_empty() {
            tr("No start layout is chosen: select a layout below and switch on “Open at start”.")
                .to_owned()
        } else {
            fill(
                tr("The start layout “{name}” no longer exists: select a layout below and switch on “Open at start”."),
                &[("name", &crate::palette_entries::plain(&settings.layouts.start))],
            )
        };
        rows.push(error_hint(problem));
    }
    if mode == OnStart::Both {
        rows.push(muted(
            tr("Changes in the tabs of the start layout are not kept: it opens as saved at every start. To keep them, save the window or the tab as a layout again and make that the start layout.")
                .to_owned(),
        ));
    }
    if mode == OnStart::Both && !settings.general.restore_session {
        rows.push(muted(
            tr("“Restore session at startup” is off (General): only the start layout opens.")
                .to_owned(),
        ));
    }
    section(Some(tr("When Patina starts")), rows)
}

fn list_section<'a>(state: &'a State, layouts: &'a Layouts) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if layouts.list.is_empty() {
        rows.push(muted(
            tr("No layouts yet. Save a tab or the whole window from the command palette (Ctrl+Shift+P): “Save tab as layout…” or “Save window as layout…”.").to_owned(),
        ));
    }
    let group = focus::new_group();
    let list = listwindow::page_list(
        LIST_ID,
        layouts.list.len(),
        state.list_view,
        dim::menu_row_height(),
        dim::space_xs(),
        |index| {
            let layout = &layouts.list[index];
            let mut hint = layout.summary();
            if layouts.is_start(index) {
                hint = format!("{hint} · {}", tr("start layout"));
            }
            list_row(
                group,
                msg(Msg::Select(index)),
                layout.name.clone(),
                hint,
                state.selected == Some(index),
            )
        },
        |index| list_row_stop(group, msg(Msg::Select(index))),
        |view| msg(Msg::ListScrolled(view)),
    );
    let selected = state.selected.filter(|index| *index < layouts.list.len());
    let delete: Element<'a, Message> = if state.confirm_delete {
        row![
            text(tr("Delete this layout?")).size(dim::font_ui()),
            action_button("Cancel", Some(Msg::DeleteCancel), ButtonKind::Secondary),
            action_button("Delete", Some(Msg::DeleteConfirm), ButtonKind::Danger),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center)
        .into()
    } else {
        action_button("Delete", selected.map(|_| Msg::Delete), ButtonKind::Danger)
    };
    let buttons = row![space::horizontal(), delete]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
    let hint = muted(
        tr("Open a layout from the command palette or the menu at “+”: its tabs open next to the ones there are. Host panes keep only host and user name and open disconnected; nothing connects by itself.").to_owned(),
    );
    section(
        Some(tr("Saved layouts")),
        vec![
            column![hint, column(rows).spacing(dim::space_xs()), list, buttons]
                .spacing(dim::space_m())
                .into(),
        ],
    )
}

fn editor_section<'a>(
    state: &'a State,
    layouts: &'a Layouts,
    index: usize,
    layout: &'a layouts::SavedLayout,
) -> Element<'a, Message> {
    let width = Length::Fixed(dim::scaled(FIELD_WIDTH));
    let mut rows: Vec<Element<'a, Message>> = vec![setting(
        tr("Name").to_owned(),
        Some(
            tr("Shown in the palette and the menu at “+”. Must be different from the other names.")
                .to_owned(),
        ),
        field(
            NAME_FIELD,
            tr("e.g. Work"),
            &state.name,
            |text| msg(Msg::Name(text)),
            width,
        ),
    )];
    if let Some(problem) = name_problem(state, layouts, index) {
        rows.push(error_hint(problem.message().to_owned()));
    }
    rows.push(setting(
        tr("Open at start").to_owned(),
        Some(
            tr("Used when “On start” is “Start layout” or “Both”. Only one layout opens at start.")
                .to_owned(),
        ),
        // A page message: it is applied after a pending name edit, so it names the layout as
        // it is called now.
        switch_with(layouts.is_start(index), |on| msg(Msg::StartLayout(on))),
    ));
    rows.push(muted(fill(
        tr("Contains {summary}."),
        &[("summary", &layout.summary())],
    )));
    let title = fill(tr("Layout “{name}”"), &[("name", &layout.name)]);
    section(Some(&title), rows)
}

/// Why the name in the field cannot be applied, if it cannot.
fn name_problem(state: &State, layouts: &Layouts, index: usize) -> Option<layouts::NameProblem> {
    let Some(name) = layouts::sanitize_name(&state.name) else {
        return Some(layouts::NameProblem::Empty);
    };
    layouts
        .name_taken(&name, Some(index))
        .then_some(layouts::NameProblem::Taken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Keymap;
    use crate::layouts::{SavedLayout, SavedTab};
    use crate::session_state::Layout as Tree;
    use crate::session_state::TabOptions;
    use crate::settings_ui::{Message as UiMessage, Outcome, State as UiState};

    fn layout(name: &str) -> SavedLayout {
        SavedLayout {
            windows: Vec::new(),
            shown: Vec::new(),
            id: crate::layouts::LayoutId::fresh(),
            name: name.to_owned(),
            active: 0,
            tabs: vec![SavedTab {
                options: TabOptions::default(),
                focus: 0,
                tree: Tree::Pane {
                    cwd: Some("/tmp".into()),
                    name: None,
                    launch: None,
                    excluded: false,
                    profile: None,
                },
            }],
        }
    }

    fn settings_with(names: &[&str]) -> Settings {
        let mut settings = Settings::default();
        settings.layouts.list = names.iter().map(|name| layout(name)).collect();
        settings
    }

    #[test]
    fn deleting_asks_first_and_keeps_the_selection_sensible() {
        let mut state = State::new();
        let mut settings = settings_with(&["Work", "Play", "Ops"]);
        settings.layouts.start = "Play".into();
        state.open(&settings);
        assert_eq!((state.selected, state.name.as_str()), (Some(0), "Work"));
        state.select(1, &settings);
        assert_eq!((state.selected, state.name.as_str()), (Some(1), "Play"));
        assert_eq!(
            state.update(Msg::DeleteConfirm, &settings),
            None,
            "without asking nothing is deleted"
        );
        assert_eq!(state.update(Msg::Delete, &settings), None);
        assert!(state.confirm_delete);
        assert_eq!(state.update(Msg::DeleteCancel, &settings), None);
        assert!(!state.confirm_delete);
        let _ = state.update(Msg::Delete, &settings);
        settings = state.update(Msg::DeleteConfirm, &settings).unwrap();
        let names: Vec<&str> = settings
            .layouts
            .list
            .iter()
            .map(|layout| layout.name.as_str())
            .collect();
        assert_eq!(names, ["Work", "Ops"]);
        assert!(
            settings.layouts.start.is_empty(),
            "the start layout is gone with it"
        );
        assert_eq!(
            state.selected,
            Some(1),
            "the one that moved up takes its place"
        );
        for _ in 0..2 {
            let _ = state.update(Msg::Delete, &settings);
            settings = state.update(Msg::DeleteConfirm, &settings).unwrap();
        }
        assert!(settings.layouts.list.is_empty());
        assert_eq!(state.selected, None);
        // With nothing selected there is nothing to delete.
        assert_eq!(state.update(Msg::Delete, &settings), None);
        assert!(!state.confirm_delete);
        state.select(5, &settings);
        assert_eq!(state.selected, None);
    }

    #[test]
    fn the_name_applies_on_flush_and_follows_the_rules() {
        let mut state = State::new();
        let mut settings = settings_with(&["Work", "Play"]);
        settings.layouts.start = "Work".into();
        state.open(&settings);
        assert_eq!(state.update(Msg::Name("Office".into()), &settings), None);
        assert!(state.save.pending());
        settings = state.flush(&settings).unwrap();
        assert_eq!(settings.layouts.list[0].name, "Office");
        assert_eq!(
            settings.layouts.start, "Office",
            "the start layout keeps its role"
        );
        assert_eq!(state.flush(&settings), None, "nothing is pending any more");
        for bad in ["play", "PLAY ", "", "   ", "\u{1b}"] {
            let _ = state.update(Msg::Name(bad.into()), &settings);
            assert_eq!(state.flush(&settings), None, "{bad:?}");
        }
        assert!(name_problem(&state, &settings.layouts, 0).is_some());
        // Choosing another layout hands the edit over first.
        state.open(&settings);
        let _ = state.update(Msg::Name("First".into()), &settings);
        let flushed = state
            .update(Msg::Select(1), &settings)
            .expect("the edit is handed over");
        assert_eq!(flushed.layouts.list[0].name, "First");
        assert_eq!(state.name, "Play");
        // A change from outside is shown unless the user is typing.
        let mut changed = flushed.clone();
        changed.layouts.list[1].name = "Outside".into();
        state.settings_reloaded(&changed);
        assert_eq!(state.name, "Outside");
        let _ = state.update(Msg::Name("typing".into()), &changed);
        state.settings_reloaded(&flushed);
        assert_eq!(state.name, "typing");
        // A list that got shorter does not leave a dangling selection.
        let _ = state.flush(&changed);
        let mut shorter = changed.clone();
        shorter.layouts.list.truncate(1);
        state.settings_reloaded(&shorter);
        assert_eq!(state.selected, Some(0));
    }

    #[test]
    fn a_name_edit_follows_its_layout_through_a_reload() {
        let mut state = State::new();
        let settings = settings_with(&["Work", "Play", "Ops"]);
        state.open(&settings);
        state.select(1, &settings);
        let _ = state.update(Msg::Name("Games".into()), &settings);
        // Another window deleted "Work" meanwhile: the file is read again (ids by name).
        let mut reloaded = settings_with(&["Play", "Ops"]);
        layouts::keep_ids(&settings.layouts.list, &mut reloaded.layouts.list);
        state.settings_reloaded(&reloaded);
        assert_eq!(state.selected, Some(0), "the selection follows the layout");
        let renamed = state.flush(&reloaded).expect("the edit is applied");
        let names: Vec<&str> = renamed
            .layouts
            .list
            .iter()
            .map(|layout| layout.name.as_str())
            .collect();
        assert_eq!(names, ["Games", "Ops"], "never the layout that moved up");
        // The layout being edited is gone: so is the edit.
        state.select(1, &reloaded);
        let _ = state.update(Msg::Name("Lost".into()), &reloaded);
        let mut gone = settings_with(&["Play"]);
        layouts::keep_ids(&reloaded.layouts.list, &mut gone.layouts.list);
        state.settings_reloaded(&gone);
        assert_eq!(state.flush(&gone), None);
        assert_eq!(gone.layouts.list[0].name, "Play");
    }

    #[test]
    fn open_at_start_right_after_typing_names_the_new_name() {
        let mut ui = state();
        let settings = settings_with(&["Work", "Play"]);
        let _ = ui.update(
            UiMessage::Select(crate::settings_ui::Category::Layouts),
            &settings,
            &Keymap::default(),
        );
        let _ = ui.update(
            UiMessage::Layouts(Msg::Name("Office".into())),
            &settings,
            &Keymap::default(),
        );
        // No pause in typing (no tick): the switch comes right after the name.
        let applied = apply(
            &mut ui,
            UiMessage::Layouts(Msg::StartLayout(true)),
            &settings,
        );
        assert_eq!(applied.layouts.list[0].name, "Office");
        assert_eq!(applied.layouts.start, "Office");
        assert!(applied.layouts.is_start(0));
    }

    #[test]
    fn a_start_layout_that_is_gone_is_named_on_the_page() {
        let _ = crate::view::measure_cell(14.0);
        let mut settings = settings_with(&["Work"]);
        settings.general.on_start = OnStart::Layout;
        settings.layouts.start = "Gone".into();
        assert!(settings.layouts.start_layout().is_none());
        // Builds with the hint (the text itself is checked by the i18n tables).
        let _ = view(&State::new(), &settings);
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
        let mut settings = settings_with(&["Work", "Play"]);
        assert_eq!(
            ui.update(
                UiMessage::Select(Category::Layouts),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        assert_eq!(ui.layouts.selected, Some(0));
        // The start mode and the start layout apply at once; a pending name goes along.
        let _ = ui.update(
            UiMessage::Layouts(Msg::Name("Renamed".into())),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(ui.subscription().units(), 1);
        settings = apply(
            &mut ui,
            UiMessage::Set(Change::OnStart(OnStart::Both)),
            &settings,
        );
        assert_eq!(settings.general.on_start, OnStart::Both);
        assert_eq!(settings.layouts.list[0].name, "Renamed");
        let _ = ui.update(
            UiMessage::Layouts(Msg::Select(1)),
            &settings,
            &Keymap::default(),
        );
        settings = apply(
            &mut ui,
            UiMessage::Layouts(Msg::StartLayout(true)),
            &settings,
        );
        assert_eq!(settings.layouts.start, "Play");
        assert!(settings.layouts.is_start(1));
        settings = apply(
            &mut ui,
            UiMessage::Layouts(Msg::StartLayout(false)),
            &settings,
        );
        assert_eq!(settings.layouts.start_layout(), None);
        // Leaving the page applies a pending name; closing too.
        let _ = ui.update(
            UiMessage::Layouts(Msg::Select(0)),
            &settings,
            &Keymap::default(),
        );
        let _ = ui.update(
            UiMessage::Layouts(Msg::Name("Again".into())),
            &settings,
            &Keymap::default(),
        );
        settings = apply(&mut ui, UiMessage::Select(Category::General), &settings);
        assert_eq!(settings.layouts.list[0].name, "Again");
        assert_eq!(ui.subscription().units(), 0);
        let _ = ui.update(
            UiMessage::Select(Category::Layouts),
            &settings,
            &Keymap::default(),
        );
        let _ = ui.update(
            UiMessage::Layouts(Msg::Name("Closing".into())),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(
            ui.finish(&settings).map(|s| s.layouts.list[0].name.clone()),
            Some("Closing".to_owned())
        );
        // Reloads reach the page.
        let mut outside = settings.clone();
        outside.layouts.list[0].name = "From the file".into();
        ui.settings_reloaded(&outside);
        assert_eq!(ui.layouts.name, "From the file");
    }

    #[test]
    fn the_page_builds_in_every_scheme_scale_and_language() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let mut settings = settings_with(&["Work", "Play"]);
        settings.layouts.list[1].name = "long ".repeat(12).trim().to_owned();
        settings.layouts.start = "Work".into();
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            for scheme in crate::schemes::BUILT_IN {
                colors::set_scheme(scheme);
                for scale in [70, 200] {
                    dim::with_ui_scale(scale, || {
                        for mode in [OnStart::Session, OnStart::Layout, OnStart::Both] {
                            settings.general.on_start = mode;
                            let mut state = State::new();
                            for selected in [None, Some(0), Some(1)] {
                                state.open(&settings);
                                state.selected = selected;
                                let _ = view(&state, &settings);
                            }
                            // With a problem showing and the confirmation open; with an empty list.
                            state.selected = Some(0);
                            let _ = state.update(Msg::Name("play".into()), &settings);
                            state.confirm_delete = true;
                            let _ = view(&state, &settings);
                            let _ = view(&State::new(), &Settings::default());
                        }
                    });
                }
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn the_rows_and_the_switches_work_from_the_keyboard() {
        use crate::focus::Scope;
        use crate::settings_ui::Category;
        use iced::keyboard::key::Named;
        use iced::keyboard::{Key, Modifiers};
        let settings = settings_with(&["Work", "Play"]);
        let mut ui = state();
        ui.category = Category::Layouts;
        ui.layouts.open(&settings);
        ui.rebuild(&settings, &Keymap::default());
        let slots = focus::slots(Scope::Settings);
        let rows: Vec<usize> = (0..slots.len())
            .filter(|&i| {
                matches!(
                    focus::press::<UiMessage>(Scope::Settings, i),
                    Some(UiMessage::Layouts(Msg::Select(_)))
                )
            })
            .collect();
        assert_eq!(rows.len(), 2);
        ui.focus.set(rows[1], &slots);
        let (message, _) = ui.key(&Key::Named(Named::Enter), Modifiers::empty());
        assert_eq!(message, Some(UiMessage::Layouts(Msg::Select(1))));
        ui.focus.set(rows[0], &slots);
        let _ = ui.key(&Key::Named(Named::ArrowDown), Modifiers::empty());
        assert_eq!(ui.focus.current(), Some(rows[1]));
        // The "Open at start" switch of the selected layout.
        let switch = (0..slots.len())
            .find(|&i| {
                matches!(
                    focus::press::<UiMessage>(Scope::Settings, i),
                    Some(UiMessage::Layouts(Msg::StartLayout(true)))
                )
            })
            .expect("the Open at start switch");
        ui.focus.set(switch, &slots);
        let (message, _) = ui.key(&Key::Named(Named::Space), Modifiers::empty());
        assert_eq!(message, Some(UiMessage::Layouts(Msg::StartLayout(true))));
        // The name field is a text stop.
        assert!(slots
            .iter()
            .any(|slot| slot.text == Some(iced::widget::Id::from(NAME_FIELD))));
    }
}
