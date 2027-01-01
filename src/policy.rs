// SPDX-License-Identifier: GPL-3.0-or-later
//! The system policy (`/etc/patina/policy.toml`): what an administrator allows Patina for every
//! user of the machine. It only ever takes things away; the user's own settings stay as they
//! are (nothing is written into the user's files) and count again once the policy allows them.
//!
//! Since 3.0 the file is the rules of the rights engine (`patina-rights`): a `[rights]` table
//! with `deny`, `lock`, `ceiling`, `only` and `never`, plus the few keys that are no rights
//! (the plugin store size, the plugins and repositories the file lists, the preset relays, the
//! classification keys of the AI). There is no compatibility with the 2.x keys: a file without
//! `version = 3` gives the strictest settings, so that an old file can never loosen anything.
//! The decisions are the engine's: [`Policy::allows`] for the policy alone, `rights_app` for
//! the running application.
//!
//! The file is read once, when Patina starts, and only if it is a regular file that root owns
//! and only root can change, in folders that root owns and only root can change, with no
//! symbolic link on the way, all checked through open handles ([`load`]). A file that fails this
//! is ignored with a notice: whoever could write it could write a lax policy as well. A trusted
//! file that cannot be read completely, has a line or a rule Patina does not understand, or is
//! in the old format, gives the strictest settings. A value of a non-right key Patina does not
//! understand makes that one setting as strict as possible; settings it does not know (from a
//! newer Patina) are ignored and reported.
//!
//! The path is fixed: no environment variable and no option changes it. Tests and the fuzz
//! targets never read it: [`current`] is the unrestricted policy there unless a test sets one
//! for its thread.
//!
//! Plain Rust without iced (the fuzz crate compiles it too).

use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::Arc;

use patina_rights::{
    Catalog, Decision, Engine, Level, Policy as RightsPolicy, Reason, Request, Right as NewRight,
    RightPattern, Subject,
};

use crate::config::{parse_line, scan_array, HistoryMode, Line, Value};
use crate::i18n::{fill, tr};
use crate::plugin::repo::{one_line, MAX_REPO_NAME};
use crate::plugin::sources::{key_ok, RepoOrigin, RepoUrl};
use crate::plugin::valid_name;
use crate::remote::paths::relays::{Relay, RelayFingerprint};

/// Where the system policy is. Fixed: nothing changes it.
pub const SYSTEM_PATH: &str = "/etc/patina/policy.toml";
/// The largest policy file read.
pub const MAX_FILE: u64 = 64 << 10;
/// At most this many problems are kept (then one line says how many more there are).
pub const MAX_PROBLEMS: usize = 20;
/// At most this many `[[allowed_plugin]]` entries are used.
pub const MAX_ALLOWED_PLUGINS: usize = 64;
/// At most this many `[[plugin_repo]]` entries are used.
pub const MAX_POLICY_REPOS: usize = 16;
/// At most this many entries in one list of `[rights]` (more: the file is not usable).
pub const MAX_RULES: usize = 512;
/// The version of the file format this Patina reads.
pub const VERSION: i64 = 3;
/// The most preset relays.
const MAX_PRESET: usize = 16;
/// The longest guest access an administrator can allow, in minutes.
pub const MAX_GUEST_MINUTES: u64 = 7 * 24 * 60;

/// The folders below the root on the way to the file, and the file.
const FOLDERS: [&str; 2] = ["etc", "patina"];
const FILE: &str = "policy.toml";

/// An entry of `[[allowed_plugin]]`: at least one of the two is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllowedPlugin {
    pub name: Option<String>,
    /// The fingerprint of the signing key (`patina --plugin-tool fingerprint`).
    pub key: Option<String>,
}

impl AllowedPlugin {
    /// How the Policy page names the entry: the name, the end of the key, or both.
    fn shown(&self) -> String {
        let key = self.key.as_deref().map(|key| {
            let start = key
                .char_indices()
                .rev()
                .nth(7)
                .map_or(0, |(index, _)| index);
            fill(tr("key …{key}"), &[("key", &key[start..])])
        });
        match (&self.name, key) {
            (Some(name), Some(key)) => format!("{name} ({key})"),
            (Some(name), None) => name.clone(),
            (None, Some(key)) => key,
            (None, None) => String::new(),
        }
    }

    /// `key`: the plugin's verified signing key line (`None`: unsigned).
    fn matches(&self, name: &str, key: Option<&str>) -> bool {
        (self.name.is_some() || self.key.is_some())
            && self.name.as_deref().is_none_or(|own| own == name)
            && self.key.as_deref().is_none_or(|own| key == Some(own))
    }
}

/// A `[[plugin_repo]]`: a repository every user gets and cannot remove or change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyRepo {
    pub name: String,
    /// Normalized as `RepoUrl` writes it (with the trailing `/`).
    pub url: String,
    /// The pinned fingerprint of the repository key.
    pub key: String,
}

/// The keys of `[ai]`: classification levels and redaction. (Whether the assistant and the agent
/// may be used, and with which providers, are rights: `ai.chat`, `ai.agent.*`.)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiPolicy {
    /// `[ai] levels`: classification levels held on (`Some(true)`) or off (`Some(false)`).
    pub levels: Option<bool>,
    /// `[ai] level_names`: the names of the levels, lowest first (see `ai::levels`).
    pub level_names: Option<Vec<String>>,
    /// `[ai] redact`: redaction before sending held on or off.
    pub redact: Option<bool>,
    /// `[ai] redact_categories`: what redaction replaces (only while it is on).
    pub redact_categories: Option<Vec<crate::modules::case::evidence::redact::Category>>,
}

impl AiPolicy {
    pub fn unrestricted() -> Self {
        Self {
            levels: None,
            level_names: None,
            redact: None,
            redact_categories: None,
        }
    }

    /// Were the assistant allowed, only with levels and everything redacted.
    pub fn strictest() -> Self {
        Self {
            levels: Some(true),
            level_names: None,
            redact: Some(true),
            redact_categories: Some(crate::modules::case::evidence::redact::Category::ALL.to_vec()),
        }
    }

    /// Applies `key` of `[ai]`; false if the key or its value is not understood.
    fn apply(&mut self, key: &str, value: Value) -> bool {
        use crate::modules::case::evidence::redact::Category;
        match (key, value) {
            ("levels", Value::Bool(on)) => self.levels = Some(on),
            ("level_names", Value::Array(names)) => {
                match crate::modules::ai::levels::clean_names(&names) {
                    Some(names) => self.level_names = Some(names),
                    None => return false,
                }
            }
            ("redact", Value::Bool(on)) => self.redact = Some(on),
            ("redact_categories", Value::Array(ids)) => {
                let mut categories = Vec::new();
                for id in &ids {
                    match Category::from_id(id) {
                        Some(category) if !categories.contains(&category) => {
                            categories.push(category);
                        }
                        Some(_) => {}
                        None => return false,
                    }
                }
                self.redact_categories = Some(categories);
            }
            _ => return false,
        }
        true
    }

    /// Makes `key` of `[ai]` as strict as possible; false for a key Patina does not know.
    fn make_strictest(&mut self, key: &str) -> bool {
        let strictest = AiPolicy::strictest();
        match key {
            // Names that cannot be used: the levels stay on with their usual names.
            "levels" | "level_names" => self.levels = Some(true),
            "redact" => self.redact = Some(true),
            "redact_categories" => {
                self.redact = Some(true);
                self.redact_categories = strictest.redact_categories;
            }
            _ => return false,
        }
        true
    }
}

/// Reads a key of `[secrets]`. A limit at or above what the settings allow anyway is no limit
/// (except the clipboard: its "never" is below any limit).
fn apply_secrets(
    policy: &mut crate::modules::secrets::session::SecretsPolicy,
    key: &str,
    value: Value,
) -> bool {
    use crate::modules::secrets::session::settings::{
        CLIPBOARD_SECONDS, LOCK_MINUTES, MAX_HOURS, PENDING_MINUTES,
    };
    use crate::modules::secrets::session::QuickCeiling;
    let limit = |minutes: i64, top: u32| -> Option<Option<u32>> {
        let minutes = u32::try_from(minutes).ok().filter(|m| *m >= 1)?;
        Some((minutes < top).then_some(minutes))
    };
    match (key, value) {
        ("max_idle_minutes", Value::Int(n)) => {
            let Some(v) = limit(n, LOCK_MINUTES.2) else {
                return false;
            };
            policy.max_idle_minutes = v;
        }
        ("max_unlocked_hours", Value::Int(n)) => {
            let Some(v) = limit(n, MAX_HOURS[MAX_HOURS.len() - 1]) else {
                return false;
            };
            policy.max_unlocked_hours = v;
        }
        ("force_screen_lock", Value::Bool(on)) => policy.force_screen_lock = on,
        ("max_pending_minutes", Value::Int(n)) => {
            let Some(v) = limit(n, PENDING_MINUTES.2) else {
                return false;
            };
            policy.max_pending_minutes = v;
        }
        ("quick_unlock", Value::Str(mode)) => {
            policy.quick_unlock = match mode.as_str() {
                "any" => None,
                "tpm" => Some(QuickCeiling::TpmOnly),
                "off" => Some(QuickCeiling::Off),
                _ => return false,
            }
        }
        ("max_clipboard_seconds", Value::Int(n)) => {
            let Some(v) = u32::try_from(n)
                .ok()
                .filter(|s| *s >= CLIPBOARD_SECONDS.0)
                // Never "no limit": the setting's 0 means "never clear", and a limit beats it.
                .map(|s| Some(s.min(CLIPBOARD_SECONDS.2)))
            else {
                return false;
            };
            policy.max_clipboard_seconds = v;
        }
        _ => return false,
    }
    true
}

/// Makes `key` of `[secrets]` as strict as possible; false for a key Patina does not know.
fn strictest_secrets(
    policy: &mut crate::modules::secrets::session::SecretsPolicy,
    key: &str,
) -> bool {
    let strictest = crate::modules::secrets::session::SecretsPolicy::strictest();
    match key {
        "max_idle_minutes" => policy.max_idle_minutes = strictest.max_idle_minutes,
        "max_unlocked_hours" => policy.max_unlocked_hours = strictest.max_unlocked_hours,
        "force_screen_lock" => policy.force_screen_lock = true,
        "max_pending_minutes" => policy.max_pending_minutes = strictest.max_pending_minutes,
        "quick_unlock" => policy.quick_unlock = strictest.quick_unlock,
        "max_clipboard_seconds" => policy.max_clipboard_seconds = strictest.max_clipboard_seconds,
        _ => return false,
    }
    true
}

/// Controls of the settings the policy can hold (see [`Policy::locked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locked {
    /// General: "Check for updates automatically" (held off with `deny updates.check`).
    CheckUpdates,
    /// Plugins: the switch "Plugins" and installing (held off with `deny plugin.run`).
    Plugins,
    /// Rules: the global switch for automatic runs and each rule's "run without asking".
    Automatic,
    /// Rules: accepting rules that plugins suggest.
    PluginRules,
    /// Plugins: plugin repositories at all (and fetching them).
    Repos,
    /// Plugins: adding repositories of one's own.
    UserRepos,
    /// Plugins: marking repositories and signing keys trusted.
    TrustedSources,
    /// Tunnels: the whole settings page (no tunnel may start).
    Tunnels,
    /// Terminal: the input history's mode (held to "this session only" or "off").
    EditorHistory,
    /// Terminal: starting evidence logs automatically (no log may start).
    Recording,
    /// General: "Keep shells running in the background".
    PersistentSessions,
    /// Terminal: the clipboard history (held off).
    ClipboardHistory,
    /// Hosts: shared ssh connections (`deny ssh.share`).
    ConnectionSharing,
    /// Hosts: the system state when connecting (`deny ssh.state`).
    ConnectionState,
}

/// The rights engine of one policy, made once. Equal when the rules are equal.
#[derive(Clone)]
struct PolicyEngine(Arc<Engine>);

impl PolicyEngine {
    fn new(rights: &RightsPolicy) -> Self {
        let mut engine = Engine::new();
        engine.load_policy(rights.clone());
        Self(Arc::new(engine))
    }
}

impl std::fmt::Debug for PolicyEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PolicyEngine")
    }
}

impl PartialEq for PolicyEngine {
    fn eq(&self, other: &Self) -> bool {
        self.0.policy() == other.0.policy()
    }
}

