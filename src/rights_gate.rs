// SPDX-License-Identifier: GPL-3.0-or-later
//! The rights gate of the plugin host: every import of a plugin (WebAssembly or Lua) asks
//! [`AppGate`]. It answers in two steps.
//!
//! 1. **Consent.** What the user granted in the install review (and on the plugin's page) is the
//!    one truth about what a plugin may use. A right that is not in the consent is refused
//!    without a question. `events.<kind>` is covered by the exact kind or its family
//!    (`events.block` covers `events.block.finished`), `net.fetch` by an approved target.
//! 2. **The rights engine** (`rights_app.rs`) for the rights it knows: the system policy
//!    (`only`, `deny`) always applies, and a right the catalogue keeps at "ask each time"
//!    (`pane.send`) is asked at every use. The consent is handed to the engine as grants of the
//!    session, so that a right the user granted at install is not asked again; `Ask` means a card
//!    waits for the user, the plugin's call fails with "needs approval" and the plugin tries
//!    again after the answer.
//!
//! The names the plugin host asks for are the ones of plugin.toml; the engine's catalogue has its
//! own (`store` is `store.use`, `ui.toast` is `notify.toast`, ...): [`engine_right`] maps them.
//! `log`, `timer`, `settings`, `events.publish` and `dock.refresh` are the plugin's own business
//! and have no engine right: the consent alone decides.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use patina_ids::{PluginId, Right};
use patina_plugin_host::{Gate, RightGate};
use patina_rights::{Decision, Grant, Level, Request, Scope, Subject, Who};

use crate::rights_app::{self, Verdict};

/// What the plugin host needs of a rights engine (the one of the app, or a fixed one in tests).
pub trait Engine: Send + Sync {
    fn check(&self, subject: &Subject, right: &str, resource: Option<&str>) -> Gate;
    /// A grant for this session; refusals (the catalogue never grants it) are ignored: the
    /// engine's own answer then stands.
    fn grant_session(&self, subject: &Subject, right: &str, resource: Option<&str>);
    fn revoke(&self, subject: &Subject, right: &str, resource: Option<&str>);
    /// Whether the engine would answer `Allow` for `right` without a resource right now: nothing
    /// is logged, asked or used up. For what is delivered to a plugin without a call of its own
    /// (events, the data of a mark), which must stop when the user takes a right back or the
    /// policy forbids it.
    fn permits(&self, subject: &Subject, right: &str) -> bool;
    /// Whether the system policy leaves `right` open for some resource (nothing is logged or
    /// asked). For a right whose use the app confirms with the user itself, so that the engine
    /// is not asked at the gate: a policy against it still ends the use here.
    fn open(&self, _right: &str) -> bool {
        true
    }
}

/// The one engine of the app.
#[derive(Clone, Copy, Debug, Default)]
pub struct RightsApp;

impl Engine for RightsApp {
    fn check(&self, subject: &Subject, right: &str, resource: Option<&str>) -> Gate {
        let request = Request {
            subject: subject.clone(),
            right: Right(right.to_owned()),
            resource: resource.map(str::to_owned),
            why: None,
        };
        match rights_app::request(&request) {
            Verdict::Allow => Gate::Allow,
            Verdict::Deny(reason) => Gate::Deny(rights_app::reason_text(reason)),
            Verdict::Asked(_) => Gate::Ask,
        }
    }

    fn grant_session(&self, subject: &Subject, right: &str, resource: Option<&str>) {
        let _ = rights_app::with(|engine| {
            engine.grant_with(
                Who::Subject(subject.clone()),
                &Right(right.to_owned()),
                resource.map(str::to_owned),
                Grant {
                    level: Level::Allow,
                    scope: Scope::Session,
                    until: None,
                },
            )
        });
    }

    fn permits(&self, subject: &Subject, right: &str) -> bool {
        let request = Request {
            subject: subject.clone(),
            right: Right(right.to_owned()),
            resource: None,
            why: None,
        };
        rights_app::with(|engine| matches!(engine.decide(&request), Decision::Allow))
    }

    fn open(&self, right: &str) -> bool {
        rights_app::may_ever(right)
    }

    fn revoke(&self, subject: &Subject, right: &str, resource: Option<&str>) {
        rights_app::revoke(
            &Who::Subject(subject.clone()),
            &Right(right.to_owned()),
            resource,
        );
    }
}

/// The family of the engine's `events.*` rights an event kind belongs to.
fn event_family(kind: &str) -> &str {
    match kind.split('.').next().unwrap_or(kind) {
        "title" => "pane",
        other => other,
    }
}

/// The right of the engine's catalogue a right of the plugin host stands for; `None`: the
/// consent alone decides.
pub fn engine_right(right: &str) -> Option<String> {
    Some(match right {
        "store" => "store.use".to_owned(),
        "ui.toast" => "notify.toast".to_owned(),
        "commands.run" => "commands.invoke".to_owned(),
        "secrets.use" => "net.token".to_owned(),
        "events.publish" => "data.channel.publish".to_owned(),
        "pane.cwd" => "pane.host".to_owned(),
        "log" | "timer" | "settings" | "dock.refresh" => return None,
        other => match other.strip_prefix("events.") {
            Some(kind) => format!("events.{}", event_family(kind)),
            None => other.to_owned(),
        },
    })
}

