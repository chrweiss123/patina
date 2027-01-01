// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Hosts & Broadcast" page of the settings dialog.
//!
//! Toggles and choices emit `Message::Set(Change)` like on the other pages. The
//! hosts-per-tab field applies as soon as it holds a valid number (like the
//! other number fields). The live host pattern and the command list are free
//! text: they are applied once typing pauses (see [`SaveTimer`]), when the page is
//! left and when the dialog closes, so the config file is not rewritten on
//! every keystroke.
//!
//! Host lists, host notes and the history are separate files: they are written at once on
//! Save, Delete and Clear through `hosts::lists` and `hosts::history`, never
//! through the config.

use crate::present_view::{text, text_input};
use std::path::{Path, PathBuf};
use std::time::Instant;

use iced::widget::{column, container, row, space, text_editor};
use iced::{Background, Border, Element, Length, Subscription};

use crate::cleantext::same_name;
use crate::config::{
    self, GroupLayout, Settings, MAX_CONFIRM_COMMANDS, MAX_HOSTS_PER_TAB, MIN_HOSTS_PER_TAB,
};
use crate::focus::{self, Spec};
use crate::hostdialog::UserMode;
use crate::hosts::lists::{HostList, HostNote, ListHost, ListUser};
use crate::hosts::{self, history, lists};
use crate::i18n::{count_text, fill, tr};
use crate::listwindow;
use crate::overlay;
use crate::settings_pages::{
    button_of, card_row, confirm_row, error_hint, field, locked_value, muted, page, range_hint,
    row_label, section, segmented, segmented_of, setting, step_targets, stepper, stepper_value,
    switch, switch_with, text_area, value_input, SaveTimer,
};
use crate::settings_ui::{Change, Message};
use crate::theme::{self, dim, ButtonKind};

const TEXT_FIELD_WIDTH: f32 = 220.0;
/// Width of the "Other user" field of the list editor (beside the user choice).
const LIST_USER_WIDTH: f32 = 150.0;
/// Room for "→ not live" / "→ nicht live" after the pattern tester.
const VERDICT_WIDTH: f32 = 100.0;
const COMMANDS_HEIGHT: f32 = 140.0;
/// The editor of the own redaction patterns (evidence log).
const REDACT_PATTERNS_HEIGHT: f32 = 90.0;
const LIST_HOSTS_HEIGHT: f32 = 110.0;
/// The editor of the host notes.
const NOTES_HEIGHT: f32 = 110.0;
/// Invalid note lines named below the editor (the rest are counted in).
const SHOWN_NOTE_PROBLEMS: usize = 3;
/// Host name shown in the pattern tester until the user types one.
const SAMPLE_HOST: &str = "dns-live-01";

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    PerTabInput(String),
    PatternInput(String),
    /// Text typed into the folder field of the recording section (Terminal page).
    FolderInput(String),
    /// Text typed into the field of the host patterns that start the evidence log by themselves.
    AutoHostsInput(String),
    /// Text typed into the field of the hosts that never share an ssh connection.
    ShareExceptInput(String),
    /// An edit in the own redaction patterns of the evidence log.
    RedactPatterns(text_editor::Action),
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
    EditorUserMode(UserMode),
    EditorUser(String),
    EditorHosts(text_editor::Action),
    EditorDeviceOnly(bool),
    EditorSave,
    EditorCancel,
    NotesEdit(text_editor::Action),
    NotesSave,
    NotesRevert,
    /// The box of a long list of host lists was scrolled.
    ListsScrolled(listwindow::View),
    /// The sections of connection types and serial consoles (`settings_conn.rs`).
    Conn(crate::settings_conn::Msg),
    /// The table of the hosts of the inventory (`settings_inventory.rs`).
    Inventory(crate::settings_inventory::Msg),
    /// The section of the connection checks (`modules/checks/settings.rs`).
    Checks(crate::modules::checks::settings::Msg),
}

/// The inline editor of one host list.
pub struct ListEditor {
    /// Name of the list being edited; `None` for a new list.
    pub original: Option<String>,
    pub name: String,
    /// Which user the hosts without their own get.
    pub mode: UserMode,
    /// The "Other user" field (kept while another mode is chosen).
    pub user: String,
    pub hosts: text_editor::Content,
    /// The hosts text, parsed after every edit.
    pub parsed: ParsedHosts,
    /// "Only on this device": an export leaves the list out.
    pub device_only: bool,
    pub error: Option<String>,
}

/// Hosts of the list editor: valid entries (without duplicates) and rejected tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedHosts {
    pub valid: Vec<ListHost>,
    pub invalid: Vec<String>,
}

/// Splits the hosts text of a list (any separator, see `hosts::parse_list`);
/// `user@host` gives a host its own user.
pub fn parse_hosts(text: &str) -> ParsedHosts {
    let parsed = hosts::parse_list(text);
    ParsedHosts {
        valid: parsed.valid.into_iter().map(ListHost::from).collect(),
        invalid: parsed.invalid,
    }
}

/// What is wrong with a line of the host notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteProblem {
    /// The first word is no host name (or has a user).
    NotAHost,
    /// Nothing after the host name.
    NoText,
    /// The host has a note on a line above.
    Twice,
}

/// The host notes typed into the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedNotes {
    pub notes: Vec<HostNote>,
    /// The lines (numbered from 1) that are no note, and why.
    pub invalid: Vec<(usize, NoteProblem)>,
    /// Notes longer than `lists::MAX_NOTE_CHARS` characters (they are cut).
    pub too_long: usize,
}

/// The notes text of the page: one note per line, the host name first, then the note (cleaned,
/// see `lists::sanitize_note`). Blank lines are skipped.
pub fn parse_notes(text: &str) -> ParsedNotes {
    let mut out = ParsedNotes::default();
    let mut seen = std::collections::HashSet::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let number = index + 1;
        let (host, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        if !hosts::launch::validate_host(host) {
            out.invalid.push((number, NoteProblem::NotAHost));
            continue;
        }
        let Some(note) = lists::sanitize_note(rest) else {
            out.invalid.push((number, NoteProblem::NoText));
            continue;
        };
        if !seen.insert(lists::note_key(host)) {
            out.invalid.push((number, NoteProblem::Twice));
            continue;
        }
        if crate::cleantext::one_line(rest).chars().count() > lists::MAX_NOTE_CHARS {
            out.too_long += 1;
        }
        out.notes.push(HostNote {
            host: host.to_owned(),
            text: note,
        });
    }
    out
}

/// The notes as the page shows them: one per line.
fn notes_text(notes: &[HostNote]) -> String {
    notes
        .iter()
        .map(|note| format!("{} {}", note.host, note.text))
        .collect::<Vec<_>>()
        .join("\n")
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

/// The own redaction patterns of the editor text, one per line (blank lines skipped), and
/// the lines (numbered from 1) with what is wrong with them. Patterns the config file would
/// refuse are left out; those that do not compile are kept (the redaction skips them) and
/// reported too.
pub fn redact_patterns_from_text(text: &str) -> (Vec<String>, Vec<(usize, String)>) {
    let mut patterns = Vec::new();
    let mut problems = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let number = index + 1;
        if !config::redact_pattern_ok(line) {
            let problem = if line.chars().count() > crate::rules::MAX_PATTERN_CHARS {
                tr("The pattern is too long (at most 512 characters).")
            } else {
                tr("The pattern contains invisible characters.")
            };
            problems.push((number, problem.to_owned()));
            continue;
        }
        if let Err(err) = crate::rules::pattern::compile(line, true, false) {
            problems.push((number, pattern_problem(&err)));
        }
        patterns.push(line.to_owned());
    }
    (patterns, problems)
}

/// What is wrong with a pattern, as the rules editor says it.
fn pattern_problem(err: &crate::rules::pattern::PatternError) -> String {
    use crate::rules::pattern::PatternError;
    let invalid = |detail: &str| {
        fill(
            tr("The regular expression is not valid: {error}"),
            &[("error", detail)],
        )
    };
    match err {
        PatternError::Invalid(detail) => invalid(detail),
        // Blank lines are skipped before.
        PatternError::Empty => invalid(""),
        PatternError::TooLong => tr("The pattern is too long (at most 512 characters).").to_owned(),
        PatternError::TooComplex => tr("The regular expression is too complex.").to_owned(),
    }
}

/// Hosts per tab typed by the user: a whole number within the allowed range.
pub fn parse_per_tab(text: &str) -> Option<u32> {
    let count: u32 = text.trim().parse().ok()?;
    (MIN_HOSTS_PER_TAB..=MAX_HOSTS_PER_TAB)
        .contains(&count)
        .then_some(count)
}

/// The text of the hosts-per-tab field (see `settings_pages::scrollback_text`).
pub fn per_tab_text(edit: Option<&str>, current: u32) -> String {
    match edit {
        Some(typed) if parse_per_tab(typed).is_none_or(|count| count == current) => {
            typed.to_owned()
        }
        _ => current.to_string(),
    }
}

pub struct State {
    lists_path: Option<PathBuf>,
    history_path: Option<PathBuf>,
    /// Typed hosts-per-tab text that has not (yet) become the value.
    pub per_tab_edit: Option<String>,
    pub pattern: String,
    /// Typed folder for recordings that is not applied yet (`None`: the setting is shown).
    pub folder: Option<String>,
    /// The folder recordings go to when the setting is empty, as shown (`~` for the home folder).
    pub default_folder: String,
    /// Typed host patterns for the automatic evidence log, not applied yet (`None`: the
    /// setting is shown); applied like the folder.
    pub auto_hosts: Option<String>,
    auto_hosts_edited: bool,
    /// Typed host patterns that never share an ssh connection, not applied yet (`None`: the
    /// setting is shown); applied like the folder.
    pub share_except: Option<String>,
    share_except_edited: bool,
    /// Why Patina leaves connection sharing to ssh or cannot share here (see `sshmux_app.rs`),
    /// shown under the switch; set by the application when the dialog opens.
    pub sharing_note: Option<String>,
    /// The editor of the own redaction patterns, parsed after every change of its text (see
    /// `redact_patterns_from_text`); applied like the commands.
    pub redact_patterns: text_editor::Content,
    redact_parsed: (Vec<String>, Vec<(usize, String)>),
    redact_patterns_edited: bool,
    /// Which of the pending texts were edited (the others are not read: their fields may never have been shown).
    pattern_edited: bool,
    commands_edited: bool,
    /// The folder was typed in since it was last applied: only then is it applied, so a folder
    /// typed earlier never undoes a change made to the file outside on a later flush.
    folder_edited: bool,
    pub sample: String,
    pub commands: text_editor::Content,
    /// The commands editor parsed after every change of its text (see `commands_from_text`),
    /// and whether that is the default list.
    commands_parsed: (Vec<String>, bool),
    commands_default: bool,
    /// When the pattern, folder and command edits are applied.
    pub save: SaveTimer,
    /// `Ok(entries)`, or the error of reading the history.
    pub history_count: Result<usize, String>,
    pub confirm_clear: bool,
    pub history_cleared: bool,
    pub history_error: Option<String>,
    pub lists: Vec<HostList>,
    pub lists_error: Option<String>,
    pub confirm_delete: Option<String>,
    pub editor: Option<ListEditor>,
    /// Where the box of a long list of host lists is scrolled to.
    pub lists_view: listwindow::View,
    /// The host notes being edited, parsed after every edit, and as they are stored.
    pub notes: text_editor::Content,
    pub notes_parsed: ParsedNotes,
    pub notes_stored: Vec<HostNote>,
    /// Reading or saving the notes failed.
    pub notes_error: Option<String>,
    /// "Saved", or the backup the save made.
    pub notes_notice: Option<String>,
    /// The notes a save just wrote, for the application to show (see `take_saved_notes`).
    saved_notes: Option<Vec<HostNote>>,
    /// The connection types and serial consoles (`settings_conn.rs`).
    pub conn: crate::settings_conn::Page,
    /// The hosts of the inventory (`settings_inventory.rs`).
    pub inventory: crate::settings_inventory::Page,
    /// The connection checks (`modules/checks/settings.rs`).
    pub checks: crate::modules::checks::settings::Page,
}

