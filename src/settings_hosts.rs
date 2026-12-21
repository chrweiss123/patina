// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Hosts & Broadcast" page of the settings dialog.
//!
//! Toggles and choices emit `Message::Set(Change)` like on the other pages. The
//! hosts-per-tab field applies as soon as it holds a valid number (like the
//! other number fields). The live host pattern and the command list are free
//! text: they are applied once typing pauses for `SAVE_DELAY`, when the page is
//! left and when the dialog closes, so the config file is not rewritten on
//! every keystroke.
//!
//! Host lists and the history are separate files: they are written at once on
//! Save, Delete and Clear through `hosts::lists` and `hosts::history`, never
//! through the config.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::widget::{button, column, container, row, space, text, text_editor, text_input};
use iced::{Background, Border, Color, Element, Length, Subscription};

use crate::colors::{self, to_iced};
use crate::config::{self, GroupLayout, Settings, MAX_CONFIRM_COMMANDS, MAX_HOSTS_PER_TAB, MIN_HOSTS_PER_TAB};
use crate::hosts::{self, history, lists, lists::HostList};
use crate::i18n::{fill, tr};
use crate::settings_pages::{
    choice_style, error_hint, page, range_hint, segmented, setting, step_button, switch, FIELD_WIDTH, HINT_SIZE,
    LABEL_SIZE,
};
use crate::settings_ui::{Change, Message};

/// Pause in typing after which the pattern and the command list are applied.
pub const SAVE_DELAY: Duration = Duration::from_millis(700);
/// How often a pending text edit is checked while one exists.
const TICK_INTERVAL: Duration = Duration::from_millis(250);
const TEXT_FIELD_WIDTH: f32 = 220.0;
/// Room for "→ not live" / "→ nicht live" after the pattern tester.
const VERDICT_WIDTH: f32 = 100.0;
const HEADING_SIZE: f32 = 16.0;
const COMMANDS_HEIGHT: f32 = 140.0;
const LIST_HOSTS_HEIGHT: f32 = 110.0;
/// Host name shown in the pattern tester until the user types one.
const SAMPLE_HOST: &str = "dns-live-01";

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    PerTabInput(String),
    PatternInput(String),
    SampleInput(String),
    Commands(text_editor::Action),
    ResetCommands,
    /// Timer while a text edit waits to be applied.
    Tick(Instant),
    ClearHistory,
    ClearHistoryConfirm,
    ClearHistoryCancel,
    NewList,
    EditList(String),
    DeleteList(String),
    DeleteConfirm,
    DeleteCancel,
    EditorName(String),
    EditorUser(String),
    EditorHosts(text_editor::Action),
    EditorSave,
    EditorCancel,
}

/// The inline editor of one host list.
pub struct ListEditor {
    /// Name of the list being edited; `None` for a new list.
    pub original: Option<String>,
    pub name: String,
    pub user: String,
    pub hosts: text_editor::Content,
    /// The hosts text, parsed after every edit.
    pub parsed: ParsedHosts,
    pub error: Option<String>,
}

/// Hosts of the list editor: valid names (without duplicates) and rejected tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedHosts {
    pub valid: Vec<String>,
    pub invalid: Vec<String>,
}

/// Splits the hosts text of a list (any separator, see `hosts::parse_list`).
/// A list has one user for all hosts, so `user@host` tokens are rejected.
pub fn parse_hosts(text: &str) -> ParsedHosts {
    let parsed = hosts::parse_list(text);
    let mut out = ParsedHosts { valid: Vec::new(), invalid: parsed.invalid };
    for host in parsed.valid {
        match host.user {
            None => out.valid.push(host.host),
            Some(user) => out.invalid.push(format!("{user}@{}", host.host)),
        }
    }
    out
}

/// The commands of the editor text: one per line, blanks collapsed, empty
/// lines dropped. Lines too long for the config file are left out and reported.
pub fn commands_from_text(text: &str) -> (Vec<String>, bool) {
    let mut too_long = false;
    let commands = text
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .filter(|line| {
            let usable = config::usable_text(line);
            too_long |= !usable;
            usable
        })
        .collect();
    (commands, too_long)
}

fn commands_text(commands: &[String]) -> String {
    commands.join("\n")
}

/// Hosts per tab typed by the user: a whole number within the allowed range.
pub fn parse_per_tab(text: &str) -> Option<u32> {
    let count: u32 = text.trim().parse().ok()?;
    (MIN_HOSTS_PER_TAB..=MAX_HOSTS_PER_TAB).contains(&count).then_some(count)
}

/// The text of the hosts-per-tab field (see `settings_pages::scrollback_text`).
pub fn per_tab_text(edit: Option<&str>, current: u32) -> String {
    match edit {
        Some(typed) if parse_per_tab(typed).is_none_or(|count| count == current) => typed.to_owned(),
        _ => current.to_string(),
    }
}

pub struct State {
    lists_path: Option<PathBuf>,
    history_path: Option<PathBuf>,
    /// Typed hosts-per-tab text that has not (yet) become the value.
    pub per_tab_edit: Option<String>,
    pub pattern: String,
    pub sample: String,
    pub commands: text_editor::Content,
    /// Time of the last pattern or command edit that is not applied yet.
    pub pending_since: Option<Instant>,
    /// `Ok(entries)`, or the error of reading the history.
    pub history_count: Result<usize, String>,
    pub confirm_clear: bool,
    pub history_cleared: bool,
    pub history_error: Option<String>,
    pub lists: Vec<HostList>,
    pub lists_error: Option<String>,
    pub confirm_delete: Option<String>,
    pub editor: Option<ListEditor>,
}

