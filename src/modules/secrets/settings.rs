// SPDX-License-Identifier: GPL-3.0-or-later
//! The state of the "Secrets" page of the settings dialog (Patina Secrets, see `secrets/`): what
//! the application shows of the vault ([`Shown`]: names, users, "where used", access levels;
//! never a value), what the user typed and chose ([`State`]) and what the page asks the
//! application to do ([`Request`]). The page itself is drawn by `vaultui/page.rs`.
//!
//! What the user types for the vault (a password, a value) is kept in [`Typed`] buffers that
//! are wiped when they are replaced, cleared or dropped; the application takes them out
//! ([`State::take_unlock`] and the like) right when it needs them, and the fields are empty
//! afterwards, whether the step worked or not.
//!
//! Values are hidden. "Show" reveals one for [`REVEAL`] (never while presentation mode is on,
//! and after the question its access level asks), "Copy" puts it on the clipboard once (never
//! into the clipboard history, and out of it again after a while).

use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use crate::i18n::tr;
use crate::modules::secrets::session::QuickMode;
use crate::modules::secrets::vault::{Approval, NewEntry, Password, SecretName, SecretValue};
use crate::modules::secrets::vault2::{Cipher, FactorKind, Id, KdfParams, LegacyInfo, Progress};

/// How long "Show" reveals a value.
pub const REVEAL: Duration = Duration::from_secs(10);

/// Field ids (keyboard focus).
pub const PASSWORD_FIELD: &str = "secrets-password";
pub const KEY_FILE_FIELD: &str = "secrets-key-file";
pub const RECOVERY_FIELD: &str = "secrets-recovery";
pub const NAME_FIELD: &str = "secrets-name";
pub const VALUE_FIELD: &str = "secrets-value";
pub const USER_FIELD: &str = "secrets-user";
pub const NOTE_FIELD: &str = "secrets-note";
pub const USED_FIELD: &str = "secrets-used";
pub const RENAME_FIELD: &str = "secrets-rename";

/// Text typed into a field of the page: wiped when it is replaced, cleared or dropped; its
/// `Debug` shows nothing.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Typed(Zeroizing<String>);

impl Typed {
    pub fn new(text: String) -> Typed {
        Typed(Zeroizing::new(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Wipes the text.
    pub fn clear(&mut self) {
        *self = Typed::default();
    }

    /// The text as a vault password or value (the field is empty afterwards, the text wiped
    /// by `SecretValue::from_string`).
    pub fn take_secret(&mut self) -> SecretValue {
        SecretValue::from_string(std::mem::take(&mut *self.0))
    }
}

impl std::fmt::Debug for Typed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Typed(<hidden>)")
    }
}

/// The fields of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Password,
    KeyFile,
    Recovery,
    Name,
    Value,
    User,
    Note,
    UsedIn,
    Rename,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Input(Field, Typed),
    /// The options of the unlock form (key file, recovery code) open or close.
    Options(bool),
    Unlock,
    UnlockRecovery,
    QuickUnlock,
    Lock,
    New,
    Edit(String),
    /// The "…" menu of a row opens (again: closes).
    Menu(String),
    /// An editor with a new generated value for this secret.
    Rotate(String),
    StartRename(String),
    Rename,
    CancelRename,
    ShowValue(bool),
    Approval(Approval),
    Save,
    CancelEdit,
    AskDelete(String),
    CancelDelete,
    Delete,
    /// The eye of a row: hides, shows, or asks first (by the secret's level).
    Reveal(String),
    ConfirmReveal,
    CancelReveal,
    Copy(String),
    /// A message of the "Sources" or "Scripts" section (`secret_sources/page.rs`).
    Sources(crate::modules::secrets::sources::page::Msg),
    /// A message of the entries table (`vaultui/table`).
    Table(crate::modules::secrets::vaultui::table::Msg),
    /// The columns of the entries table changed: the choice is saved.
    Columns,
    Dialog(crate::modules::secrets::vaultui::dialogs::Msg),
    Extras(crate::modules::secrets::vaultui::extras::Msg),
}