impl State {
    /// State with the real files (`None` in tests).
    pub fn new() -> Self {
        let mut state = Self::with_paths(
            crate::inventory_lists::default_path(),
            history::default_path(),
        );
        state.conn = crate::settings_conn::Page::new();
        let env = crate::recorder::Env::from_process();
        state.default_folder = crate::recorder::default_folder(&env)
            .map(|path| crate::recorder::display_path(&path, env.home.as_deref()))
            .unwrap_or_default();
        state
    }

    pub fn with_paths(lists_path: Option<PathBuf>, history_path: Option<PathBuf>) -> Self {
        Self {
            lists_path,
            history_path,
            per_tab_edit: None,
            pattern: String::new(),
            folder: None,
            default_folder: String::new(),
            auto_hosts: None,
            auto_hosts_edited: false,
            share_except: None,
            share_except_edited: false,
            sharing_note: None,
            redact_patterns: text_editor::Content::new(),
            redact_parsed: (Vec::new(), Vec::new()),
            redact_patterns_edited: false,
            pattern_edited: false,
            commands_edited: false,
            folder_edited: false,
            sample: SAMPLE_HOST.to_owned(),
            commands: text_editor::Content::new(),
            commands_parsed: (Vec::new(), false),
            commands_default: config::default_confirm_commands().is_empty(),
            save: SaveTimer::default(),
            history_count: Ok(0),
            confirm_clear: false,
            history_cleared: false,
            history_error: None,
            lists: Vec::new(),
            lists_error: None,
            confirm_delete: None,
            editor: None,
            lists_view: listwindow::View::default(),
            notes: text_editor::Content::new(),
            notes_parsed: ParsedNotes::default(),
            notes_stored: Vec::new(),
            notes_error: None,
            notes_notice: None,
            saved_notes: None,
            conn: crate::settings_conn::Page::with_path(None),
            inventory: crate::settings_inventory::Page::new(),
            checks: crate::modules::checks::settings::Page::default(),
        }
    }

    /// Parses the commands editor anew (after every change of its text).
    fn parse_commands(&mut self) {
        self.commands_parsed = commands_from_text(&self.commands.text());
        self.commands_default = self.commands_parsed.0 == config::default_confirm_commands();
    }

    /// Shows `patterns` in the editor of the own redaction patterns.
    fn show_redact_patterns(&mut self, patterns: &[String]) {
        self.redact_patterns = text_editor::Content::with_text(&patterns.join("\n"));
        self.redact_parsed = redact_patterns_from_text(&self.redact_patterns.text());
    }

    /// `inventory.json` (`None` in tests).
    pub fn lists_path(&self) -> Option<&Path> {
        self.lists_path.as_deref()
    }

    /// The page is shown: read the files once and fill the text fields.
    pub fn open(&mut self, settings: &Settings) {
        self.per_tab_edit = None;
        self.save.clear();
        self.pattern_edited = false;
        self.commands_edited = false;
        // A typed folder that waited is not applied any more (the timer is cleared): the field
        // shows the setting again.
        self.folder_edited = false;
        self.folder = None;
        self.auto_hosts_edited = false;
        self.auto_hosts = None;
        self.share_except_edited = false;
        self.share_except = None;
        self.redact_patterns_edited = false;
        self.show_redact_patterns(&settings.recording.redact_patterns);
        self.pattern = settings.broadcast.live_pattern.clone();
        self.commands =
            text_editor::Content::with_text(&commands_text(&settings.broadcast.confirm_commands));
        self.parse_commands();
        self.confirm_clear = false;
        self.history_cleared = false;
        self.history_error = None;
        self.history_count = match &self.history_path {
            Some(path) => history::load(path).map(|entries| entries.len()),
            None => Ok(0),
        };
        self.confirm_delete = None;
        self.editor = None;
        match self.read_file() {
            Ok(file) => {
                self.show_lists(self.read_lists().or(Ok(file.lists)));
                self.show_notes(Ok(file.notes));
            }
            Err(err) => {
                self.show_lists(Err(err.clone()));
                self.show_notes(Err(err));
            }
        }
        self.notes_notice = None;
        self.conn.open(self.lists_path.as_deref());
        self.inventory.open(self.lists_path.clone());
    }

    /// The notes the page wrote since the last call: the panes and the host picker show them.
    pub fn take_saved_notes(&mut self) -> Option<Vec<HostNote>> {
        self.saved_notes.take()
    }

    /// The typed notes differ from the stored ones.
    pub fn notes_changed(&self) -> bool {
        !self.notes_parsed.invalid.is_empty() || self.notes_parsed.notes != self.notes_stored
    }

