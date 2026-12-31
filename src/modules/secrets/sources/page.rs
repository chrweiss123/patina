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

use crate::i18n::{count_text, fill, tr};
use crate::modules::secrets::settings::Typed;
use crate::modules::secrets::vault::Approval;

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
    /// Removes the KeePass file of source `id` (title: its name for the confirm bar). The
    /// page stages it until "Apply".
    Remove(String, String),
    /// A level looser than the one set was asked for while the vault is locked.
    LevelRefused,
    /// The entries of a source open or close.
    Entries(String),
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
    /// The sources whose entries are listed.
    pub open: Vec<String>,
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
            Msg::Remove(id, _) => return Some(Request::Remove(id)),
            Msg::LevelRefused => {
                self.level_refused =
                    Some(tr("Unlock the vault to loosen the level for scripts.").to_owned());
            }
            Msg::Entries(id) => {
                if let Some(at) = self.open.iter().position(|open| *open == id) {
                    self.open.remove(at);
                } else {
                    self.open.push(id);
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
}

/// What a status says in words ("Unlocked · 42 entries").
pub fn status_text(source: &SourceRow) -> String {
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
pub fn entry_details(entry: &EntryRow) -> String {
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
