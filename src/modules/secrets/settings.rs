// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Secrets" page of the settings dialog (Patina Secrets, see `secrets/`): make the vault,
//! unlock and lock it, list, search, add, edit and delete its secrets, change its password.
//!
//! The vault is the application's (`secrets_app.rs`): the page shows what it is given
//! ([`State::show`]: names, users, "where used", approval levels; never a value) and hands its
//! work over ([`Request`]). What the user types for the vault (passwords, a PIN, a value) is
//! kept in [`Typed`] buffers that are wiped when they are replaced, cleared or dropped; the
//! application takes them out ([`State::take_create`] and the like) right when it needs them,
//! and the fields are empty afterwards, whether the step worked or not.
//!
//! Values are hidden. "Show" reveals one for [`REVEAL`] (never while presentation mode is on),
//! "Copy" puts it on the clipboard once (never into the clipboard history). Below the vault's
//! list come the read-only password managers ("Sources") and the level and log for scripts
//! ("Scripts"), see `secret_sources/page.rs`.

use std::time::{Duration, Instant};

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Length};
use zeroize::Zeroizing;

use crate::focus::{self, Spec};
use crate::i18n::{count_text, fill, tr};
use crate::modules::secrets::vault::{
    Approval, NewEntry, Password, SecretName, SecretValue, MIN_PASSWORD_CHARS,
};
use crate::modules::secrets::vault2::{Cipher, FactorKind, Id, KdfParams, LegacyInfo, Progress};
use crate::overlay;
use crate::present_view::text;
use crate::settings_pages::{
    button_of, confirm_row, error_hint, field_button, muted, note_hint, page, secret_row, section,
    segmented_of, setting, tick,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

/// How long "Show" reveals a value.
pub const REVEAL: Duration = Duration::from_secs(5);
/// Most rows listed (a search narrows a larger vault).
pub const MAX_ROWS: usize = 200;

/// Field ids (keyboard focus).
pub const PASSWORD_FIELD: &str = "secrets-password";
pub const REPEAT_FIELD: &str = "secrets-repeat";
pub const PIN_FIELD: &str = "secrets-pin";
pub const SEARCH_FIELD: &str = "secrets-search";
pub const NAME_FIELD: &str = "secrets-name";
pub const VALUE_FIELD: &str = "secrets-value";
pub const USER_FIELD: &str = "secrets-user";
pub const NOTE_FIELD: &str = "secrets-note";
pub const USED_FIELD: &str = "secrets-used";
pub const CURRENT_FIELD: &str = "secrets-current";
pub const NEW_FIELD: &str = "secrets-new";
pub const NEW_REPEAT_FIELD: &str = "secrets-new-repeat";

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
    Repeat,
    Pin,
    Search,
    Name,
    Value,
    User,
    Note,
    UsedIn,
    Current,
    New,
    NewRepeat,
}

/// What happens to the security key when the password changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyChange {
    #[default]
    Keep,
    Add,
    Remove,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Input(Field, Typed),
    WithKey(bool),
    Understood(bool),
    Create,
    Unlock,
    Lock,
    New,
    Edit(String),
    ShowValue(bool),
    Approval(Approval),
    Save,
    CancelEdit,
    AskDelete(String),
    CancelDelete,
    Delete,
    Reveal(String),
    Copy(String),
    OpenRekey,
    KeyChange(KeyChange),
    Rekey,
    CancelRekey,
    /// A message of the "Sources" or "Scripts" section (`secret_sources/page.rs`).
    Sources(crate::modules::secrets::sources::page::Msg),
    Dialog(crate::modules::secrets::vaultui::dialogs::Msg),
    Extras(crate::modules::secrets::vaultui::extras::Msg),
}

/// What the application has to do for the page. Passwords and values are not in here: the
/// application takes them from the page when it acts ([`State::take_create`] and the like).
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Create,
    Unlock,
    Lock,
    /// Open the editor with this secret.
    Edit(String),
    /// Store the editor's secret.
    Save,
    Delete(String),
    Reveal(String),
    Copy(String),
    /// Change the password (and the security key).
    Rekey,
    /// Something for the password managers or the script level.
    Sources(crate::modules::secrets::sources::page::Request),
    Dialog(crate::modules::secrets::vaultui::dialogs::Request),
    Extras(crate::modules::secrets::vaultui::extras::Request),
}

/// Where the vault stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// No data folder: no vault possible.
    Unavailable,
    #[default]
    NoVault,
    Locked,
    Unlocked,
}

/// What runs in the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Creating,
    Unlocking,
    Rekeying,
}

/// A secret as the page lists it: never its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub user: Option<String>,
    pub used_in: Vec<String>,
    pub approval: Approval,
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
    /// The copy of the old vault made by the import.
    pub import_backup: Option<String>,
    /// The folder of the backups and whether one is written every week.
    pub backup_dir: String,
    pub backup_weekly: bool,
    pub extras: crate::modules::secrets::vaultui::extras::ExtrasShown,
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
    pub user: Typed,
    pub note: Typed,
    /// "Where used", separated by commas.
    pub used_in: Typed,
    pub approval: Approval,
    pub error: Option<String>,
}

