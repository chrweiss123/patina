// SPDX-License-Identifier: GPL-3.0-or-later
//! The application side of the rights engine (`patina-rights`): the one place that decides what
//! the user, a plugin, the AI, a script or a remote party may do. The system policy
//! (`policy.rs`) feeds it its rules; the user's answers are grants, kept in `rights.toml`
//! (`rights_store.rs`) when they are "Always".
//!
//! Callers ask with [`allowed`] (the user does something: logged) or [`would_allow`] (the
//! window only wants to know, for example to grey a control out: not logged). Everything else
//! (a plugin, the AI, a script, a remote party) goes through [`request`]. When the answer needs
//! the user, the question is queued here ([`Asked`]) and the window shows it as a card
//! (`rights_card.rs`); [`answer`] turns what the user chose into a grant of the engine.
//!
//! The rules the service keeps, whatever a caller does:
//! - a question is never answered by itself: only [`answer`] (a click or a key on the card)
//!   makes a grant, and only with a scope the engine offered for this question;
//! - a right the policy locks is never asked: it is refused, and a grant for it is refused too;
//! - one card per question: the same subject asking again for the same right and resource waits
//!   on the card that is there; a subject that asks too often is refused instead of queued;
//! - the questions of a subject end when the subject goes away ([`subject_gone`]);
//! - the audit log holds names, never values (see `patina-rights`).
//!
//! The service is one per process (per thread in tests, so that tests do not disturb each
//! other; a test sets its own `rights.toml` with [`set_store_for_test`]).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use patina_rights::{
    Audit, Decision, Engine, Grant, GrantError, GrantRecord, Level, Prompt, Reason, Request,
    Right as NewRight, Scope, Subject, Who,
};

use crate::i18n::tr;
use crate::{policy, rights_store};

#[allow(
    dead_code,
    reason = "the question flow: asked by the plugin host, walked by the tests"
)]
/// The most questions waiting at once.
pub const MAX_QUEUE: usize = 32;
#[allow(
    dead_code,
    reason = "the question flow: asked by the plugin host, walked by the tests"
)]
/// The most questions of one subject waiting at once; more are refused.
pub const MAX_PER_SUBJECT: usize = 4;

/// A question that waits for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub id: u64,
    pub prompt: Prompt,
}

// The question flow (`Verdict`, `request`, the queue) is the interface of the plugin host and
// of the modules (see `rights_gate`). The card, the answers and the tests walk it; the first
// caller outside comes with the host.
#[allow(
    dead_code,
    reason = "the question flow: asked by the plugin host, walked by the tests"
)]
/// What a request comes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny(Reason),
    /// The user has to answer; the question has this id.
    Asked(u64),
}

/// How long a question must have been in front before an answer that allows something counts: a
/// key or a click already on its way when the card came up cannot approve. A refusal always
/// counts.
pub const ARM_DELAY: Duration = Duration::from_millis(600);

/// Why an answer did not become a grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnswerError {
    /// The question is gone (its subject went away, or it was answered).
    Gone,
    /// The card came up a moment ago: nothing is allowed yet. The question stays.
    NotArmed,
    /// The engine refused the grant (a scope it did not offer, a locked right).
    Refused(GrantError),
}

/// What the user chose on the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// No. For a right that asks once and remembers, the refusal holds for the session; for one
    /// that asks every time, only this use is refused.
    Deny,
    /// Yes, for this scope.
    Allow(Scope),
}

/// Engine, questions and the file of the stored answers.
struct Service {
    engine: Engine,
    queue: VecDeque<Asked>,
    #[allow(
        dead_code,
        reason = "the question flow: asked by the plugin host, walked by the tests"
    )]
    next_id: u64,
    store: Option<PathBuf>,
    notices: Vec<String>,
    /// The question in front and since when (see [`ARM_DELAY`]).
    shown: Option<(u64, Instant)>,
    arm_delay: Duration,
}