impl State {
    /// State with the real files (`None` in tests).
    pub fn new() -> Self {
        Self::with_paths(lists::default_path(), history::default_path())
    }

    pub fn with_paths(lists_path: Option<PathBuf>, history_path: Option<PathBuf>) -> Self {
        Self {
            lists_path,
            history_path,
            per_tab_edit: None,
            pattern: String::new(),
            sample: SAMPLE_HOST.to_owned(),
            commands: text_editor::Content::new(),
            pending_since: None,
            history_count: Ok(0),
            confirm_clear: false,
            history_cleared: false,
            history_error: None,
            lists: Vec::new(),
            lists_error: None,
            confirm_delete: None,
            editor: None,
        }
    }

    /// The page is shown: read the files once and fill the text fields.
    pub fn open(&mut self, settings: &Settings) {
        self.per_tab_edit = None;
        self.pending_since = None;
        self.pattern = settings.broadcast.live_pattern.clone();
        self.commands = text_editor::Content::with_text(&commands_text(&settings.broadcast.confirm_commands));
        self.confirm_clear = false;
        self.history_cleared = false;
        self.history_error = None;
        self.history_count = match &self.history_path {
            Some(path) => history::load(path).map(|entries| entries.len()),
            None => Ok(0),
        };
        self.confirm_delete = None;
        self.editor = None;
        self.reload_lists();
    }

    /// The settings changed from outside (config file): show them unless the
    /// user is typing.
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        self.per_tab_edit = None;
        if self.pending_since.is_some() {
            return;
        }
        self.pattern = settings.broadcast.live_pattern.clone();
        if commands_from_text(&self.commands.text()).0 != settings.broadcast.confirm_commands {
            self.commands = text_editor::Content::with_text(&commands_text(&settings.broadcast.confirm_commands));
        }
    }

    pub fn clear_edits(&mut self) {
        self.per_tab_edit = None;
    }

    /// The settings with the pending pattern and command edits, if there are any
    /// (and they change something). Afterwards nothing is pending.
    pub fn flush(&mut self, current: &Settings) -> Option<Settings> {
        self.pending_since.take()?;
        let pattern = self.pattern.trim();
        // A pattern the config file would reject is not applied (the page shows why).
        let settings = if config::usable_text(pattern) {
            Change::LivePattern(pattern.to_owned()).applied_to(current)
        } else {
            current.clone()
        };
        let settings = Change::ConfirmCommands(commands_from_text(&self.commands.text()).0).applied_to(&settings);
        (settings != *current).then_some(settings)
    }

    /// A timer exists only while an edit waits to be applied.
    pub fn subscription(&self) -> Subscription<Msg> {
        if self.pending_since.is_some() {
            Subscription::run(ticks)
        } else {
            Subscription::none()
        }
    }

    /// Handles a page message; returns new settings to apply, if any.
    pub fn update(&mut self, msg: Msg, current: &Settings) -> Option<Settings> {
        match msg {
            Msg::PerTabInput(text) => {
                let parsed = parse_per_tab(&text);
                self.per_tab_edit = Some(text);
                parsed.map(|count| Change::HostsPerTab(count).applied_to(current))
            }
            Msg::PatternInput(text) => {
                self.pattern = text;
                self.pending_since = Some(Instant::now());
                None
            }
            Msg::SampleInput(text) => {
                self.sample = text;
                None
            }
            Msg::Commands(action) => {
                let edit = action.is_edit();
                self.commands.perform(action);
                if edit {
                    self.pending_since = Some(Instant::now());
                }
                None
            }
            Msg::ResetCommands => {
                self.commands = text_editor::Content::with_text(&commands_text(&config::default_confirm_commands()));
                self.pending_since = Some(Instant::now());
                self.flush(current)
            }
            Msg::Tick(now) => {
                let due = self.pending_since.is_some_and(|since| now.duration_since(since) >= SAVE_DELAY);
                if due { self.flush(current) } else { None }
            }
            Msg::ClearHistory => {
                self.confirm_clear = true;
                self.history_cleared = false;
                None
            }
            Msg::ClearHistoryCancel => {
                self.confirm_clear = false;
                None
            }
            Msg::ClearHistoryConfirm => {
                self.confirm_clear = false;
                if let Some(path) = &self.history_path {
                    match history::clear(path) {
                        Ok(()) => {
                            self.history_count = Ok(0);
                            self.history_cleared = true;
                            self.history_error = None;
                        }
                        Err(err) => self.history_error = Some(err),
                    }
                }
                None
            }
            Msg::NewList => {
                self.confirm_delete = None;
                self.editor = Some(ListEditor::new(None, &HostList::default()));
                None
            }
            Msg::EditList(name) => {
                self.confirm_delete = None;
                if let Some(list) = self.lists.iter().find(|list| list.name == name) {
                    self.editor = Some(ListEditor::new(Some(name), list));
                }
                None
            }
            Msg::DeleteList(name) => {
                self.editor = None;
                self.confirm_delete = Some(name);
                None
            }
            Msg::DeleteCancel => {
                self.confirm_delete = None;
                None
            }
            Msg::DeleteConfirm => {
                if let (Some(name), Some(path)) = (self.confirm_delete.take(), self.lists_path.clone()) {
                    match lists::remove_list(&path, &name) {
                        Ok(_) => self.reload_lists(),
                        Err(err) => self.lists_error = Some(err),
                    }
                }
                None
            }
            Msg::EditorName(name) => {
                if let Some(editor) = &mut self.editor {
                    editor.name = name;
                    editor.error = None;
                }
                None
            }
            Msg::EditorUser(user) => {
                if let Some(editor) = &mut self.editor {
                    editor.user = user;
                    editor.error = None;
                }
                None
            }
            Msg::EditorHosts(action) => {
                if let Some(editor) = &mut self.editor {
                    let edit = action.is_edit();
                    editor.hosts.perform(action);
                    if edit {
                        editor.parsed = parse_hosts(&editor.hosts.text());
                        editor.error = None;
                    }
                }
                None
            }
            Msg::EditorSave => {
                self.save_editor();
                None
            }
            Msg::EditorCancel => {
                self.editor = None;
                None
            }
        }
    }

    fn reload_lists(&mut self) {
        let Some(path) = &self.lists_path else {
            self.lists = Vec::new();
            self.lists_error = None;
            return;
        };
        match lists::load(path) {
            Ok(loaded) => {
                self.lists = loaded;
                self.lists_error = None;
            }
            Err(err) => {
                self.lists = Vec::new();
                self.lists_error = Some(err);
            }
        }
    }

    /// Validates the editor and writes the list; on success the editor closes.
    fn save_editor(&mut self) {
        let (Some(editor), Some(path)) = (&mut self.editor, self.lists_path.clone()) else {
            return;
        };
        match save_list(&path, editor) {
            Ok(()) => {
                self.editor = None;
                self.reload_lists();
            }
            Err(err) => editor.error = Some(err),
        }
    }
}

