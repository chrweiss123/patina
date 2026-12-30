// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Plugins" page of the settings dialog: the master switch, installing a plugin after a
//! review of what it asks for, the installed plugins as tiles (`tiles.rs`), the plugins of the
//! repositories and the repositories themselves (`repos.rs`), installing from a file, and the
//! action log.
//! Each plugin has a page of its own: its settings fields (`form.rs`) and API tokens (entered
//! there, kept in the system keyring), its rights and the servers it may contact (each approved
//! on its own, off at first), the data channels it publishes and the ones of other plugins it
//! reads (each approved on its own, on at first), and where it came from.
//!
//! The page never touches files or the runtime. It shows a [`Snapshot`] the application keeps up
//! to date (`plugin_app.rs`), and what the user decides leaves as a [`Request`] through
//! `settings_ui::Outcome::Plugins`. A plugin that is not signed or whose signing key changed can
//! only be installed after the user ticks a box that says they trust it (the application checks
//! that again).

use crate::present_view::{text, text_input};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use iced::widget::{column, container, row, scrollable, space};
use iced::{Alignment, Background, Border, Element, Length};

use crate::config::Settings;
use crate::focus::{self, Spec};
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::overlay;
use crate::plugin::actlog::Entry;
use crate::plugin::repo::{IndexEntry, Offer, Probe, RepoOrigin, RepoState, RightsDiff};
use crate::plugin::secret::{SecretError, SecretText};
use crate::plugin::settings::{Invalid, SettingDef, Values};
use crate::plugin::trust::Trust;
use crate::plugin::{self, Right};
use crate::policy::{self, Locked, PluginAccess};
use crate::settings_pages::{
    button_of, confirm_row, error_hint, field_button, locked_switch, muted, note_hint, page,
    path_field_padding_y, path_row, policy_hint, section, segmented_of, setting, switch,
    switch_with, tick,
};
use crate::settings_ui::{Change, Message};
use crate::theme::{self, dim, ButtonKind, PillKind};

mod form;
mod head;
mod repos;
mod tiles;
mod trust;

pub use form::{Edit, Form};
pub use trust::TrustSnapshot;

/// The id of the path field.
pub const PATH_FIELD: &str = "plugins-path";
/// The id of the token field.
pub const TOKEN_FIELD: &str = "plugins-token";
/// The file name ending of plugin files (a dropped file must have it).
pub const EXTENSION: &str = "patina-plugin";
/// Entries of the action log the page shows (newest first).
pub const LOG_SHOWN: usize = 200;
/// The id of the review section (the page scrolls to it when a review opens).
pub const REVIEW_ID: &str = "plugins-review";
/// The scroll view of the action log (on the page and in the Log tab of a plugin).
pub const LOG_ID: &str = "plugins-log";
/// The most the action log takes on a page before it scrolls (unscaled pixels).
const LOG_HEIGHT: f32 = 240.0;
/// The plugin documentation (how plugins work, writing one, running a repository).
pub const DOCS_URL: &str = "https://chrweiss123.github.io/patina/docs/plugins/";

/// What the user wants done; the application does it (`App::plugin_request`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Read and check this plugin file for the install review.
    Inspect(PathBuf),
    /// Install the reviewed plugin with these rights, approved servers (`HostEntry::id`) and
    /// approved channels to read (`<plugin>.<channel>`). `acknowledged`: the user ticked "I trust
    /// this plugin" (needed when it is not signed or its key changed).
    Install {
        rights: BTreeSet<Right>,
        hosts: BTreeSet<String>,
        reads: BTreeSet<String>,
        acknowledged: bool,
    },
    /// Drop the review.
    CancelReview,
    SetEnabled(String, bool),
    /// Show sidebar `panel` of plugin `name` (the head of its page).
    OpenPanel {
        name: String,
        panel: String,
    },
    SetRight(String, Right, bool),
    /// Approve or revoke a server of a plugin (plugin, server).
    SetHost(String, String, bool),
    /// Approve or revoke a channel a plugin reads (plugin, channel).
    SetRead(String, String, bool),
    /// Save this token of a plugin in the keyring (checked: `SecretText::token` is one):
    /// `setting` names a secret settings field, `None` is the `[secret]` token.
    SetSecret {
        name: String,
        setting: Option<String>,
        text: SecretText,
    },
    RemoveSecret {
        name: String,
        setting: Option<String>,
    },
    /// Ask the keyring to unlock (for a token of a plugin).
    UnlockSecret {
        name: String,
        setting: Option<String>,
    },
    /// Remove a plugin; with `settings` the values of its settings fields, with `secrets` its
    /// tokens as well.
    Remove {
        name: String,
        settings: bool,
        secrets: bool,
    },
    /// Save the values of a plugin's settings fields.
    SaveSettings {
        name: String,
        values: Values,
    },
    ClearLog,
    /// Open the plugin documentation in the browser.
    OpenDocs,
    /// Fetch the lists of the enabled repositories (the only way the page contacts them).
    Fetch,
    /// "Check" a repository the user wants to add: its key (the one typed, if any) and list.
    ProbeRepo {
        url: String,
        key: Option<String>,
    },
    /// Forget what "Check" found (the form was closed or its address changed).
    ClearProbe,
    /// Add a repository with the key "Check" showed (pinned from now on).
    AddRepo {
        name: String,
        url: String,
        key: String,
    },
    RemoveRepo(String),
    SetRepoEnabled(String, bool),
    SetCheckDaily(bool),
    /// Download a plugin of a repository (install, update or replace) and open its review.
    InstallFromRepo {
        repo: String,
        name: String,
    },
    /// Mark a repository (id) trusted or not.
    SetRepoTrusted(String, bool),
    /// Mark a signing key line trusted (with who it belongs to) or not.
    SetKeyTrusted {
        key: String,
        label: String,
        on: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// Text typed into the path field.
    Path(String),
    /// "Load" (or Enter in the path field).
    Load,
    /// A right switched in the review.
    ReviewRight(Right, bool),
    /// A server switched in the review.
    ReviewHost(String, bool),
    /// A channel to read switched in the review.
    ReviewRead(String, bool),
    /// "I trust this plugin" ticked or not.
    ReviewTrust(bool),
    ReviewInstall,
    ReviewCancel,
    /// The switch of a plugin's tile.
    Enabled(String, bool),
    /// A right of a plugin switched (on its page).
    Right(String, Right, bool),
    /// A server of a plugin switched (plugin, server).
    Host(String, String, bool),
    /// A channel a plugin reads switched (plugin, channel).
    Read(String, String, bool),
    /// "Set…" or "Change…": the field for a token of the plugin opens (`Some`: of the secret
    /// settings field with this key, `None`: the `[secret]` token).
    TokenEdit(Option<String>),
    TokenInput(SecretText),
    /// "Save in keyring" (or Enter in the token field).
    TokenSave,
    TokenCancel,
    /// "Remove token", then the answer.
    TokenRemove(Option<String>),
    TokenRemoveConfirm,
    TokenRemoveCancel,
    TokenUnlock(Option<String>),
    /// "Settings…" (or the head of its tile): the page of a plugin opens (by name).
    OpenSettings(String),
    /// "Back" on the page of a plugin.
    CloseSettings,
    /// "Open sidebar" in the head of a plugin's page (plugin, sidebar).
    OpenPanel(String, String),
    /// A tab of the page of a plugin.
    Tab(Tab),
    /// A change on the page of a plugin.
    Form(Edit),
    /// "Remove" on a plugin's tile, the ticks of the question, then the answer.
    Remove(String),
    RemoveSettings(bool),
    RemoveSecrets(bool),
    RemoveConfirm,
    RemoveCancel,
    ClearLog,
    /// "Plugin documentation".
    OpenDocs,
    /// "Fetch".
    Fetch,
    /// The switch "Check for plugin updates once a day".
    CheckDaily(bool),
    /// The switch of a repository (id).
    RepoEnabled(String, bool),
    /// "Remove" on a repository (id), then the answer.
    RepoRemove(String),
    RepoRemoveConfirm,
    RepoRemoveCancel,
    /// "Add repository…", its fields, "Check", "Cancel" and "Add".
    AddOpen,
    AddName(String),
    AddUrl(String),
    AddKey(String),
    AddCheck,
    AddCancel,
    AddConfirm,
    /// Text typed into the search field of the available plugins.
    Search(String),
    /// The repository the available plugins are filtered by (`None`: all).
    RepoFilter(Option<String>),
    /// "Install", "Update" or "Replace" for a plugin of a repository.
    InstallFromRepo {
        repo: String,
        name: String,
    },
    /// Trusted sources: "Trust…", its answer, "Stop trusting".
    Trust(trust::Msg),
}

/// Where an installed plugin stands, as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowState {
    /// Switched off (its own switch, or all plugins are off).
    Off,
    Running,
    /// Could not be loaded; the reason.
    Failed(String),
    /// Stopped after repeated errors.
    Suspended,
}

/// Where an installed plugin came from, as its tile shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// A plugin file (also every plugin installed before Patina 0.12).
    #[default]
    File,
    /// An export file of another device.
    Import,
    /// A plugin repository: its id and name (`None`: the repository was removed since).
    Repo { id: String, name: Option<String> },
}

impl Source {
    /// The word of the source pill.
    pub fn label(&self) -> String {
        match self {
            Source::File => tr("File").to_owned(),
            Source::Import => tr("Imported").to_owned(),
            Source::Repo { id, .. } if id == plugin::repo::OFFICIAL_ID => tr("Official").to_owned(),
            Source::Repo {
                name: Some(name), ..
            } => plugin::shown(name, 30),
            Source::Repo { name: None, .. } => tr("Repository removed").to_owned(),
        }
    }
}

/// An installed plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    /// The manifest's API (from 3 on, screen reading and publishing add up to "powerful").
    pub api: u32,
    pub title: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// The signing key, if signed.
    pub key: Option<String>,
    /// The plugin's folder (shown with `~`).
    pub folder: String,
    /// Where it came from.
    pub source: Source,
    pub enabled: bool,
    pub state: RowState,
    /// The rights the manifest asks for, in its order.
    pub requested: Vec<Right>,
    pub granted: BTreeSet<Right>,
    /// The servers of the manifest (`HostEntry::id`), in its order.
    pub hosts: Vec<String>,
    /// The approved ones.
    pub approved: BTreeSet<String>,
    /// Its API token, if the manifest asks for one.
    pub secret: Option<SecretRow>,
    /// The tokens of its secret settings fields (by key).
    pub secret_settings: Vec<(String, SecretRow)>,
    /// Its settings fields, in the manifest's order.
    pub settings: Vec<SettingDef>,
    /// Their saved values (the defaults where none is saved).
    pub values: Values,
    /// Fields whose saved value was not valid (the default is used); an empty key: the file
    /// could not be read.
    pub value_problems: Vec<(String, Invalid)>,
    /// A file with values of its settings exists.
    pub has_settings_file: bool,
    /// The channels it publishes: full name and description.
    pub publishes: Vec<(String, String)>,
    /// The channels of other plugins it reads, in the manifest's order.
    pub reads: Vec<ReadRow>,
    /// The approved ones (full names).
    pub approved_reads: BTreeSet<String>,
    /// The system policy does not allow it: listed, never loaded, cannot be switched on.
    pub blocked: bool,
    /// The newer version its repository offers (only the repository it came from).
    pub update: Option<String>,
    /// Its sidebars (`[[panel]]`): id and title, for "Open sidebar" in its head.
    pub panels: Vec<(String, String)>,
    /// The line the plugin set for the foot of its page (API 5 `settings_footer`), with its
    /// colour; kept while it runs.
    pub footer: Option<(String, plugin::ui::Color)>,
}

/// A channel of another plugin that a plugin reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadRow {
    /// `<plugin>.<channel>`.
    pub channel: String,
    /// The name of the plugin that publishes it, and its title if it is installed.
    pub publisher: String,
    pub title: Option<String>,
}

/// The token a plugin asks for, and where it stands in the keyring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretRow {
    pub label: String,
    /// The servers it goes to (`HostEntry::id`).
    pub hosts: Vec<String>,
    pub status: TokenStatus,
}

/// Where a token stands, as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenStatus {
    /// Not asked yet (the keyring is asked in the background).
    Checking,
    Set,
    NotSet,
    Locked,
    /// No Secret Service: nothing can be saved.
    NoKeyring,
    /// The keyring failed; what it said.
    Failed(String),
}

impl Row {
    fn powerful(&self) -> bool {
        plugin::powerful(self.api, &allowed_rights(&self.granted))
    }

    /// The token named by `setting` (`None`: the `[secret]` one).
    fn secret_of(&self, setting: Option<&str>) -> Option<&SecretRow> {
        match setting {
            None => self.secret.as_ref(),
            Some(key) => self
                .secret_settings
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, secret)| secret),
        }
    }

    /// It keeps a token in the keyring.
    fn has_tokens(&self) -> bool {
        self.secret.is_some() || !self.secret_settings.is_empty()
    }

    /// It has settings whose values are saved in a file.
    fn has_values(&self) -> bool {
        self.has_settings_file || self.settings.iter().any(|def| !def.is_secret())
    }
}

/// The plugin file under review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewInfo {
    pub name: String,
    /// The manifest's API.
    pub api: u32,
    pub title: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// The file it was read from (shown with `~`).
    pub source: String,
    pub trust: Trust,
    /// The version installed now, if any.
    pub installed_version: Option<String>,
    /// The rights the manifest asks for, in its order.
    pub rights: Vec<Right>,
    /// The rights that are on before the user changes anything.
    pub defaults: BTreeSet<Right>,
    /// The servers of the manifest (`HostEntry::id`), in its order.
    pub hosts: Vec<String>,
    /// The servers approved before the user changes anything (an update signed with the same key
    /// keeps the approvals of the installed version; otherwise none).
    pub default_hosts: BTreeSet<String>,
    /// The tokens it asks for (its `[secret]` and its secret settings fields): label, the
    /// servers it goes to, and whether the token saved for it stays (an update signed with the
    /// same key that sends it the same way to the same servers; otherwise it is removed and
    /// entered anew).
    pub secrets: Vec<(String, Vec<String>, bool)>,
    /// The channels it publishes: full name and description.
    pub publishes: Vec<(String, String)>,
    /// The channels of other plugins it reads.
    pub reads: Vec<ReadRow>,
    /// The channels approved before the user changes anything (all of them; an update keeps
    /// the ones revoked for the installed version off).
    pub default_reads: BTreeSet<String>,
    /// From an export file (`None`: a plugin file).
    pub imported: Option<ImportInfo>,
    /// The repository it comes from (its name; `None`: a file).
    pub repo: Option<String>,
    /// What changed against the installed version (an update or a replacement).
    pub diff: Option<RightsDiff>,
}

/// A plugin of an export file under review.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportInfo {
    /// How many plugins of the import wait for the review after this one.
    pub waiting: usize,
    /// The rights the other device allowed (none of them is granted from this).
    pub granted: BTreeSet<Right>,
    /// The servers the other device approved (a hint; none is approved from this).
    pub hosts: BTreeSet<String>,
    /// The channels the other device let it read.
    pub reads: BTreeSet<String>,
}

/// Why no plugin runs at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Off {
    /// `--no-plugins` or `PATINA_NO_PLUGINS=1`.
    SafeMode,
    /// The switch "Plugins" is off.
    Setting,
    /// The system policy does not allow plugins (`[plugins] enabled = false`).
    Policy,
}

/// What the page shows, filled in by the application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// There is a folder for plugins (no `HOME`: nothing can be installed).
    pub available: bool,
    pub off: Option<Off>,
    pub rows: Vec<Row>,
    /// Problems reading the plugins folder.
    pub problems: Vec<String>,
    /// A plugin file is being read and checked.
    pub inspecting: bool,
    pub review: Option<ReviewInfo>,
    /// Why the last plugin file could not be read or installed.
    pub review_error: Option<String>,
    /// The action log, newest first (at most [`LOG_SHOWN`]).
    pub log: Vec<Entry>,
    /// The repositories: the official one, those of the system policy, the user's.
    pub repos: Vec<RepoRow>,
    /// The plugins of the repositories' lists.
    pub plugins: Vec<AvailableRow>,
    /// The lists are being fetched.
    pub fetching: bool,
    /// "Check" of a new repository is running.
    pub probing: bool,
    /// What the last "Check" found, or why it failed.
    pub probe: Option<Result<Probe, String>>,
    pub check_daily: bool,
    /// Why the last change of a repository or the last install from one failed.
    pub repo_error: Option<String>,
    /// The trusted repositories and signing keys.
    pub trusted: TrustSnapshot,
}

/// A plugin repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoRow {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Its pinned key line.
    pub key: String,
    pub origin: RepoOrigin,
    pub enabled: bool,
    /// Fetched, not yet, failed, or not allowed by the system policy.
    pub state: RepoState,
}

