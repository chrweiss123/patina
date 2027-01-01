// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Plugins" page of the settings dialog: the master switch, installing a plugin from a
//! file after a review of what it asks for, and the installed plugins (switch, rights, servers,
//! remove).
//!
//! The page never touches files or the runtime. It shows what the application keeps up to date
//! (`State::rows`, the review), and what the user decides leaves as a [`Request`] through
//! `settings_ui::Outcome::Plugins`. A plugin that is not signed or whose signing key changed can
//! only be installed after the user ticks a box that says they trust it (the application checks
//! that again).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use iced::widget::{column, row};
use iced::{Alignment, Element, Length};

use crate::config::Settings;
use crate::i18n::{fill, tr};
use crate::plugin::install::{Consent, Need, Review};
use crate::plugin::net::NetSchema;
use crate::plugin::repo::{self, IndexEntry, Offer};
use crate::plugin::sources::{self, RepoUrl};
use crate::plugin::trust::Trust;
use crate::present_view::text;
use crate::settings_pages::{
    button_of, confirm_row, error_hint, field, field_button, locked_value, muted, note_hint,
    path_row, section, setting, switch, switch_with, tick,
};
use crate::settings_ui::{Change, Message};
use crate::theme::{dim, ButtonKind};

/// The id of the path field.
pub const PATH_FIELD: &str = "plugins-path";
/// The ids of the fields of a new repository.
pub const REPO_NAME_FIELD: &str = "plugins-repo-name";
pub const REPO_URL_FIELD: &str = "plugins-repo-url";
pub const REPO_KEY_FIELD: &str = "plugins-repo-key";
/// The file name ending of plugin files (a dropped file must have it).
pub const EXTENSION: &str = "patina-plugin";
/// The plugin documentation.
pub const DOCS_URL: &str = "https://chrweiss123.github.io/patina/docs/plugins/";

/// What the user wants done; the application does it (`App::plugin_request`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Read and check this plugin file for the install review.
    Inspect(PathBuf),
    /// Install the reviewed plugin with these rights and approved servers (`name=host[:port]`).
    /// `accept`: the user ticked "I trust this plugin" (needed when it is not signed or its key
    /// changed).
    Install {
        granted: BTreeSet<String>,
        targets: BTreeSet<String>,
        accept: bool,
        /// Also trust the signing key from now on (see `plugin/sources.rs`).
        trust_key: bool,
    },
    SetEnabled(String, bool),
    /// The user pressed a button on a plugin's settings page (the key in the schema).
    Press(String),
    /// The rights and servers the user keeps for an installed plugin.
    SetConsent {
        id: String,
        granted: BTreeSet<String>,
        targets: BTreeSet<String>,
    },
    Remove(String),
    /// Add a repository (`url` as `RepoUrl` writes it, `key` a fingerprint; the application
    /// checks both again, and the system policy).
    RepoAdd {
        name: String,
        url: String,
        key: String,
    },
    /// Remove a repository of the user's (by id).
    RepoRemove(String),
    /// Switch one of the choices of a repository (by id) on or off.
    RepoFlag {
        id: String,
        flag: RepoFlag,
        on: bool,
    },
    /// Stop trusting a signing key (a fingerprint).
    KeyForget(String),
    /// Fetch the list of a repository (by id).
    RepoFetch(String),
    /// Download a plugin a list offers (repository id, plugin id) for the install review.
    RepoGet {
        repo: String,
        plugin: String,
    },
    OpenDocs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Path(String),
    Load,
    ReviewRight(String, bool),
    ReviewTarget(String, bool),
    ReviewAccept(bool),
    ReviewInstall,
    ReviewCancel,
    Enabled(String, bool),
    /// "Rights" on a plugin: shows or hides what it may do.
    Details(String),
    Right(String, String, bool),
    Target(String, String, bool),
    Remove(String),
    RemoveConfirm,
    RemoveCancel,
    RepoName(String),
    RepoUrl(String),
    RepoKey(String),
    RepoAdd,
    RepoRemove(String),
    /// A choice of a repository: use it, look at it daily, trust it.
    RepoFlag(String, RepoFlag, bool),
    /// Stop trusting a signing key.
    KeyForget(String),
    /// The review: also trust the signing key.
    ReviewTrustKey(bool),
    RepoRemoveConfirm,
    RepoRemoveCancel,
    RepoFetch(String),
    RepoGet(String, String),
    OpenDocs,
}

/// The choices the user makes per repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoFlag {
    /// The repository is used at all (a user repository only).
    Enabled,
    /// Its list is looked at once a day, without a click. Off until the user switches it on.
    Daily,
    /// Its plugins install and update without the review (when they ask for nothing risky
    /// that is new). Off until the user switches it on; bound to the pinned key.
    Trusted,
}

/// A trusted signing key as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRow {
    pub key: String,
    pub label: String,
}

/// What the page knows of the repositories: each one, and the signing keys that are trusted.
/// It reads as the list of the repositories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoData {
    pub rows: Vec<RepoRow>,
    pub keys: Vec<KeyRow>,
}

impl std::ops::Deref for RepoData {
    type Target = [RepoRow];

    fn deref(&self) -> &[RepoRow] {
        &self.rows
    }
}

impl From<Vec<RepoRow>> for RepoData {
    fn from(rows: Vec<RepoRow>) -> Self {
        RepoData {
            rows,
            keys: Vec::new(),
        }
    }
}

/// A repository as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoRow {
    pub id: String,
    pub name: String,
    pub url: String,
    /// The pinned fingerprint.
    pub key: String,
    /// Set by the system policy: cannot be removed or changed.
    pub policy: bool,
    /// Why the system policy does not allow it now.
    pub blocked: Option<String>,
    pub enabled: bool,
    /// Looked at once a day (the user's choice).
    pub daily: bool,
    /// Trusted: its plugins install and update without the review (the user's choice, still
    /// bound to the pinned key; `false` while the policy does not allow it).
    pub trusted: bool,
    /// The system policy lets the user trust this repository.
    pub trust_allowed: bool,
}

impl RepoRow {
    /// Whether its list may be fetched (and its plugins downloaded).
    fn usable(&self) -> bool {
        self.blocked.is_none() && self.enabled
    }
}

/// What the system policy holds of the repositories.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RepoLocks {
    /// No repository may be used.
    pub repos: bool,
    /// The user may add none of their own.
    pub user: bool,
    /// No repository or key may be trusted.
    pub trust_locked: bool,
}

/// A list fetched from a repository: verified, newest accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    /// The repository's id.
    pub repo: String,
    /// The name the list gives itself.
    pub name: String,
    pub entries: Vec<IndexEntry>,
}

/// Where an installed plugin stands, as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowState {
    /// Switched off (its own switch, or all plugins are off).
    Off,
    Running,
    Loading,
    /// Could not be loaded or stopped after errors; the reason.
    Failed(String),
}