/// Saves the edited list (normalized, through `lists::add_list`); a renamed
/// list replaces the old one. Errors are texts for the user.
fn save_list(path: &Path, editor: &ListEditor) -> Result<(), String> {
    if !editor.parsed.invalid.is_empty() {
        return Err(tr("Correct or remove the invalid entries first.").to_owned());
    }
    if editor.parsed.valid.is_empty() {
        return Err(tr("Add at least one host.").to_owned());
    }
    let user = Some(editor.user.clone());
    let list = HostList { name: editor.name.clone(), user, hosts: editor.parsed.valid.clone() }.normalized()?;
    let renamed = editor.original.as_ref().is_none_or(|original| *original != list.name);
    // Never overwrite another list by giving this one its name.
    if renamed && lists::load(path)?.iter().any(|known| known.name == list.name) {
        return Err(fill(tr("A list named “{name}” already exists."), &[("name", &hosts::printable(&list.name))]));
    }
    let name = list.name.clone();
    lists::add_list(path, list)?;
    if let Some(original) = editor.original.as_ref().filter(|original| **original != name) {
        lists::remove_list(path, original)?;
    }
    Ok(())
}

impl ListEditor {
    fn new(original: Option<String>, list: &HostList) -> Self {
        let text = list.hosts.join("\n");
        Self {
            original,
            name: list.name.clone(),
            user: list.user.clone().unwrap_or_default(),
            parsed: parse_hosts(&text),
            hosts: text_editor::Content::with_text(&text),
            error: None,
        }
    }
}

fn ticks() -> impl iced::futures::Stream<Item = Msg> {
    iced::stream::channel(1, async |mut out| loop {
        let _ = crate::updater::blocking(|| std::thread::sleep(TICK_INTERVAL)).await;
        let _ = iced::futures::SinkExt::send(&mut out, Msg::Tick(Instant::now())).await;
    })
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn muted<'a>(content: String) -> Element<'a, Message> {
    text(content).size(HINT_SIZE).color(to_iced(colors::palette().text_muted)).into()
}

fn heading<'a>(label: &'static str) -> Element<'a, Message> {
    container(text(tr(label)).size(HEADING_SIZE).color(to_iced(colors::palette().accent)))
        .padding(iced::Padding { top: 6.0, ..iced::Padding::ZERO })
        .into()
}

fn msg(msg: Msg) -> Message {
    Message::Hosts(msg)
}

/// A small push button; `danger` marks the button that confirms a deletion.
fn action_button<'a>(label: &'static str, on_press: Option<Msg>, danger: bool) -> Element<'a, Message> {
    button(text(tr(label)).size(LABEL_SIZE))
        .padding([3, 10])
        .on_press_maybe(on_press.map(msg))
        .style(move |_theme, status| {
            let palette = colors::palette();
            let mut style = choice_style(false, status);
            if status == button::Status::Disabled {
                style.text_color = to_iced(palette.text_disabled);
            } else if danger {
                style.text_color = to_iced(palette.danger);
                style.border.color = to_iced(palette.danger);
            }
            style
        })
        .into()
}

fn count_text(count: usize, one: &'static str, many: &'static str) -> String {
    if count == 1 { tr(one).to_owned() } else { fill(tr(many), &[("count", &count.to_string())]) }
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let mut rows = Vec::new();
    sources(&mut rows, settings);
    groups(&mut rows, state, settings);
    rows.push(heading("Broadcast"));
    rows.push(setting(
        tr("Broadcast on for opened groups").to_owned(),
        None,
        switch(settings.broadcast.groups_default, Change::BroadcastGroupsDefault),
    ));
    live_hosts(&mut rows, state);
    history_section(&mut rows, state);
    lists_section(&mut rows, state);
    page(rows)
}