/// What one plugin may use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Consented {
    /// A Lua script: its own subject for the engine.
    pub lua: bool,
    pub rights: BTreeSet<String>,
    /// Approved network targets: name → `host:port`.
    pub targets: BTreeMap<String, String>,
    /// The Patina commands the manifest lists for `commands.patina` (API 7.1).
    pub commands: BTreeSet<String>,
}

impl Consented {
    pub(crate) fn subject(&self, id: &PluginId) -> Subject {
        if self.lua {
            Subject::Lua(id.clone())
        } else {
            Subject::Plugin(id.clone())
        }
    }

    fn covers(&self, right: &str) -> bool {
        if self.rights.contains(right) {
            return true;
        }
        right.strip_prefix("events.").is_some_and(|kind| {
            self.rights.contains(&format!(
                "events.{}",
                kind.split('.').next().unwrap_or(kind)
            ))
        })
    }

    /// What the engine gets as grants: the right, the resource.
    fn grants(&self) -> Vec<(String, Option<String>)> {
        let mut out: BTreeSet<(String, Option<String>)> = BTreeSet::new();
        for right in &self.rights {
            // Asked at every use, whatever the user granted at install.
            // `commands.patina` too: the app asks the user on a card for every run.
            if right == "pane.send" || right == "commands.patina" {
                continue;
            }
            if right == "net.fetch" {
                for host in self.targets.values() {
                    out.insert(("net.fetch".to_owned(), Some(host.clone())));
                }
                continue;
            }
            if let Some(engine) = engine_right(right) {
                out.insert((engine, None));
            }
        }
        out.into_iter().collect()
    }
}

/// The gate of the plugin host: consent first, then the engine.
pub struct AppGate {
    engine: Arc<dyn Engine>,
    who: Mutex<BTreeMap<PluginId, Consented>>,
}

impl AppGate {
    pub fn new(engine: Arc<dyn Engine>) -> AppGate {
        AppGate {
            engine,
            who: Mutex::new(BTreeMap::new()),
        }
    }

    /// The consent of a plugin (when it loads, and when the user changes it). The grants made
    /// for the old consent are taken back first.
    pub fn set(&self, id: &PluginId, consent: Consented) {
        let old = self.lock().insert(id.clone(), consent.clone());
        if let Some(old) = old {
            for (right, resource) in old.grants() {
                self.engine
                    .revoke(&old.subject(id), &right, resource.as_deref());
            }
        }
        for (right, resource) in consent.grants() {
            self.engine
                .grant_session(&consent.subject(id), &right, resource.as_deref());
        }
    }

    /// The plugin is unloaded: nothing is allowed for it any more.
    pub fn forget(&self, id: &PluginId) {
        if let Some(old) = self.lock().remove(id) {
            for (right, resource) in old.grants() {
                self.engine
                    .revoke(&old.subject(id), &right, resource.as_deref());
            }
            rights_app_gone(&old.subject(id));
        }
    }

    /// Whether the consent covers the right (the engine is not asked).
    pub fn granted(&self, id: &PluginId, right: &str) -> bool {
        let Some(consent) = self.consent(id) else {
            return false;
        };
        if !consent.covers(right) {
            return false;
        }
        // The consent is the user's answer at install; the engine still has the policy and the
        // answers taken back since. A target of the network is asked with its own resource.
        match engine_right(right) {
            None => true,
            Some(engine) if engine == "net.fetch" => true,
            Some(engine) if engine == "commands.patina" => self.engine.open(&engine),
            Some(engine) => self.engine.permits(&consent.subject(id), &engine),
        }
    }

    pub fn consent(&self, id: &PluginId) -> Option<Consented> {
        self.lock().get(id).cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<PluginId, Consented>> {
        self.who.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(not(test))]
fn rights_app_gone(subject: &Subject) {
    rights_app::cancel_questions_of(subject);
}

#[cfg(test)]
fn rights_app_gone(_: &Subject) {}

impl RightGate for AppGate {
    fn check(&self, plugin: &PluginId, right: &Right, resource: Option<&str>) -> Gate {
        let Some(consent) = self.consent(plugin) else {
            return Gate::Deny("the plugin is not running".to_owned());
        };
        let name = right.0.as_str();
        if !consent.covers(name) {
            return Gate::Deny(format!("the right {name} was not granted to this plugin"));
        }
        // A command of Patina: on the manifest's list, and not closed by the policy. The user is
        // asked by the app on a card with the arguments, not here (`plugin_app/patina_run.rs`).
        if name == "commands.patina" {
            return match resource {
                Some(id) if consent.commands.contains(id) => {
                    if self.engine.open(name) {
                        Gate::Allow
                    } else {
                        Gate::Deny("the system policy does not allow this".to_owned())
                    }
                }
                _ => {
                    Gate::Deny("this command is not on the plugin's list in plugin.toml".to_owned())
                }
            };
        }
        let Some(engine) = engine_right(name) else {
            return Gate::Allow;
        };
        // A network target is a name of the manifest; the engine and the policy know the server.
        let resource: Option<String> = if name == "net.fetch" {
            match resource.and_then(|r| consent.targets.get(r)) {
                Some(host) => Some(host.clone()),
                None => return Gate::Deny("this network target was not approved".to_owned()),
            }
        } else {
            resource.map(str::to_owned)
        };
        self.engine
            .check(&consent.subject(plugin), &engine, resource.as_deref())
    }
}

#[cfg(test)]
mod tests;