/// What the application has to do for the page. Passwords and values are not in here: the
/// application takes them from the page when it acts ([`State::take_unlock`] and the like).
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Unlock,
    UnlockRecovery,
    QuickUnlock,
    Lock,
    /// Open the editor with this secret.
    Edit(String),
    /// Open the editor with this secret and a new generated value.
    Rotate(String),
    /// Store the editor's secret.
    Save,
    Rename(String, String),
    Delete(String),
    /// Show the value (after the question its level asks); the second: a security key must
    /// be touched first.
    Reveal(String, bool),
    Copy(String),
    /// Something for the password managers or the script level.
    Sources(crate::modules::secrets::sources::page::Request),
    Dialog(crate::modules::secrets::vaultui::dialogs::Request),
    Extras(crate::modules::secrets::vaultui::extras::Request),
    /// Save the columns shown in the entries table (`[secrets] table_columns`).
    Columns(Vec<String>),
}

/// Where the vault stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// No data folder: no vault possible.
    Unavailable,
    #[default]
    NoVault,
    /// A vault file is there but cannot be read: the page says so (`Shown::unreadable`).
    Unreadable,
    Locked,
    Unlocked,
}

/// What runs in the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Unlocking,
}

/// A secret as the page lists it: never its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub user: Option<String>,
    pub used_in: Vec<String>,
    pub approval: Approval,
    /// The last change of the value (Unix seconds).
    pub changed: i64,
    /// The value is older than its limit (`tools::rotation`): days over the limit.
    pub overdue_days: Option<u32>,
}

/// One second factor of the vault, as the protection bar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactorChip {
    /// The lock's id (to remove it).
    pub id: Id,
    pub kind: FactorKind,
    /// The label the user gave the lock ("YubiKey, blue"; may be empty).
    pub label: String,
}

/// What the page shows of the vault's protection (only while it is unlocked).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub cipher: Option<Cipher>,
    /// The key derivation of the password locks.
    pub kdf: Option<KdfParams>,
    pub factors: Vec<FactorChip>,
    /// A recovery code exists.
    pub recovery: bool,
    /// No keyring holds the counter: the protection against an old copy is weaker (a warning).
    pub counter_missing: bool,
    /// The key could not be locked in memory, or core dumps could not be switched off: the key
    /// may reach swap or a dump (a warning).
    pub memory_weak: bool,
    /// How long one unlock takes on this device (measured for `kdf`; `None`: not measured yet).
    pub unlock: Option<Duration>,
    /// Minutes until the vault locks by itself.
    pub minutes_left: Option<u32>,
}

/// What a running job shows (the dialogs read it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobInfo {
    pub working: Option<crate::modules::secrets::app::Working>,
    pub progress: Option<Progress>,
    /// The outcome of the last job; `true`: an error.
    pub result: Option<(String, bool)>,
    /// The recovery code of a new vault or of "New recovery code": shown once.
    pub recovery_code: Option<Typed>,
}

/// What the application shows the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub phase: Phase,
    pub has_key: bool,
    pub rows: Vec<Row>,
    pub info: Info,
    pub job: JobInfo,
    /// How long one Argon2id run takes here with these parameters (`None`: the device cannot
    /// give the memory); measured once per run on a thread.
    pub calibrated: Vec<(KdfParams, Option<Duration>)>,
    /// A vault of 3.0 that can be taken over (while there is no vault of 3.1).
    pub legacy: Option<LegacyInfo>,
    /// The vault file that cannot be read (with [`Phase::Unreadable`]).
    pub unreadable: Option<UnreadableFile>,
    /// The copy of the old vault made by the import.
    pub import_backup: Option<String>,
    /// The folder of the backups and whether one is written every week.
    pub backup_dir: String,
    pub backup_weekly: bool,
    pub extras: crate::modules::secrets::vaultui::extras::ExtrasShown,
    /// A quick unlock is possible now: the mode and the minutes it stays possible.
    pub quick: Option<(QuickMode, u32)>,
    /// After how many seconds a copied value leaves the clipboard (`None`: it is not cleared).
    pub clip_secs: Option<u64>,
}