fn sources<'a>(rows: &mut Vec<Element<'a, Message>>, settings: &'a Settings) {
    let hosts = &settings.hosts;
    rows.push(heading("Sources"));
    rows.push(setting(tr("SSH config (~/.ssh/config)").to_owned(), None, switch(hosts.ssh_config, Change::HostsSshConfig)));
    rows.push(setting(tr("Host lists").to_owned(), None, switch(hosts.lists, Change::HostsLists)));
    rows.push(setting(tr("History").to_owned(), None, switch(hosts.history, Change::HostsHistory)));
    rows.push(setting(
        tr("Teleport (tsh)").to_owned(),
        Some(tr("Used only when tsh is installed and you are logged in.").to_owned()),
        switch(hosts.teleport, Change::HostsTeleport),
    ));
}

fn groups<'a>(rows: &mut Vec<Element<'a, Message>>, state: &'a State, settings: &'a Settings) {
    let count = settings.hosts.per_tab;
    let shown = per_tab_text(state.per_tab_edit.as_deref(), count);
    let invalid = parse_per_tab(&shown).is_none();
    let field = text_input("", &shown)
        .on_input(|text| msg(Msg::PerTabInput(text)))
        .size(LABEL_SIZE)
        .padding([3, 6])
        .width(Length::Fixed(FIELD_WIDTH - 30.0));
    let stepper = row![
        step_button("−", (count > MIN_HOSTS_PER_TAB).then(|| Message::Set(Change::HostsPerTab(count - 1)))),
        field,
        step_button("+", (count < MAX_HOSTS_PER_TAB).then(|| Message::Set(Change::HostsPerTab(count + 1)))),
    ]
    .spacing(4)
    .align_y(iced::Alignment::Center);
    let layouts = vec![
        (GroupLayout::Distributed, tr("Grid, spread over tabs").to_owned()),
        (GroupLayout::SingleTab, tr("All in one tab").to_owned()),
    ];
    rows.push(heading("Groups"));
    rows.push(setting(
        tr("Hosts per tab").to_owned(),
        Some(tr("Larger groups are spread over several tabs.").to_owned()),
        stepper.into(),
    ));
    if invalid {
        rows.push(error_hint(range_hint(MIN_HOSTS_PER_TAB, MAX_HOSTS_PER_TAB, true)));
    }
    rows.push(setting(tr("Layout").to_owned(), None, segmented(layouts, settings.hosts.layout, Change::HostsLayout)));
    rows.push(setting(
        tr("Keep panes open when a connection ends").to_owned(),
        Some(tr("The output stays visible, with Reconnect (R) and Close (Enter). Off: the pane closes like a shell.").to_owned()),
        switch(settings.hosts.keep_ended_connections, Change::HostsKeepEnded),
    ));
}

fn live_hosts<'a>(rows: &mut Vec<Element<'a, Message>>, state: &'a State) {
    let palette = colors::palette();
    rows.push(heading("Live hosts"));
    let pattern = text_input("-live-", &state.pattern)
        .on_input(|text| msg(Msg::PatternInput(text)))
        .size(LABEL_SIZE)
        .padding([3, 6])
        .width(Length::Fixed(TEXT_FIELD_WIDTH));
    rows.push(setting(
        tr("Live host pattern").to_owned(),
        Some(tr("Comma-separated, e.g. -live-, *-prod-*").to_owned()),
        pattern.into(),
    ));
    if !config::usable_text(state.pattern.trim()) {
        rows.push(error_hint(tr("The pattern is too long (at most 200 characters).").to_owned()));
    }
    let live = crate::guard::is_live(&state.sample, state.pattern.trim());
    let verdict = if live { tr("live") } else { tr("not live") };
    let verdict_color = if live { palette.copper } else { palette.text_muted };
    let sample = text_input(SAMPLE_HOST, &state.sample)
        .on_input(|text| msg(Msg::SampleInput(text)))
        .size(LABEL_SIZE)
        .padding([3, 6])
        .width(Length::Fixed(TEXT_FIELD_WIDTH - 70.0));
    let verdict = text(format!("→ {verdict}")).size(LABEL_SIZE).color(to_iced(verdict_color));
    let tester = row![sample, container(verdict).width(Length::Fixed(VERDICT_WIDTH))]
        .spacing(6)
        .align_y(iced::Alignment::Center);
    rows.push(setting(tr("Try a host name").to_owned(), None, tester.into()));

    let (commands, too_long) = commands_from_text(&state.commands.text());
    let is_default = commands == config::default_confirm_commands();
    rows.push(
        column![
            text(tr("Commands that need confirmation on live hosts")).size(LABEL_SIZE),
            muted(tr("One per line. Options may come in any order; sudo and the like are ignored.").to_owned()),
        ]
        .spacing(2)
        .into(),
    );
    rows.push(
        text_editor(&state.commands)
            .on_action(|action| msg(Msg::Commands(action)))
            .size(LABEL_SIZE)
            .padding(6)
            .height(Length::Fixed(COMMANDS_HEIGHT))
            .into(),
    );
    let status = if commands.is_empty() {
        tr("No confirmation on live hosts.").to_owned()
    } else {
        count_text(commands.len(), "1 command", "{count} commands")
    };
    rows.push(
        row![
            muted(status),
            space::horizontal(),
            action_button("Reset to defaults", (!is_default).then_some(Msg::ResetCommands), false),
        ]
        .align_y(iced::Alignment::Center)
        .into(),
    );
    if too_long {
        rows.push(error_hint(tr("Lines longer than 200 characters are ignored.").to_owned()));
    }
    if commands.len() > MAX_CONFIRM_COMMANDS {
        rows.push(error_hint(tr("Only the first 100 commands are used.").to_owned()));
    }
}

