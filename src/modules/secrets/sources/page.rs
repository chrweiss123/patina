// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Sources" and "Scripts" sections of the Secrets page (below the vault's list).
//!
//! "Sources": the password managers Patina reads (the keyring, KeePass files, Bitwarden): their
//! entries (names, users, URLs, the name scripts use; never values), "Unlock" and "Lock" on
//! click, adding and removing KeePass files. "Scripts": the level for every script access
//! (`[secrets] script_access`) and the recent access log with "Clear log".
//!
//! Like the rest of the page it shows what the application gives it ([`Shown`]) and hands its
//! work over ([`Request`]); passwords typed here are [`Typed`] (wiped) and taken by the
//! application when it acts.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Length};

use crate::focus::{self, Spec};
use crate::i18n::{count_text, fill, tr};
use crate::modules::secrets::settings::{approval_label, Typed};
use crate::modules::secrets::vault::Approval;
use crate::overlay;
use crate::present_view::text;
use crate::settings_pages::{button_of, confirm_row, error_hint, muted, section, segmented_of};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

use super::SourceKind;

/// Most entries listed over all sources (a search narrows more).
pub const MAX_ROWS: usize = 200;
/// Most lines of the access log shown.
pub const LOG_ROWS: usize = 50;

pub const SEARCH_FIELD: &str = "sources-search";
pub const PASSWORD_FIELD: &str = "sources-password";
pub const KEY_FILE_FIELD: &str = "sources-key-file";
pub const ADD_PATH_FIELD: &str = "sources-add-path";
pub const ADD_KEY_FILE_FIELD: &str = "sources-add-key-file";
pub const ADD_PASSWORD_FIELD: &str = "sources-add-password";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Search,
    Password,
    KeyFile,
    AddPath,
    AddKeyFile,
    AddPassword,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Input(Field, Typed),
    Refresh,
    /// Open the unlock form of a source (KeePass, Bitwarden).
    OpenUnlock(String),
    CancelUnlock,
    Unlock,
    /// Unlock a locked collection of the keyring: source id, collection reference.
    UnlockPart(String, String),
    Lock(String),
    OpenAdd,
    CancelAdd,
    Add,
    AskRemove(String),
    CancelRemove,
    Remove,
    Level(Approval),
    AskClear,
    CancelClear,
    ClearLog,
}

/// What the application has to do. Passwords are not in here: the application takes them
/// ([`State::take_unlock`], [`State::take_add`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Refresh,
    Unlock(String),
    UnlockPart(String, String),
    Lock(String),
    Add,
    Remove(String),
    Level(Approval),
    ClearLog,
}

/// Where a source stands, as the page shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Looking,
    Missing,
    Locked,
    /// Bitwarden is installed but not logged in.
    LoggedOut,
    Unlocked,
}

/// An entry as listed: never its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryRow {
    pub name: String,
    pub user: String,
    pub url: String,
    pub group: String,
    /// The name scripts use (`None`: none, or it fits two entries).
    pub script: Option<String>,
}

/// A source as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRow {
    pub id: String,
    pub kind: SourceKind,
    /// "System keyring", the file name, "Bitwarden".
    pub title: String,
    /// The path of a KeePass file (and its key file).
    pub detail: Option<String>,
    pub status: Status,
    pub busy: bool,
    pub error: Option<String>,
    pub entries: Vec<EntryRow>,
    /// Locked collections of the keyring: reference, label.
    pub locked: Vec<(String, String)>,
    /// The remembered key file of a KeePass file.
    pub key_file: Option<String>,
}

/// One line of the access log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogRow {
    pub time: String,
    pub decision: String,
    pub names: String,
    pub program: String,
}

/// What the application shows these sections.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub sources: Vec<SourceRow>,
    pub level: Approval,
    pub log: Vec<LogRow>,
}

