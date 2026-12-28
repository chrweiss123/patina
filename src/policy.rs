// SPDX-License-Identifier: GPL-3.0-or-later
//! The system policy (`/etc/patina/policy.toml`): what an administrator allows Patina for every
//! user of the machine. It only ever takes things away; the user's own settings stay as they
//! are (nothing is written into the user's files) and count again once the policy allows them.
//!
//! The file is read once, when Patina starts, and only if it is a regular file that root owns
//! and only root can change, in folders that root owns and only root can change, with no
//! symbolic link on the way, all checked through open handles ([`load`]). A file that fails this
//! is ignored with a notice: whoever could write it could write a lax policy as well. A trusted
//! file that cannot be read completely, or has a line Patina does not understand, gives the
//! strictest settings. A value Patina does not understand makes that one setting as strict as
//! possible; settings it does not know (from a newer Patina) are ignored and reported.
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

use crate::config::{parse_line, scan_array, HistoryMode, Line, Value};
use crate::i18n::{fill, tr};
use crate::library::allowed::LibraryRules;
use crate::plugin::net::{parse_host_entry, HostEntry};
use crate::plugin::repo::{self, RepoOrigin};
use crate::plugin::{valid_name, Right};
use crate::remote::devices::policy::DeviceRules;
use crate::remote::paths::policy::RemoteRules;
use crate::tunnels::allowed::TunnelRules;
use crate::vpn::allowed::VpnRules;

/// Where the system policy is. Fixed: nothing changes it.
pub const SYSTEM_PATH: &str = "/etc/patina/policy.toml";
/// The largest policy file read.
pub const MAX_FILE: u64 = 64 << 10;
/// At most this many problems are kept (then one line says how many more there are).
pub const MAX_PROBLEMS: usize = 20;
/// At most this many `[[allowed_plugin]]` entries are used.
pub const MAX_ALLOWED_PLUGINS: usize = 64;
/// At most this many entries of `allowed_servers` are used.
pub const MAX_SERVERS: usize = 128;
/// At most this many `[[plugin_repo]]` entries are used.
pub const MAX_POLICY_REPOS: usize = 16;

/// The folders below the root on the way to the file, and the file.
const FOLDERS: [&str; 2] = ["etc", "patina"];
const FILE: &str = "policy.toml";

/// What the updater may do. Ordered: a stricter mode is greater.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Updates {
    /// Check for new versions and install them when the user agrees (the default).
    Auto,
    /// Check and tell; never install (the administrator does).
    Notice,
    /// No checks at all.
    Off,
}

/// An entry of `[[allowed_plugin]]`: at least one of the two is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllowedPlugin {
    pub name: Option<String>,
    /// The signing key line (the second line of the plugin's `minisign.pub`).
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

/// Which plugins may be installed and run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginAccess {
    All,
    /// Only those matching an entry (none if the list is empty).
    Listed(Vec<AllowedPlugin>),
    Off,
}

/// An entry of `allowed_servers`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Server {
    /// `name` or `name:port` (port 443 if none is given).
    Exact(HostEntry),
    /// `*.suffix` or `*.suffix:port`: every name ending in `.suffix` (not `suffix` itself).
    Below { suffix: String, port: u16 },
}

impl Server {
    /// As an administrator writes it.
    fn shown(&self) -> String {
        match self {
            Server::Exact(entry) => entry.id(),
            Server::Below { suffix, port: 443 } => format!("*.{suffix}"),
            Server::Below { suffix, port } => format!("*.{suffix}:{port}"),
        }
    }

    pub(crate) fn allows(&self, host: &str, port: u16) -> bool {
        match self {
            Server::Exact(entry) => entry.name == host && entry.port == port,
            Server::Below {
                suffix,
                port: allowed,
            } => {
                *allowed == port
                    && host
                        .strip_suffix(suffix.as_str())
                        .is_some_and(|head| head.len() > 1 && head.ends_with('.'))
            }
        }
    }
}

// ---- Plugin repositories (Patina 0.12) ----

/// A `[[plugin_repo]]`: a repository every user gets and cannot remove or change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyRepo {
    pub name: String,
    /// Normalized as `repo::RepoUrl` writes it (with the trailing `/`).
    pub url: String,
    /// The pinned key line.
    pub key: String,
}

/// `[plugin_repos]` and `[[plugin_repo]]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoPolicy {
    /// Plugin repositories at all (`enabled`).
    pub enabled: bool,
    /// The official repository (`official`).
    pub official: bool,
    /// Repositories the user adds (`user_repos`).
    pub user_repos: bool,
    /// `None`: user repositories with any key; `Some(list)`: only with these keys.
    pub allowed_keys: Option<Vec<String>>,
    pub repos: Vec<PolicyRepo>,
}

impl RepoPolicy {
    pub fn unrestricted() -> Self {
        Self {
            enabled: true,
            official: true,
            user_repos: true,
            allowed_keys: None,
            repos: Vec::new(),
        }
    }

    pub fn strictest() -> Self {
        Self {
            enabled: false,
            official: false,
            user_repos: false,
            allowed_keys: Some(Vec::new()),
            repos: Vec::new(),
        }
    }
}

// ---- Trusted plugin sources (Patina 2.0) ----

/// `[plugins] trusted_sources`, `trusted_repos` and `trusted_keys`: whether and which plugin
/// repositories and signing keys the user may mark trusted (plugins from them install and update
/// without the rights review).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustPolicy {
    /// Trusted sources at all (`trusted_sources`).
    pub sources: bool,
    /// `None`: any repository; `Some(list)`: only those at these addresses (normalized).
    pub repos: Option<Vec<String>>,
    /// `None`: any signing key; `Some(list)`: only these key lines.
    pub keys: Option<Vec<String>>,
}

impl TrustPolicy {
    pub fn unrestricted() -> Self {
        Self {
            sources: true,
            repos: None,
            keys: None,
        }
    }

    pub fn strictest() -> Self {
        Self {
            sources: false,
            repos: Some(Vec::new()),
            keys: Some(Vec::new()),
        }
    }
}

/// What the policy allows. `Policy::unrestricted()` when there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub plugins: PluginAccess,
    /// Rights no plugin gets, whatever the user granted.
    pub denied_rights: BTreeSet<Right>,
    /// `None`: no restriction; `Some(list)`: only these servers (an empty list: none).
    pub servers: Option<Vec<Server>>,
    /// Rules may run a command without asking (if the user allows it too).
    pub automatic: bool,
    /// Plugins may suggest rules, and rules that came from a plugin run.
    pub plugin_rules: bool,
    /// `[plugins] store_mib`: the most a plugin's key-value store holds, in bytes (0: no store).
    pub plugin_store: usize,
    pub updates: Updates,
    /// Plugin repositories.
    pub repos: RepoPolicy,
    /// Trusted plugin sources.
    pub trust: TrustPolicy,
    // SSH tunnels
    /// `[tunnels]`: whether and which tunnels may start.
    pub tunnels: TunnelRules,
    // Input editor
    /// `[input_editor] history`: the most the input history may keep (`File`: no limit).
    pub editor_history: HistoryMode,
    // Evidence logs
    /// `[recording] enabled`: evidence logs may be started (by hand or automatically).
    pub recording: bool,
    // Persistent sessions
    /// `[sessions] persistent`: a background service may keep shells running while no window
    /// is open (see `persist_daemon.rs`).
    pub persistent_sessions: bool,
    // Shared ssh connections
    /// `[ssh] connection_sharing`: Patina may add its ControlMaster options to host panes.
    pub connection_sharing: bool,
    // tmux integration
    /// `[tmux] enabled`: "Connect with tmux" may attach to tmux on a host.
    pub tmux: bool,
    // Clipboard history
    /// `[clipboard] history`: Patina may keep its recent copies in memory (see `cliphistory.rs`).
    pub clipboard_history: bool,
    // AI assistant
    /// `[ai]`: what the AI assistant may do (see `ai/`).
    pub ai: AiPolicy,
    // Pane VPN
    /// `[vpn]`: whether panes may have a VPN, with which profiles and endpoints.
    pub vpn: VpnRules,
    // Remote access
    /// `[remote]`: remote access, its relays and the direct path (`remote::paths`).
    pub remote: RemoteRules,
    /// `[remote]`, the sharing keys: whether panes may be shared, with guests, of flagged hosts
    /// (see `remote/share/policy.rs`).
    pub sharing: crate::remote::share::policy::SharePolicy,
    /// `[remote]`: the highest trust level of paired devices, the longest guest access.
    pub remote_devices: DeviceRules,
    // Team library
    /// `[library]`: whether team libraries may be used, and which (see `library/allowed.rs`).
    pub library: LibraryRules,
}

/// `[ai]` of the policy. Later keys of the table (allowed providers, classification levels)
/// belong here too, each with its unrestricted and strictest value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiPolicy {
    /// `[ai] enabled`: the assistant may send requests at all.
    pub enabled: bool,
    /// `[ai] agent`: agent mode (`ai/agent/`) may be used.
    pub agent: bool,
    /// `[ai] agent_forbid`: the agent's rights levels that may not be chosen (`ai::rights`).
    pub agent_forbid: Vec<crate::ai::rights::Rights>,
    /// `[ai] providers`: `None` any approved provider; `Some(list)` only providers whose URL
    /// has one of these hosts (`name`, `name:port`, `*.suffix`, as `allowed_servers`).
    pub providers: Option<Vec<Server>>,
    /// `[ai] levels`: classification levels held on (`Some(true)`) or off (`Some(false)`).
    pub levels: Option<bool>,
    /// `[ai] level_names`: the names of the levels, lowest first (see `ai::levels`).
    pub level_names: Option<Vec<String>>,
    /// `[ai] redact`: redaction before sending held on or off.
    pub redact: Option<bool>,
    /// `[ai] redact_categories`: what redaction replaces (only while it is on).
    pub redact_categories: Option<Vec<crate::evidence::redact::Category>>,
}

impl AiPolicy {
    pub fn unrestricted() -> Self {
        Self {
            enabled: true,
            agent: true,
            agent_forbid: Vec::new(),
            providers: None,
            levels: None,
            level_names: None,
            redact: None,
            redact_categories: None,
        }
    }

    /// No assistant; were it allowed, only with levels and everything redacted.
    pub fn strictest() -> Self {
        Self {
            enabled: false,
            agent: false,
            agent_forbid: Self::all_but_read(),
            providers: Some(Vec::new()),
            levels: Some(true),
            level_names: None,
            redact: Some(true),
            redact_categories: Some(crate::evidence::redact::Category::ALL.to_vec()),
        }
    }

    /// Every rights level of the agent but reading.
    fn all_but_read() -> Vec<crate::ai::rights::Rights> {
        crate::ai::rights::Rights::ALL[1..].to_vec()
    }

    /// Whether a request may go to a provider at `host` (lower case) and `port`.
    pub fn provider_allowed(&self, host: &str, port: u16) -> bool {
        self.providers
            .as_ref()
            .is_none_or(|list| list.iter().any(|server| server.allows(host, port)))
    }