/// The form "Change password".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rekey {
    pub current: Typed,
    pub new: Typed,
    pub repeat: Typed,
    pub change: KeyChange,
    pub error: Option<String>,
}

/// A value shown for a moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reveal {
    pub name: String,
    pub value: Typed,
    pub until: Instant,
}

#[derive(Debug, Default)]
pub struct State {
    pub shown: Shown,
    pub search: String,
    /// The create and unlock forms.
    pub password: Typed,
    pub repeat: Typed,
    pub pin: Typed,
    pub with_key: bool,
    /// "I understand that a lost password cannot be recovered" is ticked.
    pub understood: bool,
    pub busy: Option<Busy>,
    /// The outcome of the last step; `true`: an error.
    pub result: Option<(String, bool)>,
    pub editor: Option<Editor>,
    pub confirm: Option<String>,
    pub rekey: Option<Rekey>,
    pub revealed: Option<Reveal>,
    /// The "Sources" and "Scripts" sections.
    pub sources: crate::modules::secrets::sources::page::State,
    pub dialogs: crate::modules::secrets::vaultui::dialogs::State,
    pub extras: crate::modules::secrets::vaultui::extras::State,
}

/// A rough strength of a new password, from its length and kinds of characters: a hint, not a
/// rule (only the minimum length is one).
pub fn strength(password: &str) -> Option<&'static str> {
    if password.is_empty() {
        return None;
    }
    let chars = password.chars().count();
    if chars < MIN_PASSWORD_CHARS {
        return Some(tr("Too short: at least 8 characters."));
    }
    let mut pool = 0u32;
    if password.chars().any(|c| c.is_lowercase()) {
        pool += 26;
    }
    if password.chars().any(|c| c.is_uppercase()) {
        pool += 26;
    }
    if password.chars().any(|c| c.is_ascii_digit()) {
        pool += 10;
    }
    if password.chars().any(|c| !c.is_alphanumeric()) {
        pool += 33;
    }
    // Counted in place (no copy of the password is made), over its first 256 characters.
    let distinct = password
        .char_indices()
        .take(256)
        .filter(|(at, c)| !password[..*at].contains(*c))
        .count();
    // Repeated characters ("aaaaaaaa1") count once per kind they add.
    let length = chars.min(distinct * 2) as f64;
    let bits = length * f64::from(pool.max(2)).log2();
    Some(if bits < 50.0 {
        tr("Weak: a longer password or a passphrase of several words is better.")
    } else if bits < 80.0 {
        tr("Fair: a few more characters make it strong.")
    } else {
        tr("Strong.")
    })
}