impl Service {
    /// The rules of the system policy in effect and the answers stored at `store`.
    fn new(store: Option<PathBuf>) -> Self {
        let mut engine = Engine::new();
        engine.load_policy(policy::current().rights().clone());
        let mut notices = Vec::new();
        if let Some(path) = &store {
            let read = rights_store::load(path, engine.catalog());
            if read.unusable {
                notices.push(tr("rights.toml could not be read; it was kept as rights.toml.broken. Patina uses the default answers.").to_owned());
            }
            notices.extend(read.dropped.notice());
            let refused = engine.restore_grants(read.records);
            if refused > 0 {
                notices.push(crate::i18n::fill(
                    tr("{count} saved answers were not taken over: the system policy or the kind of the asker does not allow them."),
                    &[("count", &refused.to_string())],
                ));
            }
        }
        Self {
            engine,
            queue: VecDeque::new(),
            next_id: 1,
            store,
            notices,
            shown: None,
            arm_delay: if cfg!(test) {
                Duration::ZERO
            } else {
                ARM_DELAY
            },
        }
    }

    /// The question in front, the number of the others and whether an answer that allows counts.
    fn front(&mut self) -> Option<(Asked, usize, bool)> {
        let asked = self.queue.front()?.clone();
        let since = match self.shown {
            Some((id, since)) if id == asked.id => since,
            _ => {
                let since = Instant::now();
                self.shown = Some((asked.id, since));
                since
            }
        };
        let armed = since.elapsed() >= self.arm_delay;
        let more = self.queue.len() - 1;
        Some((asked, more, armed))
    }

    /// The decision for `r`, logged; a question that has to go to the user is queued.
    #[allow(
        dead_code,
        reason = "the question flow: asked by the plugin host, walked by the tests"
    )]
    fn request(&mut self, r: &Request, now: u64) -> Verdict {
        match self.engine.check(r, now) {
            Decision::Allow => Verdict::Allow,
            Decision::Deny(why) => Verdict::Deny(why),
            // A locked right cannot be answered by the user: asking would be a lie.
            Decision::Ask(_) if self.engine.is_locked(&r.right) => Verdict::Deny(Reason::Default),
            Decision::Ask(prompt) => self.enqueue(prompt),
        }
    }

    #[allow(
        dead_code,
        reason = "the question flow: asked by the plugin host, walked by the tests"
    )]
    fn enqueue(&mut self, prompt: Prompt) -> Verdict {
        let same = |a: &Prompt| {
            a.subject == prompt.subject && a.right == prompt.right && a.resource == prompt.resource
        };
        if let Some(there) = self.queue.iter().find(|asked| same(&asked.prompt)) {
            return Verdict::Asked(there.id);
        }
        let of_subject = self
            .queue
            .iter()
            .filter(|asked| asked.prompt.subject == prompt.subject)
            .count();
        if self.queue.len() >= MAX_QUEUE || of_subject >= MAX_PER_SUBJECT {
            return Verdict::Deny(Reason::Default);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.queue.push_back(Asked { id, prompt });
        Verdict::Asked(id)
    }

    /// Turns the user's answer to question `id` into a grant. The question is gone afterwards,
    /// also when the grant is refused; it stays when the card is not armed yet.
    fn answer(&mut self, id: u64, answer: Answer) -> Result<(), AnswerError> {
        let at = self
            .queue
            .iter()
            .position(|asked| asked.id == id)
            .ok_or(AnswerError::Gone)?;
        if matches!(answer, Answer::Allow(_)) {
            let armed = self.arm_delay.is_zero()
                || matches!(self.shown, Some((shown, since))
                    if shown == id && since.elapsed() >= self.arm_delay);
            if !armed {
                return Err(AnswerError::NotArmed);
            }
        }
        let Some(asked) = self.queue.remove(at) else {
            return Err(AnswerError::Gone);
        };
        let prompt = asked.prompt;
        let (level, scope) = match answer {
            Answer::Allow(scope) if prompt.scopes.contains(&scope) => (Level::Allow, scope),
            Answer::Allow(_) => return Err(AnswerError::Refused(GrantError::BadScope)),
            // "Ask each time": nothing lasts, so nothing is remembered.
            Answer::Deny if prompt.level == Level::AskEach => return Ok(()),
            Answer::Deny => (Level::Deny, Scope::Session),
        };
        self.engine
            .grant_with(
                Who::Subject(prompt.subject),
                &prompt.right,
                prompt.resource,
                Grant {
                    level,
                    scope,
                    until: None,
                },
            )
            .map_err(AnswerError::Refused)?;
        if scope == Scope::Always {
            self.save();
        }
        Ok(())
    }

    /// The stored answers to `rights.toml`.
    fn save(&mut self) {
        let Some(path) = &self.store else {
            return;
        };
        if let Err(error) = rights_store::save(path, &self.engine.persistent_grants()) {
            log::warn!("rights.toml was not saved: {error}");
            let text = tr("The answers could not be saved to rights.toml.").to_owned();
            if !self.notices.contains(&text) {
                self.notices.push(text);
            }
        }
    }
}