impl Eq for PolicyEngine {}

/// What the policy says. `Policy::unrestricted()` when there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    rights: RightsPolicy,
    engine: PolicyEngine,
    /// `[[allowed_plugin]]`: `None`: any plugin; `Some(list)`: only those matching an entry
    /// (none if the list is empty).
    pub listed: Option<Vec<AllowedPlugin>>,
    /// `[plugins] store_mib`: the most a plugin's key-value store holds, in bytes (0: no store).
    pub plugin_store: usize,
    /// `[[plugin_repo]]`: repositories every user gets.
    pub repos: Vec<PolicyRepo>,
    pub ai: AiPolicy,
    /// `[remote] preset_relays`: relays every user gets.
    pub preset_relays: Vec<Relay>,
    /// `[remote] max_guest_minutes`: the longest guest access.
    pub max_guest_minutes: u64,
    /// `[remote] require_security_key`: paired devices need their security key every time.
    pub require_security_key: bool,
    /// `[secrets]`: limits on the vault's lock rules (only ever tighter).
    pub secrets: crate::modules::secrets::session::SecretsPolicy,
}

impl Policy {
    fn with_rights(rights: RightsPolicy) -> Self {
        Self {
            engine: PolicyEngine::new(&rights),
            rights,
            listed: None,
            plugin_store: crate::plugin::store::MAX_TOTAL,
            repos: Vec::new(),
            ai: AiPolicy::unrestricted(),
            preset_relays: Vec::new(),
            max_guest_minutes: MAX_GUEST_MINUTES,
            require_security_key: false,
            secrets: Default::default(),
        }
    }

    /// No policy: nothing is restricted.
    pub fn unrestricted() -> Self {
        Self::with_rights(RightsPolicy::default())
    }

    /// The strictest settings (a trusted file that cannot be used): every feature the policy
    /// can switch off is off (the engine's strictest rules: no plugins, no AI, no remote
    /// access), no plugins are listed, no store, levels and redaction held on, no guests and a
    /// security key for every device.
    pub fn strictest() -> Self {
        let mut policy = Self::with_rights(RightsPolicy::strictest());
        policy.listed = Some(Vec::new());
        policy.plugin_store = 0;
        policy.ai = AiPolicy::strictest();
        policy.max_guest_minutes = 0;
        policy.require_security_key = true;
        policy.secrets = crate::modules::secrets::session::SecretsPolicy::strictest();
        policy
    }

    /// The rules of the engine.
    pub fn rights(&self) -> &RightsPolicy {
        &self.rights
    }

    // ---- the decisions of the policy alone (the user's grants are `rights_app`'s) ----

    fn request(right: &str, resource: Option<&str>) -> Request {
        Request {
            subject: Subject::User,
            right: NewRight(right.to_owned()),
            resource: resource.map(str::to_owned),
            why: None,
        }
    }

    /// The engine's decision for the user on `right` and `resource`, from the policy's rules
    /// alone.
    pub fn decide(&self, right: &str, resource: Option<&str>) -> Decision {
        self.engine.0.decide(&Self::request(right, resource))
    }

    /// Whether the policy lets the user use `right` on `resource` (the user's own answers do
    /// not matter here: a policy only takes away).
    pub fn allows(&self, right: &str, resource: Option<&str>) -> bool {
        debug_assert!(
            self.engine
                .0
                .catalog()
                .get(&NewRight(right.to_owned()))
                .is_some(),
            "{right}"
        );
        matches!(
            self.engine.0.decide(&Self::request(right, resource)),
            Decision::Allow | Decision::Ask(_)
        )
    }

    /// Whether the policy leaves `right` to a member of a relay or a paired device in `role`
    /// (`admin`, `approver`, `member`; `own`, `trusted`, `guest`; `viewer`): the catalogue's
    /// roles with the policy laid over them. A role can never ask, so only `Allow` counts.
    pub fn role_allows(&self, role: &str, right: &str) -> bool {
        let request = Request {
            subject: Subject::Relay {
                role: role.to_owned(),
            },
            right: NewRight(right.to_owned()),
            resource: None,
            why: None,
        };
        self.engine.0.decide(&request) == Decision::Allow
    }

    /// Whether `right` can be used on some resource: not denied, not held by a ceiling of
    /// `deny`, and no list that allows nothing. For switches that have no resource (the
    /// settings page greys out what is out of reach for good).
    pub fn may_ever(&self, right: &str) -> bool {
        match self.engine.0.decide(&Self::request(right, None)) {
            Decision::Allow | Decision::Ask(_) => true,
            Decision::Deny(Reason::ResourceNotAllowed) => {
                !self.rights.only.iter().any(|(pattern, list)| {
                    list.is_empty() && pattern.matches(&NewRight(right.to_owned()))
                })
            }
            Decision::Deny(_) => false,
        }
    }

    /// The resources the policy lists for `right` with `only` (the first matching list), or
    /// `None` when it lists none.
    pub fn only_list(&self, right: &str) -> Option<Vec<String>> {
        let right = NewRight(right.to_owned());
        self.rights
            .only
            .iter()
            .find(|(pattern, _)| pattern.matches(&right))
            .map(|(_, list)| list.clone())
    }

    // ---- plugins ----

    /// Plugins may run at all.
    pub fn plugins_allowed(&self) -> bool {
        self.may_ever("plugin.run") && self.may_ever("plugin.install")
    }

    /// Whether plugin `name` may be installed and run. `key`: its verified signing key line
    /// (`None`: unsigned). False whenever plugins are off.
    pub fn plugin_allowed(&self, name: &str, key: Option<&str>) -> bool {
        self.plugins_allowed()
            && self
                .listed
                .as_ref()
                .is_none_or(|list| list.iter().any(|entry| entry.matches(name, key)))
    }

    /// [`Policy::plugin_allowed`] with the reason for the user (install review, install).
    pub fn check_plugin(&self, name: &str, key: Option<&str>) -> Result<(), String> {
        if !self.plugins_allowed() {
            Err(tr("The system policy does not allow plugins.").to_owned())
        } else if self.plugin_allowed(name, key) {
            Ok(())
        } else {
            Err(tr(
                "The system policy does not allow this plugin (its name or signing key is not listed).",
            )
            .to_owned())
        }
    }

    /// Whether a plugin request may go to `host` (lower case) on `port`.
    pub fn network_target_allowed(&self, host: &str, port: u16) -> bool {
        self.allows("net.fetch", Some(&format!("{host}:{port}")))
    }

    /// The most a plugin's key-value store may hold, in bytes (0: plugins have no store).
    pub fn plugin_store_limit(&self) -> usize {
        self.plugin_store
    }

    // ---- input editor ----

    /// The input history's mode for the setting `wanted`: the stricter of it and the policy's.
    pub fn editor_history(&self, wanted: HistoryMode) -> HistoryMode {
        wanted.max(self.history_ceiling())
    }

    /// The most the policy lets the input history keep.
    fn history_ceiling(&self) -> HistoryMode {
        if !self.allows("input.history.memory", None) {
            HistoryMode::Off
        } else if !self.allows("input.history.file", None) {
            HistoryMode::Memory
        } else {
            HistoryMode::File
        }
    }

    // ---- plugin repositories and trust ----

    /// Plugin repositories may be used at all (plugins allowed and `plugin.repo.use` open).
    pub fn repos_allowed(&self) -> bool {
        self.plugins_allowed() && self.may_ever("plugin.repo.use")
    }

    /// The user may add repositories of their own.
    pub fn user_repos_allowed(&self) -> bool {
        self.repos_allowed() && self.may_ever("plugin.repo.add")
    }

    /// Whether a user repository may have the key (fingerprint) `key`.
    pub fn user_repo_key_allowed(&self, key: &str) -> bool {
        self.allows("plugin.repo.add", Some(key))
    }

    /// Repositories or signing keys may be trusted at all.
    pub fn trust_allowed(&self) -> bool {
        self.plugins_allowed()
            && (self.may_ever("plugin.trust.repo") || self.may_ever("plugin.trust.key"))
    }

    /// Whether the repository at `url` (normalized) may be trusted.
    pub fn repo_trust_allowed(&self, url: &str) -> bool {
        self.plugins_allowed() && self.allows("plugin.trust.repo", Some(url))
    }

    /// Whether the signing key line `key` may be trusted.
    pub fn key_trust_allowed(&self, key: &str) -> bool {
        self.plugins_allowed() && self.allows("plugin.trust.key", Some(key))
    }

    /// Whether the repository at `url` (normalized) with the pinned key line `key` may be used,
    /// with the reason for the user. Checked again before every request.
    pub fn check_repo(&self, origin: RepoOrigin, url: &str, key: &str) -> Result<(), String> {
        if !self.plugins_allowed() {
            return Err(tr("The system policy does not allow plugins.").to_owned());
        }
        if !self.may_ever("plugin.repo.use") {
            return Err(tr("The system policy does not allow plugin repositories.").to_owned());
        }
        match origin {
            RepoOrigin::Policy
                if !self
                    .repos
                    .iter()
                    .any(|repo| repo.url == url && repo.key == key) =>
            {
                Err(tr("The system policy no longer lists this repository.").to_owned())
            }
            RepoOrigin::User if !self.may_ever("plugin.repo.add") => {
                Err(tr("The system policy does not allow repositories of your own.").to_owned())
            }
            RepoOrigin::User if !self.user_repo_key_allowed(key) => {
                Err(tr("The system policy does not allow repositories with this key.").to_owned())
            }
            _ => Ok(()),
        }
    }

    /// Whether the policy holds `setting` (the settings show it greyed out).
    pub fn locked(&self, setting: Locked) -> bool {
        match setting {
            Locked::CheckUpdates => !self.may_ever("updates.check"),
            Locked::Plugins => !self.plugins_allowed(),
            Locked::Automatic => !self.may_ever("rules.auto"),
            Locked::PluginRules => {
                !self.may_ever("rules.plugin") || !self.may_ever("rules.suggest")
            }
            Locked::Repos => !self.repos_allowed(),
            Locked::UserRepos => !self.user_repos_allowed(),
            Locked::TrustedSources => !self.trust_allowed(),
            Locked::Tunnels => !crate::tunnels::Kind::ALL
                .iter()
                .any(|kind| self.allows("tunnel.start", Some(kind.id()))),
            Locked::EditorHistory => self.history_ceiling() != HistoryMode::File,
            Locked::Recording => !self.allows("evidence.record", None),
            Locked::PersistentSessions => !self.allows("session.persist", None),
            Locked::ClipboardHistory => !self.allows("clipboard.history", None),
            Locked::ConnectionSharing => !self.allows("ssh.share", None),
            Locked::ConnectionState => !self.allows("ssh.state", None),
        }
    }

    /// What applies, as label and value (the Policy page, `patina --check-policy`).
    pub fn summary(&self) -> Vec<(String, String)> {
        let list = |items: &[String]| {
            if items.is_empty() {
                tr("None").to_owned()
            } else {
                items.join(", ")
            }
        };
        let mut rows = Vec::new();
        let named = |patterns: &[RightPattern]| -> Vec<String> {
            patterns.iter().map(ToString::to_string).collect()
        };
        rows.push((
            tr("Rights denied").to_owned(),
            list(&named(&self.rights.deny)),
        ));
        rows.push((
            tr("Rights the user cannot change").to_owned(),
            list(&named(&self.rights.lock)),
        ));
        for (pattern, level) in &self.rights.ceiling {
            rows.push((
                fill(
                    tr("Most open level of {right}"),
                    &[("right", pattern.as_str())],
                ),
                level.id().to_owned(),
            ));
        }
        for (pattern, items) in &self.rights.only {
            rows.push((
                fill(tr("{right} only on"), &[("right", pattern.as_str())]),
                list(items),
            ));
        }
        for (pattern, items) in &self.rights.never {
            rows.push((
                fill(tr("{right} never on"), &[("right", pattern.as_str())]),
                list(items),
            ));
        }
        let plugins = match &self.listed {
            None => tr("Any").to_owned(),
            Some(list) if list.is_empty() => tr("None").to_owned(),
            Some(list) => {
                let names: Vec<String> = list.iter().map(AllowedPlugin::shown).collect();
                fill(tr("Only these: {list}"), &[("list", &names.join(", "))])
            }
        };
        rows.push((tr("Plugins that may be installed").to_owned(), plugins));
        if self.plugin_store != crate::plugin::store::MAX_TOTAL {
            rows.push((
                tr("Plugin store size").to_owned(),
                fill(
                    tr("{mib} MiB"),
                    &[("mib", &(self.plugin_store >> 20).to_string())],
                ),
            ));
        }
        if !self.repos.is_empty() {
            let names: Vec<&str> = self.repos.iter().map(|r| r.name.as_str()).collect();
            rows.push((
                tr("Repositories set by the administrator").to_owned(),
                names.join(", "),
            ));
        }
        rows.extend(self.ai_summary());
        if !self.preset_relays.is_empty() {
            let names: Vec<&str> = self.preset_relays.iter().map(|r| r.name.as_str()).collect();
            rows.push((tr("Preset relays").to_owned(), names.join(", ")));
        }
        if self.max_guest_minutes != MAX_GUEST_MINUTES {
            rows.push((
                tr("Longest guest access").to_owned(),
                if self.max_guest_minutes == 0 {
                    tr("No guests").to_owned()
                } else {
                    fill(
                        tr("{minutes} min"),
                        &[("minutes", &self.max_guest_minutes.to_string())],
                    )
                },
            ));
        }
        if self.require_security_key {
            rows.push((
                tr("Security key for paired devices").to_owned(),
                tr("Required for every connection").to_owned(),
            ));
        }
        rows.extend(self.secrets_summary());
        rows
    }