#[derive(Debug, Default)]
pub struct State {
    pub shown: Shown,
    pub search: String,
    /// The source whose unlock form is open.
    pub unlocking: Option<String>,
    pub password: Typed,
    pub key_file: String,
    pub adding: bool,
    pub add_path: String,
    pub add_key_file: String,
    pub add_password: Typed,
    pub confirm_remove: Option<String>,
    pub confirm_clear: bool,
    /// The outcome of the last step; `true`: an error.
    pub result: Option<(String, bool)>,
    /// Why the level for scripts was not changed (shown in "Scripts", also while locked).
    pub level_refused: Option<String>,
}

impl State {
    /// The vault locked: nothing typed or chosen here stays.
    pub fn locked(&mut self) {
        let level = self.shown.level;
        let log = std::mem::take(&mut self.shown.log);
        *self = State::default();
        self.shown.level = level;
        self.shown.log = log;
    }

    pub fn show(&mut self, shown: Shown) {
        if let Some(id) = &self.unlocking {
            let open = shown
                .sources
                .iter()
                .any(|source| &source.id == id && source.status == Status::Locked);
            if !open {
                self.unlocking = None;
                self.password.clear();
            }
        }
        self.shown = shown;
    }

    /// The entries the search lets through (at most [`MAX_ROWS`] over all sources) per source,
    /// and how many there are.
    pub fn rows(&self) -> (Vec<(&SourceRow, Vec<&EntryRow>)>, usize) {
        let query = self.search.trim().to_lowercase();
        let fits = |entry: &&EntryRow| {
            query.is_empty()
                || [&entry.name, &entry.user, &entry.url, &entry.group]
                    .iter()
                    .any(|field| field.to_lowercase().contains(&query))
                || entry
                    .script
                    .as_ref()
                    .is_some_and(|script| script.to_lowercase().contains(&query))
        };
        let mut count = 0;
        let mut left = MAX_ROWS;
        let rows = self
            .shown
            .sources
            .iter()
            .map(|source| {
                let all: Vec<&EntryRow> = source.entries.iter().filter(fits).collect();
                count += all.len();
                let take = all.len().min(left);
                left -= take;
                (source, all.into_iter().take(take).collect())
            })
            .collect();
        (rows, count)
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Input(Field::Search, typed) => self.search = typed.as_str().to_owned(),
            Msg::Input(Field::Password, typed) => self.password = typed,
            Msg::Input(Field::KeyFile, typed) => self.key_file = typed.as_str().to_owned(),
            Msg::Input(Field::AddPath, typed) => self.add_path = typed.as_str().to_owned(),
            Msg::Input(Field::AddKeyFile, typed) => self.add_key_file = typed.as_str().to_owned(),
            Msg::Input(Field::AddPassword, typed) => self.add_password = typed,
            Msg::Refresh => return Some(Request::Refresh),
            Msg::OpenUnlock(id) => {
                self.password.clear();
                self.key_file = self
                    .shown
                    .sources
                    .iter()
                    .find(|source| source.id == id)
                    .and_then(|source| source.key_file.clone())
                    .unwrap_or_default();
                self.unlocking = Some(id);
            }
            Msg::CancelUnlock => {
                self.unlocking = None;
                self.password.clear();
            }
            Msg::Unlock => {
                let id = self.unlocking.clone()?;
                let source = self.shown.sources.iter().find(|source| source.id == id)?;
                if source.busy {
                    return None;
                }
                let ready = match source.kind {
                    SourceKind::Kdbx => {
                        !self.password.is_empty() || !self.key_file.trim().is_empty()
                    }
                    _ => !self.password.is_empty(),
                };
                if !ready {
                    self.result = Some((
                        tr("Type the password (or choose the key file).").to_owned(),
                        true,
                    ));
                    return None;
                }
                self.result = None;
                return Some(Request::Unlock(id));
            }
            Msg::UnlockPart(id, part) => return Some(Request::UnlockPart(id, part)),
            Msg::Lock(id) => return Some(Request::Lock(id)),
            Msg::OpenAdd => self.adding = true,
            Msg::CancelAdd => self.clear_add(),
            Msg::Add => {
                let problem = if !self.add_path.trim().starts_with('/') {
                    Some(tr(
                        "Give the full path of the .kdbx file (starting with /).",
                    ))
                } else if !self.add_key_file.trim().is_empty()
                    && !self.add_key_file.trim().starts_with('/')
                {
                    Some(tr("Give the full path of the key file (starting with /)."))
                } else if self.add_password.is_empty() && self.add_key_file.trim().is_empty() {
                    Some(tr("Type the password (or choose the key file)."))
                } else {
                    None
                };
                if let Some(problem) = problem {
                    self.result = Some((problem.to_owned(), true));
                    return None;
                }
                self.result = None;
                return Some(Request::Add);
            }
            Msg::AskRemove(id) => self.confirm_remove = Some(id),
            Msg::CancelRemove => self.confirm_remove = None,
            Msg::Remove => return self.confirm_remove.take().map(Request::Remove),
            Msg::Level(level) => {
                self.level_refused = None;
                return Some(Request::Level(level));
            }
            Msg::AskClear => self.confirm_clear = true,
            Msg::CancelClear => self.confirm_clear = false,
            Msg::ClearLog => {
                if std::mem::take(&mut self.confirm_clear) {
                    return Some(Request::ClearLog);
                }
            }
        }
        None
    }

    fn clear_add(&mut self) {
        self.adding = false;
        self.add_path.clear();
        self.add_key_file.clear();
        self.add_password.clear();
    }

    /// For [`Request::Unlock`]: the password (wiped from the field) and the key file.
    pub fn take_unlock(&mut self) -> (Typed, Option<String>) {
        let password = std::mem::take(&mut self.password);
        let key_file = Some(self.key_file.trim().to_owned()).filter(|key| !key.is_empty());
        self.unlocking = None;
        (password, key_file)
    }

    /// For [`Request::Add`]: the file, its key file and the password (the form closes, its
    /// password is wiped).
    pub fn take_add(&mut self) -> (String, Option<String>, Typed) {
        let path = self.add_path.trim().to_owned();
        let key = Some(self.add_key_file.trim().to_owned()).filter(|key| !key.is_empty());
        let password = std::mem::take(&mut self.add_password);
        self.clear_add();
        (path, key, password)
    }

    /// The application finished a step: its message (an error or not).
    pub fn finished(&mut self, text: String, error: bool) {
        self.result = Some((text, error));
    }

    /// The level for scripts stays as it is, for this reason.
    pub fn level_refused(&mut self, text: String) {
        self.level_refused = Some(text);
    }
}