    /// The settings changed from outside (config file): show them unless the
    /// user is typing.
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        self.per_tab_edit = None;
        if self.save.pending() {
            return;
        }
        self.folder = None;
        self.auto_hosts = None;
        self.share_except = None;
        if redact_patterns_from_text(&self.redact_patterns.text()).0
            != settings.recording.redact_patterns
        {
            self.show_redact_patterns(&settings.recording.redact_patterns);
        }
        self.pattern = settings.broadcast.live_pattern.clone();
        if commands_from_text(&self.commands.text()).0 != settings.broadcast.confirm_commands {
            self.commands = text_editor::Content::with_text(&commands_text(
                &settings.broadcast.confirm_commands,
            ));
            self.parse_commands();
        }
    }

    pub fn clear_edits(&mut self) {
        self.per_tab_edit = None;
    }

    /// The settings with the pending pattern and command edits, if there are any
    /// (and they change something). Afterwards nothing is pending.
    pub fn flush(&mut self, current: &Settings) -> Option<Settings> {
        if !self.save.take() {
            return None;
        }
        let mut settings = self.checks.flush(current.clone());
        let pattern = self.pattern.trim();
        // A pattern the config file would reject is not applied (the page shows why).
        if self.pattern_edited && config::usable_text(pattern) {
            settings = Change::LivePattern(pattern.to_owned()).applied_to(&settings);
        }
        if self.commands_edited {
            settings = Change::ConfirmCommands(commands_from_text(&self.commands.text()).0)
                .applied_to(&settings);
        }
        if let Some(folder) = self
            .folder
            .as_deref()
            .filter(|_| self.folder_edited)
            .map(str::trim)
            .filter(|folder| config::usable_text(folder))
        {
            settings = Change::RecordingFolder(folder.to_owned()).applied_to(&settings);
        }
        if let Some(hosts) = self
            .auto_hosts
            .as_deref()
            .filter(|_| self.auto_hosts_edited)
            .map(str::trim)
            .filter(|hosts| config::usable_text(hosts))
        {
            settings = Change::RecordingAutoHosts(hosts.to_owned()).applied_to(&settings);
        }
        if let Some(except) = self
            .share_except
            .as_deref()
            .filter(|_| self.share_except_edited)
            .map(str::trim)
            .filter(|except| config::usable_text(except))
        {
            settings = Change::HostsShareExcept(except.to_owned()).applied_to(&settings);
        }
        if self.redact_patterns_edited {
            let (patterns, _) = redact_patterns_from_text(&self.redact_patterns.text());
            settings = Change::RecordingRedactPatterns(
                patterns
                    .into_iter()
                    .take(crate::modules::case::evidence::redact::MAX_REDACT_PATTERNS)
                    .collect(),
            )
            .applied_to(&settings);
        }
        self.pattern_edited = false;
        self.commands_edited = false;
        self.folder_edited = false;
        self.auto_hosts_edited = false;
        self.share_except_edited = false;
        self.redact_patterns_edited = false;
        (settings != *current).then_some(settings)
    }

    /// A timer exists only while an edit waits to be applied.
    pub fn subscription(&self) -> Subscription<Msg> {
        self.save.subscription(Msg::Tick)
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
                self.pattern_edited = true;
                self.save.touch();
                None
            }
            Msg::FolderInput(text) => {
                self.folder = Some(text);
                self.folder_edited = true;
                self.save.touch();
                None
            }
            Msg::AutoHostsInput(text) => {
                self.auto_hosts = Some(text);
                self.auto_hosts_edited = true;
                self.save.touch();
                None
            }
            Msg::ShareExceptInput(text) => {
                self.share_except = Some(text);
                self.share_except_edited = true;
                self.save.touch();
                None
            }
            Msg::SampleInput(text) => {
                self.sample = text;
                None
            }
            Msg::RedactPatterns(action) => {
                let edit = action.is_edit();
                self.redact_patterns.perform(action);
                if edit {
                    self.redact_parsed = redact_patterns_from_text(&self.redact_patterns.text());
                    self.redact_patterns_edited = true;
                    self.save.touch();
                }
                None
            }
            Msg::Commands(action) => {
                let edit = action.is_edit();
                self.commands.perform(action);
                if edit {
                    self.parse_commands();
                    self.commands_edited = true;
                    self.save.touch();
                }
                None
            }
            Msg::ResetCommands => {
                self.commands = text_editor::Content::with_text(&commands_text(
                    &config::default_confirm_commands(),
                ));
                self.parse_commands();
                self.commands_edited = true;
                self.save.touch();
                self.flush(current)
            }
            Msg::Tick(now) if self.save.due(now) => self.flush(current),
            Msg::Tick(_) => None,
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
                if let (Some(name), Some(path)) =
                    (self.confirm_delete.take(), self.lists_path.clone())
                {
                    match crate::inventory_lists::remove_list(&path, &name) {
                        Ok(notice) => self.reloaded_after_save(notice),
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
            Msg::EditorUserMode(mode) => {
                if let Some(editor) = &mut self.editor {
                    editor.mode = mode;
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
            Msg::EditorDeviceOnly(on) => {
                if let Some(editor) = &mut self.editor {
                    editor.device_only = on;
                }
                None
            }
            Msg::EditorSave => {
                let (old, new) = self.save_editor()?;
                // Snippets offered for the list follow its new name, as for a renamed
                // profile. (Rules' groups stay: they also name groups that are no list.)
                let mut settings = current.clone();
                settings
                    .snippets
                    .rename_host_list(&old, &new)
                    .then_some(settings)
            }
            Msg::EditorCancel => {
                self.editor = None;
                None
            }
            Msg::ListsScrolled(view) => {
                self.lists_view = view;
                None
            }
            Msg::NotesEdit(action) => {
                let edit = action.is_edit();
                self.notes.perform(action);
                if edit {
                    self.notes_parsed = parse_notes(&self.notes.text());
                    self.notes_error = None;
                    self.notes_notice = None;
                }
                None
            }
            Msg::NotesSave => {
                self.save_notes();
                None
            }
            Msg::NotesRevert => {
                self.reload_notes();
                self.notes_notice = None;
                None
            }
            Msg::Conn(message) => {
                self.conn.update(message, self.lists_path.as_deref());
                None
            }
            Msg::Inventory(message) => {
                self.inventory.update(message);
                None
            }
            Msg::Checks(message) => {
                if self.checks.update(message) {
                    self.save.touch();
                }
                None
            }
        }
    }

    /// The lists, notes and connection types as they are now (nothing in tests).
    fn read_file(&self) -> Result<lists::HostsFile, String> {
        match &self.lists_path {
            Some(path) => crate::inventory_lists::load_file(path),
            None => Ok(lists::HostsFile::default()),
        }
    }

    /// Reads the notes again; the editor shows them as they are stored.
    fn reload_notes(&mut self) {
        let stored = self.read_file().map(|file| file.notes);
        self.show_notes(stored);
    }

    /// The editor shows `stored` (the notes as stored, or why they could not be read).
    fn show_notes(&mut self, stored: Result<Vec<HostNote>, String>) {
        match stored {
            Ok(notes) => {
                self.notes_error = None;
                self.notes_stored = notes;
            }
            Err(err) => {
                self.notes_error = Some(err);
                self.notes_stored = Vec::new();
            }
        }
        let text = notes_text(&self.notes_stored);
        self.notes_parsed = parse_notes(&text);
        self.notes = text_editor::Content::with_text(&text);
    }

    /// Writes the typed notes (when every line is one); the editor then shows them as stored.
    fn save_notes(&mut self) {
        let Some(path) = self.lists_path.clone() else {
            return;
        };
        if !self.notes_parsed.invalid.is_empty() {
            return;
        }
        // What `set_notes` stores, so the file need not be read again.
        let notes = lists::clean_notes(self.notes_parsed.notes.clone());
        match crate::inventory_lists::set_notes(&path, notes.clone()) {
            Ok(notice) => {
                self.show_notes(Ok(notes));
                self.saved_notes = Some(self.notes_stored.clone());
                self.notes_notice =
                    Some(notice.unwrap_or_else(|| tr("Host notes saved.").to_owned()));
            }
            Err(err) => {
                self.notes_error = Some(fill(
                    tr("Host notes could not be saved: {error}"),
                    &[("error", &err)],
                ));
            }
        }
    }

    fn reload_lists(&mut self) {
        let lists = self
            .read_file()
            .and_then(|file| self.read_lists().or(Ok(file.lists)));
        self.show_lists(lists);
    }

    /// The lists as the page shows them: also the groups of the ssh configuration.
    fn read_lists(&self) -> Result<Vec<HostList>, String> {
        match &self.lists_path {
            Some(path) => crate::inventory_lists::load(path),
            None => Ok(Vec::new()),
        }
    }

    /// The page shows `lists` (as stored, or why they could not be read).
    fn show_lists(&mut self, lists: Result<Vec<HostList>, String>) {
        match lists {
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

    /// Reloads the lists after a save; a backup the save made is reported where load errors are.
    fn reloaded_after_save(&mut self, notice: Option<String>) {
        self.reload_lists();
        if notice.is_some() {
            self.lists_error = notice;
        }
    }

    /// Validates the editor and writes the list; on success the editor closes. A renamed
    /// list gives its old and new name.
    fn save_editor(&mut self) -> Option<(String, String)> {
        let (Some(editor), Some(path)) = (&mut self.editor, self.lists_path.clone()) else {
            return None;
        };
        match save_list(&path, editor) {
            Ok((notice, name)) => {
                let renamed = editor
                    .original
                    .take()
                    .filter(|original| *original != name)
                    .map(|original| (original, name));
                self.editor = None;
                self.reloaded_after_save(notice);
                renamed
            }
            Err(err) => {
                editor.error = Some(err);
                None
            }
        }
    }
}

/// Saves the edited list (normalized, through `crate::inventory_lists::add_list`); a renamed
/// list replaces the old one. Errors and the notice about a backup are texts for the user;
/// also gives the name the list was saved with.
fn save_list(path: &Path, editor: &ListEditor) -> Result<(Option<String>, String), String> {
    if !editor.parsed.invalid.is_empty() {
        return Err(tr("Correct or remove the invalid entries first.").to_owned());
    }
    if editor.parsed.valid.is_empty() {
        return Err(tr("Add at least one host.").to_owned());
    }
    let user = editor.mode.list_user(&editor.user);
    if user.name() == Some("") {
        return Err(tr("Not a valid user name.").to_owned());
    }
    let list = HostList {
        name: editor.name.clone(),
        user,
        hosts: editor.parsed.valid.clone(),
        device_only: editor.device_only,
    }
    .normalized()?;
    let renamed = editor
        .original
        .as_ref()
        .is_none_or(|original| *original != list.name);
    // Never give this list the name of another one, also not in another case (names are
    // looked up ignoring case); a rename that only changes the case is fine.
    if renamed
        && crate::inventory_lists::load(path)?.iter().any(|known| {
            same_name(&known.name, &list.name) && Some(&known.name) != editor.original.as_ref()
        })
    {
        return Err(fill(
            tr("A list named “{name}” already exists."),
            &[("name", &hosts::printable(&list.name))],
        ));
    }
    let name = list.name.clone();
    // Only the first save can need a backup: it leaves a file Patina wrote itself.
    let notice = crate::inventory_lists::add_list(path, list)?;
    if let Some(original) = editor
        .original
        .as_ref()
        .filter(|original| **original != name)
    {
        crate::inventory_lists::remove_list(path, original)?;
    }
    Ok((notice, name))
}

impl ListEditor {
    fn new(original: Option<String>, list: &HostList) -> Self {
        let text = list.hosts_text();
        Self {
            original,
            name: list.name.clone(),
            mode: UserMode::of(&list.user),
            user: list.user.name().unwrap_or_default().to_owned(),
            parsed: parse_hosts(&text),
            hosts: text_editor::Content::with_text(&text),
            device_only: list.device_only,
            error: None,
        }
    }
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn msg(msg: Msg) -> Message {
    Message::Hosts(msg)
}

/// A small push button; `kind` is `Danger` for the ones that delete or clear.
fn action_button<'a>(
    label: &'static str,
    on_press: Option<Msg>,
    kind: ButtonKind,
) -> Element<'a, Message> {
    button_of(tr(label), kind, on_press.map(msg))
}

/// The page without its "Advanced" block (the dialog adds that once, after the broadcast
/// sections, so it is at the end of the whole page).
pub fn view_main<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let mut sections = vec![
        crate::settings_inventory::view(&state.inventory),
        groups(state, settings),
        sharing(state, settings),
        live_hosts(state),
        history_section(state),
        lists_section(state),
        notes_section(state),
    ];
    sections.extend(crate::settings_conn::view(
        &state.conn,
        state.lists_path.is_some(),
    ));
    page(sections)
}

/// The page of the connection checks (its state is a part of the hosts page's).
pub fn view_checks<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    page(vec![crate::modules::checks::settings::view(
        &state.checks,
        settings,
    )])
}

/// The sections of the page's "Advanced" block: the host sources, keeping ended connections
/// and broadcast for opened groups (all on by default).
pub fn advanced_sections(settings: &Settings) -> Vec<Element<'_, Message>> {
    vec![
        sources(settings),
        section(
            Some(tr("Groups")),
            vec![setting(
                tr("Keep panes open when a connection ends").to_owned(),
                Some(tr("The output stays visible, with Reconnect (R) and Close (Enter). Off: the pane closes like a shell.").to_owned()),
                switch(settings.hosts.keep_ended_connections, Change::HostsKeepEnded),
            )],
        ),
        section(
            Some(tr("Broadcast")),
            vec![setting(
                tr("Broadcast on for opened groups").to_owned(),
                None,
                switch(
                    settings.broadcast.groups_default,
                    Change::BroadcastGroupsDefault,
                ),
            )],
        ),
    ]
}

/// How many options of the "Advanced" block of the hosts page differ from the default
/// (with the broadcast input line of `settings_selections`).
pub(crate) fn changed(settings: &Settings) -> usize {
    let hosts = &settings.hosts;
    let broadcast = &settings.broadcast;
    let default = Settings::default();
    [
        hosts.ssh_config != default.hosts.ssh_config,
        hosts.lists != default.hosts.lists,
        hosts.history != default.hosts.history,
        hosts.teleport != default.hosts.teleport,
        hosts.keep_ended_connections != default.hosts.keep_ended_connections,
        broadcast.groups_default != default.broadcast.groups_default,
        broadcast.compare_outputs != default.broadcast.compare_outputs,
        broadcast.history_file != default.broadcast.history_file,
    ]
    .into_iter()
    .filter(|differs| *differs)
    .count()
}

/// The whole page with every part shown (tests).
#[cfg(test)]
pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let mut sections = vec![view_main(state, settings)];
    sections.extend(advanced_sections(settings));
    page(sections)
}

fn sources<'a>(settings: &'a Settings) -> Element<'a, Message> {
    let hosts = &settings.hosts;
    section(
        Some(tr("Sources")),
        vec![
            setting(
                tr("SSH config (~/.ssh/config)").to_owned(),
                None,
                switch(hosts.ssh_config, Change::HostsSshConfig),
            ),
            setting(
                tr("Host lists").to_owned(),
                None,
                switch(hosts.lists, Change::HostsLists),
            ),
            setting(
                tr("History").to_owned(),
                None,
                switch(hosts.history, Change::HostsHistory),
            ),
            setting(
                tr("Teleport (tsh)").to_owned(),
                Some(tr("Used only when tsh is installed and you are logged in.").to_owned()),
                switch(hosts.teleport, Change::HostsTeleport),
            ),
        ],
    )
}

fn groups<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let count = settings.hosts.per_tab;
    let shown = per_tab_text(state.per_tab_edit.as_deref(), count);
    let invalid = parse_per_tab(&shown).is_none();
    let (down, up) = step_targets(
        count as f32,
        1.0,
        MIN_HOSTS_PER_TAB as f32,
        MAX_HOSTS_PER_TAB as f32,
    );
    let to_message = |value: f32| Message::Set(Change::HostsPerTab(value.round() as u32));
    let per_tab = stepper(
        value_input("per-tab", &shown, |text| msg(Msg::PerTabInput(text)), 40.0),
        None,
        down.map(to_message),
        up.map(to_message),
        invalid,
    );
    let layouts = vec![
        (
            GroupLayout::Distributed,
            tr("Grid, spread over tabs").to_owned(),
        ),
        (GroupLayout::SingleTab, tr("All in one tab").to_owned()),
    ];
    let mut rows = vec![setting(
        tr("Hosts per tab").to_owned(),
        Some(tr("Larger groups are spread over several tabs.").to_owned()),
        per_tab,
    )];
    if invalid {
        rows.push(error_hint(range_hint(
            MIN_HOSTS_PER_TAB,
            MAX_HOSTS_PER_TAB,
            true,
        )));
    }
    rows.push(setting(
        tr("Layout").to_owned(),
        None,
        segmented(layouts, settings.hosts.layout, Change::HostsLayout),
    ));
    section(Some(tr("Groups")), rows)
}

