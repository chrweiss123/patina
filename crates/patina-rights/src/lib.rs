// SPDX-License-Identifier: GPL-3.0-or-later
//! The one rights engine for plugins, Lua, the AI, script access, relay roles and policy.
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
//! The model in short is in `docs/rights.md`.
//!
//! # From Patina 2.x
//!
//! The plugin rights of API 3 to 6 are listed in [`V2_PLUGIN_RIGHTS`]. The keys of the system
//! policy (`/etc/patina/policy.toml`) become rules of [`Policy`]; a rule applies to every subject.
//!
//! | 2.x key | 3.0 rule |
//! |---|---|
//! | `[plugins] enabled = false` | `deny` `plugin.install`, `plugin.run` |
//! | `deny_rights = [..]` | `deny` the new ids of [`V2_PLUGIN_RIGHTS`] |
//! | `allowed_servers` | `only` `net.fetch`, each entry with its port (`api.example.com:443`) |
//! | `trusted_sources = false` | `deny` `plugin.trust.*` |
//! | `trusted_repos`, `trusted_keys` | `only` `plugin.trust.repo`, `plugin.trust.key` |
//! | `store_mib` | no right: a number (the plugin store size) next to the rules |
//! | `[[allowed_plugin]]` | no right: a list of name and key pairs next to the rules |
//! | `[rules] allow_automatic = false` | `deny` `rules.auto`, `ai.agent.allowlist`, `ai.agent.autonomous` |
//! | `allow_plugin_rules = false` | `deny` `rules.suggest`, `rules.plugin` |
//! | `[updates] mode = "notice"` / `"off"` | `deny` `updates.install` / `updates.*` |
//! | `[tunnels] enabled = false` | `deny` `tunnel.*` |
//! | `allowed_kinds` | `only` `tunnel.start` (`local`, `socks`, `remote`) |
//! | `loopback_only = true` | `only` `tunnel.listen` (`127.0.0.1`, `::1`) |
//! | `[input_editor] history = "memory"` / `"off"` | `deny` `input.history.file` / `input.history.*` |
//! | `[recording] enabled = false` | `deny` `evidence.record` |
//! | `[sessions] persistent = false` | `deny` `session.persist` |
//! | `[ssh] connection_sharing = false` | `deny` `ssh.share` |
//! | `[tmux] enabled = false` | `deny` `tmux.connect` |
//! | `[clipboard] history = false` | `deny` `clipboard.history` |
//! | `[plugin_repos] enabled = false` | `deny` `plugin.repo.*` |
//! | `official = false` | `never` `plugin.repo.use` on `official` |
//! | `user_repos = false` | `deny` `plugin.repo.add` |
//! | `allowed_keys` | `only` `plugin.repo.add` (the key is the resource) |
//! | `[[plugin_repo]]` | no right: the repositories every user gets (data) |
//! | `[ai] enabled = false` | `deny` `ai.*` |
//! | `agent = false` | `deny` `ai.agent.*` |
//! | `agent_forbid = [..]` | `deny` `ai.agent.<level>` for each (`read` forbids the agent: `ai.agent.*`) |
//! | `providers` | `only` `ai.chat` (the provider host) |
//! | `levels`, `level_names`, `redact`, `redact_categories` | no right: classification and redaction settings stay keys |
//! | `[vpn] enabled = false` | `deny` `vpn.*` |
//! | `profiles`, `endpoints` | `only` `vpn.import` and `vpn.start` (profile name), `only` `vpn.endpoint` |
//! | `[remote] enabled = false` | `deny` `remote.*`, `share.*`, `relay.*` |
//! | `preset_relays` | no right: relays every user gets (data); their hosts also go into `relays` |
//! | `relays` | `only` `remote.relay.connect` |
//! | `forbidden_relays` | `never` `remote.relay.connect` |
//! | `direct_path = false` | `deny` `remote.direct` |
//! | `max_trust_level` | `only` `remote.pair` (the levels `own`, `trusted`, `guest` up to it; `none`: empty list) |
//! | `max_guest_minutes` | no right: a number; `0` also drops `guest` from the `remote.pair` list |
//! | `require_security_key` | no right: a switch of the device check |
//! | `sharing = false` | `deny` `share.*` |
//! | `guest_sharing = false` | `deny` `share.guest` |
//! | `share_flagged = false` | `deny` `share.flagged` |
//! | `[library] enabled = false` | `deny` `library.*` |
//! | `urls` | `only` `library.use` |
//! | unreadable file | [`Policy::strictest`] |
//!
//! Other 2.x levels: the script access level of the secrets (`free`, `confirm`, `confirm-touch`,
//! `blocked`) is a grant of `Who::Kind(SubjectKind::Script)` on `secrets.read` (`Allow`, nothing,
//! nothing, `Deny`; the default `confirm` is `AskEach`, which a script cannot answer: the app shows
//! its own card and grants once; the key touch stays the secrets module's own step). A level of one
//! entry is a grant on the resource (the secret's name); the app stores the stricter of both. The
//! agent's levels read, suggest, confirm, allow list, autonomous are the rights `ai.agent.read`,
//! `.suggest`, `.confirm`, `.allowlist`, `.autonomous`. Relay roles are `Subject::Relay` with the
//! role `admin`, `approver`, `member`; paired devices `own`, `trusted`, `guest`; a shared pane's
//! onlooker `viewer`.
#![forbid(unsafe_code)]

mod catalog;
mod engine;
mod model;
mod pattern;

pub use catalog::{Catalog, CatalogError, Entry};
pub use engine::{Engine, Grant, GrantError, GrantKey, GrantRecord, DEFAULT_LOG_LIMIT};
pub use model::*;
pub use patina_ids::Right;
pub use pattern::{
    forbidden_matches, resource_matches, valid_resource_pattern, PatternError, RightPattern,
};

/// The plugin rights of Patina 2.x (API 3 to 5) and what they are called now. A right that
/// maps to two says both are needed for what the old one did; the install review shows the
/// new ones. `network` also needs `net.token` when the manifest has a `[secret]`.
pub const V2_PLUGIN_RIGHTS: [(&str, &[&str]); 25] = [
    ("palette", &["dock.command"]),
    ("status", &["dock.topbar"]),
    ("hosts", &["inventory.provide"]),
    ("snippets", &["snippets.read"]),
    ("screen.read", &["pane.read", "pane.selection"]),
    ("pane.send", &["pane.send"]),
    ("network", &["net.fetch"]),
    ("channel.publish", &["data.channel.publish"]),
    ("channel.read", &["data.channel.read"]),
    ("rule.events", &["events.rule"]),
    ("rule.suggest", &["rules.suggest"]),
    ("ioc.enrich", &["ioc.enrich"]),
    ("pane.git", &["pane.git"]),
    ("notify", &["notify.desktop"]),
    ("panel", &["dock.sidebar"]),
    ("menu.pane", &["dock.menu"]),
    ("menu.selection", &["dock.menu", "pane.selection"]),
    ("menu.host", &["dock.menu", "pane.host"]),
    ("hover.host", &["dock.hover", "pane.host"]),
    ("pane.badge", &["dock.pane.header"]),
    ("shortcut", &["dock.command"]),
    ("clipboard", &["clipboard.write"]),
    ("status.bar", &["dock.topbar"]),
    ("files", &["plugin.fs"]),
    ("programs", &["exec.run"]),
];