fn send(msg: Msg) -> Option<Message> {
    Some(Message::Secrets(
        crate::modules::secrets::settings::Msg::Sources(msg),
    ))
}

fn input(field: Field) -> impl Fn(String) -> Message {
    move |text| {
        Message::Secrets(crate::modules::secrets::settings::Msg::Sources(Msg::Input(
            field,
            Typed::new(text),
        )))
    }
}

/// A field: dots while `hidden` (passwords), masked by presentation mode like every input.
fn field<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    hidden: Option<bool>,
    which: Field,
    submit: Option<Msg>,
) -> Element<'a, Message> {
    let widget = match hidden {
        Some(hidden) => crate::present_view::secret_input(placeholder, value, hidden),
        None => crate::present_view::text_input(placeholder, value),
    };
    let mut widget = widget
        .id(id)
        .on_input(input(which))
        .size(dim::font_ui())
        .padding([dim::space_m(), dim::space_l()])
        .width(Length::Fixed(dim::scaled(320.0)))
        .style(overlay::input_style(dim::radius_button_large()));
    if let Some(submit) = submit {
        widget = widget.on_submit(Message::Secrets(
            crate::modules::secrets::settings::Msg::Sources(submit),
        ));
    }
    focus::control(widget, Spec::text(id.into()), dim::radius_button_large())
}

fn line<'a>(label: &str, control: Element<'a, Message>) -> Element<'a, Message> {
    row![
        container(text(label.to_owned()).size(dim::font_ui())).width(Length::Fill),
        control
    ]
    .spacing(dim::space_xl())
    .align_y(Alignment::Center)
    .padding([dim::space_s(), 0.0])
    .into()
}