/// A plugin of a repository's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableRow {
    pub repo: String,
    pub repo_name: String,
    pub entry: IndexEntry,
    /// Its title and description in the language of the interface (made safe to show).
    pub title: String,
    pub description: String,
    pub offer: Offer,
    /// It is installed, but from another source: installing it from here replaces it.
    pub elsewhere: bool,
    /// The system policy allows it (the plugin and the repository).
    pub allowed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The page of a plugin, while it is open (it replaces the rest of the page).
    pub form: Option<Form>,
    /// The tab shown on that page.
    pub tab: Tab,
    /// The token the open token field or the question is for (`Some`: a secret settings field).
    token_setting: Option<String>,
    /// The text of the path field.
    pub path: String,
    /// The rights the user chose in the review (`None`: the defaults of the review).
    granted: Option<BTreeSet<Right>>,
    /// The servers the user approved in the review (`None`: the defaults of the review).
    granted_hosts: Option<BTreeSet<String>>,
    /// The channels the user approved in the review (`None`: the defaults of the review).
    granted_reads: Option<BTreeSet<String>>,
    /// "I trust this plugin" is ticked.
    acknowledged: bool,
    /// The plugin whose tile asks "Remove …?" (by name: survives reloading the list).
    pub confirm_remove: Option<String>,
    /// The ticks of that question: delete its settings, delete its saved tokens.
    remove_settings: bool,
    remove_secrets: bool,
    /// The token field on the page of a plugin, while it is open.
    pub token_form: Option<SecretText>,
    /// "Save in keyring" found no valid token in the field.
    token_error: bool,
    pub confirm_token_remove: bool,
    /// Why "Load" did nothing (an empty or relative path).
    pub path_error: Option<String>,
    /// The search text and the repository filter of the available plugins.
    pub search: String,
    pub repo_filter: Option<String>,
    /// The form "Add repository", while it is open.
    pub add: Option<repos::AddForm>,
    /// The repository whose "Remove" waits for the answer (id).
    pub confirm_repo_remove: Option<String>,
    /// The source whose "Trust…" waits for the answer.
    pub trust_ask: Option<trust::Ask>,
    pub data: Snapshot,
}

/// The tabs of the page of a plugin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Overview,
    Settings,
    Rights,
    Log,
}

/// The review's choices when there is no review.
static NO_RIGHTS: BTreeSet<Right> = BTreeSet::new();
static NO_NAMES: BTreeSet<String> = BTreeSet::new();

impl State {
    /// A new review arrived: its defaults apply, nothing is acknowledged.
    pub fn review_opened(&mut self) {
        self.granted = None;
        self.granted_hosts = None;
        self.granted_reads = None;
        self.acknowledged = false;
    }

    /// Leaves the page of a plugin for the list (where a review, its error and the errors of
    /// the repositories are shown).
    pub fn show_list(&mut self) {
        self.form = None;
        self.close_token();
    }

    /// A file dropped on the window goes into the path field.
    pub fn set_path(&mut self, path: &Path) {
        self.path = path.display().to_string();
        self.path_error = None;
    }

    /// The application's view of the plugins changed.
    pub fn set_data(&mut self, data: Snapshot) {
        if self
            .confirm_remove
            .as_ref()
            .is_some_and(|name| !data.rows.iter().any(|row| row.name == *name))
        {
            self.confirm_remove = None;
        }
        if self
            .form
            .as_ref()
            .is_some_and(|form| !data.rows.iter().any(|row| row.name == form.plugin))
        {
            self.form = None;
            self.close_token();
        }
        // The fields of the open page changed underneath it (an update was installed): the page
        // is built again from the new fields (unsaved edits go).
        if let Some(form) = &self.form {
            let old = self.data.rows.iter().find(|row| row.name == form.plugin);
            let new = data.rows.iter().find(|row| row.name == form.plugin);
            if let (Some(old), Some(new)) = (old, new) {
                if old.settings != new.settings {
                    self.form = Some(Form::new(new));
                }
            }
        }
        if data.review.is_none() {
            self.review_opened();
        }
        if self
            .repo_filter
            .as_ref()
            .is_some_and(|id| !data.repos.iter().any(|repo| repo.id == *id))
        {
            self.repo_filter = None;
        }
        if self
            .confirm_repo_remove
            .as_ref()
            .is_some_and(|id| !data.repos.iter().any(|repo| repo.id == *id))
        {
            self.confirm_repo_remove = None;
        }
        self.data = data;
    }

    /// The rights switched on in the review.
    pub fn review_rights(&self) -> &BTreeSet<Right> {
        match (&self.granted, &self.data.review) {
            (Some(granted), _) => granted,
            (None, Some(review)) => &review.defaults,
            (None, None) => &NO_RIGHTS,
        }
    }

    /// The servers approved in the review.
    pub fn review_hosts(&self) -> &BTreeSet<String> {
        match (&self.granted_hosts, &self.data.review) {
            (Some(hosts), _) => hosts,
            (None, Some(review)) => &review.default_hosts,
            (None, None) => &NO_NAMES,
        }
    }

    /// The channels to read approved in the review.
    pub fn review_reads(&self) -> &BTreeSet<String> {
        match (&self.granted_reads, &self.data.review) {
            (Some(reads), _) => reads,
            (None, Some(review)) => &review.default_reads,
            (None, None) => &NO_NAMES,
        }
    }

    /// What the plugin of the review could do with the choices so far (the network right with
    /// any approved server, the right to read channels with any approved channel), as far as
    /// the system policy allows it.
    fn review_effective(&self) -> BTreeSet<Right> {
        let mut rights = self.review_rights().clone();
        rights.remove(&Right::Network);
        rights.remove(&Right::ChannelRead);
        if !self.review_hosts().is_empty() {
            rights.insert(Right::Network);
        }
        if !self.review_reads().is_empty() {
            rights.insert(Right::ChannelRead);
        }
        allowed_rights(&rights)
    }

    /// Whether "Install" may be pressed: a danger (unsigned, changed key) needs the box ticked.
    pub fn may_install(&self) -> bool {
        self.data
            .review
            .as_ref()
            .is_some_and(|review| !review.trust.is_danger() || self.acknowledged)
    }

    fn row_named(&self, name: &str) -> Option<&Row> {
        self.data.rows.iter().find(|row| row.name == name)
    }

    /// The plugin whose tokens are shown: the one of the open page.
    fn token_row(&self) -> Option<&Row> {
        self.form_row()
    }

    /// Whether the tile of `name` asks "Remove …?".
    fn asks_remove(&self, name: &str) -> bool {
        self.confirm_remove.as_deref() == Some(name)
    }

    /// The name of the plugin whose tokens are shown, if it has the token `setting` names.
    fn token_plugin(&self, setting: Option<&str>) -> Option<String> {
        let row = self.token_row()?;
        row.secret_of(setting).map(|_| row.name.clone())
    }

    /// Closes the token field and its question; what was typed is dropped.
    fn close_token(&mut self) {
        self.token_form = None;
        self.token_error = false;
        self.confirm_token_remove = false;
        self.token_setting = None;
    }

    /// The row of the open page of a plugin.
    pub fn form_row(&self) -> Option<&Row> {
        let form = self.form.as_ref()?;
        self.data.rows.iter().find(|row| row.name == form.plugin)
    }

    /// Handles a page message; returns what the application has to do, if anything.
    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Path(text) => {
                self.path = text;
                self.path_error = None;
                None
            }
            Msg::Load => {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                match crate::profiles::typed_path(&self.path, home.as_deref()) {
                    Some(path) => {
                        self.path_error = None;
                        Some(Request::Inspect(path))
                    }
                    None => {
                        self.path_error =
                            Some(tr("Enter the full path of a .patina-plugin file.").to_owned());
                        None
                    }
                }
            }
            Msg::ReviewRight(right, on) => {
                let review = self.data.review.as_ref()?;
                if on && !(switchable(right) && review.rights.contains(&right)) {
                    return None;
                }
                self.granted = Some(toggled(self.review_rights(), right, on));
                None
            }
            Msg::ReviewHost(host, on) => {
                let review = self.data.review.as_ref()?;
                if on && !review.hosts.contains(&host) {
                    return None;
                }
                self.granted_hosts = Some(toggled(self.review_hosts(), host, on));
                None
            }
            Msg::ReviewRead(channel, on) => {
                let review = self.data.review.as_ref()?;
                if on && !review.reads.iter().any(|read| read.channel == channel) {
                    return None;
                }
                self.granted_reads = Some(toggled(self.review_reads(), channel, on));
                None
            }
            Msg::ReviewTrust(on) => {
                self.acknowledged = on;
                None
            }
            Msg::ReviewInstall => {
                if !self.may_install() {
                    return None;
                }
                let request = Request::Install {
                    rights: self.review_rights().clone(),
                    hosts: self.review_hosts().clone(),
                    reads: self.review_reads().clone(),
                    acknowledged: self.acknowledged,
                };
                self.review_opened();
                Some(request)
            }
            Msg::ReviewCancel => {
                self.review_opened();
                Some(Request::CancelReview)
            }
            Msg::Enabled(name, on) => Some(Request::SetEnabled(name, on)),
            Msg::OpenPanel(name, panel) => {
                let row = self.data.rows.iter().find(|row| row.name == name)?;
                if !row.panels.iter().any(|(id, _)| *id == panel) {
                    return None;
                }
                Some(Request::OpenPanel { name, panel })
            }
            Msg::Right(name, right, on) => {
                if on && !switchable(right) {
                    return None;
                }
                Some(Request::SetRight(name, right, on))
            }
            Msg::Host(name, host, on) => {
                let row = self.data.rows.iter().find(|row| row.name == name)?;
                if on && !row.hosts.contains(&host) {
                    return None;
                }
                Some(Request::SetHost(name, host, on))
            }
            Msg::Read(name, channel, on) => {
                let row = self.data.rows.iter().find(|row| row.name == name)?;
                if on && !row.reads.iter().any(|read| read.channel == channel) {
                    return None;
                }
                Some(Request::SetRead(name, channel, on))
            }
            Msg::TokenEdit(setting) => {
                let row = self.token_row()?;
                // Without a keyring there is nowhere to save it.
                if row
                    .secret_of(setting.as_deref())
                    .is_none_or(|secret| secret.status == TokenStatus::NoKeyring)
                {
                    return None;
                }
                self.close_token();
                self.token_form = Some(SecretText::default());
                self.token_setting = setting;
                None
            }
            Msg::TokenInput(text) => {
                if self.token_form.is_some() {
                    self.token_form = Some(text);
                    self.token_error = false;
                }
                None
            }
            Msg::TokenSave => {
                let setting = self.token_setting.clone();
                let name = self.token_plugin(setting.as_deref())?;
                let text = self.token_form.as_ref()?;
                if text.token().is_none() {
                    self.token_error = true;
                    return None;
                }
                let text = text.clone();
                self.close_token();
                Some(Request::SetSecret {
                    name,
                    setting,
                    text,
                })
            }
            Msg::TokenCancel => {
                self.close_token();
                None
            }
            Msg::TokenRemove(setting) => {
                self.close_token();
                self.confirm_token_remove = self.token_plugin(setting.as_deref()).is_some();
                self.token_setting = setting;
                None
            }
            Msg::TokenRemoveCancel => {
                self.confirm_token_remove = false;
                None
            }
            Msg::TokenRemoveConfirm => {
                if !self.confirm_token_remove {
                    return None;
                }
                let setting = self.token_setting.clone();
                let name = self.token_plugin(setting.as_deref());
                self.close_token();
                name.map(|name| Request::RemoveSecret { name, setting })
            }
            Msg::TokenUnlock(setting) => self
                .token_plugin(setting.as_deref())
                .map(|name| Request::UnlockSecret { name, setting }),
            Msg::OpenSettings(name) => {
                let row = self.row_named(&name)?;
                // A plugin the system policy does not allow has no page.
                if row.blocked {
                    return None;
                }
                // Its page open already (its sidebar asks for it): what was typed stays.
                let form = match self.form.as_ref().filter(|form| form.plugin == name) {
                    Some(open) => open.clone(),
                    None => Form::new(row),
                };
                // "Settings…" leads to the settings, if the plugin has any.
                self.tab = if row.settings.is_empty() && row.secret.is_none() {
                    Tab::Overview
                } else {
                    Tab::Settings
                };
                self.close_token();
                self.confirm_remove = None;
                self.form = Some(form);
                None
            }
            Msg::Tab(tab) => {
                self.tab = tab;
                self.close_token();
                None
            }
            Msg::CloseSettings => {
                self.form = None;
                self.close_token();
                None
            }
            Msg::Form(edit) => {
                let form = self.form.as_mut()?;
                let row = self.data.rows.iter().find(|row| row.name == form.plugin)?;
                form.update(edit, row)
            }
            Msg::Remove(name) => {
                self.confirm_remove = self.row_named(&name).map(|row| row.name.clone());
                // Both ticked at first: a removed plugin leaves nothing behind unless asked.
                self.remove_settings = true;
                self.remove_secrets = true;
                None
            }
            Msg::RemoveSettings(on) => {
                self.remove_settings = on;
                None
            }
            Msg::RemoveSecrets(on) => {
                self.remove_secrets = on;
                None
            }
            Msg::RemoveCancel => {
                self.confirm_remove = None;
                None
            }
            Msg::RemoveConfirm => {
                let name = self.confirm_remove.take()?;
                let row = self.row_named(&name)?;
                // A tick that is not shown (nothing of that kind) leaves nothing behind.
                let settings = self.remove_settings || !row.has_values();
                let secrets = self.remove_secrets || !row.has_tokens();
                Some(Request::Remove {
                    name,
                    settings,
                    secrets,
                })
            }
            Msg::ClearLog => Some(Request::ClearLog),
            Msg::OpenDocs => Some(Request::OpenDocs),
            Msg::Fetch => (!self.data.fetching).then_some(Request::Fetch),
            Msg::CheckDaily(on) => Some(Request::SetCheckDaily(on)),
            Msg::RepoEnabled(id, on) => {
                let repo = self.data.repos.iter().find(|repo| repo.id == id)?;
                // The repositories of the system policy are always on.
                (repo.origin != RepoOrigin::Policy).then_some(Request::SetRepoEnabled(id, on))
            }
            Msg::RepoRemove(id) => {
                self.confirm_repo_remove = self
                    .data
                    .repos
                    .iter()
                    .find(|repo| repo.id == id && repo.origin == RepoOrigin::User)
                    .map(|repo| repo.id.clone());
                None
            }
            Msg::RepoRemoveCancel => {
                self.confirm_repo_remove = None;
                None
            }
            // Not while a fetch runs: it would write the removed repository's list back.
            Msg::RepoRemoveConfirm if self.data.fetching => None,
            Msg::RepoRemoveConfirm => self.confirm_repo_remove.take().map(Request::RemoveRepo),
            Msg::Trust(inner) => trust::update(self, inner),
            Msg::AddOpen => {
                if !policy::current().user_repos_allowed() {
                    return None;
                }
                self.add = Some(repos::AddForm::default());
                Some(Request::ClearProbe)
            }
            Msg::AddName(text) => {
                let form = self.add.as_mut()?;
                form.name = text;
                form.error = None;
                None
            }
            Msg::AddUrl(text) => {
                let form = self.add.as_mut()?;
                form.url = text;
                form.error = None;
                // What "Check" found was for the old address.
                form.checked = None;
                Some(Request::ClearProbe)
            }
            Msg::AddKey(text) => {
                let form = self.add.as_mut()?;
                form.key = text;
                form.error = None;
                form.checked = None;
                Some(Request::ClearProbe)
            }
            Msg::AddCheck => {
                if self.data.probing {
                    return None;
                }
                let form = self.add.as_mut()?;
                match form.check() {
                    Ok((url, key)) => {
                        form.checked = Some(url.clone());
                        Some(Request::ProbeRepo { url, key })
                    }
                    Err(error) => {
                        form.error = Some(error);
                        None
                    }
                }
            }
            Msg::AddCancel => {
                self.add = None;
                Some(Request::ClearProbe)
            }
            Msg::AddConfirm => {
                let form = self.add.as_ref()?;
                let url = form.checked.clone()?;
                let Some(Ok(probe)) = &self.data.probe else {
                    return None;
                };
                let name = match form.name.trim() {
                    "" => probe.name.clone(),
                    typed => typed.to_owned(),
                };
                let request = Request::AddRepo {
                    name,
                    url,
                    key: probe.key.clone(),
                };
                self.add = None;
                Some(request)
            }
            Msg::Search(text) => {
                self.search = text;
                None
            }
            Msg::RepoFilter(id) => {
                self.repo_filter = id;
                None
            }
            Msg::InstallFromRepo { repo, name } => {
                if self.data.inspecting {
                    return None;
                }
                let installable = self.data.plugins.iter().any(|row| {
                    row.repo == repo
                        && row.entry.name == name
                        && row.allowed
                        && repos::installable(&row.offer, row.elsewhere)
                });
                installable.then_some(Request::InstallFromRepo { repo, name })
            }
        }
    }
}

/// `set` with `item` switched on or off.
fn toggled<T: Ord + Clone>(set: &BTreeSet<T>, item: T, on: bool) -> BTreeSet<T> {
    let mut set = set.clone();
    if on {
        set.insert(item);
    } else {
        set.remove(&item);
    }
    set
}

/// Whether a dropped file is a plugin file (by its name).
pub fn is_plugin_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == EXTENSION)
}

/// `path` with the home folder as `~`, made safe to show.
pub fn shown_path(path: &Path, home: Option<&Path>) -> String {
    let text = match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    };
    plugin::shown(&text, 200)
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn msg(msg: Msg) -> Message {
    Message::Plugins(msg)
}

fn action_button<'a>(label: &str, on_press: Option<Msg>, kind: ButtonKind) -> Element<'a, Message> {
    button_of(label, kind, on_press.map(msg))
}

/// The "Powerful plugin" mark: reads the screen and types into panes or uses the network.
fn powerful_pill<'a>() -> Element<'a, Message> {
    overlay::pill(tr("Powerful plugin"), PillKind::Live)
}

/// A key line in the terminal font (it is compared character by character).
fn key_text<'a>(key: &str) -> Element<'a, Message> {
    text(key.to_owned())
        .size(dim::font_small())
        .font(fonts::TERMINAL_FONT)
        .into()
}