/// An installed plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The plugin's id.
    pub name: String,
    pub title: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// The signing key (a fingerprint), if signed.
    pub key: Option<String>,
    pub enabled: bool,
    pub state: RowState,
    /// The rights the manifest asks for with the reason each gives, in its order.
    pub asked: Vec<(String, String)>,
    pub granted: BTreeSet<String>,
    /// The servers the manifest declares (`name=host[:port]`).
    pub targets: Vec<String>,
    pub approved: BTreeSet<String>,
}

/// A package waiting for the user's decision.
#[derive(Clone, Debug)]
struct Reviewing {
    review: Review,
    granted: BTreeSet<String>,
    targets: BTreeSet<String>,
    accept: bool,
    /// Also trust the signing key (only offered for a package from a repository).
    trust_key: bool,
}

#[derive(Debug, Default)]
pub struct State {
    pub rows: Vec<Row>,
    /// Folders of the plugins that could not be read, with the reason.
    pub problems: Vec<String>,
    path: String,
    review: Option<Reviewing>,
    /// The plugin whose rights are shown.
    open: Option<String>,
    removing: Option<String>,
    /// The last thing that went wrong or worked (text, is an error).
    pub note: Option<(String, bool)>,
    /// The repositories (the policy's and the user's); `repos_loaded` once they were read.
    pub repos: Vec<RepoRow>,
    /// The signing keys trusted for the plugins of repositories.
    pub keys: Vec<KeyRow>,
    pub repos_loaded: bool,
    pub locks: RepoLocks,
    /// The last thing that went wrong or worked with the repositories.
    pub repo_note: Option<(String, bool)>,
    /// The lists fetched in this window (nothing is fetched before the user asks).
    lists: Vec<Listing>,
    repo_name: String,
    repo_url: String,
    repo_key: String,
    repo_removing: Option<String>,
    /// A repository request is under way: no second one starts.
    busy: bool,
    /// The repository the package under review came from (its name).
    from: Option<String>,
}

impl State {
    pub fn set_path(&mut self, path: &Path) {
        self.path = path.display().to_string();
    }

    /// A package read and checked: the review opens with the defaults (a new plugin starts with
    /// nothing granted, an update with what was granted).
    pub fn set_review(&mut self, review: Review) {
        let (granted, targets) = match (&review.need, &review.previous) {
            (Need::Fresh, _) | (_, None) => (BTreeSet::new(), BTreeSet::new()),
            (_, Some(c)) => (c.granted.clone(), c.targets.clone()),
        };
        self.note = None;
        self.repo_note = None;
        self.review = Some(Reviewing {
            review,
            granted,
            targets,
            accept: false,
            trust_key: false,
        });
    }

    pub fn show_list(&mut self) {
        self.review = None;
        self.from = None;
    }

    /// The repositories as they stand now.
    pub fn set_repos(&mut self, data: impl Into<RepoData>) {
        let data = data.into();
        self.repos = data.rows;
        self.keys = data.keys;
        self.repos_loaded = true;
        self.lists
            .retain(|l| self.repos.iter().any(|r| r.id == l.repo));
    }

    /// A list that was fetched and verified replaces the earlier one of its repository.
    pub fn set_listing(&mut self, listing: Listing) {
        self.lists.retain(|l| l.repo != listing.repo);
        self.lists.push(listing);
    }

    /// The package under review came from this repository.
    pub fn set_source(&mut self, name: Option<String>) {
        self.from = name;
    }

    /// A repository request begins (false: one is under way).
    pub fn begin_repo(&mut self) -> bool {
        !std::mem::replace(&mut self.busy, true)
    }

    /// The repository request is over.
    pub fn end_repo(&mut self) {
        self.busy = false;
    }

    /// A repository was added: the fields are empty again.
    pub fn repo_added(&mut self) {
        self.repo_name.clear();
        self.repo_url.clear();
        self.repo_key.clear();
        self.repo_note = None;
    }

    pub fn repo_say(&mut self, text: String, error: bool) {
        self.repo_note = Some((text, error));
    }

    pub fn repo(&self, id: &str) -> Option<&RepoRow> {
        self.repos.iter().find(|r| r.id == id)
    }

    /// The entry a fetched list has for `plugin`.
    pub fn entry(&self, repo: &str, plugin: &str) -> Option<&IndexEntry> {
        self.lists
            .iter()
            .find(|l| l.repo == repo)?
            .entries
            .iter()
            .find(|e| e.id == plugin)
    }

    /// The version of an installed plugin.
    pub fn installed_version(&self, plugin: &str) -> Option<&str> {
        self.rows
            .iter()
            .find(|r| r.name == plugin)
            .map(|r| r.version.as_str())
    }

    /// What the fetched list of `repo` can do for `plugin` now.
    pub fn offer(&self, repo: &str, plugin: &str) -> Option<Offer> {
        let entry = self.entry(repo, plugin)?;
        Some(repo::offer(entry, self.installed_version(plugin)))
    }

    /// A fetched list that offers a newer version of an installed plugin: the repository and
    /// the version.
    fn update_for(&self, plugin: &str) -> Option<(&str, &str)> {
        self.lists.iter().find_map(|l| {
            let usable = self.repo(&l.repo).is_some_and(RepoRow::usable);
            let entry = l.entries.iter().find(|e| e.id == plugin)?;
            let newer = matches!(
                repo::offer(entry, self.installed_version(plugin)),
                Offer::Update { .. } | Offer::Replace { .. }
            );
            (usable && newer).then_some((l.repo.as_str(), entry.version.as_str()))
        })
    }

    /// The signing key the user may trust from the review: the package comes from a repository,
    /// is signed, shows no danger, and the key is not trusted yet.
    pub fn key_to_trust(&self) -> Option<&str> {
        let r = self.review.as_ref()?;
        let key = r.review.trust.key()?;
        (self.from.is_some()
            && !self.locks.trust_locked
            && !r.review.danger()
            && !self.keys.iter().any(|k| k.key == key))
        .then_some(key)
    }

    /// The new repository from the three fields, or what is wrong with them.
    fn new_repo(&self) -> Result<(String, String, String), String> {
        let url = RepoUrl::parse(self.repo_url.trim()).map_err(repo_url_text)?;
        let key: String = self
            .repo_key
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        if !sources::key_ok(&key) {
            return Err(tr("The fingerprint is 64 hexadecimal digits (0-9, a-f).").to_owned());
        }
        let name = match self.repo_name.trim() {
            "" => url.host().id(),
            name => name.to_owned(),
        };
        if !repo::one_line(&name, repo::MAX_REPO_NAME) {
            return Err(tr("The name is one line of at most 60 characters.").to_owned());
        }
        Ok((name, url.as_str().to_owned(), key))
    }

    /// Whether the three fields may be sent.
    fn can_add(&self) -> bool {
        !self.locks.user && !self.repo_url.trim().is_empty() && !self.repo_key.trim().is_empty()
    }

    /// The package under review.
    pub fn review(&self) -> Option<&Review> {
        self.review.as_ref().map(|r| &r.review)
    }