/// Seconds since the epoch, as the engine's log and grants count them.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Runs `f` with the service. Tests: the service of this thread, which follows the policy the
/// test set (`policy::set_policy_for_test`) and has no `rights.toml` unless the test sets one.
#[cfg(not(test))]
fn with_service<R>(f: impl FnOnce(&mut Service) -> R) -> R {
    use std::sync::{Mutex, OnceLock};
    static SERVICE: OnceLock<Mutex<Service>> = OnceLock::new();
    let mut guard = SERVICE
        .get_or_init(|| Mutex::new(Service::new(rights_store::path())))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut guard)
}

#[cfg(test)]
thread_local! {
    static SERVICE: std::cell::RefCell<Option<Service>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn with_service<R>(f: impl FnOnce(&mut Service) -> R) -> R {
    SERVICE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let service = slot.get_or_insert_with(|| Service::new(None));
        if service.engine.policy() != policy::current().rights() {
            service
                .engine
                .load_policy(policy::current().rights().clone());
        }
        f(service)
    })
}

/// Starts the service at program start (reads `rights.toml`), so that its notices are known.
pub fn init() {
    with_service(|_| ());
}

/// Tests: how long a question must be in front before an answer that allows counts.
#[cfg(test)]
pub fn set_arm_delay_for_test(delay: Duration) {
    with_service(|service| service.arm_delay = delay);
}

/// Tests: a new service as after a restart, with the answers stored in `store`.
#[cfg(test)]
pub fn set_store_for_test(store: Option<PathBuf>) {
    SERVICE.with(|cell| *cell.borrow_mut() = Some(Service::new(store)));
}

/// What the user should be told about the stored answers (at start).
pub fn notices() -> Vec<String> {
    with_service(|service| service.notices.clone())
}

/// Runs `f` with the engine.
pub fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> R {
    with_service(|service| f(&mut service.engine))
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

/// Whether a relay role or a device level (`admin`, `own`, `guest` …) has `right` under the
/// policy in effect. Not logged: it is a question of what a window shows or a grant may hold.
pub fn role_allows(role: &str, right: &str) -> bool {
    policy::current().role_allows(role, right)
}

/// Whether `right` is open for some resource (not denied, no list that allows nothing): for
/// switches that have no resource. Not logged.
pub fn may_ever(right: &str) -> bool {
    policy::current().may_ever(right)
}

/// Asks for any subject, logged. `Asked` means a card waits for the user; the caller tries
/// again after [`answer`], and treats `Asked` like a refusal until then.
#[allow(
    dead_code,
    reason = "the question flow: asked by the plugin host, walked by the tests"
)]
pub fn request(request: &Request) -> Verdict {
    with_service(|service| service.request(request, now()))
}

/// The question the card shows now (the oldest one), how many more wait, and whether an answer
/// that allows counts yet (see [`ARM_DELAY`]).
pub fn front() -> Option<(Asked, usize, bool)> {
    with_service(Service::front)
}

/// The window was focused: the click that did it must not approve, so the arming starts again.
pub fn window_focused() {
    with_service(|service| {
        if let Some((_, since)) = &mut service.shown {
            *since = Instant::now();
        }
    });
}

/// Whether any question waits.
pub fn asking() -> bool {
    with_service(|service| !service.queue.is_empty())
}

/// The user's answer to question `id`.
pub fn answer(id: u64, answer: Answer) -> Result<(), AnswerError> {
    with_service(|service| service.answer(id, answer))
}