    /// The summary lines of `[secrets]`: only the limits the policy sets.
    fn secrets_summary(&self) -> Vec<(String, String)> {
        use crate::modules::secrets::session::QuickCeiling;
        let p = &self.secrets;
        let mut rows = Vec::new();
        let minutes = |m: u32| fill(tr("{minutes} min"), &[("minutes", &m.to_string())]);
        if let Some(m) = p.max_idle_minutes {
            rows.push((tr("Vault locks after at most").to_owned(), minutes(m)));
        }
        if let Some(h) = p.max_unlocked_hours {
            rows.push((
                tr("Vault must be unlocked again after at most").to_owned(),
                fill(tr("{hours} h"), &[("hours", &h.to_string())]),
            ));
        }
        if p.force_screen_lock {
            rows.push((
                tr("Vault locks with the screen").to_owned(),
                tr("Always on").to_owned(),
            ));
        }
        if let Some(m) = p.max_pending_minutes {
            rows.push((
                tr("Pending accesses expire after at most").to_owned(),
                minutes(m),
            ));
        }
        if let Some(ceiling) = p.quick_unlock {
            rows.push((
                tr("Quick unlock").to_owned(),
                match ceiling {
                    QuickCeiling::Off => tr("Not allowed").to_owned(),
                    QuickCeiling::TpmOnly => tr("Only with the TPM").to_owned(),
                },
            ));
        }
        if let Some(s) = p.max_clipboard_seconds {
            rows.push((
                tr("A copied secret leaves the clipboard after at most").to_owned(),
                fill(tr("{seconds} s"), &[("seconds", &s.to_string())]),
            ));
        }
        rows
    }

    /// The summary lines of the classification keys of `[ai]`: only those the policy sets.
    fn ai_summary(&self) -> Vec<(String, String)> {
        let held = |on: bool| {
            if on {
                tr("Always on").to_owned()
            } else {
                tr("Off").to_owned()
            }
        };
        let mut rows = Vec::new();
        if let Some(on) = self.ai.levels {
            rows.push((tr("AI classification levels").to_owned(), held(on)));
        }
        if let Some(names) = &self.ai.level_names {
            rows.push((tr("AI level names").to_owned(), names.join(", ")));
        }
        if let Some(on) = self.ai.redact {
            rows.push((tr("AI redaction").to_owned(), held(on)));
        }
        if let Some(categories) = &self.ai.redact_categories {
            let shown: Vec<&str> = categories.iter().map(|c| tr(c.label())).collect();
            rows.push((tr("AI redaction covers").to_owned(), shown.join(", ")));
        }
        rows
    }
}

#[cfg(test)]
impl Policy {
    /// Tests: the policy of these lines of the `[rights]` table.
    pub fn rules(lines: &str) -> Policy {
        let parsed = parse(&format!("version = 3\n[rights]\n{lines}\n"));
        assert_eq!(parsed.broken, None, "{lines}");
        assert_eq!(parsed.problems, [], "{lines}");
        parsed.policy
    }

    /// Tests: these rights (patterns) denied.
    pub fn denying(patterns: &[&str]) -> Policy {
        let list: Vec<String> = patterns.iter().map(|p| format!("\"{p}\"")).collect();
        Policy::rules(&format!("deny = [{}]", list.join(", ")))
    }
}

// ---------------------------------------------------------------------------
// Problems and states
// ---------------------------------------------------------------------------

/// Something in the file Patina did not take as it stands (the policy still applies).
/// Keys and entries from the file are shown as one short line without hidden characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// A setting or section Patina does not know: ignored.
    Unknown { line: usize, key: String },
    /// A value Patina does not understand: that setting is as strict as possible.
    Invalid { line: usize, key: String },
    /// A setting given twice: it is as strict as possible.
    Twice { line: usize, key: String },
    /// A rule that names no right Patina has (the rule stays: a module may add it).
    NoRight { line: usize, entry: String },
    /// An `[[allowed_plugin]]` (starting at `line`) without a valid name or key: left out.
    BadPlugin { line: usize },
    /// A `[[plugin_repo]]` (starting at `line`) without a valid name, address or key, or with
    /// an address given before: left out.
    BadRepo { line: usize },
    /// More entries than `count` in `key`: the rest is left out.
    TooMany { key: &'static str, count: usize },
    /// `version` is newer than this Patina knows.
    Newer { version: i64 },
    /// This many more problems were found (only the first `MAX_PROBLEMS` are kept).
    More { count: usize },
}

impl Problem {
    /// One line for the Policy page and `patina --check-policy`.
    pub fn text(&self) -> String {
        let number = |line: &usize| line.to_string();
        match self {
            Problem::Unknown { line, key } => fill(
                tr("Line {line}: unknown setting “{key}” (ignored)."),
                &[("line", &number(line)), ("key", key)],
            ),
            Problem::Invalid { line, key } => fill(
                tr("Line {line}: invalid value for “{key}”; the strictest value applies."),
                &[("line", &number(line)), ("key", key)],
            ),
            Problem::Twice { line, key } => fill(
                tr("Line {line}: “{key}” is given twice; the strictest value applies."),
                &[("line", &number(line)), ("key", key)],
            ),
            Problem::NoRight { line, entry } => fill(
                tr("Line {line}: “{entry}” names no right of this Patina (kept, in case a module adds it)."),
                &[("line", &number(line)), ("entry", entry)],
            ),
            Problem::BadPlugin { line } => fill(
                tr("Line {line}: plugin entry without a valid name or key (left out)."),
                &[("line", &number(line))],
            ),
            Problem::BadRepo { line } => fill(
                tr("Line {line}: plugin repository without a valid name, address or key, or given twice (left out)."),
                &[("line", &number(line))],
            ),
            Problem::TooMany { key, count } => fill(
                tr("More than {count} entries in “{key}”; the rest is left out."),
                &[("count", &count.to_string()), ("key", key)],
            ),
            Problem::Newer { version } => fill(
                tr("The policy was written for a newer Patina (version {version}); settings it does not know are ignored."),
                &[("version", &version.to_string())],
            ),
            Problem::More { count } => {
                fill(tr("and {count} more"), &[("count", &count.to_string())])
            }
        }
    }
}

/// Why a file that is there is not trusted (and so ignored).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Untrusted {
    NotOwner,
    Writable,
    Link,
    UnsafeFolder,
    NotRegular,
}

impl Untrusted {
    /// For the user (completes "… is ignored: {reason}").
    pub fn reason(self) -> &'static str {
        match self {
            Untrusted::NotOwner => tr("it is not owned by root"),
            Untrusted::Writable => tr("users other than root can change it"),
            Untrusted::Link => tr("it or a folder above it is a symbolic link"),
            Untrusted::UnsafeFolder => {
                tr("a folder above it is not owned by root or others can change it")
            }
            Untrusted::NotRegular => tr("it is not a regular file"),
        }
    }

    /// For the log (English).
    fn id(self) -> &'static str {
        match self {
            Untrusted::NotOwner => "not owned by root",
            Untrusted::Writable => "writable by others",
            Untrusted::Link => "symbolic link",
            Untrusted::UnsafeFolder => "unsafe folder",
            Untrusted::NotRegular => "not a regular file",
        }
    }
}

/// Why a trusted file cannot be used (the strictest settings apply).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unusable {
    PermissionDenied,
    TooLarge,
    NotUtf8,
    /// Another error while opening or reading it.
    Io(String),
    /// The first line that is not understood, or holds a rule that is not one.
    Line(usize),
    /// Not in the format of this Patina: `version = 3` is missing (a 2.x file).
    OldFormat,
}

impl Unusable {
    /// For the user (completes "… cannot be used ({reason})").
    pub fn reason(&self) -> String {
        match self {
            Unusable::PermissionDenied => tr("permission denied").to_owned(),
            Unusable::TooLarge => tr("the file is too large").to_owned(),
            Unusable::NotUtf8 => tr("the file is not valid UTF-8").to_owned(),
            Unusable::Io(error) => error.clone(),
            Unusable::Line(line) => fill(
                tr("line {line} is not understood"),
                &[("line", &line.to_string())],
            ),
            Unusable::OldFormat => {
                tr("it is not in the format of Patina 3 (“version = 3” is missing)").to_owned()
            }
        }
    }

    /// For the log (English, no file content).
    fn id(&self) -> String {
        match self {
            Unusable::PermissionDenied => "permission denied".to_owned(),
            Unusable::TooLarge => "too large".to_owned(),
            Unusable::NotUtf8 => "not UTF-8".to_owned(),
            Unusable::Io(_) => "read error".to_owned(),
            Unusable::Line(line) => format!("line {line} not understood"),
            Unusable::OldFormat => "old format".to_owned(),
        }
    }
}

/// Where the system policy stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// No file (or a folder on the way is missing): nothing is restricted.
    Absent,
    /// In effect, with the problems found (at most `MAX_PROBLEMS + 1`).
    Active { problems: Vec<Problem> },
    /// There but not trusted: nothing is restricted.
    Ignored(Untrusted),
    /// Trusted but not usable: the strictest settings apply.
    Strictest(Unusable),
}

/// A policy and where it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub policy: Policy,
    pub status: Status,
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// What [`parse`] made of a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    /// `Policy::strictest()` when `broken` is set.
    pub policy: Policy,
    pub problems: Vec<Problem>,
    /// Why the whole file gives the strictest settings.
    pub broken: Option<Unusable>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Table {
    Top,
    Rights,
    Plugins,
    Ai,
    Remote,
    Secrets,
    AllowedPlugin,
    PluginRepo,
    Unknown,
}

/// An `[[allowed_plugin]]` being read.
struct Draft {
    line: usize,
    name: Option<String>,
    key: Option<String>,
    bad: bool,
    seen: BTreeSet<String>,
}

/// A `[[plugin_repo]]` being read.
struct RepoDraft {
    line: usize,
    name: Option<String>,
    url: Option<String>,
    key: Option<String>,
    bad: bool,
    seen: BTreeSet<String>,
}

struct Reader {
    rights: RightsPolicy,
    policy: Policy,
    catalog: Catalog,
    version: Option<i64>,
    /// Anything but blank lines and `version` was there.
    content: bool,
    /// An `[[allowed_plugin]]` header was seen: only listed plugins are allowed.
    listed: bool,
    allowed: Vec<AllowedPlugin>,
    allowed_full: bool,
    draft: Option<Draft>,
    repo_draft: Option<RepoDraft>,
    repos_full: bool,
    seen: HashSet<(Table, String)>,
    problems: Vec<Problem>,
    more: usize,
}

/// A key or entry of the file as a problem shows it.
fn shown(text: &str) -> String {
    crate::cleantext::one_line_max(text, 40)
}

/// Reads `pattern=rest` of a rule line: the pattern before the first `=`.
fn split_rule(entry: &str) -> Option<(RightPattern, &str)> {
    let (pattern, rest) = entry.split_once('=')?;
    Some((RightPattern::parse(pattern.trim()).ok()?, rest.trim()))
}