fn history_section<'a>(rows: &mut Vec<Element<'a, Message>>, state: &'a State) {
    rows.push(heading("History"));
    if state.history_path.is_none() {
        rows.push(muted(tr("Not available: no folder for the history.").to_owned()));
        return;
    }
    let hint = match &state.history_count {
        Ok(count) => count_text(*count, "1 entry", "{count} entries"),
        Err(err) => err.clone(),
    };
    let control: Element<'a, Message> = if state.confirm_clear {
        let question = match &state.history_count {
            Ok(count) => count_text(*count, "Clear 1 entry?", "Clear {count} entries?"),
            Err(_) => tr("Clear the history?").to_owned(),
        };
        row![
            text(question).size(LABEL_SIZE),
            action_button("Clear", Some(Msg::ClearHistoryConfirm), true),
            action_button("Cancel", Some(Msg::ClearHistoryCancel), false),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center)
        .into()
    } else {
        let empty = state.history_count == Ok(0);
        action_button("Clear history", (!empty).then_some(Msg::ClearHistory), false)
    };
    rows.push(setting(tr("Hosts opened before").to_owned(), Some(hint), control));
    if state.history_cleared {
        rows.push(muted(tr("History cleared.").to_owned()));
    }
    if let Some(err) = &state.history_error {
        rows.push(error_hint(err.clone()));
    }
}

fn lists_section<'a>(rows: &mut Vec<Element<'a, Message>>, state: &'a State) {
    rows.push(heading("Host lists"));
    if state.lists_path.is_none() {
        rows.push(muted(tr("Not available: no folder for the host lists.").to_owned()));
        return;
    }
    if let Some(err) = &state.lists_error {
        rows.push(error_hint(err.clone()));
    }
    if state.lists.is_empty() && state.lists_error.is_none() {
        rows.push(muted(tr("No host lists yet.").to_owned()));
    }
    for list in &state.lists {
        match &state.editor {
            Some(editor) if editor.original.as_deref() == Some(list.name.as_str()) => rows.push(list_editor(editor)),
            _ => rows.push(list_row(state, list)),
        }
    }
    match &state.editor {
        Some(editor) if editor.original.is_none() => rows.push(list_editor(editor)),
        _ => rows.push(
            row![space::horizontal(), action_button("New list", state.editor.is_none().then_some(Msg::NewList), false)].into(),
        ),
    }
}

fn list_row<'a>(state: &'a State, list: &'a HostList) -> Element<'a, Message> {
    let hosts = fill(tr("Hosts: {count}"), &[("count", &list.hosts.len().to_string())]);
    let details = match &list.user {
        Some(user) => format!("{} · {hosts}", hosts::printable(user)),
        None => hosts,
    };
    let texts = column![text(hosts::printable(&list.name)).size(LABEL_SIZE), muted(details)].spacing(2);
    let controls: Element<'a, Message> = if state.confirm_delete.as_deref() == Some(list.name.as_str()) {
        row![
            text(tr("Delete this list?")).size(LABEL_SIZE),
            action_button("Delete", Some(Msg::DeleteConfirm), true),
            action_button("Cancel", Some(Msg::DeleteCancel), false),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center)
        .into()
    } else {
        let idle = state.editor.is_none();
        row![
            action_button("Edit", idle.then(|| Msg::EditList(list.name.clone())), false),
            action_button("Delete", idle.then(|| Msg::DeleteList(list.name.clone())), false),
        ]
        .spacing(6)
        .into()
    };
    row![container(texts).width(Length::Fill), controls].spacing(12).align_y(iced::Alignment::Center).into()
}