/// A subject goes away (a plugin is removed or switched off, a script ended): its questions end
/// and its grants go.
pub fn subject_gone(subject: &Subject) {
    with_service(|service| {
        service
            .queue
            .retain(|asked| asked.prompt.subject != *subject);
        service.engine.forget_subject(subject);
        service.save();
    });
}

/// After a complete listing of the installed plugins: the stored grants of a plugin that is no
/// longer installed (its folder was deleted outside Patina) go, so a new plugin with the same id
/// does not inherit them.
pub fn forget_plugins_not_installed(installed: &std::collections::BTreeSet<String>) {
    use patina_rights::{Subject, Who};
    with_service(|service| {
        let gone: Vec<Subject> = service
            .engine
            .persistent_grants()
            .into_iter()
            .filter_map(|record| match record.key.who {
                Who::Subject(subject @ (Subject::Plugin(_) | Subject::Lua(_))) => {
                    let id = match &subject {
                        Subject::Plugin(id) | Subject::Lua(id) => id.0.as_str(),
                        _ => return None,
                    };
                    (!installed.contains(id)).then_some(subject)
                }
                _ => None,
            })
            .collect();
        for subject in &gone {
            service.engine.forget_subject(subject);
        }
        if !gone.is_empty() {
            service.save();
        }
    });
}

/// Ends the questions of a subject without touching its grants (a window closed).
#[allow(
    dead_code,
    reason = "the question flow: asked by the plugin host, walked by the tests"
)]
pub fn cancel_questions_of(subject: &Subject) {
    with_service(|service| {
        service
            .queue
            .retain(|asked| asked.prompt.subject != *subject)
    });
}

/// The start or the end of the session: `Session` and `Once` answers go, questions end.
#[allow(
    dead_code,
    reason = "the question flow: asked by the plugin host, walked by the tests"
)]
pub fn end_session() {
    with_service(|service| {
        service.engine.end_session();
        service.queue.clear();
    });
}

/// Tells the time (grants with an end drop out).
#[allow(
    dead_code,
    reason = "the question flow: asked by the plugin host, walked by the tests"
)]
pub fn tick() {
    with_service(|service| service.engine.tick(now()));
}

// ---- the Rights page ----

/// Every standing grant (session and stored), for the page.
pub fn grants() -> Vec<GrantRecord> {
    with(|engine| engine.standing_grants())
}

/// Takes a grant back (the page's "Revoke"). Stored ones are written to the file.
pub fn revoke(who: &Who, right: &NewRight, resource: Option<&str>) {
    with_service(|service| {
        service.engine.revoke(who, right, resource);
        service.save();
    });
}

/// The audit log, oldest first.
pub fn audit() -> Vec<Audit> {
    with(|engine| engine.log().to_vec())
}

/// Whether the policy locks the right: the page shows "set by policy" and offers no grant.
pub fn locked(right: &str) -> bool {
    with(|engine| engine.is_locked(&NewRight(right.to_owned())))
}

/// Why a request was refused, for the person who asks (a plugin's error text, a log line).
pub fn reason_text(reason: Reason) -> String {
    match reason {
        Reason::UnknownRight => tr("This right does not exist."),
        Reason::PolicyDeny => tr("The system policy does not allow this."),
        Reason::ResourceNotAllowed => tr("The system policy allows this only for other targets."),
        Reason::ResourceForbidden => tr("The system policy does not allow this target."),
        Reason::Ceiling => tr("The system policy does not allow this."),
        Reason::Denied => tr("You refused this."),
        Reason::Default => tr("Nothing allows this."),
        Reason::NotAskable(_) => tr("This needs your approval, which it cannot ask for."),
    }
    .to_owned()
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
    ai_allowed() && ai_level_open(crate::modules::ai::rights::Rights::Read)
}

/// Whether the policy leaves the agent's level open (grants do not matter here: the user's
/// choice of a level is what grants it). The levels that run commands without the dialog
/// (allow list, autonomous) also need `rules.auto`.
fn ai_level_open(level: crate::modules::ai::rights::Rights) -> bool {
    use crate::modules::ai::rights::Rights;
    let right = format!("ai.agent.{}", level.id());
    policy::current().may_ever(&right)
        && (!matches!(level, Rights::AllowList | Rights::Autonomous) || may_ever("rules.auto"))
}