/// Adds `items` of the list `key` to `lists`, one list per pattern in order of first use.
fn add_to(lists: &mut Vec<(RightPattern, Vec<String>)>, pattern: RightPattern, item: &str) {
    let at = match lists.iter().position(|(p, _)| *p == pattern) {
        Some(at) => at,
        None => {
            lists.push((pattern, Vec::new()));
            lists.len() - 1
        }
    };
    if !item.is_empty() && !lists[at].1.iter().any(|have| have == item) {
        lists[at].1.push(item.to_owned());
    }
}

impl Reader {
    fn new() -> Self {
        Self {
            rights: RightsPolicy::default(),
            policy: Policy::unrestricted(),
            catalog: Catalog::builtin(),
            version: None,
            content: false,
            listed: false,
            allowed: Vec::new(),
            allowed_full: false,
            draft: None,
            repo_draft: None,
            repos_full: false,
            seen: HashSet::new(),
            problems: Vec::new(),
            more: 0,
        }
    }

    fn problem(&mut self, problem: Problem) {
        if self.problems.len() < MAX_PROBLEMS {
            self.problems.push(problem);
        } else {
            self.more += 1;
        }
    }

    /// Notes a rule entry that names no right of the built-in catalogue.
    fn check_known(&mut self, line: usize, pattern: &RightPattern) {
        if !self
            .catalog
            .entries()
            .any(|entry| pattern.matches(&entry.right))
        {
            self.problem(Problem::NoRight {
                line,
                entry: shown(pattern.as_str()),
            });
        }
    }

    /// Makes the setting `key` of `table` as strict as possible; false for a key Patina does
    /// not know.
    fn strictest_setting(&mut self, table: Table, key: &str) -> bool {
        match (table, key) {
            (Table::Top, "version") => {}
            (Table::Plugins, "store_mib") => self.policy.plugin_store = 0,
            (Table::Ai, key) => return self.policy.ai.make_strictest(key),
            (Table::Remote, "preset_relays") => self.policy.preset_relays = Vec::new(),
            (Table::Remote, "max_guest_minutes") => self.policy.max_guest_minutes = 0,
            (Table::Remote, "require_security_key") => self.policy.require_security_key = true,
            (Table::Secrets, key) => return strictest_secrets(&mut self.policy.secrets, key),
            _ => return false,
        }
        true
    }

    /// Reads a key of `[rights]`; false if it or its value is not a rule (the file is then
    /// not usable: a rule that cannot be read cannot be left out, it might have been the one
    /// that counts).
    fn rights_pair(&mut self, line: usize, key: &str, value: Value) -> bool {
        let Value::Array(items) = value else {
            return false;
        };
        if items.len() > MAX_RULES {
            return false;
        }
        match key {
            "deny" | "lock" => {
                let mut patterns = Vec::new();
                for item in &items {
                    let Ok(pattern) = RightPattern::parse(item.trim()) else {
                        return false;
                    };
                    self.check_known(line, &pattern);
                    if !patterns.contains(&pattern) {
                        patterns.push(pattern);
                    }
                }
                if key == "deny" {
                    self.rights.deny = patterns;
                } else {
                    self.rights.lock = patterns;
                }
            }
            "ceiling" => {
                let mut ceilings: Vec<(RightPattern, Level)> = Vec::new();
                for item in &items {
                    let Some((pattern, level)) = split_rule(item) else {
                        return false;
                    };
                    let Some(level) = Level::from_id(level) else {
                        return false;
                    };
                    self.check_known(line, &pattern);
                    match ceilings.iter_mut().find(|(p, _)| *p == pattern) {
                        // The same pattern twice: the stricter level.
                        Some((_, have)) => *have = (*have).max(level),
                        None => ceilings.push((pattern, level)),
                    }
                }
                self.rights.ceiling = ceilings;
            }
            "only" | "never" => {
                let mut lists = Vec::new();
                for item in &items {
                    let Some((pattern, resource)) = split_rule(item) else {
                        return false;
                    };
                    if !resource.is_empty() && !patina_rights::valid_resource_pattern(resource) {
                        return false;
                    }
                    // A relay's fingerprint in the form the relay client asks with.
                    let canonical;
                    let resource = match RelayFingerprint::parse(resource) {
                        Some(fp) if pattern.as_str() == "remote.relay.connect" => {
                            canonical = fp.as_str().to_owned();
                            canonical.as_str()
                        }
                        _ => resource,
                    };
                    self.check_known(line, &pattern);
                    add_to(&mut lists, pattern, resource);
                }
                if lists.iter().any(|(_, list)| list.len() > MAX_RULES) {
                    return false;
                }
                if key == "only" {
                    self.rights.only = lists;
                } else {
                    self.rights.never = lists;
                }
            }
            _ => return false,
        }
        true
    }

    /// Reads one pair; false: the file is not usable.
    fn pair(&mut self, table: Table, line: usize, key: &str, value: Value) -> bool {
        match table {
            Table::AllowedPlugin => {
                self.plugin_entry(key, value);
                return true;
            }
            Table::PluginRepo => {
                self.repo_entry(key, value);
                return true;
            }
            // The section was reported once; its content is skipped.
            Table::Unknown => return true,
            _ => {}
        }
        if table != Table::Top || key != "version" {
            self.content = true;
        }
        if !self.seen.insert((table, key.to_owned())) {
            // A rule given twice cannot be merged safely.
            if table == Table::Rights {
                return false;
            }
            let problem = if self.strictest_setting(table, key) {
                Problem::Twice {
                    line,
                    key: shown(key),
                }
            } else {
                Problem::Unknown {
                    line,
                    key: shown(key),
                }
            };
            self.problem(problem);
            return true;
        }
        if table == Table::Rights {
            return self.rights_pair(line, key, value);
        }
        let understood = match (table, key, value) {
            (Table::Top, "version", Value::Int(version)) => {
                self.version = Some(version);
                if version > VERSION {
                    self.problem(Problem::Newer { version });
                }
                version >= 1
            }
            // Only ever lowers the limit: more than the default is the default.
            (Table::Plugins, "store_mib", Value::Int(mib)) if mib >= 0 => {
                self.policy.plugin_store = usize::try_from(mib)
                    .ok()
                    .and_then(|mib| mib.checked_mul(1 << 20))
                    .map_or(crate::plugin::store::MAX_TOTAL, |bytes| {
                        bytes.min(crate::plugin::store::MAX_TOTAL)
                    });
                true
            }
            (Table::Ai, key, value) => self.policy.ai.apply(key, value),
            (Table::Remote, "preset_relays", Value::Array(items)) if items.len() <= MAX_PRESET => {
                let parsed: Option<Vec<Relay>> = items.iter().map(|i| preset_relay(i)).collect();
                match parsed {
                    Some(list) => {
                        self.policy.preset_relays = list;
                        true
                    }
                    None => false,
                }
            }
            (Table::Remote, "max_guest_minutes", Value::Int(minutes)) if minutes >= 0 => {
                self.policy.max_guest_minutes = (minutes as u64).min(MAX_GUEST_MINUTES);
                true
            }
            (Table::Remote, "require_security_key", Value::Bool(on)) => {
                self.policy.require_security_key = on;
                true
            }
            (Table::Secrets, key, value) => apply_secrets(&mut self.policy.secrets, key, value),
            _ => false,
        };
        if !understood {
            if table == Table::Top && key == "version" {
                // A version that is no number, or older than this format.
                self.version = Some(0);
            }
            let problem = if self.strictest_setting(table, key) {
                Problem::Invalid {
                    line,
                    key: shown(key),
                }
            } else {
                Problem::Unknown {
                    line,
                    key: shown(key),
                }
            };
            self.problem(problem);
        }
        true
    }

    fn plugin_entry(&mut self, key: &str, value: Value) {
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        if !draft.seen.insert(key.to_owned()) {
            draft.bad = true;
            return;
        }
        match (key, value) {
            ("name", Value::Str(name)) if valid_name(&name) => draft.name = Some(name),
            ("key", Value::Str(text)) => {
                let text = text.trim();
                if key_ok(text) {
                    draft.key = Some(text.to_owned());
                } else {
                    draft.bad = true;
                }
            }
            _ => draft.bad = true,
        }
    }

    fn repo_entry(&mut self, key: &str, value: Value) {
        let Some(draft) = self.repo_draft.as_mut() else {
            return;
        };
        if !draft.seen.insert(key.to_owned()) {
            draft.bad = true;
            return;
        }
        match (key, value) {
            ("name", Value::Str(name)) if one_line(&name, MAX_REPO_NAME) => {
                draft.name = Some(name);
            }
            ("url", Value::Str(text)) => match RepoUrl::parse(text.trim()) {
                Ok(url) => draft.url = Some(url.as_str().to_owned()),
                Err(_) => draft.bad = true,
            },
            ("key", Value::Str(text)) if key_ok(text.trim()) => {
                draft.key = Some(text.trim().to_owned());
            }
            _ => draft.bad = true,
        }
    }

    fn finish_repo_draft(&mut self) {
        let Some(draft) = self.repo_draft.take() else {
            return;
        };
        let taken = |url: &str| self.policy.repos.iter().any(|repo| repo.url == url);
        match (draft.bad, draft.name, draft.url, draft.key) {
            (false, Some(name), Some(url), Some(key)) if !taken(&url) => {
                if self.policy.repos.len() < MAX_POLICY_REPOS {
                    self.policy.repos.push(PolicyRepo { name, url, key });
                } else if !self.repos_full {
                    self.repos_full = true;
                    self.problem(Problem::TooMany {
                        key: "plugin_repo",
                        count: MAX_POLICY_REPOS,
                    });
                }
            }
            _ => self.problem(Problem::BadRepo { line: draft.line }),
        }
    }

    fn finish_draft(&mut self) {
        self.finish_repo_draft();
        let Some(draft) = self.draft.take() else {
            return;
        };
        if draft.bad || (draft.name.is_none() && draft.key.is_none()) {
            self.problem(Problem::BadPlugin { line: draft.line });
        } else if self.allowed.len() < MAX_ALLOWED_PLUGINS {
            self.allowed.push(AllowedPlugin {
                name: draft.name,
                key: draft.key,
            });
        } else if !self.allowed_full {
            self.allowed_full = true;
            self.problem(Problem::TooMany {
                key: "allowed_plugin",
                count: MAX_ALLOWED_PLUGINS,
            });
        }
    }

    fn close_problems(&mut self) {
        if self.more > 0 {
            self.problems.push(Problem::More { count: self.more });
            self.more = 0;
        }
    }

    fn finish(mut self) -> Parsed {
        self.finish_draft();
        self.close_problems();
        // A file with rules or settings but not in this format: a 2.x file (its keys mean
        // nothing here) must never loosen anything.
        if self.content && self.version.is_none_or(|v| v < VERSION) {
            return self.broken(Unusable::OldFormat);
        }
        self.add_preset_relays();
        let mut policy = self.policy;
        policy.listed = self.listed.then_some(self.allowed);
        policy.engine = PolicyEngine::new(&self.rights);
        policy.rights = self.rights;
        Parsed {
            policy,
            problems: self.problems,
            broken: None,
        }
    }

    /// The relays the policy presets are always allowed where `only` limits the relays: their
    /// hosts and fingerprints go into the list.
    fn add_preset_relays(&mut self) {
        let Some((_, list)) = self
            .rights
            .only
            .iter_mut()
            .find(|(pattern, _)| pattern.as_str() == "remote.relay.connect")
        else {
            return;
        };
        for relay in &self.policy.preset_relays {
            for entry in [relay.host.clone(), relay.fingerprint.as_str().to_owned()] {
                if !list.contains(&entry) {
                    list.push(entry);
                }
            }
        }
    }

    fn broken(mut self, why: Unusable) -> Parsed {
        self.close_problems();
        Parsed {
            policy: Policy::strictest(),
            problems: self.problems,
            broken: Some(why),
        }
    }
}