/// A vault file that is there but cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreadableFile {
    pub path: String,
    /// It is the vault file of 3.0 (a new vault can still be made next to it).
    pub legacy: bool,
}

/// The editor of one secret.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Editor {
    /// The name it had (`None`: a new secret).
    pub original: Option<String>,
    pub name: String,
    pub value: Typed,
    /// The value is shown in clear (not while presentation mode is on).
    pub show: bool,
    /// The value was generated for a rotation: the editor says where to put it.
    pub rotated: bool,
    pub user: Typed,
    pub note: Typed,
    /// "Where used", separated by commas.
    pub used_in: Typed,
    pub approval: Approval,
    pub error: Option<String>,
}

/// A value shown for a moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reveal {
    pub name: String,
    pub value: Typed,
    pub until: Instant,
}

/// The inline rename of a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rename {
    pub from: String,
    pub to: String,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
pub struct State {
    pub shown: Shown,
    /// The unlock form.
    pub password: Typed,
    pub key_file: String,
    pub recovery: Typed,
    pub options: bool,
    pub busy: Option<Busy>,
    /// The outcome of the last step; `true`: an error.
    pub result: Option<(String, bool)>,
    pub editor: Option<Editor>,
    /// The secret whose deletion waits for its confirmation.
    pub confirm: Option<String>,
    /// The row whose "…" menu is open.
    pub menu: Option<String>,
    pub rename: Option<Rename>,
    /// The secret whose reveal waits for its question.
    pub reveal_ask: Option<String>,
    pub revealed: Option<Reveal>,
    /// The "Sources" and "Scripts" sections.
    pub sources: crate::modules::secrets::sources::page::State,
    /// The entries table over the vault and the sources.
    pub table: crate::modules::secrets::vaultui::table::State,
    pub dialogs: crate::modules::secrets::vaultui::dialogs::State,
    pub extras: crate::modules::secrets::vaultui::extras::State,
}

/// "Where used" as typed (comma-separated) and as stored (one reference each).
fn references(typed: &str) -> Vec<String> {
    typed
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn approval_label(level: Approval) -> &'static str {
    match level {
        Approval::Free => tr("Free"),
        Approval::Confirm => tr("Ask"),
        Approval::ConfirmTouch => tr("Ask + touch"),
        Approval::Blocked => tr("Never"),
    }
}

impl State {
    /// What the application has now (after it opened the page, after every step, after a lock).
    pub fn show(&mut self, shown: Shown) {
        // A message of the step before does not stay when the vault changes its phase (an old
        // "created and unlocked" over the unlock form).
        if shown.phase != self.shown.phase {
            self.result = None;
        }
        if shown.phase != Phase::Unlocked {
            // Locked: nothing of the vault stays on the page.
            self.editor = None;
            self.confirm = None;
            self.menu = None;
            self.rename = None;
            self.reveal_ask = None;
            self.revealed = None;
            self.sources.locked();
            self.table.locked();
            self.dialogs.locked();
            self.extras.locked();
            if self.shown.phase == Phase::Unlocked {
                self.busy = None;
            }
        }
        let gone = |name: &Option<String>| {
            name.as_ref()
                .is_some_and(|name| !shown.rows.iter().any(|row| row.name == *name))
        };
        if gone(&self.confirm) {
            self.confirm = None;
        }
        if gone(&self.menu) {
            self.menu = None;
        }
        if gone(&self.reveal_ask) {
            self.reveal_ask = None;
        }
        if self
            .rename
            .as_ref()
            .is_some_and(|rename| !shown.rows.iter().any(|row| row.name == rename.from))
        {
            self.rename = None;
        }
        self.dialogs.sync(&shown);
        self.shown = shown;
        self.sync_table();
    }

    /// What the application has of the password managers now.
    pub fn show_sources(&mut self, shown: crate::modules::secrets::sources::page::Shown) {
        self.sources.show(shown);
        self.sync_table();
    }