fn buttons(list: Vec<Element<'_, Message>>) -> Element<'_, Message> {
    row(list)
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into()
}

fn status_text(source: &SourceRow) -> String {
    let count = count_text(source.entries.len(), "1 entry", "{count} entries");
    match (&source.status, source.busy) {
        (_, true) => tr("Working…").to_owned(),
        (Status::Looking, _) => tr("Looking…").to_owned(),
        (Status::Missing, _) => tr("Not available").to_owned(),
        (Status::Locked, _) => tr("Locked").to_owned(),
        (Status::LoggedOut, _) => tr("Not logged in").to_owned(),
        (Status::Unlocked, _) => fill(tr("Unlocked · {count}"), &[("count", &count)]),
    }
}

/// "user · URL · group · script name" of an entry.
fn entry_details(entry: &EntryRow) -> String {
    let mut parts: Vec<String> = [&entry.user, &entry.url, &entry.group]
        .into_iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect();
    parts.push(match &entry.script {
        Some(script) => fill(tr("scripts: {name}"), &[("name", script)]),
        None => tr("no unique name for scripts").to_owned(),
    });
    parts.join(" · ")
}

fn source_block<'a>(
    state: &'a State,
    source: &'a SourceRow,
    entries: &[&'a EntryRow],
) -> Vec<Element<'a, Message>> {
    let mut head: Vec<Element<'a, Message>> = vec![container(
        column![
            text(source.title.clone()).size(dim::font_ui()),
            overlay::hint(match &source.detail {
                Some(detail) => format!("{} · {detail}", status_text(source)),
                None => status_text(source),
            }),
        ]
        .spacing(dim::space_xxs()),
    )
    .width(Length::Fill)
    .into()];
    let idle = !source.busy;
    match (source.kind, &source.status) {
        (SourceKind::Kdbx | SourceKind::Bitwarden, Status::Locked) => head.push(button_of(
            tr("Unlock"),
            ButtonKind::Primary,
            idle.then(|| send(Msg::OpenUnlock(source.id.clone())))
                .flatten(),
        )),
        (SourceKind::Kdbx | SourceKind::Bitwarden, Status::Unlocked) => head.push(button_of(
            tr("Lock"),
            ButtonKind::Secondary,
            idle.then(|| send(Msg::Lock(source.id.clone()))).flatten(),
        )),
        _ => {}
    }
    if source.kind == SourceKind::Kdbx {
        head.push(button_of(
            tr("Remove"),
            ButtonKind::Secondary,
            send(Msg::AskRemove(source.id.clone())),
        ));
    }
    let mut rows = vec![buttons(head)];
    if state.confirm_remove.as_deref() == Some(source.id.as_str()) {
        rows.push(confirm_row(
            &fill(
                tr("Remove “{name}” from the list? The file itself stays."),
                &[("name", &source.title)],
            ),
            Message::Secrets(crate::modules::secrets::settings::Msg::Sources(
                Msg::CancelRemove,
            )),
            tr("Remove"),
            Message::Secrets(crate::modules::secrets::settings::Msg::Sources(Msg::Remove)),
        ));
    }
    if source.status == Status::LoggedOut {
        rows.push(muted(
            tr("Log in once with “bw login” in a terminal; then Patina can unlock it.").to_owned(),
        ));
    }
    if let Some(error) = &source.error {
        rows.push(error_hint(error.clone()));
    }
    if state.unlocking.as_deref() == Some(source.id.as_str()) {
        let label = match source.kind {
            SourceKind::Bitwarden => tr("Master password"),
            _ => tr("Password"),
        };
        rows.push(line(
            label,
            field(
                PASSWORD_FIELD,
                "",
                state.password.as_str(),
                Some(true),
                Field::Password,
                Some(Msg::Unlock),
            ),
        ));
        if source.kind == SourceKind::Kdbx {
            rows.push(line(
                tr("Key file (optional)"),
                field(
                    KEY_FILE_FIELD,
                    "/home/ops/work.keyx",
                    &state.key_file,
                    None,
                    Field::KeyFile,
                    Some(Msg::Unlock),
                ),
            ));
        }
        rows.push(buttons(vec![
            button_of(tr("Unlock"), ButtonKind::Primary, send(Msg::Unlock)),
            button_of(tr("Cancel"), ButtonKind::Secondary, send(Msg::CancelUnlock)),
        ]));
    }
    for (reference, label) in &source.locked {
        rows.push(buttons(vec![
            container(
                column![
                    text(label.clone()).size(dim::font_ui()),
                    overlay::hint(tr("Locked").to_owned()),
                ]
                .spacing(dim::space_xxs()),
            )
            .width(Length::Fill)
            .into(),
            button_of(
                tr("Unlock"),
                ButtonKind::Secondary,
                idle.then(|| send(Msg::UnlockPart(source.id.clone(), reference.clone())))
                    .flatten(),
            ),
        ]));
    }
    for entry in entries {
        rows.push(
            column![
                text(entry.name.clone()).size(dim::font_ui()),
                overlay::hint(entry_details(entry)),
            ]
            .spacing(dim::space_xxs())
            .padding([dim::space_xs(), 0.0])
            .into(),
        );
    }
    rows
}