    /// The review is done (installed or dropped).
    pub fn close_review(&mut self) {
        self.review = None;
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::RepoName(text) => {
                self.repo_name = text;
                None
            }
            Msg::RepoUrl(text) => {
                self.repo_url = text;
                None
            }
            Msg::RepoKey(text) => {
                self.repo_key = text;
                None
            }
            Msg::RepoAdd => {
                if !self.can_add() {
                    return None;
                }
                match self.new_repo() {
                    Ok((name, url, key)) => Some(Request::RepoAdd { name, url, key }),
                    Err(why) => {
                        self.repo_note = Some((why, true));
                        None
                    }
                }
            }
            Msg::RepoRemove(id) => {
                // Only the user's own can be removed.
                if self.repo(&id).is_some_and(|r| !r.policy) {
                    self.repo_removing = Some(id);
                }
                None
            }
            Msg::RepoRemoveCancel => {
                self.repo_removing = None;
                None
            }
            Msg::RepoRemoveConfirm => {
                let id = self.repo_removing.take()?;
                self.repo(&id)
                    .is_some_and(|r| !r.policy)
                    .then_some(Request::RepoRemove(id))
            }
            Msg::RepoFetch(id) => {
                let usable = !self.locks.repos && self.repo(&id).is_some_and(RepoRow::usable);
                (usable && !self.busy).then_some(Request::RepoFetch(id))
            }
            Msg::RepoGet(repo, plugin) => {
                let usable = !self.locks.repos && self.repo(&repo).is_some_and(RepoRow::usable);
                let wanted = matches!(
                    self.offer(&repo, &plugin),
                    Some(Offer::Install | Offer::Update { .. } | Offer::Replace { .. })
                );
                (usable && wanted && !self.busy).then_some(Request::RepoGet { repo, plugin })
            }
            Msg::Path(path) => {
                self.path = path;
                None
            }
            Msg::Load => {
                let path = self.path.trim().to_owned();
                (!path.is_empty()).then(|| Request::Inspect(PathBuf::from(path)))
            }
            Msg::ReviewRight(right, on) => {
                if let Some(r) = &mut self.review {
                    set(&mut r.granted, right, on);
                    if !r.granted.contains("net.fetch") {
                        r.targets.clear();
                    }
                }
                None
            }
            Msg::ReviewTarget(target, on) => {
                if let Some(r) = &mut self.review {
                    if r.granted.contains("net.fetch") {
                        set(&mut r.targets, target, on);
                    }
                }
                None
            }
            Msg::ReviewAccept(on) => {
                if let Some(r) = &mut self.review {
                    r.accept = on;
                }
                None
            }
            Msg::ReviewTrustKey(on) => {
                let offered = self.key_to_trust().is_some();
                if let Some(r) = self.review.as_mut().filter(|_| offered) {
                    r.trust_key = on;
                }
                None
            }
            Msg::RepoFlag(id, flag, on) => {
                let row = self.repo(&id)?;
                let allowed = match flag {
                    // The policy's own repositories stay as they are set.
                    RepoFlag::Enabled => !row.policy,
                    RepoFlag::Daily => !on || (row.usable() && !self.locks.repos),
                    RepoFlag::Trusted => !on || (row.trust_allowed && !self.locks.trust_locked),
                };
                (allowed && !self.busy).then_some(Request::RepoFlag { id, flag, on })
            }
            Msg::KeyForget(key) => (self.keys.iter().any(|k| k.key == key) && !self.busy)
                .then_some(Request::KeyForget(key)),
            Msg::ReviewInstall => {
                let r = self.review.as_ref()?;
                if r.review.danger() && !r.accept {
                    return None;
                }
                Some(Request::Install {
                    granted: r.granted.clone(),
                    targets: r.targets.clone(),
                    accept: r.accept,
                    trust_key: r.trust_key && self.key_to_trust().is_some(),
                })
            }
            Msg::ReviewCancel => {
                self.review = None;
                None
            }
            Msg::Enabled(id, on) => Some(Request::SetEnabled(id, on)),
            Msg::Details(id) => {
                self.open = if self.open.as_deref() == Some(&id) {
                    None
                } else {
                    Some(id)
                };
                None
            }
            Msg::Right(id, right, on) => {
                let row = self.rows.iter().find(|r| r.name == id)?;
                let mut granted = row.granted.clone();
                set(&mut granted, right, on);
                let mut targets = row.approved.clone();
                if !granted.contains("net.fetch") {
                    targets.clear();
                }
                Some(Request::SetConsent {
                    id,
                    granted,
                    targets,
                })
            }
            Msg::Target(id, target, on) => {
                let row = self.rows.iter().find(|r| r.name == id)?;
                if !row.granted.contains("net.fetch") {
                    return None;
                }
                let mut targets = row.approved.clone();
                set(&mut targets, target, on);
                Some(Request::SetConsent {
                    id,
                    granted: row.granted.clone(),
                    targets,
                })
            }
            Msg::Remove(id) => {
                self.removing = Some(id);
                None
            }
            Msg::RemoveCancel => {
                self.removing = None;
                None
            }
            Msg::RemoveConfirm => self.removing.take().map(Request::Remove),
            Msg::OpenDocs => Some(Request::OpenDocs),
        }
    }
}

/// The tick of a network target in the install review: a server of `plugin.toml`, or the schema
/// of an address the user types later (`key=~schema`, see `NetSchema::key`).
fn target_label(id: &str) -> String {
    let typed = id
        .split_once("=~")
        .and_then(|(key, schema)| Some((key, NetSchema::from_key(schema)?)));
    match typed {
        Some((key, schema)) => {
            let ports: Vec<String> = schema.ports.iter().map(u16::to_string).collect();
            let mut what = format!(
                "{}:{}",
                schema.host.as_deref().unwrap_or("-"),
                ports.join("/")
            );
            if schema.ip {
                what += tr(", IP addresses");
            }
            if schema.private {
                what += tr(", also private and local addresses");
            }
            fill(
                tr("May contact a server you type for {setting}: {schema}"),
                &[("setting", key), ("schema", &what)],
            )
        }
        None => fill(tr("May contact {server}"), &[("server", id)]),
    }
}

fn set(into: &mut BTreeSet<String>, value: String, on: bool) {
    if on {
        into.insert(value);
    } else {
        into.remove(&value);
    }
}

/// Whether `path` is a plugin file by its name.
pub fn is_plugin_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == EXTENSION)
}

/// `path` with the home folder as `~`, made safe to show.
pub fn shown_path(path: &Path, home: Option<&Path>) -> String {
    let text = match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    };
    crate::plugin::shown(&text, 200)
}

fn msg(msg: Msg) -> Message {
    Message::Plugins(msg)
}

/// What is wrong with a repository address, as the page says it.
fn repo_url_text(error: repo::RepoError) -> String {
    match error {
        repo::RepoError::HttpsOnly => tr("Repositories are reached with https:// only.").to_owned(),
        _ => tr("The address is not valid (https://, a name, no query).").to_owned(),
    }
}