    /// Applies `key` of `[ai]` but `enabled`; false if the key or its value is not understood.
    fn apply(&mut self, key: &str, value: Value) -> bool {
        use crate::evidence::redact::Category;
        match (key, value) {
            ("providers", Value::Array(items)) => {
                let mut list = Vec::new();
                for item in items.iter().take(MAX_SERVERS) {
                    match parse_server(item).or_else(|| parse_address(item)) {
                        Some(server) if list.contains(&server) => {}
                        Some(server) => list.push(server),
                        None => return false,
                    }
                }
                self.providers = Some(list);
            }
            ("agent_forbid", Value::Array(ids)) => {
                let mut forbid = Vec::new();
                for id in &ids {
                    match crate::ai::rights::Rights::from_id(id) {
                        Some(rights) if !forbid.contains(&rights) => forbid.push(rights),
                        Some(_) => {}
                        None => return false,
                    }
                }
                self.agent_forbid = forbid;
            }
            ("levels", Value::Bool(on)) => self.levels = Some(on),
            ("level_names", Value::Array(names)) => match crate::ai::levels::clean_names(&names) {
                Some(names) => self.level_names = Some(names),
                None => return false,
            },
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
            "enabled" => self.enabled = false,
            "agent_forbid" => self.agent_forbid = strictest.agent_forbid,
            "providers" => self.providers = strictest.providers,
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

/// Controls of the settings the policy can hold (see [`Policy::locked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locked {
    /// General: "Check for updates automatically" (held off with `mode = "off"`).
    CheckUpdates,
    /// Plugins: the switch "Plugins" and installing (held off with `enabled = false`).
    Plugins,
    /// Rules: the global switch for automatic runs and each rule's "run without asking".
    Automatic,
    /// Rules: accepting rules that plugins suggest.
    PluginRules,
    /// Plugins: plugin repositories at all (and fetching them).
    Repos,
    /// Plugins: the switch of the official repository.
    OfficialRepo,
    /// Plugins: adding repositories of one's own.
    UserRepos,
    /// Plugins: marking repositories and signing keys trusted.
    TrustedSources,
    // SSH tunnels
    /// Tunnels: the whole settings page (no tunnel may start).
    Tunnels,
    // Input editor
    /// Terminal: the input history's mode (held to "this session only" or "off").
    EditorHistory,
    // Evidence logs
    /// Terminal: starting evidence logs automatically (no log may start).
    Recording,
    // Persistent sessions
    /// General: "Keep shells running in the background".
    PersistentSessions,
    // Clipboard history
    /// Terminal: the clipboard history (held off).
    ClipboardHistory,
    // Shared ssh connections
    /// Hosts: shared ssh connections (`[ssh] connection_sharing`).
    ConnectionSharing,
}

impl Policy {
    /// No policy: nothing is restricted.
    pub fn unrestricted() -> Self {
        Self {
            plugins: PluginAccess::All,
            denied_rights: BTreeSet::new(),
            servers: None,
            automatic: true,
            plugin_rules: true,
            plugin_store: crate::plugin::store::MAX_TOTAL,
            updates: Updates::Auto,
            repos: RepoPolicy::unrestricted(),
            trust: TrustPolicy::unrestricted(),
            tunnels: TunnelRules::unrestricted(),
            editor_history: HistoryMode::File,
            recording: true,
            persistent_sessions: true,
            connection_sharing: true,
            tmux: true,
            clipboard_history: true,
            ai: AiPolicy::unrestricted(),
            vpn: VpnRules::unrestricted(),
            remote: RemoteRules::unrestricted(),
            sharing: crate::remote::share::policy::SharePolicy::unrestricted(),
            remote_devices: DeviceRules::unrestricted(),
            library: LibraryRules::unrestricted(),
        }
    }

    /// The strictest settings (a trusted file that cannot be used): no plugins, every right
    /// denied, no servers, no automatic runs, no rules from plugins, no update checks, no SSH
    /// tunnels, no input history, no evidence logs, no kept shells, no shared ssh connections, no
    /// tmux integration, no clipboard history, no AI assistant, no pane VPN, no remote access or
    /// sharing (a security key required, no guests), no team libraries.
    pub fn strictest() -> Self {
        Self {
            plugins: PluginAccess::Off,
            denied_rights: Right::ALL.into_iter().collect(),
            servers: Some(Vec::new()),
            automatic: false,
            plugin_rules: false,
            plugin_store: 0,
            updates: Updates::Off,
            repos: RepoPolicy::strictest(),
            trust: TrustPolicy::strictest(),
            tunnels: TunnelRules::strictest(),
            editor_history: HistoryMode::Off,
            recording: false,
            persistent_sessions: false,
            connection_sharing: false,
            tmux: false,
            clipboard_history: false,
            ai: AiPolicy::strictest(),
            vpn: VpnRules::strictest(),
            remote: RemoteRules::strictest(),
            sharing: crate::remote::share::policy::SharePolicy::strictest(),
            remote_devices: DeviceRules::strictest(),
            library: LibraryRules::strictest(),
        }
    }

    /// Plugins may run at all (`[plugins] enabled`).
    pub fn plugins_allowed(&self) -> bool {
        self.plugins != PluginAccess::Off
    }

    /// Whether plugin `name` may be installed and run. `key`: its verified signing key line
    /// (`None`: unsigned). False whenever plugins are off.
    pub fn plugin_allowed(&self, name: &str, key: Option<&str>) -> bool {
        match &self.plugins {
            PluginAccess::All => true,
            PluginAccess::Off => false,
            PluginAccess::Listed(list) => list.iter().any(|entry| entry.matches(name, key)),
        }
    }

    /// [`Policy::plugin_allowed`] with the reason for the user (install review, install).
    pub fn check_plugin(&self, name: &str, key: Option<&str>) -> Result<(), String> {
        match &self.plugins {
            PluginAccess::Off => Err(tr("The system policy does not allow plugins.").to_owned()),
            _ if self.plugin_allowed(name, key) => Ok(()),
            _ => Err(tr(
                "The system policy does not allow this plugin (its name or signing key is not listed).",
            )
            .to_owned()),
        }
    }

    /// Whether a plugin may use `right` (if the user granted it).
    pub fn right_allowed(&self, right: Right) -> bool {
        !self.denied_rights.contains(&right)
    }

    /// Whether a plugin request may go to `host` (lower case, as `HostEntry::name`) on `port`.
    pub fn network_target_allowed(&self, host: &str, port: u16) -> bool {
        self.servers
            .as_ref()
            .is_none_or(|list| list.iter().any(|server| server.allows(host, port)))
    }

    /// Whether the user may approve the server `host` for a plugin: the network right is not
    /// denied and the server is allowed.
    pub fn host_allowed(&self, host: &HostEntry) -> bool {
        self.right_allowed(Right::Network) && self.network_target_allowed(&host.name, host.port)
    }

    /// Evidence logs may be started (`[recording] enabled`); existing ones stay readable.
    pub fn recording_allowed(&self) -> bool {
        self.recording
    }

    /// A background service may keep shells running while no window is open
    /// (`[sessions] persistent`).
    pub fn persistent_sessions_allowed(&self) -> bool {
        self.persistent_sessions
    }

    /// Patina may add its shared ssh connection options to host panes (`[ssh]
    /// connection_sharing`). What ssh does with an ssh configuration file is not Patina's.
    pub fn connection_sharing_allowed(&self) -> bool {
        self.connection_sharing
    }

    /// "Connect with tmux" may attach to tmux on a host (`[tmux] enabled`).
    pub fn tmux_allowed(&self) -> bool {
        self.tmux
    }

    /// Patina may keep its recent copies in memory (`[clipboard] history`).
    pub fn clipboard_history_allowed(&self) -> bool {
        self.clipboard_history
    }

    /// The AI assistant may send requests (`[ai] enabled`).
    pub fn ai_allowed(&self) -> bool {
        self.ai.enabled
    }

    /// The AI agent mode may be used (`[ai] agent`, and the assistant is allowed at all).
    pub fn ai_agent_allowed(&self) -> bool {
        self.ai.enabled
            && self.ai.agent
            && !self
                .ai
                .agent_forbid
                .contains(&crate::ai::rights::Rights::Read)
    }

    /// Rules may run a command without asking (if the user allows it too).
    pub fn automatic_allowed(&self) -> bool {
        self.automatic
    }

    /// The AI agent's rights levels that may not be chosen: `[ai] agent_forbid`, and "Allow
    /// list" and "Autonomous" while no command may run without asking (`allow_automatic`).
    pub fn agent_forbidden(&self) -> Vec<crate::ai::rights::Rights> {
        use crate::ai::rights::Rights;
        let mut forbidden = self.ai.agent_forbid.clone();
        if !self.automatic {
            for rights in [Rights::AllowList, Rights::Autonomous] {
                if !forbidden.contains(&rights) {
                    forbidden.push(rights);
                }
            }
        }
        forbidden
    }

    /// The most a plugin's key-value store may hold, in bytes (0: plugins have no store).
    pub fn plugin_store_limit(&self) -> usize {
        self.plugin_store
    }

    /// Plugins may suggest rules, and rules that came from a plugin run.
    pub fn plugin_rules_allowed(&self) -> bool {
        self.plugin_rules
    }

    /// Patina looks for new versions (false with `mode = "off"`).
    pub fn update_checks_allowed(&self) -> bool {
        self.updates != Updates::Off
    }

    /// Patina never installs an update itself (`mode = "notice"` or `"off"`).
    pub fn updater_notice_only(&self) -> bool {
        self.updates != Updates::Auto
    }

    // ---- Input editor ----

    /// The input history's mode for the setting `wanted`: the stricter of it and the policy's.
    pub fn editor_history(&self, wanted: HistoryMode) -> HistoryMode {
        wanted.max(self.editor_history)
    }

    // ---- Plugin repositories ----

    /// Plugin repositories may be used at all (plugins allowed and `[plugin_repos] enabled`).
    pub fn repos_allowed(&self) -> bool {
        self.plugins_allowed() && self.repos.enabled
    }

    /// The official repository may be used.
    pub fn official_repo_allowed(&self) -> bool {
        self.repos_allowed() && self.repos.official
    }

    /// The user may add repositories of their own.
    pub fn user_repos_allowed(&self) -> bool {
        self.repos_allowed() && self.repos.user_repos
    }

    /// Whether a user repository may have the key line `key` (`allowed_keys`).
    pub fn user_repo_key_allowed(&self, key: &str) -> bool {
        self.repos
            .allowed_keys
            .as_ref()
            .is_none_or(|keys| keys.iter().any(|allowed| allowed == key))
    }

    // ---- Trusted plugin sources ----

    /// Repositories or signing keys may be trusted at all (plugins allowed and
    /// `[plugins] trusted_sources`).
    pub fn trust_allowed(&self) -> bool {
        self.plugins_allowed() && self.trust.sources
    }

    /// Whether the repository at `url` (normalized) may be trusted (`trusted_repos`).
    pub fn repo_trust_allowed(&self, url: &str) -> bool {
        self.trust_allowed()
            && self
                .trust
                .repos
                .as_ref()
                .is_none_or(|urls| urls.iter().any(|allowed| allowed == url))
    }

    /// Whether the signing key line `key` may be trusted (`trusted_keys`).
    pub fn key_trust_allowed(&self, key: &str) -> bool {
        self.trust_allowed()
            && self
                .trust
                .keys
                .as_ref()
                .is_none_or(|keys| keys.iter().any(|allowed| allowed == key))
    }

    /// Whether the repository at `url` (normalized) with the pinned key line `key` may be used,
    /// with the reason for the user. Checked again before every request.
    pub fn check_repo(&self, origin: RepoOrigin, url: &str, key: &str) -> Result<(), String> {
        if !self.plugins_allowed() {
            return Err(tr("The system policy does not allow plugins.").to_owned());
        }
        if !self.repos.enabled {
            return Err(tr("The system policy does not allow plugin repositories.").to_owned());
        }
        match origin {
            RepoOrigin::Official if !self.repos.official => {
                Err(tr("The system policy switched off the official repository.").to_owned())
            }
            RepoOrigin::Policy
                if !self
                    .repos
                    .repos
                    .iter()
                    .any(|repo| repo.url == url && repo.key == key) =>
            {
                Err(tr("The system policy no longer lists this repository.").to_owned())
            }
            RepoOrigin::User if !self.repos.user_repos => {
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
            Locked::CheckUpdates => self.updates == Updates::Off,
            Locked::Plugins => self.plugins == PluginAccess::Off,
            Locked::Automatic => !self.automatic,
            Locked::PluginRules => !self.plugin_rules,
            Locked::Repos => !self.repos_allowed(),
            Locked::OfficialRepo => !self.official_repo_allowed(),
            Locked::UserRepos => !self.user_repos_allowed(),
            Locked::TrustedSources => !self.trust_allowed(),
            // SSH tunnels
            Locked::Tunnels => !self.tunnels.any(),
            // Input editor
            Locked::EditorHistory => self.editor_history != HistoryMode::File,
            // Evidence logs
            Locked::Recording => !self.recording,
            // Persistent sessions
            Locked::PersistentSessions => !self.persistent_sessions,
            // Clipboard history
            Locked::ClipboardHistory => !self.clipboard_history,
            // Shared ssh connections
            Locked::ConnectionSharing => !self.connection_sharing,
        }
    }

    /// What applies, as label and value (the Policy page, `patina --check-policy`).
    pub fn summary(&self) -> Vec<(String, String)> {
        let allowed = |on: bool| {
            if on {
                tr("Allowed").to_owned()
            } else {
                tr("Not allowed").to_owned()
            }
        };
        let plugins = match &self.plugins {
            PluginAccess::All => allowed(true),
            PluginAccess::Off => allowed(false),
            PluginAccess::Listed(list) if list.is_empty() => tr("None").to_owned(),
            PluginAccess::Listed(list) => {
                let names: Vec<String> = list.iter().map(AllowedPlugin::shown).collect();
                fill(tr("Only these: {list}"), &[("list", &names.join(", "))])
            }
        };
        let rights = if self.denied_rights.is_empty() {
            tr("None").to_owned()
        } else {
            let labels: Vec<&str> = self
                .denied_rights
                .iter()
                .map(|right| right.label())
                .collect();
            labels.join(", ")
        };
        let servers = match &self.servers {
            None => tr("Any server you approve").to_owned(),
            Some(list) if list.is_empty() => tr("None").to_owned(),
            Some(list) => {
                let names: Vec<String> = list.iter().map(Server::shown).collect();
                names.join(", ")
            }
        };
        let updates = match self.updates {
            Updates::Auto => tr("Checked and installed by Patina"),
            Updates::Notice => tr("Shown; your administrator installs them"),
            Updates::Off => tr("Not checked"),
        };
        let mut rows = vec![
            (tr("Plugins").to_owned(), plugins),
            (tr("Plugin rights never granted").to_owned(), rights),
            (tr("Servers plugins may reach").to_owned(), servers),
            (
                tr("Run rule commands without asking").to_owned(),
                allowed(self.automatic_allowed()),
            ),
            (
                tr("Rules suggested by plugins").to_owned(),
                allowed(self.plugin_rules_allowed()),
            ),
            (tr("Updates").to_owned(), updates.to_owned()),
        ];
        rows.extend(self.repo_summary());
        // SSH tunnels
        rows.extend(self.tunnels.summary());
        // Input editor
        let history = match self.editor_history {
            HistoryMode::File => tr("Allowed"),
            HistoryMode::Memory => tr("Only for this session"),
            HistoryMode::Off => tr("Off"),
        };
        rows.push((tr("Input history").to_owned(), history.to_owned()));
        // Persistent sessions
        rows.push((
            tr("Persistent sessions").to_owned(),
            allowed(self.persistent_sessions),
        ));
        // Shared ssh connections
        rows.push((
            tr("Shared ssh connections").to_owned(),
            allowed(self.connection_sharing),
        ));
        // tmux integration
        rows.push((tr("tmux integration").to_owned(), allowed(self.tmux)));
        // Clipboard history
        rows.push((
            tr("Clipboard history").to_owned(),
            allowed(self.clipboard_history),
        ));
        // AI assistant
        rows.push((tr("AI assistant").to_owned(), allowed(self.ai.enabled)));
        rows.push((
            tr("AI agent mode").to_owned(),
            allowed(self.ai_agent_allowed()),
        ));
        let forbidden = self.agent_forbidden();
        if !forbidden.is_empty() {
            let names: Vec<&str> = forbidden.iter().map(|r| r.label()).collect();
            rows.push((tr("Forbidden agent rights").to_owned(), names.join(", ")));
        }
        // Classification levels
        rows.extend(self.ai_level_summary());
        // Pane VPN
        rows.extend(self.vpn.summary());
        rows.extend(self.sharing.summary());
        // Remote access
        rows.extend(self.remote.summary());
        rows.extend(self.remote_devices.summary());
        // Team library
        rows.extend(self.library.summary());
        // Evidence logs
        rows.push((tr("Evidence logs").to_owned(), allowed(self.recording)));
        rows
    }

    /// The summary lines of the classification keys of `[ai]`: only those the policy sets.
    fn ai_level_summary(&self) -> Vec<(String, String)> {
        let held = |on: bool| {
            if on {
                tr("Always on").to_owned()
            } else {
                tr("Off").to_owned()
            }
        };
        let mut rows = Vec::new();
        if let Some(list) = &self.ai.providers {
            let shown = if list.is_empty() {
                tr("None").to_owned()
            } else {
                list.iter()
                    .map(Server::shown)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            rows.push((tr("AI providers").to_owned(), shown));
        }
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

    /// The summary lines of `[plugin_repos]` and `[[plugin_repo]]`.
    fn repo_summary(&self) -> Vec<(String, String)> {
        let allowed = |on: bool| {
            if on {
                tr("Allowed").to_owned()
            } else {
                tr("Not allowed").to_owned()
            }
        };
        let official = if self.official_repo_allowed() {
            tr("Allowed")
        } else {
            tr("Off")
        };
        let own = match &self.repos.allowed_keys {
            _ if !self.user_repos_allowed() => allowed(false),
            None => allowed(true),
            Some(keys) if keys.is_empty() => tr("None").to_owned(),
            Some(keys) => {
                let keys: Vec<String> = keys.iter().map(|key| repo::short_key(key)).collect();
                fill(
                    tr("Only with these keys: {list}"),
                    &[("list", &keys.join(", "))],
                )
            }
        };
        let set = if self.repos.repos.is_empty() {
            tr("None").to_owned()
        } else {
            let names: Vec<&str> = self
                .repos
                .repos
                .iter()
                .map(|repo| repo.name.as_str())
                .collect();
            names.join(", ")
        };
        vec![
            (
                tr("Plugin repositories").to_owned(),
                allowed(self.repos_allowed()),
            ),
            (tr("Official repository").to_owned(), official.to_owned()),
            (tr("Your own repositories").to_owned(), own),
            (tr("Repositories set by the administrator").to_owned(), set),
            (
                tr("Trusted plugin sources").to_owned(),
                self.trust_summary(),
            ),
        ]
    }

    /// The summary value of `trusted_sources`, `trusted_repos` and `trusted_keys`.
    fn trust_summary(&self) -> String {
        if !self.trust_allowed() {
            return tr("Not allowed").to_owned();
        }
        let mut limits = Vec::new();
        match &self.trust.repos {
            None => {}
            Some(urls) if urls.is_empty() => limits.push(tr("no repositories").to_owned()),
            Some(urls) => limits.push(urls.join(", ")),
        }
        match &self.trust.keys {
            None => {}
            Some(keys) if keys.is_empty() => limits.push(tr("no signing keys").to_owned()),
            Some(keys) => {
                let keys: Vec<String> = keys.iter().map(|key| repo::short_key(key)).collect();
                limits.push(keys.join(", "));
            }
        }
        if limits.is_empty() {
            tr("Allowed").to_owned()
        } else {
            fill(tr("Only these: {list}"), &[("list", &limits.join("; "))])
        }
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
    /// An entry of `allowed_servers` that is not a server: left out.
    BadServer { line: usize, entry: String },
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
            Problem::BadServer { line, entry } => fill(
                tr("Line {line}: “{entry}” is not a valid server (left out)."),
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
    /// The first line that is not understood.
    Line(usize),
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
    /// The first line that is not understood: the whole file gives the strictest settings.
    pub broken: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Table {
    Top,
    Plugins,
    Rules,
    Updates,
    // SSH tunnels
    Tunnels,
    // Input editor
    InputEditor,
    // Evidence logs
    Recording,
    // Persistent sessions
    Sessions,
    // Shared ssh connections
    Ssh,
    // tmux integration
    Tmux,
    // Clipboard history
    Clipboard,
    // AI assistant
    Ai,
    // Pane VPN
    Vpn,
    // Remote access
    Remote,
    // Team library
    Library,
    AllowedPlugin,
    PluginRepos,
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
    policy: Policy,
    enabled: bool,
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

/// Sets `into` to the distinct entries of `items` as `check` reads them; false (and `into`
/// unchanged) when an entry is not one.
fn distinct_list(
    items: &[String],
    check: fn(&str) -> Option<String>,
    into: &mut Option<Vec<String>>,
) -> bool {
    let mut list: Vec<String> = Vec::new();
    for item in items {
        let Some(item) = check(item.trim()) else {
            return false;
        };
        if !list.contains(&item) {
            list.push(item);
        }
    }
    *into = Some(list);
    true
}

/// A plugin repository address in its normal form.
fn repo_url(text: &str) -> Option<String> {
    repo::RepoUrl::parse(text)
        .ok()
        .map(|url| url.as_str().to_owned())
}

/// A signing key line.
fn key_line(text: &str) -> Option<String> {
    repo::key_ok(text).then(|| text.to_owned())
}

/// Reads `name`, `name:port`, `*.suffix` or `*.suffix:port` (case does not count).
fn parse_server(text: &str) -> Option<Server> {
    let text = text.trim().to_ascii_lowercase();
    match text.strip_prefix("*.") {
        Some(rest) => parse_host_entry(rest).map(|entry| Server::Below {
            suffix: entry.name,
            port: entry.port,
        }),
        None => parse_host_entry(&text).map(Server::Exact),
    }
}

/// `address` or `address:port` with an IP address (IPv6 in brackets, as provider URLs write
/// it; port 443 if none is given): an AI provider on an address, such as `127.0.0.1:11434`.
fn parse_address(text: &str) -> Option<Server> {
    let text = text.trim().to_ascii_lowercase();
    let (host, port) = match text.strip_prefix('[') {
        Some(rest) => {
            let (inner, after) = rest.split_once(']')?;
            inner.parse::<std::net::Ipv6Addr>().ok()?;
            (format!("[{inner}]"), after)
        }
        None => {
            let (host, after) = text.split_at(text.find(':').unwrap_or(text.len()));
            host.parse::<std::net::Ipv4Addr>().ok()?;
            (host.to_owned(), after)
        }
    };
    let port = match port.strip_prefix(':') {
        Some(digits) => digits.parse::<u16>().ok().filter(|port| *port > 0)?,
        None if port.is_empty() => 443,
        None => return None,
    };
    Some(Server::Exact(HostEntry { name: host, port }))
}

impl Reader {
    fn new() -> Self {
        Self {
            policy: Policy::unrestricted(),
            enabled: true,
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

    /// Makes the setting `key` of `table` as strict as possible; false for a key Patina does
    /// not know.
    fn strictest_setting(&mut self, table: Table, key: &str) -> bool {
        match (table, key) {
            (Table::Top, "version") => {}
            (Table::Plugins, "enabled") => self.enabled = false,
            (Table::Plugins, "deny_rights") => {
                self.policy.denied_rights = Right::ALL.into_iter().collect();
            }
            (Table::Plugins, "allowed_servers") => self.policy.servers = Some(Vec::new()),
            (Table::Plugins, "trusted_sources") => self.policy.trust.sources = false,
            (Table::Plugins, "trusted_repos") => self.policy.trust.repos = Some(Vec::new()),
            (Table::Plugins, "trusted_keys") => self.policy.trust.keys = Some(Vec::new()),
            (Table::Plugins, "store_mib") => self.policy.plugin_store = 0,
            (Table::Rules, "allow_automatic") => self.policy.automatic = false,
            (Table::Rules, "allow_plugin_rules") => self.policy.plugin_rules = false,
            (Table::Updates, "mode") => self.policy.updates = Updates::Off,
            (Table::PluginRepos, "enabled") => self.policy.repos.enabled = false,
            (Table::PluginRepos, "official") => self.policy.repos.official = false,
            (Table::PluginRepos, "user_repos") => self.policy.repos.user_repos = false,
            (Table::PluginRepos, "allowed_keys") => {
                self.policy.repos.allowed_keys = Some(Vec::new());
            }
            // SSH tunnels
            (Table::Tunnels, key) => return self.policy.tunnels.make_strictest(key),
            // Input editor
            (Table::InputEditor, "history") => self.policy.editor_history = HistoryMode::Off,
            // Evidence logs
            (Table::Recording, "enabled") => self.policy.recording = false,
            // Persistent sessions
            (Table::Sessions, "persistent") => self.policy.persistent_sessions = false,
            // Shared ssh connections
            (Table::Ssh, "connection_sharing") => self.policy.connection_sharing = false,
            // tmux integration
            (Table::Tmux, "enabled") => self.policy.tmux = false,
            // Clipboard history
            (Table::Clipboard, "history") => self.policy.clipboard_history = false,
            // AI assistant
            (Table::Ai, "enabled") => self.policy.ai.enabled = false,
            (Table::Ai, "agent") => self.policy.ai.agent = false,
            (Table::Ai, key) => return self.policy.ai.make_strictest(key),
            // Pane VPN
            (Table::Vpn, key) => return self.policy.vpn.make_strictest(key),
            // Remote access
            (Table::Remote, key) => {
                return self.policy.sharing.make_strictest(key)
                    || self.policy.remote_devices.make_strictest(key)
                    || self.policy.remote.make_strictest(key)
            }
            // Team library
            (Table::Library, key) => return self.policy.library.make_strictest(key),
            _ => return false,
        }
        true
    }

    fn pair(&mut self, table: Table, line: usize, key: &str, value: Value) {
        match table {
            Table::AllowedPlugin => {
                self.plugin_entry(key, value);
                return;
            }
            Table::PluginRepo => {
                self.repo_entry(key, value);
                return;
            }
            // The section was reported once; its content is skipped.
            Table::Unknown => return,
            _ => {}
        }
        if !self.seen.insert((table, key.to_owned())) {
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
            return;
        }
        let understood = match (table, key, value) {
            (Table::Top, "version", Value::Int(version)) => {
                if version > 1 {
                    self.problem(Problem::Newer { version });
                }
                version >= 1
            }
            (Table::Plugins, "enabled", Value::Bool(on)) => {
                self.enabled = on;
                true
            }
            (Table::Plugins, "deny_rights", Value::Array(ids)) => self.deny_rights(&ids),
            (Table::Plugins, "allowed_servers", Value::Array(items)) => {
                self.servers(line, &items);
                true
            }
            (Table::Plugins, "trusted_sources", Value::Bool(on)) => {
                self.policy.trust.sources = on;
                true
            }
            // A bad entry leaves the whole list unset: then none may be trusted.
            (Table::Plugins, "trusted_repos", Value::Array(urls)) => {
                distinct_list(&urls, repo_url, &mut self.policy.trust.repos)
            }
            (Table::Plugins, "trusted_keys", Value::Array(keys)) => {
                distinct_list(&keys, key_line, &mut self.policy.trust.keys)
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
            (Table::Rules, "allow_automatic", Value::Bool(on)) => {
                self.policy.automatic = on;
                true
            }
            (Table::Rules, "allow_plugin_rules", Value::Bool(on)) => {
                self.policy.plugin_rules = on;
                true
            }
            (Table::Updates, "mode", Value::Str(mode)) => {
                let updates = match mode.as_str() {
                    "auto" => Some(Updates::Auto),
                    "notice" => Some(Updates::Notice),
                    "off" => Some(Updates::Off),
                    _ => None,
                };
                if let Some(updates) = updates {
                    self.policy.updates = updates;
                }
                updates.is_some()
            }
            (Table::PluginRepos, "enabled", Value::Bool(on)) => {
                self.policy.repos.enabled = on;
                true
            }
            (Table::PluginRepos, "official", Value::Bool(on)) => {
                self.policy.repos.official = on;
                true
            }
            (Table::PluginRepos, "user_repos", Value::Bool(on)) => {
                self.policy.repos.user_repos = on;
                true
            }
            // A bad entry leaves the list unset: then no key is allowed.
            (Table::PluginRepos, "allowed_keys", Value::Array(keys)) => {
                distinct_list(&keys, key_line, &mut self.policy.repos.allowed_keys)
            }
            // SSH tunnels
            (Table::Tunnels, key, value) => self.policy.tunnels.apply(key, value),
            // Input editor
            (Table::InputEditor, "history", Value::Str(id)) => match HistoryMode::from_id(&id) {
                Some(mode) => {
                    self.policy.editor_history = mode;
                    true
                }
                None => false,
            },
            // Evidence logs
            (Table::Recording, "enabled", Value::Bool(on)) => {
                self.policy.recording = on;
                true
            }
            // Persistent sessions
            (Table::Sessions, "persistent", Value::Bool(on)) => {
                self.policy.persistent_sessions = on;
                true
            }
            // Shared ssh connections
            (Table::Ssh, "connection_sharing", Value::Bool(on)) => {
                self.policy.connection_sharing = on;
                true
            }
            // tmux integration
            (Table::Tmux, "enabled", Value::Bool(on)) => {
                self.policy.tmux = on;
                true
            }
            // Clipboard history
            (Table::Clipboard, "history", Value::Bool(on)) => {
                self.policy.clipboard_history = on;
                true
            }
            // AI assistant
            (Table::Ai, "enabled", Value::Bool(on)) => {
                self.policy.ai.enabled = on;
                true
            }
            (Table::Ai, "agent", Value::Bool(on)) => {
                self.policy.ai.agent = on;
                true
            }
            // Classification levels
            (Table::Ai, key, value) if key != "enabled" => self.policy.ai.apply(key, value),
            // Pane VPN
            (Table::Vpn, key, value) => self.policy.vpn.apply(key, value),
            // Remote access
            (Table::Remote, key, value) => {
                // One table, three owners: the sharing's keys, the devices', the paths'.
                self.policy.sharing.apply(key, value.clone())
                    || self.policy.remote_devices.apply(key, value.clone())
                    || self.policy.remote.apply(key, value)
            }
            // Team library
            (Table::Library, key, value) => self.policy.library.apply(key, value),
            _ => false,
        };
        if !understood {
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
    }

    /// `deny_rights`; false if an id is not a right (then every right is denied).
    fn deny_rights(&mut self, ids: &[String]) -> bool {
        let mut denied = BTreeSet::new();
        for id in ids {
            match Right::from_id(id) {
                Some(right) => {
                    denied.insert(right);
                }
                None => return false,
            }
        }
        self.policy.denied_rights = denied;
        true
    }

    fn servers(&mut self, line: usize, items: &[String]) {
        let mut list = Vec::new();
        let mut cut = false;
        for item in items {
            match parse_server(item) {
                Some(server) if list.contains(&server) => {}
                Some(server) if list.len() < MAX_SERVERS => list.push(server),
                Some(_) => cut = true,
                None => self.problem(Problem::BadServer {
                    line,
                    entry: shown(item),
                }),
            }
        }
        if cut {
            self.problem(Problem::TooMany {
                key: "allowed_servers",
                count: MAX_SERVERS,
            });
        }
        self.policy.servers = Some(list);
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
                if minisign_verify::PublicKey::from_base64(text).is_ok() {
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
            ("name", Value::Str(name)) if repo::one_line(&name, repo::MAX_REPO_NAME) => {
                draft.name = Some(name);
            }
            ("url", Value::Str(text)) => match repo::RepoUrl::parse(text.trim()) {
                Ok(url) => draft.url = Some(url.as_str().to_owned()),
                Err(_) => draft.bad = true,
            },
            ("key", Value::Str(text)) if repo::key_ok(text.trim()) => {
                draft.key = Some(text.trim().to_owned());
            }
            _ => draft.bad = true,
        }
    }

    fn finish_repo_draft(&mut self) {
        let Some(draft) = self.repo_draft.take() else {
            return;
        };
        let taken = |url: &str| self.policy.repos.repos.iter().any(|repo| repo.url == url);
        match (draft.bad, draft.name, draft.url, draft.key) {
            (false, Some(name), Some(url), Some(key)) if !taken(&url) => {
                if self.policy.repos.repos.len() < MAX_POLICY_REPOS {
                    self.policy.repos.repos.push(PolicyRepo { name, url, key });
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
        self.policy.plugins = if !self.enabled {
            PluginAccess::Off
        } else if self.listed {
            PluginAccess::Listed(self.allowed)
        } else {
            PluginAccess::All
        };
        Parsed {
            policy: self.policy,
            problems: self.problems,
            broken: None,
        }
    }

    fn broken(mut self, line: usize) -> Parsed {
        self.close_problems();
        Parsed {
            policy: Policy::strictest(),
            problems: self.problems,
            broken: Some(line),
        }
    }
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
            None => return reader.broken(number),
            Some(Line::Blank) => continue,
            Some(Line::Table(name)) => {
                reader.finish_draft();
                table = match name.as_str() {
                    "plugins" => Table::Plugins,
                    "rules" => Table::Rules,
                    "updates" => Table::Updates,
                    "plugin_repos" => Table::PluginRepos,
                    // SSH tunnels
                    "tunnels" => Table::Tunnels,
                    // Input editor
                    "input_editor" => Table::InputEditor,
                    // Evidence logs
                    "recording" => Table::Recording,
                    // Persistent sessions
                    "sessions" => Table::Sessions,
                    // Shared ssh connections
                    "ssh" => Table::Ssh,
                    // tmux integration
                    "tmux" => Table::Tmux,
                    // Clipboard history
                    "clipboard" => Table::Clipboard,
                    // AI assistant
                    "ai" => Table::Ai,
                    // Pane VPN
                    "vpn" => Table::Vpn,
                    // Remote access
                    "remote" => Table::Remote,
                    // Team library
                    "library" => Table::Library,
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
                Err(_) => return reader.broken(number),
            },
        };
        reader.pair(table, number, &key, value);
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
        Some(line) => Loaded {
            policy: Policy::strictest(),
            status: Status::Strictest(Unusable::Line(line)),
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
    /// A policy in effect that forbids them (`[sessions] persistent = false`, or an invalid
    /// value of that key).
    Forbidden,
}

/// The verdict of a loaded policy on kept shells.
pub(crate) fn sessions_verdict(loaded: &Loaded) -> SessionsVerdict {
    match loaded.status {
        Status::Strictest(_) => SessionsVerdict::Unusable,
        _ if loaded.policy.persistent_sessions => SessionsVerdict::Allowed,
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
    let status = match parsed.broken {
        Some(line) => fill(
            tr("strictest settings: {reason}"),
            &[("reason", &Unusable::Line(line).reason())],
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

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::plugin::fixtures::{KEY_A, KEY_B};
    use crate::test_dir::TempDir;

    fn policy_of(text: &str) -> Policy {
        let parsed = parse(text);
        assert_eq!(parsed.broken, None, "{text}");
        parsed.policy
    }

    fn host(id: &str) -> HostEntry {
        parse_host_entry(id).unwrap()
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
        let limit = |text: &str| parse(text).policy.plugin_store_limit();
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
        for text in ["", "\n\n# only a comment\n", "\u{feff}version = 1\n"] {
            let parsed = parse(text);
            assert_eq!(parsed.problems, [], "{text:?}");
            assert_eq!(parsed.policy, Policy::unrestricted(), "{text:?}");
        }
    }

    #[test]
    fn every_setting_reads_its_values() {
        let text = format!(
            "version = 1\n[plugins]\nenabled = true\ndeny_rights = [\"screen.read\", \"network\"]\n\
             allowed_servers = [\n  \"API.Example.com\",\n  \"*.corp.example:8443\", # team\n]\n\
             [rules]\nallow_automatic = false\nallow_plugin_rules = false\n[updates]\nmode = \"notice\"\n\
             [[allowed_plugin]]\nkey = \"{KEY_A}\"\n\n[[allowed_plugin]]\nname = \"jira-status\"\nkey = \"{KEY_B}\"\n"
        );
        let parsed = parse(&text);
        assert_eq!(parsed.problems, []);
        assert_eq!(
            parsed.policy,
            Policy {
                plugins: PluginAccess::Listed(vec![
                    AllowedPlugin {
                        name: None,
                        key: Some(KEY_A.to_owned()),
                    },
                    AllowedPlugin {
                        name: Some("jira-status".to_owned()),
                        key: Some(KEY_B.to_owned()),
                    },
                ]),
                denied_rights: [Right::ScreenRead, Right::Network].into_iter().collect(),
                servers: Some(vec![
                    Server::Exact(host("api.example.com")),
                    Server::Below {
                        suffix: "corp.example".to_owned(),
                        port: 8443,
                    },
                ]),
                automatic: false,
                plugin_rules: false,
                plugin_store: crate::plugin::store::MAX_TOTAL,
                updates: Updates::Notice,
                repos: RepoPolicy::unrestricted(),
                trust: TrustPolicy::unrestricted(),
                tunnels: TunnelRules::unrestricted(),
                editor_history: HistoryMode::File,
                recording: true,
                persistent_sessions: true,
                connection_sharing: true,
                tmux: true,
                clipboard_history: true,
                ai: AiPolicy::unrestricted(),
                vpn: VpnRules::unrestricted(),
                remote: RemoteRules::unrestricted(),
                sharing: crate::remote::share::policy::SharePolicy::unrestricted(),
                remote_devices: DeviceRules::unrestricted(),
                library: LibraryRules::unrestricted(),
            }
        );
        assert!(!parsed.policy.right_allowed(Right::Network));
        assert!(parsed.policy.right_allowed(Right::Palette));
        assert!(!parsed.policy.automatic_allowed());
        assert!(!parsed.policy.plugin_rules_allowed());
    }

    #[test]
    fn the_input_editor_block_limits_the_history() {
        let open = Policy::unrestricted();
        assert!(!open.locked(Locked::EditorHistory));
        for wanted in HistoryMode::ALL {
            assert_eq!(open.editor_history(wanted), wanted);
        }
        assert!(open
            .summary()
            .contains(&("Input history".to_owned(), "Allowed".to_owned())));
        let memory = parse("[input_editor]\nhistory = \"memory\"\n");
        assert_eq!(memory.problems, []);
        let memory = memory.policy;
        assert!(memory.locked(Locked::EditorHistory));
        assert_eq!(
            memory.editor_history(HistoryMode::File),
            HistoryMode::Memory
        );
        assert_eq!(
            memory.editor_history(HistoryMode::Memory),
            HistoryMode::Memory
        );
        assert_eq!(memory.editor_history(HistoryMode::Off), HistoryMode::Off);
        assert!(memory.summary().contains(&(
            "Input history".to_owned(),
            "Only for this session".to_owned()
        )));
        let off = policy_of("[input_editor]\nhistory = \"OFF\"\n");
        assert_eq!(off.editor_history(HistoryMode::File), HistoryMode::Off);
        assert!(off
            .summary()
            .contains(&("Input history".to_owned(), "Off".to_owned())));
        // A value Patina does not understand, or the key twice: the strictest.
        for text in [
            "[input_editor]\nhistory = \"disk\"\n",
            "[input_editor]\nhistory = true\n",
            "[input_editor]\nhistory = \"file\"\nhistory = \"file\"\n",
        ] {
            let parsed = parse(text);
            assert_eq!(parsed.policy.editor_history, HistoryMode::Off, "{text}");
            assert_eq!(parsed.problems.len(), 1, "{text}");
        }
        let unknown = parse("[input_editor]\nenabled = false\n");
        assert_eq!(unknown.policy, Policy::unrestricted());
        assert_eq!(
            unknown.problems,
            [Problem::Unknown {
                line: 2,
                key: "enabled".into()
            }]
        );
        assert_eq!(Policy::strictest().editor_history, HistoryMode::Off);
    }

    #[test]
    fn invalid_values_make_that_setting_strictest() {
        let open = Policy::unrestricted;
        let all_denied: BTreeSet<Right> = Right::ALL.into_iter().collect();
        let cases: [(&str, &str, Policy); 9] = [
            (
                "[plugins]\nenabled = \"no\"\n",
                "enabled",
                Policy {
                    plugins: PluginAccess::Off,
                    ..open()
                },
            ),
            (
                "[plugins]\ndeny_rights = [\"screen.read\", \"screen-read\"]\n",
                "deny_rights",
                Policy {
                    denied_rights: all_denied.clone(),
                    ..open()
                },
            ),
            (
                "[plugins]\ndeny_rights = \"network\"\n",
                "deny_rights",
                Policy {
                    denied_rights: all_denied.clone(),
                    ..open()
                },
            ),
            (
                "[plugins]\nallowed_servers = \"a.example\"\n",
                "allowed_servers",
                Policy {
                    servers: Some(Vec::new()),
                    ..open()
                },
            ),
            (
                "[rules]\nallow_automatic = 1\n",
                "allow_automatic",
                Policy {
                    automatic: false,
                    ..open()
                },
            ),
            (
                "[plugins]\nstore_mib = -1\n",
                "store_mib",
                Policy {
                    plugin_store: 0,
                    ..open()
                },
            ),
            (
                "[rules]\nallow_plugin_rules = \"yes\"\n",
                "allow_plugin_rules",
                Policy {
                    plugin_rules: false,
                    ..open()
                },
            ),
            (
                "[updates]\nmode = \"sometimes\"\n",
                "mode",
                Policy {
                    updates: Updates::Off,
                    ..open()
                },
            ),
            ("\nversion = \"1\"\n", "version", open()),
        ];
        for (text, key, expected) in cases {
            let parsed = parse(text);
            assert_eq!(parsed.broken, None, "{text}");
            assert_eq!(parsed.policy, expected, "{text}");
            assert_eq!(
                parsed.problems,
                [Problem::Invalid {
                    line: 2,
                    key: key.to_owned(),
                }],
                "{text}"
            );
        }
    }

    #[test]
    fn the_rights_of_the_rule_engine_can_be_denied() {
        let parsed = parse("[plugins]\ndeny_rights = [\"rule.events\", \"rule.suggest\"]\n");
        assert_eq!(parsed.problems, []);
        assert_eq!(
            parsed.policy.denied_rights,
            BTreeSet::from([Right::RuleEvents, Right::RuleSuggest])
        );
        assert!(!parsed.policy.right_allowed(Right::RuleEvents));
        assert!(!parsed.policy.right_allowed(Right::RuleSuggest));
        assert!(parsed.policy.right_allowed(Right::Palette));
    }

    #[test]
    fn a_line_not_understood_breaks_the_file() {
        for (text, line) in [
            ("[plugins]\nenabled = true\nthis is not toml\n", 3),
            ("[plugins.extra]\n", 1),
            ("[plugins]\ndeny_rights = [\"network\"\n[rules]\n", 2),
            ("version = 1\nmode = notice\n", 2),
        ] {
            let parsed = parse(text);
            assert_eq!(parsed.broken, Some(line), "{text}");
            assert_eq!(parsed.policy, Policy::strictest(), "{text}");
        }
    }

    #[test]
    fn unknown_keys_and_sections_are_reported_and_ignored() {
        let parsed = parse(
            "colour = \"red\"\n[plugins]\nenabled = true\nsandbox = true\n[future]\nanything = 1\n\
             [[allowed_host]]\nname = \"x\"\n[rules]\nallow_automatic = true\n",
        );
        assert_eq!(parsed.policy, Policy::unrestricted());
        assert_eq!(
            parsed.problems,
            [
                Problem::Unknown {
                    line: 1,
                    key: "colour".to_owned()
                },
                Problem::Unknown {
                    line: 4,
                    key: "sandbox".to_owned()
                },
                Problem::Unknown {
                    line: 5,
                    key: "[future]".to_owned()
                },
                Problem::Unknown {
                    line: 7,
                    key: "[[allowed_host]]".to_owned()
                },
            ]
        );
        assert_eq!(
            parsed.problems[1].text(),
            "Line 4: unknown setting “sandbox” (ignored)."
        );
    }

    #[test]
    fn a_newer_version_is_reported_and_the_rest_applies() {
        let parsed = parse("version = 2\n[rules]\nallow_automatic = false\n");
        assert_eq!(parsed.problems, [Problem::Newer { version: 2 }]);
        assert!(!parsed.policy.automatic);
    }

    #[test]
    fn a_key_given_twice_is_strictest() {
        let parsed = parse("[updates]\nmode = \"auto\"\nmode = \"auto\"\n");
        assert_eq!(parsed.policy.updates, Updates::Off);
        assert_eq!(
            parsed.problems,
            [Problem::Twice {
                line: 3,
                key: "mode".to_owned()
            }]
        );
        // Also across two headers of the same table.
        let parsed = parse("[plugins]\nenabled = true\n[rules]\n[plugins]\nenabled = true\n");
        assert_eq!(parsed.policy.plugins, PluginAccess::Off);
    }

    #[test]
    fn servers_match_exactly_by_port_and_below_a_suffix() {
        let policy = policy_of(
            "[plugins]\nallowed_servers = [\"a.example\", \"b.example:8443\", \"*.corp.example\", \"API.Example.com\"]\n",
        );
        let allowed = |host: &str, port: u16| policy.network_target_allowed(host, port);
        assert!(allowed("a.example", 443));
        assert!(!allowed("a.example", 8443));
        assert!(allowed("b.example", 8443));
        assert!(!allowed("b.example", 443));
        assert!(allowed("x.corp.example", 443));
        assert!(allowed("y.x.corp.example", 443));
        assert!(!allowed("corp.example", 443));
        assert!(!allowed("xcorp.example", 443));
        assert!(!allowed("x.corp.example", 8443));
        assert!(allowed("api.example.com", 443));
        assert!(!allowed("other.example", 443));
        assert!(policy.host_allowed(&host("a.example")));

        let parsed = parse(
            "[plugins]\nallowed_servers = [\"10.0.0.1\", \"*\", \"*.\", \"*.*.x\", \"a..b\", \"user@x\", \"x:0\", \"x:08443\", \"ok.example\"]\n",
        );
        assert_eq!(
            parsed.policy.servers,
            Some(vec![Server::Exact(host("ok.example"))])
        );
        assert_eq!(parsed.problems.len(), 8);
        assert!(matches!(
            &parsed.problems[0],
            Problem::BadServer { line: 2, entry } if entry == "10.0.0.1"
        ));

        let none = policy_of("[plugins]\nallowed_servers = []\n");
        assert!(!none.network_target_allowed("a.example", 443));
        let any = policy_of("[plugins]\nenabled = true\n");
        assert!(any.network_target_allowed("a.example", 443));
        let no_network = policy_of("[plugins]\ndeny_rights = [\"network\"]\n");
        assert!(!no_network.host_allowed(&host("a.example")));
    }

    #[test]
    fn plugin_allow_list_by_key_name_or_both() {
        let by_key = policy_of(&format!("[[allowed_plugin]]\nkey = \" {KEY_A} \"\n"));
        assert!(by_key.plugin_allowed("demo", Some(KEY_A)));
        assert!(by_key.plugin_allowed("other", Some(KEY_A)));
        assert!(!by_key.plugin_allowed("demo", Some(KEY_B)));
        assert!(!by_key.plugin_allowed("demo", None));

        let by_name = policy_of("[[allowed_plugin]]\nname = \"demo\"\n");
        assert!(by_name.plugin_allowed("demo", None));
        assert!(by_name.plugin_allowed("demo", Some(KEY_B)));
        assert!(!by_name.plugin_allowed("other", None));

        let both = policy_of(&format!(
            "[[allowed_plugin]]\nname = \"demo\"\nkey = \"{KEY_A}\"\n"
        ));
        assert!(both.plugin_allowed("demo", Some(KEY_A)));
        assert!(!both.plugin_allowed("demo", Some(KEY_B)));
        assert!(!both.plugin_allowed("demo", None));
        assert!(!both.plugin_allowed("other", Some(KEY_A)));
        assert!(both.check_plugin("demo", Some(KEY_A)).is_ok());
        assert_eq!(
            both.check_plugin("demo", None),
            Err(
                "The system policy does not allow this plugin (its name or signing key is not listed)."
                    .to_owned()
            )
        );

        // Entries that are not valid are left out; the list still counts (nothing allowed).
        for text in [
            "[[allowed_plugin]]\nname = \"Bad Name\"\n",
            "[[allowed_plugin]]\nkey = \"not a key\"\n",
            "[[allowed_plugin]]\n",
            "[[allowed_plugin]]\nname = \"demo\"\ncolour = \"red\"\n",
            "[[allowed_plugin]]\nname = \"demo\"\nname = \"demo\"\n",
        ] {
            let parsed = parse(text);
            assert_eq!(
                parsed.policy.plugins,
                PluginAccess::Listed(Vec::new()),
                "{text}"
            );
            assert_eq!(parsed.problems, [Problem::BadPlugin { line: 1 }], "{text}");
            assert!(!parsed.policy.plugin_allowed("demo", None), "{text}");
        }

        // `enabled = false` wins over the list, wherever it stands.
        let off = policy_of("[[allowed_plugin]]\nname = \"demo\"\n[plugins]\nenabled = false\n");
        assert_eq!(off.plugins, PluginAccess::Off);
        assert!(!off.plugin_allowed("demo", None));
        assert!(!off.plugins_allowed());
        assert_eq!(
            off.check_plugin("demo", None),
            Err("The system policy does not allow plugins.".to_owned())
        );
    }

    #[test]
    fn limits_cut_lists_and_problems() {
        let servers: Vec<String> = (0..200).map(|i| format!("\"s{i}.example\"")).collect();
        let parsed = parse(&format!(
            "[plugins]\nallowed_servers = [{}]\n",
            servers.join(", ")
        ));
        assert_eq!(
            parsed.policy.servers.as_ref().map(Vec::len),
            Some(MAX_SERVERS)
        );
        assert_eq!(
            parsed.problems,
            [Problem::TooMany {
                key: "allowed_servers",
                count: MAX_SERVERS
            }]
        );

        let entries: String = (0..70)
            .map(|i| format!("[[allowed_plugin]]\nname = \"p{i}\"\n"))
            .collect();
        let parsed = parse(&entries);
        let PluginAccess::Listed(list) = &parsed.policy.plugins else {
            panic!("a list: {:?}", parsed.policy.plugins);
        };
        assert_eq!(list.len(), MAX_ALLOWED_PLUGINS);
        assert_eq!(parsed.problems.len(), 1);

        let unknown: String = (0..100).map(|i| format!("unknown{i} = 1\n")).collect();
        let parsed = parse(&unknown);
        assert_eq!(parsed.problems.len(), MAX_PROBLEMS + 1);
        assert_eq!(parsed.problems[MAX_PROBLEMS], Problem::More { count: 80 });
        assert_eq!(parsed.problems[MAX_PROBLEMS].text(), "and 80 more");

        // Keys from the file are shown on one short line without hidden characters.
        let long = "k".repeat(100);
        let parsed = parse(&format!(
            "\"a\u{202e}b\" = 1\n\"tab\there\" = 1\n\"new\\nline\" = 1\n{long} = 1\n"
        ));
        assert_eq!(parsed.problems.len(), 4);
        for problem in &parsed.problems {
            let text = problem.text();
            assert_eq!(text.lines().count(), 1, "{text:?}");
            assert!(!text.chars().any(crate::cleantext::is_hidden), "{text:?}");
            assert!(text.chars().count() < 120, "{text:?}");
        }
    }

    /// Whether `policy` allows each of a fixed set of things.
    fn probes(policy: &Policy) -> Vec<bool> {
        let mut out = Vec::new();
        for name in ["demo", "x"] {
            for key in [Some(KEY_A), Some(KEY_B), None] {
                out.push(policy.plugin_allowed(name, key));
            }
        }
        out.extend(
            Right::ALL
                .into_iter()
                .map(|right| policy.right_allowed(right)),
        );
        for (host, port) in [
            ("a.example", 443),
            ("b.a.example", 443),
            ("a.example", 8443),
        ] {
            out.push(policy.network_target_allowed(host, port));
        }
        out.extend([
            policy.plugins_allowed(),
            policy.automatic_allowed(),
            policy.plugin_rules_allowed(),
            policy.update_checks_allowed(),
            !policy.updater_notice_only(),
            policy.clipboard_history_allowed(),
        ]);
        out
    }

    #[test]
    fn strictest_is_at_least_as_strict_as_any_policy() {
        let strict = probes(&Policy::strictest());
        assert!(strict.iter().all(|allowed| !allowed));
        for text in [
            "",
            "[plugins]\nenabled = false\n",
            "[plugins]\nallowed_servers = []\ndeny_rights = [\"network\"]\n",
            "[updates]\nmode = \"off\"\n",
            "[[allowed_plugin]]\nname = \"demo\"\n",
        ] {
            let policy = parse(text).policy;
            for (strict, other) in strict.iter().zip(probes(&policy)) {
                assert!(!strict || other, "{text}");
            }
        }
    }

    #[test]
    fn locked_follows_the_settings() {
        let open = Policy::unrestricted();
        for setting in [
            Locked::CheckUpdates,
            Locked::Plugins,
            Locked::Automatic,
            Locked::PluginRules,
        ] {
            assert!(!open.locked(setting));
            assert!(Policy::strictest().locked(setting));
        }
        let notice = policy_of("[updates]\nmode = \"notice\"\n");
        assert!(notice.update_checks_allowed() && notice.updater_notice_only());
        assert!(!notice.locked(Locked::CheckUpdates));
        let off = policy_of("[updates]\nmode = \"off\"\n");
        assert!(!off.update_checks_allowed() && off.updater_notice_only());
        assert!(off.locked(Locked::CheckUpdates));
        assert!(open.update_checks_allowed() && !open.updater_notice_only());
    }

    // ---- The file and its trust check ----

    fn euid() -> u32 {
        // SAFETY: `geteuid` has no preconditions, touches no memory of ours and cannot fail.
        unsafe { libc::geteuid() }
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
        load(&Source::at(root, euid())).status
    }

    #[test]
    fn a_trusted_file_is_in_effect() {
        let tmp = tree(b"[rules]\nallow_automatic = false\nnew = 1\n");
        let loaded = load(&Source::at(&tmp.0, euid()));
        assert!(!loaded.policy.automatic);
        assert_eq!(
            loaded.status,
            Status::Active {
                problems: vec![Problem::Unknown {
                    line: 3,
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
        let loaded = load(&Source::at(&tmp.0, euid()));
        assert_eq!(loaded.status, Status::Absent);
        assert_eq!(loaded.policy, Policy::unrestricted());
    }

    #[test]
    fn files_and_folders_others_can_change_are_ignored() {
        for mode in [0o664, 0o666, 0o646] {
            let tmp = tree(b"[plugins]\nenabled = false\n");
            set_mode(&file_of(&tmp), mode);
            let loaded = load(&Source::at(&tmp.0, euid()));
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
        let tmp = tree(b"[plugins]\nenabled = false\n");
        let file = file_of(&tmp);
        let real = tmp.0.join("real.toml");
        fs::rename(&file, &real).unwrap();
        std::os::unix::fs::symlink(&real, &file).unwrap();
        assert_eq!(status_at(&tmp.0), Status::Ignored(Untrusted::Link));

        let tmp = tree(b"[plugins]\nenabled = false\n");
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
            load(&Source::at(&tmp.0, euid() + 1)).status,
            Status::Ignored(Untrusted::UnsafeFolder)
        );
        let file = file_of(&tmp);
        let meta = fs::metadata(&file).unwrap();
        assert_eq!(check_file(&meta, euid()), Ok(()));
        assert_eq!(check_file(&meta, euid() + 1), Err(Untrusted::NotOwner));
        let folder = fs::metadata(tmp.0.join("etc")).unwrap();
        assert_eq!(check_file(&folder, euid()), Err(Untrusted::NotRegular));
        set_mode(&file, 0o646);
        let meta = fs::metadata(&file).unwrap();
        assert_eq!(check_file(&meta, euid()), Err(Untrusted::Writable));
    }

    #[test]
    fn only_a_policy_in_effect_forbids_kept_shells() {
        let verdict = |text: &[u8]| {
            let tmp = tree(text);
            sessions_verdict(&load(&Source::at(&tmp.0, euid())))
        };
        assert_eq!(verdict(b""), SessionsVerdict::Allowed);
        assert_eq!(
            verdict(b"[updates]\nmode = \"off\"\n"),
            SessionsVerdict::Allowed
        );
        assert_eq!(
            verdict(b"[sessions]\npersistent = false\n"),
            SessionsVerdict::Forbidden
        );
        assert_eq!(
            verdict(b"[sessions]\npersistent = 1\n"),
            SessionsVerdict::Forbidden
        );
        // A typo elsewhere, or a file that cannot be read now: no new shells, but the running
        // ones are not ended for it.
        assert_eq!(
            verdict(b"[updates]\nmode = \"off\"\nwhat?\n"),
            SessionsVerdict::Unusable
        );
        assert_eq!(verdict(b"version = 1\n\xff\n"), SessionsVerdict::Unusable);
        // No file, or one that is not trusted: nothing is restricted.
        let tmp = TempDir::new();
        assert_eq!(
            sessions_verdict(&load(&Source::at(&tmp.0, euid()))),
            SessionsVerdict::Allowed
        );
    }

    #[test]
    fn a_trusted_file_that_cannot_be_used_gives_the_strictest_settings() {
        let check = |text: &[u8], expected: Unusable| {
            let tmp = tree(text);
            let loaded = load(&Source::at(&tmp.0, euid()));
            assert_eq!(loaded.status, Status::Strictest(expected));
            assert_eq!(loaded.policy, Policy::strictest());
        };
        check(
            b"[rules]\nallow_automatic = true\nwhat?\n",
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
        if euid() != 0 {
            let tmp = tree(b"");
            set_mode(&file_of(&tmp), 0o000);
            assert_eq!(
                status_at(&tmp.0),
                Status::Strictest(Unusable::PermissionDenied)
            );
        }
    }

    #[test]
    fn the_summary_names_what_applies() {
        let open = Policy::unrestricted().summary();
        assert_eq!(
            open[..6],
            [
                ("Plugins".to_owned(), "Allowed".to_owned()),
                ("Plugin rights never granted".to_owned(), "None".to_owned()),
                (
                    "Servers plugins may reach".to_owned(),
                    "Any server you approve".to_owned()
                ),
                (
                    "Run rule commands without asking".to_owned(),
                    "Allowed".to_owned()
                ),
                (
                    "Rules suggested by plugins".to_owned(),
                    "Allowed".to_owned()
                ),
                (
                    "Updates".to_owned(),
                    "Checked and installed by Patina".to_owned()
                ),
            ]
        );
        // The rows of the SSH tunnels come after those of the plugin repositories.
        for row in [
            ("SSH tunnels".to_owned(), "Allowed".to_owned()),
            (
                "Tunnel listen addresses".to_owned(),
                "Any address".to_owned(),
            ),
        ] {
            assert!(open[6..].contains(&row), "{row:?}");
        }
        let policy = policy_of(&format!(
            "[plugins]\ndeny_rights = [\"network\"]\nallowed_servers = [\"a.example:8443\", \"*.corp.example\"]\n\
             [updates]\nmode = \"notice\"\n[[allowed_plugin]]\nname = \"demo\"\n[[allowed_plugin]]\nname = \"x\"\nkey = \"{KEY_A}\"\n"
        ));
        let values: Vec<String> = policy
            .summary()
            .into_iter()
            .map(|(_, value)| value)
            .collect();
        assert_eq!(values[0], "Only these: demo, x (key …u70pmE91)");
        assert_eq!(values[1], "Network access");
        assert_eq!(values[2], "a.example:8443, *.corp.example");
        assert_eq!(values[5], "Shown; your administrator installs them");
        let values: Vec<String> = Policy::strictest()
            .summary()
            .into_iter()
            .map(|(_, value)| value)
            .collect();
        assert_eq!(values[0], "Not allowed");
        assert_eq!(values[2], "None");
        assert_eq!(values[5], "Not checked");
    }

    // ---- Trusted plugin sources ----

    #[test]
    fn trusted_sources_are_open_by_default_and_can_be_limited_or_forbidden() {
        let open = Policy::unrestricted();
        assert!(open.trust_allowed() && !open.locked(Locked::TrustedSources));
        assert!(open.repo_trust_allowed("https://x.example/") && open.key_trust_allowed(KEY_A));
        let limited = policy_of(&format!(
            "[plugins]\ntrusted_repos = [\"https://Plugins.Example.com/patina\"]\ntrusted_keys = [\" {KEY_A} \"]\n"
        ));
        assert!(limited.repo_trust_allowed("https://plugins.example.com/patina/"));
        assert!(!limited.repo_trust_allowed("https://x.example/"));
        assert!(limited.key_trust_allowed(KEY_A) && !limited.key_trust_allowed(KEY_B));
        let row = |policy: &Policy| {
            policy
                .summary()
                .into_iter()
                .find(|(label, _)| label == "Trusted plugin sources")
                .map(|(_, value)| value)
                .unwrap()
        };
        assert_eq!(row(&open), "Allowed");
        assert_eq!(
            row(&limited),
            "Only these: https://plugins.example.com/patina/; …u70pmE91"
        );
        let off = policy_of("[plugins]\ntrusted_sources = false\n");
        assert!(!off.trust_allowed() && off.locked(Locked::TrustedSources));
        assert!(!off.repo_trust_allowed("https://x.example/") && !off.key_trust_allowed(KEY_A));
        assert_eq!(row(&off), "Not allowed");
        // Plugins off: nothing is trusted either.
        let no_plugins = policy_of("[plugins]\nenabled = false\n");
        assert!(!no_plugins.trust_allowed());
        // A value that is not understood makes the setting strictest.
        for (text, check) in [
            ("[plugins]\ntrusted_sources = \"yes\"\n", "trusted_sources"),
            (
                "[plugins]\ntrusted_repos = [\"http://a.example/\"]\n",
                "trusted_repos",
            ),
            ("[plugins]\ntrusted_keys = [\"RWQ\"]\n", "trusted_keys"),
        ] {
            let parsed = parse(text);
            assert_eq!(
                parsed.problems,
                [Problem::Invalid {
                    line: 2,
                    key: check.into()
                }]
            );
            let trust = &parsed.policy.trust;
            assert!(
                !trust.sources || trust.repos == Some(Vec::new()) || trust.keys == Some(Vec::new()),
                "{text}"
            );
        }
        assert!(!Policy::strictest().trust_allowed());
    }

    // ---- Plugin repositories ----

    const REPO_KEY: &str = "RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx";

    #[test]
    fn plugin_repositories_read_their_settings() {
        let open = Policy::unrestricted();
        assert!(open.repos_allowed() && open.official_repo_allowed() && open.user_repos_allowed());
        assert!(open.user_repo_key_allowed(KEY_A));
        let text = format!(
            "[plugin_repos]\nenabled = true\nofficial = false\nuser_repos = true\n\
             allowed_keys = [\"{KEY_A}\", \" {KEY_A} \"]\n\
             [[plugin_repo]]\nname = \"Company plugins\"\nurl = \"https://Plugins.Example.com/patina\"\nkey = \"{KEY_B}\"\n\
             [[plugin_repo]]\nname = \"Second\"\nurl = \"https://b.example/\"\nkey = \"{REPO_KEY}\"\n"
        );
        let parsed = parse(&text);
        assert_eq!(parsed.problems, []);
        let repos = &parsed.policy.repos;
        assert_eq!(
            *repos,
            RepoPolicy {
                enabled: true,
                official: false,
                user_repos: true,
                allowed_keys: Some(vec![KEY_A.to_owned()]),
                repos: vec![
                    PolicyRepo {
                        name: "Company plugins".into(),
                        url: "https://plugins.example.com/patina/".into(),
                        key: KEY_B.into(),
                    },
                    PolicyRepo {
                        name: "Second".into(),
                        url: "https://b.example/".into(),
                        key: REPO_KEY.into(),
                    },
                ],
            }
        );
        let policy = &parsed.policy;
        assert!(policy.repos_allowed() && !policy.official_repo_allowed());
        assert!(policy.user_repo_key_allowed(KEY_A) && !policy.user_repo_key_allowed(KEY_B));
        let url = "https://plugins.example.com/patina/";
        assert_eq!(policy.check_repo(RepoOrigin::Policy, url, KEY_B), Ok(()));
        assert!(policy.check_repo(RepoOrigin::Policy, url, KEY_A).is_err());
        assert!(policy
            .check_repo(RepoOrigin::Policy, "https://x.example/", KEY_B)
            .is_err());
        assert!(policy
            .check_repo(RepoOrigin::Official, repo::OFFICIAL_URL, REPO_KEY)
            .is_err());
        assert_eq!(
            policy.check_repo(RepoOrigin::User, "https://u.example/", KEY_A),
            Ok(())
        );
        let refused = policy
            .check_repo(RepoOrigin::User, "https://u.example/", KEY_B)
            .unwrap_err();
        assert_eq!(
            refused,
            "The system policy does not allow repositories with this key."
        );
        assert!(policy.locked(Locked::OfficialRepo));
        assert!(!policy.locked(Locked::Repos) && !policy.locked(Locked::UserRepos));
        // Plugins off: no repositories either, whatever [plugin_repos] says.
        let off = policy_of("[plugins]\nenabled = false\n[plugin_repos]\nenabled = true\n");
        assert!(!off.repos_allowed() && !off.official_repo_allowed() && !off.user_repos_allowed());
        assert!(off.locked(Locked::Repos) && off.locked(Locked::UserRepos));
        assert_eq!(
            off.check_repo(RepoOrigin::Official, repo::OFFICIAL_URL, REPO_KEY),
            Err("The system policy does not allow plugins.".to_owned())
        );
        let no_repos = policy_of("[plugin_repos]\nenabled = false\n");
        assert!(no_repos.plugins_allowed() && !no_repos.repos_allowed());
        assert_eq!(
            no_repos.check_repo(RepoOrigin::User, "https://u.example/", KEY_A),
            Err("The system policy does not allow plugin repositories.".to_owned())
        );
        let no_own = policy_of("[plugin_repos]\nuser_repos = false\n");
        assert!(no_own.official_repo_allowed() && !no_own.user_repos_allowed());
        assert!(no_own
            .check_repo(RepoOrigin::User, "https://u.example/", KEY_A)
            .is_err());
        for setting in [Locked::Repos, Locked::OfficialRepo, Locked::UserRepos] {
            assert!(!open.locked(setting));
            assert!(Policy::strictest().locked(setting));
        }
        let strict = Policy::strictest();
        assert!(!strict.repos_allowed() && !strict.user_repo_key_allowed(KEY_A));
    }

    #[test]
    fn invalid_repository_values_make_that_setting_strictest() {
        for (text, key, expected) in [
            (
                "[plugin_repos]\nenabled = \"no\"\n",
                "enabled",
                RepoPolicy {
                    enabled: false,
                    ..RepoPolicy::unrestricted()
                },
            ),
            (
                "[plugin_repos]\nofficial = 0\n",
                "official",
                RepoPolicy {
                    official: false,
                    ..RepoPolicy::unrestricted()
                },
            ),
            (
                "[plugin_repos]\nuser_repos = \"yes\"\n",
                "user_repos",
                RepoPolicy {
                    user_repos: false,
                    ..RepoPolicy::unrestricted()
                },
            ),
            (
                "[plugin_repos]\nallowed_keys = [\"RWQ\"]\n",
                "allowed_keys",
                RepoPolicy {
                    allowed_keys: Some(Vec::new()),
                    ..RepoPolicy::unrestricted()
                },
            ),
            (
                "[plugin_repos]\nallowed_keys = \"RWQ\"\n",
                "allowed_keys",
                RepoPolicy {
                    allowed_keys: Some(Vec::new()),
                    ..RepoPolicy::unrestricted()
                },
            ),
        ] {
            let parsed = parse(text);
            assert_eq!(parsed.policy.repos, expected, "{text}");
            assert_eq!(
                parsed.problems,
                [Problem::Invalid {
                    line: 2,
                    key: key.into()
                }],
                "{text}"
            );
        }
        let twice = parse("[plugin_repos]\nofficial = true\nofficial = true\n");
        assert!(!twice.policy.repos.official);
        assert_eq!(
            twice.problems,
            [Problem::Twice {
                line: 3,
                key: "official".into()
            }]
        );
        let unknown = parse("[plugin_repos]\ncolour = 1\n");
        assert_eq!(unknown.policy, Policy::unrestricted());
        assert_eq!(
            unknown.problems,
            [Problem::Unknown {
                line: 2,
                key: "colour".into()
            }]
        );
    }

    #[test]
    fn broken_repository_entries_are_left_out() {
        let good = |name: &str, url: &str| {
            format!("[[plugin_repo]]\nname = \"{name}\"\nurl = \"{url}\"\nkey = \"{KEY_A}\"\n")
        };
        let text = [
            good("Good", "https://good.example/"),
            "[[plugin_repo]]\nname = \"No key\"\nurl = \"https://a.example/\"\n".to_owned(),
            good("Plain HTTP", "http://a.example/"),
            good("An IP", "https://10.0.0.1/"),
            good("", "https://b.example/"),
            good("Same address", "https://good.example"),
            "[[plugin_repo]]\nname = \"Bad key\"\nurl = \"https://c.example/\"\nkey = \"RWQ\"\n"
                .to_owned(),
            format!(
                "[[plugin_repo]]\nname = \"Twice\"\nname = \"Twice\"\nurl = \"https://d.example/\"\nkey = \"{KEY_A}\"\n"
            ),
            format!(
                "[[plugin_repo]]\nname = \"Extra\"\nurl = \"https://e.example/\"\nkey = \"{KEY_A}\"\nmirror = \"x\"\n"
            ),
        ]
        .concat();
        let parsed = parse(&text);
        assert_eq!(parsed.policy.repos.repos.len(), 1);
        assert_eq!(parsed.policy.repos.repos[0].name, "Good");
        assert_eq!(parsed.problems.len(), 8, "{:?}", parsed.problems);
        assert!(parsed
            .problems
            .iter()
            .all(|problem| matches!(problem, Problem::BadRepo { .. })));
        assert_eq!(parsed.problems[0], Problem::BadRepo { line: 5 });
        assert_eq!(
            Problem::BadRepo { line: 5 }.text(),
            "Line 5: plugin repository without a valid name, address or key, or given twice (left out)."
        );
        // At most MAX_POLICY_REPOS.
        let many: String = (0..MAX_POLICY_REPOS + 4)
            .map(|n| good("R", &format!("https://r{n}.example/")))
            .collect();
        let parsed = parse(&many);
        assert_eq!(parsed.policy.repos.repos.len(), MAX_POLICY_REPOS);
        assert_eq!(
            parsed.problems,
            [Problem::TooMany {
                key: "plugin_repo",
                count: MAX_POLICY_REPOS
            }]
        );
        // A repository entry does not leak into the tables after it.
        let after = parse(&format!(
            "{}[plugin_repos]\nofficial = false\n",
            good("Good", "https://good.example/")
        ));
        assert_eq!(after.problems, []);
        assert!(!after.policy.repos.official && after.policy.repos.repos.len() == 1);
    }

    #[test]
    fn the_summary_names_the_repository_settings() {
        let labels = [
            "Plugin repositories",
            "Official repository",
            "Your own repositories",
            "Repositories set by the administrator",
        ];
        let lines = |policy: &Policy| -> Vec<(String, String)> {
            policy
                .summary()
                .into_iter()
                .filter(|(label, _)| labels.contains(&label.as_str()))
                .collect()
        };
        let pair = |label: &str, value: &str| (label.to_owned(), value.to_owned());
        assert_eq!(
            lines(&Policy::unrestricted()),
            [
                pair("Plugin repositories", "Allowed"),
                pair("Official repository", "Allowed"),
                pair("Your own repositories", "Allowed"),
                pair("Repositories set by the administrator", "None"),
            ]
        );
        assert_eq!(
            lines(&Policy::strictest()),
            [
                pair("Plugin repositories", "Not allowed"),
                pair("Official repository", "Off"),
                pair("Your own repositories", "Not allowed"),
                pair("Repositories set by the administrator", "None"),
            ]
        );
        let policy = policy_of(&format!(
            "[plugin_repos]\nofficial = false\nallowed_keys = [\"{KEY_A}\", \"{KEY_B}\"]\n\
             [[plugin_repo]]\nname = \"Company plugins\"\nurl = \"https://c.example/\"\nkey = \"{KEY_B}\"\n\
             [[plugin_repo]]\nname = \"Lab\"\nurl = \"https://lab.example/\"\nkey = \"{KEY_B}\"\n"
        ));
        assert_eq!(
            lines(&policy),
            [
                pair("Plugin repositories", "Allowed"),
                pair("Official repository", "Off"),
                pair(
                    "Your own repositories",
                    "Only with these keys: …u70pmE91, …8B5EByTK"
                ),
                pair(
                    "Repositories set by the administrator",
                    "Company plugins, Lab"
                ),
            ]
        );
        let none = policy_of("[plugin_repos]\nallowed_keys = []\n");
        assert_eq!(lines(&none)[2], pair("Your own repositories", "None"));
        let report = report_details(&policy, &[]);
        assert!(report.contains("  Official repository: Off\n"), "{report}");
    }
    #[test]
    fn the_check_reports_what_applies_and_the_problems() {
        let tmp = tree(b"[rules]\nallow_automatic = false\n");
        let (report, code) = check_report(&Source::at(&tmp.0, euid()));
        assert_eq!(code, 0, "{report}");
        assert!(report.contains("Status: in effect\n"), "{report}");
        assert!(
            report.contains("  Run rule commands without asking: Not allowed\n"),
            "{report}"
        );

        let tmp = tree(b"[rules]\nallow_automatic = 0\n");
        let (report, code) = check_report(&Source::at(&tmp.0, euid()));
        assert_eq!(code, 1);
        assert!(
            report.contains("Problems:\n  Line 2: invalid value for “allow_automatic”"),
            "{report}"
        );

        let tmp = tree(b"what\n");
        let (report, code) = check_report(&Source::at(&tmp.0, euid()));
        assert_eq!(code, 1);
        assert!(
            report.contains("Status: strictest settings: line 1 is not understood\n"),
            "{report}"
        );

        let tmp = tree(b"");
        set_mode(&file_of(&tmp), 0o666);
        let (report, code) = check_report(&Source::at(&tmp.0, euid()));
        assert_eq!(code, 1);
        assert!(
            report.contains("ignored: users other than root"),
            "{report}"
        );
        assert!(!report.contains("Plugins:"), "nothing applies: {report}");

        fs::remove_file(file_of(&tmp)).unwrap();
        let (report, code) = check_report(&Source::at(&tmp.0, euid()));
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
        fs::write(&file, "[updates]\nmode = \"off\"\n").unwrap();
        set_mode(&file, 0o664);
        let (report, code) = check_draft(&file);
        assert_eq!(code, 0, "{report}");
        assert!(report.contains("  Updates: Not checked\n"), "{report}");
        fs::write(&file, "[updates]\nmode = \"never\"\n").unwrap();
        assert_eq!(check_draft(&file).1, 1);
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
            Problem::BadServer {
                line: 6,
                entry: "http://x".into(),
            },
            Problem::BadPlugin { line: 7 },
            Problem::TooMany {
                key: "allowed_servers",
                count: MAX_SERVERS,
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
                "Line 6: “http://x” is not a valid server (left out).",
                "Line 7: plugin entry without a valid name or key (left out).",
                "More than 128 entries in “allowed_servers”; the rest is left out.",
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
    fn allowed_plugins_and_servers_are_shown_as_written() {
        let only_key = AllowedPlugin {
            name: None,
            key: Some(KEY_A.into()),
        };
        assert_eq!(only_key.shown(), "key …u70pmE91");
        let neither = AllowedPlugin {
            name: None,
            key: None,
        };
        assert_eq!(neither.shown(), "");
        let policy =
            policy_of("[plugins]\nallowed_servers = [\"api.example\", \"*.corp.example:8443\"]\n");
        let shown: Vec<String> = policy
            .servers
            .as_ref()
            .expect("a list")
            .iter()
            .map(Server::shown)
            .collect();
        assert_eq!(shown, ["api.example", "*.corp.example:8443"]);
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

    #[test]
    fn evidence_logs_can_be_switched_off_and_never_on() {
        assert!(Policy::unrestricted().recording_allowed());
        assert!(!Policy::strictest().recording_allowed());
        let policy = policy_of("[recording]\nenabled = false\n");
        assert!(!policy.recording_allowed());
        assert!(policy.locked(Locked::Recording));
        assert!(policy
            .summary()
            .contains(&("Evidence logs".to_owned(), "Not allowed".to_owned())));
        let policy = policy_of("[recording]\nenabled = true\n");
        assert_eq!(policy, Policy::unrestricted());
        assert!(!policy.locked(Locked::Recording));
        assert_eq!(
            Policy::unrestricted().summary().last(),
            Some(&("Evidence logs".to_owned(), "Allowed".to_owned()))
        );
        // An invalid value takes them away.
        let parsed = parse("[recording]\nenabled = \"yes\"\n");
        assert_eq!(parsed.broken, None);
        assert!(!parsed.policy.recording_allowed());
        assert_eq!(
            parsed.problems,
            [Problem::Invalid {
                line: 2,
                key: "enabled".to_owned(),
            }]
        );
        // An unknown key in the table is reported and changes nothing.
        let parsed = parse("[recording]\nforce = true\n");
        assert!(parsed.policy.recording_allowed());
        assert_eq!(parsed.problems.len(), 1);
    }

    #[test]
    fn persistent_sessions_can_be_forbidden_and_never_forced() {
        assert!(Policy::unrestricted().persistent_sessions_allowed());
        assert!(!Policy::strictest().persistent_sessions_allowed());
        let policy = policy_of("[sessions]\npersistent = false\n");
        assert!(!policy.persistent_sessions_allowed());
        assert!(policy.locked(Locked::PersistentSessions));
        assert!(policy
            .summary()
            .contains(&("Persistent sessions".to_owned(), "Not allowed".to_owned())));
        let policy = policy_of("[sessions]\npersistent = true\n");
        assert_eq!(policy, Policy::unrestricted());
        assert!(!policy.locked(Locked::PersistentSessions));
        // An invalid value takes them away.
        let parsed = parse("[sessions]\npersistent = 1\n");
        assert_eq!(parsed.broken, None);
        assert!(!parsed.policy.persistent_sessions_allowed());
        assert_eq!(
            parsed.problems,
            [Problem::Invalid {
                line: 2,
                key: "persistent".to_owned(),
            }]
        );
        // The service asks the policy of this thread in tests.
        set_policy_for_test(policy_of("[sessions]\npersistent = false\n"));
        assert_eq!(fresh_sessions_verdict(), SessionsVerdict::Forbidden);
        set_policy_for_test(Policy::unrestricted());
        assert_eq!(fresh_sessions_verdict(), SessionsVerdict::Allowed);
    }

    #[test]
    fn shared_ssh_connections_can_be_switched_off_and_never_on() {
        assert!(Policy::unrestricted().connection_sharing);
        assert!(!Policy::strictest().connection_sharing);
        let policy = policy_of("[ssh]\nconnection_sharing = false\n");
        assert!(!policy.connection_sharing);
        assert_eq!(
            policy,
            Policy {
                connection_sharing: false,
                ..Policy::unrestricted()
            }
        );
        assert!(policy.summary().contains(&(
            "Shared ssh connections".to_owned(),
            "Not allowed".to_owned()
        )));
        let policy = policy_of("[ssh]\nconnection_sharing = true\n");
        assert_eq!(policy, Policy::unrestricted());
        assert!(Policy::unrestricted()
            .summary()
            .contains(&("Shared ssh connections".to_owned(), "Allowed".to_owned())));
        // An invalid value takes it away.
        let parsed = parse("[ssh]\nconnection_sharing = \"yes\"\n");
        assert_eq!(parsed.broken, None);
        assert!(!parsed.policy.connection_sharing);
        assert_eq!(
            parsed.problems,
            [Problem::Invalid {
                line: 2,
                key: "connection_sharing".to_owned(),
            }]
        );
        // An unknown key in the table is reported and changes nothing.
        let parsed = parse("[ssh]\ncontrol_persist = 60\n");
        assert!(parsed.policy.connection_sharing);
        assert_eq!(parsed.problems.len(), 1);
    }

    #[test]
    fn the_ai_assistant_can_be_switched_off_and_never_on() {
        assert!(Policy::unrestricted().ai_allowed());
        assert!(!Policy::strictest().ai_allowed());
        let policy = policy_of("[ai]\nenabled = false\n");
        assert!(!policy.ai_allowed());
        assert!(policy
            .summary()
            .contains(&("AI assistant".to_owned(), "Not allowed".to_owned())));
        assert!(policy_of("[ai]\nenabled = true\n").ai_allowed());
        // Not understood: as strict as possible.
        assert!(!parse("[ai]\nenabled = \"yes\"\n").policy.ai_allowed());
    }

    #[test]
    fn the_ai_agent_mode_can_be_switched_off_alone() {
        assert!(Policy::unrestricted().ai_agent_allowed());
        assert!(!Policy::strictest().ai_agent_allowed());
        let policy = policy_of("[ai]\nagent = false\n");
        assert!(policy.ai_allowed());
        assert!(!policy.ai_agent_allowed());
        assert!(policy
            .summary()
            .contains(&("AI agent mode".to_owned(), "Not allowed".to_owned())));
        // Without the assistant there is no agent either.
        assert!(!policy_of("[ai]\nenabled = false\n").ai_agent_allowed());
        // Not understood: as strict as possible.
        assert!(!parse("[ai]\nagent = 1\n").policy.ai_agent_allowed());
    }

    #[test]
    fn the_policy_can_forbid_rights_levels_of_the_agent() {
        use crate::ai::rights::Rights;
        let policy = policy_of("[ai]\nagent_forbid = [\"autonomous\", \"allowlist\"]\n");
        assert_eq!(
            policy.ai.agent_forbid,
            [Rights::Autonomous, Rights::AllowList]
        );
        assert!(policy.ai_agent_allowed());
        assert!(policy
            .summary()
            .iter()
            .any(|(key, value)| key == "Forbidden agent rights" && value.contains("Autonomous")));
        // "read" forbids the agent mode itself.
        assert!(!policy_of("[ai]\nagent_forbid = [\"read\"]\n").ai_agent_allowed());
        // Not understood (and a file that cannot be used): every level but reading.
        let strict = parse("[ai]\nagent_forbid = [\"root\"]\n").policy;
        assert_eq!(strict.ai.agent_forbid, Rights::ALL[1..]);
        assert!(strict.ai_agent_allowed());
        assert_eq!(Policy::strictest().ai.agent_forbid, Rights::ALL[1..]);
        assert!(Policy::unrestricted().ai.agent_forbid.is_empty());
        // Without automatic rule runs nothing runs alone for the agent either.
        let held = policy_of("[rules]\nallow_automatic = false\n");
        assert_eq!(
            held.agent_forbidden(),
            [Rights::AllowList, Rights::Autonomous]
        );
        assert!(held
            .summary()
            .iter()
            .any(|(key, value)| key == "Forbidden agent rights"
                && value.contains("Allow list")
                && value.contains("Autonomous")));
        let both =
            policy_of("[rules]\nallow_automatic = false\n[ai]\nagent_forbid = [\"autonomous\"]\n");
        assert_eq!(
            both.agent_forbidden(),
            [Rights::Autonomous, Rights::AllowList]
        );
        assert!(Policy::unrestricted().agent_forbidden().is_empty());
    }

    #[test]
    fn the_ai_policy_holds_providers_levels_and_redaction() {
        use crate::evidence::redact::Category;
        let policy = policy_of(
            "[ai]\nproviders = [\"ai.example.org\", \"localhost:11434\", \"*.corp.example\"]\n\
             levels = true\nlevel_names = [\"open\", \"restricted\", \"closed\"]\n\
             redact = true\nredact_categories = [\"secret\", \"ip\"]\n",
        );
        let ai = &policy.ai;
        assert!(ai.enabled);
        assert!(ai.provider_allowed("ai.example.org", 443));
        assert!(ai.provider_allowed("localhost", 11434));
        assert!(ai.provider_allowed("llm.corp.example", 443));
        assert!(!ai.provider_allowed("api.openai.com", 443));
        assert!(!ai.provider_allowed("localhost", 443));
        assert_eq!(ai.levels, Some(true));
        assert_eq!(
            ai.level_names.as_deref(),
            Some(
                &[
                    "open".to_owned(),
                    "restricted".to_owned(),
                    "closed".to_owned()
                ][..]
            )
        );
        assert_eq!(ai.redact, Some(true));
        assert_eq!(
            ai.redact_categories,
            Some(vec![Category::Secret, Category::Ip])
        );
        let summary = policy.summary();
        for row in [
            (
                "AI providers",
                "ai.example.org, localhost:11434, *.corp.example",
            ),
            ("AI classification levels", "Always on"),
            ("AI level names", "open, restricted, closed"),
            ("AI redaction", "Always on"),
            ("AI redaction covers", "Tokens and passwords, IP addresses"),
        ] {
            assert!(
                summary.contains(&(row.0.to_owned(), row.1.to_owned())),
                "{row:?}: {summary:?}"
            );
        }
        // Held off is held off; nothing set: nothing held, no rows.
        let off = policy_of("[ai]\nlevels = false\nredact = false\nproviders = []\n").ai;
        assert_eq!((off.levels, off.redact), (Some(false), Some(false)));
        assert!(
            !off.provider_allowed("localhost", 11434),
            "an empty list allows none"
        );
        assert_eq!(policy_of("[ai]\nenabled = true\n"), Policy::unrestricted());
        assert!(!Policy::unrestricted()
            .summary()
            .iter()
            .any(|(label, _)| label.starts_with("AI ")
                && label != "AI assistant"
                && label != "AI agent mode"));
        // Not understood: as strict as possible (levels on, everything redacted, no provider).
        for (text, check) in [
            ("[ai]\nproviders = [\"bad host!\"]\n", 0),
            ("[ai]\nlevel_names = [\"one\"]\n", 1),
            ("[ai]\nredact_categories = [\"faces\"]\n", 2),
            ("[ai]\nlevels = \"yes\"\n", 1),
        ] {
            let parsed = parse(text);
            assert_eq!(parsed.broken, None, "{text}");
            assert_eq!(parsed.problems.len(), 1, "{text}");
            let ai = parsed.policy.ai;
            match check {
                0 => assert_eq!(ai.providers, Some(Vec::new())),
                1 => assert_eq!(ai.levels, Some(true)),
                _ => assert_eq!(
                    (ai.redact, ai.redact_categories),
                    (Some(true), Some(Category::ALL.to_vec()))
                ),
            }
        }
        let strictest = AiPolicy::strictest();
        assert_eq!(
            (strictest.levels, strictest.redact),
            (Some(true), Some(true))
        );
    }

    #[test]
    fn the_tmux_integration_can_be_switched_off_and_never_on() {
        assert!(Policy::unrestricted().tmux_allowed());
        assert!(!Policy::strictest().tmux_allowed());
        let policy = policy_of("[tmux]\nenabled = false\n");
        assert!(!policy.tmux_allowed());
        assert!(policy
            .summary()
            .contains(&("tmux integration".to_owned(), "Not allowed".to_owned())));
        let policy = policy_of("[tmux]\nenabled = true\n");
        assert_eq!(policy, Policy::unrestricted());
        assert!(Policy::unrestricted()
            .summary()
            .contains(&("tmux integration".to_owned(), "Allowed".to_owned())));
        // An invalid value takes it away.
        let parsed = parse("[tmux]\nenabled = \"yes\"\n");
        assert_eq!(parsed.broken, None);
        assert!(!parsed.policy.tmux_allowed());
        assert_eq!(
            parsed.problems,
            [Problem::Invalid {
                line: 2,
                key: "enabled".to_owned(),
            }]
        );
        // An unknown key in the table is reported and changes nothing.
        let parsed = parse("[tmux]\nsession = \"x\"\n");
        assert!(parsed.policy.tmux_allowed());
        assert_eq!(parsed.problems.len(), 1);
    }

    #[test]
    fn the_clipboard_history_can_be_switched_off_and_never_on() {
        assert!(Policy::unrestricted().clipboard_history_allowed());
        assert!(!Policy::strictest().clipboard_history_allowed());
        assert!(Policy::strictest().locked(Locked::ClipboardHistory));
        let policy = policy_of("[clipboard]\nhistory = false\n");
        assert!(!policy.clipboard_history_allowed());
        assert!(policy.locked(Locked::ClipboardHistory));
        assert!(policy
            .summary()
            .contains(&("Clipboard history".to_owned(), "Not allowed".to_owned())));
        assert_eq!(
            policy_of("[clipboard]\nhistory = true\n"),
            Policy::unrestricted()
        );
        // An invalid value takes it away.
        let parsed = parse("[clipboard]\nhistory = 1\n");
        assert!(!parsed.policy.clipboard_history_allowed());
        assert_eq!(
            parsed.problems,
            [Problem::Invalid {
                line: 2,
                key: "history".to_owned(),
            }]
        );
    }
}