/// The "Sources" section (shown while the vault is unlocked).
pub fn sources_section(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = vec![
        muted(
            tr("Password managers Patina reads, never writes: names, users and URLs are listed, never values. Scripts ask for an entry by the name shown; the password filler offers entries of KeePass files and Bitwarden at matching prompts. They lock together with the vault.")
                .to_owned(),
        ),
        buttons(vec![
            container(field(
                SEARCH_FIELD,
                tr("Search entries"),
                &state.search,
                None,
                Field::Search,
                None,
            ))
            .width(Length::Fill)
            .into(),
            button_of(tr("Refresh"), ButtonKind::Secondary, send(Msg::Refresh)),
            button_of(tr("Add KeePass file"), ButtonKind::Secondary, send(Msg::OpenAdd)),
        ]),
    ];
    if let Some((text, error)) = &state.result {
        rows.push(if *error {
            error_hint(text.clone())
        } else {
            muted(text.clone())
        });
    }
    if state.adding {
        rows.push(line(
            tr("KeePass file (.kdbx)"),
            field(
                ADD_PATH_FIELD,
                "/home/ops/work.kdbx",
                &state.add_path,
                None,
                Field::AddPath,
                None,
            ),
        ));
        rows.push(line(
            tr("Key file (optional)"),
            field(
                ADD_KEY_FILE_FIELD,
                "/home/ops/work.keyx",
                &state.add_key_file,
                None,
                Field::AddKeyFile,
                None,
            ),
        ));
        rows.push(line(
            tr("Password"),
            field(
                ADD_PASSWORD_FIELD,
                "",
                state.add_password.as_str(),
                Some(true),
                Field::AddPassword,
                Some(Msg::Add),
            ),
        ));
        rows.push(muted(
            tr("Patina remembers the paths, never the password.").to_owned(),
        ));
        rows.push(buttons(vec![
            button_of(tr("Add and unlock"), ButtonKind::Primary, send(Msg::Add)),
            button_of(tr("Cancel"), ButtonKind::Secondary, send(Msg::CancelAdd)),
        ]));
    }
    let (sources, count) = state.rows();
    for (source, entries) in &sources {
        rows.extend(source_block(state, source, entries));
    }
    if state.shown.sources.is_empty() {
        rows.push(muted(
            tr("No password manager found. “Add KeePass file” adds a .kdbx file.").to_owned(),
        ));
    }
    if count > MAX_ROWS {
        rows.push(muted(fill(
            tr("{count} more: narrow the search."),
            &[("count", &(count - MAX_ROWS).to_string())],
        )));
    }
    section(Some(tr("Sources")), rows)
}

fn levels() -> Vec<(Approval, String)> {
    Approval::ALL
        .iter()
        .map(|level| (*level, approval_label(*level).to_owned()))
        .collect()
}

