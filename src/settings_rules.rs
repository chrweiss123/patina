// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Rules" page of the settings: automatic runs and their allow list, the list of rules
//! (on/off, hits, last triggered), a form to create and edit a rule with a dry run against a
//! command block, and the rule log.
//!
//! The rules are settings (`settings.rules`, saved to `rules.toml` by the application): the
//! page hands every change to the application as the new settings ([`Out::Apply`]). A rule is
//! saved explicitly (Save), never while it is typed, so a half-typed pattern or command never
//! becomes active. What only the application can do (resume automatic, clear the log) is a
//! [`Request`]. What the page shows of the running rules (hits, the log, the block for the dry
//! run, the policy) the application puts in with [`State::set_data`] and [`State::set_block`].

use crate::present_view::{span, text};
use std::collections::HashMap;

use iced::widget::{column, rich_text, row, space, text_editor};
use iced::{Alignment, Element, Length};

use crate::config::Settings;
use crate::i18n::{fill, tr};
use crate::overlay;
use crate::rule_form::{self, BlockInfo, DryEnv, DryRun, Form};
use crate::rules::{
    check, ActionKind, ConnEvent, MarkTarget, Origin, PaneKind, RuleSet, Spec, TriggerKind,
    MAX_ALLOW, MAX_RULES,
};
use crate::settings_pages::{
    advanced, button_of, card_row, choice_pick, confirm_row, error_hint, field, locked_switch,
    muted, note_hint, page, policy_hint, row_label, section, segmented_of, setting, switch_with,
    text_area,
};
use crate::settings_ui::{Category, Message};
use crate::theme::{self, dim, ButtonKind, PillKind};

const FIELD_WIDTH: f32 = 260.0;
const COMMAND_WIDTH: f32 = 340.0;
const SHORT_WIDTH: f32 = 110.0;
const ALLOW_HEIGHT: f32 = 110.0;
/// Lines of the rule log shown.
pub const LOG_SHOWN: usize = 200;

/// How often a rule acted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RuleStat {
    /// Since Patina started.
    pub hits: u64,
    /// When it last acted (Unix seconds), also from the rule log of earlier runs.
    pub last: Option<u64>,
}

/// A rule a plugin suggests (see `rules_suggest.rs`), not accepted or dismissed yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    /// The plugin's name and title.
    pub plugin: String,
    pub title: String,
    pub id: String,
    /// The rule as it would be accepted (named in the user's language).
    pub rule: Spec,
    /// One line, cleaned; may be empty.
    pub description: String,
}

/// What the application shows on the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// By rule name.
    pub stats: HashMap<String, RuleStat>,
    /// The rule log, newest first, at most [`LOG_SHOWN`] lines.
    pub log: Vec<String>,
    /// Automatic is paused (the emergency stop).
    pub paused: bool,
    /// The system policy forbids automatic runs.
    pub automatic_locked: bool,
    /// The system policy forbids rules from plugins.
    pub plugin_rules_locked: bool,
    /// Where the rules are saved, for people.
    pub file: String,
    /// Rules plugins suggest (none while the policy forbids rules from plugins).
    pub suggestions: Vec<Offered>,
}

/// What only the application can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Pause or resume automatic runs.
    SetPaused(bool),
    /// Forget the rule log (memory and files).
    ClearLog,
    /// Accept suggestion `id` of `plugin`; `rule`: as the user changed it under "Review…".
    Accept {
        plugin: String,
        id: String,
        rule: Option<Box<Spec>>,
    },
    /// Do not offer suggestion `id` of `plugin` again.
    Dismiss { plugin: String, id: String },
}

/// The result of a message of the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// Feed these settings into `Message::SettingsChanged`.
    Apply(Box<Settings>),
    Request(Request),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    New,
    /// Rows name a rule by its place in the list and its name (names can repeat in a file).
    Edit(usize, String),
    Delete(usize, String),
    DeleteConfirm,
    DeleteCancel,
    Enabled(usize, String, bool),
    // The form.
    Name(String),
    Trigger(TriggerKind),
    Pattern(String),
    Regex(bool),
    IgnoreCase(bool),
    Exit(String),
    CommandMatch(String),
    Event(ConnEvent),
    Channel(String),
    Panes(PaneKind),
    Hosts(String),
    Groups(String),
    Action(ActionKind),
    NoticeText(String),
    Mark(MarkTarget),
    Command(String),
    Snippet(String),
    Plugin(String),
    AllowAutomatic(bool),
    Cooldown(String),
    DryRun,
    Save,
    Cancel,
    // Automatic runs.
    Automatic(bool),
    AutomaticConfirm,
    AutomaticCancel,
    Resume,
    Allow(text_editor::Action),
    SaveAllow,
    // The log.
    ClearLog,
    ClearLogConfirm,
    ClearLogCancel,
    // Suggestions of plugins: (plugin, id).
    Accept(String, String),
    Review(String, String),
    Dismiss(String, String),
}

/// The open form.
#[derive(Clone, Debug, PartialEq)]
pub struct Editor {
    /// The place and name of the rule being edited; `None` for a new one.
    pub original: Option<(usize, String)>,
    pub form: Form,
    /// Why the last Save or dry run could not go on.
    pub error: Option<String>,
    /// The last dry run (`None`: not asked for yet).
    pub dry: Option<DryRun>,
    /// A dry run was asked for without a block to test against.
    pub dry_without_block: bool,
    /// The form changed since the dry run.
    pub dry_stale: bool,
    /// The plugin and id of the suggestion under review: Save accepts it.
    pub suggestion: Option<(String, String)>,
    /// The rule as Save handed it to the application: the form closes once the settings hold
    /// it (a save the application skipped keeps the form).
    pub saving: Option<Spec>,
}

impl Editor {
    pub fn new(original: Option<(usize, String)>, form: Form) -> Self {
        Self {
            original,
            form,
            error: None,
            dry: None,
            dry_without_block: false,
            dry_stale: false,
            suggestion: None,
            saving: None,
        }
    }

    fn reviewing(&self) -> bool {
        self.suggestion.is_some()
    }
}

pub struct State {
    pub data: Snapshot,
    /// The command block for the dry run (taken once per dialog).
    pub block: Option<BlockInfo>,
    /// The block was looked for already.
    block_taken: bool,
    pub editor: Option<Editor>,
    pub confirm_delete: Option<(usize, String)>,
    pub confirm_automatic: bool,
    pub confirm_clear: bool,
    /// The allow list being edited.
    pub allow: text_editor::Content,
    pub allow_error: Option<String>,
    pub allow_saved: bool,
    /// The rule in the form was changed or removed outside the editor.
    pub note: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            data: Snapshot::default(),
            block: None,
            block_taken: false,
            editor: None,
            confirm_delete: None,
            confirm_automatic: false,
            confirm_clear: false,
            allow: text_editor::Content::new(),
            allow_error: None,
            allow_saved: false,
            note: None,
        }
    }
}

fn msg(msg: Msg) -> Message {
    Message::Rules(msg)
}

/// The rule at `index` of `list` if it still has the name `name`.
fn at<'a>(list: &'a [Spec], index: usize, name: &str) -> Option<&'a Spec> {
    list.get(index).filter(|spec| spec.name == name)
}

/// The allow list as the text of its box.
fn allow_text(rules: &RuleSet) -> String {
    rules.automatic.allow.join("\n")
}

impl State {
    /// The page is shown (again): no question, no old message; an open form stays.
    pub fn open(&mut self, settings: &Settings) {
        self.confirm_delete = None;
        self.confirm_automatic = false;
        self.confirm_clear = false;
        self.allow = text_editor::Content::with_text(&allow_text(&settings.rules));
        self.allow_error = None;
        self.allow_saved = false;
        self.note = None;
    }

    /// A search hit elsewhere on the page: an unchanged rule editor closes so the page shows;
    /// one with changes stays (they are never dropped), saying why the hit is not shown.
    pub fn leave_unchanged_editor(&mut self, settings: &Settings) {
        let Some(editor) = &self.editor else {
            return;
        };
        let unchanged = editor.suggestion.is_none()
            && match &editor.original {
                Some((index, name)) => at(&settings.rules.list, *index, name)
                    .is_some_and(|spec| Form::from_spec(spec) == editor.form),
                None => editor.form == Form::default(),
            };
        if unchanged {
            self.editor = None;
        } else if let Some(editor) = &mut self.editor {
            editor.error =
                Some(tr("Save or cancel the rule first to see the rest of the page.").to_owned());
        }
    }