    fn sync_table(&mut self) {
        if self.shown.phase == Phase::Unlocked {
            self.table.sync(&self.shown.rows, &self.sources.shown);
        } else {
            self.table.locked();
        }
    }

    /// Selects the vault secret `name` in the table (its detail shows the question, the menu,
    /// the value or the rename form).
    fn select_secret(&mut self, name: &str) {
        self.table
            .select(crate::modules::secrets::vaultui::table::Key::Vault(
                name.to_owned(),
            ));
    }

    fn field(&mut self, field: Field) -> Option<&mut Typed> {
        Some(match field {
            Field::Password => &mut self.password,
            Field::Recovery => &mut self.recovery,
            Field::Value => &mut self.editor.as_mut()?.value,
            Field::User => &mut self.editor.as_mut()?.user,
            Field::Note => &mut self.editor.as_mut()?.note,
            Field::UsedIn => &mut self.editor.as_mut()?.used_in,
            Field::Name | Field::KeyFile | Field::Rename => return None,
        })
    }

    /// Wipes the unlock form.
    fn clear_unlock(&mut self) {
        self.password.clear();
        self.recovery.clear();
        self.key_file.clear();
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Input(Field::Name, text) => {
                if let Some(editor) = &mut self.editor {
                    editor.name = text.as_str().to_owned();
                }
            }
            Msg::Input(Field::KeyFile, text) => self.key_file = text.as_str().to_owned(),
            Msg::Input(Field::Rename, text) => {
                if let Some(rename) = &mut self.rename {
                    rename.to = text.as_str().to_owned();
                    rename.error = None;
                }
            }
            Msg::Input(field, text) => {
                if let Some(slot) = self.field(field) {
                    *slot = text;
                }
            }
            Msg::Options(on) => {
                self.options = on;
                if !on {
                    self.recovery.clear();
                    self.key_file.clear();
                }
            }
            Msg::Unlock => {
                if self.busy.is_some()
                    || self.shown.phase != Phase::Locked
                    || (self.password.is_empty() && self.key_file.trim().is_empty())
                {
                    return None;
                }
                self.busy = Some(Busy::Unlocking);
                self.result = None;
                return Some(Request::Unlock);
            }
            Msg::UnlockRecovery => {
                if self.busy.is_some()
                    || self.shown.phase != Phase::Locked
                    || self.recovery.is_empty()
                {
                    return None;
                }
                self.busy = Some(Busy::Unlocking);
                self.result = None;
                return Some(Request::UnlockRecovery);
            }
            Msg::QuickUnlock => {
                if self.busy.is_some()
                    || self.shown.phase != Phase::Locked
                    || self.shown.quick.is_none()
                {
                    return None;
                }
                self.busy = Some(Busy::Unlocking);
                self.result = None;
                return Some(Request::QuickUnlock);
            }
            Msg::Lock => return (self.shown.phase == Phase::Unlocked).then_some(Request::Lock),
            Msg::New => {
                self.confirm = None;
                self.menu = None;
                self.editor = Some(Editor::default());
            }
            Msg::Edit(name) => {
                self.confirm = None;
                self.menu = None;
                return Some(Request::Edit(name));
            }
            Msg::Menu(name) => {
                self.select_secret(&name);
                self.confirm = None;
                self.reveal_ask = None;
                self.rename = None;
                self.menu = (self.menu.as_ref() != Some(&name)).then_some(name);
            }
            Msg::Rotate(name) => {
                self.menu = None;
                return Some(Request::Rotate(name));
            }
            Msg::StartRename(name) => {
                self.select_secret(&name);
                self.menu = None;
                self.rename = Some(Rename {
                    to: name.clone(),
                    from: name,
                    error: None,
                });
            }
            Msg::CancelRename => self.rename = None,
            Msg::Rename => {
                let rename = self.rename.as_mut()?;
                let to = rename.to.trim().to_owned();
                if let Err(err) = SecretName::new(&to) {
                    rename.error = Some(err.to_string());
                    return None;
                }
                if to == rename.from {
                    self.rename = None;
                    return None;
                }
                let taken = self
                    .shown
                    .rows
                    .iter()
                    .any(|row| row.name.eq_ignore_ascii_case(&to) && row.name != rename.from);
                if taken {
                    rename.error = Some(tr("A secret with this name exists already.").to_owned());
                    return None;
                }
                return Some(Request::Rename(rename.from.clone(), to));
            }
            Msg::ShowValue(on) => {
                if let Some(editor) = &mut self.editor {
                    editor.show = on;
                }
            }
            Msg::Approval(level) => {
                if let Some(editor) = &mut self.editor {
                    editor.approval = level;
                }
            }
            Msg::Save => {
                let editor = self.editor.as_mut()?;
                if let Err(err) = SecretName::new(editor.name.trim()) {
                    editor.error = Some(err.to_string());
                    return None;
                }
                if editor.value.is_empty() {
                    editor.error = Some(tr("The value is empty.").to_owned());
                    return None;
                }
                let renamed_onto = self.shown.rows.iter().any(|row| {
                    row.name.eq_ignore_ascii_case(editor.name.trim())
                        && editor.original.as_deref() != Some(row.name.as_str())
                });
                if renamed_onto {
                    editor.error = Some(tr("A secret with this name exists already.").to_owned());
                    return None;
                }
                editor.error = None;
                return Some(Request::Save);
            }
            Msg::CancelEdit => self.editor = None,
            Msg::AskDelete(name) => {
                self.select_secret(&name);
                self.menu = None;
                self.confirm = Some(name);
            }
            Msg::CancelDelete => self.confirm = None,
            Msg::Delete => return self.confirm.take().map(Request::Delete),
            Msg::Reveal(name) => {
                if self
                    .revealed
                    .as_ref()
                    .is_some_and(|shown| shown.name == name)
                {
                    self.revealed = None;
                    return None;
                }
                self.select_secret(&name);
                self.menu = None;
                let level = self
                    .shown
                    .rows
                    .iter()
                    .find(|row| row.name == name)?
                    .approval;
                if level == Approval::Free {
                    return Some(Request::Reveal(name, false));
                }
                self.reveal_ask = Some(name);
            }
            Msg::ConfirmReveal => {
                let name = self.reveal_ask.take()?;
                let touch = self
                    .shown
                    .rows
                    .iter()
                    .find(|row| row.name == name)
                    .is_some_and(|row| row.approval == Approval::ConfirmTouch);
                return Some(Request::Reveal(name, touch));
            }
            Msg::CancelReveal => self.reveal_ask = None,
            Msg::Copy(name) => {
                self.menu = None;
                return Some(Request::Copy(name));
            }
            Msg::Sources(msg) => return self.sources.update(msg).map(Request::Sources),
            Msg::Table(msg) => {
                let next = self.table.update(msg)?;
                return self.update(next);
            }
            Msg::Columns => return Some(Request::Columns(self.table.shown_ids())),
            Msg::Dialog(msg) => return self.dialogs.update(msg, &self.shown).map(Request::Dialog),
            Msg::Extras(msg) => {
                return match self.extras.update(msg, &self.shown)? {
                    crate::modules::secrets::vaultui::extras::Request::Open(name) => {
                        self.update(Msg::Edit(name))
                    }
                    crate::modules::secrets::vaultui::extras::Request::Fill(value) => {
                        if let Some(editor) = &mut self.editor {
                            editor.value = value;
                        }
                        None
                    }
                    other => Some(Request::Extras(other)),
                };
            }
        }
        None
    }

    /// For [`Request::Unlock`]: the password (the field is wiped) and the key file.
    pub fn take_unlock(&mut self) -> (Password, Option<std::path::PathBuf>) {
        let password = self.password.take_secret();
        let key_file = Some(self.key_file.trim().to_owned())
            .filter(|path| !path.is_empty())
            .map(std::path::PathBuf::from);
        self.clear_unlock();
        (password, key_file)
    }

    /// For [`Request::UnlockRecovery`]: the code as typed (wiped from the field).
    pub fn take_recovery(&mut self) -> Zeroizing<String> {
        let code = Zeroizing::new(self.recovery.as_str().to_owned());
        self.clear_unlock();
        code
    }

    /// For [`Request::Save`]: the name it had, its name and the entry. The editor stays open
    /// until [`State::saved`] (a failed save keeps what was typed).
    pub fn take_save(&self) -> Option<(Option<SecretName>, SecretName, NewEntry)> {
        let editor = self.editor.as_ref()?;
        let name = SecretName::new(editor.name.trim()).ok()?;
        let original = editor
            .original
            .as_deref()
            .and_then(|name| SecretName::new(name).ok());
        let user = Some(editor.user.as_str().trim())
            .filter(|user| !user.is_empty())
            .map(str::to_owned);
        let entry = NewEntry {
            value: SecretValue::new(editor.value.as_str().as_bytes()),
            user,
            note: editor.note.as_str().to_owned(),
            approval: editor.approval,
            used_in: references(editor.used_in.as_str()),
        };
        Some((original, name, entry))
    }

    /// The application opens the editor with a secret (its value too, wiped on close).
    pub fn edit(&mut self, name: &str, entry: &crate::modules::secrets::vault::Entry) {
        self.editor = Some(Editor {
            original: Some(name.to_owned()),
            name: name.to_owned(),
            value: Typed::new(entry.value().as_str().unwrap_or_default().to_owned()),
            show: false,
            rotated: false,
            user: Typed::new(entry.user().unwrap_or_default().to_owned()),
            note: Typed::new(entry.note().to_owned()),
            used_in: Typed::new(entry.used_in().join(", ")),
            approval: entry.approval(),
            error: None,
        });
    }

    /// The editor of `name` with a new value from the generator (shown, to be copied where the
    /// old one is used).
    pub fn rotate(&mut self, name: &str, entry: &crate::modules::secrets::vault::Entry) {
        self.edit(name, entry);
        if let Some(editor) = &mut self.editor {
            editor.value = crate::modules::secrets::vaultui::extras::quick_password();
            editor.rotated = true;
            editor.show = !crate::present_view::active();
        }
    }

    /// The application finished a step: its message (an error or not).
    pub fn finished(&mut self, text: String, error: bool) {
        self.busy = None;
        self.result = Some((text, error));
    }

    /// The editor's secret was stored: the editor closes (its buffers are wiped).
    pub fn saved(&mut self, text: String) {
        self.editor = None;
        self.finished(text, false);
    }

    /// The editor could not store its secret: it stays open with the reason.
    pub fn save_failed(&mut self, text: String) {
        match &mut self.editor {
            Some(editor) => editor.error = Some(text),
            None => self.finished(text, true),
        }
    }

    /// The rename ended: the form closes on success, shows the reason otherwise.
    pub fn renamed(&mut self, result: Result<String, String>) {
        match result {
            Ok(text) => {
                self.rename = None;
                self.finished(text, false);
            }
            Err(text) => match &mut self.rename {
                Some(rename) => rename.error = Some(text),
                None => self.finished(text, true),
            },
        }
    }

    /// Shows `value` of `name` until [`REVEAL`] from `now`.
    pub fn reveal(&mut self, name: &str, value: &SecretValue, now: Instant) {
        self.select_secret(name);
        self.reveal_ask = None;
        self.revealed = Some(Reveal {
            name: name.to_owned(),
            value: Typed::new(value.as_str().unwrap_or("…").to_owned()),
            until: now + REVEAL,
        });
    }

    /// Hides a revealed value whose time is up; whether something is still revealed.
    pub fn expire(&mut self, now: Instant) -> bool {
        if self
            .revealed
            .as_ref()
            .is_some_and(|shown| now >= shown.until)
        {
            self.revealed = None;
        }
        let table = self.table.expire(now);
        self.revealed.is_some() || table
    }

    /// Seconds until the revealed value goes (for the row).
    pub fn reveal_left(&self, now: Instant) -> Option<u64> {
        self.revealed
            .as_ref()
            .map(|shown| shown.until.saturating_duration_since(now).as_secs() + 1)
    }
}