/// Shared ssh connections (see `sshmux.rs`): the switch, the keep time and the hosts that never
/// share. The system policy can forbid them (the rows then only show the settings); a note under
/// the switch says when Patina leaves sharing to the ssh configuration or cannot share here.
fn sharing<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let hosts = &settings.hosts;
    let except = state.share_except.as_deref().unwrap_or(&hosts.share_except);
    let keep = share_keep_label(hosts.share_keep_seconds);
    let switch_label = tr("Share one connection per host").to_owned();
    let keep_label = tr("Keep an unused connection open for").to_owned();
    let except_label = tr("Not for these hosts").to_owned();
    let title = Some(tr("Shared ssh connections"));
    if !crate::rights_app::would_allow("ssh.share", None) {
        let hint = || Some(crate::settings_pages::policy_hint());
        return section(
            title,
            vec![
                setting(
                    switch_label,
                    hint(),
                    locked_value(tr("Not allowed").to_owned()),
                ),
                setting(keep_label, hint(), locked_value(keep)),
                setting(except_label, hint(), locked_value(except.to_owned())),
            ],
        );
    }
    let mut rows = vec![setting(
        switch_label,
        Some(tr("Another pane to the same host uses the ssh connection that is already open: no second login. Your own ControlMaster settings in ~/.ssh/config always win.").to_owned()),
        switch(hosts.share_connections, Change::HostsShare),
    )];
    if let Some(note) = state
        .sharing_note
        .as_ref()
        .filter(|_| hosts.share_connections)
    {
        rows.push(muted(note.clone()));
    }
    let (down, up) = share_keep_steps(hosts.share_keep_seconds);
    rows.push(setting(
        keep_label,
        Some(tr("After the last pane to the host closed, also when Patina quits.").to_owned()),
        stepper(
            stepper_value(keep, SHARE_KEEP_VALUE_WIDTH),
            None,
            down.map(|value| Message::Set(Change::HostsShareKeep(value))),
            up.map(|value| Message::Set(Change::HostsShareKeep(value))),
            false,
        ),
    ));
    rows.push(setting(
        except_label,
        Some(
            tr("Host patterns separated by commas, as for live hosts. Empty: every host.")
                .to_owned(),
        ),
        field(
            "share-except",
            tr("e.g. db-*, *.prod"),
            except,
            |text| msg(Msg::ShareExceptInput(text)),
            Length::Fixed(dim::scaled(TEXT_FIELD_WIDTH)),
        ),
    ));
    if !config::usable_text(except.trim()) {
        rows.push(error_hint(
            tr("The patterns are too long (at most 200 characters).").to_owned(),
        ));
    }
    section(title, rows)
}

/// Width of the value of the "Keep an unused connection open for" stepper (before scaling).
const SHARE_KEEP_VALUE_WIDTH: f32 = 52.0;

/// The rungs of the "Keep an unused connection open for" stepper, in seconds.
const SHARE_KEEP_STEPS: [u32; 6] = [30, 60, 300, 900, 1800, 3600];

/// The values the "−" and "+" buttons of the keep time lead to: the next lower and higher rung
/// (`None` at the ends; a value from the file between rungs moves to them).
pub(crate) fn share_keep_steps(seconds: u32) -> (Option<u32>, Option<u32>) {
    let down = SHARE_KEEP_STEPS
        .iter()
        .rev()
        .find(|step| **step < seconds)
        .copied();
    let up = SHARE_KEEP_STEPS
        .iter()
        .find(|step| **step > seconds)
        .copied();
    (down, up)
}

/// A keep time as shown: `30 s`, `5 min`, `1 h` (seconds that are no whole minute stay seconds).
pub(crate) fn share_keep_label(seconds: u32) -> String {
    if seconds == 3600 {
        tr("1 h").to_owned()
    } else if seconds >= 60 && seconds.is_multiple_of(60) {
        fill(tr("{n} min"), &[("n", &(seconds / 60).to_string())])
    } else {
        fill(tr("{n} s"), &[("n", &seconds.to_string())])
    }
}

/// The rows of the evidence log section on the Terminal page: the way to the saved logs, the
/// automatic start (held off by the system policy's `[recording] enabled = false`) and what
/// exports redact. The folder and the retention are in the page's "Advanced" block
/// ([`recording_advanced_rows`]).
pub(crate) fn recording_rows<'a>(
    state: &'a State,
    settings: &'a Settings,
) -> Vec<Element<'a, Message>> {
    let mut rows = vec![setting(
        tr("Saved evidence logs").to_owned(),
        Some(
            tr("Search, read and export the logs in the folder. The files are never changed.")
                .to_owned(),
        ),
        button_of(
            tr("Show evidence logs…"),
            ButtonKind::Secondary,
            Some(Message::ShowEvidenceLogs),
        ),
    )];
    rows.extend(auto_hosts_rows(state, settings));
    rows.push(redaction_rows(settings));
    rows
}

/// The rarely changed rows of the evidence log ("Advanced" block of the Terminal page): the
/// folder field with the default as its placeholder, and the retention.
pub(crate) fn recording_advanced_rows<'a>(
    state: &'a State,
    settings: &'a Settings,
) -> Vec<Element<'a, Message>> {
    let shown = state
        .folder
        .as_deref()
        .unwrap_or(&settings.recording.folder);
    let placeholder = if state.default_folder.is_empty() {
        tr("Folder for evidence logs")
    } else {
        state.default_folder.as_str()
    };
    let mut rows = vec![setting(
        tr("Folder for evidence logs").to_owned(),
        Some(
            tr("Where evidence logs are saved (readable only by you). Empty: the default shown in grey. The logs can contain sensitive data.")
                .to_owned(),
        ),
        field("recording-folder", placeholder, shown, |text| msg(Msg::FolderInput(text)), Length::Fixed(dim::scaled(TEXT_FIELD_WIDTH))),
    )];
    let trimmed = shown.trim();
    if !config::usable_text(trimmed) {
        rows.push(error_hint(
            tr("The folder is too long (at most 200 characters).").to_owned(),
        ));
    } else if !crate::recorder::folder_setting_is_absolute(trimmed) {
        rows.push(error_hint(tr("Use an absolute path (or one starting with ~/); otherwise the default folder is used.").to_owned()));
    }
    let days = settings.recording.keep_days;
    let (down, up) = keep_days_steps(days);
    let shown = if days == 0 {
        tr("Off").to_owned()
    } else {
        days.to_string()
    };
    rows.push(setting(
        tr("Delete evidence logs after").to_owned(),
        Some(
            tr("Logs in the folder that were last written longer ago are deleted, at start and once a day. Only files Patina named, never running logs. Off: kept forever.")
                .to_owned(),
        ),
        stepper(
            stepper_value(shown, KEEP_DAYS_VALUE_WIDTH),
            (days > 0).then(|| tr("days")),
            down.map(|value| Message::Set(Change::RecordingKeepDays(value))),
            up.map(|value| Message::Set(Change::RecordingKeepDays(value))),
            false,
        ),
    ));
    rows
}

/// What exports and "Copy block as evidence" redact by default.
fn redaction_rows<'a>(settings: &'a Settings) -> Element<'a, Message> {
    use crate::modules::case::evidence::redact::Category;
    let mut list = column![
        row_label(tr("Redact by default")),
        muted(tr("Ticked in the export and used by “Copy block as evidence”.").to_owned()),
    ]
    .spacing(dim::space_s());
    for category in Category::ALL {
        let on = settings.recording.redact.contains(&category);
        list = list.push(
            row![
                switch(on, move |on| Change::RecordingRedact(category, on)),
                text(tr(category.label())).size(dim::font_ui()),
            ]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center),
        );
    }
    container(list).padding([dim::space_l(), 0.0]).into()
}

/// The own patterns that presentation mode, the timeline, the AI and the exports mask with.
/// They do not belong to the case module: they work with it switched off.
pub(crate) fn redaction_patterns_rows<'a>(
    state: &'a State,
    _settings: &'a Settings,
) -> Element<'a, Message> {
    use crate::modules::case::evidence::redact::MAX_REDACT_PATTERNS;
    let mut list = column![].spacing(dim::space_s());
    list = list.push(row_label(tr("Own patterns")));
    list = list.push(muted(
        tr("One regular expression per line (no look-around, no backreferences).").to_owned(),
    ));
    list = list.push(text_area(
        "recording-redact-patterns",
        &state.redact_patterns,
        None,
        REDACT_PATTERNS_HEIGHT,
        |action| msg(Msg::RedactPatterns(action)),
    ));
    let (patterns, problems) = &state.redact_parsed;
    for (line, problem) in problems {
        list = list.push(error_hint(fill(
            tr("Line {line}: {error}"),
            &[("line", &line.to_string()), ("error", problem)],
        )));
    }
    if patterns.len() > MAX_REDACT_PATTERNS {
        list = list.push(error_hint(
            tr("Only the first 16 patterns are used.").to_owned(),
        ));
    }
    container(list).padding([dim::space_l(), 0.0]).into()
}

/// The host patterns for which the evidence log starts by itself; the system policy can hold
/// it off (then the field only shows the setting).
fn auto_hosts_rows<'a>(state: &'a State, settings: &'a Settings) -> Vec<Element<'a, Message>> {
    let shown = state
        .auto_hosts
        .as_deref()
        .unwrap_or(&settings.recording.auto_hosts);
    let label = tr("Start automatically for hosts").to_owned();
    if crate::policy::current().locked(crate::policy::Locked::Recording) {
        return vec![setting(
            label,
            Some(crate::settings_pages::policy_hint()),
            locked_value(shown.to_owned()),
        )];
    }
    let mut rows = vec![setting(
        label,
        Some(
            tr("Host patterns separated by commas, as for live hosts. Empty: never starts by itself.")
                .to_owned(),
        ),
        field(
            "recording-auto-hosts",
            tr("e.g. *-live-*"),
            shown,
            |text| msg(Msg::AutoHostsInput(text)),
            Length::Fixed(dim::scaled(TEXT_FIELD_WIDTH)),
        ),
    )];
    if !config::usable_text(shown.trim()) {
        rows.push(error_hint(
            tr("The patterns are too long (at most 200 characters).").to_owned(),
        ));
    }
    rows
}

/// Width of the value of the "Delete evidence logs after" stepper (before scaling).
const KEEP_DAYS_VALUE_WIDTH: f32 = 44.0;

/// The rungs of the "Delete evidence logs after" stepper; 0 is off.
const KEEP_DAYS_STEPS: [u32; 11] = [0, 1, 2, 3, 7, 14, 30, 60, 90, 180, 365];