    /// The rules file was read again: the allow list box shows the list as it is now.
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        self.allow = text_editor::Content::with_text(&allow_text(&settings.rules));
        self.allow_error = None;
        self.forget_vanished(settings);
    }

    /// What the application shows (after every message while the page is shown). A form or a
    /// question for a rule that is gone is dropped.
    pub fn set_data(&mut self, data: Snapshot, settings: &Settings) {
        self.data = data;
        self.forget_vanished(settings);
    }

    /// Whether the application should look for a block for the dry run (once per dialog).
    pub fn wants_block(&self) -> bool {
        !self.block_taken
    }

    /// "Create rule from this block": the prefilled form, tested against that block at once.
    pub fn new_from_block(&mut self, form: Form, block: BlockInfo, settings: &Settings) {
        self.confirm_delete = None;
        self.note = None;
        self.set_block(Some(block));
        self.editor = Some(Editor::new(None, form));
        let _ = self.update(Msg::DryRun, settings);
    }

    pub fn set_block(&mut self, block: Option<BlockInfo>) {
        self.block_taken = true;
        self.block = block;
    }

    fn offered(&self, plugin: &str, id: &str) -> Option<&Offered> {
        self.data
            .suggestions
            .iter()
            .find(|offered| offered.plugin == plugin && offered.id == id)
    }

    fn forget_vanished(&mut self, settings: &Settings) {
        let withdrawn = self
            .editor
            .as_ref()
            .and_then(|editor| editor.suggestion.as_ref())
            .is_some_and(|(plugin, id)| self.offered(plugin, id).is_none());
        if withdrawn {
            self.editor = None;
            self.note = Some(tr("The plugin no longer suggests this rule.").to_owned());
        }
        let gone =
            |(index, name): &(usize, String)| at(&settings.rules.list, *index, name).is_none();
        if self
            .editor
            .as_ref()
            .filter(|editor| editor.saving.is_none())
            .and_then(|editor| editor.original.as_ref())
            .is_some_and(gone)
        {
            self.editor = None;
            self.note = Some(tr("The rule was changed outside the editor.").to_owned());
        }
        if self.confirm_delete.as_ref().is_some_and(gone) {
            self.confirm_delete = None;
        }
    }

    /// The application applied the settings of a Save: the form closes if they hold the rule;
    /// else (the file changed on disk and was read again) it stays with a message.
    pub fn after_apply(&mut self, settings: &Settings) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let Some(saved) = editor.saving.take() else {
            return;
        };
        if settings.rules.list.contains(&saved) {
            self.editor = None;
        } else {
            editor.error = Some(
                tr("The rules file changed on disk, so the rule was not saved. Save it again.")
                    .to_owned(),
            );
            if let Some((_, name)) = editor.original.take() {
                // Its place may have moved with the file read again (gone: Save adds it).
                editor.original = settings
                    .rules
                    .list
                    .iter()
                    .position(|spec| spec.name == name)
                    .map(|index| (index, name));
            }
        }
    }

    fn apply(settings: &Settings, change: impl FnOnce(&mut RuleSet)) -> Option<Out> {
        let mut next = settings.clone();
        change(&mut next.rules);
        check::check_set(&mut next.rules);
        Some(Out::Apply(Box::new(next)))
    }

    fn edit(&mut self, change: impl FnOnce(&mut Form)) {
        if let Some(editor) = &mut self.editor {
            change(&mut editor.form);
            editor.error = None;
            editor.dry_stale = editor.dry.is_some();
        }
    }

    fn dry_env(&self, settings: &Settings) -> DryEnv {
        DryEnv {
            automatic: settings.rules.automatic.enabled,
            paused: self.data.paused,
            policy_allows: !self.data.automatic_locked,
            allow: settings.rules.automatic.allow.clone(),
            snippets: settings.snippets.clone(),
        }
    }

    /// Handles a message of the page; returns what the application has to do.
    pub fn update(&mut self, message: Msg, settings: &Settings) -> Option<Out> {
        let list = &settings.rules.list;
        match message {
            Msg::New => {
                if list.len() < MAX_RULES {
                    self.confirm_delete = None;
                    self.note = None;
                    self.editor = Some(Editor::new(None, Form::default()));
                }
            }
            Msg::Edit(index, name) => {
                if let Some(spec) = at(list, index, &name) {
                    self.confirm_delete = None;
                    self.note = None;
                    self.editor = Some(Editor::new(Some((index, name)), Form::from_spec(spec)));
                }
            }
            Msg::Delete(index, name) => {
                if at(list, index, &name).is_some() {
                    self.confirm_delete = Some((index, name));
                }
            }
            Msg::DeleteCancel => self.confirm_delete = None,
            Msg::DeleteConfirm => {
                let (index, name) = self.confirm_delete.take()?;
                at(list, index, &name)?;
                return Self::apply(settings, |rules| {
                    rules.list.remove(index);
                });
            }
            Msg::Enabled(index, name, on) => {
                let spec = at(list, index, &name)?;
                let locked =
                    matches!(spec.origin, Origin::Plugin(_)) && self.data.plugin_rules_locked;
                if spec.problem.is_some() || locked {
                    return None;
                }
                return Self::apply(settings, |rules| rules.list[index].enabled = on);
            }
            Msg::Name(text) => self.edit(|f| f.name = text),
            Msg::Trigger(kind) => self.edit(|f| f.trigger = kind),
            Msg::Pattern(text) => self.edit(|f| f.pattern = text),
            Msg::Regex(on) => self.edit(|f| f.regex = on),
            Msg::IgnoreCase(on) => self.edit(|f| f.ignore_case = on),
            Msg::Exit(text) => self.edit(|f| f.exit = text),
            Msg::CommandMatch(text) => self.edit(|f| f.command_match = text),
            Msg::Event(event) => self.edit(|f| f.event = event),
            Msg::Channel(text) => self.edit(|f| f.channel = text),
            Msg::Panes(panes) => self.edit(|f| f.panes = panes),
            Msg::Hosts(text) => self.edit(|f| f.hosts = text),
            Msg::Groups(text) => self.edit(|f| f.groups = text),
            Msg::Action(kind) => self.edit(|f| f.action = kind),
            Msg::NoticeText(text) => self.edit(|f| f.message = text),
            Msg::Mark(target) => self.edit(|f| f.mark = target),
            Msg::Command(text) => self.edit(|f| f.command = text),
            Msg::Snippet(text) => self.edit(|f| f.snippet = text),
            Msg::Plugin(text) => self.edit(|f| f.plugin = text),
            Msg::Cooldown(text) => self.edit(|f| f.cooldown = text),
            Msg::AllowAutomatic(on) => {
                // A suggestion is accepted without automatic; the user may allow it later.
                let possible = self
                    .editor
                    .as_ref()
                    .is_some_and(|editor| editor.form.automatic_possible() && !editor.reviewing());
                // Never on while the policy forbids it or the command has placeholders.
                if !on || (possible && !self.data.automatic_locked) {
                    self.edit(|f| f.automatic = on);
                }
            }
            Msg::DryRun => {
                let env = self.dry_env(settings);
                let block = self.block.clone();
                let editor = self.editor.as_mut()?;
                let original = editor.original.as_ref().map(|(_, name)| name.as_str());
                match editor.form.validate(list, original) {
                    Err(err) => editor.error = Some(err),
                    Ok(spec) => {
                        editor.error = None;
                        editor.dry_stale = false;
                        editor.dry_without_block = block.is_none();
                        editor.dry = block.map(|block| rule_form::dry_run(&spec, &block, &env));
                    }
                }
            }
            Msg::Save => {
                let editor = self.editor.as_mut()?;
                let original = editor.original.as_ref().map(|(_, name)| name.as_str());
                let spec = match editor.form.validate(list, original) {
                    Ok(spec) => spec,
                    Err(err) => {
                        editor.error = Some(err);
                        return None;
                    }
                };
                if let Some((plugin, id)) = editor.suggestion.clone() {
                    self.editor = None;
                    if self.data.plugin_rules_locked {
                        return None;
                    }
                    let rule = Spec {
                        automatic: false,
                        ..spec
                    };
                    return Some(Out::Request(Request::Accept {
                        plugin,
                        id,
                        rule: Some(Box::new(rule)),
                    }));
                }
                let place = editor
                    .original
                    .as_ref()
                    .filter(|(index, name)| at(list, *index, name).is_some())
                    .map(|(index, _)| *index);
                let out = Self::apply(settings, |rules| match place {
                    Some(index) => rules.list[index] = spec,
                    None => rules.list.push(spec),
                });
                // The form stays until the application applied the rule (`after_apply`).
                if let Some(Out::Apply(next)) = &out {
                    let index = place.unwrap_or(next.rules.list.len().saturating_sub(1));
                    editor.saving = next.rules.list.get(index).cloned();
                }
                return out;
            }
            Msg::Cancel => self.editor = None,
            Msg::Automatic(on) => {
                if self.data.automatic_locked {
                    return None;
                }
                if on {
                    self.confirm_automatic = true;
                } else {
                    self.confirm_automatic = false;
                    return Self::apply(settings, |rules| rules.automatic.enabled = false);
                }
            }
            Msg::AutomaticCancel => self.confirm_automatic = false,
            Msg::AutomaticConfirm => {
                if !std::mem::take(&mut self.confirm_automatic) || self.data.automatic_locked {
                    return None;
                }
                return Self::apply(settings, |rules| rules.automatic.enabled = true);
            }
            Msg::Resume => return Some(Out::Request(Request::SetPaused(false))),
            Msg::Allow(action) => {
                if action.is_edit() {
                    self.allow_error = None;
                    self.allow_saved = false;
                }
                self.allow.perform(action);
            }
            Msg::SaveAllow => match parse_allow(&self.allow.text()) {
                Err(err) => {
                    self.allow_error = Some(err);
                    self.allow_saved = false;
                }
                Ok(allow) => {
                    self.allow_error = None;
                    self.allow_saved = true;
                    self.allow = text_editor::Content::with_text(&allow.join("\n"));
                    return Self::apply(settings, |rules| rules.automatic.allow = allow);
                }
            },
            Msg::ClearLog => self.confirm_clear = true,
            Msg::ClearLogCancel => self.confirm_clear = false,
            Msg::ClearLogConfirm => {
                self.confirm_clear = false;
                return Some(Out::Request(Request::ClearLog));
            }
            Msg::Accept(plugin, id) => {
                if self.data.plugin_rules_locked || self.offered(&plugin, &id).is_none() {
                    return None;
                }
                return Some(Out::Request(Request::Accept {
                    plugin,
                    id,
                    rule: None,
                }));
            }
            Msg::Review(plugin, id) => {
                if self.data.plugin_rules_locked || list.len() >= MAX_RULES {
                    return None;
                }
                let offered = self.offered(&plugin, &id)?;
                let mut editor = Editor::new(None, Form::from_spec(&offered.rule));
                editor.suggestion = Some((plugin, id));
                self.confirm_delete = None;
                self.note = None;
                self.editor = Some(editor);
            }
            Msg::Dismiss(plugin, id) => {
                self.offered(&plugin, &id)?;
                return Some(Out::Request(Request::Dismiss { plugin, id }));
            }
        }
        None
    }
}