/// The approval levels with their labels.
fn approvals() -> Vec<(Approval, String)> {
    Approval::ALL
        .iter()
        .map(|level| (*level, approval_label(*level).to_owned()))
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

/// "Where used" as typed (comma-separated) and as stored (one reference each).
fn references(typed: &str) -> Vec<String> {
    typed
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

impl State {
    /// What the application has now (after it opened the page, after every step, after a lock).
    pub fn show(&mut self, shown: Shown) {
        if shown.phase != Phase::Unlocked {
            // Locked: nothing of the vault stays on the page.
            self.editor = None;
            self.confirm = None;
            self.rekey = None;
            self.revealed = None;
            self.search.clear();
            self.sources.locked();
            self.dialogs.locked();
            self.extras.locked();
            if self.shown.phase == Phase::Unlocked {
                self.busy = None;
            }
        }
        if let Some(name) = &self.confirm {
            if !shown.rows.iter().any(|row| row.name == *name) {
                self.confirm = None;
            }
        }
        self.dialogs.sync(&shown);
        self.shown = shown;
    }

    /// The rows the search lets through (at most [`MAX_ROWS`]) and how many there are.
    pub fn rows(&self) -> (Vec<&Row>, usize) {
        let query = self.search.trim().to_lowercase();
        let matches = |row: &&Row| {
            query.is_empty()
                || row.name.to_lowercase().contains(&query)
                || row
                    .user
                    .as_ref()
                    .is_some_and(|user| user.to_lowercase().contains(&query))
                || row
                    .used_in
                    .iter()
                    .any(|place| place.to_lowercase().contains(&query))
        };
        let all: Vec<&Row> = self.shown.rows.iter().filter(matches).collect();
        let count = all.len();
        (all.into_iter().take(MAX_ROWS).collect(), count)
    }

    fn field(&mut self, field: Field) -> Option<&mut Typed> {
        Some(match field {
            Field::Password => &mut self.password,
            Field::Repeat => &mut self.repeat,
            Field::Pin => &mut self.pin,
            Field::Value => &mut self.editor.as_mut()?.value,
            Field::User => &mut self.editor.as_mut()?.user,
            Field::Note => &mut self.editor.as_mut()?.note,
            Field::UsedIn => &mut self.editor.as_mut()?.used_in,
            Field::Current => &mut self.rekey.as_mut()?.current,
            Field::New => &mut self.rekey.as_mut()?.new,
            Field::NewRepeat => &mut self.rekey.as_mut()?.repeat,
            Field::Search | Field::Name => return None,
        })
    }

    /// Wipes the create and unlock fields.
    fn clear_passwords(&mut self) {
        self.password.clear();
        self.repeat.clear();
        self.pin.clear();
    }

    /// Why the create form cannot go yet.
    pub fn create_problem(&self) -> Option<&'static str> {
        if self.password.as_str().chars().count() < MIN_PASSWORD_CHARS {
            Some(tr("The vault password needs at least 8 characters."))
        } else if self.password != self.repeat {
            Some(tr("The two passwords differ."))
        } else if !self.understood {
            Some(tr(
                "Tick that you know a lost password cannot be recovered.",
            ))
        } else {
            None
        }
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Input(Field::Search, text) => self.search = text.as_str().to_owned(),
            Msg::Input(Field::Name, text) => {
                if let Some(editor) = &mut self.editor {
                    editor.name = text.as_str().to_owned();
                }
            }
            Msg::Input(field, text) => {
                if let Some(slot) = self.field(field) {
                    *slot = text;
                }
            }
            Msg::WithKey(on) => self.with_key = on,
            Msg::Understood(on) => self.understood = on,
            Msg::Create => {
                if self.busy.is_some() || self.shown.phase != Phase::NoVault {
                    return None;
                }
                if let Some(problem) = self.create_problem() {
                    self.result = Some((problem.to_owned(), true));
                    return None;
                }
                self.busy = Some(Busy::Creating);
                self.result = None;
                return Some(Request::Create);
            }
            Msg::Unlock => {
                if self.busy.is_some()
                    || self.shown.phase != Phase::Locked
                    || self.password.is_empty()
                {
                    return None;
                }
                self.busy = Some(Busy::Unlocking);
                self.result = None;
                return Some(Request::Unlock);
            }
            Msg::Lock => return (self.shown.phase == Phase::Unlocked).then_some(Request::Lock),
            Msg::New => {
                self.confirm = None;
                self.editor = Some(Editor::default());
            }
            Msg::Edit(name) => {
                self.confirm = None;
                return Some(Request::Edit(name));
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
            Msg::AskDelete(name) => self.confirm = Some(name),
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
                return Some(Request::Reveal(name));
            }
            Msg::Copy(name) => return Some(Request::Copy(name)),
            Msg::OpenRekey => {
                self.editor = None;
                self.rekey = Some(Rekey::default());
            }
            Msg::KeyChange(change) => {
                if let Some(rekey) = &mut self.rekey {
                    rekey.change = change;
                }
            }
            Msg::Rekey => {
                if self.busy.is_some() {
                    return None;
                }
                let rekey = self.rekey.as_mut()?;
                let problem = if rekey.current.is_empty() {
                    Some(tr("Type the current password."))
                } else if rekey.new.as_str().chars().count() < MIN_PASSWORD_CHARS {
                    Some(tr("The vault password needs at least 8 characters."))
                } else if rekey.new != rekey.repeat {
                    Some(tr("The two passwords differ."))
                } else {
                    None
                };
                if let Some(problem) = problem {
                    rekey.error = Some(problem.to_owned());
                    return None;
                }
                rekey.error = None;
                self.busy = Some(Busy::Rekeying);
                return Some(Request::Rekey);
            }
            Msg::CancelRekey => self.rekey = None,
            Msg::Sources(msg) => return self.sources.update(msg).map(Request::Sources),
            Msg::Dialog(msg) => return self.dialogs.update(msg, &self.shown).map(Request::Dialog),
            Msg::Extras(msg) => {
                use crate::modules::secrets::vaultui::extras::Request as Extra;
                match self.extras.update(msg, &self.shown)? {
                    Extra::Open(name) => return self.update(Msg::Edit(name)),
                    Extra::Fill(value) => {
                        if let Some(editor) = &mut self.editor {
                            editor.value = value;
                        }
                    }
                    other => return Some(Request::Extras(other)),
                }
            }
        }
        None
    }

    /// For [`Request::Create`]: the password, whether a security key is to be set up, and its
    /// PIN. The fields are wiped.
    pub fn take_create(&mut self) -> (Password, bool, Option<Password>) {
        let password = self.password.take_secret();
        let pin = (!self.pin.is_empty()).then(|| self.pin.take_secret());
        let with_key = self.with_key;
        self.clear_passwords();
        (password, with_key, pin)
    }

    /// For [`Request::Unlock`]: the password (the field is wiped).
    pub fn take_unlock(&mut self) -> Password {
        let password = self.password.take_secret();
        self.clear_passwords();
        password
    }

    /// For [`Request::Rekey`]: the current and the new password and what happens to the
    /// security key (the fields are wiped; the form stays open until the result).
    pub fn take_rekey(&mut self) -> Option<(Password, Password, KeyChange, Option<Password>)> {
        let rekey = self.rekey.as_mut()?;
        let current = rekey.current.take_secret();
        let new = rekey.new.take_secret();
        rekey.repeat.clear();
        let change = rekey.change;
        let pin = (!self.pin.is_empty()).then(|| self.pin.take_secret());
        self.pin.clear();
        Some((current, new, change, pin))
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
        self.rekey = None;
        self.editor = Some(Editor {
            original: Some(name.to_owned()),
            name: name.to_owned(),
            value: Typed::new(entry.value().as_str().unwrap_or_default().to_owned()),
            show: false,
            user: Typed::new(entry.user().unwrap_or_default().to_owned()),
            note: Typed::new(entry.note().to_owned()),
            used_in: Typed::new(entry.used_in().join(", ")),
            approval: entry.approval(),
            error: None,
        });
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

    /// A step of the "Change password" form ended: closed on success, the reason otherwise.
    pub fn rekeyed(&mut self, result: Result<String, String>) {
        self.busy = None;
        match result {
            Ok(text) => {
                self.rekey = None;
                self.result = Some((text, false));
            }
            Err(text) => match &mut self.rekey {
                Some(rekey) => rekey.error = Some(text),
                None => self.result = Some((text, true)),
            },
        }
    }

    /// Shows `value` of `name` until [`REVEAL`] from `now`.
    pub fn reveal(&mut self, name: &str, value: &SecretValue, now: Instant) {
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
        self.revealed.is_some()
    }
}

fn input(field: Field) -> impl Fn(String) -> Message {
    move |text| Message::Secrets(Msg::Input(field, Typed::new(text)))
}

fn send(msg: Msg) -> Option<Message> {
    Some(Message::Secrets(msg))
}

/// A field whose value always shows as dots (passwords, a PIN, a hidden value).
fn hidden_field<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    hidden: bool,
    field: Field,
    submit: Option<Msg>,
) -> Element<'a, Message> {
    let mut input = crate::present_view::secret_input(placeholder, value, hidden)
        .id(id)
        .on_input(input(field))
        .size(dim::font_ui())
        .padding([dim::space_m(), dim::space_l()])
        .width(Length::Fixed(dim::scaled(280.0)))
        .style(overlay::input_style(dim::radius_button_large()));
    if let Some(submit) = submit {
        input = input.on_submit(Message::Secrets(submit));
    }
    focus::control(input, Spec::text(id.into()), dim::radius_button_large())
}