/// The short form of a key fingerprint.
fn short(key: &str) -> String {
    key.chars().take(16).collect()
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let mut sections: Vec<Element<'a, Message>> = vec![section(
        Some(tr("Plugin system")),
        vec![
            setting(
                tr("Plugins").to_owned(),
                Some(tr("Plugins add views, commands and bar items. Each one only gets what you allow.").to_owned()),
                switch(settings.plugins.enabled, Change::PluginsEnabled),
            ),
            setting(
                tr("Documentation").to_owned(),
                None,
                button_of(tr("Open"), ButtonKind::Secondary, Some(msg(Msg::OpenDocs))),
            ),
        ],
    )];
    if !settings.plugins.enabled {
        sections.push(muted(tr("All plugins are off.").to_owned()));
    }
    sections.push(install_section(state));
    if let Some(r) = &state.review {
        sections.push(review_section(
            r,
            state.from.as_deref(),
            state.key_to_trust(),
        ));
    }
    sections.push(repos_section(state));
    if !state.lists.is_empty() {
        sections.push(available_section(state));
    }
    sections.push(list_section(state));
    column(sections)
        .spacing(dim::space_xxl())
        .width(Length::Fill)
        .into()
}

fn install_section<'a>(state: &'a State) -> Element<'a, Message> {
    let load = field_button(
        tr("Load"),
        ButtonKind::Primary,
        (!state.path.trim().is_empty()).then(|| msg(Msg::Load)),
    );
    let mut rows = vec![path_row(
        PATH_FIELD,
        tr("Path of a .patina-plugin file"),
        &state.path,
        |value| msg(Msg::Path(value)),
        Some(msg(Msg::Load)),
        load,
    )];
    rows.push(muted(
        tr("You can also drop a plugin file on the window.").to_owned(),
    ));
    if let Some((note, is_error)) = &state.note {
        rows.push(if *is_error {
            error_hint(note.clone())
        } else {
            note_hint(note.clone())
        });
    }
    section(Some(tr("Install from file")), rows)
}

fn review_section<'a>(
    r: &'a Reviewing,
    from: Option<&str>,
    trust_key: Option<&str>,
) -> Element<'a, Message> {
    let m = &r.review.package.manifest;
    let title = fill(
        tr("{name} {version} by {author}"),
        &[
            ("name", &crate::plugin::shown(&m.name, 60)),
            ("version", &m.version),
            ("author", &crate::plugin::shown(&m.authors.join(", "), 80)),
        ],
    );
    let mut rows: Vec<Element<'a, Message>> = vec![
        text(title).size(dim::font_ui()).into(),
        muted(crate::plugin::shown(&m.description, 400)),
    ];
    if let Some(name) = from {
        rows.push(muted(fill(
            tr("From the repository “{name}”."),
            &[("name", &crate::plugin::shown(name, 60))],
        )));
    }
    rows.push(match &r.review.trust {
        Trust::Unsigned { .. } => {
            error_hint(tr("Not signed. Nobody vouches for who made it.").to_owned())
        }
        Trust::NewKey { key } => note_hint(fill(
            tr("Signed with a key not seen before: {key}"),
            &[("key", &short(key))],
        )),
        Trust::Known { key } => muted(fill(
            tr("Signed with the key you know: {key}"),
            &[("key", &short(key))],
        )),
        Trust::Changed { old, new } => error_hint(fill(
            tr("Signed with another key than before. Before: {old}. Now: {new}."),
            &[("old", &short(old)), ("new", &short(new))],
        )),
    });
    if let Some(version) = &r.review.installed_version {
        rows.push(muted(fill(
            tr("Replaces the installed version {version}."),
            &[("version", version)],
        )));
    }
    if m.rights.is_empty() {
        rows.push(muted(tr("It asks for no rights.").to_owned()));
    }
    for ask in &m.rights {
        let id = ask.id.clone();
        let label = format!("{}: {}", ask.id, crate::plugin::shown(&ask.why, 160));
        rows.push(tick(&label, r.granted.contains(&ask.id), move |on| {
            msg(Msg::ReviewRight(id.clone(), on))
        }));
        // The right alone says nothing: the user sees which commands of Patina the plugin may
        // ask for, and in an update which of them are new.
        if ask.id == "commands.patina" {
            for line in command_lines(m, r.review.previous.as_ref()) {
                rows.push(muted(line));
            }
        }
    }
    if r.granted.contains("net.fetch") {
        for id in m.consent_targets() {
            let label = target_label(&id);
            rows.push(tick(&label, r.targets.contains(&id), move |on| {
                msg(Msg::ReviewTarget(id.clone(), on))
            }));
        }
    }
    if r.review.danger() {
        rows.push(tick(tr("I trust this plugin"), r.accept, |on| {
            msg(Msg::ReviewAccept(on))
        }));
    }
    if let Some(key) = trust_key {
        let label = fill(
            tr("Trust the key {key} from now on: plugins of repositories signed with it install and update without this review, as long as they ask for nothing risky that is new"),
            &[("key", &short(key))],
        );
        rows.push(tick(&label, r.trust_key, |on| msg(Msg::ReviewTrustKey(on))));
    }
    let can = !r.review.danger() || r.accept;
    rows.push(
        row![
            button_of(
                tr("Cancel"),
                ButtonKind::Secondary,
                Some(msg(Msg::ReviewCancel))
            ),
            button_of(
                tr("Install"),
                ButtonKind::Primary,
                can.then(|| msg(Msg::ReviewInstall)),
            ),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into(),
    );
    section(Some(tr("Review")), rows)
}

/// What the review says about the Patina commands a plugin lists: all of them, and the ones the
/// user has not seen on an earlier version.
pub(crate) fn command_lines(
    m: &crate::plugin::manifest::Manifest,
    previous: Option<&Consent>,
) -> Vec<String> {
    let all = |list: &[String]| crate::plugin::shown(&list.join(", "), 400);
    let mut lines = vec![fill(
        tr("May ask you to run: {commands}"),
        &[("commands", &all(&m.patina_commands))],
    )];
    if let Some(previous) = previous {
        let new: Vec<String> = m
            .patina_commands
            .iter()
            .filter(|c| !previous.commands.contains(*c))
            .cloned()
            .collect();
        if !new.is_empty() {
            lines.push(fill(
                tr("New in this version: {commands}"),
                &[("commands", &all(&new))],
            ));
        }
    }
    lines
}