/// The allow list from the text of its box: one command per line, trimmed, empty lines and
/// repeats dropped; the first line that cannot be used is the error.
pub fn parse_allow(text: &str) -> Result<Vec<String>, String> {
    let mut allow: Vec<String> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || allow.iter().any(|known| known == line) {
            continue;
        }
        if let Err(bad) = check::check_allow(line) {
            return Err(fill(
                tr("Line {line}: {problem}"),
                &[
                    ("line", &(index + 1).to_string()),
                    ("problem", bad.message()),
                ],
            ));
        }
        allow.push(line.to_owned());
    }
    if allow.len() > MAX_ALLOW {
        return Err(fill(
            tr("At most {max} commands."),
            &[("max", &MAX_ALLOW.to_string())],
        ));
    }
    Ok(allow)
}

/// "14:05" today, else "2026-12-24 14:05" (local time).
fn when_text(unix: u64) -> String {
    let now = crate::clock::now_secs();
    let offset = crate::clock::local_offset(unix);
    let (y, mo, d, h, mi, _) = crate::clock::civil_at(unix, offset);
    let (ty, tmo, td, ..) = crate::clock::civil_at(now, crate::clock::local_offset(now));
    if (y, mo, d) == (ty, tmo, td) {
        format!("{h:02}:{mi:02}")
    } else {
        format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
    }
}

/// "3 hits · last triggered 14:05".
pub fn hits_text(stat: Option<&RuleStat>) -> String {
    let stat = stat.copied().unwrap_or_default();
    let count = stat.hits.to_string();
    match (stat.hits, stat.last) {
        (0, None) => tr("No hits yet").to_owned(),
        (0, Some(last)) => fill(tr("Last triggered {time}"), &[("time", &when_text(last))]),
        (1, Some(last)) => fill(
            tr("1 hit · last triggered {time}"),
            &[("time", &when_text(last))],
        ),
        (_, Some(last)) => fill(
            tr("{count} hits · last triggered {time}"),
            &[("count", &count), ("time", &when_text(last))],
        ),
        (_, None) => fill(tr("{count} hits"), &[("count", &count)]),
    }
}

/// The page.
pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    if let Some(editor) = &state.editor {
        return page(vec![editor_view(state, editor, settings)]);
    }
    let mut intro = vec![muted(fill(
        tr("Rules react to what happens in your panes: output, the end of a command, ssh connections and plugin data. They are saved in {path}."),
        &[("path", &state.data.file)],
    ))];
    if let Some(note) = &state.note {
        intro.push(note_hint(note.clone()));
    }
    let mut sections = vec![
        column(intro).spacing(dim::space_s()).into(),
        automatic_view(state, settings),
    ];
    if !state.data.suggestions.is_empty() && !state.data.plugin_rules_locked {
        sections.push(suggestions_view(state, settings));
    }
    sections.push(rules_view(state, settings));
    // The log is for diagnostics; it is no setting, so nothing counts as changed.
    sections.push(advanced(Category::Rules, 0, || vec![log_view(state)]));
    page(sections)
}

fn suggestions_view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let full = settings.rules.list.len() >= MAX_RULES;
    let mut rows: Vec<Element<'a, Message>> = vec![muted(
        tr("Nothing happens until you accept a rule. Accepted rules never run without asking.")
            .to_owned(),
    )];
    for offered in &state.data.suggestions {
        let head = row![
            text(crate::cleantext::one_line_max(
                &offered.rule.name,
                crate::rules::MAX_NAME_CHARS
            ))
            .size(dim::font_ui()),
            overlay::pill(
                &fill(tr("Plugin: {name}"), &[("name", &offered.title)]),
                PillKind::Copper,
            ),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
        let mut name = column![head].spacing(dim::space_xxs());
        if !offered.description.is_empty() {
            name = name.push(muted(offered.description.clone()));
        }
        let key = || (offered.plugin.clone(), offered.id.clone());
        let (plugin, id) = key();
        let dismiss = msg(Msg::Dismiss(plugin, id));
        let (plugin, id) = key();
        let review = msg(Msg::Review(plugin, id));
        let (plugin, id) = key();
        let accept = msg(Msg::Accept(plugin, id));
        let controls = row![
            button_of(tr("Dismiss"), ButtonKind::Secondary, Some(dismiss)),
            button_of(
                tr("Review…"),
                ButtonKind::Secondary,
                (!full).then_some(review)
            ),
            button_of(tr("Accept"), ButtonKind::Copper, (!full).then_some(accept)),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
        rows.push(card_row(name, rule_form::summary(&offered.rule), controls));
    }
    section(
        Some(tr("Suggested by plugins")),
        vec![column(rows).spacing(dim::space_m()).into()],
    )
}

fn automatic_view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let automatic = &settings.rules.automatic;
    let locked = state.data.automatic_locked;
    let (hint, control) = if locked {
        (policy_hint(), locked_switch(false))
    } else {
        (
            tr("Only commands on the allow list below, never on live hosts and never in a broadcast. Each rule must allow it, too.").to_owned(),
            switch_with(automatic.enabled, |on| msg(Msg::Automatic(on))),
        )
    };
    let mut rows = vec![setting(
        tr("Run without asking").to_owned(),
        Some(hint),
        control,
    )];
    if state.confirm_automatic {
        rows.push(confirm_row(
            tr("Run allowed commands without asking?"),
            msg(Msg::AutomaticCancel),
            tr("Turn on"),
            msg(Msg::AutomaticConfirm),
        ));
    }
    if automatic.enabled && !locked && state.data.paused {
        rows.push(
            row![
                container_fill(note_hint(
                    tr("Automatic is paused until you resume it or Patina starts again.")
                        .to_owned()
                )),
                button_of(tr("Resume"), ButtonKind::Secondary, Some(msg(Msg::Resume))),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .into(),
        );
    }
    let mut allow = column![
        column![
            row_label(tr("Allow list")),
            muted(tr("Exact commands, one per line. A rule runs a command without asking only if it is written here word for word. No placeholders.").to_owned()),
        ]
        .spacing(dim::space_xxs()),
        text_area(
            "rule-allow",
            &state.allow,
            Some("systemctl restart nginx"),
            ALLOW_HEIGHT,
            |action| msg(Msg::Allow(action)),
        ),
    ]
    .spacing(dim::space_s());
    let mut save = row![].spacing(dim::space_m()).align_y(Alignment::Center);
    if let Some(err) = &state.allow_error {
        save = save.push(container_fill(error_hint(err.clone())));
    } else if state.allow_saved {
        save = save.push(container_fill(muted(tr("Allow list saved.").to_owned())));
    } else {
        save = save.push(space::horizontal());
    }
    save = save.push(button_of(
        tr("Save list"),
        ButtonKind::Secondary,
        Some(msg(Msg::SaveAllow)),
    ));
    allow = allow.push(save);
    rows.push(allow.into());
    section(Some(tr("Automatic runs")), rows)
}

fn container_fill<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    iced::widget::container(content).width(Length::Fill).into()
}

