// SPDX-License-Identifier: GPL-3.0-or-later
//! The application side of the rights engine (`patina-rights`): the one place that decides what
//! the user, a plugin, the AI, a script or a remote party may do. The system policy
//! (`policy.rs`) feeds it its rules; the user's answers are grants.
//!
//! Callers ask with [`allowed`] (the user does something: logged) or [`would_allow`] (the
//! window only wants to know, for example to grey a control out: not logged). Everything that
//! needs an answer from the user goes through [`decide`] and the prompt (`rights_prompt.rs`).
//!
//! The engine is one per process (per thread in tests, so that tests do not disturb each other).

use patina_rights::{Decision, Engine, Request, Right as NewRight, Subject};

use crate::policy;

/// An engine with the rules of the system policy in effect.
fn fresh() -> Engine {
    let mut engine = Engine::new();
    engine.load_policy(policy::current().rights().clone());
    engine
}

/// Seconds since the epoch, as the engine's log and grants count them.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Runs `f` with the engine. Tests: the engine of this thread, which follows the policy the
/// test set (`policy::set_policy_for_test`).
#[cfg(not(test))]
pub fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> R {
    use std::sync::{Mutex, OnceLock};
    static ENGINE: OnceLock<Mutex<Engine>> = OnceLock::new();
    let mut guard = ENGINE
        .get_or_init(|| Mutex::new(fresh()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut guard)
}

#[cfg(test)]
pub fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> R {
    thread_local! {
        static ENGINE: std::cell::RefCell<Option<Engine>> = const { std::cell::RefCell::new(None) };
    }
    ENGINE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let engine = slot.get_or_insert_with(fresh);
        if engine.policy() != policy::current().rights() {
            engine.load_policy(policy::current().rights().clone());
        }
        f(engine)
    })
}

/// The request of the user for `right` on `resource`.
pub fn user_request(right: &str, resource: Option<&str>) -> Request {
    Request {
        subject: Subject::User,
        right: NewRight(right.to_owned()),
        resource: resource.map(str::to_owned),
        why: None,
    }
}

/// The user does something that needs `right` (on `resource`): true if it may happen. Logged.
/// An answer of `Ask` counts as allowed for the user (the user is the one at the keyboard);
/// only the policy and grants of Deny refuse.
pub fn allowed(right: &str, resource: Option<&str>) -> bool {
    with(|engine| {
        matches!(
            engine.check(&user_request(right, resource), now()),
            Decision::Allow | Decision::Ask(_)
        )
    })
}

/// [`allowed`] without the log and without using up an answer (for what a window shows).
pub fn would_allow(right: &str, resource: Option<&str>) -> bool {
    with(|engine| {
        matches!(
            engine.decide(&user_request(right, resource)),
            Decision::Allow | Decision::Ask(_)
        )
    })
}

/// Whether `right` is open for some resource (not denied, no list that allows nothing): for
/// switches that have no resource. Not logged.
pub fn may_ever(right: &str) -> bool {
    policy::current().may_ever(right)
}

/// The decision for any subject, logged. The caller shows the prompt on `Ask`
/// (`rights_prompt`).
pub fn decide(request: &Request) -> Decision {
    with(|engine| engine.check(request, now()))
}

// ---- the AI ----

/// The assistant may be used at all (`ai.chat` is open for some provider).
pub fn ai_allowed() -> bool {
    may_ever("ai.chat")
}

/// Requests may go to a provider at `host` and `port` (`ai.chat` on `host:port`).
pub fn ai_provider_allowed(host: &str, port: u16) -> bool {
    would_allow("ai.chat", Some(&format!("{host}:{port}")))
}

/// The agent mode may be used: the assistant is allowed and so is the agent's base level.
pub fn ai_agent_allowed() -> bool {
    ai_allowed() && ai_level_open(crate::ai::rights::Rights::Read)
}

/// Whether the policy leaves the agent's level open (grants do not matter here: the user's
/// choice of a level is what grants it). The levels that run commands without the dialog
/// (allow list, autonomous) also need `rules.auto`.
fn ai_level_open(level: crate::ai::rights::Rights) -> bool {
    use crate::ai::rights::Rights;
    let right = format!("ai.agent.{}", level.id());
    policy::current().may_ever(&right)
        && (!matches!(level, Rights::AllowList | Rights::Autonomous) || may_ever("rules.auto"))
}

/// The agent's levels that may not be chosen: those the policy closes.
pub fn agent_forbidden() -> Vec<crate::ai::rights::Rights> {
    crate::ai::rights::Rights::ALL
        .into_iter()
        .filter(|level| !ai_level_open(*level))
        .collect()
}