/// Reads `name=patina-relay://…` (the invitation line without a code).
pub(crate) fn preset_relay(item: &str) -> Option<Relay> {
    let (name, url) = item.split_once('=')?;
    // An invitation line without its code (a placeholder of the right form stands in).
    if url.contains("code=") {
        return None;
    }
    let url = format!("{url}&code={}", "a".repeat(32));
    let invite = crate::remote::paths::relays::parse_invite(&url)?;
    let relay = Relay {
        name: name.trim().to_owned(),
        host: invite.host,
        port: invite.port,
        mode: invite.mode,
        path: invite.path,
        fingerprint: invite.fingerprint,
    };
    relay.valid().then_some(relay)
}

/// Reads a policy text (never fails; also the entry point of the fuzz target).
pub fn parse(text: &str) -> Parsed {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut reader = Reader::new();
    let mut table = Table::Top;
    let mut index = 0;
    while index < lines.len() {
        let number = index + 1;
        let line = parse_line(lines[index]);
        index += 1;
        let (key, value) = match line {
            None => return reader.broken(Unusable::Line(number)),
            Some(Line::Blank) => continue,
            Some(Line::Table(name)) => {
                reader.finish_draft();
                reader.content = true;
                table = match name.as_str() {
                    "rights" => Table::Rights,
                    "plugins" => Table::Plugins,
                    "ai" => Table::Ai,
                    "remote" => Table::Remote,
                    "secrets" => Table::Secrets,
                    _ => Table::Unknown,
                };
                if table == Table::Unknown {
                    reader.problem(Problem::Unknown {
                        line: number,
                        key: format!("[{}]", shown(&name)),
                    });
                }
                continue;
            }
            Some(Line::TableArray(name)) => {
                reader.finish_draft();
                reader.content = true;
                if name == "allowed_plugin" {
                    table = Table::AllowedPlugin;
                    reader.listed = true;
                    reader.draft = Some(Draft {
                        line: number,
                        name: None,
                        key: None,
                        bad: false,
                        seen: BTreeSet::new(),
                    });
                } else if name == "plugin_repo" {
                    table = Table::PluginRepo;
                    reader.repo_draft = Some(RepoDraft {
                        line: number,
                        name: None,
                        url: None,
                        key: None,
                        bad: false,
                        seen: BTreeSet::new(),
                    });
                } else {
                    table = Table::Unknown;
                    reader.problem(Problem::Unknown {
                        line: number,
                        key: format!("[[{}]]", shown(&name)),
                    });
                }
                continue;
            }
            Some(Line::Pair(key, value)) => (key, value),
            Some(Line::ArrayStart(key, first)) => match scan_array(first, &lines[index..]) {
                Ok((items, used)) => {
                    index += used;
                    (key, Value::Array(items))
                }
                Err(_) => return reader.broken(Unusable::Line(number)),
            },
        };
        if !reader.pair(table, number, &key, value) {
            return reader.broken(Unusable::Line(number));
        }
    }
    reader.finish()
}

// ---------------------------------------------------------------------------
// Reading the file
// ---------------------------------------------------------------------------

/// Where the policy is read from: `root` + `etc/patina/policy.toml`, every folder and the
/// file owned by `owner`. A release build only knows [`Source::system`].
pub(crate) struct Source<'a> {
    root: &'a Path,
    owner: u32,
}

impl Source<'static> {
    /// `/etc/patina/policy.toml`, owned by root.
    pub(crate) fn system() -> Self {
        Self {
            root: Path::new("/"),
            owner: 0,
        }
    }
}

impl Source<'_> {
    /// The path of the file.
    pub(crate) fn path(&self) -> std::path::PathBuf {
        self.root.join(FOLDERS[0]).join(FOLDERS[1]).join(FILE)
    }
}

#[cfg(test)]
impl<'a> Source<'a> {
    /// `root/etc/patina/policy.toml`, owned by `owner` (tests: a temporary folder and the
    /// effective user).
    pub(crate) fn at(root: &'a Path, owner: u32) -> Self {
        Self { root, owner }
    }
}

/// Why the file is not used as it stands.
enum Refusal {
    Untrusted(Untrusted),
    Unusable(Unusable),
}

impl From<Untrusted> for Refusal {
    fn from(why: Untrusted) -> Self {
        Refusal::Untrusted(why)
    }
}

fn io_refusal(error: io::Error) -> Refusal {
    Refusal::Unusable(Unusable::Io(error.to_string()))
}

const DIR_FLAGS: i32 = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
/// Without blocking (a FIFO in place of the file never holds up the start) and without
/// becoming the controlling terminal.
const FILE_FLAGS: i32 =
    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC;

/// Opens `name` in the open folder `dir` (never through a link with `O_NOFOLLOW`).
fn open_at(dir: &File, name: &str, flags: i32) -> io::Result<File> {
    use std::ffi::CString;
    use std::os::unix::io::{AsRawFd, FromRawFd};
    let name = CString::new(name)?;
    // SAFETY: `name` is a valid C string and `dir` an open descriptor, both alive for the call.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` was just opened by the call above and nothing else owns it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// A folder on the way: owned by `owner`, nobody else can change it.
fn check_dir(dir: &File, owner: u32) -> Result<(), Refusal> {
    let meta = dir.metadata().map_err(io_refusal)?;
    if meta.uid() != owner || meta.mode() & 0o022 != 0 {
        return Err(Untrusted::UnsafeFolder.into());
    }
    Ok(())
}

/// The file: a regular file owned by `owner` that nobody else can change.
fn check_file(meta: &fs::Metadata, owner: u32) -> Result<(), Untrusted> {
    if !meta.is_file() {
        Err(Untrusted::NotRegular)
    } else if meta.uid() != owner {
        Err(Untrusted::NotOwner)
    } else if meta.mode() & 0o022 != 0 {
        Err(Untrusted::Writable)
    } else {
        Ok(())
    }
}

/// What an error opening `path` (a folder on the way, or the file) means.
fn refused(error: &io::Error, path: &Path, folder: bool) -> Result<Option<String>, Refusal> {
    match error.raw_os_error() {
        Some(libc::ENOENT) => Ok(None),
        Some(libc::ELOOP) => Err(Untrusted::Link.into()),
        // A folder that is a link (`O_NOFOLLOW` with `O_DIRECTORY`) or not a folder at all.
        Some(libc::ENOTDIR) if folder => {
            let link = fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink());
            let why = if link {
                Untrusted::Link
            } else {
                Untrusted::UnsafeFolder
            };
            Err(why.into())
        }
        Some(libc::EACCES) => Err(Refusal::Unusable(Unusable::PermissionDenied)),
        _ => Err(Refusal::Unusable(Unusable::Io(error.to_string()))),
    }
}

/// The text of the file if it is there and trusted.
fn read_trusted(source: &Source<'_>) -> Result<Option<String>, Refusal> {
    let mut path = source.root.to_path_buf();
    let mut dir = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(source.root)
    {
        Ok(dir) => dir,
        Err(error) => return refused(&error, &path, true),
    };
    check_dir(&dir, source.owner)?;
    for part in FOLDERS {
        path.push(part);
        dir = match open_at(&dir, part, DIR_FLAGS) {
            Ok(next) => next,
            Err(error) => return refused(&error, &path, true),
        };
        check_dir(&dir, source.owner)?;
    }
    path.push(FILE);
    let file = match open_at(&dir, FILE, FILE_FLAGS) {
        Ok(file) => file,
        Err(error) => return refused(&error, &path, false),
    };
    let meta = file.metadata().map_err(io_refusal)?;
    check_file(&meta, source.owner)?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(io_refusal)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(Refusal::Unusable(Unusable::TooLarge));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| Refusal::Unusable(Unusable::NotUtf8))
}

/// Checks, reads and parses the policy of `source`; never fails.
pub(crate) fn load(source: &Source<'_>) -> Loaded {
    let text = match read_trusted(source) {
        Ok(Some(text)) => text,
        Ok(None) => {
            return Loaded {
                policy: Policy::unrestricted(),
                status: Status::Absent,
            }
        }
        Err(Refusal::Untrusted(why)) => {
            return Loaded {
                policy: Policy::unrestricted(),
                status: Status::Ignored(why),
            }
        }
        Err(Refusal::Unusable(why)) => {
            return Loaded {
                policy: Policy::strictest(),
                status: Status::Strictest(why),
            }
        }
    };
    let parsed = parse(&text);
    match parsed.broken {
        Some(why) => Loaded {
            policy: Policy::strictest(),
            status: Status::Strictest(why),
        },
        None => Loaded {
            policy: parsed.policy,
            status: Status::Active {
                problems: parsed.problems,
            },
        },
    }
}

// ---------------------------------------------------------------------------
// The policy in effect
// ---------------------------------------------------------------------------

/// The system policy, loaded on first use.
#[cfg(not(any(test, fuzzing)))]
fn loaded() -> &'static Loaded {
    static LOADED: std::sync::OnceLock<Loaded> = std::sync::OnceLock::new();
    LOADED.get_or_init(|| load(&Source::system()))
}

#[cfg(any(test, fuzzing))]
thread_local! {
    /// Tests: the policy of this thread (see `set_for_test`).
    static TEST: std::cell::Cell<Option<&'static Loaded>> = const { std::cell::Cell::new(None) };
}

/// Tests and fuzzing never read the system policy: no policy unless a test set one.
#[cfg(any(test, fuzzing))]
fn loaded() -> &'static Loaded {
    static ABSENT: std::sync::LazyLock<Loaded> = std::sync::LazyLock::new(|| Loaded {
        policy: Policy::unrestricted(),
        status: Status::Absent,
    });
    TEST.with(std::cell::Cell::get).unwrap_or(&*ABSENT)
}

/// Loads the system policy now (at start, before any thread asks for it).
pub fn init() {
    let _ = loaded();
}

/// What the policy file says about kept shells now (see [`fresh_sessions_verdict`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionsVerdict {
    /// No policy, or one in effect that allows them.
    Allowed,
    /// The file is there but cannot be used now (a broken line, unreadable, too large, not
    /// UTF-8): no new shells, but nothing says the running ones must end.
    Unusable,
    /// A policy in effect that forbids them (`deny session.persist`).
    Forbidden,
}

/// The verdict of a loaded policy on kept shells.
pub(crate) fn sessions_verdict(loaded: &Loaded) -> SessionsVerdict {
    match loaded.status {
        Status::Strictest(_) => SessionsVerdict::Unusable,
        _ if loaded.policy.allows("session.persist", None) => SessionsVerdict::Allowed,
        _ => SessionsVerdict::Forbidden,
    }
}

/// What the policy says about kept shells as the file says now: the session service reads it
/// at every connection and every few seconds, while [`current`] is the policy of the process
/// start. Tests and fuzzing never read the system file ([`current`]).
pub fn fresh_sessions_verdict() -> SessionsVerdict {
    #[cfg(not(any(test, fuzzing)))]
    {
        sessions_verdict(&load(&Source::system()))
    }
    #[cfg(any(test, fuzzing))]
    {
        sessions_verdict(loaded())
    }
}

/// The whole policy as the file says now (the session service's remote end looks at it every
/// second, see [`fresh_sessions_verdict`]); a file that cannot be used gives the strictest.
pub fn fresh() -> Policy {
    #[cfg(not(any(test, fuzzing)))]
    {
        load(&Source::system()).policy
    }
    #[cfg(any(test, fuzzing))]
    {
        loaded().policy.clone()
    }
}

/// The policy in effect (cheap: one pointer load after the start).
pub fn current() -> &'static Policy {
    &loaded().policy
}

/// Where the system policy stands.
pub fn status() -> &'static Status {
    &loaded().status
}

/// The notices for the start; none when there is no policy or it is in effect without problems.
pub fn notices() -> Vec<String> {
    match status() {
        Status::Absent => Vec::new(),
        Status::Active { problems } if problems.is_empty() => Vec::new(),
        Status::Active { .. } => {
            vec![tr("The system policy has problems; see Settings → Policy.").to_owned()]
        }
        Status::Ignored(why) => vec![fill(
            tr("The system policy {path} is ignored: {reason}. Ask your administrator."),
            &[("path", SYSTEM_PATH), ("reason", why.reason())],
        )],
        Status::Strictest(why) => vec![fill(
            tr("The system policy {path} cannot be used ({reason}). Patina uses its strictest settings until it is fixed."),
            &[("path", SYSTEM_PATH), ("reason", &why.reason())],
        )],
    }
}