/// The values the "−" and "+" buttons of "Delete evidence logs after" lead to: the next lower
/// and higher rung (`None` at the ends; a value from the file between rungs moves to them).
pub(crate) fn keep_days_steps(days: u32) -> (Option<u32>, Option<u32>) {
    let down = KEEP_DAYS_STEPS
        .iter()
        .rev()
        .find(|step| **step < days)
        .copied();
    let up = KEEP_DAYS_STEPS.iter().find(|step| **step > days).copied();
    (down, up)
}

fn live_hosts<'a>(state: &'a State) -> Element<'a, Message> {
    let t = theme::tokens();
    let mut rows = vec![setting(
        tr("Live host pattern").to_owned(),
        Some(tr("Comma-separated, e.g. -live-, *-prod-*").to_owned()),
        field(
            "live-pattern",
            "-live-",
            &state.pattern,
            |text| msg(Msg::PatternInput(text)),
            Length::Fixed(dim::scaled(TEXT_FIELD_WIDTH)),
        ),
    )];
    if !config::usable_text(state.pattern.trim()) {
        rows.push(error_hint(
            tr("The pattern is too long (at most 200 characters).").to_owned(),
        ));
    }
    let live = crate::guard::is_live(&state.sample, state.pattern.trim());
    let verdict = if live { tr("live") } else { tr("not live") };
    let verdict_color = if live { t.copper_text } else { t.text_tertiary };
    let verdict = text(format!("→ {verdict}"))
        .size(dim::font_ui())
        .color(verdict_color);
    let tester = row![
        field(
            "live-sample",
            SAMPLE_HOST,
            &state.sample,
            |text| msg(Msg::SampleInput(text)),
            Length::Fixed(dim::scaled(TEXT_FIELD_WIDTH - 70.0))
        ),
        container(verdict).width(Length::Fixed(dim::scaled(VERDICT_WIDTH))),
    ]
    .spacing(dim::space_s())
    .align_y(iced::Alignment::Center);
    rows.push(setting(
        tr("Try a host name").to_owned(),
        None,
        tester.into(),
    ));

    let (commands, too_long) = (&state.commands_parsed.0, state.commands_parsed.1);
    let is_default = state.commands_default;
    let status = if commands.is_empty() {
        tr("No confirmation on live hosts.").to_owned()
    } else {
        count_text(commands.len(), "1 command", "{count} commands")
    };
    let mut list = column![
        row_label(tr("Commands that need confirmation on live hosts")),
        muted(
            tr("One per line. Options may come in any order; sudo and the like are ignored.")
                .to_owned()
        ),
        text_area(
            "commands",
            &state.commands,
            None,
            COMMANDS_HEIGHT,
            |action| msg(Msg::Commands(action))
        ),
        row![
            muted(status),
            space::horizontal(),
            action_button(
                "Reset to defaults",
                (!is_default).then_some(Msg::ResetCommands),
                ButtonKind::Secondary
            ),
        ]
        .align_y(iced::Alignment::Center),
    ]
    .spacing(dim::space_s());
    if too_long {
        list = list.push(error_hint(
            tr("Lines longer than 200 characters are ignored.").to_owned(),
        ));
    }
    if commands.len() > MAX_CONFIRM_COMMANDS {
        list = list.push(error_hint(
            tr("Only the first 100 commands are used.").to_owned(),
        ));
    }
    rows.push(container(list).padding([dim::space_l(), 0.0]).into());
    section(Some(tr("Live hosts")), rows)
}

/// A section that cannot be used: its heading and why.
fn unavailable<'a>(title: Option<&str>, reason: &str) -> Element<'a, Message> {
    section(title, vec![muted(reason.to_owned())])
}

fn history_section<'a>(state: &'a State) -> Element<'a, Message> {
    let title = Some(tr("History"));
    if state.history_path.is_none() {
        return unavailable(title, tr("Not available: no folder for the history."));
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
        confirm_row(
            &question,
            msg(Msg::ClearHistoryCancel),
            tr("Clear"),
            msg(Msg::ClearHistoryConfirm),
        )
    } else {
        let empty = state.history_count == Ok(0);
        action_button(
            "Clear history",
            (!empty).then_some(Msg::ClearHistory),
            ButtonKind::Danger,
        )
    };
    let mut rows = vec![setting(
        tr("Hosts opened before").to_owned(),
        Some(hint),
        control,
    )];
    if state.history_cleared {
        rows.push(muted(tr("History cleared.").to_owned()));
    }
    if let Some(err) = &state.history_error {
        rows.push(error_hint(err.clone()));
    }
    section(title, rows)
}

fn lists_section<'a>(state: &'a State) -> Element<'a, Message> {
    let title = Some(tr("Host lists"));
    if state.lists_path.is_none() {
        return unavailable(title, tr("Not available: no folder for the host lists."));
    }
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if let Some(err) = &state.lists_error {
        rows.push(error_hint(err.clone()));
    }
    if state.lists.is_empty() && state.lists_error.is_none() {
        rows.push(muted(tr("No host lists yet.").to_owned()));
    }
    let editing = |list: &HostList| {
        state
            .editor
            .as_ref()
            .filter(|editor| editor.original.as_deref() == Some(list.name.as_str()))
    };
    if state.lists.len() <= listwindow::MAX_PLAIN_ROWS {
        for list in &state.lists {
            match editing(list) {
                Some(editor) => rows.push(list_editor(editor)),
                None => rows.push(list_row(state, list)),
            }
        }
    } else {
        // A long list scrolls in its own box of rows of one height; the editor of a list
        // opens below the box.
        rows.push(listwindow::page_list(
            LISTS_ID,
            state.lists.len(),
            state.lists_view,
            dim::scaled(HOST_LIST_ROW_HEIGHT),
            dim::space_m(),
            |index| list_row(state, &state.lists[index]),
            |index| {
                for (_, on_press, _) in list_row_actions(state, &state.lists[index]) {
                    let _ = focus::register_with_id(Spec::press(on_press.map(msg)));
                }
            },
            |view| msg(Msg::ListsScrolled(view)),
        ));
        if let Some(editor) = state.lists.iter().find_map(editing) {
            rows.push(list_editor(editor));
        }
    }
    match &state.editor {
        Some(editor) if editor.original.is_none() => rows.push(list_editor(editor)),
        _ => rows.push(
            row![
                space::horizontal(),
                action_button(
                    "New list",
                    state.editor.is_none().then_some(Msg::NewList),
                    ButtonKind::Secondary
                )
            ]
            .into(),
        ),
    }
    section(title, vec![column(rows).spacing(dim::space_m()).into()])
}

/// Id of the box of a long list of host lists.
const LISTS_ID: &str = "settings-host-lists";
/// Height of a row of a long list of host lists (design pixels; the gap comes on top).
const HOST_LIST_ROW_HEIGHT: f32 = 56.0;

/// The two buttons of a row of the host lists: Edit and Delete, or Cancel and Delete while
/// the deletion waits for its confirmation. The same for a row that is built and one that
/// only registers its keyboard stops.
fn list_row_actions(state: &State, list: &HostList) -> [RowAction; 2] {
    if state.confirm_delete.as_deref() == Some(list.name.as_str()) {
        [
            row_action("Cancel", Some(Msg::DeleteCancel), ButtonKind::Secondary),
            row_action("Delete", Some(Msg::DeleteConfirm), ButtonKind::Danger),
        ]
    } else {
        let idle = state.editor.is_none();
        [
            row_action(
                "Edit",
                idle.then(|| Msg::EditList(list.name.clone())),
                ButtonKind::Secondary,
            ),
            row_action(
                "Delete",
                idle.then(|| Msg::DeleteList(list.name.clone())),
                ButtonKind::Danger,
            ),
        ]
    }
}

/// A button of a row: its label (translated where it is shown), what it sends, its kind.
type RowAction = (&'static str, Option<Msg>, ButtonKind);

fn row_action(label: &'static str, on_press: Option<Msg>, kind: ButtonKind) -> RowAction {
    (label, on_press, kind)
}

/// The line under a list's name: its user (if any) and how many hosts it has.
fn list_details(list: &HostList) -> String {
    let hosts = fill(
        tr("Hosts: {count}"),
        &[("count", &list.hosts.len().to_string())],
    );
    match &list.user {
        ListUser::Other(user) => format!("{} · {hosts}", hosts::printable(user)),
        // On its own in the row: "Own user" fits only beside the label of the control.
        ListUser::Own => format!("{} · {hosts}", tr("Own login name")),
        ListUser::Unset => hosts,
    }
}

fn list_row<'a>(state: &'a State, list: &'a HostList) -> Element<'a, Message> {
    let details = list_details(list);
    let mut name = row![text(hosts::printable(&list.name)).size(dim::font_ui())]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
    if list.device_only {
        name = name.push(overlay::tag(tr("This device"), theme::PillKind::Neutral));
    }
    if let Some(badge) = crate::library::badge(crate::library::Kind::HostList, &list.name) {
        name = name.push(overlay::tag(badge, theme::PillKind::Neutral));
    }
    let mut controls = row![]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
    if state.confirm_delete.as_deref() == Some(list.name.as_str()) {
        controls = controls.push(text(tr("Delete this list?")).size(dim::font_ui()));
    }
    for (label, on_press, kind) in list_row_actions(state, list) {
        controls = controls.push(action_button(label, on_press, kind));
    }
    card_row(name, details, controls)
}

/// The user of a list: no user, the own login name or a name (the field, inert otherwise).
fn list_user_control<'a>(editor: &'a ListEditor, own: Option<&str>) -> Element<'a, Message> {
    let other = editor.mode == UserMode::Other;
    let modes = segmented_of(UserMode::options(), editor.mode, |mode| {
        msg(Msg::EditorUserMode(mode))
    });
    let input = text_input(&editor.mode.placeholder(own), &editor.user)
        .id("list-user")
        .on_input_maybe(other.then_some(|text| msg(Msg::EditorUser(text))))
        .on_submit(Message::FieldSubmitted)
        .size(dim::font_ui())
        .padding([dim::space_m(), dim::space_l()])
        .width(Length::Fixed(dim::scaled(LIST_USER_WIDTH)))
        .style(overlay::input_style(dim::radius_button_large()));
    let mut slot = Spec::text("list-user".into());
    slot.slot.enabled = other;
    let input = focus::control(input, slot, dim::radius_button_large());
    row![modes, input]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center)
        .into()
}