/// The subject of the built-in agent in the engine.
pub fn agent_subject() -> Subject {
    Subject::Ai {
        agent: "agent".to_owned(),
    }
}

/// What the engine says of a command of the agent that is to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentRun {
    /// It may run without the dialog.
    Alone,
    /// It runs only after the user approved it in the dialog.
    Dialog,
    /// It may not run.
    Refused,
}

/// What a command of the agent is, for the rights (see `ai::classify`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCmd {
    /// It only reads.
    Reads,
    /// It may change something; `on_allow_list`: it is word for word on the list of automatic
    /// runs.
    Other { on_allow_list: bool },
}

/// The right a command of the agent needs at `level`, and the grants the user's choice of the
/// level means for this one decision: a command that only reads is free from "Run after
/// approval" up (`ai.agent.read`, which the policy can lower to asking); "Allow list" frees a
/// listed command, "Autonomous" every one (until the user ends it); every other command asks
/// (the default of the catalogue). `None`: this level runs no commands.
fn agent_standing(
    level: crate::modules::ai::rights::Rights,
    cmd: AgentCmd,
) -> Option<(&'static str, Vec<GrantRecord>)> {
    use crate::modules::ai::rights::Rights;
    // `Always` (not `Session`): a session answer holds against a ceiling of `ask`, the user's
    // standing choice of a level must not.
    let standing = |right: &str| GrantRecord {
        key: patina_rights::GrantKey {
            who: Who::Kind(patina_rights::SubjectKind::Ai),
            right: NewRight(right.to_owned()),
            resource: None,
        },
        grant: Grant {
            level: Level::Allow,
            scope: Scope::Always,
            until: None,
        },
    };
    match (level, cmd) {
        (Rights::Read | Rights::Suggest, _) => None,
        (_, AgentCmd::Reads) => Some(("ai.agent.read", Vec::new())),
        (Rights::Confirm, _) => Some(("ai.agent.confirm", Vec::new())),
        (
            Rights::AllowList,
            AgentCmd::Other {
                on_allow_list: true,
            },
        ) => Some(("ai.agent.allowlist", vec![standing("ai.agent.allowlist")])),
        (Rights::AllowList, _) => Some(("ai.agent.confirm", Vec::new())),
        (Rights::Autonomous, _) => {
            Some(("ai.agent.autonomous", vec![standing("ai.agent.autonomous")]))
        }
    }
}

fn agent_request(right: &str) -> Request {
    Request {
        subject: agent_subject(),
        right: NewRight(right.to_owned()),
        resource: None,
        why: None,
    }
}

/// How a command of the agent runs at `level` now. Not logged (the window asks while it draws
/// and while it goes on by itself); [`agent_run_checked`] is the one that is.
pub fn agent_run(level: crate::modules::ai::rights::Rights, cmd: AgentCmd) -> AgentRun {
    let Some((right, standing)) = agent_standing(level, cmd) else {
        return AgentRun::Refused;
    };
    match with(|engine| engine.decide_with(&agent_request(right), &standing)) {
        Decision::Allow => AgentRun::Alone,
        Decision::Ask(_) => AgentRun::Dialog,
        Decision::Deny(_) => AgentRun::Refused,
    }
}

/// The command is about to be written: whether the engine lets it run, logged.
/// `approved`: the user approved it in the dialog (an answer of one use, which the engine
/// consumes); without it only a command that may run alone passes.
pub fn agent_run_checked(
    level: crate::modules::ai::rights::Rights,
    cmd: AgentCmd,
    approved: bool,
) -> bool {
    let Some((right, standing)) = agent_standing(level, cmd) else {
        return false;
    };
    with_service(|service| {
        let request = agent_request(right);
        match service.engine.check_with(&request, now(), &standing) {
            Decision::Allow => true,
            Decision::Ask(_) if approved => {
                let once = Grant {
                    level: Level::Allow,
                    scope: Scope::Once,
                    until: None,
                };
                service
                    .engine
                    .grant_with(Who::Subject(agent_subject()), &request.right, None, once)
                    .is_ok()
                    && service.engine.check(&request, now()) == Decision::Allow
            }
            _ => false,
        }
    })
}