fn rules_view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let list = &settings.rules.list;
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if list.is_empty() {
        rows.push(muted(
            tr("No rules yet. “New rule” adds one, or “Command block: create rule” in the command palette starts one from a command block.").to_owned(),
        ));
    }
    for (index, spec) in list.iter().enumerate() {
        rows.push(rule_row(state, index, spec));
    }
    let full = list.len() >= MAX_RULES;
    let mut buttons = row![].spacing(dim::space_m()).align_y(Alignment::Center);
    if full {
        buttons = buttons.push(container_fill(muted(fill(
            tr("At most {max} rules."),
            &[("max", &MAX_RULES.to_string())],
        ))));
    } else {
        buttons = buttons.push(space::horizontal());
    }
    buttons = buttons.push(button_of(
        tr("New rule"),
        ButtonKind::Copper,
        (!full).then(|| msg(Msg::New)),
    ));
    rows.push(buttons.into());
    section(
        Some(tr("Rules")),
        vec![column(rows).spacing(dim::space_m()).into()],
    )
}

fn rule_row<'a>(state: &'a State, index: usize, spec: &'a Spec) -> Element<'a, Message> {
    let plugin_locked = matches!(spec.origin, Origin::Plugin(_)) && state.data.plugin_rules_locked;
    let mut head = row![text(crate::cleantext::one_line_max(
        &spec.name,
        crate::rules::MAX_NAME_CHARS
    ))
    .size(dim::font_ui())]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    if let Origin::Plugin(plugin) = &spec.origin {
        head = head.push(overlay::pill(
            &fill(tr("Plugin: {name}"), &[("name", plugin)]),
            PillKind::Copper,
        ));
    }
    if let Some(badge) = crate::library::badge(crate::library::Kind::Rule, &spec.name) {
        head = head.push(overlay::pill(&badge, PillKind::Neutral));
    }
    if spec.automatic {
        head = head.push(overlay::pill(
            tr("Runs without asking"),
            PillKind::Verdigris,
        ));
    }
    if spec.problem.is_some() {
        head = head.push(overlay::pill(tr("Invalid"), PillKind::Live));
    }
    if plugin_locked {
        head = head.push(overlay::pill(
            tr("Not allowed by the system policy"),
            PillKind::Neutral,
        ));
    }
    let mut name = column![head].spacing(dim::space_xxs());
    if let Some(problem) = &spec.problem {
        name = name.push(error_hint(problem.message()));
    }
    let details = if spec.problem.is_some() {
        rule_form::summary(spec)
    } else {
        rule_form::summary(spec) + " · " + &hits_text(state.data.stats.get(&spec.name))
    };
    let mut controls = row![].spacing(dim::space_m()).align_y(Alignment::Center);
    if state
        .confirm_delete
        .as_ref()
        .is_some_and(|(at, name)| *at == index && *name == spec.name)
    {
        controls = controls
            .push(text(tr("Delete this rule?")).size(dim::font_ui()))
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
        let switch = if spec.problem.is_some() || plugin_locked {
            locked_switch(spec.enabled)
        } else {
            let name = spec.name.clone();
            switch_with(spec.enabled, move |on| {
                msg(Msg::Enabled(index, name.clone(), on))
            })
        };
        controls = controls
            .push(switch)
            .push(button_of(
                tr("Edit"),
                ButtonKind::Secondary,
                Some(msg(Msg::Edit(index, spec.name.clone()))),
            ))
            .push(button_of(
                tr("Delete"),
                ButtonKind::Danger,
                Some(msg(Msg::Delete(index, spec.name.clone()))),
            ));
    }
    card_row(name, details, controls)
}

fn log_view(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = vec![muted(
        tr("What rules did: time (UTC), rule, pane, host, action and result. Never any output or command.").to_owned(),
    )];
    if state.data.log.is_empty() {
        rows.push(muted(tr("Nothing yet.").to_owned()));
    } else {
        let t = theme::tokens();
        let lines = state.data.log.iter().map(|line| {
            text(line.as_str())
                .size(dim::font_small())
                .font(crate::fonts::TERMINAL_FONT)
                .color(t.text_secondary)
                .into()
        });
        rows.push(column(lines).spacing(dim::space_xxs()).into());
    }
    let clear: Element<'_, Message> = if state.confirm_clear {
        confirm_row(
            tr("Clear the rule log?"),
            msg(Msg::ClearLogCancel),
            tr("Clear"),
            msg(Msg::ClearLogConfirm),
        )
    } else {
        row![
            space::horizontal(),
            button_of(
                tr("Clear"),
                ButtonKind::Secondary,
                (!state.data.log.is_empty()).then(|| msg(Msg::ClearLog)),
            )
        ]
        .into()
    };
    rows.push(clear);
    section(Some(tr("Rule log")), rows)
}

fn width(value: f32) -> Length {
    Length::Fixed(dim::scaled(value))
}

/// The rows of the trigger.
fn trigger_rows<'a>(form: &'a Form, rows: &mut Vec<Element<'a, Message>>) {
    let options = TriggerKind::ALL
        .iter()
        .map(|kind| (*kind, kind.label().to_owned()))
        .collect();
    rows.push(setting(
        tr("When").to_owned(),
        None,
        segmented_of(options, form.trigger, |kind| msg(Msg::Trigger(kind))),
    ));
    match form.trigger {
        TriggerKind::Output | TriggerKind::Channel => {
            let hint = if form.trigger == TriggerKind::Output {
                tr("Looked for when a command ends; without the shell integration in guessed blocks.")
            } else {
                tr("Optional: only data that contains it.")
            };
            rows.push(setting(
                tr("Pattern").to_owned(),
                Some(hint.to_owned()),
                field(
                    "rule-pattern",
                    tr("e.g. No space left on device"),
                    &form.pattern,
                    |text| msg(Msg::Pattern(text)),
                    width(FIELD_WIDTH),
                ),
            ));
            rows.push(setting(
                tr("Pattern kind").to_owned(),
                None,
                segmented_of(
                    vec![
                        (false, tr("Text").to_owned()),
                        (true, tr("Regular expression").to_owned()),
                    ],
                    form.regex,
                    |on| msg(Msg::Regex(on)),
                ),
            ));
            rows.push(setting(
                tr("Ignore case").to_owned(),
                None,
                switch_with(form.ignore_case, |on| msg(Msg::IgnoreCase(on))),
            ));
        }
        TriggerKind::Connection => {
            let options = vec![
                (ConnEvent::Opened, tr("Opened").to_owned()),
                (ConnEvent::Closed, tr("Closed").to_owned()),
                (ConnEvent::Failed, tr("Failed").to_owned()),
            ];
            rows.push(setting(
                tr("Event").to_owned(),
                Some(tr("Connection rules apply to ssh panes.").to_owned()),
                segmented_of(options, form.event, |event| msg(Msg::Event(event))),
            ));
        }
        TriggerKind::CommandEnd => {}
    }
    if matches!(form.trigger, TriggerKind::Output | TriggerKind::CommandEnd) {
        rows.push(setting(
            tr("Exit code").to_owned(),
            Some(tr("Optional. Examples: 0, !=0, 1-5").to_owned()),
            field(
                "rule-exit",
                "!=0",
                &form.exit,
                |text| msg(Msg::Exit(text)),
                width(SHORT_WIDTH),
            ),
        ));
        rows.push(setting(
            tr("Only for commands").to_owned(),
            Some(tr("Optional. * and ? are wildcards, e.g. make*").to_owned()),
            field(
                "rule-command-match",
                "make*",
                &form.command_match,
                |text| msg(Msg::CommandMatch(text)),
                width(FIELD_WIDTH),
            ),
        ));
    }
    if form.trigger == TriggerKind::Channel {
        rows.push(setting(
            tr("Channel").to_owned(),
            Some(tr("Written as plugin.channel.").to_owned()),
            field(
                "rule-channel",
                "plugin.channel",
                &form.channel,
                |text| msg(Msg::Channel(text)),
                width(FIELD_WIDTH),
            ),
        ));
    }
}