/// A plain field (names, users, notes: masked by presentation mode as every input).
fn plain_field<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    let input = crate::present_view::text_input(placeholder, value)
        .id(id)
        .on_input(on_input)
        .size(dim::font_ui())
        .padding([dim::space_m(), dim::space_l()])
        .width(Length::Fixed(dim::scaled(280.0)))
        .style(overlay::input_style(dim::radius_button_large()));
    focus::control(input, Spec::text(id.into()), dim::radius_button_large())
}

/// A labelled line inside a form that is no option of the search (it shows only in one state
/// of the vault).
fn form_line<'a>(label: &str, control: Element<'a, Message>) -> Element<'a, Message> {
    row![
        container(text(label.to_owned()).size(dim::font_ui())).width(Length::Fill),
        control
    ]
    .spacing(dim::space_xl())
    .align_y(Alignment::Center)
    .padding([dim::space_s(), 0.0])
    .into()
}

fn result_line<'a>(state: &State) -> Option<Element<'a, Message>> {
    state.result.as_ref().map(|(text, error)| {
        if *error {
            error_hint(text.clone())
        } else {
            muted(text.clone())
        }
    })
}

pub fn view(state: &State) -> Element<'_, Message> {
    let intro = muted(
        tr("Patina Secrets keeps passwords and tokens in one encrypted vault on this computer. Scripts get them with “patina secret”, the password filler offers them at password prompts, and presentation mode masks their values on the screen.")
            .to_owned(),
    );
    let mut sections = vec![section(None, vec![intro])];
    match state.shown.phase {
        Phase::Unavailable => sections.push(section(
            None,
            vec![error_hint(
                tr("Patina has no data folder here, so there can be no vault.").to_owned(),
            )],
        )),
        Phase::NoVault => sections.push(create_section(state)),
        Phase::Locked => {
            sections.push(unlock_section(state));
            sections.push(crate::modules::secrets::sources::page::scripts_section(
                &state.sources,
            ));
        }
        Phase::Unlocked => {
            sections.extend(unlocked_sections(state));
            sections.push(crate::modules::secrets::sources::page::sources_section(
                &state.sources,
            ));
            sections.push(crate::modules::secrets::sources::page::scripts_section(
                &state.sources,
            ));
        }
    }
    page(sections)
}