/// One line for the log (English, no content of the file).
pub fn log_line() -> String {
    match status() {
        Status::Absent => "system policy: none".to_owned(),
        Status::Active { problems } => format!(
            "system policy {SYSTEM_PATH}: in effect, {} problem(s)",
            problems.len()
        ),
        Status::Ignored(why) => format!("system policy {SYSTEM_PATH}: ignored ({})", why.id()),
        Status::Strictest(why) => format!(
            "system policy {SYSTEM_PATH}: strictest settings ({})",
            why.id()
        ),
    }
}

// ---------------------------------------------------------------------------
// patina --check-policy
// ---------------------------------------------------------------------------

/// `patina --check-policy [FILE]`: prints what applies and every problem. Without `FILE` the
/// system policy with its trust check; with `FILE` only that file's text (nothing is applied).
/// The exit code: 0 for no policy or one without problems, 1 for a file that is ignored, cannot
/// be used or has problems, 2 for a `FILE` that cannot be read.
pub fn check_cli(file: Option<&Path>) -> i32 {
    let (report, code) = match file {
        None => check_report(&Source::system()),
        Some(file) => check_draft(file),
    };
    print!("{report}");
    code
}

/// The summary lines and the problems for the report.
fn report_details(policy: &Policy, problems: &[Problem]) -> String {
    let mut out = String::new();
    for (label, value) in policy.summary() {
        out += &format!("  {label}: {value}\n");
    }
    if !problems.is_empty() {
        out += tr("Problems:");
        out += "\n";
        for problem in problems {
            out += &format!("  {}\n", problem.text());
        }
    }
    out
}

/// The report on the policy of `source` and the exit code.
pub(crate) fn check_report(source: &Source<'_>) -> (String, i32) {
    let loaded = load(source);
    let mut out = fill(
        tr("System policy: {path}"),
        &[("path", &source.path().display().to_string())],
    );
    out += "\n";
    let (status, code) = match &loaded.status {
        Status::Absent => (tr("none, nothing is restricted").to_owned(), 0),
        Status::Active { problems } => {
            (tr("in effect").to_owned(), i32::from(!problems.is_empty()))
        }
        Status::Ignored(why) => (
            fill(tr("ignored: {reason}"), &[("reason", why.reason())]),
            1,
        ),
        Status::Strictest(why) => (
            fill(
                tr("strictest settings: {reason}"),
                &[("reason", &why.reason())],
            ),
            1,
        ),
    };
    out += &fill(tr("Status: {status}"), &[("status", &status)]);
    out += "\n";
    match &loaded.status {
        Status::Active { problems } => out += &report_details(&loaded.policy, problems),
        Status::Strictest(_) => out += &report_details(&loaded.policy, &[]),
        Status::Absent | Status::Ignored(_) => {}
    }
    (out, code)
}

/// The report on the text of `file` (its owner and folders are not checked, nothing applies).
fn check_draft(file: &Path) -> (String, i32) {
    let mut out = fill(
        tr("File: {path} (only its text is checked: not its owner, and nothing is applied)"),
        &[("path", &file.display().to_string())],
    );
    out += "\n";
    let text = match crate::config::read_bounded(file, MAX_FILE) {
        Ok(Some(text)) => text,
        Ok(None) => {
            out += &fill(
                tr("Status: {status}"),
                &[("status", tr("the file does not exist"))],
            );
            out += "\n";
            return (out, 2);
        }
        Err(error) => {
            out += &fill(tr("Status: {status}"), &[("status", &error.to_string())]);
            out += "\n";
            return (out, 2);
        }
    };
    let parsed = parse(&text);
    let status = match &parsed.broken {
        Some(why) => fill(
            tr("strictest settings: {reason}"),
            &[("reason", &why.reason())],
        ),
        None => tr("in effect").to_owned(),
    };
    out += &fill(tr("Status: {status}"), &[("status", &status)]);
    out += "\n";
    out += &report_details(&parsed.policy, &parsed.problems);
    let code = i32::from(parsed.broken.is_some() || !parsed.problems.is_empty());
    (out, code)
}

/// Tests: `loaded` is this thread's policy from now on (leaked; tests only). Per thread, so
/// tests running at the same time do not disturb each other.
#[cfg(test)]
pub fn set_for_test(loaded: Loaded) {
    let leaked: &'static Loaded = Box::leak(Box::new(loaded));
    TEST.with(|cell| cell.set(Some(leaked)));
}

/// Tests: [`set_for_test`] with `policy` in effect without problems.
#[cfg(test)]
pub fn set_policy_for_test(policy: Policy) {
    set_for_test(Loaded {
        policy,
        status: Status::Active {
            problems: Vec::new(),
        },
    });
}