/// The "Scripts" section: the level for every script access and the access log.
pub fn scripts_section(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = vec![
        line(
            tr("Level for every script"),
            segmented_of(levels(), state.shown.level, |level| {
                Message::Secrets(crate::modules::secrets::settings::Msg::Sources(Msg::Level(level)))
            }),
        ),
        muted(
            tr("Applies to every “patina secret get” and “patina run”; a secret's own level counts where it is stricter. Entries of password managers always ask at least.")
                .to_owned(),
        ),
    ];
    if let Some(text) = &state.level_refused {
        rows.push(error_hint(text.clone()));
    }
    let mut head = vec![
        container(text(tr("Recent accesses").to_owned()).size(dim::font_ui()))
            .width(Length::Fill)
            .into(),
    ];
    if !state.shown.log.is_empty() {
        head.push(button_of(
            tr("Clear log"),
            ButtonKind::Secondary,
            send(Msg::AskClear),
        ));
    }
    rows.push(buttons(head));
    if state.confirm_clear {
        rows.push(confirm_row(
            tr("Clear the access log?"),
            Message::Secrets(crate::modules::secrets::settings::Msg::Sources(
                Msg::CancelClear,
            )),
            tr("Clear log"),
            Message::Secrets(crate::modules::secrets::settings::Msg::Sources(
                Msg::ClearLog,
            )),
        ));
    }
    if state.shown.log.is_empty() {
        rows.push(muted(tr("No script has asked yet.").to_owned()));
    }
    for entry in &state.shown.log {
        rows.push(
            column![
                text(format!("{} · {}", entry.decision, entry.names)).size(dim::font_ui()),
                overlay::hint(format!("{} · {}", entry.time, entry.program)),
            ]
            .spacing(dim::space_xxs())
            .into(),
        );
    }
    section(Some(tr("Scripts")), rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Typed {
        Typed::new(text.to_owned())
    }

    fn source(id: &str, kind: SourceKind, status: Status, entries: &[&str]) -> SourceRow {
        SourceRow {
            id: id.into(),
            kind,
            title: id.into(),
            detail: None,
            status,
            busy: false,
            error: None,
            entries: entries
                .iter()
                .map(|name| EntryRow {
                    name: (*name).into(),
                    user: "root".into(),
                    url: format!("ssh://{name}.example.com"),
                    group: String::new(),
                    script: Some(format!("bw:{name}")),
                })
                .collect(),
            locked: vec![(
                "/org/freedesktop/secrets/collection/x".into(),
                "Work".into(),
            )],
            key_file: Some("/home/ops/k.keyx".into()),
        }
    }

    #[test]
    fn unlocking_takes_the_password_once_and_needs_something_typed() {
        let mut state = State::default();
        state.show(Shown {
            sources: vec![
                source("kdbx:1", SourceKind::Kdbx, Status::Locked, &[]),
                source("bitwarden", SourceKind::Bitwarden, Status::Locked, &[]),
            ],
            ..Shown::default()
        });
        state.update(Msg::OpenUnlock("kdbx:1".into()));
        assert_eq!(
            state.key_file, "/home/ops/k.keyx",
            "the remembered key file"
        );
        let _ = sources_section(&state);
        assert_eq!(
            state.update(Msg::Unlock),
            Some(Request::Unlock("kdbx:1".into())),
            "a key file alone will do"
        );
        state.update(Msg::Input(Field::KeyFile, typed("")));
        assert_eq!(state.update(Msg::Unlock), None);
        state.update(Msg::Input(Field::Password, typed("ops-day-pass")));
        assert_eq!(
            state.update(Msg::Unlock),
            Some(Request::Unlock("kdbx:1".into()))
        );
        let (password, key) = state.take_unlock();
        assert_eq!(password.as_str(), "ops-day-pass");
        assert_eq!(key, None);
        assert!(state.password.is_empty() && state.unlocking.is_none());
        // Bitwarden needs the master password.
        state.update(Msg::OpenUnlock("bitwarden".into()));
        assert_eq!(state.update(Msg::Unlock), None);
        state.update(Msg::Input(Field::Password, typed("master")));
        // The source unlocked elsewhere meanwhile: the form closes and forgets.
        let mut shown = state.shown.clone();
        shown.sources[1].status = Status::Unlocked;
        state.show(shown);
        assert!(state.unlocking.is_none() && state.password.is_empty());
    }

    #[test]
    fn adding_checks_the_form_and_a_lock_forgets_everything() {
        let mut state = State::default();
        state.update(Msg::OpenAdd);
        state.update(Msg::Input(Field::AddPath, typed("work.kdbx")));
        state.update(Msg::Input(Field::AddPassword, typed("pw")));
        assert_eq!(state.update(Msg::Add), None, "relative path");
        state.update(Msg::Input(Field::AddPath, typed(" /home/ops/work.kdbx ")));
        state.update(Msg::Input(Field::AddKeyFile, typed("k.key")));
        assert_eq!(state.update(Msg::Add), None, "relative key file");
        state.update(Msg::Input(Field::AddKeyFile, typed("")));
        state.update(Msg::Input(Field::AddPassword, typed("")));
        assert_eq!(
            state.update(Msg::Add),
            None,
            "neither password nor key file"
        );
        state.update(Msg::Input(Field::AddPassword, typed("ops-day-pass")));
        let _ = sources_section(&state);
        assert_eq!(state.update(Msg::Add), Some(Request::Add));
        let (path, key, password) = state.take_add();
        assert_eq!(path, "/home/ops/work.kdbx");
        assert_eq!(key, None);
        assert_eq!(password.as_str(), "ops-day-pass");
        assert!(!state.adding && state.add_password.is_empty());
        // A lock clears what was typed and chosen, but keeps the level and log shown.
        state.update(Msg::OpenAdd);
        state.update(Msg::Input(Field::AddPassword, typed("secret")));
        state.update(Msg::Input(Field::Search, typed("web")));
        state.shown.level = Approval::Blocked;
        state.locked();
        assert!(!state.adding && state.add_password.is_empty() && state.search.is_empty());
        assert_eq!(state.shown.level, Approval::Blocked);
        assert!(!format!("{state:?}").contains("secret\""));
    }

    #[test]
    fn remove_and_clear_ask_first_and_the_level_is_handed_on() {
        let mut state = State::default();
        assert_eq!(state.update(Msg::Remove), None);
        state.update(Msg::AskRemove("kdbx:1".into()));
        assert_eq!(
            state.update(Msg::Remove),
            Some(Request::Remove("kdbx:1".into()))
        );
        assert_eq!(state.update(Msg::ClearLog), None, "not confirmed");
        state.update(Msg::AskClear);
        let _ = scripts_section(&state);
        assert_eq!(state.update(Msg::ClearLog), Some(Request::ClearLog));
        assert_eq!(
            state.update(Msg::Level(Approval::ConfirmTouch)),
            Some(Request::Level(Approval::ConfirmTouch))
        );
        assert_eq!(
            state.update(Msg::UnlockPart("secret-service".into(), "/p".into())),
            Some(Request::UnlockPart("secret-service".into(), "/p".into()))
        );
    }

    #[test]
    fn the_search_narrows_over_all_sources() {
        let mut state = State::default();
        let many: Vec<String> = (0..150).map(|i| format!("host{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        state.show(Shown {
            sources: vec![
                source("a", SourceKind::Bitwarden, Status::Unlocked, &many),
                source("b", SourceKind::Kdbx, Status::Unlocked, &many),
            ],
            level: Approval::Confirm,
            log: vec![LogRow {
                time: "2026-12-30T01:00:00Z".into(),
                decision: "allowed".into(),
                names: "bw:host1".into(),
                program: "/usr/bin/env".into(),
            }],
        });
        let (rows, count) = state.rows();
        assert_eq!(count, 300);
        assert_eq!(rows.iter().map(|(_, e)| e.len()).sum::<usize>(), MAX_ROWS);
        state.update(Msg::Input(Field::Search, typed("HOST14")));
        let (_, count) = state.rows();
        assert_eq!(count, 2 * 11, "host14 and host140..149 in both");
        state.update(Msg::Input(Field::Search, typed("bw:host7")));
        assert_eq!(state.rows().1, 2 * 11);
        let _ = sources_section(&state);
        let _ = scripts_section(&state);
    }

    #[test]
    fn the_sections_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("page.rs"));
    }
}