fn repos_section<'a>(state: &'a State) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if state.locks.repos {
        rows.push(locked_value(
            tr("Plugin repositories are held off by the system policy.").to_owned(),
        ));
    }
    if !state.repos_loaded {
        rows.push(muted(tr("Reading the repositories…").to_owned()));
    } else if state.repos.is_empty() {
        rows.push(muted(
            tr("No repository yet. Add one with its address and the fingerprint of its key.")
                .to_owned(),
        ));
    }
    for repo in &state.repos {
        rows.push(repo_row(state, repo));
    }
    for key in &state.keys {
        let hint = fill(
            tr("A signing key you trust: plugins of repositories signed with it install and update without the review ({label})."),
            &[("label", &crate::plugin::shown(&key.label, 60))],
        );
        rows.push(setting(
            short(&key.key),
            Some(hint),
            button_of(
                tr("Forget"),
                ButtonKind::Secondary,
                (!state.busy).then(|| msg(Msg::KeyForget(key.key.clone()))),
            ),
        ));
    }
    if state.locks.user {
        if !state.locks.repos {
            rows.push(locked_value(
                tr("Adding repositories is held off by the system policy.").to_owned(),
            ));
        }
    } else {
        rows.push(add_repo_form(state));
    }
    if let Some((note, is_error)) = &state.repo_note {
        rows.push(if *is_error {
            error_hint(note.clone())
        } else {
            note_hint(note.clone())
        });
    }
    section(Some(tr("Repositories")), rows)
}

fn add_repo_form<'a>(state: &'a State) -> Element<'a, Message> {
    let name = field(
        REPO_NAME_FIELD,
        tr("Name (optional)"),
        &state.repo_name,
        |value| msg(Msg::RepoName(value)),
        Length::Fill,
    );
    let url = field(
        REPO_URL_FIELD,
        tr("Address, starting with https://"),
        &state.repo_url,
        |value| msg(Msg::RepoUrl(value)),
        Length::Fill,
    );
    let add = field_button(
        tr("Add"),
        ButtonKind::Primary,
        state.can_add().then(|| msg(Msg::RepoAdd)),
    );
    let key = path_row(
        REPO_KEY_FIELD,
        tr("Fingerprint of its key, as the owner published it"),
        &state.repo_key,
        |value| msg(Msg::RepoKey(value)),
        state.can_add().then(|| msg(Msg::RepoAdd)),
        add,
    );
    column![
        muted(
            tr("The fingerprint is pinned: every list must be signed with that key. Compare it with the one the owner published elsewhere.")
                .to_owned()
        ),
        name,
        url,
        key,
    ]
    .spacing(dim::space_s())
    .width(Length::Fill)
    .into()
}

fn repo_row<'a>(state: &'a State, r: &'a RepoRow) -> Element<'a, Message> {
    let origin = if r.policy {
        tr("Set by the system policy.").to_owned()
    } else {
        tr("Added by you.").to_owned()
    };
    let mut hint = format!(
        "{} · {} · {origin}",
        crate::plugin::shown(&r.url, 200),
        short(&r.key)
    );
    if let Some(why) = &r.blocked {
        hint = format!("{hint} · {why}");
    } else if !r.enabled {
        hint = format!("{hint} · {}", tr("Switched off in plugin-repos.toml."));
    }
    let fetch = {
        let can = r.usable() && !state.locks.repos && !state.busy;
        button_of(
            tr("Fetch"),
            ButtonKind::Secondary,
            can.then(|| msg(Msg::RepoFetch(r.id.clone()))),
        )
    };
    let mut controls = row![fetch]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
    if !r.policy {
        controls = controls.push(button_of(
            tr("Remove"),
            ButtonKind::Danger,
            Some(msg(Msg::RepoRemove(r.id.clone()))),
        ));
    }
    let mut body = column![setting(
        crate::plugin::shown(&r.name, 60),
        Some(hint),
        controls.into()
    )]
    .width(Length::Fill);
    // The choices are the user's; every one is off until they switch it on (a repository the
    // user adds is used at once, as the page always did).
    let flag = |label: &str, on: bool, flag: RepoFlag, can: bool| -> Element<'a, Message> {
        let id = r.id.clone();
        if can {
            tick(label, on, move |next| {
                msg(Msg::RepoFlag(id.clone(), flag, next))
            })
        } else {
            muted(format!(
                "{label}: {}",
                if on { tr("On") } else { tr("Off") }
            ))
        }
    };
    if !r.policy {
        body = body.push(flag(
            tr("Use this repository"),
            r.enabled,
            RepoFlag::Enabled,
            !state.busy,
        ));
    }
    body = body.push(flag(
        tr("Look at its list once a day (the only time Patina contacts it without a click)"),
        r.daily,
        RepoFlag::Daily,
        !state.busy && (r.daily || (r.usable() && !state.locks.repos)),
    ));
    if !state.locks.trust_locked && r.trust_allowed {
        body = body.push(flag(
            tr("Trusted: its plugins install and update without the review, as long as they ask for nothing risky that is new and the key stays the pinned one"),
            r.trusted,
            RepoFlag::Trusted,
            !state.busy,
        ));
    }
    if state.repo_removing.as_deref() == Some(r.id.as_str()) {
        body = body.push(confirm_row(
            &fill(
                tr("Remove the repository “{name}”?"),
                &[("name", &crate::plugin::shown(&r.name, 60))],
            ),
            msg(Msg::RepoRemoveCancel),
            tr("Remove"),
            msg(Msg::RepoRemoveConfirm),
        ));
    }
    body.spacing(dim::space_s()).into()
}

fn available_section<'a>(state: &'a State) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    for list in &state.lists {
        let Some(repo) = state.repo(&list.repo) else {
            continue;
        };
        rows.push(
            text(fill(
                tr("{list} (from “{repo}”)"),
                &[
                    ("list", &crate::plugin::shown(&list.name, 60)),
                    ("repo", &crate::plugin::shown(&repo.name, 60)),
                ],
            ))
            .size(dim::font_ui())
            .into(),
        );
        if list.entries.is_empty() {
            rows.push(muted(tr("The list offers no plugins.").to_owned()));
        }
        for entry in &list.entries {
            rows.push(available_row(state, &list.repo, repo.usable(), entry));
        }
    }
    section(Some(tr("Available plugins")), rows)
}

fn available_row<'a>(
    state: &'a State,
    repo: &str,
    usable: bool,
    entry: &'a IndexEntry,
) -> Element<'a, Message> {
    let title = fill(
        tr("{title} {version}"),
        &[
            ("title", &crate::plugin::shown(&entry.name, 60)),
            ("version", &entry.version),
        ],
    );
    let offer = repo::offer(entry, state.installed_version(&entry.id));
    let (status, label) = match &offer {
        Offer::Install => (None, Some(tr("Install"))),
        Offer::Update { from } => (
            Some(fill(
                tr("Newer than the installed {version}."),
                &[("version", from)],
            )),
            Some(tr("Update")),
        ),
        Offer::Replace { from } => (
            Some(fill(
                tr("Replaces the installed version {version}."),
                &[("version", from)],
            )),
            Some(tr("Update")),
        ),
        Offer::Installed => (Some(tr("Installed.").to_owned()), None),
        Offer::Older { installed } => (
            Some(fill(
                tr("Older than the installed {version}."),
                &[("version", installed)],
            )),
            None,
        ),
    };
    let mut hint = crate::plugin::shown(&entry.authors.join(", "), 80);
    if let Some(status) = status {
        hint = format!("{hint} · {status}");
    }
    hint = format!("{hint} · {}", crate::plugin::shown(&entry.description, 200));
    let control: Element<'a, Message> = match label {
        Some(label) => {
            let can = usable && !state.locks.repos && !state.busy;
            button_of(
                label,
                ButtonKind::Primary,
                can.then(|| msg(Msg::RepoGet(repo.to_owned(), entry.id.clone()))),
            )
        }
        None => row![].into(),
    };
    setting(title, Some(hint), control)
}