/// Tests: [`set_policy_for_test`] with the policy of this text (a `[rights]` file).
#[cfg(test)]
pub fn set_text_for_test(text: &str) {
    let parsed = parse(text);
    assert_eq!(parsed.broken, None, "{text}");
    set_policy_for_test(parsed.policy);
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::plugin::fixtures::{KEY_A, KEY_B};
    use crate::shellint::effective_uid;
    use crate::test_dir::TempDir;

    fn policy_of(text: &str) -> Policy {
        let parsed = parse(text);
        assert_eq!(parsed.broken, None, "{text}");
        parsed.policy
    }

    /// A 3.0 file with the given lines under `[rights]`.
    fn rules(lines: &str) -> Policy {
        policy_of(&format!("version = 3\n[rights]\n{lines}\n"))
    }

    /// The reason a text is not usable.
    fn broken(text: &str) -> Unusable {
        let parsed = parse(text);
        assert_eq!(parsed.policy, Policy::strictest(), "{text}");
        parsed.broken.unwrap_or_else(|| panic!("usable: {text}"))
    }

    #[test]
    fn a_clipboard_limit_at_the_top_of_its_range_still_beats_never() {
        use crate::modules::secrets::session::settings::SecretSettings;
        for text in ["300", "600"] {
            let policy = policy_of(&format!(
                "version = 3\n[secrets]\nmax_clipboard_seconds = {text}\n"
            ));
            let never = SecretSettings {
                clipboard_clear_seconds: 0,
                ..SecretSettings::default()
            };
            assert_eq!(
                never.effective(&policy.secrets).clipboard_clear,
                Some(std::time::Duration::from_secs(300)),
                "{text}"
            );
        }
        let none = SecretSettings {
            clipboard_clear_seconds: 0,
            ..SecretSettings::default()
        };
        assert_eq!(
            none.effective(&Policy::unrestricted().secrets)
                .clipboard_clear,
            None
        );
    }

    #[test]
    fn the_example_file_parses_cleanly_and_changes_nothing() {
        let parsed = parse(include_str!("../packaging/policy.example.toml"));
        assert_eq!(parsed.problems, []);
        assert_eq!(parsed.broken, None);
        assert_eq!(parsed.policy, Policy::unrestricted());
    }

    /// The (table, key) pairs of the `toml` blocks of a text; `# key = …` lines count too.
    fn documented_keys(text: &str) -> BTreeSet<(String, String)> {
        let mut keys = BTreeSet::new();
        let (mut in_block, mut table) = (false, String::new());
        for line in text.lines() {
            if line.starts_with("```") {
                in_block = !in_block && line == "```toml";
                table.clear();
                continue;
            }
            let line = line.trim_start_matches('#').trim();
            if line.starts_with('[') {
                table = line.trim_matches(|c| c == '[' || c == ']').to_owned();
            } else if let Some((key, _)) = line.split_once(" = ") {
                let named =
                    !key.is_empty() && key.chars().all(|c| c.is_ascii_lowercase() || c == '_');
                if named && (in_block || !text.contains("```")) {
                    keys.insert((table.clone(), key.to_owned()));
                }
            }
        }
        keys
    }

    #[test]
    fn the_example_file_shows_every_documented_key() {
        let example = documented_keys(include_str!("../packaging/policy.example.toml"));
        let missing: Vec<_> = documented_keys(include_str!("../docs/policy.md"))
            .into_iter()
            .filter(|key| !example.contains(key))
            .collect();
        assert_eq!(missing, Vec::<(String, String)>::new());
    }

    #[test]
    fn the_plugin_store_limit_is_only_ever_lowered() {
        let limit = |text: &str| policy_of(&format!("version = 3\n{text}")).plugin_store_limit();
        assert_eq!(limit(""), crate::plugin::store::MAX_TOTAL);
        assert_eq!(limit("[plugins]\nstore_mib = 4\n"), 4 << 20);
        assert_eq!(limit("[plugins]\nstore_mib = 0\n"), 0);
        assert_eq!(
            limit("[plugins]\nstore_mib = 999999999999\n"),
            crate::plugin::store::MAX_TOTAL
        );
        assert_eq!(limit("[plugins]\nstore_mib = \"big\"\n"), 0);
    }

    #[test]
    fn an_empty_file_restricts_nothing() {
        for text in [
            "",
            "\n\n# only a comment\n",
            "\u{feff}version = 3\n",
            "version = 1\n",
        ] {
            let parsed = parse(text);
            assert_eq!(parsed.problems, [], "{text:?}");
            assert_eq!(parsed.broken, None, "{text:?}");
            assert_eq!(parsed.policy, Policy::unrestricted(), "{text:?}");
        }
    }

    #[test]
    fn a_file_of_the_old_format_is_never_used() {
        // 2.x files have no `version = 3`: their keys mean nothing now, so the file must not
        // loosen (or silently drop) anything.
        for text in [
            "[plugins]\nenabled = false\n",
            "version = 1\n[updates]\nmode = \"off\"\n",
            "version = 2\n[rights]\ndeny = [\"tunnel.*\"]\n",
            "version = \"three\"\n[rights]\ndeny = [\"tunnel.*\"]\n",
            "[rights]\ndeny = [\"tunnel.*\"]\n",
        ] {
            assert_eq!(broken(text), Unusable::OldFormat, "{text:?}");
        }
        assert_eq!(
            parse("version = 3\n[rights]\ndeny = [\"tunnel.*\"]\n").broken,
            None
        );
    }

    #[test]
    fn every_rule_key_reads_its_values() {
        let text = format!(
            "version = 3\n[rights]\ndeny = [\"tunnel.*\", \"updates.install\"]\n\
             lock = [\"ai.chat\"]\nceiling = [\"clipboard.history=ask\", \"rules.auto=deny\"]\n\
             only = [\n  \"net.fetch=API.Example.com:443\",\n  \"net.fetch=*.corp.example:8443\", # team\n]\n\
             never = [\"plugin.repo.use=official\"]\n\
             [plugins]\nstore_mib = 2\n\
             [[allowed_plugin]]\nkey = \"{KEY_A}\"\n\n[[allowed_plugin]]\nname = \"jira-status\"\nkey = \"{KEY_B}\"\n"
        );
        let parsed = parse(&text);
        assert_eq!(parsed.problems, []);
        let policy = parsed.policy;
        assert!(!policy.allows("tunnel.start", None));
        assert!(!policy.allows("updates.install", None));
        assert!(policy.allows("updates.check", None));
        assert_eq!(policy.rights().lock.len(), 1);
        assert_eq!(
            policy.only_list("net.fetch"),
            Some(vec![
                "API.Example.com:443".to_owned(),
                "*.corp.example:8443".to_owned()
            ])
        );
        assert!(policy.allows("net.fetch", Some("api.example.com:443")));
        assert!(policy.allows("net.fetch", Some("x.corp.example:8443")));
        assert!(!policy.allows("net.fetch", Some("api.example.com:8443")));
        assert!(!policy.allows("plugin.repo.use", Some("official")));
        assert_eq!(policy.plugin_store_limit(), 2 << 20);
        assert_eq!(
            policy.listed,
            Some(vec![
                AllowedPlugin {
                    name: None,
                    key: Some(KEY_A.to_owned()),
                },
                AllowedPlugin {
                    name: Some("jira-status".to_owned()),
                    key: Some(KEY_B.to_owned()),
                },
            ])
        );
    }

    #[test]
    fn a_rule_that_cannot_be_read_makes_the_whole_file_strictest() {
        for text in [
            "version = 3\n[rights]\ndeny = \"tunnel.*\"\n",
            "version = 3\n[rights]\ndeny = [\"Tunnel Start\"]\n",
            "version = 3\n[rights]\nceiling = [\"tunnel.start\"]\n",
            "version = 3\n[rights]\nceiling = [\"tunnel.start=sometimes\"]\n",
            "version = 3\n[rights]\nonly = [\"net.fetch\"]\n",
            "version = 3\n[rights]\nonly = [\"net.fetch=a.*.example\"]\n",
            "version = 3\n[rights]\ncolour = [\"x\"]\n",
            "version = 3\n[rights]\ndeny = [\"tunnel.*\"]\ndeny = [\"vpn.*\"]\n",
        ] {
            assert!(matches!(broken(text), Unusable::Line(_)), "{text:?}");
        }
    }

    #[test]
    fn rules_have_a_limit() {
        let many = |n: usize| {
            let items: Vec<String> = (0..n).map(|i| format!("\"a.b{i}\"")).collect();
            format!("version = 3\n[rights]\ndeny = [{}]\n", items.join(", "))
        };
        assert_eq!(parse(&many(MAX_RULES)).broken, None);
        assert!(matches!(broken(&many(MAX_RULES + 1)), Unusable::Line(_)));
    }

    #[test]
    fn a_rule_naming_no_right_is_kept_and_reported() {
        let parsed = parse("version = 3\n[rights]\ndeny = [\"nothing.here\"]\n");
        assert_eq!(parsed.broken, None);
        assert_eq!(
            parsed.problems,
            [Problem::NoRight {
                line: 3,
                entry: "nothing.here".to_owned()
            }]
        );
        assert_eq!(parsed.policy.rights().deny.len(), 1);
    }

    #[test]
    fn an_empty_only_list_allows_nothing_and_two_rules_for_one_right_both_hold() {
        let policy = rules("only = [\"net.fetch=\"]");
        assert!(!policy.may_ever("net.fetch"));
        assert!(!policy.allows("net.fetch", Some("a.example:443")));
        let policy =
            rules("only = [\"net.fetch=a.example:443\"]\nnever = [\"net.fetch=a.example:443\"]");
        assert!(!policy.allows("net.fetch", Some("a.example:443")));
    }

    /// The rule lines of a file from a pool of entries, `only` patterns each used once.
    fn random_rules(r: &mut u64, pool: &[&str], only: &[&str]) -> (Vec<String>, Vec<String>) {
        let mut next = || {
            *r ^= *r << 13;
            *r ^= *r >> 7;
            *r ^= *r << 17;
            *r
        };
        let (mut base, mut extra) = (Vec::new(), Vec::new());
        for entry in pool {
            match next() % 3 {
                0 => base.push((*entry).to_owned()),
                1 => extra.push((*entry).to_owned()),
                _ => {}
            }
        }
        for entry in only {
            match next() % 3 {
                0 => base.push((*entry).to_owned()),
                1 => extra.push((*entry).to_owned()),
                _ => {}
            }
        }
        (base, extra)
    }

    fn rules_text(lines: &[String]) -> String {
        let mut text = String::from("version = 3\n[rights]\n");
        for key in ["deny", "ceiling", "only", "never"] {
            let mine: Vec<String> = lines
                .iter()
                .filter(|l| l.starts_with(key) && l[key.len()..].starts_with(':'))
                .map(|l| format!("\"{}\"", &l[key.len() + 1..]))
                .collect();
            if !mine.is_empty() {
                text += &format!("{key} = [{}]\n", mine.join(", "));
            }
        }
        text
    }

    /// Strictest wins: a file with more `deny`, `ceiling`, `never` entries and `only` lists for
    /// other rights allows nothing the smaller file refuses, and a policy never allows what
    /// no policy at all refuses (it only takes away).
    #[test]
    fn more_rules_never_allow_more_and_a_policy_never_allows_more_than_none() {
        let pool = [
            "deny:tunnel.*",
            "deny:ssh.state",
            "deny:plugin.install",
            "deny:net.fetch",
            "ceiling:pane.send=ask_each",
            "ceiling:net.*=ask",
            "ceiling:ssh.*=deny",
            "ceiling:clipboard.history=ask",
            "never:net.fetch=b.example:443",
            "never:tunnel.start=socks",
            "never:library.use=*",
        ];
        let only = [
            "only:net.fetch=a.example:443",
            "only:tunnel.start=local",
            "only:library.use=https://x.example/l.git",
            "only:vpn.start=office",
            "only:ai.chat=localhost:11434",
        ];
        let resources = [
            None,
            Some("a.example:443"),
            Some("b.example:443"),
            Some("local"),
            Some("socks"),
            Some("https://x.example/l.git"),
            Some("office"),
            Some("localhost:11434"),
        ];
        let open = Policy::unrestricted();
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..200 {
            let (base, extra) = random_rules(&mut seed, &pool, &only);
            let small = policy_of(&rules_text(&base));
            let mut all = base.clone();
            all.extend(extra);
            let big = policy_of(&rules_text(&all));
            for entry in patina_rights::Catalog::builtin().entries() {
                let right = entry.right.as_str();
                for resource in resources {
                    let (s, b, o) = (
                        small.allows(right, resource),
                        big.allows(right, resource),
                        open.allows(right, resource),
                    );
                    assert!(
                        !b || s,
                        "{right} {resource:?}: {all:?} opens what {base:?} refuses"
                    );
                    assert!(
                        !s || o,
                        "{right} {resource:?}: {base:?} opens what no policy refuses"
                    );
                }
            }
        }
    }

    #[test]
    fn a_newer_version_is_read_as_far_as_it_is_understood() {
        let parsed = parse("version = 4\n[rights]\ndeny = [\"tunnel.*\"]\n[future]\nx = 1\n");
        assert_eq!(parsed.broken, None);
        assert_eq!(
            parsed.problems,
            [
                Problem::Newer { version: 4 },
                Problem::Unknown {
                    line: 4,
                    key: "[future]".to_owned()
                }
            ]
        );
        assert!(!parsed.policy.allows("tunnel.start", None));
    }

    #[test]
    fn the_settings_that_are_not_rights_read_their_values() {
        let relay = "work=patina-relay://relay.example:7443?fp=";
        let text = format!(
            "version = 3\n[remote]\nmax_guest_minutes = 30\nrequire_security_key = false\n\
             preset_relays = [\"{relay}{fp}\"]\n",
            fp = "ab".repeat(32).as_str()
        );
        let parsed = parse(&text);
        // Whatever the invitation form is, a file that reads must not be a broken one.
        assert_eq!(parsed.broken, None, "{:?}", parsed.problems);
        assert_eq!(parsed.policy.max_guest_minutes, 30);
        assert!(!parsed.policy.require_security_key);
        for text in [
            "version = 3\n[remote]\nmax_guest_minutes = \"soon\"\n",
            "version = 3\n[remote]\nmax_guest_minutes = -1\n",
        ] {
            let parsed = parse(text);
            assert_eq!(parsed.broken, None);
            assert_eq!(parsed.policy.max_guest_minutes, 0, "{text:?}");
            assert!(matches!(parsed.problems[0], Problem::Invalid { .. }));
        }
        let parsed = parse("version = 3\n[remote]\nrequire_security_key = 1\n");
        assert!(parsed.policy.require_security_key);
        let parsed = parse("version = 3\n[remote]\nmax_guest_minutes = 1\nmax_guest_minutes = 9\n");
        assert_eq!(parsed.policy.max_guest_minutes, 0);
        assert!(matches!(parsed.problems[0], Problem::Twice { .. }));
    }

    #[test]
    fn unknown_tables_and_keys_are_reported_and_ignored() {
        let parsed = parse("version = 3\n[tunnels]\nenabled = false\n[plugins]\ncolour = 1\n");
        assert_eq!(parsed.broken, None);
        assert_eq!(parsed.policy, Policy::unrestricted());
        assert_eq!(
            parsed.problems,
            [
                Problem::Unknown {
                    line: 2,
                    key: "[tunnels]".to_owned()
                },
                Problem::Unknown {
                    line: 5,
                    key: "colour".to_owned()
                }
            ]
        );
    }

    #[test]
    fn a_policy_of_rules_survives_a_copy_and_compares_by_its_rules() {
        let a = rules("deny = [\"tunnel.*\"]");
        let b = rules("deny = [\"tunnel.*\"]");
        assert_eq!(a, b);
        assert_eq!(a.clone(), a);
        assert_ne!(a, Policy::unrestricted());
        assert_ne!(a, rules("deny = [\"vpn.*\"]"));
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// `root/etc/patina/policy.toml` with `text`: folders 755, file 644.
    fn tree(text: &[u8]) -> TempDir {
        let tmp = TempDir::new();
        let patina = tmp.0.join("etc").join("patina");
        fs::create_dir_all(&patina).unwrap();
        set_mode(&tmp.0.join("etc"), 0o755);
        set_mode(&patina, 0o755);
        let file = patina.join("policy.toml");
        fs::write(&file, text).unwrap();
        set_mode(&file, 0o644);
        tmp
    }

    fn file_of(tmp: &TempDir) -> std::path::PathBuf {
        Source::at(&tmp.0, 0).path()
    }

    fn status_at(root: &Path) -> Status {
        load(&Source::at(root, effective_uid())).status
    }

    #[test]
    fn a_trusted_file_is_in_effect() {
        let tmp = tree(b"version = 3\n[rights]\ndeny = [\"rules.auto\"]\n[ai]\nnew = 1\n");
        let loaded = load(&Source::at(&tmp.0, effective_uid()));
        assert!(!loaded.policy.allows("rules.auto", None));
        assert_eq!(
            loaded.status,
            Status::Active {
                problems: vec![Problem::Unknown {
                    line: 5,
                    key: "new".to_owned()
                }]
            }
        );
    }

    #[test]
    fn no_file_is_no_policy() {
        let tmp = tree(b"");
        fs::remove_file(file_of(&tmp)).unwrap();
        assert_eq!(status_at(&tmp.0), Status::Absent);
        fs::remove_dir(tmp.0.join("etc").join("patina")).unwrap();
        let loaded = load(&Source::at(&tmp.0, effective_uid()));
        assert_eq!(loaded.status, Status::Absent);
        assert_eq!(loaded.policy, Policy::unrestricted());
    }

    #[test]
    fn files_and_folders_others_can_change_are_ignored() {
        for mode in [0o664, 0o666, 0o646] {
            let tmp = tree(b"version = 3\n[rights]\ndeny = [\"plugin.*\"]\n");
            set_mode(&file_of(&tmp), mode);
            let loaded = load(&Source::at(&tmp.0, effective_uid()));
            assert_eq!(loaded.status, Status::Ignored(Untrusted::Writable));
            assert_eq!(loaded.policy, Policy::unrestricted());
        }
        for (folder, mode) in [("etc/patina", 0o775), ("etc/patina", 0o777), ("etc", 0o757)] {
            let tmp = tree(b"");
            set_mode(&tmp.0.join(folder), mode);
            assert_eq!(
                status_at(&tmp.0),
                Status::Ignored(Untrusted::UnsafeFolder),
                "{folder} {mode:o}"
            );
        }
        let tmp = tree(b"");
        set_mode(&tmp.0, 0o777);
        assert_eq!(status_at(&tmp.0), Status::Ignored(Untrusted::UnsafeFolder));
        set_mode(&tmp.0, 0o700);
    }

    #[test]
    fn links_are_ignored() {
        let tmp = tree(b"version = 3\n[rights]\ndeny = [\"plugin.*\"]\n");
        let file = file_of(&tmp);
        let real = tmp.0.join("real.toml");
        fs::rename(&file, &real).unwrap();
        std::os::unix::fs::symlink(&real, &file).unwrap();
        assert_eq!(status_at(&tmp.0), Status::Ignored(Untrusted::Link));

        let tmp = tree(b"version = 3\n[rights]\ndeny = [\"plugin.*\"]\n");
        let patina = tmp.0.join("etc").join("patina");
        let real = tmp.0.join("etc").join("real");
        fs::rename(&patina, &real).unwrap();
        std::os::unix::fs::symlink(&real, &patina).unwrap();
        assert_eq!(status_at(&tmp.0), Status::Ignored(Untrusted::Link));

        // Not a folder at all.
        let tmp = tree(b"");
        let patina = tmp.0.join("etc").join("patina");
        fs::remove_dir_all(&patina).unwrap();
        fs::write(&patina, b"").unwrap();
        assert_eq!(status_at(&tmp.0), Status::Ignored(Untrusted::UnsafeFolder));
    }

    #[test]
    fn only_regular_files_are_read() {
        let tmp = tree(b"");
        let file = file_of(&tmp);
        fs::remove_file(&file).unwrap();
        let name = std::ffi::CString::new(file.to_str().unwrap()).unwrap();
        // SAFETY: `name` is a valid C string that lives for the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o644) }, 0);
        set_mode(&file, 0o644);
        // Returns at once (the FIFO is opened without blocking).
        assert_eq!(status_at(&tmp.0), Status::Ignored(Untrusted::NotRegular));

        let tmp = tree(b"");
        let file = file_of(&tmp);
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        set_mode(&file, 0o755);
        assert_eq!(status_at(&tmp.0), Status::Ignored(Untrusted::NotRegular));
    }

    #[test]
    fn the_owner_must_match() {
        let tmp = tree(b"");
        // The first folder already belongs to someone else.
        assert_eq!(
            load(&Source::at(&tmp.0, effective_uid() + 1)).status,
            Status::Ignored(Untrusted::UnsafeFolder)
        );
        let file = file_of(&tmp);
        let meta = fs::metadata(&file).unwrap();
        assert_eq!(check_file(&meta, effective_uid()), Ok(()));
        assert_eq!(
            check_file(&meta, effective_uid() + 1),
            Err(Untrusted::NotOwner)
        );
        let folder = fs::metadata(tmp.0.join("etc")).unwrap();
        assert_eq!(
            check_file(&folder, effective_uid()),
            Err(Untrusted::NotRegular)
        );
        set_mode(&file, 0o646);
        let meta = fs::metadata(&file).unwrap();
        assert_eq!(check_file(&meta, effective_uid()), Err(Untrusted::Writable));
    }

    #[test]
    fn only_a_policy_in_effect_forbids_kept_shells() {
        let verdict = |text: &[u8]| {
            let tmp = tree(text);
            sessions_verdict(&load(&Source::at(&tmp.0, effective_uid())))
        };
        assert_eq!(verdict(b""), SessionsVerdict::Allowed);
        assert_eq!(
            verdict(b"version = 3\n[rights]\ndeny = [\"updates.*\"]\n"),
            SessionsVerdict::Allowed
        );
        assert_eq!(
            verdict(b"version = 3\n[rights]\ndeny = [\"session.persist\"]\n"),
            SessionsVerdict::Forbidden
        );
        assert_eq!(
            verdict(b"version = 3\n[rights]\nonly = [\"session.persist=\"]\n"),
            SessionsVerdict::Forbidden
        );
        // A typo elsewhere, or a file that cannot be read now: no new shells, but the running
        // ones are not ended for it.
        assert_eq!(
            verdict(b"version = 3\n[rights]\ndeny = [\"updates.*\"]\nwhat?\n"),
            SessionsVerdict::Unusable
        );
        assert_eq!(verdict(b"version = 1\n\xff\n"), SessionsVerdict::Unusable);
        // No file, or one that is not trusted: nothing is restricted.
        let tmp = TempDir::new();
        assert_eq!(
            sessions_verdict(&load(&Source::at(&tmp.0, effective_uid()))),
            SessionsVerdict::Allowed
        );
    }

    #[test]
    fn a_trusted_file_that_cannot_be_used_gives_the_strictest_settings() {
        let check = |text: &[u8], expected: Unusable| {
            let tmp = tree(text);
            let loaded = load(&Source::at(&tmp.0, effective_uid()));
            assert_eq!(loaded.status, Status::Strictest(expected));
            assert_eq!(loaded.policy, Policy::strictest());
        };
        check(b"version = 3\n[rights]\nwhat?\n", Unusable::Line(3));
        // A 2.x file: its keys mean nothing now, so it must not loosen anything.
        check(b"[plugins]\nenabled = false\n", Unusable::OldFormat);
        check(
            b"version = 1\n[tunnels]\nenabled = false\n",
            Unusable::OldFormat,
        );
        // A rule that is no rule: not left out, the file is not used.
        check(
            b"version = 3\n[rights]\ndeny = [\"Tunnel Start\"]\n",
            Unusable::Line(3),
        );
        check(b"version = 1\n\xff\n", Unusable::NotUtf8);
        let mut large = vec![b'#'; MAX_FILE as usize];
        large.push(b'\n');
        check(&large, Unusable::TooLarge);
        // Exactly the limit is fine.
        let tmp = tree("#".repeat(MAX_FILE as usize).as_bytes());
        assert_eq!(
            status_at(&tmp.0),
            Status::Active {
                problems: Vec::new()
            }
        );
        // Root reads every file: only an ordinary user sees "permission denied".
        if effective_uid() != 0 {
            let tmp = tree(b"");
            set_mode(&file_of(&tmp), 0o000);
            assert_eq!(
                status_at(&tmp.0),
                Status::Strictest(Unusable::PermissionDenied)
            );
        }
    }

    #[test]
    fn the_check_reports_what_applies_and_the_problems() {
        let tmp = tree(b"version = 3\n[rights]\ndeny = [\"rules.auto\"]\n");
        let (report, code) = check_report(&Source::at(&tmp.0, effective_uid()));
        assert_eq!(code, 0, "{report}");
        assert!(report.contains("Status: in effect\n"), "{report}");
        assert!(report.contains("  Rights denied: rules.auto\n"), "{report}");

        let tmp = tree(b"version = 3\n[remote]\nmax_guest_minutes = \"soon\"\n");
        let (report, code) = check_report(&Source::at(&tmp.0, effective_uid()));
        assert_eq!(code, 1);
        assert!(
            report.contains("Problems:\n  Line 3: invalid value for “max_guest_minutes”"),
            "{report}"
        );

        let tmp = tree(b"what\n");
        let (report, code) = check_report(&Source::at(&tmp.0, effective_uid()));
        assert_eq!(code, 1);
        assert!(
            report.contains("Status: strictest settings: line 1 is not understood\n"),
            "{report}"
        );

        let tmp = tree(b"");
        set_mode(&file_of(&tmp), 0o666);
        let (report, code) = check_report(&Source::at(&tmp.0, effective_uid()));
        assert_eq!(code, 1);
        assert!(
            report.contains("ignored: users other than root"),
            "{report}"
        );
        assert!(
            !report.contains("Rights denied"),
            "nothing applies: {report}"
        );

        fs::remove_file(file_of(&tmp)).unwrap();
        let (report, code) = check_report(&Source::at(&tmp.0, effective_uid()));
        assert_eq!(code, 0);
        assert!(report.starts_with(&format!(
            "System policy: {}\nStatus: none",
            file_of(&tmp).display()
        )));
    }

    #[test]
    fn a_file_given_on_the_command_line_is_only_parsed() {
        let tmp = TempDir::new();
        let file = tmp.0.join("draft.toml");
        // Group-writable: a draft is checked all the same (its owner does not count here).
        fs::write(&file, "version = 3\n[rights]\ndeny = [\"updates.*\"]\n").unwrap();
        set_mode(&file, 0o664);
        let (report, code) = check_draft(&file);
        assert_eq!(code, 0, "{report}");
        assert!(report.contains("  Rights denied: updates.*\n"), "{report}");
        fs::write(&file, "version = 3\n[rights]\ndeny = [\"updates\\*\"]\n").unwrap();
        assert_eq!(check_draft(&file).1, 1);
        fs::write(&file, "[updates]\nmode = \"off\"\n").unwrap();
        let (report, code) = check_draft(&file);
        assert_eq!(code, 1);
        assert!(report.contains("version = 3"), "{report}");
        assert_eq!(check_draft(&tmp.0.join("missing.toml")).1, 2);
    }

    #[test]
    fn tests_never_read_the_system_policy() {
        assert_eq!(status(), &Status::Absent);
        assert_eq!(current(), &Policy::unrestricted());
        assert!(notices().is_empty());
        assert_eq!(log_line(), "system policy: none");
        assert_eq!(
            Source::system().path(),
            std::path::PathBuf::from(SYSTEM_PATH)
        );
    }

    #[test]
    fn every_problem_and_reason_reads_well() {
        let texts: Vec<String> = [
            Problem::Unknown {
                line: 3,
                key: "colour".into(),
            },
            Problem::Invalid {
                line: 4,
                key: "mode".into(),
            },
            Problem::Twice {
                line: 5,
                key: "enabled".into(),
            },
            Problem::NoRight {
                line: 6,
                entry: "x.y".into(),
            },
            Problem::BadPlugin { line: 7 },
            Problem::BadRepo { line: 8 },
            Problem::TooMany {
                key: "allowed_plugin",
                count: MAX_ALLOWED_PLUGINS,
            },
            Problem::Newer { version: 9 },
            Problem::More { count: 2 },
        ]
        .iter()
        .map(Problem::text)
        .collect();
        assert_eq!(
            texts,
            [
                "Line 3: unknown setting “colour” (ignored).",
                "Line 4: invalid value for “mode”; the strictest value applies.",
                "Line 5: “enabled” is given twice; the strictest value applies.",
                "Line 6: “x.y” names no right of this Patina (kept, in case a module adds it).",
                "Line 7: plugin entry without a valid name or key (left out).",
                "Line 8: plugin repository without a valid name, address or key, or given twice (left out).",
                "More than 64 entries in “allowed_plugin”; the rest is left out.",
                "The policy was written for a newer Patina (version 9); settings it does not know are ignored.",
                "and 2 more",
            ]
        );
        // Every reason has a text for the user and one for the log; each status its notice
        // and log line.
        for why in [
            Untrusted::NotOwner,
            Untrusted::Writable,
            Untrusted::Link,
            Untrusted::UnsafeFolder,
            Untrusted::NotRegular,
        ] {
            set_for_test(Loaded {
                policy: Policy::unrestricted(),
                status: Status::Ignored(why),
            });
            assert!(notices()[0].contains(why.reason()), "{why:?}");
            assert_eq!(
                log_line(),
                format!("system policy {SYSTEM_PATH}: ignored ({})", why.id())
            );
        }
        for (why, reason, id) in [
            (
                Unusable::PermissionDenied,
                "permission denied",
                "permission denied",
            ),
            (Unusable::TooLarge, "the file is too large", "too large"),
            (
                Unusable::NotUtf8,
                "the file is not valid UTF-8",
                "not UTF-8",
            ),
            // An I/O error may name a path: the log only says that reading failed.
            (
                Unusable::Io("Input/output error".into()),
                "Input/output error",
                "read error",
            ),
        ] {
            assert_eq!(why.reason(), reason);
            set_for_test(Loaded {
                policy: Policy::strictest(),
                status: Status::Strictest(why.clone()),
            });
            assert!(notices()[0].contains(&format!("({reason})")), "{why:?}");
            assert_eq!(
                log_line(),
                format!("system policy {SYSTEM_PATH}: strictest settings ({id})")
            );
        }
        set_for_test(Loaded {
            policy: Policy::unrestricted(),
            status: Status::Active {
                problems: vec![Problem::BadPlugin { line: 1 }],
            },
        });
        assert_eq!(
            notices(),
            ["The system policy has problems; see Settings → Policy."]
        );
        assert_eq!(
            log_line(),
            format!("system policy {SYSTEM_PATH}: in effect, 1 problem(s)")
        );
        set_policy_for_test(Policy::unrestricted());
        assert_eq!(
            log_line(),
            format!("system policy {SYSTEM_PATH}: in effect, 0 problem(s)")
        );
    }

    #[test]
    fn the_test_override_is_per_thread() {
        set_for_test(Loaded {
            policy: Policy::strictest(),
            status: Status::Strictest(Unusable::Line(1)),
        });
        assert_eq!(current(), &Policy::strictest());
        assert_eq!(
            notices(),
            ["The system policy /etc/patina/policy.toml cannot be used (line 1 is not understood). Patina uses its strictest settings until it is fixed."]
        );
        assert_eq!(
            log_line(),
            "system policy /etc/patina/policy.toml: strictest settings (line 1 not understood)"
        );
        let other = std::thread::spawn(|| current().clone()).join().unwrap();
        assert_eq!(other, Policy::unrestricted());

        set_for_test(Loaded {
            policy: Policy::unrestricted(),
            status: Status::Ignored(Untrusted::Writable),
        });
        assert_eq!(
            notices(),
            ["The system policy /etc/patina/policy.toml is ignored: users other than root can change it. Ask your administrator."]
        );
        set_policy_for_test(Policy::unrestricted());
        assert!(notices().is_empty());
    }
}
