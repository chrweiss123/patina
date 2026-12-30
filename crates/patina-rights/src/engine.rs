// SPDX-License-Identifier: GPL-3.0-or-later
//! The engine: policy, grants and defaults in, one decision out.

use crate::catalog::{Catalog, Entry};
use crate::model::*;
use crate::pattern::{forbidden_matches, resource_matches};
use patina_ids::Right;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A grant: the answer of the user, or a level the user (or the app for the user) set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub level: Level,
    pub scope: Scope,
    /// Seconds since the epoch; the grant ends then (autonomous mode of the agent: 15 minutes).
    pub until: Option<u64>,
}

/// What a grant is for: who, which right, and optionally one resource.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GrantKey {
    pub who: Who,
    pub right: Right,
    pub resource: Option<String>,
}

/// A grant as the app stores it (only `Scope::Always` ones are stored).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantRecord {
    pub key: GrantKey,
    pub grant: Grant,
}

/// Why a grant was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrantError {
    UnknownRight,
    /// The policy locks the right: the user cannot change it.
    Locked,
    /// The catalogue never grants this right to this kind of subject.
    NotGrantable,
    /// `Scope::Once` is an `Allow` (one use); other levels last longer.
    BadScope,
}

/// The newest lines of the audit log kept at most, and the default.
pub const DEFAULT_LOG_LIMIT: usize = 2000;
const MIN_LOG_LIMIT: usize = 10;
const MAX_RESOURCE_LOGGED: usize = 200;