fn list_editor(editor: &ListEditor) -> Element<'_, Message> {
    let t = theme::tokens();
    let own = hosts::launch::own_user();
    let input =
        |placeholder: &'static str, id: &'static str, value: &str, on_input: fn(String) -> Msg| {
            field(
                id,
                tr(placeholder),
                value,
                move |text| msg(on_input(text)),
                Length::Fixed(dim::scaled(TEXT_FIELD_WIDTH)),
            )
        };
    let mut content = column![
        setting(
            tr("Name").to_owned(),
            None,
            input("e.g. dns-live", "list-name", &editor.name, Msg::EditorName)
        ),
        setting(
            tr("User").to_owned(),
            Some(editor.mode.hint(own)),
            list_user_control(editor, own)
        ),
        text(tr("Hosts")).size(dim::font_ui()),
        text_area(
            "list-hosts",
            &editor.hosts,
            Some(tr(
                "One per line, or separated by spaces or commas; user@host gives a host its own user"
            )),
            LIST_HOSTS_HEIGHT,
            |action| msg(Msg::EditorHosts(action)),
        ),
        muted(fill(
            tr("Valid hosts: {count}"),
            &[("count", &editor.parsed.valid.len().to_string())]
        )),
        setting(
            tr("Only on this device").to_owned(),
            Some(tr("An export of the settings leaves this list out.").to_owned()),
            switch_with(editor.device_only, |on| msg(Msg::EditorDeviceOnly(on)))
        ),
    ]
    .spacing(dim::space_m());
    if !editor.parsed.invalid.is_empty() {
        let shown: Vec<String> = editor
            .parsed
            .invalid
            .iter()
            .take(10)
            .map(|token| hosts::printable(token))
            .collect();
        let mut invalid = shown.join(", ");
        if editor.parsed.invalid.len() > shown.len() {
            invalid += ", …";
        }
        content = content.push(error_hint(fill(
            tr("Invalid: {entries}"),
            &[("entries", &invalid)],
        )));
    }
    if let Some(err) = &editor.error {
        content = content.push(error_hint(err.clone()));
    }
    content = content.push(
        row![
            space::horizontal(),
            action_button("Cancel", Some(Msg::EditorCancel), ButtonKind::Secondary),
            action_button("Save", Some(Msg::EditorSave), ButtonKind::Primary),
        ]
        .spacing(dim::space_m()),
    );
    container(content)
        .padding(dim::space_xl())
        .width(Length::Fill)
        .style(move |_theme| container::Style {
            background: Some(Background::Color(t.verdigris_glow)),
            border: Border {
                color: t.verdigris_border_soft,
                width: dim::border_width(),
                radius: dim::radius_card().into(),
            },
            ..container::Style::default()
        })
        .into()
}