/// A box in the warning colour around `content`.
fn danger_box<'a>(content: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    container(column(content).spacing(dim::space_s()))
        .padding([dim::space_m(), dim::space_l()])
        .width(Length::Fill)
        .style(|_| {
            let t = theme::tokens();
            container::Style {
                background: Some(Background::Color(t.live_soft)),
                text_color: Some(t.live_text),
                border: Border {
                    color: t.live_text,
                    width: dim::border_width(),
                    radius: dim::radius_button_large().into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// The rights of `rights` the system policy does not deny.
fn allowed_rights(rights: &BTreeSet<Right>) -> BTreeSet<Right> {
    let policy = policy::current();
    rights
        .iter()
        .copied()
        .filter(|right| policy.right_allowed(*right))
        .collect()
}

/// A row the system policy holds off: greyed-out switch, "Set by the system policy."
fn locked_row<'a>(label: String) -> Element<'a, Message> {
    setting(label, Some(policy_hint()), locked_switch(false))
}

/// Whether a right has a switch of its own: one this version can grant, except the network
/// right and the right to read channels (they follow the servers and channels the user
/// approves).
fn switchable(right: Right) -> bool {
    right.available() && !matches!(right, Right::Network | Right::ChannelRead)
}

/// What a right allows, with a word on the sensitive ones.
fn right_hint(right: Right) -> Option<String> {
    if !switchable(right) {
        return Some(tr("Not available in this version").to_owned());
    }
    match right {
        Right::ScreenRead => Some(
            tr("For commands you start: the visible text and the selection of the active pane.")
                .to_owned(),
        ),
        Right::PaneSend => {
            Some(tr("Typed like a snippet. A live pane or several panes ask you first.").to_owned())
        }
        Right::ChannelPublish => Some(
            tr("Kept in memory only; other plugins read it only where you allow it.").to_owned(),
        ),
        Right::RuleSuggest => Some(
            tr("Shown in Settings → Rules: you accept each one, and none runs without asking.")
                .to_owned(),
        ),
        Right::Notify => Some(
            tr("Shown by your desktop with the plugin's name; presentation mode masks their text.")
                .to_owned(),
        ),
        Right::Panel => Some(
            tr("Drawn by Patina in its own style. Hosts open the usual way (a live pane asks first), text goes to the input line without Enter.")
                .to_owned(),
        ),
        Right::MenuSelection => Some(
            tr("A click on its entry hands it the selected text.").to_owned(),
        ),
        Right::MenuHost => Some(
            tr("A click on its entry hands it the host name under the pointer or the pane's host.")
                .to_owned(),
        ),
        Right::HoverHost => Some(
            tr("While the pointer rests on a host name in the output, the plugin gets that name. Presentation mode masks the card.")
                .to_owned(),
        ),
        Right::IocEnrich => Some(
            tr("Only the values you tick in the IOC card, only when you click; the plugin answers with a verdict, a short text and a link per value.")
                .to_owned(),
        ),
        Right::PaneBadge => Some(
            tr("Patina puts them on the panes to the hosts the plugin names; the plugin does not learn which panes are open.")
                .to_owned(),
        ),
        Right::StatusBar => Some(
            tr("Up to two short entries beside the meter, the plugin named in the tooltip. You can hide them in Settings → Performance meter.")
                .to_owned(),
        ),
        Right::Shortcut => Some(
            tr("You can change or remove them in Settings → Keyboard shortcuts; Patina's own shortcuts win.")
                .to_owned(),
        ),
        Right::Clipboard => Some(
            tr("Only after a click in its sidebar, through the clipboard history (which keeps no secrets).")
                .to_owned(),
        ),
        Right::PaneGit => Some(
            tr("Branch and remote (host and repository path, never a password) of a local pane's folder, from the Git info. With network access the plugin can send them to its servers.")
                .to_owned(),
        ),
        _ => None,
    }
}

/// "Allowed on the other device: …" for a plugin of an import: the rights of its manifest (in
/// that order) the other device had granted; `None` if it granted none of them. Shown so the
/// user knows what the plugin used there; nothing is switched on from it.
pub fn allowed_there(rights: &[Right], granted: &BTreeSet<Right>) -> Option<String> {
    let names: Vec<&str> = rights
        .iter()
        .filter(|right| granted.contains(right))
        .map(|right| right.label())
        .collect();
    (!names.is_empty()).then(|| {
        fill(
            tr("Allowed on the other device: {rights}"),
            &[("rights", &names.join(", "))],
        )
    })
}

/// "Servers approved on the other device: …" (or channels, by `template`) for a plugin of an
/// import: the entries of its manifest (`listed`, in that order) the other device approved;
/// `None` if it approved none of them. A hint only: nothing is switched on from it.
pub fn approved_there(
    listed: impl IntoIterator<Item = impl AsRef<str>>,
    approved: &BTreeSet<String>,
    template: &str,
) -> Option<String> {
    let listed: Vec<_> = listed
        .into_iter()
        .filter(|name| approved.contains(AsRef::<str>::as_ref(name)))
        .collect();
    let names: Vec<&str> = listed.iter().map(AsRef::<str>::as_ref).collect();
    (!names.is_empty()).then(|| fill(template, &[("names", &names.join(", "))]))
}

/// One row per right: a switch for the ones this version can grant, a note for the others. With
/// `servers`, the network right is left out (the servers have the switches); the right to read
/// channels always is (the channels have them).
fn right_rows<'a>(
    rights: &[Right],
    granted: &BTreeSet<Right>,
    servers: bool,
    message: impl Fn(Right, bool) -> Message + Clone + 'a,
) -> Vec<Element<'a, Message>> {
    if rights.is_empty() {
        return vec![muted(tr("This plugin asks for no rights.").to_owned())];
    }
    rights
        .iter()
        .filter(|right| !(servers && **right == Right::Network) && **right != Right::ChannelRead)
        .map(|right| {
            let right = *right;
            if switchable(right) && !policy::current().right_allowed(right) {
                return locked_row(right.label().to_owned());
            }
            let control: Element<'a, Message> = if switchable(right) {
                let message = message.clone();
                switch_with(granted.contains(&right), move |on| message(right, on))
            } else {
                overlay::pill(tr("Refused"), PillKind::Neutral)
            };
            setting(right.label().to_owned(), right_hint(right), control)
        })
        .collect()
}

/// The servers a plugin may contact, one switch each (marked when the token goes there), and
/// what holds for every request.
fn host_rows<'a>(
    hosts: &[String],
    approved: &BTreeSet<String>,
    token_hosts: &[String],
    message: impl Fn(String, bool) -> Message + Clone + 'a,
) -> Vec<Element<'a, Message>> {
    if hosts.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![sub_heading(tr("Servers it may contact"))];
    let policy = policy::current();
    for host in hosts {
        let allowed =
            plugin::net::parse_host_entry(host).is_some_and(|entry| policy.host_allowed(&entry));
        if !allowed {
            rows.push(locked_row(host.clone()));
            continue;
        }
        let message = message.clone();
        let id = host.clone();
        rows.push(setting(
            host.clone(),
            token_hosts
                .contains(host)
                .then(|| tr("Gets the token").to_owned()),
            switch_with(approved.contains(host), move |on| message(id.clone(), on)),
        ));
    }
    rows.push(muted(
        tr("HTTPS only, certificate checked, no redirects to other servers, at most 10 requests a minute. Every request is logged (server, status, size).")
            .to_owned(),
    ));
    rows
}

/// A heading inside a plugin's details: the section label with room above it, so it starts a
/// group whatever the row above is (the page's sections have 22 px above their label).
fn sub_heading<'a>(label: &str) -> Element<'a, Message> {
    container(overlay::section_label(label))
        .padding(iced::Padding {
            top: dim::space_l(),
            ..iced::Padding::ZERO
        })
        .into()
}

/// The channels a plugin publishes: full name and description.
fn publish_rows<'a>(publishes: &[(String, String)]) -> Vec<Element<'a, Message>> {
    if publishes.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![sub_heading(tr("Publishes for other plugins"))];
    for (channel, description) in publishes {
        rows.push(muted(format!("{channel} – {description}")));
    }
    rows
}

/// The channels of other plugins a plugin reads, one switch each, with the plugin that
/// publishes them.
fn read_rows<'a>(
    reads: &[ReadRow],
    approved: &BTreeSet<String>,
    message: impl Fn(String, bool) -> Message + Clone + 'a,
) -> Vec<Element<'a, Message>> {
    if reads.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![sub_heading(tr("Reads from other plugins"))];
    let readable = policy::current().right_allowed(Right::ChannelRead);
    for read in reads {
        if !readable {
            rows.push(locked_row(read.channel.clone()));
            continue;
        }
        let message = message.clone();
        let id = read.channel.clone();
        let hint = match &read.title {
            Some(title) => fill(tr("From “{plugin}”"), &[("plugin", title)]),
            None => fill(
                tr("Plugin “{plugin}” is not installed."),
                &[("plugin", &read.publisher)],
            ),
        };
        rows.push(setting(
            read.channel.clone(),
            Some(hint),
            switch_with(approved.contains(&read.channel), move |on| {
                message(id.clone(), on)
            }),
        ));
    }
    rows
}

/// Why the rights together make a plugin powerful.
fn powerful_hints<'a>(api: u32, rights: &BTreeSet<Right>) -> Vec<Element<'a, Message>> {
    let rights = &allowed_rights(rights);
    let mut rows = Vec::new();
    if !rights.contains(&Right::ScreenRead) {
        return rows;
    }
    if rights.contains(&Right::PaneSend) {
        rows.push(error_hint(
            tr("With both rights on, this plugin can read what a pane shows and type into panes.")
                .to_owned(),
        ));
    }
    if rights.contains(&Right::Network) {
        rows.push(error_hint(
            tr("With screen reading and network access on, this plugin can send what a pane shows to its servers.")
                .to_owned(),
        ));
    }
    if api >= 3 && rights.contains(&Right::ChannelPublish) {
        rows.push(error_hint(
            tr("With screen reading and publishing on, what this plugin reads from a pane can reach its channels through its store.")
                .to_owned(),
        ));
    }
    rows
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    if let (Some(form), Some(row)) = (&state.form, state.form_row()) {
        return plugin_page(state, form, row);
    }
    // A file and the repositories first: that is where plugins come from.
    let mut sections = vec![master_section(state, settings), install_section(state)];
    // A file that could not be loaded (also one dropped on the window) says so here.
    if let Some(error) = install_error(state) {
        sections.push(error_hint(error.clone()));
    }
    if let Some(review) = &state.data.review {
        // Named, so the page can scroll to it when it opens.
        sections.push(
            container(review_section(state, review))
                .id(REVIEW_ID)
                .into(),
        );
    }
    sections.push(repos::repos_section(state));
    sections.extend(repos::available_section(state));
    sections.push(tiles::tiles_section(state));
    sections.push(log_section(state));
    page(sections)
}

/// The page of one plugin: "Back" and its name, then its tabs: where it came from, its settings
/// and tokens, what it may do, and what it did.
fn plugin_page<'a>(state: &'a State, form: &'a Form, row: &'a Row) -> Element<'a, Message> {
    let tabs = vec![
        (Tab::Overview, tr("Overview").to_owned()),
        (Tab::Settings, tr("Settings").to_owned()),
        (Tab::Rights, tr("Rights").to_owned()),
        (Tab::Log, tr("Log").to_owned()),
    ];
    // Built in reading order: the keyboard's stops follow the order the controls are made in.
    let mut sections = vec![head::head(row)];
    // Why it does not run, seen from every tab.
    sections.extend(state_hints(row));
    sections.push(segmented_of(tabs, state.tab, |tab| msg(Msg::Tab(tab))));
    sections.push(match state.tab {
        Tab::Overview => about_section(state, row),
        Tab::Settings => form::settings_section(state, form, row).unwrap_or_else(|| {
            section(
                Some(tr("Settings")),
                vec![muted(tr("This plugin has no settings.").to_owned())],
            )
        }),
        Tab::Rights => rights_section(row),
        Tab::Log => section(
            Some(tr("Log")),
            vec![log_view(
                state
                    .data
                    .log
                    .iter()
                    .filter(|entry| entry.plugin == row.name),
                None,
            )],
        ),
    });
    // The foot: the plugin's line (API 5) and, on the settings, "reset all".
    let reset = (state.tab == Tab::Settings
        && row.settings.iter().any(|def| !def.is_secret())
        && form.may_reset(row))
    .then(|| msg(Msg::Form(Edit::Reset)));
    sections.extend(head::foot(row, reset));
    page(sections)
}

fn master_section<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let control = if policy::current().locked(Locked::Plugins) {
        locked_switch(false)
    } else {
        switch(settings.plugins.enabled, Change::PluginsEnabled)
    };
    let mut rows = vec![setting(
        tr("Plugins").to_owned(),
        Some(tr("Plugins run in a sandbox and can only do what you allow.").to_owned()),
        control,
    )];
    if state.data.off == Some(Off::Policy) || policy::current().locked(Locked::Plugins) {
        rows.push(error_hint(
            tr("The system policy does not allow plugins.").to_owned(),
        ));
    } else if let PluginAccess::Listed(_) = &policy::current().plugins {
        rows.push(muted(
            tr("The system policy allows only some plugins (Settings → Policy).").to_owned(),
        ));
    }
    if state.data.off == Some(Off::SafeMode) {
        rows.push(error_hint(
            tr("Safe mode: Patina was started with --no-plugins, no plugin runs.").to_owned(),
        ));
    }
    rows.push(setting(
        tr("Plugin documentation").to_owned(),
        Some(DOCS_URL.to_owned()),
        action_button(tr("Open"), Some(Msg::OpenDocs), ButtonKind::Secondary),
    ));
    section(None, rows)
}

/// Why the file to install could not be used, if it could not.
fn install_error(state: &State) -> Option<&String> {
    if policy::current().locked(Locked::Plugins) || !state.data.available {
        return None;
    }
    state
        .path_error
        .as_ref()
        .or(state.data.review_error.as_ref())
}

/// "Install from file" (in the page's "Advanced" block: plugins normally come from the
/// repositories; a file is for authors and offline use).
fn install_section(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    if policy::current().locked(Locked::Plugins) {
        rows.push(muted(
            tr("The system policy does not allow plugins.").to_owned(),
        ));
        return section(Some(tr("Install from file")), rows);
    }
    if !state.data.available {
        rows.push(muted(
            tr("Plugins cannot be installed: there is no home folder.").to_owned(),
        ));
        return section(Some(tr("Install from file")), rows);
    }
    let load = if state.data.inspecting {
        field_button(tr("Checking…"), ButtonKind::Secondary, None)
    } else {
        field_button(tr("Load"), ButtonKind::Secondary, Some(msg(Msg::Load)))
    };
    rows.push(path_row(
        PATH_FIELD,
        tr("/path/to/plugin.patina-plugin"),
        &state.path,
        |text| msg(Msg::Path(text)),
        Some(msg(Msg::Load)),
        load,
    ));
    rows.push(muted(
        tr("Or drop the file on the window (X11 only). Nothing is installed before you confirm.")
            .to_owned(),
    ));
    section(
        Some(tr("Install from file")),
        vec![column(rows).spacing(dim::space_m()).into()],
    )
}

/// The signature line(s) of the review: muted when signed as expected, a danger box otherwise.
fn trust_rows<'a>(state: &'a State, trust: &'a Trust) -> Vec<Element<'a, Message>> {
    let ack = |on| msg(Msg::ReviewTrust(on));
    match trust {
        Trust::Known { key } => vec![
            muted(tr("Signed with the key you trusted before:").to_owned()),
            key_text(key),
        ],
        Trust::NewKey { key } => vec![
            muted(tr("Signed. Patina will remember this key and expect it for every update of this plugin:").to_owned()),
            key_text(key),
        ],
        Trust::Unsigned { was_signed } => {
            let mut lines = vec![
                text(tr("This plugin is not signed.").to_owned())
                    .size(dim::font_ui())
                    .font(fonts::UI_SEMIBOLD)
                    .into(),
                text(tr("Nobody vouches that it comes from its author or was not changed on the way. Install it only if you got it from a source you trust.").to_owned())
                    .size(dim::font_small())
                    .into(),
            ];
            if *was_signed {
                lines.push(
                    text(tr("The installed version of this plugin was signed.").to_owned())
                        .size(dim::font_small())
                        .font(fonts::UI_SEMIBOLD)
                        .into(),
                );
            }
            lines.push(tick(tr("I trust this plugin"), state.acknowledged, ack));
            vec![danger_box(lines)]
        }
        Trust::Changed { old, new } => vec![danger_box(vec![
            text(tr("The signing key changed.").to_owned())
                .size(dim::font_ui())
                .font(fonts::UI_SEMIBOLD)
                .into(),
            text(tr("This version is signed with another key than the one you trusted. If the author did not announce a new key, someone else may have made it.").to_owned())
                .size(dim::font_small())
                .into(),
            text(tr("Trusted key:").to_owned()).size(dim::font_small()).into(),
            key_text(old),
            text(tr("New key:").to_owned()).size(dim::font_small()).into(),
            key_text(new),
            tick(tr("I trust the new key"), state.acknowledged, ack),
        ])],
    }
}

/// What the review says about the token labelled `label` that goes to `hosts`: that the saved
/// one stays (`kept`), or that it is entered after installing.
fn token_text(label: &str, hosts: &[String], kept: bool) -> String {
    let text = if kept {
        tr("Keeps the saved token (“{label}”) and sends it only to: {hosts}.")
    } else {
        tr("Asks for a token (“{label}”). You enter it after installing; Patina keeps it in the system keyring and sends it only to: {hosts}.")
    };
    fill(text, &[("label", label), ("hosts", &hosts.join(", "))])
}