/// The rights engine. See the crate documentation for the rules.
#[derive(Clone, Debug)]
pub struct Engine {
    catalog: Catalog,
    policy: Policy,
    always: BTreeMap<GrantKey, Grant>,
    session: BTreeMap<GrantKey, Grant>,
    once: BTreeSet<GrantKey>,
    log: Vec<Audit>,
    log_limit: usize,
    dropped: u64,
    /// The last time the app told (`check`, `tick`): grants with `until` before it do not count.
    now: u64,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self::with_catalog(Catalog::builtin())
    }

    pub fn with_catalog(catalog: Catalog) -> Self {
        Self {
            catalog,
            policy: Policy::default(),
            always: BTreeMap::new(),
            session: BTreeMap::new(),
            once: BTreeSet::new(),
            log: Vec::new(),
            log_limit: DEFAULT_LOG_LIMIT,
            dropped: 0,
            now: 0,
        }
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Replaces the policy. Grants stay stored; those it forbids stop counting.
    pub fn load_policy(&mut self, p: Policy) {
        self.policy = p;
    }

    /// Whether the policy locks the right (the UI shows it as fixed).
    pub fn is_locked(&self, right: &Right) -> bool {
        self.policy.lock.iter().any(|p| p.matches(right))
    }

    // ---- decisions ----

    /// The decision for a request. Pure: the same engine and request always give the same
    /// answer, and nothing changes. Order: (1) unknown right, policy `deny`, `never`, `only`
    /// refuse; (2) the level is the user's grant if there is a usable one, else the default of
    /// the subject; (3) the most specific ceiling can only make it stricter; (4) `Ask` levels
    /// are answered by a matching `Once` grant, or by a `Session` grant when only a ceiling of
    /// `Ask` holds it back; (5) a subject that cannot be asked gets `Deny(NotAskable)`.
    pub fn decide(&self, r: &Request) -> Decision {
        self.eval(r).0
    }

    /// `decide` for use: logs the decision and consumes the `Once` grant it used. `now` is
    /// the time in seconds, given by the app.
    pub fn check(&mut self, r: &Request, now: u64) -> Decision {
        self.now = self.now.max(now);
        let (d, used) = self.eval(r);
        if let Some(key) = used {
            self.once.remove(&key);
        }
        self.record(r, d.outcome());
        d
    }

    /// [`decide`](Self::decide) with levels the app keeps elsewhere laid over the grants for this
    /// one call: the script access level of the secrets (kept in the vault), the level the user
    /// chose for the agent. Each is a [`GrantRecord`] (its scope does not matter: it holds for
    /// the call only). The policy and the catalogue still apply: a level for a right the policy
    /// locks or the kind cannot have is ignored, as a stored grant would be.
    pub fn decide_with(&self, r: &Request, standing: &[GrantRecord]) -> Decision {
        let mut probe = self.clone();
        probe.overlay(standing);
        probe.decide(r)
    }

    /// [`check`](Self::check) with the overlay of [`decide_with`](Self::decide_with): the
    /// decision is logged, and the grants of the engine are as they were afterwards.
    pub fn check_with(&mut self, r: &Request, now: u64, standing: &[GrantRecord]) -> Decision {
        let saved = self.overlay(standing);
        let d = self.check(r, now);
        for (key, old) in saved.into_iter().rev() {
            match old {
                Some(grant) => self.session.insert(key, grant),
                None => self.session.remove(&key),
            };
        }
        d
    }

    /// Puts `standing` into the session grants; the keys with what they held before.
    fn overlay(&mut self, standing: &[GrantRecord]) -> Vec<(GrantKey, Option<Grant>)> {
        standing
            .iter()
            .map(|record| {
                let old = self.session.insert(record.key.clone(), record.grant);
                (record.key.clone(), old)
            })
            .collect()
    }

    fn eval(&self, r: &Request) -> (Decision, Option<GrantKey>) {
        let deny = |reason| (Decision::Deny(reason), None);
        let Some(entry) = self.catalog.get(&r.right) else {
            return deny(Reason::UnknownRight);
        };
        let pol = &self.policy;
        if pol.deny.iter().any(|p| p.matches(&r.right)) {
            return deny(Reason::PolicyDeny);
        }
        let res = r.resource.as_deref();
        for (p, list) in &pol.never {
            if p.matches(&r.right)
                && res.is_some_and(|x| list.iter().any(|e| forbidden_matches(e, x)))
            {
                return deny(Reason::ResourceForbidden);
            }
        }
        for (p, list) in &pol.only {
            if p.matches(&r.right)
                && !res.is_some_and(|x| list.iter().any(|e| resource_matches(e, x)))
            {
                return deny(Reason::ResourceNotAllowed);
            }
        }

        let kind = r.subject.kind();
        let usable = entry.grantable_to(kind) && !self.is_locked(&r.right);
        let keys = lookup_keys(&r.subject, &r.right, res);
        let standing = if usable { self.standing(&keys) } else { None };
        let base = standing.map_or_else(|| entry.default_level(&r.subject), |g| g.level);
        let ceil = self.ceiling(&r.right);
        let level = ceil.map_or(base, |c| base.max(c));

        match level {
            Level::Allow => (Decision::Allow, None),
            Level::Deny => deny(if ceil == Some(Level::Deny) {
                Reason::Ceiling
            } else if standing.is_some_and(|g| g.level == Level::Deny) {
                Reason::Denied
            } else {
                Reason::Default
            }),
            Level::Ask | Level::AskEach => {
                if usable {
                    // A one-use answer belongs to the resource that was asked, never to "any resource".
                    if let Some(key) = keys
                        .iter()
                        .find(|k| k.resource.as_deref() == res && self.once.contains(*k))
                    {
                        return (Decision::Allow, Some(key.clone()));
                    }
                    // A session answer holds against a ceiling of `Ask`, not against `AskEach`.
                    if level == Level::Ask
                        && standing
                            .is_some_and(|g| g.level == Level::Allow && g.scope == Scope::Session)
                    {
                        return (Decision::Allow, None);
                    }
                }
                if !kind.can_ask() {
                    return deny(Reason::NotAskable(level));
                }
                let capped = ceil.is_some_and(|c| c >= Level::Ask);
                let scopes = match (level, capped) {
                    (Level::AskEach, _) => vec![Scope::Once],
                    (_, true) => vec![Scope::Once, Scope::Session],
                    _ => vec![Scope::Once, Scope::Session, Scope::Always],
                };
                let prompt = Prompt {
                    subject: r.subject.clone(),
                    right: r.right.clone(),
                    resource: r.resource.clone(),
                    why: r.why.clone(),
                    level,
                    scopes,
                    powerful: entry.powerful,
                };
                (Decision::Ask(prompt), None)
            }
        }
    }

    /// The most specific ceiling that covers the right (the stricter of equal ones).
    fn ceiling(&self, right: &Right) -> Option<Level> {
        self.policy
            .ceiling
            .iter()
            .filter(|(p, _)| p.matches(right))
            .max_by_key(|(p, l)| (p.specificity(), *l))
            .map(|(_, l)| *l)
    }

    /// The first standing grant (session before always) along the keys, most specific first.
    fn standing(&self, keys: &[GrantKey]) -> Option<Grant> {
        keys.iter().find_map(|k| {
            [&self.session, &self.always]
                .into_iter()
                .filter_map(|m| m.get(k))
                .find(|g| g.until.is_none_or(|t| t > self.now))
                .copied()
        })
    }

    // ---- grants ----

    /// Stores the user's answer or setting for a subject and right (any resource).
    pub fn grant(
        &mut self,
        subject: &Subject,
        right: &Right,
        level: Level,
        scope: Scope,
    ) -> Result<(), GrantError> {
        self.grant_with(
            subject.clone().into(),
            right,
            None,
            Grant {
                level,
                scope,
                until: None,
            },
        )
    }

    /// The general form: a subject or a whole kind, one resource or any, with an end.
    pub fn grant_with(
        &mut self,
        who: Who,
        right: &Right,
        resource: Option<String>,
        grant: Grant,
    ) -> Result<(), GrantError> {
        let entry = self.catalog.get(right).ok_or(GrantError::UnknownRight)?;
        let kind = match &who {
            Who::Subject(s) => s.kind(),
            Who::Kind(k) => *k,
        };
        if !entry.grantable_to(kind) {
            return Err(GrantError::NotGrantable);
        }
        if self.is_locked(right) {
            return Err(GrantError::Locked);
        }
        if grant.scope == Scope::Once && grant.level != Level::Allow {
            return Err(GrantError::BadScope);
        }
        let key = GrantKey {
            who,
            right: right.clone(),
            resource,
        };
        let line = Outcome::Granted(grant.level, grant.scope);
        match grant.scope {
            Scope::Once => {
                self.once.insert(key.clone());
            }
            Scope::Session => {
                self.session.insert(key.clone(), grant);
            }
            Scope::Always => {
                self.always.insert(key.clone(), grant);
            }
        }
        self.record_key(&key, line);
        Ok(())
    }

    /// Removes every grant (all scopes) for exactly this who, right and resource.
    pub fn revoke(&mut self, who: &Who, right: &Right, resource: Option<&str>) {
        let key = GrantKey {
            who: who.clone(),
            right: right.clone(),
            resource: resource.map(str::to_owned),
        };
        let had = self.always.remove(&key).is_some()
            | self.session.remove(&key).is_some()
            | self.once.remove(&key);
        if had {
            self.record_key(&key, Outcome::Revoked);
        }
    }

    /// Removes all grants of a subject (a plugin was uninstalled).
    pub fn forget_subject(&mut self, subject: &Subject) {
        let who = Who::Subject(subject.clone());
        self.always.retain(|k, _| k.who != who);
        self.session.retain(|k, _| k.who != who);
        self.once.retain(|k| k.who != who);
    }

    /// Ends the session: `Session` and `Once` grants go.
    pub fn end_session(&mut self) {
        self.session.clear();
        self.once.clear();
    }

    /// Tells the time and drops grants that ended.
    pub fn tick(&mut self, now: u64) {
        self.now = self.now.max(now);
        let t = self.now;
        for m in [&mut self.always, &mut self.session] {
            m.retain(|_, g| g.until.is_none_or(|u| u > t));
        }
    }

    /// Every standing grant, for a page that lists them: the session ones first, then the
    /// stored ones, each in key order. A `Once` grant is not standing.
    pub fn standing_grants(&self) -> Vec<GrantRecord> {
        [&self.session, &self.always]
            .into_iter()
            .flat_map(|m| m.iter())
            .map(|(k, g)| GrantRecord {
                key: k.clone(),
                grant: *g,
            })
            .collect()
    }

    /// The grants to store (`Scope::Always`), in key order.
    pub fn persistent_grants(&self) -> Vec<GrantRecord> {
        self.always
            .iter()
            .map(|(k, g)| GrantRecord {
                key: k.clone(),
                grant: *g,
            })
            .collect()
    }

    /// Loads stored grants. A file is not trusted: records for unknown or locked rights, for
    /// kinds that cannot have them, or with another scope are skipped. Returns how many were.
    pub fn restore_grants(&mut self, records: Vec<GrantRecord>) -> usize {
        let mut skipped = 0;
        for GrantRecord { key, grant } in records {
            let ok = grant.scope == Scope::Always
                && self
                    .grant_with(key.who, &key.right, key.resource, grant)
                    .is_ok();
            if !ok {
                skipped += 1;
            }
        }
        skipped
    }

    // ---- audit ----

    /// The audit log, oldest first. At most the limit; when it is full the oldest tenth goes
    /// (counted in [`Engine::dropped`]).
    pub fn log(&self) -> &[Audit] {
        &self.log
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Sets the log limit (at least 10) and trims.
    pub fn set_log_limit(&mut self, limit: usize) {
        self.log_limit = limit.max(MIN_LOG_LIMIT);
        self.trim(0);
    }

    fn record(&mut self, r: &Request, outcome: Outcome) {
        let resource = self
            .entry_logs_resource(&r.right)
            .then(|| clip(r.resource.as_deref()))
            .flatten();
        self.push(Audit {
            time: self.now,
            subject: r.subject.clone(),
            right: r.right.clone(),
            resource,
            outcome,
        });
    }

    fn record_key(&mut self, key: &GrantKey, outcome: Outcome) {
        // A kind-wide grant is logged as the User who made it: the subject slot is "who".
        let subject = match &key.who {
            Who::Subject(s) => s.clone(),
            Who::Kind(_) => Subject::User,
        };
        let resource = self
            .entry_logs_resource(&key.right)
            .then(|| clip(key.resource.as_deref()))
            .flatten();
        self.push(Audit {
            time: self.now,
            subject,
            right: key.right.clone(),
            resource,
            outcome,
        });
    }

    fn entry_logs_resource(&self, right: &Right) -> bool {
        self.catalog
            .get(right)
            .is_some_and(|e: &Entry| e.logs_resource)
    }

    fn push(&mut self, a: Audit) {
        self.trim(1);
        self.log.push(a);
    }

    /// Makes room for `extra` lines.
    fn trim(&mut self, extra: usize) {
        if self.log.len() + extra > self.log_limit {
            let drop = (self.log.len() + extra - self.log_limit)
                .max(self.log_limit / 10)
                .min(self.log.len());
            self.log.drain(..drop);
            self.dropped += drop as u64;
        }
    }
}

/// Grant keys for a request, most specific first: the subject on the resource, the subject,
/// its kind on the resource, its kind.
fn lookup_keys(subject: &Subject, right: &Right, resource: Option<&str>) -> Vec<GrantKey> {
    let mut keys = Vec::with_capacity(4);
    for who in [Who::Subject(subject.clone()), Who::Kind(subject.kind())] {
        if let Some(res) = resource {
            keys.push(GrantKey {
                who: who.clone(),
                right: right.clone(),
                resource: Some(res.to_owned()),
            });
        }
        keys.push(GrantKey {
            who,
            right: right.clone(),
            resource: None,
        });
    }
    keys
}

/// A resource for the log: control characters out, at most 200 characters.
fn clip(resource: Option<&str>) -> Option<String> {
    resource.map(|s| {
        s.chars()
            .filter(|c| !c.is_control())
            .take(MAX_RESOURCE_LOGGED)
            .collect()
    })
}