fn notes_section<'a>(state: &'a State) -> Element<'a, Message> {
    let title = Some(tr("Host notes"));
    if state.lists_path.is_none() {
        return unavailable(title, tr("Not available: no folder for the host lists."));
    }
    let mut rows: Vec<Element<'a, Message>> = vec![
        muted(
            tr("One note per line: the host name, then the note (at most 120 characters). It is shown beside the host.")
                .to_owned(),
        ),
        text_area(
            "host-notes",
            &state.notes,
            Some(tr("web01 Primary web server")),
            NOTES_HEIGHT,
            |action| msg(Msg::NotesEdit(action)),
        ),
    ];
    let parsed = &state.notes_parsed;
    for (line, problem) in parsed.invalid.iter().take(SHOWN_NOTE_PROBLEMS) {
        let problem = match problem {
            NoteProblem::NotAHost => tr("the first word is no host name"),
            NoteProblem::NoText => tr("no note after the host name"),
            NoteProblem::Twice => tr("this host has a note above"),
        };
        rows.push(error_hint(fill(
            tr("Invalid note line {line}: {problem}"),
            &[("line", &line.to_string()), ("problem", problem)],
        )));
    }
    if parsed.invalid.len() > SHOWN_NOTE_PROBLEMS {
        rows.push(error_hint(count_text(
            parsed.invalid.len() - SHOWN_NOTE_PROBLEMS,
            "1 more invalid line",
            "{count} more invalid lines",
        )));
    }
    if parsed.too_long > 0 {
        rows.push(muted(count_text(
            parsed.too_long,
            "1 note is cut to 120 characters.",
            "{count} notes are cut to 120 characters.",
        )));
    }
    if let Some(err) = &state.notes_error {
        rows.push(error_hint(err.clone()));
    }
    if let Some(notice) = &state.notes_notice {
        rows.push(muted(notice.clone()));
    }
    let changed = state.notes_changed();
    rows.push(
        row![
            space::horizontal(),
            action_button(
                "Revert notes",
                changed.then_some(Msg::NotesRevert),
                ButtonKind::Secondary
            ),
            action_button(
                "Save notes",
                (changed && parsed.invalid.is_empty()).then_some(Msg::NotesSave),
                ButtonKind::Primary
            ),
        ]
        .spacing(dim::space_m())
        .into(),
    );
    section(title, vec![column(rows).spacing(dim::space_m()).into()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::Connect;
    use crate::settings_pages::SAVE_DELAY;

    use crate::test_dir::TempDir;

    #[test]
    fn the_keep_days_stepper_walks_its_rungs_and_starts_at_off() {
        assert_eq!(keep_days_steps(0), (None, Some(1)));
        assert_eq!(keep_days_steps(1), (Some(0), Some(2)));
        assert_eq!(keep_days_steps(30), (Some(14), Some(60)));
        assert_eq!(keep_days_steps(365), (Some(180), None));
        // A value from the file between rungs, or beyond the last one.
        assert_eq!(keep_days_steps(45), (Some(30), Some(60)));
        assert_eq!(keep_days_steps(1000), (Some(365), None));
    }

    fn state(dir: &TempDir) -> State {
        State::with_paths(
            Some(dir.0.join("hosts.toml")),
            Some(dir.0.join("history.json")),
        )
    }

    fn list(name: &str, user: Option<&str>, hosts: &[&str]) -> HostList {
        HostList {
            name: name.into(),
            user: user.map_or(ListUser::Unset, |user| ListUser::Other(user.into())),
            hosts: hosts.iter().map(|h| (*h).into()).collect(),
            device_only: false,
        }
    }

    fn only(lists: Vec<HostList>) -> lists::HostsFile {
        lists::HostsFile {
            connections: Vec::new(),
            details: Vec::new(),
            lists,
            notes: Vec::new(),
        }
    }

    fn type_notes(state: &mut State, content: &str, settings: &Settings) {
        let edit = |edit| Msg::NotesEdit(text_editor::Action::Edit(edit));
        let _ = state.update(Msg::NotesEdit(text_editor::Action::SelectAll), settings);
        let _ = state.update(edit(text_editor::Edit::Delete), settings);
        let _ = state.update(
            edit(text_editor::Edit::Paste(std::sync::Arc::new(
                content.to_owned(),
            ))),
            settings,
        );
    }

    fn type_text(content: &str) -> Vec<Msg> {
        let edit = |edit| text_editor::Action::Edit(edit);
        let mut actions = vec![
            Msg::Commands(text_editor::Action::SelectAll),
            Msg::Commands(edit(text_editor::Edit::Delete)),
        ];
        actions.push(Msg::Commands(edit(text_editor::Edit::Paste(
            std::sync::Arc::new(content.to_owned()),
        ))));
        actions
    }

    fn editor_hosts(state: &mut State, content: &str, settings: &Settings) {
        let edit = |edit| Msg::EditorHosts(text_editor::Action::Edit(edit));
        let _ = state.update(Msg::EditorHosts(text_editor::Action::SelectAll), settings);
        let _ = state.update(edit(text_editor::Edit::Delete), settings);
        let _ = state.update(
            edit(text_editor::Edit::Paste(std::sync::Arc::new(
                content.to_owned(),
            ))),
            settings,
        );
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
        assert_eq!(
            Change::HostsPerTab(0).applied_to(&base).hosts.per_tab,
            MIN_HOSTS_PER_TAB
        );
        assert_eq!(
            Change::HostsPerTab(1000).applied_to(&base).hosts.per_tab,
            MAX_HOSTS_PER_TAB
        );
        // Typed text: invalid stays visible and applies nothing; valid applies.
        let mut state = State::with_paths(None, None);
        assert_eq!(state.update(Msg::PerTabInput("80".into()), &base), None);
        assert_eq!(
            per_tab_text(state.per_tab_edit.as_deref(), base.hosts.per_tab),
            "80"
        );
        let new = state
            .update(Msg::PerTabInput("20".into()), &base)
            .expect("applied");
        assert_eq!(new.hosts.per_tab, 20);
        assert_eq!(
            per_tab_text(Some("20"), 12),
            "12",
            "the value wins once it changed elsewhere"
        );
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
        assert_eq!(
            commands_from_text(&commands_text(&config::default_confirm_commands())).0,
            config::default_confirm_commands()
        );
    }

    #[test]
    fn text_edits_apply_after_a_pause_not_per_keystroke() {
        let settings = Settings::default();
        let mut state = State::with_paths(None, None);
        state.open(&settings);
        for msg in type_text("rm -rf\n\n  dd  \n") {
            assert_eq!(
                state.update(msg, &settings),
                None,
                "nothing is saved while typing"
            );
        }
        assert_eq!(
            state.update(Msg::PatternInput(" prod-* ".into()), &settings),
            None
        );
        let since = state.save.since().expect("pending");
        assert_eq!(
            state.update(Msg::Tick(since + SAVE_DELAY / 2), &settings),
            None,
            "too early"
        );
        let new = state
            .update(Msg::Tick(since + SAVE_DELAY), &settings)
            .expect("applied after the pause");
        assert_eq!(new.broadcast.confirm_commands, ["rm -rf", "dd"]);
        assert_eq!(new.broadcast.live_pattern, "prod-*");
        assert!(!state.save.pending());
        assert_eq!(
            state.update(Msg::Tick(since + SAVE_DELAY * 4), &new),
            None,
            "nothing left to apply"
        );
        // Moving the cursor is no edit.
        let _ = state.update(
            Msg::Commands(text_editor::Action::Move(text_editor::Motion::Up)),
            &new,
        );
        assert!(!state.save.pending());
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
        let new = state
            .update(Msg::ResetCommands, &settings)
            .expect("applied");
        assert_eq!(
            new.broadcast.confirm_commands,
            config::default_confirm_commands()
        );
        assert_eq!(
            commands_from_text(&state.commands.text()).0,
            config::default_confirm_commands()
        );
        assert!(!state.save.pending());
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

    /// A recording folder typed earlier is applied once: a later pattern edit does not apply
    /// it again over a change to the folder made outside while that edit waited.
    #[test]
    fn a_typed_folder_is_applied_once() {
        let settings = Settings::default();
        let mut state = State::with_paths(None, None);
        state.open(&settings);
        let _ = state.update(Msg::FolderInput("/data/logs".into()), &settings);
        let applied = state.flush(&settings).expect("the folder is applied");
        assert_eq!(applied.recording.folder, "/data/logs");
        let _ = state.update(Msg::PatternInput("prod-*".into()), &applied);
        // The folder changes outside while the pattern edit waits (the reload is skipped).
        let mut outside = applied.clone();
        outside.recording.folder = "/srv/rec".into();
        state.settings_reloaded(&outside);
        let next = state.flush(&outside).expect("the pattern is applied");
        assert_eq!(next.broadcast.live_pattern, "prod-*");
        assert_eq!(next.recording.folder, "/srv/rec", "not undone");
        // Opening the page again drops a typed folder that waited: the field shows the setting.
        let _ = state.update(Msg::FolderInput("/other".into()), &next);
        state.open(&next);
        assert_eq!(state.folder, None);
        assert_eq!(state.flush(&next), None);
    }

    #[test]
    fn typed_auto_hosts_are_applied_once_and_reset_on_opening() {
        let settings = Settings::default();
        let mut state = State::with_paths(None, None);
        state.open(&settings);
        assert_eq!(state.flush(&settings), None);
        let _ = state.update(Msg::AutoHostsInput("  *-live-* ".into()), &settings);
        let applied = state.flush(&settings).expect("the patterns are applied");
        assert_eq!(applied.recording.auto_hosts, "*-live-*");
        assert_eq!(state.flush(&applied), None, "once");
        // Too long: not applied.
        let _ = state.update(Msg::AutoHostsInput("x".repeat(300)), &applied);
        assert_eq!(state.flush(&applied), None);
        // Opening the page again shows the setting.
        state.open(&applied);
        assert_eq!(state.auto_hosts, None);
    }

    #[test]
    fn shared_connection_settings_apply_once_and_the_keep_time_walks_its_rungs() {
        let settings = Settings::default();
        let mut state = State::with_paths(None, None);
        state.open(&settings);
        let _ = state.update(Msg::ShareExceptInput(" db-*, *.prod ".into()), &settings);
        let applied = state.flush(&settings).expect("the patterns are applied");
        assert_eq!(applied.hosts.share_except, "db-*, *.prod");
        assert_eq!(state.flush(&applied), None, "once");
        let _ = state.update(Msg::ShareExceptInput("x".repeat(300)), &applied);
        assert_eq!(state.flush(&applied), None, "too long: not applied");
        state.open(&applied);
        assert_eq!(state.share_except, None);

        assert_eq!(share_keep_steps(30), (None, Some(60)));
        assert_eq!(share_keep_steps(300), (Some(60), Some(900)));
        assert_eq!(share_keep_steps(3600), (Some(1800), None));
        assert_eq!(share_keep_steps(10), (None, Some(30)));
        assert_eq!(share_keep_steps(400), (Some(300), Some(900)));
        assert_eq!(share_keep_label(30), "30 s");
        assert_eq!(share_keep_label(90), "90 s");
        assert_eq!(share_keep_label(300), "5 min");
        assert_eq!(share_keep_label(3600), "1 h");

        // The page builds with sharing on, with a note, off, and forbidden by the policy.
        let _ = crate::view::measure_cell(14.0);
        state.sharing_note = Some("a note".into());
        let _ = view(&state, &settings);
        let mut off = settings.clone();
        off.hosts.share_connections = false;
        let _ = view(&state, &off);
        crate::policy::set_policy_for_test(crate::policy::Policy::denying(&["ssh.share"]));
        let _ = view(&state, &settings);
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    }

    #[test]
    fn own_redaction_patterns_are_checked_and_applied_once() {
        let long = "x".repeat(crate::rules::MAX_PATTERN_CHARS + 1);
        let (patterns, problems) =
            redact_patterns_from_text(&format!("ticket-[0-9]+\n\n(\n{long}\na\u{200B}b\n"));
        assert_eq!(patterns, ["ticket-[0-9]+", "("]);
        let lines: Vec<usize> = problems.iter().map(|(line, _)| *line).collect();
        assert_eq!(lines, [3, 4, 5]);
        assert!(problems[0]
            .1
            .starts_with("The regular expression is not valid: "));
        assert_eq!(
            problems[1].1,
            "The pattern is too long (at most 512 characters)."
        );
        assert_eq!(problems[2].1, "The pattern contains invisible characters.");

        let settings = Settings::default();
        let mut state = State::with_paths(None, None);
        state.open(&settings);
        let edit = |edit| Msg::RedactPatterns(text_editor::Action::Edit(edit));
        let _ = state.update(
            Msg::RedactPatterns(text_editor::Action::SelectAll),
            &settings,
        );
        let _ = state.update(
            edit(text_editor::Edit::Paste(std::sync::Arc::new(
                "ticket-[0-9]+\ncustomer [0-9]{6}".to_owned(),
            ))),
            &settings,
        );
        let applied = state.flush(&settings).expect("the patterns are applied");
        assert_eq!(
            applied.recording.redact_patterns,
            ["ticket-[0-9]+", "customer [0-9]{6}"]
        );
        assert_eq!(state.flush(&applied), None, "once");
        // The page shows a change from outside, and the stored patterns when it opens.
        let mut outside = applied.clone();
        outside.recording.redact_patterns = vec!["x".into()];
        state.settings_reloaded(&outside);
        assert_eq!(state.redact_patterns.text().trim_end(), "x");
        state.open(&applied);
        assert!(state
            .redact_patterns
            .text()
            .starts_with("ticket-[0-9]+\ncustomer"));
        // Every category has its German label.
        for category in crate::modules::case::evidence::redact::Category::ALL {
            assert!(
                crate::i18n::tests::has_german(category.label()),
                "{category:?}"
            );
        }
    }

    #[test]
    fn list_hosts_are_parsed_with_their_own_users() {
        let parsed = parse_hosts("web01, web02\tweb01\nroot@db1 root@DB1 db1 -bad #comment");
        assert_eq!(parsed.valid, ["web01", "web02", "root@db1", "db1"]);
        assert_eq!(parsed.invalid, ["-bad"]);
    }

    #[test]
    fn the_list_user_can_be_none_own_or_other() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        let _ = state.update(Msg::NewList, &settings);
        let _ = state.update(Msg::EditorName("L".into()), &settings);
        editor_hosts(&mut state, "a admin@b", &settings);
        // "Other user" with an empty field is refused.
        let _ = state.update(Msg::EditorUserMode(UserMode::Other), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert_eq!(
            state.editor.as_ref().and_then(|e| e.error.as_deref()),
            Some("Not a valid user name.")
        );
        // "Own user": saved as the mode; hosts keep their own users.
        let _ = state.update(Msg::EditorUserMode(UserMode::Own), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.is_none());
        let saved = crate::inventory_lists::load(&path).unwrap();
        assert_eq!(saved[0].user, ListUser::Own);
        assert_eq!(saved[0].hosts, ["a", "admin@b"]);
        // Editing it shows the mode again; the field keeps a name typed before.
        let _ = state.update(Msg::EditList("L".into()), &settings);
        assert_eq!(state.editor.as_ref().map(|e| e.mode), Some(UserMode::Own));
        let _ = state.update(Msg::EditorUser("ops".into()), &settings);
        let _ = state.update(Msg::EditorUserMode(UserMode::Other), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert_eq!(
            crate::inventory_lists::load(&path).unwrap()[0].user,
            ListUser::Other("ops".into())
        );
        let _ = state.update(Msg::EditList("L".into()), &settings);
        assert_eq!(state.editor.as_ref().map(|e| e.user.as_str()), Some("ops"));
        let _ = state.update(Msg::EditorUserMode(UserMode::None), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert_eq!(
            crate::inventory_lists::load(&path).unwrap()[0].user,
            ListUser::Unset
        );
        // The row says which user the list has.
        let details = |user: ListUser| {
            let mut list = list("L", None, &["a", "b", "c"]);
            list.user = user;
            list_details(&list)
        };
        assert_eq!(details(ListUser::Own), "Own login name · Hosts: 3");
        assert_eq!(details(ListUser::Other("root".into())), "root · Hosts: 3");
        assert_eq!(details(ListUser::Unset), "Hosts: 3");
    }

    /// The names of the lists in the file.
    fn list_names(path: &Path) -> Vec<String> {
        crate::inventory_lists::load(path)
            .unwrap()
            .into_iter()
            .map(|list| list.name)
            .collect()
    }

    #[test]
    fn a_list_name_differing_only_in_case_already_exists() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        crate::inventory_lists::add_list(&path, list("Prod", None, &["p1"])).unwrap();
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        let _ = state.update(Msg::NewList, &settings);
        let _ = state.update(Msg::EditorName("prod".into()), &settings);
        editor_hosts(&mut state, "x1", &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert_eq!(
            state.editor.as_ref().and_then(|e| e.error.as_deref()),
            Some("A list named “prod” already exists.")
        );
        assert_eq!(list_names(&path), ["Prod"]);
    }

    #[test]
    fn renaming_a_list_only_in_case_keeps_one_list() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        crate::inventory_lists::add_list(&path, list("Prod", None, &["p1"])).unwrap();
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        let _ = state.update(Msg::EditList("Prod".into()), &settings);
        let _ = state.update(Msg::EditorName("PROD".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(
            state.editor.is_none(),
            "{:?}",
            state.editor.as_ref().map(|e| e.error.clone())
        );
        assert_eq!(list_names(&path), ["PROD"]);
    }

    #[test]
    fn renaming_a_host_list_carries_snippet_scopes() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        crate::inventory_lists::add_list(&path, list("DNS", None, &["ns1"])).unwrap();
        let mut settings = Settings::default();
        settings.snippets.list = vec![crate::snippets::Snippet {
            name: "Restart named".into(),
            text: "rndc reload".into(),
            scope: crate::snippet_scope::Scope {
                host_lists: vec!["DNS".into()],
                ..crate::snippet_scope::Scope::default()
            },
            ..crate::snippets::Snippet::default()
        }];
        let mut state = state(&dir);
        state.open(&settings);
        let _ = state.update(Msg::EditList("DNS".into()), &settings);
        let _ = state.update(Msg::EditorName("DNS-servers".into()), &settings);
        let applied = state
            .update(Msg::EditorSave, &settings)
            .expect("the snippet follows the new name");
        assert_eq!(list_names(&path), ["DNS-servers"]);
        assert_eq!(applied.snippets.list[0].scope.host_lists, ["DNS-servers"]);
        let mut expected = settings.clone();
        expected.snippets = applied.snippets.clone();
        assert_eq!(applied, expected, "only the snippets change");
        // A save without a new name changes no settings.
        let _ = state.update(Msg::EditList("DNS-servers".into()), &applied);
        editor_hosts(&mut state, "ns1 ns2", &applied);
        assert_eq!(state.update(Msg::EditorSave, &applied), None);
        assert!(state.editor.is_none());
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
        let _ = state.update(Msg::EditorName("DNS-live".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert_eq!(
            state.editor.as_ref().and_then(|e| e.error.as_deref()),
            Some("Add at least one host.")
        );
        // Invalid entries block saving.
        editor_hosts(&mut state, "dns-live-01 -oProxyCommand=x", &settings);
        assert_eq!(
            state.editor.as_ref().map(|e| e.parsed.invalid.clone()),
            Some(vec!["-oProxyCommand=x".to_owned()])
        );
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.as_ref().is_some_and(|e| e.error.is_some()));
        // Empty name and invalid user are reported by `normalized`.
        editor_hosts(
            &mut state,
            "dns-live-01\ndns-live-02\nDNS-LIVE-01",
            &settings,
        );
        let _ = state.update(Msg::EditorName("  ".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state
            .editor
            .as_ref()
            .and_then(|e| e.error.as_deref())
            .is_some_and(|e| e.contains("name")));
        let _ = state.update(Msg::EditorName(" DNS-live ".into()), &settings);
        let _ = state.update(Msg::EditorUserMode(UserMode::Other), &settings);
        let _ = state.update(Msg::EditorUser("-root".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state
            .editor
            .as_ref()
            .and_then(|e| e.error.as_deref())
            .is_some_and(|e| e.contains("-root")));
        assert!(!path.exists(), "nothing written so far");
        // Valid: saved, editor closed, list shown.
        let _ = state.update(Msg::EditorUser(" root ".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.is_none());
        let want = list("DNS-live", Some("root"), &["dns-live-01", "dns-live-02"]);
        assert_eq!(
            crate::inventory_lists::load(&path).unwrap(),
            std::slice::from_ref(&want)
        );
        assert_eq!(state.lists, [want]);
        // A second new list may not take the same name.
        let _ = state.update(Msg::NewList, &settings);
        let _ = state.update(Msg::EditorName("DNS-live".into()), &settings);
        editor_hosts(&mut state, "other", &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state
            .editor
            .as_ref()
            .and_then(|e| e.error.as_deref())
            .is_some_and(|e| e.contains("already exists")));
        let _ = state.update(Msg::EditorCancel, &settings);
        assert!(state.editor.is_none());
        assert_eq!(crate::inventory_lists::load(&path).unwrap().len(), 1);
    }

    #[test]
    fn renaming_a_list_removes_the_old_one() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        crate::inventory_lists::save(
            &path,
            &only(vec![list("A", None, &["a1"]), list("B", None, &["b1"])]),
        )
        .unwrap();
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        let _ = state.update(Msg::EditList("A".into()), &settings);
        let editor = state.editor.as_ref().expect("editor");
        assert_eq!(
            (editor.name.as_str(), editor.hosts.text().trim_end()),
            ("A", "a1")
        );
        // Renaming onto another list is refused.
        let _ = state.update(Msg::EditorName("B".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.as_ref().is_some_and(|e| e.error.is_some()));
        let _ = state.update(Msg::EditorName("C".into()), &settings);
        editor_hosts(&mut state, "a1 a2", &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.is_none());
        let names: Vec<_> = crate::inventory_lists::load(&path)
            .unwrap()
            .into_iter()
            .map(|l| (l.name, l.hosts))
            .collect();
        assert_eq!(
            names,
            [
                ("B".to_owned(), vec!["b1".into()]),
                ("C".to_owned(), vec!["a1".into(), "a2".into()])
            ]
        );
        // Saving under the same name replaces in place.
        let _ = state.update(Msg::EditList("C".into()), &settings);
        let _ = state.update(Msg::EditorUserMode(UserMode::Other), &settings);
        let _ = state.update(Msg::EditorUser("admin".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert_eq!(
            crate::inventory_lists::load(&path).unwrap()[1].user.name(),
            Some("admin")
        );
    }

    #[test]
    fn deleting_a_list_asks_first() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        crate::inventory_lists::save(
            &path,
            &only(vec![list("A", None, &["a1"]), list("B", None, &["b1"])]),
        )
        .unwrap();
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        let _ = state.update(Msg::DeleteList("A".into()), &settings);
        assert_eq!(state.confirm_delete.as_deref(), Some("A"));
        let _ = state.update(Msg::DeleteCancel, &settings);
        assert_eq!(crate::inventory_lists::load(&path).unwrap().len(), 2);
        let _ = state.update(Msg::DeleteList("A".into()), &settings);
        let _ = state.update(Msg::DeleteConfirm, &settings);
        assert_eq!(state.confirm_delete, None);
        assert_eq!(state.lists, [list("B", None, &["b1"])]);
        assert_eq!(crate::inventory_lists::load(&path).unwrap(), state.lists);
    }

    #[test]
    fn the_delete_question_offers_cancel_before_delete_like_the_other_lists() {
        use crate::focus::Scope;
        use crate::keymap::Keymap;
        use crate::settings_ui::{Category, Message as UiMessage, State as UiState};
        let dir = TempDir::new();
        let settings = Settings::default();
        let mut ui = UiState::with_hosts(state(&dir));
        ui.category = Category::Hosts;
        ui.hosts.lists = vec![list("A", None, &["a1"])];
        ui.hosts.confirm_delete = Some("A".into());
        ui.rebuild(&settings, &Keymap::default());
        let slots = focus::slots(Scope::Settings);
        let position = |wanted: Msg| {
            (0..slots.len())
                .find(|&i| {
                    focus::press::<UiMessage>(Scope::Settings, i)
                        == Some(UiMessage::Hosts(wanted.clone()))
                })
                .expect("a button")
        };
        assert!(position(Msg::DeleteCancel) < position(Msg::DeleteConfirm));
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
    fn a_list_can_be_kept_on_this_device() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        let _ = state.update(Msg::NewList, &settings);
        assert!(!state.editor.as_ref().unwrap().device_only);
        let _ = state.update(Msg::EditorName("Lab".into()), &settings);
        editor_hosts(&mut state, "lab1 lab2", &settings);
        let _ = state.update(Msg::EditorDeviceOnly(true), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(state.editor.is_none());
        assert!(crate::inventory_lists::load(&path).unwrap()[0].device_only);
        let _ = view(&state, &settings);
        // Editing shows the mark; switched off, the list is exported again.
        let _ = state.update(Msg::EditList("Lab".into()), &settings);
        assert!(state.editor.as_ref().unwrap().device_only);
        let _ = view(&state, &settings);
        let _ = state.update(Msg::EditorDeviceOnly(false), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert!(!crate::inventory_lists::load(&path).unwrap()[0].device_only);
    }

    #[test]
    fn notes_are_parsed_line_by_line() {
        let long = "y".repeat(lists::MAX_NOTE_CHARS + 1);
        let parsed = parse_notes(&format!(
            "web01   Primary web server  \n\n  db1\tbackups at 3:00\nroot@db2 x\n-bad y\ndb3\nWEB01 again\nlong1 {long}\n"
        ));
        let note = |host: &str, text: &str| HostNote {
            host: host.into(),
            text: text.into(),
        };
        assert_eq!(
            parsed.notes,
            [
                note("web01", "Primary web server"),
                note("db1", "backups at 3:00"),
                note("long1", &"y".repeat(lists::MAX_NOTE_CHARS)),
            ]
        );
        assert_eq!(
            parsed.invalid,
            [
                (4, NoteProblem::NotAHost),
                (5, NoteProblem::NotAHost),
                (6, NoteProblem::NoText),
                (7, NoteProblem::Twice),
            ]
        );
        assert_eq!(parsed.too_long, 1);
        assert_eq!(parse_notes(""), ParsedNotes::default());
        let shown = notes_text(&parsed.notes);
        assert_eq!(parse_notes(&shown).notes, parsed.notes);
    }

    #[test]
    fn notes_are_saved_and_reverted_and_keep_the_lists() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        crate::inventory_lists::save(&path, &only(vec![list("A", None, &["a1"])])).unwrap();
        let settings = Settings::default();
        let mut state = state(&dir);
        state.open(&settings);
        assert!(!state.notes_changed());
        type_notes(&mut state, "a1 first\n-bad x", &settings);
        assert!(state.notes_changed());
        // An invalid line blocks saving.
        let _ = state.update(Msg::NotesSave, &settings);
        assert!(crate::inventory_lists::load_file(&path)
            .unwrap()
            .notes
            .is_empty());
        let _ = view(&state, &settings);
        type_notes(&mut state, "a1   first \nb1 second", &settings);
        let _ = state.update(Msg::NotesSave, &settings);
        let file = crate::inventory_lists::load_file(&path).unwrap();
        assert_eq!(file.lists, [list("A", None, &["a1"])]);
        assert_eq!(file.notes.len(), 2);
        assert_eq!(state.notes.text().trim_end(), "a1 first\nb1 second");
        assert!(!state.notes_changed());
        assert_eq!(state.notes_notice.as_deref(), Some("Host notes saved."));
        // The application gets the saved notes once.
        assert_eq!(state.take_saved_notes(), Some(file.notes.clone()));
        assert_eq!(state.take_saved_notes(), None);
        // Saving a list keeps the notes; Revert brings back what is stored.
        let _ = state.update(Msg::EditList("A".into()), &settings);
        let _ = state.update(Msg::EditorUser("root".into()), &settings);
        let _ = state.update(Msg::EditorSave, &settings);
        assert_eq!(
            crate::inventory_lists::load_file(&path)
                .unwrap()
                .notes
                .len(),
            2
        );
        type_notes(&mut state, "", &settings);
        assert!(state.notes_changed());
        let _ = state.update(Msg::NotesRevert, &settings);
        assert!(!state.notes_changed());
        assert_eq!(state.notes_parsed.notes.len(), 2);
        // A file that cannot be read is not overwritten.
        std::fs::write(&path, "[[note]]\nhost = ").unwrap();
        state.open(&settings);
        assert!(state.notes_error.is_some());
        type_notes(&mut state, "a1 x", &settings);
        let _ = state.update(Msg::NotesSave, &settings);
        assert!(state
            .notes_error
            .as_deref()
            .is_some_and(|err| err.contains("could not be saved")));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[[note]]\nhost = ");
        let _ = view(&state, &settings);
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
        let mut b = list("B", None, &["b1", "b2"]);
        b.device_only = true;
        crate::inventory_lists::save(
            &dir.0.join("hosts.toml"),
            &lists::HostsFile {
                connections: Vec::new(),
                details: Vec::new(),
                lists: vec![list("A", Some("root"), &["a1", "admin@a2"]), b, {
                    let mut own = list("C", None, &["c1"]);
                    own.user = ListUser::Own;
                    own
                }],
                notes: vec![HostNote {
                    host: "a1".into(),
                    text: "the first".into(),
                }],
            },
        )
        .unwrap();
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
                for mode in [UserMode::Own, UserMode::Other, UserMode::None] {
                    let _ = state.update(Msg::EditorUserMode(mode), &settings);
                    let _ = view(&state, &settings);
                }
                let _ = state.update(Msg::EditorCancel, &settings);
                let _ = state.update(Msg::NewList, &settings);
                let _ = view(&state, &settings);
                type_notes(
                    &mut state,
                    &format!("a1 x\n-bad y\nb1\na1 z\nroot@c d\nc1 {}", "w".repeat(200)),
                    &settings,
                );
                let _ = view(&state, &settings);
            }
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn indirect_texts_have_german_translations() {
        // Texts that reach `tr()` through a parameter (headings, buttons, counts).
        let source = include_str!("settings_hosts.rs");
        let view_part = &source[..source.find("#[cfg(test)]\nmod tests").expect("tests")];
        let joined = crate::i18n::tests::join_call_lines(view_part);
        let view_part = joined.as_str();
        let mut keys = Vec::new();
        for call in ["action_button(\"", " input(\"", "row_action(\""] {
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
        keys.extend([
            "1 note is cut to 120 characters.",
            "{count} notes are cut to 120 characters.",
        ]);
        let identical = [
            "Broadcast",
            "Hosts",
            "Name",
            "live",
            "Teleport (tsh)",
            "Hosts & Broadcast",
            "Hosts: {count}",
            "",
        ];
        let missing: Vec<_> = keys
            .iter()
            .filter(|key| !identical.contains(key) && tr_dynamic(key) == **key)
            .collect();
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert!(missing.is_empty(), "missing German text: {missing:?}");
    }

    /// `tr` for a text that is not `'static` in the test (leaked once per key).
    fn tr_dynamic(key: &str) -> &'static str {
        tr(Box::leak(key.to_owned().into_boxed_str()))
    }
}