fn create_section(state: &State) -> Element<'_, Message> {
    let busy = state.busy == Some(Busy::Creating);
    let mut rows = vec![
        setting(
            tr("Vault password").to_owned(),
            Some(
                strength(state.password.as_str())
                    .unwrap_or(tr("At least 8 characters; a passphrase of several words is best."))
                    .to_owned(),
            ),
            hidden_field(
                PASSWORD_FIELD,
                "",
                state.password.as_str(),
                true,
                Field::Password,
                None,
            ),
        ),
        setting(
            tr("Repeat the password").to_owned(),
            None,
            hidden_field(
                REPEAT_FIELD,
                "",
                state.repeat.as_str(),
                true,
                Field::Repeat,
                Some(Msg::Create),
            ),
        ),
        setting(
            tr("Security key").to_owned(),
            Some(
                tr("A YubiKey or another FIDO2 key as second factor: the vault opens only with the password and a touch of this key (needs the package fido2-tools).")
                    .to_owned(),
            ),
            tick(tr("Use a security key"), state.with_key, |on| {
                Message::Secrets(Msg::WithKey(on))
            }),
        ),
    ];
    if state.with_key {
        rows.push(form_line(
            tr("PIN of the security key (if it has one)"),
            hidden_field(PIN_FIELD, "", state.pin.as_str(), true, Field::Pin, None),
        ));
    }
    rows.push(note_hint(
        tr("There is no way back: if you lose the password (or the security key), the vault and everything in it is lost. Nobody can open it, Patina neither. Keep the password somewhere safe.")
            .to_owned(),
    ));
    rows.push(tick(
        tr("I understand that a lost password or key cannot be recovered"),
        state.understood,
        |on| Message::Secrets(Msg::Understood(on)),
    ));
    let label = if busy {
        tr("Creating…")
    } else {
        tr("Create vault")
    };
    let ready = !busy && state.create_problem().is_none();
    rows.push(field_button(
        label,
        ButtonKind::Primary,
        ready.then_some(Message::Secrets(Msg::Create)),
    ));
    if busy && state.with_key {
        rows.push(muted(
            tr("Touch the security key when it blinks.").to_owned(),
        ));
    }
    rows.extend(result_line(state));
    section(Some(tr("Create a vault")), rows)
}

fn unlock_section(state: &State) -> Element<'_, Message> {
    let busy = state.busy == Some(Busy::Unlocking);
    let label = if busy {
        tr("Unlocking…")
    } else {
        tr("Unlock")
    };
    let mut rows = vec![
        muted(tr("The vault is locked. Its password opens it; with a security key, touch the key when it blinks.").to_owned()),
        secret_row(
            PASSWORD_FIELD,
            tr("Vault password"),
            state.password.as_str(),
            true,
            input(Field::Password),
            (!busy).then_some(Message::Secrets(Msg::Unlock)),
            field_button(
                label,
                ButtonKind::Primary,
                (!busy && !state.password.is_empty()).then_some(Message::Secrets(Msg::Unlock)),
            ),
        ),
    ];
    rows.extend(result_line(state));
    section(Some(tr("Unlock")), rows)
}

fn unlocked_sections(state: &State) -> Vec<Element<'_, Message>> {
    let count = count_text(state.shown.rows.len(), "1 secret", "{count} secrets");
    let status = if state.shown.has_key {
        fill(
            tr("Unlocked · {count} · with security key"),
            &[("count", &count)],
        )
    } else {
        fill(tr("Unlocked · {count}"), &[("count", &count)])
    };
    let mut head = vec![row![
        container(text(status).size(dim::font_ui())).width(Length::Fill),
        button_of(tr("New secret"), ButtonKind::Primary, send(Msg::New)),
        button_of(
            tr("Change password"),
            ButtonKind::Secondary,
            send(Msg::OpenRekey)
        ),
        button_of(tr("Lock"), ButtonKind::Secondary, send(Msg::Lock)),
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center)
    .into()];
    head.extend(result_line(state));
    let mut sections = vec![section(Some(tr("Vault")), head)];
    if let Some(rekey) = &state.rekey {
        sections.push(rekey_section(state, rekey));
    }
    if let Some(editor) = &state.editor {
        sections.push(editor_section(editor));
    }
    sections.push(list_section(state));
    sections
}

fn rekey_section<'a>(state: &'a State, rekey: &'a Rekey) -> Element<'a, Message> {
    let busy = state.busy == Some(Busy::Rekeying);
    let mut rows = vec![
        form_line(
            tr("Current password"),
            hidden_field(
                CURRENT_FIELD,
                "",
                rekey.current.as_str(),
                true,
                Field::Current,
                None,
            ),
        ),
        form_line(
            tr("New password"),
            hidden_field(NEW_FIELD, "", rekey.new.as_str(), true, Field::New, None),
        ),
        form_line(
            tr("Repeat the new password"),
            hidden_field(
                NEW_REPEAT_FIELD,
                "",
                rekey.repeat.as_str(),
                true,
                Field::NewRepeat,
                Some(Msg::Rekey),
            ),
        ),
    ];
    if let Some(hint) = strength(rekey.new.as_str()) {
        rows.push(muted(hint.to_owned()));
    }
    let choices = if state.shown.has_key {
        vec![
            (KeyChange::Keep, tr("Keep the security key").to_owned()),
            (KeyChange::Add, tr("Another security key").to_owned()),
            (KeyChange::Remove, tr("No security key").to_owned()),
        ]
    } else {
        vec![
            (KeyChange::Keep, tr("No security key").to_owned()),
            (KeyChange::Add, tr("Add a security key").to_owned()),
        ]
    };
    rows.push(form_line(
        tr("Security key"),
        segmented_of(choices, rekey.change, |change| {
            Message::Secrets(Msg::KeyChange(change))
        }),
    ));
    if rekey.change == KeyChange::Add {
        rows.push(form_line(
            tr("PIN of the security key (if it has one)"),
            hidden_field(PIN_FIELD, "", state.pin.as_str(), true, Field::Pin, None),
        ));
    }
    if busy {
        rows.push(muted(
            tr("Changing the password… With a security key, touch it when it blinks.").to_owned(),
        ));
    }
    if let Some(error) = &rekey.error {
        rows.push(error_hint(error.clone()));
    }
    rows.push(
        row![
            button_of(
                tr("Change password"),
                ButtonKind::Primary,
                (!busy).then_some(Message::Secrets(Msg::Rekey)),
            ),
            button_of(tr("Cancel"), ButtonKind::Secondary, send(Msg::CancelRekey)),
        ]
        .spacing(dim::space_m())
        .into(),
    );
    section(Some(tr("Change password")), rows)
}