fn review_section<'a>(state: &'a State, review: &'a ReviewInfo) -> Element<'a, Message> {
    let granted = state.review_effective();
    let mut head = row![text(format!("{} {}", review.title, review.version))
        .size(dim::font_ui())
        .font(fonts::UI_SEMIBOLD)]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    if plugin::powerful(review.api, &granted) {
        head = head.push(powerful_pill());
    }
    let mut rows: Vec<Element<'a, Message>> = vec![head.into()];
    rows.push(muted(fill(
        tr("By {author}"),
        &[("author", &review.author)],
    )));
    rows.push(text(review.description.clone()).size(dim::font_ui()).into());
    if let Some(installed) = &review.installed_version {
        rows.push(muted(fill(
            tr("Replaces the installed version {version}."),
            &[("version", installed)],
        )));
    }
    match &review.repo {
        Some(name) => rows.push(muted(fill(
            tr("Source: repository “{name}”"),
            &[("name", name)],
        ))),
        None => rows.push(muted(fill(tr("File: {path}"), &[("path", &review.source)]))),
    }
    if let Some(imported) = &review.imported {
        rows.push(muted(
            tr("From the import: its rights are asked for again. Only those on by default that the other device allowed are on.")
                .to_owned(),
        ));
        if let Some(allowed) = allowed_there(&review.rights, &imported.granted) {
            rows.push(muted(allowed));
        }
        rows.extend(
            approved_there(
                &review.hosts,
                &imported.hosts,
                tr("Servers approved on the other device: {names}"),
            )
            .map(muted),
        );
        rows.extend(
            approved_there(
                review.reads.iter().map(|row| row.channel.as_str()),
                &imported.reads,
                tr("Channels approved on the other device: {names}"),
            )
            .map(muted),
        );
        if imported.waiting > 0 {
            rows.push(muted(fill(
                tr("More plugins from the import wait for your review: {count}"),
                &[("count", &imported.waiting.to_string())],
            )));
        }
    }
    rows.extend(trust_rows(state, &review.trust));
    if let Some(diff) = review.diff.as_ref().filter(|diff| !diff.is_empty()) {
        rows.extend(diff_rows(diff, matches!(review.trust, Trust::Known { .. })));
    }
    rows.push(sub_heading(tr("What it may do")));
    let servers = !review.hosts.is_empty();
    rows.extend(right_rows(
        &review.rights,
        &granted,
        servers,
        |right, on| msg(Msg::ReviewRight(right, on)),
    ));
    // The servers any of its tokens goes to.
    let mut token_hosts: Vec<String> = Vec::new();
    for host in review.secrets.iter().flat_map(|(_, hosts, _)| hosts.iter()) {
        if !token_hosts.contains(host) {
            token_hosts.push(host.clone());
        }
    }
    rows.extend(host_rows(
        &review.hosts,
        state.review_hosts(),
        &token_hosts,
        |host, on| msg(Msg::ReviewHost(host, on)),
    ));
    for (label, hosts, kept) in &review.secrets {
        rows.push(muted(token_text(label, hosts, *kept)));
    }
    rows.extend(publish_rows(&review.publishes));
    rows.extend(read_rows(
        &review.reads,
        state.review_reads(),
        |channel, on| msg(Msg::ReviewRead(channel, on)),
    ));
    rows.extend(powerful_hints(review.api, &granted));
    let (label, kind) = match (&review.trust, review.trust.is_danger()) {
        (Trust::Changed { .. }, _) => (tr("Install with new key"), ButtonKind::Danger),
        (_, true) => (tr("Install anyway"), ButtonKind::Danger),
        _ => (tr("Install"), ButtonKind::Primary),
    };
    let install = action_button(
        label,
        state.may_install().then_some(Msg::ReviewInstall),
        kind,
    );
    rows.push(
        row![
            space::horizontal(),
            action_button(tr("Cancel"), Some(Msg::ReviewCancel), ButtonKind::Secondary),
            install
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into(),
    );
    let title = fill(tr("Install “{name}”?"), &[("name", &review.title)]);
    section(
        Some(&title),
        vec![column(rows).spacing(dim::space_m()).into()],
    )
}

/// What an update asks for that the installed version did not (in copper), and what it no
/// longer asks for.
/// `same_key`: signed with the remembered key, so new rights and servers are ticked.
fn diff_rows<'a>(diff: &RightsDiff, same_key: bool) -> Vec<Element<'a, Message>> {
    let mut rows = vec![sub_heading(tr("Changes"))];
    let labels = |rights: &[Right]| {
        rights
            .iter()
            .map(|right| right.label())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut new = Vec::new();
    if !diff.added.is_empty() {
        new.push(fill(
            tr("New rights: {names}"),
            &[("names", &labels(&diff.added))],
        ));
    }
    if !diff.added_hosts.is_empty() {
        new.push(fill(
            tr("New servers: {names}"),
            &[("names", &diff.added_hosts.join(", "))],
        ));
    }
    if !diff.added_reads.is_empty() {
        new.push(fill(
            tr("New channels to read: {names}"),
            &[("names", &diff.added_reads.join(", "))],
        ));
    }
    if !diff.added_secrets.is_empty() {
        new.push(fill(
            tr("New token fields: {names}"),
            &[("names", &diff.added_secrets.join(", "))],
        ));
    }
    rows.extend(new.into_iter().map(note_hint));
    let mut gone: Vec<String> = diff
        .removed
        .iter()
        .map(|right| right.label().to_owned())
        .collect();
    gone.extend(diff.removed_hosts.iter().cloned());
    if !gone.is_empty() {
        rows.push(muted(fill(
            tr("No longer asked for: {names}"),
            &[("names", &gone.join(", "))],
        )));
    }
    if diff.settings_changed {
        rows.push(muted(
            tr("Its settings fields changed; check them after installing.").to_owned(),
        ));
    }
    if diff.needs_attention() {
        rows.push(muted(
            if same_key {
                tr("New rights and servers are ticked; untick what you do not want.")
            } else {
                tr("New rights and servers start off; you switch them on.")
            }
            .to_owned(),
        ));
    }
    rows
}

/// The state of a plugin as a pill.
fn state_pill<'a>(row: &Row) -> Element<'a, Message> {
    match &row.state {
        RowState::Running => overlay::pill(tr("Running"), PillKind::Verdigris),
        RowState::Off => overlay::pill(tr("Off"), PillKind::Neutral),
        RowState::Failed(_) => overlay::pill(tr("Failed"), PillKind::Live),
        RowState::Suspended => overlay::pill(tr("Suspended"), PillKind::Copper),
    }
}

/// What a plugin may do: its rights, servers and channels, each with its switch.
fn rights_section(row: &Row) -> Element<'_, Message> {
    let name = row.name.clone();
    let mut rows = right_rows(
        &row.requested,
        &row.granted,
        !row.hosts.is_empty(),
        move |right, on| msg(Msg::Right(name.clone(), right, on)),
    );
    let name = row.name.clone();
    // The servers any of its tokens goes to.
    let mut token_hosts: Vec<String> = Vec::new();
    let secrets = row
        .secret
        .iter()
        .chain(row.secret_settings.iter().map(|(_, secret)| secret));
    for host in secrets.flat_map(|secret| secret.hosts.iter()) {
        if !token_hosts.contains(host) {
            token_hosts.push(host.clone());
        }
    }
    rows.extend(host_rows(
        &row.hosts,
        &row.approved,
        &token_hosts,
        move |host, on| msg(Msg::Host(name.clone(), host, on)),
    ));
    rows.extend(publish_rows(&row.publishes));
    let name = row.name.clone();
    rows.extend(read_rows(
        &row.reads,
        &row.approved_reads,
        move |channel, on| msg(Msg::Read(name.clone(), channel, on)),
    ));
    rows.extend(powerful_hints(row.api, &row.granted));
    section(
        Some(tr("What it may do")),
        vec![column(rows).spacing(dim::space_m()).into()],
    )
}

/// Who made a plugin, where it came from, its signature and folder, and why it does not run.
fn about_section<'a>(state: &State, row: &'a Row) -> Element<'a, Message> {
    let mut rows: Vec<Element<'_, Message>> = vec![
        muted(fill(
            tr("Version {version} by {author}"),
            &[("version", &row.version), ("author", &row.author)],
        )),
        text(row.description.clone()).size(dim::font_ui()).into(),
    ];
    rows.push(muted(fill(
        tr("Source: {source}"),
        &[("source", &row.source.label())],
    )));
    match &row.key {
        Some(key) => {
            rows.push(muted(tr("Signed with the key:").to_owned()));
            rows.push(key_text(key));
            rows.extend(trust::key_rows(state, row));
        }
        None => rows.push(error_hint(tr("Not signed.").to_owned())),
    }
    rows.push(muted(fill(tr("Folder: {path}"), &[("path", &row.folder)])));
    section(
        Some(tr("About")),
        vec![column(rows).spacing(dim::space_m()).into()],
    )
}

/// Why a plugin does not run: it failed, it was stopped, or the system policy does not allow it.
fn state_hints<'a>(row: &Row) -> Vec<Element<'a, Message>> {
    let mut rows = Vec::new();
    if let RowState::Failed(reason) = &row.state {
        rows.push(error_hint(fill(
            tr("Could not be loaded: {error}"),
            &[("error", reason)],
        )));
    }
    if row.state == RowState::Suspended {
        rows.push(error_hint(
            tr("Stopped after repeated errors. Switch it off and on again to restart it.")
                .to_owned(),
        ));
    }
    if row.blocked {
        rows.push(error_hint(
            tr("The system policy does not allow this plugin (its name or signing key is not listed).")
                .to_owned(),
        ));
    }
    rows
}

/// A token of a plugin (`setting`: of that secret settings field, `None`: the `[secret]` one),
/// under the heading `heading`: where it stands in the keyring, and setting, changing, removing
/// or unlocking it. The field hides what is typed; the text goes nowhere but the keyring.
fn token_rows<'a>(
    state: &'a State,
    setting: Option<&str>,
    secret: &'a SecretRow,
    heading: &str,
) -> Vec<Element<'a, Message>> {
    let mine = state.token_setting.as_deref() == setting;
    let token_form = state.token_form.as_ref().filter(|_| mine);
    let which = setting.map(str::to_owned);
    let (status, kind) = match &secret.status {
        TokenStatus::Checking => (tr("Checking…"), PillKind::Neutral),
        TokenStatus::Set => (tr("Set"), PillKind::Verdigris),
        TokenStatus::NotSet => (tr("Not set"), PillKind::Neutral),
        TokenStatus::Locked => (tr("Locked"), PillKind::Copper),
        TokenStatus::NoKeyring => (tr("No keyring"), PillKind::Live),
        TokenStatus::Failed(_) => (tr("Failed"), PillKind::Live),
    };
    let mut head = row![
        text(secret.label.clone()).size(dim::font_ui()),
        overlay::pill(status, kind),
        space::horizontal()
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    // Without a keyring "Set…" stays off; while the field is open it is not needed.
    let edit = match (&secret.status, token_form.is_some()) {
        (_, true) => None,
        (TokenStatus::NoKeyring, false) => Some((tr("Set…"), None)),
        (TokenStatus::Set, false) => Some((tr("Change…"), Some(Msg::TokenEdit(which.clone())))),
        (_, false) => Some((tr("Set…"), Some(Msg::TokenEdit(which.clone())))),
    };
    if let Some((label, on_press)) = edit {
        head = head.push(action_button(label, on_press, ButtonKind::Secondary));
    }
    let mut rows: Vec<Element<'a, Message>> = vec![sub_heading(heading), head.into()];
    match &secret.status {
        TokenStatus::NoKeyring => rows.push(error_hint(SecretError::Unavailable.message())),
        TokenStatus::Failed(error) => rows.push(error_hint(error.clone())),
        TokenStatus::Locked => rows.push(
            row![
                muted(SecretError::Locked.message()),
                space::horizontal(),
                action_button(
                    tr("Unlock"),
                    Some(Msg::TokenUnlock(which.clone())),
                    ButtonKind::Secondary
                )
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .into(),
        ),
        _ => {}
    }
    if let Some(form) = token_form {
        let input = text_input(tr("Token"), form.as_str())
            .id(TOKEN_FIELD)
            .secure(true)
            .on_input(|typed| msg(Msg::TokenInput(SecretText::new(typed))))
            .on_submit(msg(Msg::TokenSave))
            .size(dim::font_ui())
            .padding([path_field_padding_y(), dim::space_l()])
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button_large()));
        let input = focus::control(
            input,
            Spec::text(TOKEN_FIELD.into()),
            dim::radius_button_large(),
        );
        rows.push(input);
        if state.token_error {
            rows.push(error_hint(
                tr("A token is 1 to 4096 visible ASCII characters, without spaces.").to_owned(),
            ));
        }
        rows.push(
            row![
                muted(fill(
                    tr("Sent only to: {hosts}"),
                    &[("hosts", &secret.hosts.join(", "))]
                )),
                space::horizontal(),
                action_button(tr("Cancel"), Some(Msg::TokenCancel), ButtonKind::Secondary),
                action_button(
                    tr("Save in keyring"),
                    Some(Msg::TokenSave),
                    ButtonKind::Primary
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .into(),
        );
    } else if matches!(secret.status, TokenStatus::Set | TokenStatus::Locked) {
        let remove: Element<'a, Message> = if state.confirm_token_remove && mine {
            confirm_row(
                tr("Remove the token from the keyring?"),
                msg(Msg::TokenRemoveCancel),
                tr("Remove token"),
                msg(Msg::TokenRemoveConfirm),
            )
        } else {
            action_button(
                tr("Remove token"),
                Some(Msg::TokenRemove(which)),
                ButtonKind::Secondary,
            )
        };
        rows.push(row![space::horizontal(), remove].into());
    }
    rows
}

/// One line of the action log: time, plugin, right, pane, outcome and count.
pub fn log_line(entry: &Entry) -> String {
    let time = crate::logging::iso_time(entry.time)
        .replace('T', " ")
        .trim_end_matches('Z')
        .to_owned();
    // A request to a repository names what it fetched instead of the right.
    let what = entry.repo.map_or(entry.right.id(), |what| what.id());
    let mut parts = vec![time, entry.plugin.clone(), what.to_owned()];
    if let Some(pane) = entry.pane {
        parts.push(fill(tr("pane {id}"), &[("id", &pane.to_string())]));
    }
    if let Some(net) = &entry.net {
        parts.extend(net.host.clone());
        if let Some(status) = net.status {
            parts.push(status.to_string());
            parts.push(size_text(net.bytes));
        }
        if net.token {
            parts.push(tr("with token").to_owned());
        }
    }
    if let Some(source) = &entry.trusted {
        // `repo.<id>` or `key.<key line>`: the id, or the end of the key.
        let shown = match source.split_once('.') {
            Some(("key", key)) => plugin::repo::short_key(key),
            Some((_, id)) => id.to_owned(),
            None => source.clone(),
        };
        parts.push(fill(
            tr("from trusted source {source}"),
            &[("source", &shown)],
        ));
    }
    parts.push(entry.outcome.label().to_owned());
    if let Some(count) = entry.count {
        parts.push(fill(tr("{count}×"), &[("count", &count.to_string())]));
    }
    parts.join(" · ")
}

/// The size of a response for the log: bytes below 1 KiB, then KiB with one decimal.
fn size_text(bytes: u32) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        crate::i18n::decimal(format!("{:.1} KiB", f64::from(bytes) / 1024.0))
    }
}

fn log_section(state: &State) -> Element<'_, Message> {
    let clear = row![
        space::horizontal(),
        action_button(
            tr("Clear"),
            (!state.data.log.is_empty()).then_some(Msg::ClearLog),
            ButtonKind::Secondary
        )
    ];
    section(
        Some(tr("Activity")),
        vec![log_view(state.data.log.iter(), Some(clear.into()))],
    )
}