/// The rows of the scope (not for channel rules: they have no pane).
fn scope_rows<'a>(form: &'a Form, rows: &mut Vec<Element<'a, Message>>) {
    if form.trigger == TriggerKind::Channel {
        return;
    }
    let options = vec![
        (PaneKind::All, tr("All panes").to_owned()),
        (PaneKind::Local, tr("Local").to_owned()),
        (PaneKind::Ssh, tr("SSH").to_owned()),
    ];
    rows.push(setting(
        tr("Where").to_owned(),
        None,
        segmented_of(options, form.panes, |panes| msg(Msg::Panes(panes))),
    ));
    rows.push(setting(
        tr("Hosts").to_owned(),
        Some(tr("Optional: host patterns, separated by commas.").to_owned()),
        field(
            "rule-hosts",
            "web-*, db1",
            &form.hosts,
            |text| msg(Msg::Hosts(text)),
            width(FIELD_WIDTH),
        ),
    ));
    rows.push(setting(
        tr("Groups").to_owned(),
        Some(tr("Optional: tab groups, separated by commas.").to_owned()),
        field(
            "rule-groups",
            "",
            &form.groups,
            |text| msg(Msg::Groups(text)),
            width(FIELD_WIDTH),
        ),
    ));
}

/// The rows of the action.
fn action_rows<'a>(
    state: &'a State,
    form: &'a Form,
    settings: &'a Settings,
    rows: &mut Vec<Element<'a, Message>>,
) {
    let options = ActionKind::ALL
        .iter()
        .map(|kind| (*kind, kind.label().to_owned()))
        .collect();
    rows.push(setting(
        tr("Then").to_owned(),
        None,
        choice_pick(
            options,
            form.action,
            |kind| msg(Msg::Action(kind)),
            FIELD_WIDTH,
        ),
    ));
    match form.action {
        ActionKind::Notice => rows.push(setting(
            tr("Text").to_owned(),
            None,
            field(
                "rule-notice",
                tr("e.g. The disk is full"),
                &form.message,
                |text| msg(Msg::NoticeText(text)),
                width(FIELD_WIDTH),
            ),
        )),
        ActionKind::Mark => {
            let options = vec![
                (MarkTarget::Block, tr("Block").to_owned()),
                (MarkTarget::Pane, tr("Pane").to_owned()),
                (MarkTarget::Tab, tr("Tab").to_owned()),
            ];
            rows.push(setting(
                tr("Mark").to_owned(),
                None,
                segmented_of(options, form.mark, |target| msg(Msg::Mark(target))),
            ));
        }
        ActionKind::HostNote => rows.push(muted(
            tr("Shows the note saved for the pane's host, if it has one.").to_owned(),
        )),
        ActionKind::Suggest | ActionKind::Run => {
            let hint = if form.action == ActionKind::Suggest {
                tr("Put into the empty command line, never sent.")
            } else {
                tr("A dialog shows the command, the pane and the host first; Cancel is the default. Live hosts get the live warning as well.")
            };
            rows.push(setting(
                tr("Command").to_owned(),
                Some(hint.to_owned()),
                field(
                    "rule-command",
                    "df -h",
                    &form.command,
                    |text| msg(Msg::Command(text)),
                    width(COMMAND_WIDTH),
                ),
            ));
            rows.push(muted(
                tr("Placeholders: {{host}}, {{user}}, {{exit}}, {{match}} and the groups of a regular expression ({{g1}} to {{g9}} or by name). Values are shell-quoted and cleaned.").to_owned(),
            ));
            if form.action == ActionKind::Suggest {
                rows.push(setting(
                    tr("Or a snippet").to_owned(),
                    Some(tr("Instead of a command: the name of a snippet.").to_owned()),
                    field(
                        "rule-snippet",
                        "",
                        &form.snippet,
                        |text| msg(Msg::Snippet(text)),
                        width(FIELD_WIDTH),
                    ),
                ));
            } else {
                automatic_row(state, form, settings, rows);
            }
        }
        ActionKind::Plugin => rows.push(setting(
            tr("Plugin").to_owned(),
            Some(tr("The plugin needs the right to receive rule events.").to_owned()),
            field(
                "rule-plugin",
                "",
                &form.plugin,
                |text| msg(Msg::Plugin(text)),
                width(FIELD_WIDTH),
            ),
        )),
    }
}

/// "Allow automatic" of a run rule.
fn automatic_row<'a>(
    state: &'a State,
    form: &'a Form,
    settings: &'a Settings,
    rows: &mut Vec<Element<'a, Message>>,
) {
    if state.editor.as_ref().is_some_and(Editor::reviewing) {
        rows.push(setting(
            tr("May run without asking").to_owned(),
            Some(
                tr("A suggested rule is accepted without it; you can allow it afterwards.")
                    .to_owned(),
            ),
            locked_switch(false),
        ));
        return;
    }
    let (hint, control) = if state.data.automatic_locked {
        (policy_hint(), locked_switch(false))
    } else if !form.automatic_possible() {
        (
            tr("Commands with placeholders never run without asking.").to_owned(),
            locked_switch(false),
        )
    } else {
        (
            tr("Only if “Run without asking” is on, the command is on the allow list word for word, the host is not live and no broadcast is active.").to_owned(),
            switch_with(form.automatic, |on| msg(Msg::AllowAutomatic(on))),
        )
    };
    rows.push(setting(
        tr("May run without asking").to_owned(),
        Some(hint),
        control,
    ));
    if form.automatic && form.automatic_possible() && !state.data.automatic_locked {
        let automatic = &settings.rules.automatic;
        if !automatic.enabled {
            rows.push(note_hint(
                tr("“Run without asking” is off, so this rule still asks.").to_owned(),
            ));
        }
        if !crate::rules::gate::allowed(&form.command, &automatic.allow) {
            rows.push(note_hint(
                tr("This command is not on the allow list yet.").to_owned(),
            ));
        }
    }
}

fn editor_view<'a>(
    state: &'a State,
    editor: &'a Editor,
    settings: &'a Settings,
) -> Element<'a, Message> {
    let form = &editor.form;
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    match (&form.origin, &editor.suggestion) {
        (_, Some(_)) => rows.push(muted(
            tr("Change the rule as you like; “Accept” adds it to your rules.").to_owned(),
        )),
        (Origin::Plugin(plugin), None) => rows.push(muted(fill(
            tr("Suggested by the plugin “{plugin}”. The rule is yours now: change it as you like."),
            &[("plugin", plugin)],
        ))),
        (Origin::User, None) => {}
    }
    rows.push(setting(
        tr("Name").to_owned(),
        None,
        field(
            "rule-name",
            tr("e.g. Disk full"),
            &form.name,
            |text| msg(Msg::Name(text)),
            width(FIELD_WIDTH),
        ),
    ));
    trigger_rows(form, &mut rows);
    scope_rows(form, &mut rows);
    action_rows(state, form, settings, &mut rows);
    rows.push(setting(
        tr("Cooldown in seconds").to_owned(),
        Some(tr("Before the rule acts again in the same pane. At least 30 for rules that run without asking.").to_owned()),
        field(
            "rule-cooldown",
            "10",
            &form.cooldown,
            |text| msg(Msg::Cooldown(text)),
            width(SHORT_WIDTH),
        ),
    ));
    if let Some(err) = &editor.error {
        rows.push(error_hint(err.clone()));
    }
    if editor.dry.is_some() || editor.dry_without_block {
        rows.push(dry_view(state, editor));
    }
    rows.push(
        row![
            button_of(tr("Dry run"), ButtonKind::Secondary, Some(msg(Msg::DryRun))),
            space::horizontal(),
            button_of(tr("Cancel"), ButtonKind::Secondary, Some(msg(Msg::Cancel))),
            button_of(
                if editor.reviewing() {
                    tr("Accept")
                } else {
                    tr("Save")
                },
                ButtonKind::Copper,
                Some(msg(Msg::Save))
            ),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into(),
    );
    let title = match &editor.original {
        None if editor.reviewing() => tr("Suggested rule").to_owned(),
        Some((_, name)) => fill(
            tr("Rule “{name}”"),
            &[(
                "name",
                &crate::cleantext::one_line_max(name, crate::rules::MAX_NAME_CHARS),
            )],
        ),
        None => tr("New rule").to_owned(),
    };
    column![
        overlay::section_label(&title),
        column(rows).spacing(dim::space_xs())
    ]
    .spacing(dim::space_s())
    .width(Length::Fill)
    .into()
}

