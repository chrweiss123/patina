// SPDX-License-Identifier: GPL-3.0-or-later
//! The `ai` module: the AI assistant, a chat in the sidebar about what the user attaches from a pane, with
//! Ollama or an OpenAI-compatible API, and the commands of its answers ready for the input line
//! (never run). Off until the user switches it on and approves a provider; the system policy can
//! forbid it (`[ai] enabled = false`). See `docs/ai-assistant.md`.
//!
//! # The internal API (for the features built on it)
//!
//! - **Providers** (`provider.rs`): [`provider::Config`] (master switch and providers, file
//!   `ai.toml`), [`provider::Provider`] (`id`, `kind`, `url`, `model`, `approved`),
//!   [`provider::check_url`]. [`Ai::config`] is the current state.
//! - **The gate** (`gate.rs`): every request is a [`gate::Request`] (provider, purpose, messages,
//!   classification `level`) and must pass [`gate::check_and_prepare`], which returns the only
//!   kind of request the client sends ([`gate::Approved`]). Levels and redaction hook in there:
//!   refuse, or change the request and hand it on. `App::ai_gate_context` gives its context.
//! - **Sending** (`client.rs`): [`client::execute`] sends an approved request and reads the
//!   answer, streamed piece by piece to a callback, cancellable through an `AtomicBool`.
//!   Blocking: on a background thread. From the UI thread use `App::ai_request`: gate, key from
//!   the keyring, thread, request log, and the answer back as a message of the window.
//! - **Keys** (`keys.rs`): in the system keyring, slot `ai:<provider id>`.
//! - **Request log** (`log.rs`): [`log::RequestLog`], one line per request with sizes, never
//!   content; `App::ai_log_request` adds one.
//! - **Context and "AI active"** (`context.rs`): attachments, the messages a chat sends, and
//!   which panes a conversation involves ([`context::Conversation::involves`]).
//!   `App::ai_active` answers for a pane (provider and model while active); the "AI mode"
//!   indicator at the pane's top right (`chat_app.rs`, `App::ai_indicator`) shows it always
//!   while active.
//! - **Classification levels and redaction** (`levels.rs`, `levels_app.rs`): [`levels::Rules`]
//!   in the gate's context; a caller sets [`gate::Request::level`] to the level of what it sends
//!   (`App::ai_level_of_panes`), unclassified when it cannot tell (the highest level then).
//!   `App::ai_request_counted` also says how many places redaction replaced.
//! - **Commands in answers** (`extract.rs`): [`extract::commands`], with limits (fuzz target
//!   `ai_reply`).
//! - **Embeddings** ([`gate::Purpose::Embed`], [`client::Answer::Embeddings`]): only to an
//!   approved Ollama on this computer (the gate refuses any other provider); used by the
//!   semantic search (`semsearch_app.rs`).
//! - **The chat panel** (`chat_app.rs`): the sidebar panel, its messages ([`chat_app::Msg`]) and
//!   the entry points (block menu, selection menu, palette, shortcut).
//! - **Documentation from blocks** (`docs.rs`, `docs_card.rs`, `docs_app.rs`): a runbook or a
//!   wiki article written from ticked command blocks (purpose `docs`), saved, copied or
//!   uploaded to a BookStack wiki (`upload.rs`) or to Confluence (`docs_confluence.rs`,
//!   `confluence_upload.rs`, the storage format from `confluence.rs`). See `docs/ai-docs.md`.
//!
//! - **The agent** (`agent/`): a task worked on in steps, reading a chosen folder and proposing
//!   read-only commands that run only after approval (`[ai] agent` of the policy).
//!
//! The settings page is `settings.rs` (Settings → AI assistant); `module.rs` is the manifest.

pub mod agent;
pub mod chat_app;
pub mod classify;
pub mod client;
pub mod confluence;
pub mod confluence_upload;
pub mod context;
pub mod docs;
pub mod docs_app;
pub mod docs_card;
pub mod docs_confluence;
pub mod exec;
pub mod extract;
#[cfg(test)]
pub mod fake_server;
pub mod gate;
pub mod hints;
pub mod injection;
pub mod keys;
pub mod levels;
mod levels_app;
pub mod log;
mod module;
pub mod plugindata;
pub mod provider;
pub mod rights;
pub mod session_doc;
pub mod settings;
pub mod settings_levels;
pub mod toolcall;
pub mod upload;

pub(super) use module::MODULE;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::plugin::secret::{SecretError, SecretStore, TokenState};

/// The module's id, owner of its commands.
pub(crate) const ID: &str = "ai";