/// The explanation, the lines of `entries` in a view of their own that scrolls (the page does
/// not grow with the log) and `below` it.
fn log_view<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    below: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let lines: Vec<Element<'a, Message>> = entries
        .take(LOG_SHOWN)
        .map(|entry| {
            text(log_line(entry))
                .size(dim::font_small())
                .font(fonts::TERMINAL_FONT)
                .wrapping(text::Wrapping::None)
                .into()
        })
        .collect();
    let mut rows: Vec<Element<'a, Message>> = vec![muted(
        tr("What plugins did and what was refused, without any content: no text, no screen, no ssh hosts; network requests with server, status and size. Times in UTC.")
            .to_owned(),
    )];
    if lines.is_empty() {
        rows.push(muted(tr("Nothing yet.").to_owned()));
    } else {
        let list = scrollable(column(lines).spacing(dim::space_xs()))
            .id(LOG_ID)
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style);
        rows.push(container(list).max_height(dim::scaled(LOG_HEIGHT)).into());
    }
    rows.extend(below);
    column(rows).spacing(dim::space_xs()).into()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::plugin::actlog::Outcome;

    #[test]
    fn the_review_says_whether_the_saved_token_stays() {
        let hosts = ["alarms.example.com".to_owned(), "x.test:8443".to_owned()];
        assert_eq!(
            token_text("API token", &hosts, true),
            "Keeps the saved token (“API token”) and sends it only to: alarms.example.com, x.test:8443."
        );
        let new = token_text("API token", &hosts, false);
        assert!(new.contains("You enter it after installing"), "{new}");
        assert!(new.ends_with("alarms.example.com, x.test:8443."), "{new}");
    }

    fn review(trust: Trust) -> ReviewInfo {
        ReviewInfo {
            name: "demo".into(),
            api: 2,
            title: "Demo".into(),
            version: "1.0.0".into(),
            author: "Jane".into(),
            description: "Does things.".into(),
            source: "~/demo.patina-plugin".into(),
            trust,
            installed_version: None,
            rights: vec![
                Right::Palette,
                Right::ScreenRead,
                Right::PaneSend,
                Right::Network,
            ],
            defaults: [Right::Palette].into(),
            hosts: Vec::new(),
            default_hosts: BTreeSet::new(),
            secrets: Vec::new(),
            publishes: Vec::new(),
            reads: Vec::new(),
            default_reads: BTreeSet::new(),
            imported: None,
            repo: None,
            diff: None,
        }
    }

    pub(crate) fn row(name: &str) -> Row {
        Row {
            name: name.into(),
            api: 2,
            title: name.to_uppercase(),
            version: "0.1.0".into(),
            author: "Jane".into(),
            description: "x".into(),
            key: None,
            folder: format!("~/.local/share/patina/plugins/{name}"),
            source: Source::File,
            enabled: true,
            state: RowState::Running,
            requested: vec![Right::Palette, Right::ScreenRead, Right::PaneSend],
            granted: [Right::Palette].into(),
            hosts: Vec::new(),
            approved: BTreeSet::new(),
            secret: None,
            secret_settings: Vec::new(),
            settings: Vec::new(),
            values: Values::default(),
            value_problems: Vec::new(),
            has_settings_file: false,
            publishes: Vec::new(),
            reads: Vec::new(),
            approved_reads: BTreeSet::new(),
            blocked: false,
            update: None,
            panels: Vec::new(),
            footer: None,
        }
    }

    fn with_review(trust: Trust) -> State {
        let mut state = State::default();
        state.set_data(Snapshot {
            available: true,
            review: Some(review(trust)),
            ..Snapshot::default()
        });
        state.review_opened();
        state
    }

    #[test]
    fn the_review_starts_with_the_low_risk_rights_and_never_grants_refused_ones() {
        let mut state = with_review(Trust::NewKey { key: "K".into() });
        assert_eq!(*state.review_rights(), [Right::Palette].into());
        assert_eq!(state.update(Msg::ReviewRight(Right::Network, true)), None);
        assert_eq!(state.update(Msg::ReviewRight(Right::Hosts, true)), None);
        assert_eq!(*state.review_rights(), [Right::Palette].into());
        let _ = state.update(Msg::ReviewRight(Right::ScreenRead, true));
        let _ = state.update(Msg::ReviewRight(Right::Palette, false));
        assert_eq!(
            state.update(Msg::ReviewInstall),
            Some(Request::Install {
                rights: [Right::ScreenRead].into(),
                hosts: BTreeSet::new(),
                reads: BTreeSet::new(),
                acknowledged: false
            })
        );
        assert!(state.form.is_none(), "the list shows after installing");
    }

    fn network_review(default_hosts: &[&str]) -> State {
        let mut state = State::default();
        state.set_data(Snapshot {
            available: true,
            review: Some(ReviewInfo {
                rights: vec![Right::Status, Right::ScreenRead, Right::Network],
                defaults: [Right::Status].into(),
                hosts: vec!["alarms.example.com".into(), "x.test:8443".into()],
                default_hosts: default_hosts.iter().map(|h| (*h).to_owned()).collect(),
                ..review(Trust::Known { key: "K".into() })
            }),
            ..Snapshot::default()
        });
        state.review_opened();
        state
    }

    #[test]
    fn toggled_switches_one_item_and_keeps_the_rest() {
        let set: BTreeSet<u8> = [1, 2].into();
        assert_eq!(toggled(&set, 3, true), [1, 2, 3].into());
        assert_eq!(toggled(&set, 1, false), [2].into());
        assert_eq!(toggled(&set, 2, true), set);
        assert_eq!(toggled(&set, 4, false), set);
    }

    #[test]
    fn servers_are_approved_one_by_one_and_off_at_first() {
        let mut state = network_review(&[]);
        assert!(state.review_hosts().is_empty());
        assert!(!state.review_effective().contains(&Right::Network));
        // Only servers of the manifest.
        assert_eq!(
            state.update(Msg::ReviewHost("evil.example".into(), true)),
            None
        );
        assert!(state.review_hosts().is_empty());
        let _ = state.update(Msg::ReviewHost("x.test:8443".into(), true));
        let _ = state.update(Msg::ReviewRight(Right::ScreenRead, true));
        let effective = state.review_effective();
        assert!(effective.contains(&Right::Network));
        assert!(plugin::powerful(2, &effective), "screen and network");
        assert_eq!(
            state.update(Msg::ReviewInstall),
            Some(Request::Install {
                rights: [Right::Status, Right::ScreenRead].into(),
                hosts: ["x.test:8443".to_owned()].into(),
                reads: BTreeSet::new(),
                acknowledged: false
            })
        );
        // An update keeps what was approved for the installed version; it can be revoked.
        let mut state = network_review(&["alarms.example.com"]);
        assert_eq!(
            *state.review_hosts(),
            ["alarms.example.com".to_owned()].into()
        );
        let _ = state.update(Msg::ReviewHost("alarms.example.com".into(), false));
        assert!(state.review_hosts().is_empty());
        // The details switch servers of the installed plugin.
        let mut state = State::default();
        let mut feed = row("feed");
        feed.hosts = vec!["alarms.example.com".into()];
        state.set_data(Snapshot {
            rows: vec![feed],
            ..Snapshot::default()
        });
        assert_eq!(
            state.update(Msg::Host("feed".into(), "alarms.example.com".into(), true)),
            Some(Request::SetHost(
                "feed".into(),
                "alarms.example.com".into(),
                true
            ))
        );
        assert_eq!(
            state.update(Msg::Host("feed".into(), "evil.example".into(), true)),
            None
        );
        assert_eq!(
            state.update(Msg::Host("feed".into(), "evil.example".into(), false)),
            Some(Request::SetHost(
                "feed".into(),
                "evil.example".into(),
                false
            )),
            "revoking is always allowed"
        );
    }

    fn read(channel: &str, title: Option<&str>) -> ReadRow {
        ReadRow {
            channel: channel.into(),
            publisher: channel.split('.').next().unwrap().into(),
            title: title.map(str::to_owned),
        }
    }

    #[test]
    fn channels_to_read_are_on_at_first_and_switched_one_by_one() {
        let mut state = State::default();
        state.set_data(Snapshot {
            available: true,
            review: Some(ReviewInfo {
                rights: vec![Right::Status, Right::ChannelRead, Right::ChannelPublish],
                defaults: [Right::Status, Right::ChannelRead, Right::ChannelPublish].into(),
                publishes: vec![("hint.seen".into(), "Seen alarms".into())],
                reads: vec![read("feed.alarms", Some("Feed")), read("other.data", None)],
                default_reads: ["feed.alarms".to_owned(), "other.data".to_owned()].into(),
                ..review(Trust::Known { key: "K".into() })
            }),
            ..Snapshot::default()
        });
        state.review_opened();
        assert!(state.review_effective().contains(&Right::ChannelRead));
        // The right to read has no switch of its own; only channels of the manifest.
        assert!(!switchable(Right::ChannelRead) && switchable(Right::ChannelPublish));
        assert_eq!(
            state.update(Msg::ReviewRead("evil.data".into(), true)),
            None
        );
        let _ = state.update(Msg::ReviewRead("other.data".into(), false));
        assert_eq!(
            state.update(Msg::ReviewInstall),
            Some(Request::Install {
                rights: [Right::Status, Right::ChannelRead, Right::ChannelPublish].into(),
                hosts: BTreeSet::new(),
                reads: ["feed.alarms".to_owned()].into(),
                acknowledged: false
            })
        );
        // Without any channel the plugin cannot read.
        let _ = state.update(Msg::ReviewRead("feed.alarms".into(), false));
        let _ = state.update(Msg::ReviewRead("other.data".into(), false));
        assert!(!state.review_effective().contains(&Right::ChannelRead));
        // The details switch the channels of the installed plugin.
        let mut hint = row("hint");
        hint.reads = vec![read("feed.alarms", Some("Feed"))];
        state.set_data(Snapshot {
            rows: vec![hint],
            ..Snapshot::default()
        });
        assert_eq!(
            state.update(Msg::Read("hint".into(), "feed.alarms".into(), false)),
            Some(Request::SetRead("hint".into(), "feed.alarms".into(), false))
        );
        assert_eq!(
            state.update(Msg::Read("hint".into(), "evil.data".into(), true)),
            None
        );
    }

    #[test]
    fn an_imported_plugin_names_what_the_other_device_allowed() {
        let rights = [Right::Palette, Right::ScreenRead, Right::PaneSend];
        assert_eq!(allowed_there(&rights, &BTreeSet::new()), None);
        assert_eq!(
            allowed_there(&rights, &[Right::Hosts].into()),
            None,
            "not asked for"
        );
        let text = allowed_there(&rights, &[Right::PaneSend, Right::ScreenRead].into())
            .expect("two of them");
        // In the order of the manifest.
        let screen = text.find(Right::ScreenRead.label()).expect("screen");
        let send = text.find(Right::PaneSend.label()).expect("send");
        assert!(screen < send, "{text}");
        assert!(!text.contains(Right::Palette.label()), "{text}");
        // Servers and channels: those of the manifest the other device approved, in its order.
        let listed = ["b.example".to_owned(), "a.example".to_owned()];
        assert_eq!(approved_there(&listed, &BTreeSet::new(), "{names}"), None);
        let approved: BTreeSet<String> = ["a.example", "b.example", "c.example"]
            .map(str::to_owned)
            .into();
        assert_eq!(
            approved_there(&listed, &approved, "Servers: {names}").as_deref(),
            Some("Servers: b.example, a.example")
        );
        // The review shows it; nothing is switched on from it.
        let mut info = review(Trust::Unsigned { was_signed: false });
        info.imported = Some(ImportInfo {
            waiting: 2,
            granted: [Right::ScreenRead, Right::PaneSend].into(),
            ..ImportInfo::default()
        });
        let mut state = State::default();
        state.set_data(Snapshot {
            available: true,
            review: Some(info),
            ..Snapshot::default()
        });
        state.review_opened();
        crate::settings_pages::with_all_open(|| drop(view(&state, &Settings::default())));
        assert_eq!(*state.review_rights(), [Right::Palette].into());
    }

    #[test]
    fn an_unsigned_plugin_or_a_changed_key_needs_the_box_ticked() {
        for trust in [
            Trust::Unsigned { was_signed: false },
            Trust::Unsigned { was_signed: true },
            Trust::Changed {
                old: "A".into(),
                new: "B".into(),
            },
        ] {
            let mut state = with_review(trust.clone());
            assert!(!state.may_install(), "{trust:?}");
            assert_eq!(state.update(Msg::ReviewInstall), None);
            let _ = state.update(Msg::ReviewTrust(true));
            assert!(state.may_install());
            assert_eq!(
                state.update(Msg::ReviewInstall),
                Some(Request::Install {
                    rights: [Right::Palette].into(),
                    hosts: BTreeSet::new(),
                    reads: BTreeSet::new(),
                    acknowledged: true
                })
            );
            // The next review asks again.
            let mut state = with_review(trust);
            let _ = state.update(Msg::ReviewTrust(true));
            state.review_opened();
            assert!(!state.may_install());
        }
        let state = with_review(Trust::Known { key: "K".into() });
        assert!(state.may_install());
    }

    #[test]
    fn cancelling_and_loading_send_their_requests() {
        let mut state = with_review(Trust::Unsigned { was_signed: false });
        let _ = state.update(Msg::ReviewTrust(true));
        assert_eq!(state.update(Msg::ReviewCancel), Some(Request::CancelReview));
        assert!(!state.acknowledged);
        let _ = state.update(Msg::Path("  ".into()));
        assert_eq!(state.update(Msg::Load), None);
        assert!(state.path_error.is_some());
        let _ = state.update(Msg::Path("relative/x.patina-plugin".into()));
        assert_eq!(state.update(Msg::Load), None);
        let _ = state.update(Msg::Path("/tmp/x.patina-plugin".into()));
        assert!(state.path_error.is_none());
        assert_eq!(
            state.update(Msg::Load),
            Some(Request::Inspect("/tmp/x.patina-plugin".into()))
        );
    }

    #[test]
    fn removing_asks_on_the_tile_and_deletes_what_is_ticked() {
        let mut state = State::default();
        let mut feed = fields_row();
        feed.secret = Some(SecretRow {
            label: "API token".into(),
            hosts: vec!["alarms.example.com".into()],
            status: TokenStatus::Set,
        });
        state.set_data(Snapshot {
            available: true,
            rows: vec![row("a"), row("b"), feed],
            ..Snapshot::default()
        });
        assert_eq!(state.update(Msg::RemoveConfirm), None, "not asked yet");
        let _ = state.update(Msg::Remove("gone".into()));
        assert_eq!(state.confirm_remove, None, "no such plugin");
        let _ = state.update(Msg::Remove("b".into()));
        assert_eq!(state.confirm_remove.as_deref(), Some("b"));
        let _ = state.update(Msg::RemoveCancel);
        assert_eq!(state.confirm_remove, None);
        // A plugin without settings or tokens leaves nothing behind (no ticks to untick).
        let _ = state.update(Msg::Remove("b".into()));
        let _ = state.update(Msg::RemoveSettings(false));
        let _ = state.update(Msg::RemoveSecrets(false));
        assert_eq!(
            state.update(Msg::RemoveConfirm),
            Some(Request::Remove {
                name: "b".into(),
                settings: true,
                secrets: true,
            })
        );
        assert_eq!(state.confirm_remove, None);
        assert_eq!(
            state.update(Msg::RemoveConfirm),
            None,
            "asked once, answered once"
        );
        // Both ticked at first; each tick goes by itself, and asking again ticks both again.
        for (keep_settings, keep_secrets) in [(false, false), (true, false), (false, true)] {
            let _ = state.update(Msg::Remove("feed".into()));
            if keep_settings {
                let _ = state.update(Msg::RemoveSettings(false));
            }
            if keep_secrets {
                let _ = state.update(Msg::RemoveSecrets(false));
            }
            assert_eq!(
                state.update(Msg::RemoveConfirm),
                Some(Request::Remove {
                    name: "feed".into(),
                    settings: !keep_settings,
                    secrets: !keep_secrets,
                })
            );
        }
        // A question for a plugin that is gone after a reload is dropped.
        let _ = state.update(Msg::Remove("a".into()));
        state.set_data(Snapshot::default());
        assert_eq!(state.confirm_remove, None);
        // Switches and rights go to the application; refused rights are never asked for.
        assert_eq!(
            state.update(Msg::Enabled("a".into(), false)),
            Some(Request::SetEnabled("a".into(), false))
        );
        assert_eq!(
            state.update(Msg::Right("a".into(), Right::PaneSend, true)),
            Some(Request::SetRight("a".into(), Right::PaneSend, true))
        );
        assert_eq!(
            state.update(Msg::Right("a".into(), Right::Files, true)),
            None
        );
        assert_eq!(state.update(Msg::ClearLog), Some(Request::ClearLog));
        assert_eq!(state.update(Msg::OpenDocs), Some(Request::OpenDocs));
    }

    #[test]
    fn the_source_pill_names_where_a_plugin_came_from() {
        assert_eq!(Source::File.label(), "File");
        assert_eq!(Source::Import.label(), "Imported");
        let official = Source::Repo {
            id: plugin::repo::OFFICIAL_ID.into(),
            name: Some(plugin::repo::OFFICIAL_NAME.into()),
        };
        assert_eq!(official.label(), "Official");
        let mine = Source::Repo {
            id: "team".into(),
            name: Some("Team\u{202E} plugins".into()),
        };
        assert_eq!(mine.label(), "Team plugins");
        let removed = Source::Repo {
            id: "team".into(),
            name: None,
        };
        assert_eq!(removed.label(), "Repository removed");
    }

    #[test]
    fn log_lines_hold_no_content() {
        let entry = Entry {
            time: 0,
            plugin: "demo".into(),
            right: Right::PaneSend,
            pane: Some(3),
            outcome: Outcome::Sent,
            count: Some(2),
            net: None,
            repo: None,
            trusted: None,
        };
        assert_eq!(
            log_line(&entry),
            "1970-01-01 00:00:00 · demo · pane.send · pane 3 · sent · 2×"
        );
        let entry = Entry {
            pane: None,
            count: None,
            ..entry
        };
        assert_eq!(
            log_line(&entry),
            "1970-01-01 00:00:00 · demo · pane.send · sent"
        );
        let request = Entry {
            right: Right::Network,
            outcome: Outcome::Ok,
            net: Some(crate::plugin::actlog::NetInfo {
                host: Some("alarms.example.com".into()),
                status: Some(200),
                bytes: 5321,
                token: true,
            }),
            ..entry
        };
        assert_eq!(
            log_line(&request),
            "1970-01-01 00:00:00 · demo · network · alarms.example.com · 200 · 5.2 KiB · with token · done"
        );
        let refused = Entry {
            outcome: Outcome::Refused,
            net: Some(crate::plugin::actlog::NetInfo {
                host: None,
                status: None,
                bytes: 0,
                token: false,
            }),
            ..request
        };
        assert_eq!(
            log_line(&refused),
            "1970-01-01 00:00:00 · demo · network · refused"
        );
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(64 << 10), "64.0 KiB");
    }

    #[test]
    fn a_logged_size_has_a_decimal_comma_in_german() {
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = size_text(1536);
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(german, "1,5 KiB");
    }

    #[test]
    fn paths_and_dropped_files() {
        assert!(is_plugin_file(Path::new("/x/a.patina-plugin")));
        assert!(!is_plugin_file(Path::new("/x/a.tar")));
        assert!(!is_plugin_file(Path::new("/x/patina-plugin")));
        let home = Path::new("/home/a");
        assert_eq!(shown_path(Path::new("/home/a/p/x"), Some(home)), "~/p/x");
        assert_eq!(shown_path(Path::new("/opt/x"), Some(home)), "/opt/x");
        assert_eq!(shown_path(Path::new("/opt/x\u{202E}y"), None), "/opt/xy");
        let mut state = State {
            path_error: Some("x".into()),
            ..State::default()
        };
        state.set_path(Path::new("/d/a.patina-plugin"));
        assert_eq!(state.path, "/d/a.patina-plugin");
        assert!(state.path_error.is_none());
    }

    #[test]
    fn the_page_builds_in_every_state() {
        let _ = crate::view::measure_cell(14.0);
        let settings = Settings::default();
        let mut state = State::default();
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        let mut failed = row("b");
        failed.state = RowState::Failed("broken".into());
        failed.key = Some("RWQ".into());
        let mut suspended = row("c");
        suspended.state = RowState::Suspended;
        suspended.granted = [Right::ScreenRead, Right::PaneSend, Right::Network].into();
        suspended.requested = vec![Right::ScreenRead, Right::PaneSend, Right::Network];
        suspended.hosts = vec!["alarms.example.com".into(), "x.test:8443".into()];
        suspended.approved = ["x.test:8443".to_owned()].into();
        suspended.publishes = vec![("c.alarms".into(), "Open alarms".into())];
        suspended.reads = vec![read("feed.alarms", Some("Feed")), read("other.data", None)];
        suspended.approved_reads = ["feed.alarms".to_owned()].into();
        for trust in [
            Trust::Unsigned { was_signed: true },
            Trust::NewKey { key: "K".into() },
            Trust::Known { key: "K".into() },
            Trust::Changed {
                old: "A".into(),
                new: "B".into(),
            },
        ] {
            state.set_data(Snapshot {
                available: true,
                off: Some(Off::SafeMode),
                rows: vec![row("a"), failed.clone(), suspended.clone()],
                problems: vec!["x: not a plugin folder".into()],
                inspecting: true,
                review: Some(review(trust)),
                review_error: Some("bad".into()),
                log: vec![Entry {
                    time: 0,
                    plugin: "a".into(),
                    right: Right::Palette,
                    pane: None,
                    outcome: Outcome::Ok,
                    count: None,
                    net: None,
                    repo: None,
                    trusted: None,
                }],
                ..Snapshot::default()
            });
            // The list with a question on one tile, and the page of each plugin.
            for name in ["a", "b", "c"] {
                let _ = state.update(Msg::Remove(name.into()));
                crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                let _ = state.update(Msg::OpenSettings(name.into()));
                assert!(state.form.is_some());
                for tab in [Tab::Overview, Tab::Settings, Tab::Rights, Tab::Log] {
                    let _ = state.update(Msg::Tab(tab));
                    crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                }
                let _ = state.update(Msg::CloseSettings);
            }
        }
        let mut review = network_review(&["x.test:8443"]).data.review;
        if let Some(review) = &mut review {
            review.secrets = vec![
                ("API token".into(), vec!["alarms.example.com".into()], false),
                ("Ticket".into(), vec!["x.test:8443".into()], true),
            ];
            review.publishes = vec![("demo.alarms".into(), "Open alarms".into())];
            review.reads = vec![read("feed.alarms", None)];
            review.default_reads = ["feed.alarms".to_owned()].into();
        }
        state.set_data(Snapshot {
            review,
            ..Snapshot::default()
        });
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        // The token row in each state, with its field and questions.
        for status in [
            TokenStatus::Checking,
            TokenStatus::Set,
            TokenStatus::NotSet,
            TokenStatus::Locked,
            TokenStatus::NoKeyring,
            TokenStatus::Failed("broken".into()),
        ] {
            state.set_data(Snapshot {
                rows: vec![token_row(status)],
                ..Snapshot::default()
            });
            for (form, confirm) in [
                (None, false),
                (Some(SecretText::default()), false),
                (None, true),
            ] {
                state.confirm_remove = confirm.then(|| "feed".to_owned());
                crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                let _ = state.update(Msg::OpenSettings("feed".into()));
                state.token_form = form;
                state.confirm_token_remove = confirm;
                crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                let _ = state.update(Msg::CloseSettings);
            }
        }
        state.set_data(Snapshot::default());
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
    }

    #[test]
    fn the_page_builds_under_every_policy() {
        let _ = crate::view::measure_cell(14.0);
        let settings = Settings::default();
        let mut blocked = row("b");
        blocked.blocked = true;
        let mut powerful = row("c");
        powerful.granted = [Right::ScreenRead, Right::Network, Right::ChannelRead].into();
        powerful.requested = vec![Right::ScreenRead, Right::Network, Right::ChannelRead];
        powerful.hosts = vec!["x.test:8443".into()];
        powerful.approved = ["x.test:8443".to_owned()].into();
        powerful.reads = vec![read("feed.alarms", None)];
        powerful.approved_reads = ["feed.alarms".to_owned()].into();
        let listed = policy::Policy {
            plugins: PluginAccess::Listed(vec![policy::AllowedPlugin {
                name: Some("c".into()),
                key: None,
            }]),
            ..policy::Policy::unrestricted()
        };
        let denied = policy::Policy {
            denied_rights: [Right::ScreenRead, Right::ChannelRead].into(),
            servers: Some(Vec::new()),
            ..policy::Policy::unrestricted()
        };
        for current in [policy::Policy::strictest(), listed, denied] {
            policy::set_policy_for_test(current);
            let mut state = State::default();
            for off in [None, Some(Off::Policy)] {
                state.set_data(Snapshot {
                    available: true,
                    off,
                    rows: vec![row("a"), blocked.clone(), powerful.clone()],
                    review: network_review(&["x.test:8443"]).data.review,
                    ..Snapshot::default()
                });
                crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                for name in ["a", "b", "c"] {
                    let _ = state.update(Msg::Remove(name.into()));
                    crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                    let _ = state.update(Msg::OpenSettings(name.into()));
                    assert_eq!(
                        state.form.is_some(),
                        name != "b",
                        "{name}: blocked, no page"
                    );
                    crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                    let _ = state.update(Msg::CloseSettings);
                }
            }
        }
        policy::set_policy_for_test(policy::Policy::unrestricted());
    }

    fn token_row(status: TokenStatus) -> Row {
        let mut feed = row("feed");
        feed.requested = vec![Right::Network, Right::Status];
        feed.hosts = vec!["alarms.example.com".into(), "other.example".into()];
        feed.approved = ["alarms.example.com".to_owned()].into();
        feed.secret = Some(SecretRow {
            label: "API token".into(),
            hosts: vec!["alarms.example.com".into()],
            status,
        });
        feed
    }

    fn token_page(status: TokenStatus) -> State {
        let mut state = State::default();
        state.set_data(Snapshot {
            rows: vec![token_row(status), row("plain")],
            ..Snapshot::default()
        });
        let _ = state.update(Msg::OpenSettings("feed".into()));
        state
    }

    #[test]
    fn a_token_is_typed_checked_and_sent_to_the_keyring_once() {
        let mut state = token_page(TokenStatus::NotSet);
        assert_eq!(state.update(Msg::TokenSave), None, "no field open");
        let _ = state.update(Msg::TokenEdit(None));
        assert_eq!(state.token_form, Some(SecretText::default()));
        // Not a token: the field stays, with a hint.
        let _ = state.update(Msg::TokenInput(SecretText::new("two words".into())));
        assert_eq!(state.update(Msg::TokenSave), None);
        assert!(state.token_error && state.token_form.is_some());
        let _ = state.update(Msg::TokenInput(SecretText::new(" tok3n ".into())));
        assert!(!state.token_error);
        assert_eq!(
            state.update(Msg::TokenSave),
            Some(Request::SetSecret {
                name: "feed".into(),
                setting: None,
                text: SecretText::new(" tok3n ".into())
            })
        );
        assert_eq!(state.token_form, None, "the text is dropped after saving");
        // Cancel drops it too, and so do leaving the page and opening another plugin's page.
        let _ = state.update(Msg::TokenEdit(None));
        let _ = state.update(Msg::TokenInput(SecretText::new("abc".into())));
        let _ = state.update(Msg::TokenCancel);
        assert_eq!(state.token_form, None);
        let _ = state.update(Msg::TokenEdit(None));
        let _ = state.update(Msg::CloseSettings);
        assert_eq!(state.token_form, None);
        assert_eq!(state.update(Msg::TokenEdit(None)), None);
        assert_eq!(state.token_form, None, "no page, no field");
        let _ = state.update(Msg::OpenSettings("feed".into()));
        let _ = state.update(Msg::TokenEdit(None));
        let _ = state.update(Msg::OpenSettings("plain".into()));
        assert_eq!(state.token_form, None);
        // A plugin without a token has no field.
        let _ = state.update(Msg::TokenEdit(None));
        assert_eq!(state.token_form, None);
        assert_eq!(state.update(Msg::TokenUnlock(None)), None);
    }

    #[test]
    fn without_a_keyring_nothing_can_be_typed_and_removing_asks_first() {
        let mut state = token_page(TokenStatus::NoKeyring);
        let _ = state.update(Msg::TokenEdit(None));
        assert_eq!(state.token_form, None, "\"Set…\" is off without a keyring");
        let mut state = token_page(TokenStatus::Set);
        assert_eq!(state.update(Msg::TokenRemoveConfirm), None, "not asked yet");
        let _ = state.update(Msg::TokenRemove(None));
        assert!(state.confirm_token_remove);
        let _ = state.update(Msg::TokenRemoveCancel);
        assert!(!state.confirm_token_remove);
        let _ = state.update(Msg::TokenRemove(None));
        assert_eq!(
            state.update(Msg::TokenRemoveConfirm),
            Some(Request::RemoveSecret {
                name: "feed".into(),
                setting: None,
            })
        );
        assert_eq!(
            state.update(Msg::TokenUnlock(None)),
            Some(Request::UnlockSecret {
                name: "feed".into(),
                setting: None,
            })
        );
    }

    /// A plugin with settings fields of every kind and a secret one.
    fn fields_row() -> Row {
        let manifest = crate::plugin::manifest::parse(
            r#"api = 2
name = "feed"
version = "0.2.0"
author = "Jane"
description = "Alarms."
rights = ["network", "status"]

[network]
hosts = ["alarms.example.com", "tickets.example.com"]

[[setting]]
key = "path"
type = "text"
label = "API path"
default = "/api"
required = true
pattern = "/[a-z/]*"

[[setting]]
key = "min-count"
type = "number"
label = "Show from"
default = 1
min = 0
max = 5

[[setting]]
key = "show-zero"
type = "switch"
label = "Show zero"

[[setting]]
key = "severity"
type = "choice"
label = "Severity"
options = ["minor", "major"]
default = "major"

[[setting]]
key = "hosts"
type = "list"
label = "Hosts"
max_items = 2
pattern = "[a-z0-9.-]+"

[[setting]]
key = "ticket"
type = "secret"
label = "Ticket token"
header = "X-Api-Key"
hosts = ["tickets.example.com"]
"#,
        )
        .unwrap();
        let mut feed = row("feed");
        feed.values = crate::plugin::settings::defaults(&manifest.settings);
        feed.settings = manifest.settings;
        feed.secret_settings = vec![(
            "ticket".into(),
            SecretRow {
                label: "Ticket token".into(),
                hosts: vec!["tickets.example.com".into()],
                status: TokenStatus::NotSet,
            },
        )];
        feed
    }

    fn fields_page() -> State {
        let mut state = State::default();
        state.set_data(Snapshot {
            rows: vec![fields_row(), row("plain")],
            ..Snapshot::default()
        });
        let _ = state.update(Msg::OpenSettings("feed".into()));
        state
    }

    fn edit(state: &mut State, edit: Edit) -> Option<Request> {
        state.update(Msg::Form(edit))
    }

    /// The settings section of the open plugin page, laid out 900 pixels wide: the texts
    /// it shows and its height.
    fn lay_out_settings(state: &State) -> (Vec<String>, f32) {
        use iced::advanced::layout::Limits;
        use iced::advanced::renderer::Headless;
        use iced::advanced::widget::Tree;
        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            iced::Font::DEFAULT,
            iced::Pixels(14.0),
            Some("tiny-skia"),
        ))
        .expect("a renderer without a GPU");
        let row = state.form_row().unwrap();
        crate::present_view::start_recording();
        let mut element = form::settings_section(state, state.form.as_ref().unwrap(), row).unwrap();
        let mut tree = Tree::new(&element);
        let limits = Limits::new(iced::Size::ZERO, iced::Size::new(900.0, f32::INFINITY));
        let node = element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &limits);
        (crate::present_view::take_shown(), node.size().height)
    }

    #[test]
    fn api_4_settings_show_sections_and_units_and_errors_do_not_move_the_page() {
        let manifest = crate::plugin::manifest::parse(
            r#"api = 4
name = "timing"
version = "1.0.0"
author = "Jane"
description = "Waits."
rights = ["status"]

[[setting]]
key = "wait"
type = "number"
label = "Wait"
min = 0
max = 60
default = 5
unit = "s"
section = "Timing"

[[setting]]
key = "retry"
type = "switch"
label = "Retry"
section = "Timing"

[[setting]]
key = "name"
type = "text"
label = "Name"
"#,
        )
        .unwrap();
        let mut timing = row("timing");
        timing.values = crate::plugin::settings::defaults(&manifest.settings);
        timing.settings = manifest.settings;
        let mut state = State::default();
        state.set_data(Snapshot {
            rows: vec![timing],
            ..Snapshot::default()
        });
        let _ = state.update(Msg::OpenSettings("timing".into()));
        let (shown, before) = lay_out_settings(&state);
        for label in ["TIMING", "Wait", "s", "Retry", "Name"] {
            assert!(shown.iter().any(|text| text == label), "{label}: {shown:?}");
        }
        let _ = edit(&mut state, Edit::Number("wait".into(), "99".into()));
        let (shown, after) = lay_out_settings(&state);
        assert!(shown.iter().any(|text| text.contains("60")), "{shown:?}");
        assert_eq!(before, after, "the message takes the line kept for it");
    }

    /// The settings section laid out `width` pixels wide: its height.
    fn settings_height(state: &State, width: f32) -> f32 {
        use iced::advanced::layout::Limits;
        use iced::advanced::renderer::Headless;
        use iced::advanced::widget::Tree;
        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            iced::Font::DEFAULT,
            iced::Pixels(14.0),
            Some("tiny-skia"),
        ))
        .expect("a renderer without a GPU");
        let row = state.form_row().unwrap();
        let mut element = form::settings_section(state, state.form.as_ref().unwrap(), row).unwrap();
        let mut tree = Tree::new(&element);
        let limits = Limits::new(iced::Size::ZERO, iced::Size::new(width, f32::INFINITY));
        element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &limits)
            .size()
            .height
    }

    const FIVE: &str = r#"api = 5