fn dry_view<'a>(state: &'a State, editor: &'a Editor) -> Element<'a, Message> {
    let t = theme::tokens();
    let mut content = column![].spacing(dim::space_s());
    match (&state.block, &editor.dry) {
        (Some(block), Some(dry)) => {
            let mut head = row![text(fill(
                tr("Dry run against {block}"),
                &[("block", &block.label())]
            ))
            .size(dim::font_ui())]
            .spacing(dim::space_m())
            .align_y(Alignment::Center);
            if block.live {
                head = head.push(overlay::pill(tr("LIVE"), PillKind::Live));
            }
            if block.estimated {
                head = head.push(overlay::pill(tr("guessed block"), PillKind::Neutral));
            }
            if !block.selected {
                head = head.push(overlay::pill(tr("newest block"), PillKind::Neutral));
            }
            content = content.push(head);
            let color = if dry.fires { t.verdigris_text } else { t.text };
            content = content.push(text(dry.verdict.clone()).size(dim::font_ui()).color(color));
            for (name, value) in &dry.values {
                content = content.push(
                    rich_text::<(), Message, iced::Theme, iced::Renderer>(vec![
                        span(format!("{{{{{name}}}}} → ")).color(t.text_secondary),
                        span(value.clone()).color(t.copper_text),
                    ])
                    .size(dim::font_small())
                    .font(crate::fonts::TERMINAL_FONT),
                );
            }
            if let Some(would) = &dry.would {
                content = content.push(text(would.clone()).size(dim::font_ui()));
            }
            if !dry.command.is_empty() {
                // Masked as one command: a find may run over a value's edge.
                let shown =
                    crate::present_view::shown_parts(dry.command.iter().map(|(p, _)| p.as_str()));
                let spans: Vec<_> = dry
                    .command
                    .iter()
                    .zip(shown)
                    .map(|((_, value), part)| {
                        span(part).color(if *value { t.copper_text } else { t.text })
                    })
                    .collect();
                content = content.push(
                    rich_text::<(), Message, iced::Theme, iced::Renderer>(spans)
                        .size(dim::font_ui())
                        .font(crate::fonts::TERMINAL_FONT),
                );
            }
            for note in &dry.notes {
                content = content.push(text(note.clone()).size(dim::font_ui()));
            }
            content = content.push(muted(
                tr("Rate limits, the cooldown and the loop protection are not part of the dry run.")
                    .to_owned(),
            ));
            if editor.dry_stale {
                content = content.push(note_hint(
                    tr("Changed since the dry run. Run it again.").to_owned(),
                ));
            }
        }
        _ => {
            content = content.push(muted(
                tr("No command block to test against. Select a finished command in a pane first, or use “Command block: create rule” in the command palette.").to_owned(),
            ));
        }
    }
    overlay::inset(content)
        .padding([dim::scaled(10.0), dim::space_l()])
        .width(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::engine::Facts;

    fn settings_with(list: Vec<Spec>) -> Settings {
        let mut settings = Settings::default();
        settings.rules.list = list;
        check::check_set(&mut settings.rules);
        settings
    }

    fn rule(name: &str) -> Spec {
        Spec {
            name: name.into(),
            pattern: "error".into(),
            message: "Look".into(),
            ..Spec::default()
        }
    }

    fn applied(out: Option<Out>) -> Settings {
        match out {
            Some(Out::Apply(settings)) => *settings,
            other => panic!("new settings expected, got {other:?}"),
        }
    }

    fn type_rule(state: &mut State, settings: &Settings, name: &str) {
        for message in [
            Msg::Name(name.into()),
            Msg::Pattern("No space left".into()),
            Msg::NoticeText("Disk full".into()),
        ] {
            assert_eq!(state.update(message, settings), None);
        }
    }

    #[test]
    fn new_edit_save_and_delete_go_through_the_settings() {
        let settings = settings_with(vec![rule("One")]);
        let mut state = State::default();
        state.open(&settings);
        assert_eq!(state.update(Msg::New, &settings), None);
        type_rule(&mut state, &settings, "one");
        // The name is taken (ignoring case): the form stays with the message.
        assert_eq!(state.update(Msg::Save, &settings), None);
        assert_eq!(
            state.editor.as_ref().unwrap().error.as_deref(),
            Some("Another rule has the same name.")
        );
        state.update(Msg::Name("Two".into()), &settings);
        let next = applied(state.update(Msg::Save, &settings));
        assert!(
            state.editor.is_some(),
            "open until the application applied it"
        );
        state.after_apply(&next);
        assert!(state.editor.is_none());
        assert_eq!(next.rules.list.len(), 2);
        assert_eq!(next.rules.list[1].name, "Two");
        assert_eq!(next.rules.list[1].problem, None);
        // Edit keeps the place and may keep the name.
        state.update(Msg::Edit(0, "One".into()), &next);
        state.update(Msg::Pattern("fatal".into()), &next);
        let edited = applied(state.update(Msg::Save, &next));
        state.after_apply(&edited);
        assert!(state.editor.is_none());
        assert_eq!(edited.rules.list[0].pattern, "fatal");
        assert_eq!(edited.rules.list[1].name, "Two");
        // Delete asks first.
        assert_eq!(state.update(Msg::Delete(1, "Two".into()), &edited), None);
        assert_eq!(state.update(Msg::DeleteCancel, &edited), None);
        assert_eq!(state.update(Msg::DeleteConfirm, &edited), None);
        state.update(Msg::Delete(1, "Two".into()), &edited);
        let deleted = applied(state.update(Msg::DeleteConfirm, &edited));
        assert_eq!(deleted.rules.list.len(), 1);
    }

    #[test]
    fn rows_of_rules_with_the_same_name_act_on_their_own_rule() {
        let mut copy = rule("Disk");
        copy.pattern = "copy".into();
        let settings = settings_with(vec![rule("Disk"), copy]);
        assert!(
            settings.rules.list[1].problem.is_some(),
            "the name is taken"
        );
        let mut state = State::default();
        // Delete on the second row removes only that one.
        state.update(Msg::Delete(1, "Disk".into()), &settings);
        let deleted = applied(state.update(Msg::DeleteConfirm, &settings));
        assert_eq!(deleted.rules.list.len(), 1);
        assert_eq!(deleted.rules.list[0].pattern, "error");
        assert!(deleted.rules.list[0].enabled && deleted.rules.list[0].problem.is_none());
        // Edit on the second row opens and saves the second rule.
        state.update(Msg::Edit(1, "Disk".into()), &settings);
        assert_eq!(state.editor.as_ref().unwrap().form.pattern, "copy");
        state.update(Msg::Name("Disk copy".into()), &settings);
        let saved = applied(state.update(Msg::Save, &settings));
        assert_eq!(saved.rules.list[0].pattern, "error");
        assert_eq!(saved.rules.list[1].name, "Disk copy");
        // A row whose place no longer holds that rule does nothing.
        assert_eq!(
            state.update(Msg::Enabled(5, "Disk".into(), false), &settings),
            None
        );
        state.update(Msg::Delete(0, "Other".into()), &settings);
        assert_eq!(state.confirm_delete, None);
    }

    #[test]
    fn a_save_the_application_skipped_keeps_the_form() {
        let settings = settings_with(vec![rule("One")]);
        let mut state = State::default();
        state.update(Msg::New, &settings);
        type_rule(&mut state, &settings, "Two");
        let _ = applied(state.update(Msg::Save, &settings));
        // The file changed on disk: the application read it again instead of saving.
        let reloaded = settings_with(vec![rule("One"), rule("Three")]);
        state.after_apply(&reloaded);
        let editor = state.editor.as_ref().expect("the form stays");
        assert_eq!(editor.form.name, "Two");
        assert!(editor.error.as_deref().unwrap().contains("not saved"));
        // Saved again, it goes in and the form closes.
        let next = applied(state.update(Msg::Save, &reloaded));
        state.after_apply(&next);
        assert!(state.editor.is_none());
        assert_eq!(next.rules.list.len(), 3);
    }

    #[test]
    fn switches_of_invalid_and_policy_held_rules_send_nothing() {
        let mut bad = rule("Bad");
        bad.pattern.clear();
        let mut plugin = rule("From plugin");
        plugin.origin = Origin::Plugin("mon".into());
        let settings = settings_with(vec![rule("Good"), bad, plugin]);
        let mut state = State::default();
        let off = applied(state.update(Msg::Enabled(0, "Good".into(), false), &settings));
        assert!(!off.rules.list[0].enabled);
        assert_eq!(
            state.update(Msg::Enabled(1, "Bad".into(), true), &settings),
            None
        );
        assert!(state
            .update(Msg::Enabled(2, "From plugin".into(), false), &settings)
            .is_some());
        state.data.plugin_rules_locked = true;
        assert_eq!(
            state.update(Msg::Enabled(2, "From plugin".into(), false), &settings),
            None
        );
    }

    #[test]
    fn a_rule_changed_outside_takes_its_form_along() {
        let settings = settings_with(vec![rule("One"), rule("Two")]);
        let mut state = State::default();
        state.update(Msg::Edit(1, "Two".into()), &settings);
        state.update(Msg::Pattern("typed".into()), &settings);
        state.set_data(Snapshot::default(), &settings);
        assert_eq!(state.editor.as_ref().unwrap().form.pattern, "typed");
        state.update(Msg::Delete(0, "One".into()), &settings);
        let renamed = settings_with(vec![rule("Uno"), rule("Zwei")]);
        state.set_data(Snapshot::default(), &renamed);
        assert!(state.editor.is_none());
        assert_eq!(state.confirm_delete, None);
        assert_eq!(
            state.note.as_deref(),
            Some("The rule was changed outside the editor.")
        );
        // A new rule's form has no original and stays.
        state.update(Msg::New, &renamed);
        state.set_data(Snapshot::default(), &settings);
        assert!(state.editor.is_some());
    }

    #[test]
    fn automatic_needs_a_confirmation_and_the_policy() {
        let settings = settings_with(Vec::new());
        let mut state = State::default();
        assert_eq!(state.update(Msg::Automatic(true), &settings), None);
        assert!(state.confirm_automatic);
        assert_eq!(state.update(Msg::AutomaticCancel, &settings), None);
        assert_eq!(state.update(Msg::AutomaticConfirm, &settings), None);
        state.update(Msg::Automatic(true), &settings);
        let on = applied(state.update(Msg::AutomaticConfirm, &settings));
        assert!(on.rules.automatic.enabled);
        let off = applied(state.update(Msg::Automatic(false), &on));
        assert!(!off.rules.automatic.enabled);
        // Held by the policy: nothing, not even a question.
        state.data.automatic_locked = true;
        assert_eq!(state.update(Msg::Automatic(true), &settings), None);
        assert!(!state.confirm_automatic);
        state.confirm_automatic = true;
        assert_eq!(state.update(Msg::AutomaticConfirm, &settings), None);
        // Nor in a rule.
        state.update(Msg::New, &settings);
        state.update(Msg::Action(ActionKind::Run), &settings);
        state.update(Msg::Command("systemctl restart nginx".into()), &settings);
        state.update(Msg::AllowAutomatic(true), &settings);
        assert!(!state.editor.as_ref().unwrap().form.automatic);
        state.data.automatic_locked = false;
        state.update(Msg::AllowAutomatic(true), &settings);
        assert!(state.editor.as_ref().unwrap().form.automatic);
        // A command with placeholders cannot have it.
        state.update(Msg::AllowAutomatic(false), &settings);
        state.update(Msg::Command("echo {{host}}".into()), &settings);
        state.update(Msg::AllowAutomatic(true), &settings);
        assert!(!state.editor.as_ref().unwrap().form.automatic);
        assert_eq!(
            state.update(Msg::Resume, &settings),
            Some(Out::Request(Request::SetPaused(false)))
        );
    }

    #[test]
    fn the_allow_list_is_checked_line_by_line_and_saved_on_request() {
        assert_eq!(
            parse_allow("df -h\n\n  df -h  \nuptime\n"),
            Ok(vec!["df -h".to_owned(), "uptime".to_owned()])
        );
        assert_eq!(
            parse_allow("df -h\necho {{host}}"),
            Err(
                "Line 2: An allowed command must be one line without placeholders (at most 1024 bytes)."
                    .to_owned()
            )
        );
        let many: String = (0..=MAX_ALLOW).map(|n| format!("cmd {n}\n")).collect();
        assert_eq!(parse_allow(&many), Err("At most 100 commands.".to_owned()));
        let settings = settings_with(Vec::new());
        let mut state = State::default();
        state.open(&settings);
        let paste = text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new(
            "uptime\nuptime".to_owned(),
        )));
        assert_eq!(state.update(Msg::Allow(paste), &settings), None);
        let saved = applied(state.update(Msg::SaveAllow, &settings));
        assert_eq!(saved.rules.automatic.allow, ["uptime"]);
        assert!(state.allow_saved);
    }

    #[test]
    fn the_dry_run_asks_nothing_of_the_application() {
        let settings = settings_with(Vec::new());
        let mut state = State::default();
        state.update(Msg::New, &settings);
        // Nothing to test yet: the form's problem.
        assert_eq!(state.update(Msg::DryRun, &settings), None);
        assert!(state.editor.as_ref().unwrap().error.is_some());
        type_rule(&mut state, &settings, "Disk");
        assert_eq!(state.update(Msg::DryRun, &settings), None);
        assert!(state.editor.as_ref().unwrap().dry_without_block);
        state.set_block(Some(BlockInfo {
            command: "cp a b".into(),
            output: Some("cp: No space left on device".into()),
            exit: Some(1),
            estimated: false,
            facts: Facts::default(),
            live: false,
            broadcast: false,
            pane: "#1".into(),
            selected: false,
        }));
        assert!(!state.wants_block());
        assert_eq!(state.update(Msg::DryRun, &settings), None);
        let editor = state.editor.as_ref().unwrap();
        assert!(editor.dry.as_ref().unwrap().fires);
        assert!(!editor.dry_stale);
        state.update(Msg::Pattern("other".into()), &settings);
        assert!(state.editor.as_ref().unwrap().dry_stale);
    }

    #[test]
    fn every_field_of_the_form_reaches_the_saved_rule() {
        use crate::rules::{ConnEvent, MarkTarget, PaneKind};
        let settings = settings_with(Vec::new());
        let mut state = State::default();
        state.update(Msg::New, &settings);
        for message in [
            Msg::Name("Build failed".into()),
            Msg::Trigger(TriggerKind::CommandEnd),
            Msg::Exit(" !=0 ".into()),
            Msg::CommandMatch("make*".into()),
            Msg::Panes(PaneKind::Ssh),
            Msg::Hosts("web-*, db1".into()),
            Msg::Groups("Prod".into()),
            Msg::Action(ActionKind::Mark),
            Msg::Mark(MarkTarget::Tab),
            Msg::Cooldown("45".into()),
            // Fields of other kinds are kept in the form but stay out of the rule.
            Msg::Pattern("error".into()),
            Msg::Regex(true),
            Msg::IgnoreCase(true),
            Msg::Event(ConnEvent::Failed),
            Msg::Channel("feed.alarms".into()),
            Msg::NoticeText("Look".into()),
            Msg::Snippet("Disk usage".into()),
            Msg::Plugin("tips".into()),
        ] {
            assert_eq!(state.update(message, &settings), None);
        }
        let form = &state.editor.as_ref().unwrap().form;
        assert_eq!(form.event, ConnEvent::Failed);
        assert_eq!(form.channel, "feed.alarms");
        assert_eq!(
            (form.snippet.as_str(), form.plugin.as_str()),
            ("Disk usage", "tips")
        );
        assert!(form.regex && form.ignore_case);
        let saved = applied(state.update(Msg::Save, &settings));
        let spec = &saved.rules.list[0];
        assert_eq!(spec.problem, None);
        assert_eq!(
            (
                spec.trigger.as_str(),
                spec.exit.as_str(),
                spec.command_match.as_str()
            ),
            ("command_end", "!=0", "make*")
        );
        assert_eq!(spec.panes, "ssh");
        assert_eq!(spec.hosts, ["web-*", "db1"]);
        assert_eq!(spec.groups, ["Prod"]);
        assert_eq!((spec.action.as_str(), spec.mark.as_str()), ("mark", "tab"));
        assert_eq!(spec.cooldown, 45);
        assert!(spec.pattern.is_empty() && !spec.regex && !spec.ignore_case);
        assert!(spec.event.is_empty() && spec.channel.is_empty());
        assert!(spec.message.is_empty() && spec.snippet.is_empty() && spec.plugin.is_empty());
    }

    #[test]
    fn the_dry_run_result_shows_on_the_page() {
        let _ = crate::view::measure_cell(14.0);
        let mut settings = settings_with(Vec::new());
        settings.rules.automatic.allow = vec!["systemctl restart nginx".into()];
        let mut state = State::default();
        state.open(&settings);
        state.update(Msg::New, &settings);
        for message in [
            Msg::Name("Unit failed".into()),
            Msg::Pattern(r"unit (\S+) failed".into()),
            Msg::Regex(true),
            Msg::Action(ActionKind::Run),
            Msg::Command("systemctl restart {{g1}}".into()),
        ] {
            state.update(message, &settings);
        }
        let block = |live: bool, estimated: bool, selected: bool| BlockInfo {
            command: "systemctl status nginx".into(),
            output: Some("unit nginx failed".into()),
            exit: Some(3),
            estimated,
            facts: Facts::default(),
            live,
            broadcast: false,
            pane: "web-1".into(),
            selected,
        };
        for (live, estimated, selected) in [(true, true, false), (false, false, true)] {
            state.set_block(Some(block(live, estimated, selected)));
            state.update(Msg::DryRun, &settings);
            let dry = state.editor.as_ref().unwrap().dry.clone().unwrap();
            assert!(dry.fires);
            assert_eq!(dry.values, [("g1".to_owned(), "'nginx'".to_owned())]);
            assert_eq!(
                dry.command,
                [
                    ("systemctl restart ".to_owned(), false),
                    ("'nginx'".to_owned(), true)
                ]
            );
            assert_eq!(
                live,
                dry.notes
                    .iter()
                    .any(|note| note.starts_with("The pane is a live host")),
                "{:?}",
                dry.notes
            );
            crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        }
        // An edit after the dry run marks it as old.
        state.update(Msg::Command("systemctl restart nginx".into()), &settings);
        assert!(state.editor.as_ref().unwrap().dry_stale);
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        // The switch "May run without asking" in each of its states.
        state.update(Msg::AllowAutomatic(true), &settings);
        assert!(state.editor.as_ref().unwrap().form.automatic);
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        settings.rules.automatic.enabled = true;
        settings.rules.automatic.allow.clear();
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        state.data.automatic_locked = true;
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        state.data.automatic_locked = false;
        state.update(Msg::Command("echo {{g1}}".into()), &settings);
        assert!(!state.editor.as_ref().unwrap().form.automatic_possible());
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
    }

    #[test]
    fn a_skipped_save_of_an_edit_follows_its_rule_to_its_new_place() {
        let settings = settings_with(vec![rule("One"), rule("Two")]);
        let mut state = State::default();
        state.update(Msg::Edit(1, "Two".into()), &settings);
        state.update(Msg::Pattern("fatal".into()), &settings);
        let _ = applied(state.update(Msg::Save, &settings));
        // Read again from disk: "Two" moved to the front, unchanged.
        let reloaded = settings_with(vec![rule("Two"), rule("Zero"), rule("One")]);
        state.after_apply(&reloaded);
        let editor = state.editor.as_ref().expect("the form stays");
        assert_eq!(editor.original, Some((0, "Two".to_owned())));
        let saved = applied(state.update(Msg::Save, &reloaded));
        assert_eq!(saved.rules.list[0].pattern, "fatal");
        assert_eq!(saved.rules.list.len(), 3);
        // Gone from the file: Save adds it again.
        state.after_apply(&reloaded);
        let _ = applied(state.update(Msg::Save, &reloaded));
        let without = settings_with(vec![rule("One")]);
        state.after_apply(&without);
        assert_eq!(state.editor.as_ref().unwrap().original, None);
        let added = applied(state.update(Msg::Save, &without));
        assert_eq!(added.rules.list.len(), 2);
        assert_eq!(added.rules.list[1].name, "Two");
        // Nothing open, nothing saving: nothing to do.
        let mut idle = State::default();
        idle.after_apply(&without);
        assert!(idle.editor.is_none());
    }

    #[test]
    fn a_full_list_takes_no_new_rule() {
        let _ = crate::view::measure_cell(14.0);
        let list = (0..MAX_RULES).map(|i| rule(&format!("R{i}"))).collect();
        let settings = settings_with(list);
        let mut state = State::default();
        state.open(&settings);
        assert_eq!(state.update(Msg::New, &settings), None);
        assert!(state.editor.is_none());
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
    }

    #[test]
    fn clearing_the_log_asks_first() {
        let settings = settings_with(Vec::new());
        let mut state = State::default();
        assert_eq!(state.update(Msg::ClearLog, &settings), None);
        assert_eq!(state.update(Msg::ClearLogCancel, &settings), None);
        state.update(Msg::ClearLog, &settings);
        assert_eq!(
            state.update(Msg::ClearLogConfirm, &settings),
            Some(Out::Request(Request::ClearLog))
        );
    }

    #[test]
    fn hits_read_well() {
        assert_eq!(hits_text(None), "No hits yet");
        let now = crate::clock::now_secs();
        let one = hits_text(Some(&RuleStat {
            hits: 1,
            last: Some(now),
        }));
        assert!(one.starts_with("1 hit · last triggered "), "{one}");
        assert_eq!(one.len(), "1 hit · last triggered 12:00".len());
        let old = hits_text(Some(&RuleStat {
            hits: 3,
            last: Some(86_400 * 400),
        }));
        assert!(old.starts_with("3 hits · last triggered 1971-"), "{old}");
        assert!(hits_text(Some(&RuleStat {
            hits: 0,
            last: Some(now)
        }))
        .starts_with("Last triggered "));
    }

    #[test]
    fn the_page_builds_in_both_languages_in_every_state() {
        let _ = crate::view::measure_cell(14.0);
        let mut bad = rule("Bad");
        bad.pattern.clear();
        let mut plugin = rule("From plugin");
        plugin.origin = Origin::Plugin("mon".into());
        let mut settings = settings_with(vec![rule("One"), bad, plugin]);
        settings.rules.automatic.enabled = true;
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            let mut state = State::default();
            crate::settings_pages::with_all_open(|| drop(view(&state, &Settings::default())));
            state.open(&settings);
            state.data.paused = true;
            state.data.log = vec!["2026-12-25 08:00:00 · One · #1 · - · Notice · shown".into()];
            state.data.plugin_rules_locked = true;
            state.confirm_automatic = true;
            state.confirm_clear = true;
            state.allow_error = Some("x".into());
            crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
            state.update(Msg::Delete(0, "One".into()), &settings);
            crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
            state.update(Msg::Edit(2, "From plugin".into()), &settings);
            for trigger in TriggerKind::ALL {
                for action in ActionKind::ALL {
                    state.update(Msg::Trigger(*trigger), &settings);
                    state.update(Msg::Action(*action), &settings);
                    crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                }
            }
            state.update(Msg::Command("df -h".into()), &settings);
            state.update(Msg::AllowAutomatic(true), &settings);
            state.update(Msg::DryRun, &settings);
            crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
            state.set_block(Some(BlockInfo {
                command: "df".into(),
                output: Some("error".into()),
                exit: None,
                estimated: true,
                facts: Facts::default(),
                live: true,
                broadcast: false,
                pane: "web".into(),
                selected: false,
            }));
            state.update(Msg::Trigger(TriggerKind::Output), &settings);
            state.update(Msg::Pattern("(err)or".into()), &settings);
            state.update(Msg::Regex(true), &settings);
            state.update(Msg::DryRun, &settings);
            state.update(Msg::Pattern("err".into()), &settings);
            crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
            // Suggestions of plugins: the list and a review.
            state.update(Msg::Cancel, &settings);
            state.data.plugin_rules_locked = false;
            state.data.suggestions = vec![offered("disk")];
            crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
            state.update(Msg::Review("tips".into(), "disk".into()), &settings);
            state.update(Msg::Action(ActionKind::Run), &settings);
            crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    fn offered(id: &str) -> Offered {
        Offered {
            plugin: "tips".into(),
            title: "Tips".into(),
            id: id.into(),
            rule: Spec {
                origin: Origin::Plugin("tips".into()),
                ..rule("Disk full")
            },
            description: "Puts df -h into the input line.".into(),
        }
    }

    #[test]
    fn suggestions_go_to_the_application_and_never_allow_automatic() {
        let settings = settings_with(vec![]);
        let mut state = State::default();
        state.open(&settings);
        state.data.suggestions = vec![offered("disk")];
        let accept = |plugin: &str, id: &str, rule: Option<Box<Spec>>| {
            Some(Out::Request(Request::Accept {
                plugin: plugin.into(),
                id: id.into(),
                rule,
            }))
        };
        assert_eq!(
            state.update(Msg::Accept("tips".into(), "disk".into()), &settings),
            accept("tips", "disk", None)
        );
        assert_eq!(
            state.update(Msg::Accept("tips".into(), "other".into()), &settings),
            None,
            "not offered"
        );
        assert_eq!(
            state.update(Msg::Dismiss("tips".into(), "disk".into()), &settings),
            Some(Out::Request(Request::Dismiss {
                plugin: "tips".into(),
                id: "disk".into()
            }))
        );
        state.update(Msg::Review("tips".into(), "disk".into()), &settings);
        state.update(Msg::Action(ActionKind::Run), &settings);
        state.update(Msg::Command("df -h".into()), &settings);
        state.update(Msg::Cooldown("60".into()), &settings);
        state.update(Msg::AllowAutomatic(true), &settings);
        assert!(!state.editor.as_ref().unwrap().form.automatic);
        let Some(Out::Request(Request::Accept {
            rule: Some(rule), ..
        })) = state.update(Msg::Save, &settings)
        else {
            panic!("Save accepts the suggestion");
        };
        assert_eq!(rule.origin, Origin::Plugin("tips".into()));
        assert!(!rule.automatic);
        assert!(state.editor.is_none());
        // Withdrawn while under review: the form goes, with a word.
        state.update(Msg::Review("tips".into(), "disk".into()), &settings);
        state.set_data(Snapshot::default(), &settings);
        assert!(state.editor.is_none() && state.note.is_some());
        // Locked by the policy: nothing goes out.
        state.data.suggestions = vec![offered("disk")];
        state.data.plugin_rules_locked = true;
        assert_eq!(
            state.update(Msg::Accept("tips".into(), "disk".into()), &settings),
            None
        );
        state.update(Msg::Review("tips".into(), "disk".into()), &settings);
        assert!(state.editor.is_none());
    }

    #[test]
    fn the_texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("settings_rules.rs"));
    }
}