fn list_editor(editor: &ListEditor) -> Element<'_, Message> {
    let palette = colors::palette();
    let field = |placeholder: &'static str, value: &str, on_input: fn(String) -> Msg| {
        text_input(tr(placeholder), value)
            .on_input(move |text| msg(on_input(text)))
            .size(LABEL_SIZE)
            .padding([3, 6])
            .width(Length::Fixed(TEXT_FIELD_WIDTH))
    };
    let mut content = column![
        setting(tr("Name").to_owned(), None, field("e.g. DNS live", &editor.name, Msg::EditorName).into()),
        setting(
            tr("User name").to_owned(),
            Some(tr("Empty: the ssh default.").to_owned()),
            field("", &editor.user, Msg::EditorUser).into(),
        ),
        text(tr("Hosts")).size(LABEL_SIZE),
        text_editor(&editor.hosts)
            .placeholder(tr("One per line, or separated by spaces or commas"))
            .on_action(|action| msg(Msg::EditorHosts(action)))
            .size(LABEL_SIZE)
            .padding(6)
            .height(Length::Fixed(LIST_HOSTS_HEIGHT)),
        muted(fill(tr("Valid hosts: {count}"), &[("count", &editor.parsed.valid.len().to_string())])),
    ]
    .spacing(8);
    if !editor.parsed.invalid.is_empty() {
        let shown: Vec<String> = editor.parsed.invalid.iter().take(10).map(|token| hosts::printable(token)).collect();
        let mut invalid = shown.join(", ");
        if editor.parsed.invalid.len() > shown.len() {
            invalid += ", …";
        }
        content = content.push(error_hint(fill(tr("Invalid: {entries}"), &[("entries", &invalid)])));
    }
    if let Some(err) = &editor.error {
        content = content.push(error_hint(err.clone()));
    }
    content = content.push(row![
        space::horizontal(),
        action_button("Cancel", Some(Msg::EditorCancel), false),
        action_button("Save", Some(Msg::EditorSave), false),
    ]
    .spacing(6));
    container(content)
        .padding(10)
        .width(Length::Fill)
        .style(move |_theme| container::Style {
            background: Some(Background::Color(Color { a: 0.12, ..to_iced(palette.accent) })),
            border: Border { color: to_iced(palette.border_inactive), width: 1.0, radius: 4.0.into() },
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::Connect;

    /// A temporary directory that is removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "patina-settings-hosts-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn state(dir: &TempDir) -> State {
        State::with_paths(Some(dir.0.join("hosts.toml")), Some(dir.0.join("history.json")))
    }

    fn list(name: &str, user: Option<&str>, hosts: &[&str]) -> HostList {
        HostList { name: name.into(), user: user.map(String::from), hosts: hosts.iter().map(|h| h.to_string()).collect() }
    }

    fn type_text(content: &str) -> Vec<Msg> {
        let edit = |edit| text_editor::Action::Edit(edit);
        let mut actions = vec![Msg::Commands(text_editor::Action::SelectAll), Msg::Commands(edit(text_editor::Edit::Delete))];
        actions.push(Msg::Commands(edit(text_editor::Edit::Paste(std::sync::Arc::new(content.to_owned())))));
        actions
    }

    fn editor_hosts(state: &mut State, content: &str, settings: &Settings) {
        let edit = |edit| Msg::EditorHosts(text_editor::Action::Edit(edit));
        let _ = state.update(Msg::EditorHosts(text_editor::Action::SelectAll), settings);
        let _ = state.update(edit(text_editor::Edit::Delete), settings);
        let _ = state.update(edit(text_editor::Edit::Paste(std::sync::Arc::new(content.to_owned()))), settings);
    }

    #[test]
    fn per_tab_input_is_limited_to_the_config_range() {
        assert_eq!(parse_per_tab("1"), Some(MIN_HOSTS_PER_TAB));
        assert_eq!(parse_per_tab(" 12 "), Some(12));
        assert_eq!(parse_per_tab("64"), Some(MAX_HOSTS_PER_TAB));
        for bad in ["", "0", "65", "-3", "1.5", "x", "99999999999"] {
            assert_eq!(parse_per_tab(bad), None, "{bad:?}");
        }
        // Values from the stepper or elsewhere are clamped.
        let base = Settings::default();
        assert_eq!(Change::HostsPerTab(0).applied_to(&base).hosts.per_tab, MIN_HOSTS_PER_TAB);
        assert_eq!(Change::HostsPerTab(1000).applied_to(&base).hosts.per_tab, MAX_HOSTS_PER_TAB);
        // Typed text: invalid stays visible and applies nothing; valid applies.
        let mut state = State::with_paths(None, None);
        assert_eq!(state.update(Msg::PerTabInput("80".into()), &base), None);
        assert_eq!(per_tab_text(state.per_tab_edit.as_deref(), base.hosts.per_tab), "80");
        let new = state.update(Msg::PerTabInput("20".into()), &base).expect("applied");
        assert_eq!(new.hosts.per_tab, 20);
        assert_eq!(per_tab_text(Some("20"), 12), "12", "the value wins once it changed elsewhere");
    }

    #[test]
    fn commands_text_becomes_a_clean_list() {
        let (commands, too_long) = commands_from_text("  rm -rf \n\n\treboot\t now \n   \nmkfs");
        assert_eq!(commands, ["rm -rf", "reboot now", "mkfs"]);
        assert!(!too_long);
        let long = "x".repeat(201);
        let (commands, too_long) = commands_from_text(&format!("dd\n{long}\n"));
        assert_eq!(commands, ["dd"]);
        assert!(too_long);
        assert_eq!(commands_from_text("").0, Vec::<String>::new());
        assert_eq!(commands_from_text(&commands_text(&config::default_confirm_commands())).0, config::default_confirm_commands());
    }

    #[test]
    fn text_edits_apply_after_a_pause_not_per_keystroke() {
        let settings = Settings::default();
        let mut state = State::with_paths(None, None);
        state.open(&settings);
        for msg in type_text("rm -rf\n\n  dd  \n") {
            assert_eq!(state.update(msg, &settings), None, "nothing is saved while typing");
        }
        assert_eq!(state.update(Msg::PatternInput(" prod-* ".into()), &settings), None);
        let since = state.pending_since.expect("pending");
        assert_eq!(state.update(Msg::Tick(since + SAVE_DELAY / 2), &settings), None, "too early");
        let new = state.update(Msg::Tick(since + SAVE_DELAY), &settings).expect("applied after the pause");
        assert_eq!(new.broadcast.confirm_commands, ["rm -rf", "dd"]);
        assert_eq!(new.broadcast.live_pattern, "prod-*");
        assert_eq!(state.pending_since, None);
        assert_eq!(state.update(Msg::Tick(since + SAVE_DELAY * 4), &new), None, "nothing left to apply");
        // Moving the cursor is no edit.
        let _ = state.update(Msg::Commands(text_editor::Action::Move(text_editor::Motion::Up)), &new);
        assert_eq!(state.pending_since, None);
        // A pattern the config file would reject stays unapplied.
        let _ = state.update(Msg::PatternInput("p".repeat(201)), &new);
        assert_eq!(state.flush(&new), None);
    }

    #[test]
    fn reset_restores_the_default_commands_at_once() {
        let mut settings = Settings::default();
        settings.broadcast.confirm_commands = vec!["dd".into()];
        let mut state = State::with_paths(None, None);
        state.open(&settings);
        assert_eq!(state.commands.text().trim_end(), "dd");
        let new = state.update(Msg::ResetCommands, &settings).expect("applied");
        assert_eq!(new.broadcast.confirm_commands, config::default_confirm_commands());
        assert_eq!(commands_from_text(&state.commands.text()).0, config::default_confirm_commands());
        assert_eq!(state.pending_since, None);
    }

    #[test]
    fn reloaded_settings_show_unless_the_user_is_typing() {
        let settings = Settings::default();
        let mut state = State::with_paths(None, None);
        state.open(&settings);
        let mut outside = settings.clone();
        outside.broadcast.live_pattern = "prod-*".into();
        outside.broadcast.confirm_commands = vec!["halt".into()];
        state.settings_reloaded(&outside);
        assert_eq!(state.pattern, "prod-*");
        assert_eq!(state.commands.text().trim_end(), "halt");
        let _ = state.update(Msg::PatternInput("typing".into()), &outside);
        state.settings_reloaded(&settings);
        assert_eq!(state.pattern, "typing");
    }

    #[test]
    fn list_hosts_are_parsed_and_user_tokens_rejected() {
        let parsed = parse_hosts("web01, web02\tweb01\nroot@db1 -bad #comment");
        assert_eq!(parsed.valid, ["web01", "web02"]);
        assert_eq!(parsed.invalid, ["-bad", "root@db1"]);
    }

    #[test]
    fn list_editor_validates_before_saving() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        assert!(state.lists.is_empty());
        let _ = state.update(Msg::NewList, &settings);
        // Nothing typed: no hosts.
        let _ = state.update(Msg::EditorName("DNS live".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert_eq!(state.editor.as_ref().and_then(|e| e.error.as_deref()), Some("Add at least one host."));
        // Invalid entries block saving.
        editor_hosts(&mut state, "dns-live-01 -oProxyCommand=x", &settings);
        assert_eq!(state.editor.as_ref().map(|e| e.parsed.invalid.clone()), Some(vec!["-oProxyCommand=x".to_owned()]));
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.as_ref().is_some_and(|e| e.error.is_some()));
        // Empty name and invalid user are reported by `normalized`.
        editor_hosts(&mut state, "dns-live-01\ndns-live-02\nDNS-LIVE-01", &settings);
        let _ = state.update(Msg::EditorName("  ".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.as_ref().and_then(|e| e.error.as_deref()).is_some_and(|e| e.contains("name")));
        let _ = state.update(Msg::EditorName(" DNS live ".into()), &settings);
        let _ = state.update(Msg::EditorUser("-root".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.as_ref().and_then(|e| e.error.as_deref()).is_some_and(|e| e.contains("-root")));
        assert!(!path.exists(), "nothing written so far");
        // Valid: saved, editor closed, list shown.
        let _ = state.update(Msg::EditorUser(" root ".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.is_none());
        let want = list("DNS live", Some("root"), &["dns-live-01", "dns-live-02"]);
        assert_eq!(lists::load(&path).unwrap(), [want.clone()]);
        assert_eq!(state.lists, [want]);
        // A second new list may not take the same name.
        let _ = state.update(Msg::NewList, &settings);
        let _ = state.update(Msg::EditorName("DNS live".into()), &settings);
        editor_hosts(&mut state, "other", &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.as_ref().and_then(|e| e.error.as_deref()).is_some_and(|e| e.contains("already exists")));
        let _ = state.update(Msg::EditorCancel, &settings);
        assert!(state.editor.is_none());
        assert_eq!(lists::load(&path).unwrap().len(), 1);
    }

    #[test]
    fn renaming_a_list_removes_the_old_one() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        lists::save(&path, &[list("A", None, &["a1"]), list("B", None, &["b1"])]).unwrap();
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        let _ = state.update(Msg::EditList("A".into()), &settings);
        let editor = state.editor.as_ref().expect("editor");
        assert_eq!((editor.name.as_str(), editor.hosts.text().trim_end()), ("A", "a1"));
        // Renaming onto another list is refused.
        let _ = state.update(Msg::EditorName("B".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.as_ref().is_some_and(|e| e.error.is_some()));
        let _ = state.update(Msg::EditorName("C".into()), &settings);
        editor_hosts(&mut state, "a1 a2", &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.is_none());
        let names: Vec<_> = lists::load(&path).unwrap().into_iter().map(|l| (l.name, l.hosts)).collect();
        assert_eq!(names, [("B".to_owned(), vec!["b1".to_owned()]), ("C".to_owned(), vec!["a1".to_owned(), "a2".to_owned()])]);
        // Saving under the same name replaces in place.
        let _ = state.update(Msg::EditList("C".into()), &settings);
        let _ = state.update(Msg::EditorUser("admin".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert_eq!(lists::load(&path).unwrap()[1].user.as_deref(), Some("admin"));
    }

    #[test]
    fn deleting_a_list_asks_first() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        lists::save(&path, &[list("A", None, &["a1"]), list("B", None, &["b1"])]).unwrap();
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        let _ = state.update(Msg::DeleteList("A".into()), &settings);
        assert_eq!(state.confirm_delete.as_deref(), Some("A"));
        let _ = state.update(Msg::DeleteCancel, &settings);
        assert_eq!(lists::load(&path).unwrap().len(), 2);
        let _ = state.update(Msg::DeleteList("A".into()), &settings);
        let _ = state.update(Msg::DeleteConfirm, &settings);
        assert_eq!(state.confirm_delete, None);
        assert_eq!(state.lists, [list("B", None, &["b1"])]);
        assert_eq!(lists::load(&path).unwrap(), state.lists);
    }

    #[test]
    fn unreadable_lists_are_shown_as_an_error_and_not_overwritten() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        std::fs::write(&path, "[[list]\nname = ").unwrap();
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        assert!(state.lists_error.is_some());
        let _ = state.update(Msg::NewList, &settings);
        let _ = state.update(Msg::EditorName("New".into()), &settings);
        editor_hosts(&mut state, "web01", &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.as_ref().is_some_and(|e| e.error.is_some()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[[list]\nname = ");
    }

    #[test]
    fn clearing_the_history_asks_with_the_count() {
        let dir = TempDir::new();
        let path = dir.0.join("history.json");
        history::record(&path, "web01", None, Connect::Ssh).unwrap();
        history::record(&path, "web02", Some("root"), Connect::Ssh).unwrap();
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        assert_eq!(state.history_count, Ok(2));
        let _ = state.update(Msg::ClearHistory, &settings);
        assert!(state.confirm_clear);
        let _ = state.update(Msg::ClearHistoryCancel, &settings);
        assert!(!state.confirm_clear);
        assert_eq!(history::load(&path).unwrap().len(), 2);
        let _ = state.update(Msg::ClearHistory, &settings);
        let _ = state.update(Msg::ClearHistoryConfirm, &settings);
        assert!(!state.confirm_clear && state.history_cleared);
        assert_eq!(state.history_count, Ok(0));
        assert!(!path.exists());
        assert!(history::load(&path).unwrap().is_empty());
    }

    #[test]
    fn page_builds_in_every_state_and_language() {
        let _ = crate::view::measure_cell(14.0);
        let dir = TempDir::new();
        lists::save(&dir.0.join("hosts.toml"), &[list("A", Some("root"), &["a1"]), list("B", None, &["b1", "b2"])]).unwrap();
        let settings = Settings::default();
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            for mut state in [State::with_paths(None, None), state(&dir)] {
                state.open(&settings);
                let _ = view(&state, &settings);
                let _ = state.update(Msg::PerTabInput("0".into()), &settings);
                let _ = state.update(Msg::PatternInput("x".repeat(300)), &settings);
                let _ = state.update(Msg::ClearHistory, &settings);
                let _ = state.update(Msg::DeleteList("A".into()), &settings);
                let _ = view(&state, &settings);
                let _ = state.update(Msg::EditList("B".into()), &settings);
                editor_hosts(&mut state, "ok -bad root@x", &settings);
                let _ = view(&state, &settings);
                let _ = state.update(Msg::EditorCancel, &settings);
                let _ = state.update(Msg::NewList, &settings);
                let _ = view(&state, &settings);
            }
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn indirect_texts_have_german_translations() {
        // Texts that reach `tr()` through a parameter (headings, buttons, counts).
        let source = include_str!("settings_hosts.rs");
        let view_part = &source[..source.find("#[cfg(test)]").expect("tests")];
        let mut keys = Vec::new();
        for call in ["heading(\"", "action_button(\"", "field(\""] {
            for part in view_part.split(call).skip(1) {
                keys.push(&part[..part.find('"').expect("closing quote")]);
            }
        }
        for part in view_part.split("count_text(").skip(1) {
            let line = part.lines().next().unwrap_or("");
            keys.extend(line.split('"').skip(1).step_by(2).take(2));
        }
        assert!(keys.len() > 15, "{keys:?}");
        crate::i18n::set_language(crate::i18n::Lang::De);
        let identical = ["Broadcast", "Hosts", "Name", "live", "Teleport (tsh)", "Hosts & Broadcast", "Hosts: {count}", ""];
        let missing: Vec<_> = keys.iter().filter(|key| !identical.contains(key) && tr_dynamic(key) == **key).collect();
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert!(missing.is_empty(), "missing German text: {missing:?}");
    }

    /// `tr` for a text that is not `'static` in the test (leaked once per key).
    fn tr_dynamic(key: &str) -> &'static str {
        tr(Box::leak(key.to_owned().into_boxed_str()))
    }
}