name = "alarms"
version = "1.0.0"
author = "Jane"
description = "Alarms."
rights = ["status", "panel"]

[[panel]]
id = "alarms"
title = "Alarms"

[[setting]]
key = "level"
type = "choice"
label = "From level"
options = ["4", "5", "6", "7", "8"]
option_labels = ["Four", "Five", "Six", "Seven", "Eight"]
option_colors = ["info", "yellow", "orange", "danger", "purple"]
default = "5"
section = "Filter"

[[setting]]
key = "teams"
type = "multi"
label = "Teams"
options = ["ops-day", "ops-night", "db"]
option_labels = ["Day", "Night", "Databases"]
default = ["ops-night"]
section = "Filter"

[[setting]]
key = "wait"
type = "number"
label = "Wait"
min = 0
max = 60
default = 5
section = "Timing"

[[setting]]
key = "retry"
type = "switch"
label = "Retry"
section = "Timing"
"#;

    fn five_page() -> State {
        let manifest = crate::plugin::manifest::parse(FIVE).unwrap();
        let mut alarms = row("alarms");
        alarms.api = 5;
        alarms.requested = manifest.rights.clone();
        alarms.granted = manifest.rights.iter().copied().collect();
        alarms.values = crate::plugin::settings::defaults(&manifest.settings);
        alarms.settings = manifest.settings;
        alarms.panels = vec![("alarms".into(), "Alarms".into())];
        let mut state = State::default();
        state.set_data(Snapshot {
            rows: vec![alarms],
            ..Snapshot::default()
        });
        let _ = state.update(Msg::OpenSettings("alarms".into()));
        state
    }

    #[test]
    fn api_5_settings_have_dots_chips_two_columns_and_a_foot() {
        use crate::plugin::settings::Value;
        let mut state = five_page();
        let (shown, _) = lay_out_settings(&state);
        for label in ["FILTER", "TIMING", "Four", "Eight", "Day", "Databases", "✓"] {
            assert!(shown.iter().any(|text| text == label), "{label}: {shown:?}");
        }
        // The cards of the sections side by side on a wide page, one below the other on a
        // narrow one.
        let wide = settings_height(&state, 900.0);
        let narrow = settings_height(&state, 700.0);
        assert!(narrow > wide + 40.0, "{narrow} vs {wide}");
        // A chip switches its option, kept in the order of the options.
        let _ = edit(&mut state, Edit::Multi("teams".into(), "db".into()));
        let _ = edit(&mut state, Edit::Multi("teams".into(), "ops-day".into()));
        let _ = edit(&mut state, Edit::Multi("teams".into(), "ops-night".into()));
        let _ = edit(&mut state, Edit::Multi("teams".into(), "web".into()));
        let _ = edit(&mut state, Edit::Multi("wait".into(), "db".into()));
        let Some(Request::SaveSettings { values, .. }) = edit(&mut state, Edit::Save) else {
            panic!("saved");
        };
        assert_eq!(
            values.0["teams"],
            Value::List(vec!["ops-day".into(), "db".into()])
        );
        assert_eq!(values.0["wait"], Value::Number(5), "not a multi-select");
        // The head and the foot: the plugin's line, "reset all" while a value differs.
        let mut with_footer = state.data.rows[0].clone();
        with_footer.footer = Some(("last fetch 12:00".into(), crate::plugin::ui::Color::Success));
        state.set_data(Snapshot {
            rows: vec![with_footer],
            ..Snapshot::default()
        });
        state.tab = Tab::Settings;
        let _ = edit(&mut state, Edit::Multi("teams".into(), "db".into()));
        let settings = Settings::default();
        crate::present_view::start_recording();
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        let shown = crate::present_view::take_shown();
        for text in [
            "last fetch 12:00",
            "Changed values are marked",
            "Alarms".to_uppercase().as_str(),
            "0.1.0 · Jane",
        ] {
            assert!(shown.iter().any(|shown| shown == text), "{text}: {shown:?}");
        }
        // "Open sidebar" leads to the app; a sidebar it does not have leads nowhere.
        assert_eq!(
            state.update(Msg::OpenPanel("alarms".into(), "alarms".into())),
            Some(Request::OpenPanel {
                name: "alarms".into(),
                panel: "alarms".into()
            })
        );
        assert_eq!(
            state.update(Msg::OpenPanel("alarms".into(), "other".into())),
            None
        );
    }

    #[test]
    fn the_page_of_a_plugin_checks_every_field_before_it_saves() {
        use crate::plugin::settings::Value;
        use iced::widget::text_editor::{Action, Edit as TextEdit};
        let mut state = fields_page();
        assert!(state.form.is_some());
        let saved = fields_row().values;
        // Nothing changed: nothing to save.
        assert_eq!(edit(&mut state, Edit::Save), None);
        // A text that does not fit the pattern, an empty required one: not saved.
        let _ = edit(&mut state, Edit::Text("path".into(), "api".into()));
        assert_eq!(edit(&mut state, Edit::Save), None);
        let _ = edit(&mut state, Edit::Text("path".into(), String::new()));
        assert_eq!(edit(&mut state, Edit::Save), None);
        let _ = edit(&mut state, Edit::Text("path".into(), "/next".into()));
        // A number field with no number, or one out of range, holds it back too.
        let _ = edit(&mut state, Edit::Number("min-count".into(), "two".into()));
        assert_eq!(edit(&mut state, Edit::Save), None);
        let _ = edit(&mut state, Edit::Number("min-count".into(), "9".into()));
        assert_eq!(edit(&mut state, Edit::Save), None);
        let _ = edit(&mut state, Edit::Number("min-count".into(), " 4 ".into()));
        // "+" never goes past the maximum.
        let _ = edit(&mut state, Edit::Step("min-count".into(), 6));
        let _ = edit(&mut state, Edit::Switch("show-zero".into(), true));
        let _ = edit(&mut state, Edit::Choice("severity".into(), "minor".into()));
        // A list: one entry per line, empty lines and spaces dropped; too many entries refused.
        let paste = |text: &str| {
            Edit::List(
                "hosts".into(),
                Action::Edit(TextEdit::Paste(std::sync::Arc::new(text.to_owned()))),
            )
        };
        let _ = edit(&mut state, paste("a\nb\nc"));
        assert_eq!(edit(&mut state, Edit::Save), None);
        let _ = edit(&mut state, Edit::List("hosts".into(), Action::SelectAll));
        let _ = edit(&mut state, paste(" db-1 \n\ncam-7\n"));
        let request = edit(&mut state, Edit::Save).expect("all valid: saved");
        let expected = Values(
            [
                ("path", Value::Text("/next".into())),
                ("min-count", Value::Number(5)),
                ("show-zero", Value::Switch(true)),
                ("severity", Value::Choice("minor".into())),
                ("hosts", Value::List(vec!["db-1".into(), "cam-7".into()])),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
        );
        assert_eq!(
            request,
            Request::SaveSettings {
                name: "feed".into(),
                values: expected.clone(),
            }
        );
        // Cancel goes back to the saved values, Reset to the defaults (saved only with Save).
        let _ = edit(&mut state, Edit::Cancel);
        assert_eq!(edit(&mut state, Edit::Save), None, "nothing changed");
        let mut changed = fields_row();
        changed.values = expected;
        state.set_data(Snapshot {
            rows: vec![changed],
            ..Snapshot::default()
        });
        let _ = edit(&mut state, Edit::Reset);
        assert_eq!(
            edit(&mut state, Edit::Save),
            Some(Request::SaveSettings {
                name: "feed".into(),
                values: saved,
            })
        );
        // The page shows, and goes when the plugin does.
        let settings = Settings::default();
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        state.set_data(Snapshot::default());
        assert!(state.form.is_none());
    }

    #[test]
    fn the_open_page_of_a_plugin_is_built_again_when_its_fields_change() {
        use crate::plugin::settings::Value;
        use iced::widget::text_editor::{Action, Edit as TextEdit};
        // The installed version has no list field yet.
        let mut old = fields_row();
        old.settings.retain(|def| def.key != "hosts");
        old.values.0.remove("hosts");
        let mut state = State::default();
        state.set_data(Snapshot {
            rows: vec![old.clone()],
            ..Snapshot::default()
        });
        let _ = state.update(Msg::OpenSettings("feed".into()));
        // The same fields again: the page and its edits stay.
        let _ = edit(&mut state, Edit::Number("min-count".into(), "3".into()));
        state.set_data(Snapshot {
            rows: vec![old],
            ..Snapshot::default()
        });
        assert!(edit(&mut state, Edit::Save).is_some(), "the edit stayed");
        // An update adds the list field: the page is built again and the field takes input.
        state.set_data(Snapshot {
            rows: vec![fields_row()],
            ..Snapshot::default()
        });
        let _ = edit(
            &mut state,
            Edit::List(
                "hosts".into(),
                Action::Edit(TextEdit::Paste(std::sync::Arc::new("db-1".to_owned()))),
            ),
        );
        let Some(Request::SaveSettings { values, .. }) = edit(&mut state, Edit::Save) else {
            panic!("the new field is saved");
        };
        assert_eq!(
            values.0.get("hosts"),
            Some(&Value::List(vec!["db-1".into()]))
        );
        assert_eq!(
            values.0.get("min-count"),
            Some(&Value::Number(1)),
            "edits went"
        );
        // Back to the list.
        state.show_list();
        assert!(state.form.is_none());
    }

    #[test]
    fn the_page_of_a_plugin_opens_unless_the_policy_blocks_it_and_has_its_tokens() {
        let mut state = State::default();
        let mut blocked = fields_row();
        blocked.name = "blocked".into();
        blocked.blocked = true;
        state.set_data(Snapshot {
            rows: vec![fields_row(), row("plain"), blocked],
            ..Snapshot::default()
        });
        let _ = state.update(Msg::OpenSettings("blocked".into()));
        assert!(state.form.is_none(), "not allowed by the policy: no page");
        let _ = state.update(Msg::OpenSettings("plain".into()));
        assert!(state.form.is_some(), "no settings: a page with its rights");
        let _ = state.update(Msg::Form(Edit::Save));
        assert_eq!(state.update(Msg::Form(Edit::Save)), None, "nothing to save");
        let _ = state.update(Msg::OpenSettings("feed".into()));
        assert!(state.form.is_some());
        // The token of the secret field: typed on the page, saved in its own slot.
        let _ = state.update(Msg::TokenEdit(None));
        assert_eq!(state.token_form, None, "no [secret] token");
        let _ = state.update(Msg::TokenEdit(Some("ticket".into())));
        let _ = state.update(Msg::TokenInput(SecretText::new("tick3t".into())));
        assert_eq!(
            state.update(Msg::TokenSave),
            Some(Request::SetSecret {
                name: "feed".into(),
                setting: Some("ticket".into()),
                text: SecretText::new("tick3t".into()),
            })
        );
        let _ = state.update(Msg::TokenRemove(Some("ticket".into())));
        assert_eq!(
            state.update(Msg::TokenRemoveConfirm),
            Some(Request::RemoveSecret {
                name: "feed".into(),
                setting: Some("ticket".into()),
            })
        );
        let _ = state.update(Msg::TokenRemove(Some("nope".into())));
        assert!(!state.confirm_token_remove, "no such field");
        // Back shows the list again.
        let _ = state.update(Msg::CloseSettings);
        assert!(state.form.is_none());
        // Removing it takes its settings and tokens.
        let _ = state.update(Msg::Remove("feed".into()));
        assert_eq!(
            state.update(Msg::RemoveConfirm),
            Some(Request::Remove {
                name: "feed".into(),
                settings: true,
                secrets: true,
            })
        );
    }

    /// The keyboard stops of the settings dialog as it is built now (enabled Tab stops).
    fn tab_stops() -> Vec<usize> {
        let slots = focus::slots(focus::Scope::Settings);
        (0..slots.len())
            .filter(|&i| slots[i].tab_stop && slots[i].enabled)
            .collect()
    }

    /// The slots whose press sends `wanted`.
    fn pressing(wanted: impl Fn(&Msg) -> bool) -> Vec<usize> {
        use crate::settings_ui::Message as UiMessage;
        let slots = focus::slots(focus::Scope::Settings);
        (0..slots.len())
            .filter(|&i| {
                matches!(
                    focus::press::<UiMessage>(focus::Scope::Settings, i),
                    Some(UiMessage::Plugins(ref msg)) if wanted(msg)
                )
            })
            .collect()
    }

    #[test]
    fn the_keyboard_reaches_every_tile_and_every_control_of_a_plugin_page() {
        use crate::keymap::Keymap;
        use crate::settings_ui::{Category, Message as UiMessage, State as UiState};
        use iced::keyboard::key::Named;
        use iced::keyboard::{Key, Modifiers};
        let _ = crate::view::measure_cell(14.0);
        let settings = Settings::default();
        let keymap = Keymap::default();
        let mut ui = UiState::with_hosts(crate::settings_hosts::State::with_paths(None, None));
        ui.category = Category::Plugins;
        let mut blocked = row("b");
        blocked.blocked = true;
        let mut tokens = token_row(TokenStatus::Set);
        tokens.name = "d".into();
        ui.plugins.set_data(Snapshot {
            available: true,
            rows: vec![row("a"), blocked, fields_row(), tokens],
            ..Snapshot::default()
        });
        ui.rebuild(&settings, &keymap);
        let slots = focus::slots(focus::Scope::Settings);
        // The heads of the tiles: one group, Up and Down walk them in reading order and skip
        // the blocked one (it has no page); Enter opens the page.
        let heads: Vec<usize> = (0..slots.len())
            .filter(|&i| slots[i].kind == focus::Kind::List)
            .collect();
        assert_eq!(heads.len(), 4);
        assert!(!slots[heads[1]].enabled, "a blocked plugin has no page");
        ui.focus.set(heads[0], &slots);
        let mut walked = Vec::new();
        for _ in 0..3 {
            let _ = ui.key(&Key::Named(Named::ArrowDown), Modifiers::empty());
            walked.push(ui.focus.current().unwrap());
        }
        assert_eq!(walked, [heads[2], heads[3], heads[0]], "wraps");
        let _ = ui.key(&Key::Named(Named::ArrowUp), Modifiers::empty());
        assert_eq!(ui.focus.current(), Some(heads[3]));
        let (message, _) = ui.key(&Key::Named(Named::Enter), Modifiers::empty());
        assert_eq!(
            message,
            Some(UiMessage::Plugins(Msg::OpenSettings("d".into())))
        );
        // Every tile has its switch (locked when blocked), Settings… (off when blocked) and
        // Remove; all of them are Tab stops unless off.
        let remove = pressing(|msg| matches!(msg, Msg::Remove(_)));
        assert_eq!(remove.len(), 4, "Remove stays for a blocked plugin");
        let open = pressing(|msg| matches!(msg, Msg::OpenSettings(_)));
        assert_eq!(open.len(), 6, "three heads and three Settings… buttons");
        let switches = pressing(|msg| matches!(msg, Msg::Enabled(..)));
        assert_eq!(switches.len(), 3, "the blocked one is locked");
        let stops = tab_stops();
        for slot in remove.iter().chain(&open).chain(&switches) {
            assert!(stops.contains(slot), "{slot} is a Tab stop");
        }
        // The question of a tile: the ticks, Cancel and Remove.
        let _ = ui.plugins.update(Msg::Remove("d".into()));
        ui.rebuild(&settings, &keymap);
        assert_eq!(
            pressing(|msg| matches!(msg, Msg::RemoveSecrets(false))).len(),
            1
        );
        assert_eq!(
            pressing(|msg| matches!(msg, Msg::RemoveSettings(_))).len(),
            0
        );
        assert_eq!(pressing(|msg| *msg == Msg::RemoveConfirm).len(), 1);
        // Tab walks every stop of the page in order and wraps, on the list and on the pages.
        for page in [None, Some("feed"), Some("a"), Some("d")] {
            let _ = ui.plugins.update(match page {
                Some(name) => Msg::OpenSettings(name.into()),
                None => Msg::CloseSettings,
            });
            ui.rebuild(&settings, &keymap);
            let stops = tab_stops();
            if page.is_some() {
                // The first stop of the page (after the list of categories).
                let first = stops.iter().find_map(|&i| {
                    match focus::press::<UiMessage>(focus::Scope::Settings, i) {
                        Some(UiMessage::Plugins(msg)) => Some(msg),
                        _ => None,
                    }
                });
                assert_eq!(first, Some(Msg::CloseSettings), "Back first");
            }
            if page == Some("feed") {
                let slots = focus::slots(focus::Scope::Settings);
                let texts = stops
                    .iter()
                    .filter(|&&i| slots[i].kind == focus::Kind::Text)
                    .count();
                assert_eq!(
                    texts, 4,
                    "the settings search, the text, number and list fields"
                );
            }
            ui.focus.reset();
            let mut seen = Vec::new();
            for _ in 0..stops.len() {
                let _ = ui.key(&Key::Named(Named::Tab), Modifiers::empty());
                seen.push(ui.focus.current().unwrap());
                ui.rebuild(&settings, &keymap);
            }
            assert_eq!(seen, stops, "{page:?}");
            let _ = ui.key(&Key::Named(Named::Tab), Modifiers::empty());
            assert_eq!(ui.focus.current(), Some(stops[0]), "wraps");
        }
    }

    fn entry(name: &str, rights: Vec<Right>) -> IndexEntry {
        IndexEntry {
            name: name.into(),
            version: "0.2.0".into(),
            title: name.to_uppercase(),
            title_de: None,
            description: format!("{name} does things."),
            description_de: None,
            author: "Team".into(),
            api: 2,
            rights,
            unknown_rights: false,
            network: Vec::new(),
            min_patina: "0.12.0".into(),
            file: format!("files/{name}-0.2.0.patina-plugin"),
            size: 10,
            sha256: "0".repeat(64),
            key: "RWQ".into(),
        }
    }

    fn available(repo: &str, name: &str, offer: Offer, elsewhere: bool) -> AvailableRow {
        AvailableRow {
            repo: repo.into(),
            repo_name: repo.to_uppercase(),
            entry: entry(
                name,
                vec![Right::Status, Right::ScreenRead, Right::PaneSend],
            ),
            title: name.to_uppercase(),
            description: format!("{name} does things."),
            offer,
            elsewhere,
            allowed: true,
        }
    }

    fn repo_row(id: &str, origin: RepoOrigin, state: RepoState) -> RepoRow {
        RepoRow {
            id: id.into(),
            name: id.to_uppercase(),
            url: format!("https://plugins.example.com/{id}/"),
            key: "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3".into(),
            origin,
            enabled: true,
            state,
        }
    }

    /// A page with every kind of repository and offer.
    fn repos_page() -> State {
        use crate::plugin::repo::RepoError;
        let mut state = State::default();
        let mut updatable = row("feed");
        updatable.source = Source::Repo {
            id: "team".into(),
            name: Some("Team".into()),
        };
        updatable.update = Some("0.3.0".into());
        let mut blocked = available("team", "nope", Offer::Install, false);
        blocked.allowed = false;
        state.set_data(Snapshot {
            available: true,
            rows: vec![updatable, row("plain")],
            repos: vec![
                repo_row("official", RepoOrigin::Official, RepoState::NotFetched),
                repo_row(
                    "company",
                    RepoOrigin::Policy,
                    RepoState::Fetched {
                        at: 1_700_000_000,
                        plugins: 3,
                        skipped: 1,
                    },
                ),
                repo_row(
                    "team",
                    RepoOrigin::User,
                    RepoState::Failed(RepoError::KeyChanged),
                ),
                repo_row("old", RepoOrigin::User, RepoState::Blocked("No.".into())),
                repo_row(
                    "slow",
                    RepoOrigin::User,
                    RepoState::Failed(RepoError::Timeout),
                ),
            ],
            plugins: vec![
                available("company", "alpha", Offer::Install, false),
                available(
                    "team",
                    "feed",
                    Offer::Update {
                        from: "0.1.0".into(),
                    },
                    false,
                ),
                available("team", "plain", Offer::Installed, true),
                available("team", "same", Offer::Installed, false),
                available(
                    "team",
                    "older",
                    Offer::Older {
                        installed: "1.0.0".into(),
                    },
                    false,
                ),
                available("team", "future", Offer::NeedsPatina("9.0.0".into()), false),
                available("team", "newer", Offer::NeedsNewer, false),
                available("team", "odd", Offer::Replace { from: "dev".into() }, false),
                blocked,
            ],
            ..Snapshot::default()
        });
        state
    }

    #[test]
    fn the_repositories_are_fetched_added_and_removed_only_on_request() {
        let mut state = repos_page();
        assert_eq!(state.update(Msg::Fetch), Some(Request::Fetch));
        state.data.fetching = true;
        assert_eq!(state.update(Msg::Fetch), None, "one fetch at a time");
        assert_eq!(
            state.update(Msg::CheckDaily(true)),
            Some(Request::SetCheckDaily(true))
        );
        assert_eq!(
            state.update(Msg::RepoEnabled("official".into(), false)),
            Some(Request::SetRepoEnabled("official".into(), false))
        );
        assert_eq!(
            state.update(Msg::RepoEnabled("company".into(), false)),
            None,
            "a repository of the system policy stays on"
        );
        // Only the user's repositories can be removed, after the question.
        let _ = state.update(Msg::RepoRemove("official".into()));
        assert_eq!(state.confirm_repo_remove, None);
        let _ = state.update(Msg::RepoRemove("team".into()));
        let _ = state.update(Msg::RepoRemoveCancel);
        assert_eq!(state.update(Msg::RepoRemoveConfirm), None);
        let _ = state.update(Msg::RepoRemove("team".into()));
        // Not while a fetch runs: the question stays open until it is done.
        assert_eq!(state.update(Msg::RepoRemoveConfirm), None);
        assert_eq!(state.confirm_repo_remove.as_deref(), Some("team"));
        state.data.fetching = false;
        assert_eq!(
            state.update(Msg::RepoRemoveConfirm),
            Some(Request::RemoveRepo("team".into()))
        );
        // Adding: "Check" first, then "Add" pins the key it found.
        assert_eq!(state.update(Msg::AddOpen), Some(Request::ClearProbe));
        let _ = state.update(Msg::AddUrl("http://plugins.example.com/".into()));
        assert_eq!(state.update(Msg::AddCheck), None);
        assert!(state.add.as_ref().unwrap().error.is_some());
        let _ = state.update(Msg::AddUrl("https://plugins.example.com/new".into()));
        assert_eq!(state.update(Msg::AddConfirm), None, "not checked yet");
        assert_eq!(
            state.update(Msg::AddCheck),
            Some(Request::ProbeRepo {
                url: "https://plugins.example.com/new/".into(),
                key: None
            })
        );
        let probe = Probe {
            key: "RWQkey".into(),
            name: "New list".into(),
            plugins: 2,
        };
        state.data.probe = Some(Ok(probe.clone()));
        let settings = Settings::default();
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
        assert_eq!(
            state.update(Msg::AddConfirm),
            Some(Request::AddRepo {
                name: "New list".into(),
                url: "https://plugins.example.com/new/".into(),
                key: "RWQkey".into(),
            })
        );
        assert!(state.add.is_none());
        // A changed address needs a new check.
        let _ = state.update(Msg::AddOpen);
        let _ = state.update(Msg::AddName("Mine".into()));
        let _ = state.update(Msg::AddUrl("https://plugins.example.com/new".into()));
        let _ = state.update(Msg::AddCheck);
        state.data.probe = Some(Ok(probe));
        assert_eq!(
            state.update(Msg::AddUrl("https://plugins.example.com/other".into())),
            Some(Request::ClearProbe)
        );
        state.data.probe = None;
        assert_eq!(state.update(Msg::AddConfirm), None);
        assert_eq!(state.update(Msg::AddCancel), Some(Request::ClearProbe));
        assert!(state.add.is_none());
        // Users may not add repositories: no form.
        let mut policy = policy::Policy::unrestricted();
        policy.repos.user_repos = false;
        policy::set_policy_for_test(policy);
        assert_eq!(state.update(Msg::AddOpen), None);
        policy::set_policy_for_test(policy::Policy::unrestricted());
    }

    #[test]
    fn the_available_plugins_are_searched_filtered_and_installed_through_the_review() {
        let mut state = repos_page();
        let names = |state: &State| -> Vec<String> {
            repos::matching(state)
                .iter()
                .map(|row| row.entry.name.clone())
                .collect()
        };
        assert_eq!(names(&state).len(), 9);
        let _ = state.update(Msg::Search(" ALP ".into()));
        assert_eq!(names(&state), ["alpha"]);
        let _ = state.update(Msg::Search("team".into()));
        assert_eq!(names(&state).len(), 9, "the author matches too");
        let _ = state.update(Msg::Search(String::new()));
        let _ = state.update(Msg::RepoFilter(Some("company".into())));
        assert_eq!(names(&state), ["alpha"]);
        let _ = state.update(Msg::RepoFilter(None));
        let install = |state: &mut State, repo: &str, name: &str| {
            state.update(Msg::InstallFromRepo {
                repo: repo.into(),
                name: name.into(),
            })
        };
        for (repo, name, offered) in [
            ("company", "alpha", true),
            ("team", "feed", true),
            ("team", "plain", true),
            ("team", "odd", true),
            ("team", "same", false),
            ("team", "older", false),
            ("team", "future", false),
            ("team", "newer", false),
            ("team", "nope", false),
            ("company", "feed", false),
        ] {
            let request = install(&mut state, repo, name);
            assert_eq!(request.is_some(), offered, "{repo}/{name}");
        }
        state.data.inspecting = true;
        assert_eq!(
            install(&mut state, "company", "alpha"),
            None,
            "one review at a time"
        );
        // A filter for a repository that went away is dropped.
        let _ = state.update(Msg::RepoFilter(Some("old".into())));
        state.set_data(Snapshot::default());
        assert_eq!(state.repo_filter, None);
    }

    #[test]
    fn the_repository_parts_build_in_every_state_and_under_every_policy() {
        use crate::plugin::repo::RepoError;
        let _ = crate::view::measure_cell(14.0);
        let settings = Settings::default();
        let mut state = repos_page();
        let mut review = review(Trust::Known { key: "K".into() });
        review.repo = Some("Team".into());
        review.diff = Some(RightsDiff {
            added: vec![Right::Network],
            removed: vec![Right::Palette],
            added_hosts: vec!["alarms.example.com".into()],
            removed_hosts: vec!["old.example".into()],
            added_reads: vec!["feed.alarms".into()],
            added_secrets: vec!["Ticket".into()],
            settings_changed: true,
        });
        state.data.review = Some(review);
        state.data.repo_error = Some("broken".into());
        for current in [
            policy::Policy::unrestricted(),
            policy::Policy::strictest(),
            policy::Policy {
                repos: policy::RepoPolicy {
                    user_repos: false,
                    ..policy::RepoPolicy::unrestricted()
                },
                ..policy::Policy::unrestricted()
            },
        ] {
            policy::set_policy_for_test(current);
            for probe in [
                None,
                Some(Ok(Probe {
                    key: "RWQkey".into(),
                    name: "New".into(),
                    plugins: 1,
                })),
                Some(Err(RepoError::KeyMismatch.message())),
            ] {
                state.data.probe = probe;
                for add in [None, Some(repos::AddForm::default())] {
                    state.add = add.map(|mut form| {
                        form.checked = Some("https://x.example/".into());
                        form.error = Some("bad".into());
                        form
                    });
                    state.confirm_repo_remove = Some("team".into());
                    crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                }
            }
            // More plugins than are shown; none fits the search; no list yet.
            let many: Vec<AvailableRow> = (0..repos::SHOWN_MAX + 3)
                .map(|i| available("team", &format!("p{i}"), Offer::Install, false))
                .collect();
            let mut big = state.clone();
            big.data.plugins = many;
            crate::settings_pages::with_all_open(|| drop(view(&big, &settings)));
            big.search = "nothing like it".into();
            crate::settings_pages::with_all_open(|| drop(view(&big, &settings)));
            big.data.plugins.clear();
            big.data.fetching = true;
            crate::settings_pages::with_all_open(|| drop(view(&big, &settings)));
        }
        policy::set_policy_for_test(policy::Policy::unrestricted());
    }

    #[test]
    fn a_repository_request_is_a_log_line_of_its_own() {
        let entry = Entry {
            time: 0,
            plugin: "team".into(),
            right: Right::Network,
            pane: None,
            outcome: Outcome::Ok,
            count: None,
            net: Some(crate::plugin::actlog::NetInfo {
                host: Some("plugins.example.com".into()),
                status: Some(200),
                bytes: 2048,
                token: false,
            }),
            repo: Some(crate::plugin::actlog::RepoWhat::Index),
            trusted: None,
        };
        assert_eq!(
            log_line(&entry),
            "1970-01-01 00:00:00 · team · repo.index · plugins.example.com · 200 · 2.0 KiB · done"
        );
    }

    #[test]
    fn the_keyboard_reaches_the_repositories_and_the_available_plugins() {
        use crate::keymap::Keymap;
        use crate::settings_ui::{Category, State as UiState};
        let _ = crate::view::measure_cell(14.0);
        let settings = Settings::default();
        let keymap = Keymap::default();
        let mut ui = UiState::with_hosts(crate::settings_hosts::State::with_paths(None, None));
        ui.category = Category::Plugins;
        ui.plugins = repos_page();
        ui.rebuild(&settings, &keymap);
        // Something sends it, and every control that does is a Tab stop.
        let reachable = |wanted: &dyn Fn(&Msg) -> bool| {
            let stops = tab_stops();
            let slots = pressing(wanted);
            !slots.is_empty() && slots.iter().all(|slot| stops.contains(slot))
        };
        let stops = tab_stops();
        assert!(reachable(&|msg| *msg == Msg::Fetch));
        assert!(reachable(&|msg| matches!(msg, Msg::CheckDaily(_))));
        assert!(reachable(&|msg| *msg == Msg::AddOpen));
        assert_eq!(
            pressing(|msg| matches!(msg, Msg::RepoEnabled(..))).len(),
            3,
            "official, team and slow (the policy's and the blocked one are locked)"
        );
        assert_eq!(pressing(|msg| matches!(msg, Msg::RepoRemove(_))).len(), 3);
        // Install, Update, Replace (twice) and the tile's "Update to".
        assert_eq!(
            pressing(|msg| matches!(msg, Msg::InstallFromRepo { .. })).len(),
            5
        );
        assert!(reachable(&|msg| matches!(msg, Msg::InstallFromRepo { .. })));
        let slots = focus::slots(focus::Scope::Settings);
        let texts: Vec<_> = stops
            .iter()
            .filter(|&&i| slots[i].kind == focus::Kind::Text)
            .collect();
        assert_eq!(
            texts.len(),
            3,
            "the settings search, the search field and the path field"
        );
        // The form: its three fields, Cancel and Check.
        let _ = ui.plugins.update(Msg::AddOpen);
        ui.rebuild(&settings, &keymap);
        let stops = tab_stops();
        let slots = focus::slots(focus::Scope::Settings);
        let texts = stops
            .iter()
            .filter(|&&i| slots[i].kind == focus::Kind::Text)
            .count();
        assert_eq!(
            texts, 6,
            "settings search, search, name, address, key, path"
        );
        assert!(reachable(&|msg| *msg == Msg::AddCheck));
        assert!(reachable(&|msg| *msg == Msg::AddCancel));
    }

    fn log_entry(plugin: &str, time: u64) -> Entry {
        Entry {
            time,
            plugin: plugin.into(),
            right: Right::Palette,
            pane: None,
            outcome: Outcome::Ok,
            count: None,
            net: None,
            repo: None,
            trusted: None,
        }
    }

    #[test]
    fn a_file_and_the_repositories_come_first_and_the_log_scrolls_in_its_own_view() {
        let settings = Settings::default();
        let mut state = repos_page();
        let mut data = state.data.clone();
        data.log = (0..LOG_SHOWN as u64)
            .map(|time| log_entry("feed", time))
            .collect();
        state.set_data(data);
        crate::present_view::start_recording();
        drop(view(&state, &settings));
        let shown = crate::present_view::take_shown();
        let at = |wanted: &str| {
            shown
                .iter()
                .position(|text| text.eq_ignore_ascii_case(wanted))
                .unwrap_or_else(|| panic!("{wanted} in {shown:?}"))
        };
        assert!(at(tr("Install from file")) < at(tr("Repositories")));
        assert!(at(tr("Repositories")) < at("FEED"), "before the tiles");
        assert!(at("FEED") < at(tr("Activity")));
        // The page is as high with 200 lines of log as with 3: the log scrolls by itself.
        let renderer = crate::plugin_panel_app::tests::renderer();
        let limits = iced::advanced::layout::Limits::new(
            iced::Size::ZERO,
            iced::Size::new(900.0, 100_000.0),
        );
        let laid_out = |state: &State| {
            let mut element = view(state, &settings);
            crate::plugin_panel_app::tests::Scrollables::of(&mut element, &renderer, limits)
        };
        let (found, long) = laid_out(&state);
        let (height, content) = found.get(LOG_ID).expect("the log scrolls");
        assert!(content > height, "{height} for {content}");
        assert!(height <= dim::scaled(LOG_HEIGHT) + 0.5);
        let mut short = state.clone();
        let mut data = short.data.clone();
        data.log.truncate(20);
        short.set_data(data);
        let (_, page) = laid_out(&short);
        assert_eq!(long.height, page.height);
    }

    #[test]
    fn why_a_plugin_does_not_run_shows_on_every_tab_of_its_page() {
        let settings = Settings::default();
        let mut failed = fields_row();
        failed.state = RowState::Failed("broken".into());
        let mut suspended = row("halted");
        suspended.state = RowState::Suspended;
        let mut blocked = row("banned");
        blocked.blocked = true;
        let mut state = State::default();
        state.set_data(Snapshot {
            rows: vec![failed, suspended],
            ..Snapshot::default()
        });
        let shown = |state: &State| {
            crate::present_view::start_recording();
            drop(view(state, &settings));
            crate::present_view::take_shown()
        };
        let hints = [
            (
                "feed",
                fill(tr("Could not be loaded: {error}"), &[("error", "broken")]),
            ),
            (
                "halted",
                tr("Stopped after repeated errors. Switch it off and on again to restart it.")
                    .to_owned(),
            ),
        ];
        for (name, hint) in hints {
            let _ = state.update(Msg::OpenSettings(name.into()));
            for tab in [Tab::Overview, Tab::Settings, Tab::Rights, Tab::Log] {
                let _ = state.update(Msg::Tab(tab));
                let texts = shown(&state);
                let count = texts.iter().filter(|text| **text == hint).count();
                assert_eq!(count, 1, "{name} on {tab:?}: {texts:?}");
            }
        }
        // A plugin the policy does not allow has no page; its tile says why.
        state.set_data(Snapshot {
            rows: vec![blocked],
            ..Snapshot::default()
        });
        let _ = state.update(Msg::CloseSettings);
        let _ = state.update(Msg::OpenSettings("banned".into()));
        assert!(state.form.is_none());
    }

    #[test]
    fn asking_for_the_open_page_again_keeps_what_was_typed() {
        let mut state = State::default();
        state.set_data(Snapshot {
            rows: vec![fields_row()],
            ..Snapshot::default()
        });
        let _ = state.update(Msg::OpenSettings("feed".into()));
        let _ = edit(&mut state, Edit::Number("min-count".into(), "4".into()));
        let typed = state.form.clone();
        let _ = state.update(Msg::Tab(Tab::Rights));
        // The plugin's sidebar asks for its page (`open_settings`) while it is open.
        let _ = state.update(Msg::OpenSettings("feed".into()));
        assert_eq!(state.form, typed, "not saved yet, and not lost");
        assert_eq!(state.tab, Tab::Settings);
    }

    #[test]
    fn the_page_of_a_plugin_has_tabs_and_shows_only_its_own_log() {
        let settings = Settings::default();
        let mut state = State::default();
        state.set_data(Snapshot {
            available: true,
            rows: vec![row("a"), fields_row()],
            log: vec![
                log_entry("a", 0),
                log_entry("feed", 60),
                log_entry("a", 120),
            ],
            ..Snapshot::default()
        });
        // "Settings…" leads to the settings of a plugin that has some, else to its overview.
        let _ = state.update(Msg::OpenSettings("a".into()));
        assert_eq!(state.tab, Tab::Overview);
        let _ = state.update(Msg::OpenSettings("feed".into()));
        assert_eq!(state.tab, Tab::Settings);
        let shown = |state: &State| {
            crate::present_view::start_recording();
            drop(view(state, &settings));
            crate::present_view::take_shown()
        };
        for (tab, title) in [
            (Tab::Overview, tr("About")),
            (Tab::Settings, tr("Settings")),
            (Tab::Rights, tr("What it may do")),
            (Tab::Log, tr("Log")),
        ] {
            let _ = state.update(Msg::Tab(tab));
            let texts = shown(&state);
            let sections = [tr("About"), tr("What it may do")];
            for other in sections.iter().filter(|other| **other != title) {
                assert!(
                    !texts.iter().any(|text| text.eq_ignore_ascii_case(other)),
                    "{other} on {tab:?}"
                );
            }
            assert!(
                texts
                    .iter()
                    .filter(|text| text.eq_ignore_ascii_case(title))
                    .count()
                    >= 1,
                "{title} on {tab:?}"
            );
        }
        // The Log tab of "feed": its line, not those of "a".
        let texts = shown(&state);
        let lines: Vec<_> = texts
            .iter()
            .filter(|text| text.starts_with("1970"))
            .collect();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("feed"));
        // A tab closes an open token field.
        state.token_form = Some(SecretText::default());
        let _ = state.update(Msg::Tab(Tab::Overview));
        assert!(state.token_form.is_none());
    }
}