fn editor_section(editor: &Editor) -> Element<'_, Message> {
    let presenting = crate::present_view::active();
    let title = if editor.original.is_some() {
        tr("Edit secret")
    } else {
        tr("New secret")
    };
    let show = editor.show && !presenting;
    let mut rows = vec![
        form_line(
            tr("Name"),
            plain_field(NAME_FIELD, "db-backup", &editor.name, input(Field::Name)),
        ),
        form_line(
            tr("Value"),
            row![
                hidden_field(
                    VALUE_FIELD,
                    "",
                    editor.value.as_str(),
                    !show,
                    Field::Value,
                    None
                ),
                button_of(
                    if show { tr("Hide") } else { tr("Show") },
                    ButtonKind::Secondary,
                    (!presenting).then_some(Message::Secrets(Msg::ShowValue(!editor.show))),
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .into(),
        ),
        form_line(
            tr("User (optional)"),
            plain_field(USER_FIELD, "", editor.user.as_str(), input(Field::User)),
        ),
        form_line(
            tr("Where used (optional)"),
            plain_field(
                USED_FIELD,
                "admin@db.example.com, backup job",
                editor.used_in.as_str(),
                input(Field::UsedIn),
            ),
        ),
        muted(
            tr("Hosts as user@host (separated by commas): the password filler offers the secret at their password prompts.")
                .to_owned(),
        ),
        form_line(
            tr("Note (optional)"),
            plain_field(NOTE_FIELD, "", editor.note.as_str(), input(Field::Note)),
        ),
        form_line(
            tr("Scripts"),
            segmented_of(approvals(), editor.approval, |level| {
                Message::Secrets(Msg::Approval(level))
            }),
        ),
        muted(
            tr("How a script gets this secret: freely, after you agree, after you agree and touch the security key, or never.")
                .to_owned(),
        ),
    ];
    if let Some(error) = &editor.error {
        rows.push(error_hint(error.clone()));
    }
    rows.push(
        row![
            button_of(tr("Save"), ButtonKind::Primary, send(Msg::Save)),
            button_of(tr("Cancel"), ButtonKind::Secondary, send(Msg::CancelEdit)),
        ]
        .spacing(dim::space_m())
        .into(),
    );
    section(Some(title), rows)
}

/// "user · where used · level" of a row.
fn row_details(row: &Row) -> String {
    let mut parts = Vec::new();
    if let Some(user) = &row.user {
        parts.push(user.clone());
    }
    if !row.used_in.is_empty() {
        parts.push(fill(
            tr("used in {places}"),
            &[("places", &row.used_in.join(", "))],
        ));
    }
    parts.push(fill(
        tr("scripts: {level}"),
        &[("level", approval_label(row.approval))],
    ));
    parts.join(" · ")
}

fn list_section(state: &State) -> Element<'_, Message> {
    let presenting = crate::present_view::active();
    let (rows, count) = state.rows();
    let mut list: Vec<Element<'_, Message>> = vec![plain_field(
        SEARCH_FIELD,
        tr("Search names, users, places"),
        &state.search,
        input(Field::Search),
    )];
    if state.shown.rows.is_empty() {
        list.push(muted(
            tr("No secrets yet. “New secret” adds one.").to_owned(),
        ));
    } else if count == 0 {
        list.push(muted(tr("No secret matches the search.").to_owned()));
    }
    for item in rows {
        if state.confirm.as_deref() == Some(item.name.as_str()) {
            list.push(confirm_row(
                &fill(
                    tr("Delete the secret “{name}”? It cannot be brought back."),
                    &[("name", &item.name)],
                ),
                Message::Secrets(Msg::CancelDelete),
                tr("Delete"),
                Message::Secrets(Msg::Delete),
            ));
            continue;
        }
        let revealed = state
            .revealed
            .as_ref()
            .filter(|shown| shown.name == item.name);
        let mut texts = column![
            text(item.name.clone()).size(dim::font_ui()),
            overlay::hint(row_details(item)),
        ]
        .spacing(dim::space_xxs());
        if let Some(shown) = revealed {
            texts = texts.push(
                text(shown.value.as_str().to_owned())
                    .size(dim::font_ui())
                    .font(crate::fonts::TERMINAL_FONT),
            );
        }
        let show_label = if revealed.is_some() {
            tr("Hide")
        } else {
            tr("Show")
        };
        list.push(
            row![
                container(texts).width(Length::Fill),
                button_of(
                    show_label,
                    ButtonKind::Secondary,
                    (!presenting).then_some(Message::Secrets(Msg::Reveal(item.name.clone()))),
                ),
                button_of(
                    tr("Copy"),
                    ButtonKind::Secondary,
                    send(Msg::Copy(item.name.clone()))
                ),
                button_of(
                    tr("Edit"),
                    ButtonKind::Secondary,
                    send(Msg::Edit(item.name.clone()))
                ),
                button_of(
                    tr("Delete"),
                    ButtonKind::Secondary,
                    send(Msg::AskDelete(item.name.clone())),
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .padding([dim::scaled(8.0), 0.0])
            .into(),
        );
    }
    if count > MAX_ROWS {
        list.push(muted(fill(
            tr("{count} more: narrow the search."),
            &[("count", &(count - MAX_ROWS).to_string())],
        )));
    }
    if presenting {
        list.push(muted(
            tr("Presentation mode is on: values stay hidden.").to_owned(),
        ));
    }
    section(Some(tr("Secrets")), list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Typed {
        Typed::new(text.to_owned())
    }

    fn row(name: &str, user: Option<&str>, used: &[&str]) -> Row {
        Row {
            name: name.into(),
            user: user.map(str::to_owned),
            used_in: used.iter().map(|s| (*s).to_owned()).collect(),
            approval: Approval::Confirm,
            overdue_days: None,
        }
    }

    #[test]
    fn creating_needs_a_long_repeated_password_and_the_tick_and_wipes_the_fields() {
        let mut state = State::default();
        assert_eq!(state.shown.phase, Phase::NoVault);
        state.update(Msg::Input(Field::Password, typed("short")));
        assert_eq!(state.update(Msg::Create), None);
        assert!(state.result.as_ref().is_some_and(|(_, error)| *error));
        state.update(Msg::Input(Field::Password, typed("correct horse battery")));
        state.update(Msg::Input(Field::Repeat, typed("correct horse batterY")));
        assert_eq!(state.update(Msg::Create), None);
        assert_eq!(state.create_problem(), Some("The two passwords differ."));
        state.update(Msg::Input(Field::Repeat, typed("correct horse battery")));
        assert_eq!(state.update(Msg::Create), None, "the tick is missing");
        state.update(Msg::Understood(true));
        state.update(Msg::WithKey(true));
        state.update(Msg::Input(Field::Pin, typed("1234")));
        let _ = view(&state);
        assert_eq!(state.update(Msg::Create), Some(Request::Create));
        assert_eq!(state.busy, Some(Busy::Creating));
        // Busy: not twice.
        assert_eq!(state.update(Msg::Create), None);
        let (password, with_key, pin) = state.take_create();
        assert_eq!(password.as_bytes(), b"correct horse battery");
        assert!(with_key);
        assert_eq!(pin.unwrap().as_bytes(), b"1234");
        assert!(state.password.is_empty() && state.repeat.is_empty() && state.pin.is_empty());
        let _ = view(&state);
    }

    #[test]
    fn unlocking_takes_the_password_once_and_a_lock_clears_the_page() {
        let mut state = State::default();
        state.show(Shown {
            phase: Phase::Locked,
            ..Shown::default()
        });
        assert_eq!(state.update(Msg::Unlock), None, "no password typed");
        state.update(Msg::Input(Field::Password, typed("wrong one!")));
        assert_eq!(state.update(Msg::Unlock), Some(Request::Unlock));
        assert_eq!(state.take_unlock().as_bytes(), b"wrong one!");
        assert!(state.password.is_empty());
        state.finished("The vault did not open.".into(), true);
        assert_eq!(state.busy, None);
        let _ = view(&state);
        // Unlocked, with a value shown and an editor open; then locked again.
        state.show(Shown {
            phase: Phase::Unlocked,
            has_key: false,
            rows: vec![row("db", Some("admin"), &["admin@db.example.com"])],
            ..Shown::default()
        });
        state.reveal("db", &SecretValue::new(b"Fig-Jam-42"), Instant::now());
        state.update(Msg::New);
        state.update(Msg::Input(Field::Value, typed("typed value")));
        state.update(Msg::Input(Field::Search, typed("db")));
        let _ = view(&state);
        state.show(Shown {
            phase: Phase::Locked,
            ..Shown::default()
        });
        assert!(state.revealed.is_none() && state.editor.is_none() && state.search.is_empty());
    }

    #[test]
    fn editing_saving_deleting_and_the_search() {
        let mut state = State::default();
        state.show(Shown {
            phase: Phase::Unlocked,
            has_key: true,
            rows: vec![
                row("db", Some("admin"), &["admin@db.example.com"]),
                row("api-token", None, &["ci job"]),
                row("mail", Some("ops"), &[]),
            ],
            ..Shown::default()
        });
        state.update(Msg::Input(Field::Search, typed("EXAMPLE")));
        assert_eq!(state.rows().1, 1);
        state.update(Msg::Input(Field::Search, typed("ops")));
        assert_eq!(state.rows().0[0].name, "mail");
        state.update(Msg::Input(Field::Search, typed("nothing")));
        assert_eq!(state.rows().1, 0);
        let _ = view(&state);
        state.update(Msg::Input(Field::Search, typed("")));
        // A new secret: a name, a value, no name taken.
        state.update(Msg::New);
        assert_eq!(state.update(Msg::Save), None);
        assert!(state.editor.as_ref().unwrap().error.is_some());
        state.update(Msg::Input(Field::Name, typed("DB")));
        state.update(Msg::Input(Field::Value, typed("Kumquat-7")));
        assert_eq!(state.update(Msg::Save), None, "DB is taken in another case");
        state.update(Msg::Input(Field::Name, typed("db2")));
        state.update(Msg::Input(Field::User, typed(" root ")));
        state.update(Msg::Input(
            Field::UsedIn,
            typed("root@db2.example.com, , backup"),
        ));
        state.update(Msg::Approval(Approval::Blocked));
        let _ = view(&state);
        assert_eq!(state.update(Msg::Save), Some(Request::Save));
        let (original, name, entry) = state.take_save().unwrap();
        assert_eq!(original, None);
        assert_eq!(name.as_str(), "db2");
        assert_eq!(entry.value.as_bytes(), b"Kumquat-7");
        assert_eq!(entry.user.as_deref(), Some("root"));
        assert_eq!(entry.used_in, ["root@db2.example.com", "backup"]);
        assert_eq!(entry.approval, Approval::Blocked);
        // A failed save keeps the editor; a good one closes it.
        state.save_failed("disk full".into());
        assert!(state.editor.is_some());
        state.saved("Saved.".into());
        assert!(state.editor.is_none());
        // Delete asks first.
        assert_eq!(state.update(Msg::AskDelete("mail".into())), None);
        let _ = view(&state);
        assert_eq!(state.update(Msg::CancelDelete), None);
        assert_eq!(state.update(Msg::Delete), None);
        state.update(Msg::AskDelete("mail".into()));
        assert_eq!(
            state.update(Msg::Delete),
            Some(Request::Delete("mail".into()))
        );
        // Edit asks the application for the entry; reveal and copy too.
        assert_eq!(
            state.update(Msg::Edit("db".into())),
            Some(Request::Edit("db".into()))
        );
        assert_eq!(
            state.update(Msg::Reveal("db".into())),
            Some(Request::Reveal("db".into()))
        );
        assert_eq!(
            state.update(Msg::Copy("db".into())),
            Some(Request::Copy("db".into()))
        );
    }

    #[test]
    fn a_revealed_value_goes_after_a_few_seconds() {
        let mut state = State::default();
        let now = Instant::now();
        state.reveal("db", &SecretValue::new(b"Fig-Jam-42"), now);
        assert!(state.expire(now + Duration::from_secs(1)));
        assert!(!state.expire(now + REVEAL));
        assert!(state.revealed.is_none());
        // "Show" again on a shown one hides it.
        state.reveal("db", &SecretValue::new(b"Fig-Jam-42"), now);
        assert_eq!(state.update(Msg::Reveal("db".into())), None);
        assert!(state.revealed.is_none());
    }

    #[test]
    fn changing_the_password_checks_the_form_and_wipes_it() {
        let mut state = State::default();
        state.show(Shown {
            phase: Phase::Unlocked,
            ..Shown::default()
        });
        state.update(Msg::OpenRekey);
        assert_eq!(state.update(Msg::Rekey), None);
        state.update(Msg::Input(Field::Current, typed("old password")));
        state.update(Msg::Input(Field::New, typed("new password 1")));
        state.update(Msg::Input(Field::NewRepeat, typed("new password 2")));
        assert_eq!(state.update(Msg::Rekey), None);
        state.update(Msg::Input(Field::NewRepeat, typed("new password 1")));
        state.update(Msg::KeyChange(KeyChange::Add));
        let _ = view(&state);
        assert_eq!(state.update(Msg::Rekey), Some(Request::Rekey));
        let (current, new, change, pin) = state.take_rekey().unwrap();
        assert_eq!(current.as_bytes(), b"old password");
        assert_eq!(new.as_bytes(), b"new password 1");
        assert_eq!(change, KeyChange::Add);
        assert!(pin.is_none());
        let rekey = state.rekey.as_ref().unwrap();
        assert!(rekey.current.is_empty() && rekey.new.is_empty() && rekey.repeat.is_empty());
        state.rekeyed(Err("wrong".into()));
        assert!(state.rekey.is_some() && state.busy.is_none());
        state.rekeyed(Ok("Changed.".into()));
        assert!(state.rekey.is_none());
    }

    #[test]
    fn typed_text_is_never_printed_and_messages_hide_it() {
        let msg = Msg::Input(Field::Password, typed("hunter2-secret"));
        assert!(!format!("{msg:?}").contains("hunter2"));
        let mut state = State::default();
        state.update(msg);
        assert!(!format!("{state:?}").contains("hunter2"));
    }

    #[test]
    fn the_strength_hint_grows_with_length_and_kinds() {
        assert_eq!(strength(""), None);
        assert_eq!(strength("abc"), Some("Too short: at least 8 characters."));
        assert!(strength("aaaaaaaa").unwrap().starts_with("Weak"));
        assert!(strength("abcdefgh").unwrap().starts_with("Weak"));
        assert!(strength("Tr0ub4dor&3x").unwrap().starts_with("Fair"));
        assert!(strength("correct horse battery staple")
            .unwrap()
            .starts_with("Strong"));
    }

    #[test]
    fn the_page_is_translated() {
        crate::i18n::tests::assert_translated(include_str!("settings.rs"));
    }
}