fn list_section<'a>(state: &'a State) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if state.rows.is_empty() {
        rows.push(muted(tr("No plugins are installed.").to_owned()));
    }
    for plugin in &state.rows {
        rows.push(plugin_row(state, plugin));
    }
    for problem in &state.problems {
        rows.push(error_hint(problem.clone()));
    }
    section(Some(tr("Installed plugins")), rows)
}

fn plugin_row<'a>(state: &'a State, p: &'a Row) -> Element<'a, Message> {
    let id = p.name.clone();
    let title = fill(
        tr("{title} {version}"),
        &[("title", &p.title), ("version", &p.version)],
    );
    let status = match &p.state {
        RowState::Off => tr("Off").to_owned(),
        RowState::Loading => tr("Starting…").to_owned(),
        RowState::Running => tr("Running").to_owned(),
        RowState::Failed(why) => fill(tr("Stopped: {reason}"), &[("reason", why)]),
    };
    let mut hint = status;
    if !p.author.is_empty() {
        hint = format!("{hint} · {}", p.author);
    }
    if !p.description.is_empty() {
        hint = format!("{hint} · {}", p.description);
    }
    let toggle = {
        let id = id.clone();
        switch_with(p.enabled, move |on| msg(Msg::Enabled(id.clone(), on)))
    };
    let shown = state.open.as_deref() == Some(p.name.as_str());
    let update = state.update_for(&p.name).map(|(repo, version)| {
        let can = !state.locks.repos && !state.busy;
        button_of(
            &fill(tr("Update to {version}"), &[("version", version)]),
            ButtonKind::Primary,
            can.then(|| msg(Msg::RepoGet(repo.to_owned(), p.name.clone()))),
        )
    });
    let controls = row![
        button_of(
            if shown {
                tr("Hide rights")
            } else {
                tr("Rights")
            },
            ButtonKind::Secondary,
            Some(msg(Msg::Details(id.clone()))),
        ),
        button_of(
            tr("Remove"),
            ButtonKind::Danger,
            Some(msg(Msg::Remove(id.clone())))
        ),
        toggle,
    ]
    .push(update)
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    let mut body = column![setting(title, Some(hint), controls.into())].width(Length::Fill);
    if shown {
        if p.asked.is_empty() {
            body = body.push(muted(tr("It asks for no rights.").to_owned()));
        }
        for (right, why) in &p.asked {
            let (plugin, name) = (id.clone(), right.clone());
            let label = format!("{right}: {}", crate::plugin::shown(why, 160));
            body = body.push(tick(&label, p.granted.contains(right), move |on| {
                msg(Msg::Right(plugin.clone(), name.clone(), on))
            }));
        }
        if p.granted.contains("net.fetch") {
            for target in &p.targets {
                let (plugin, name) = (id.clone(), target.clone());
                let label = target_label(target);
                body = body.push(tick(&label, p.approved.contains(target), move |on| {
                    msg(Msg::Target(plugin.clone(), name.clone(), on))
                }));
            }
        }
        if let Some(key) = &p.key {
            body = body.push(muted(fill(
                tr("Signed with the key {key}"),
                &[("key", &short(key))],
            )));
        } else {
            body = body.push(muted(tr("Not signed.").to_owned()));
        }
    }
    if state.removing.as_deref() == Some(p.name.as_str()) {
        body = body.push(confirm_row(
            &fill(tr("Remove “{plugin}”?"), &[("plugin", &p.title)]),
            msg(Msg::RemoveCancel),
            tr("Remove"),
            msg(Msg::RemoveConfirm),
        ));
    }
    body.spacing(dim::space_s()).into()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A row for tests of other pages.
    pub(crate) fn row(name: &str) -> Row {
        Row {
            name: name.to_owned(),
            title: name.to_owned(),
            version: "1.0.0".to_owned(),
            author: String::new(),
            description: String::new(),
            key: None,
            enabled: true,
            state: RowState::Running,
            asked: Vec::new(),
            granted: BTreeSet::new(),
            targets: Vec::new(),
            approved: BTreeSet::new(),
        }
    }

    fn with_rows() -> State {
        let mut state = State::default();
        let mut a = row("alarms");
        a.asked = vec![
            ("net.fetch".into(), "x".into()),
            ("store".into(), "y".into()),
        ];
        a.granted = ["net.fetch".to_owned()].into();
        a.targets = vec!["api=example.org".into()];
        a.approved = ["api=example.org".to_owned()].into();
        state.rows = vec![a];
        state
    }

    #[test]
    fn load_needs_a_path() {
        let mut state = State::default();
        assert_eq!(state.update(Msg::Load), None);
        state.update(Msg::Path("  /tmp/a.patina-plugin ".into()));
        assert_eq!(
            state.update(Msg::Load),
            Some(Request::Inspect(PathBuf::from("/tmp/a.patina-plugin")))
        );
    }

    #[test]
    fn revoking_net_fetch_drops_the_servers() {
        let mut state = with_rows();
        let request = state.update(Msg::Right("alarms".into(), "net.fetch".into(), false));
        assert_eq!(
            request,
            Some(Request::SetConsent {
                id: "alarms".into(),
                granted: BTreeSet::new(),
                targets: BTreeSet::new(),
            })
        );
    }

    #[test]
    fn a_server_needs_the_net_right() {
        let mut state = with_rows();
        state.rows[0].granted.clear();
        assert_eq!(
            state.update(Msg::Target(
                "alarms".into(),
                "api=example.org".into(),
                false
            )),
            None
        );
    }

    #[test]
    fn remove_asks_first() {
        let mut state = with_rows();
        assert_eq!(state.update(Msg::Remove("alarms".into())), None);
        assert_eq!(state.update(Msg::RemoveCancel), None);
        assert_eq!(state.update(Msg::RemoveConfirm), None);
        state.update(Msg::Remove("alarms".into()));
        assert_eq!(
            state.update(Msg::RemoveConfirm),
            Some(Request::Remove("alarms".into()))
        );
    }

    fn repo_row(id: &str, policy: bool) -> RepoRow {
        RepoRow {
            id: id.to_owned(),
            name: id.to_owned(),
            url: format!("https://{id}.example/"),
            key: "a".repeat(64),
            policy,
            blocked: None,
            enabled: true,
            daily: false,
            trusted: false,
            trust_allowed: true,
        }
    }

    fn entry(id: &str, version: &str) -> IndexEntry {
        IndexEntry {
            id: id.to_owned(),
            version: version.to_owned(),
            name: id.to_owned(),
            description: "A plugin.".to_owned(),
            authors: vec!["Jane".to_owned()],
            license: "MIT".to_owned(),
            rights: Vec::new(),
            net: Vec::new(),
            file: format!("files/{id}-{version}.patina-plugin"),
            size: 10,
            sha256: "b".repeat(64),
            key: "c".repeat(64),
        }
    }

    /// Two repositories (the policy's and one of the user's), the list of the first offers
    /// `alarms` 1.1.0 (installed: 1.0.0), `fresh` 1.0.0 and `old` 0.9.0 (installed: 1.0.0).
    fn with_repos() -> State {
        let mut state = with_rows();
        let mut old = row("old");
        old.version = "1.0.0".into();
        state.rows[0].version = "1.0.0".into();
        state.rows.push(old);
        state.set_repos(vec![repo_row("corp", true), repo_row("mine", false)]);
        state.set_listing(Listing {
            repo: "corp".into(),
            name: "Corp plugins".into(),
            entries: vec![
                entry("alarms", "1.1.0"),
                entry("fresh", "1.0.0"),
                entry("old", "0.9.0"),
            ],
        });
        state
    }

    fn fill_form(state: &mut State, name: &str, url: &str, key: &str) {
        state.update(Msg::RepoName(name.into()));
        state.update(Msg::RepoUrl(url.into()));
        state.update(Msg::RepoKey(key.into()));
    }

    #[test]
    fn a_new_repository_needs_https_and_a_fingerprint() {
        let mut state = State::default();
        fill_form(&mut state, "", "", "");
        assert_eq!(state.update(Msg::RepoAdd), None, "nothing typed");
        for (url, key) in [
            ("http://x.example/", "a".repeat(64)),
            ("x.example", "a".repeat(64)),
            ("https://127.0.0.1/", "a".repeat(64)),
            ("https://x.example/?a=1", "a".repeat(64)),
            ("https://x.example/", "a".repeat(63)),
            ("https://x.example/", "g".repeat(64)),
        ] {
            fill_form(&mut state, "X", url, &key);
            assert_eq!(state.update(Msg::RepoAdd), None, "{url} {key}");
            assert!(state.repo_note.as_ref().is_some_and(|(_, error)| *error));
            state.repo_note = None;
        }
        // The fingerprint may be typed in groups and in capitals; the name defaults to the host.
        let spaced = "ABCD EF01 ".repeat(8);
        fill_form(&mut state, "", " https://X.example/plugins ", &spaced);
        assert_eq!(
            state.update(Msg::RepoAdd),
            Some(Request::RepoAdd {
                name: "x.example".into(),
                url: "https://x.example/plugins/".into(),
                key: "abcdef01".repeat(8),
            })
        );
        state.repo_added();
        assert_eq!(
            state.update(Msg::RepoAdd),
            None,
            "the fields are empty again"
        );
    }

    #[test]
    fn what_the_policy_holds_cannot_be_asked_for() {
        let mut state = with_repos();
        fill_form(&mut state, "X", "https://x.example/", &"a".repeat(64));
        state.locks = RepoLocks {
            repos: false,
            user: true,
            trust_locked: false,
        };
        assert_eq!(
            state.update(Msg::RepoAdd),
            None,
            "no repositories of one's own"
        );
        assert!(matches!(
            state.update(Msg::RepoFetch("corp".into())),
            Some(Request::RepoFetch(_))
        ));
        state.locks = RepoLocks {
            repos: true,
            user: true,
            trust_locked: false,
        };
        assert_eq!(state.update(Msg::RepoAdd), None);
        assert_eq!(state.update(Msg::RepoFetch("corp".into())), None);
        assert_eq!(
            state.update(Msg::RepoGet("corp".into(), "fresh".into())),
            None
        );
        // A repository the policy blocks, or that is switched off, is not fetched either.
        state.locks = RepoLocks::default();
        state.repos[0].blocked = Some("no".into());
        state.repos[1].enabled = false;
        for id in ["corp", "mine", "unknown"] {
            assert_eq!(state.update(Msg::RepoFetch(id.into())), None, "{id}");
        }
        assert_eq!(
            state.update(Msg::RepoGet("corp".into(), "fresh".into())),
            None
        );
    }

    #[test]
    fn the_policys_repositories_cannot_be_removed() {
        let mut state = with_repos();
        assert_eq!(state.update(Msg::RepoRemove("corp".into())), None);
        assert_eq!(state.update(Msg::RepoRemoveConfirm), None);
        assert_eq!(state.update(Msg::RepoRemove("mine".into())), None);
        assert_eq!(state.update(Msg::RepoRemoveCancel), None);
        assert_eq!(state.update(Msg::RepoRemoveConfirm), None, "cancelled");
        state.update(Msg::RepoRemove("mine".into()));
        assert_eq!(
            state.update(Msg::RepoRemoveConfirm),
            Some(Request::RepoRemove("mine".into()))
        );
        // The lists of a repository that is gone go with it.
        state.set_repos(vec![repo_row("mine", false)]);
        assert!(state.entry("corp", "fresh").is_none());
    }

    #[test]
    fn the_choices_of_a_repository_ask_only_for_what_the_policy_and_the_state_allow() {
        let mut state = with_repos();
        let flag = |state: &mut State, id: &str, flag: RepoFlag, on: bool| {
            state.update(Msg::RepoFlag(id.into(), flag, on))
        };
        let expect = |id: &str, flag: RepoFlag, on: bool| {
            Some(Request::RepoFlag {
                id: id.into(),
                flag,
                on,
            })
        };
        // A repository of the policy is used as the policy sets it; the user's can be switched.
        assert_eq!(flag(&mut state, "corp", RepoFlag::Enabled, false), None);
        assert_eq!(
            flag(&mut state, "mine", RepoFlag::Enabled, false),
            expect("mine", RepoFlag::Enabled, false)
        );
        // Daily look and trust both start off, and turning them on asks for the right to.
        assert!(!state.repos[1].daily && !state.repos[1].trusted);
        assert_eq!(
            flag(&mut state, "mine", RepoFlag::Daily, true),
            expect("mine", RepoFlag::Daily, true)
        );
        assert_eq!(
            flag(&mut state, "mine", RepoFlag::Trusted, true),
            expect("mine", RepoFlag::Trusted, true)
        );
        // Not while a request is under way, not for a repository that is switched off or held
        // off by the policy, not where the policy does not allow trusting.
        state.begin_repo();
        assert_eq!(flag(&mut state, "mine", RepoFlag::Daily, true), None);
        state.end_repo();
        state.repos[1].enabled = false;
        assert_eq!(flag(&mut state, "mine", RepoFlag::Daily, true), None);
        assert_eq!(
            flag(&mut state, "mine", RepoFlag::Daily, false),
            expect("mine", RepoFlag::Daily, false),
            "off always works"
        );
        state.repos[1].enabled = true;
        state.repos[1].trust_allowed = false;
        assert_eq!(flag(&mut state, "mine", RepoFlag::Trusted, true), None);
        state.repos[1].trust_allowed = true;
        state.locks.trust_locked = true;
        assert_eq!(flag(&mut state, "mine", RepoFlag::Trusted, true), None);
        assert_eq!(
            flag(&mut state, "mine", RepoFlag::Trusted, false),
            expect("mine", RepoFlag::Trusted, false)
        );
        state.locks.repos = true;
        assert_eq!(flag(&mut state, "mine", RepoFlag::Daily, true), None);
        // A key can only be forgotten if it is on the list.
        state.set_repos(RepoData {
            rows: state.repos.clone(),
            keys: vec![KeyRow {
                key: "d".repeat(64),
                label: "Jane".into(),
            }],
        });
        assert_eq!(state.update(Msg::KeyForget("e".repeat(64))), None);
        assert_eq!(
            state.update(Msg::KeyForget("d".repeat(64))),
            Some(Request::KeyForget("d".repeat(64)))
        );
    }

    #[test]
    fn the_key_is_offered_for_trust_only_for_a_signed_package_of_a_repository() {
        use crate::plugin::fixtures;
        let data = crate::test_dir::TempDir::new();
        let signer = fixtures::key();
        let signed =
            crate::plugin::install::inspect(&fixtures::signed_bytes(&signer), data.path()).unwrap();
        let unsigned =
            crate::plugin::install::inspect(&fixtures::unsigned_bytes(), data.path()).unwrap();
        let fingerprint = signed.trust.key().unwrap().to_owned();
        let mut state = with_repos();
        // A file the user chose: never.
        state.set_review(signed.clone());
        assert_eq!(state.key_to_trust(), None);
        assert_eq!(state.update(Msg::ReviewTrustKey(true)), None);
        // From a repository: offered, and only then does the request carry it.
        state.set_source(Some("Corp".into()));
        assert_eq!(state.key_to_trust(), Some(fingerprint.as_str()));
        state.update(Msg::ReviewTrustKey(true));
        let Some(Request::Install { trust_key, .. }) = state.update(Msg::ReviewInstall) else {
            panic!("an install");
        };
        assert!(trust_key);
        // Not when the policy holds trusting off, when it is trusted already, or for a file
        // that is not signed.
        state.locks.trust_locked = true;
        assert_eq!(state.key_to_trust(), None);
        let Some(Request::Install { trust_key, .. }) = state.update(Msg::ReviewInstall) else {
            panic!("an install");
        };
        assert!(!trust_key);
        state.locks.trust_locked = false;
        state.keys = vec![KeyRow {
            key: fingerprint,
            label: String::new(),
        }];
        assert_eq!(state.key_to_trust(), None);
        state.keys.clear();
        state.set_review(unsigned);
        state.set_source(Some("Corp".into()));
        assert_eq!(state.key_to_trust(), None);
    }

    #[test]
    fn a_plugin_is_offered_by_what_is_installed() {
        let mut state = with_repos();
        let get = |state: &mut State, plugin: &str| {
            let request = state.update(Msg::RepoGet("corp".into(), plugin.into()));
            state.end_repo();
            request
        };
        assert_eq!(
            get(&mut state, "fresh"),
            Some(Request::RepoGet {
                repo: "corp".into(),
                plugin: "fresh".into()
            })
        );
        assert!(get(&mut state, "alarms").is_some(), "a newer version");
        assert_eq!(get(&mut state, "old"), None, "older than the installed one");
        state.rows[0].version = "1.1.0".into();
        assert_eq!(get(&mut state, "alarms"), None, "already installed");
        assert_eq!(get(&mut state, "unknown"), None, "not in the list");
        assert_eq!(
            state.update(Msg::RepoGet("mine".into(), "fresh".into())),
            None
        );
        // An installed plugin shows the update the lists offer.
        state.rows[0].version = "1.0.0".into();
        assert_eq!(state.update_for("alarms"), Some(("corp", "1.1.0")));
        assert_eq!(state.update_for("old"), None);
        assert_eq!(state.update_for("fresh"), None);
    }

    #[test]
    fn one_repository_request_at_a_time() {
        let mut state = with_repos();
        assert!(state.begin_repo());
        assert!(!state.begin_repo());
        assert_eq!(state.update(Msg::RepoFetch("corp".into())), None);
        assert_eq!(
            state.update(Msg::RepoGet("corp".into(), "fresh".into())),
            None
        );
        state.end_repo();
        assert!(state.update(Msg::RepoFetch("corp".into())).is_some());
    }

    #[test]
    fn a_new_list_replaces_the_old_one_of_its_repository() {
        let mut state = with_repos();
        state.set_listing(Listing {
            repo: "corp".into(),
            name: "Corp plugins".into(),
            entries: vec![entry("fresh", "2.0.0")],
        });
        assert_eq!(
            state.entry("corp", "fresh").map(|e| e.version.as_str()),
            Some("2.0.0")
        );
        assert!(state.entry("corp", "alarms").is_none());
    }

    /// What the page builds, as the tests of the settings see it.
    fn built(state: &State) -> Vec<crate::settings_pages::Recorded> {
        let ctx = crate::settings_pages::BuildCtx {
            record: Some(Vec::new()),
            ..Default::default()
        };
        let (_, ctx) =
            crate::settings_pages::with_build(ctx, || drop(view(state, &Settings::default())));
        ctx.record.unwrap_or_default()
    }

    #[test]
    fn the_page_shows_the_repositories_and_what_they_offer() {
        use crate::settings_pages::RecordKind::{Locked, Row, Section};
        let mut state = with_repos();
        let seen = built(&state);
        let has = |kind, label: &str| seen.iter().any(|r| r.kind == kind && r.label == label);
        assert!(has(Section, "Repositories") || has(Section, "Repositorys"));
        assert!(has(Section, "Available plugins") || has(Section, "Verfügbare Plugins"));
        for label in ["corp", "mine", "fresh 1.0.0", "alarms 1.1.0", "old 0.9.0"] {
            assert!(has(Row, label), "{label}: {seen:?}");
        }
        assert!(!seen.iter().any(|r| r.kind == Locked), "nothing is held");
        // No list fetched: no section of available plugins.
        state.lists.clear();
        assert!(!built(&state)
            .iter()
            .any(|r| r.label.starts_with("Available")));
        // Held by the policy: the page says so.
        state.locks = RepoLocks {
            repos: true,
            user: true,
            trust_locked: false,
        };
        assert!(built(&state).iter().any(|r| r.kind == Locked));
        // The page that is not loaded yet builds too.
        assert!(!built(&State::default()).is_empty());
    }

    #[test]
    fn plugin_files_are_known_by_their_ending() {
        assert!(is_plugin_file(Path::new("/a/b.patina-plugin")));
        assert!(!is_plugin_file(Path::new("/a/b.zip")));
    }

    #[test]
    fn paths_show_the_home_as_tilde() {
        assert_eq!(
            shown_path(Path::new("/home/u/x/a"), Some(Path::new("/home/u"))),
            "~/x/a"
        );
    }
}