/// Forgets every grant the engine holds for the agent (an approval of one use that was not
/// used, a grant for this session): the panic button.
pub fn agent_forget() {
    with_service(|service| service.engine.forget_subject(&agent_subject()));
}

/// What the engine says about a script's request for one secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretRun {
    /// The values may go out at once.
    Free,
    /// Only the user's approval on the secret-access card lets them go.
    Card,
    /// Not at all (the policy, or the level of the secret).
    Refused,
}

/// The subject of a script that asks for secrets, by the file name of its program `exe` (the
/// script that ran `patina secret get`, else the process itself).
pub fn script_subject(exe: Option<&str>) -> Subject {
    let exe = exe.and_then(|path| path.rsplit('/').next()).unwrap_or("");
    let name: String = exe.chars().filter(|c| !c.is_control()).take(64).collect();
    Subject::Script {
        name: if name.is_empty() {
            "unknown".to_owned()
        } else {
            name
        },
    }
}

/// How the script may read the secret `name`, whose own level (already the stricter of the
/// global level for scripts and the entry's) is `level`: the level is the user's standing choice
/// (a grant of the kind on that secret), the policy and the catalogue still apply, and the
/// stricter of both counts: an engine that allows never loosens a level that asks. `approved`:
/// the user approved this one read on the card (a grant of one use that the engine consumes).
/// `logged`: the decision goes into the audit log (once per read, not per check).
pub fn secret_run(
    subject: &Subject,
    name: &str,
    level: crate::modules::secrets::vault::Approval,
    approved: bool,
    logged: bool,
) -> SecretRun {
    use crate::modules::secrets::vault::Approval;
    if level == Approval::Blocked {
        return SecretRun::Refused;
    }
    let request = Request {
        subject: subject.clone(),
        right: NewRight("secrets.read".to_owned()),
        resource: Some(name.to_owned()),
        why: None,
    };
    let standing: Vec<GrantRecord> = match level {
        Approval::Free => vec![GrantRecord {
            key: patina_rights::GrantKey {
                who: Who::Kind(patina_rights::SubjectKind::Script),
                right: request.right.clone(),
                resource: Some(name.to_owned()),
            },
            grant: Grant {
                level: Level::Allow,
                scope: Scope::Always,
                until: None,
            },
        }],
        _ => Vec::new(),
    };
    let decision = if logged {
        with_service(|service| {
            let asks = matches!(
                service.engine.decide_with(&request, &standing),
                Decision::Deny(patina_rights::Reason::NotAskable(_)) | Decision::Ask(_)
            );
            // Only a question the engine leaves to the user is answered: a policy that
            // refuses leaves no grant behind.
            if approved && level != Approval::Free && asks {
                let once = Grant {
                    level: Level::Allow,
                    scope: Scope::Once,
                    until: None,
                };
                let _ = service.engine.grant_with(
                    Who::Subject(subject.clone()),
                    &request.right,
                    Some(name.to_owned()),
                    once,
                );
            }
            service.engine.check_with(&request, now(), &standing)
        })
    } else {
        with(|engine| engine.decide_with(&request, &standing))
    };
    match decision {
        Decision::Allow if level == Approval::Free || approved => SecretRun::Free,
        Decision::Allow => SecretRun::Card,
        // A script cannot be asked by the engine: this is where the card asks.
        Decision::Deny(patina_rights::Reason::NotAskable(_)) | Decision::Ask(_) if !approved => {
            SecretRun::Card
        }
        _ => SecretRun::Refused,
    }
}

/// The agent's levels that may not be chosen: those the policy closes.
pub fn agent_forbidden() -> Vec<crate::modules::ai::rights::Rights> {
    crate::modules::ai::rights::Rights::ALL
        .into_iter()
        .filter(|level| !ai_level_open(*level))
        .collect()
}

#[cfg(test)]
mod tests;