/// A text of the module (`locales/<language>.ftl`) in the shown language.
pub(crate) fn t(id: &'static str) -> &'static str {
    crate::modules::mt(ID, id)
}

/// A text of the module with `{ $name }` arguments.
pub(crate) fn ta(id: &str, args: &[(&str, &str)]) -> String {
    crate::modules::mta(ID, id, args)
}

/// A text of the module that depends on a count (`{ $count }`, with the plural forms).
pub(crate) fn tn(id: &str, count: usize) -> String {
    crate::modules::mtn(ID, id, count)
}

/// The assistant's state that belongs to the whole program (the chats belong to the windows,
/// see [`chat_app::State`]).
pub struct Ai {
    /// The settings as in `ai.toml`.
    pub config: provider::Config,
    /// `ai.toml` (`None`: no config folder, tests).
    pub path: Option<PathBuf>,
    /// Shared with the threads of the requests, which add their lines when they end.
    pub log: Arc<Mutex<log::RequestLog>>,
    /// What the keyring said about each provider's key (by provider id).
    pub key_states: BTreeMap<String, Result<TokenState, SecretError>>,
    /// Ids of deleted providers whose key may still be in the keyring (its removal is under
    /// way or failed): a new provider never gets one of them.
    pub deleted: std::collections::BTreeSet<String>,
    /// The models each provider listed, or why it could not (by provider id).
    pub models: BTreeMap<String, Result<Vec<String>, String>>,
    /// The result of the last action of the settings page, shown there.
    pub notice: Option<String>,
    /// Classification levels and redaction as in `ai-levels.toml`.
    pub levels: levels::Settings,
    /// `ai-levels.toml` (`None`: no config folder, tests).
    pub levels_path: Option<PathBuf>,
    /// The levels given to panes (by "AI level for this pane…"), for as long as Patina runs.
    pub pane_levels: BTreeMap<crate::session::PaneId, String>,
    /// What plugins published for the agent (see `plugindata.rs`).
    pub plugin_data: plugindata::Store,
    /// Drafts of documentation from sessions and the offer to keep a history.
    pub session_docs: agent::session::Docs,
    /// The keyring work of the providers' keys and the wiki tokens, in order (see
    /// [`keys::Queue`]).
    pub key_queue: Arc<keys::Queue>,
    /// How many key changes were asked for, and the number of each provider's latest: a
    /// reading of the keyring started before a change never overwrites what it shows.
    pub key_changes: u64,
    pub key_changed: BTreeMap<String, u64>,
    store: Arc<dyn SecretStore>,
    /// Tests: the work that would run on threads, run by the test.
    #[cfg(test)]
    pub(crate) jobs: Vec<chat_app::Job>,
    /// Tests: the folder work of the agent that would run on threads, run by the test.
    #[cfg(test)]
    pub(crate) agent_io: Vec<chat_app::Job>,
}

impl Default for Ai {
    fn default() -> Self {
        Ai {
            config: provider::Config::default(),
            path: None,
            log: Arc::new(Mutex::new(log::RequestLog::default())),
            key_states: BTreeMap::new(),
            deleted: std::collections::BTreeSet::new(),
            models: BTreeMap::new(),
            notice: None,
            levels: levels::Settings::default(),
            levels_path: None,
            pane_levels: BTreeMap::new(),
            plugin_data: plugindata::Store::default(),
            session_docs: agent::session::Docs::default(),
            key_queue: Arc::default(),
            key_changes: 0,
            key_changed: BTreeMap::new(),
            store: new_store(),
            #[cfg(test)]
            jobs: Vec::new(),
            #[cfg(test)]
            agent_io: Vec::new(),
        }
    }
}

impl std::fmt::Debug for Ai {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ai")
            .field("config", &self.config)
            .field("log", &self.log)
            .finish_non_exhaustive()
    }
}

impl Ai {
    /// At start: `ai.toml` beside `config_file`, the request log in `state_dir`; what was wrong
    /// with the file goes to `notices`.
    pub fn open(
        config_file: Option<&Path>,
        state_dir: Option<&Path>,
        notices: &mut Vec<String>,
    ) -> Ai {
        let path = config_file.map(provider::path_beside);
        let config = match &path {
            Some(path) => {
                let (config, problems) = provider::load(path);
                notices.extend(problems);
                config
            }
            None => provider::Config::default(),
        };
        let levels_path = config_file.map(levels::path_beside);
        let levels = match &levels_path {
            Some(path) => {
                let (levels, problems) = levels::load(path);
                notices.extend(problems);
                levels
            }
            None => levels::Settings::default(),
        };
        Ai {
            config,
            path,
            log: Arc::new(Mutex::new(log::RequestLog::open(state_dir))),
            levels,
            levels_path,
            ..Ai::default()
        }
    }

    pub fn store(&self) -> Arc<dyn SecretStore> {
        self.store.clone()
    }

    /// Tests: `store` in place of the keyring.
    #[cfg(test)]
    pub(crate) fn set_store(&mut self, store: Arc<dyn SecretStore>) {
        self.store = store;
    }

    /// The assistant can be used: allowed, switched on, and a provider approved.
    pub fn ready(&self) -> bool {
        self.not_ready().is_none()
    }

    /// Why the assistant cannot be used now (not allowed, off, or no provider approved).
    pub fn not_ready(&self) -> Option<&'static str> {
        if !crate::rights_app::ai_allowed() {
            Some(crate::modules::ai::t(
                "the-system-policy-does-not-allow-the-ai",
            ))
        } else if !self.config.enabled {
            Some(crate::modules::ai::t(
                "the-ai-assistant-is-off-switch-it-on-and",
            ))
        } else if self.config.approved().next().is_none() {
            Some(crate::modules::ai::t(
                "no-approved-ai-provider-add-one-in-settings",
            ))
        } else {
            None
        }
    }
}

/// The keyring of the session (nothing is connected before an operation needs it).
#[cfg(not(test))]
fn new_store() -> Arc<dyn SecretStore> {
    Arc::new(crate::keyring::Keyring::session())
}

/// Tests never reach the user's keyring: a keyring in memory.
#[cfg(test)]
fn new_store() -> Arc<dyn SecretStore> {
    Arc::new(crate::plugin::secret::MemoryStore::default())
}

#[cfg(test)]
mod tests;
