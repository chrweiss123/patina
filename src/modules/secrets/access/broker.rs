// SPDX-License-Identifier: GPL-3.0-or-later
//! The decisions: which level applies to a request, what is answered at once, what waits for
//! the user, and when waiting ends.
//!
//! The level of a request is the stricter of the global level for scripts and the level of
//! every secret it names. Blocked is denied at once; free is answered at once while the vault
//! is unlocked; confirm (and confirm + touch) waits for the approval card. A locked vault
//! answers nothing: the request waits for it to be unlocked (never "free while locked").
//!
//! The card's "Allow" is armed only a moment after the card (in its asking state) came to the
//! front, so a key press already on its way cannot approve. At most [`MAX_PENDING`] requests
//! wait; more are denied as busy. Every wait has an end: a request that is not answered in
//! time is denied.
//!
//! This file holds no I/O and no clock of its own (`now` comes in), so every path is tested.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::log::Decision;
use super::peer::Requester;
use super::proto::{Answer, Denied};
use crate::modules::secrets::sources::SecretRef;
use crate::modules::secrets::vault::{Approval, Credential, FidoError, SecretValue};
use crate::modules::secrets::vault2::Vault;
use crate::rights_app::{self, SecretRun};
use patina_rights::Subject;

/// How long "Allow" stays disarmed after the card asks.
pub const ARM_DELAY: Duration = Duration::from_millis(1000);
/// How long the card asks before the request is denied.
pub const ASK_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a request waits for the vault to be unlocked unless the rule says otherwise
/// ("Pending accesses expire after", 1 to 30 minutes, default 10).
pub const UNLOCK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// The longest wait for the unlock the rule allows.
pub const MAX_UNLOCK_WAIT: Duration = Duration::from_secs(30 * 60);
/// The shortest.
pub const MIN_UNLOCK_WAIT: Duration = Duration::from_secs(60);
/// How long a request waits for the security key (its tool gives up after 40 s).
pub const TOUCH_WAIT: Duration = Duration::from_secs(45);
/// The longest life a waiting request can have under any rule: the longest wait for the unlock,
/// then the card, then the touch. (The broker ends it earlier by the rule in force: see
/// [`Broker::life`].)
pub const MAX_LIFE: Duration = MAX_UNLOCK_WAIT
    .saturating_add(ASK_TIMEOUT)
    .saturating_add(TOUCH_WAIT)
    .saturating_add(Duration::from_secs(5));
/// Most requests waiting for the user at once (the card shows one, the rest queue).
pub const MAX_PENDING: usize = 4;

/// Values read on a thread of their own (a password manager's file, program or bus), in the
/// order of the names; see [`Source::fetch`].
pub type Fetch = Box<dyn FnOnce() -> Result<Vec<SecretValue>, FetchError> + Send>;

/// Why a [`Fetch`] brought no values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// The name at this index has no value (any more).
    NotFound(usize),
    /// A source could not be read now (locked meanwhile, failed).
    Locked,
}

/// Where secrets are looked up: the own vault, and with it the read-only
/// password managers of the Secrets page (`secret_sources::Lookup`).
pub trait Source {
    /// The level of the secret `name`, `None` if there is none.
    fn level(&self, name: &SecretRef) -> Option<Approval>;
    /// A copy of its value (locked memory, wiped on drop).
    fn value(&self, name: &SecretRef) -> Option<SecretValue>;
    /// The security key for "confirm + touch", if one is set up.
    fn credential(&self) -> Option<Credential>;
    /// Every security key the vault knows (a spare opens it as well): "confirm + touch" is
    /// satisfied by a touch on any of them.
    fn credentials(&self) -> Vec<Credential> {
        self.credential().into_iter().collect()
    }
    /// Whether `name` (that has no level) is in a source that is locked: the answer is
    /// "locked" rather than "not found".
    fn locked(&self, _name: &SecretRef) -> bool {
        false
    }
    /// The values of `names` when one of them must be read off the UI thread (it blocks); the
    /// broker runs it on a thread and answers from there. `None`: [`Source::value`] has them.
    fn fetch(&self, _names: &[SecretRef]) -> Option<Fetch> {
        None
    }
}

impl Source for Vault {
    fn level(&self, name: &SecretRef) -> Option<Approval> {
        self.get(name.vault_name()?).map(|entry| entry.approval())
    }

    fn value(&self, name: &SecretRef) -> Option<SecretValue> {
        self.get(name.vault_name()?)
            .map(|entry| entry.value().clone())
    }

    fn credential(&self) -> Option<Credential> {
        self.credentials().into_iter().next()
    }

    fn credentials(&self) -> Vec<Credential> {
        self.factors()
            .iter()
            .filter_map(crate::modules::secrets::session::factors::credential_of)
            .collect()
    }
}

/// No vault at all: no secret to find.
pub struct NoVault;

impl Source for NoVault {
    fn level(&self, _: &SecretRef) -> Option<Approval> {
        None
    }

    fn value(&self, _: &SecretRef) -> Option<SecretValue> {
        None
    }

    fn credential(&self) -> Option<Credential> {
        None
    }
}

/// What the socket thread hands over: a request and where its answer goes.
#[derive(Clone)]
pub struct Incoming {
    pub names: Vec<SecretRef>,
    pub requester: Requester,
    pub reply: SyncSender<Reply>,
    /// Set by the socket thread when the requester hung up (the card goes away).
    pub gone: Arc<AtomicBool>,
}

impl std::fmt::Debug for Incoming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Incoming")
            .field("names", &self.names)
            .field("pid", &self.requester.process.pid)
            .finish_non_exhaustive()
    }
}

/// The answer for the socket thread, and the level that applied (for the log).
#[derive(Debug)]
pub struct Reply {
    pub answer: Answer,
    pub level: Option<Approval>,
}

/// What the log says about an answer that was sent (`delivered`) or not.
pub fn decision(answer: &Answer, delivered: bool) -> Decision {
    match answer {
        Answer::Values(_) if delivered => Decision::Allowed,
        Answer::Values(_) => Decision::NotDelivered,
        Answer::Denied(Denied::User) => Decision::DeniedUser,
        Answer::Denied(Denied::Blocked) => Decision::DeniedBlocked,
        Answer::Denied(Denied::NoSecurityKey) => Decision::DeniedNoKey,
        Answer::Denied(Denied::Touch) => Decision::DeniedTouch,
        Answer::NotFound(_) => Decision::NotFound,
        Answer::Locked => Decision::Locked,
        Answer::Timeout => Decision::Timeout,
        Answer::Busy => Decision::Busy,
        Answer::Bad => Decision::Bad,
    }
}

/// What a request needs.
#[derive(Debug)]
pub enum Verdict {
    /// Answered now.
    Answer(Answer, Approval),
    /// The vault is locked: wait for it.
    Unlock,
    /// The card must ask (confirm, or confirm + touch).
    Ask(Approval),
}

/// [`evaluate_for`] for a requester no process is known of (tests).
#[cfg(test)]
pub fn evaluate(global: Approval, source: Option<&dyn Source>, names: &[SecretRef]) -> Verdict {
    evaluate_for(&Requester::default(), global, source, names)
}

/// The level of `names` under `global` and what that means now (`source`: `None` while the
/// vault is locked). The rights engine has the say on each secret for this script: what the
/// policy closes stays closed, whatever the levels are, and the engine never loosens a level.
pub fn evaluate_for(
    requester: &Requester,
    global: Approval,
    source: Option<&dyn Source>,
    names: &[SecretRef],
) -> Verdict {
    evaluate_held(requester, global, source, names, false)
}

/// [`evaluate_for`] for a request that waited for the unlock (`held`): the user did not see it
/// when the vault was unlocked, so it is never answered without the card, whatever the levels
/// say (a free secret asks once).
pub fn evaluate_held(
    requester: &Requester,
    global: Approval,
    source: Option<&dyn Source>,
    names: &[SecretRef],
    held: bool,
) -> Verdict {
    if global == Approval::Blocked {
        return Verdict::Answer(Answer::Denied(Denied::Blocked), Approval::Blocked);
    }
    let Some(source) = source else {
        return Verdict::Unlock;
    };
    let mut level = global;
    let mut own_levels = Vec::with_capacity(names.len());
    for (index, name) in names.iter().enumerate() {
        match source.level(name) {
            Some(own) => {
                level = level.stricter(own);
                own_levels.push(global.stricter(own));
            }
            None if source.locked(name) => return Verdict::Answer(Answer::Locked, level),
            None => return Verdict::Answer(Answer::NotFound(index), level),
        }
    }
    let subject = script_subject(requester);
    let runs: Vec<SecretRun> = names
        .iter()
        .zip(&own_levels)
        .map(|(name, own)| rights_app::secret_run(&subject, name.as_str(), *own, false, false))
        .collect();
    if runs.contains(&SecretRun::Refused) {
        log_reads(&subject, names, &own_levels);
        return Verdict::Answer(Answer::Denied(Denied::Blocked), Approval::Blocked);
    }
    if runs.contains(&SecretRun::Card) {
        level = level.stricter(Approval::Confirm);
    }
    if held {
        level = level.stricter(Approval::Confirm);
    }
    // A password manager's entry is never free, whatever a source says: at least the card.
    if level == Approval::Free && names.iter().any(|name| name.vault_name().is_none()) {
        level = Approval::Confirm;
    }
    match level {
        Approval::Blocked => Verdict::Answer(Answer::Denied(Denied::Blocked), level),
        Approval::ConfirmTouch if source.credentials().is_empty() => {
            Verdict::Answer(Answer::Denied(Denied::NoSecurityKey), level)
        }
        Approval::Free => {
            log_reads(&subject, names, &own_levels);
            Verdict::Answer(values(source, names), level)
        }
        Approval::Confirm | Approval::ConfirmTouch => Verdict::Ask(level),
    }
}

/// The program behind a request for the lists: the script that ran `patina secret`, else the
/// process itself (the file name only; informative, as everything from `/proc`).
fn who_of(requester: &Requester) -> String {
    let process = requester.parent.as_ref().unwrap_or(&requester.process);
    process
        .exe
        .as_deref()
        .and_then(|exe| exe.rsplit('/').next())
        .filter(|name| !name.is_empty())
        .map_or_else(|| format!("pid {}", process.pid), str::to_owned)
}

/// The subject of the script behind a request: the program that started it, else the process.
fn script_subject(requester: &Requester) -> Subject {
    let started_by = requester.parent.as_ref().unwrap_or(&requester.process);
    rights_app::script_subject(started_by.exe.as_deref())
}

/// The reads of `names` (each with its level) go into the audit log of the rights engine: the
/// names of the secrets, never their values.
fn log_reads(subject: &Subject, names: &[SecretRef], levels: &[Approval]) {
    for (name, level) in names.iter().zip(levels) {
        rights_app::secret_run(subject, name.as_str(), *level, false, true);
    }
}

/// The user approved the read of `names` on the card: the engine has the last word (a policy
/// that changed meanwhile closes it). `false`: do not deliver.
fn approved_reads(requester: &Requester, names: &[SecretRef], level: Approval) -> bool {
    let subject = script_subject(requester);
    // Evaluate every name (so each is logged), then decide.
    names
        .iter()
        .map(|name| rights_app::secret_run(&subject, name.as_str(), level, true, true))
        .collect::<Vec<_>>()
        .iter()
        .all(|run| *run == SecretRun::Free)
}

/// The values of `names` (each was just found), or "not found" if one has gone meanwhile.
fn values(source: &dyn Source, names: &[SecretRef]) -> Answer {
    let mut values = Vec::with_capacity(names.len());
    for (index, name) in names.iter().enumerate() {
        match source.value(name) {
            Some(value) => values.push(value),
            None => return Answer::NotFound(index),
        }
    }
    Answer::Values(values)
}

/// What a waiting request waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The vault to be unlocked.
    Unlock,
    /// The user's answer on the card.
    Ask,
    /// The security key's touch (after "Allow").
    Touch,
}

/// A request that waits.
#[derive(Debug)]
pub struct Pending {
    pub id: u64,
    pub incoming: Incoming,
    /// The level as far as known (the global level while the vault is locked).
    pub level: Approval,
    pub phase: Phase,
    arrived: Instant,
    /// The request waited for the unlock at some time: it is never answered without the card.
    held: bool,
    /// When the wait for the unlock began (the rule's time counts from here).
    since: Instant,
    /// When this phase ends with a denial.
    deadline: Instant,
    /// When "Allow" becomes usable (set when it asks at the front).
    armed_at: Option<Instant>,
}

impl Pending {
    /// Seconds until the request is denied.
    pub fn seconds_left(&self, now: Instant) -> u64 {
        self.deadline.saturating_duration_since(now).as_secs()
    }
}

/// A touch to start (on a thread: it blocks up to 40 s).
#[derive(Debug)]
pub struct TouchJob {
    pub id: u64,
    /// Any of them satisfies the touch.
    pub credentials: Vec<Credential>,
}

/// The waiting requests.
#[derive(Debug)]
pub struct Broker {
    queue: VecDeque<Pending>,
    next_id: u64,
    /// How long a request waits for the unlock ([`Broker::set_unlock_wait`]).
    unlock_wait: Duration,
}

impl Default for Broker {
    fn default() -> Self {
        Broker {
            queue: VecDeque::new(),
            next_id: 0,
            unlock_wait: UNLOCK_TIMEOUT,
        }
    }
}

/// A request that waits, as the lock notice lists it (data only; no value, never).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingInfo {
    pub id: u64,
    /// The program that asked: the script that ran `patina secret` (its file name), else the
    /// process itself.
    pub who: String,
    /// The names of the secrets asked for.
    pub names: Vec<String>,
    pub phase: Phase,
    /// Seconds since the request arrived.
    pub age_secs: u64,
    /// Seconds until the request expires (in this phase).
    pub expires_in_secs: u64,
    /// "Release" can be used now: it is the card in front, it asks and is armed.
    pub can_release: bool,
}

impl Broker {
    /// A new request: answered at once, queued, or denied as busy.
    pub fn arrive(
        &mut self,
        incoming: Incoming,
        now: Instant,
        global: Approval,
        source: Option<&dyn Source>,
    ) {
        let (phase, level, deadline) =
            match evaluate_for(&incoming.requester, global, source, &incoming.names) {
                Verdict::Answer(answer, level) => return send(&incoming, answer, Some(level)),
                Verdict::Unlock => (Phase::Unlock, global, now + self.unlock_wait),
                Verdict::Ask(level) => (Phase::Ask, level, now + ASK_TIMEOUT),
            };
        if self.queue.len() >= MAX_PENDING {
            return send(&incoming, Answer::Busy, Some(level));
        }
        self.next_id += 1;
        self.queue.push_back(Pending {
            id: self.next_id,
            incoming,
            level,
            phase,
            arrived: now,
            held: phase == Phase::Unlock,
            since: now,
            deadline,
            armed_at: None,
        });
        self.settle(now);
    }

    /// The rule "Pending accesses expire after": how long a request waits for the unlock
    /// (limited to the range of the rule). Requests that wait now follow it.
    pub fn set_unlock_wait(&mut self, wait: Duration) {
        self.unlock_wait = wait.clamp(MIN_UNLOCK_WAIT, MAX_UNLOCK_WAIT);
    }

    /// The longest life of a request under the rule in force.
    pub fn life(&self) -> Duration {
        self.unlock_wait
            .saturating_add(ASK_TIMEOUT)
            .saturating_add(TOUCH_WAIT)
            .saturating_add(Duration::from_secs(5))
    }

    /// The requests that wait, front first, for the notice bar and the page.
    #[allow(dead_code, reason = "called by the lock notice of the UI stage")]
    pub fn pending(&self, now: Instant) -> Vec<PendingInfo> {
        self.queue
            .iter()
            .enumerate()
            .map(|(index, pending)| PendingInfo {
                id: pending.id,
                who: who_of(&pending.incoming.requester),
                names: pending
                    .incoming
                    .names
                    .iter()
                    .map(|name| name.as_str().to_owned())
                    .collect(),
                phase: pending.phase,
                age_secs: now.saturating_duration_since(pending.arrived).as_secs(),
                expires_in_secs: pending.seconds_left(now),
                can_release: index == 0 && self.armed(now),
            })
            .collect()
    }

    /// The regular check: requesters that hung up, ends of waiting, a vault that was unlocked
    /// or locked meanwhile, a global level that changed.
    pub fn tick(&mut self, now: Instant, global: Approval, source: Option<&dyn Source>) {
        let mut kept = VecDeque::with_capacity(self.queue.len());
        for mut pending in std::mem::take(&mut self.queue) {
            if pending.incoming.gone.load(Ordering::Relaxed) {
                continue;
            }
            if now >= pending.arrived + self.life() {
                send(&pending.incoming, Answer::Timeout, Some(pending.level));
                continue;
            }
            match pending.phase {
                // Waiting for the key: its result decides (the life limit above still holds).
                Phase::Touch if now < pending.deadline => {}
                Phase::Touch => {
                    send(
                        &pending.incoming,
                        Answer::Denied(Denied::Touch),
                        Some(pending.level),
                    );
                    continue;
                }
                Phase::Unlock | Phase::Ask => {
                    if pending.phase == Phase::Unlock {
                        // The rule may have changed while it waits.
                        pending.deadline = pending.deadline.min(pending.since + self.unlock_wait);
                    }
                    match evaluate_held(
                        &pending.incoming.requester,
                        global,
                        source,
                        &pending.incoming.names,
                        pending.held,
                    ) {
                        Verdict::Answer(answer, level) => {
                            send(&pending.incoming, answer, Some(level));
                            continue;
                        }
                        Verdict::Unlock if pending.phase == Phase::Ask => {
                            // Locked while the card asked: back to waiting for the vault.
                            pending.phase = Phase::Unlock;
                            pending.held = true;
                            pending.since = now;
                            pending.armed_at = None;
                            pending.deadline = now + self.unlock_wait;
                        }
                        Verdict::Unlock => {}
                        Verdict::Ask(level) => {
                            if pending.phase == Phase::Unlock {
                                pending.phase = Phase::Ask;
                                pending.deadline = now + ASK_TIMEOUT;
                            }
                            if level != pending.level {
                                // Stricter or looser now: the card asks again, disarmed.
                                pending.armed_at = None;
                            }
                            pending.level = level;
                        }
                    }
                    // A card that has not asked yet (it queues) waits for its turn.
                    let asked = pending.phase == Phase::Unlock || pending.armed_at.is_some();
                    if asked && now >= pending.deadline {
                        let answer = match pending.phase {
                            Phase::Unlock => Answer::Locked,
                            _ => Answer::Timeout,
                        };
                        send(&pending.incoming, answer, Some(pending.level));
                        continue;
                    }
                }
            }
            kept.push_back(pending);
        }
        self.queue = kept;
        self.settle(now);
    }

    /// "Allow once" on the card of request `id`: answered (confirm), or a touch to start
    /// (confirm + touch). Ignored unless it is the front card, asking and armed.
    pub fn allow(
        &mut self,
        id: u64,
        now: Instant,
        global: Approval,
        source: Option<&dyn Source>,
    ) -> Option<TouchJob> {
        if !self.armed(now) || self.queue.front().is_none_or(|front| front.id != id) {
            return None;
        }
        let pending = self.queue.front_mut()?;
        match evaluate_held(
            &pending.incoming.requester,
            global,
            source,
            &pending.incoming.names,
            pending.held,
        ) {
            Verdict::Answer(answer, level) => {
                let pending = self.queue.pop_front()?;
                send(&pending.incoming, answer, Some(level));
            }
            Verdict::Unlock => {
                pending.phase = Phase::Unlock;
                pending.held = true;
                pending.since = now;
                pending.armed_at = None;
                pending.deadline = now + self.unlock_wait;
            }
            // The level changed since the card was drawn: it asks again.
            Verdict::Ask(level) if level != pending.level => {
                pending.level = level;
                pending.armed_at = None;
            }
            Verdict::Ask(Approval::ConfirmTouch) => {
                let credentials = source?.credentials();
                if credentials.is_empty() {
                    return None;
                }
                pending.phase = Phase::Touch;
                pending.deadline = now + TOUCH_WAIT;
                return Some(TouchJob { id, credentials });
            }
            Verdict::Ask(level) => {
                let pending = self.queue.pop_front()?;
                match source {
                    Some(source) => deliver(source, &pending.incoming, level),
                    None => send(&pending.incoming, Answer::Locked, Some(level)),
                }
            }
        }
        self.settle(now);
        None
    }

    /// "Deny" on the card of request `id` (also while it waits for the vault or the key).
    pub fn deny(&mut self, id: u64, now: Instant) {
        if let Some(index) = self.queue.iter().position(|p| p.id == id) {
            if let Some(pending) = self.queue.remove(index) {
                send(
                    &pending.incoming,
                    Answer::Denied(Denied::User),
                    Some(pending.level),
                );
            }
        }
        self.settle(now);
    }

    /// The security key's answer for request `id`.
    pub fn touched(
        &mut self,
        id: u64,
        result: Result<(), FidoError>,
        now: Instant,
        global: Approval,
        source: Option<&dyn Source>,
    ) {
        let Some(index) = self
            .queue
            .iter()
            .position(|p| p.id == id && p.phase == Phase::Touch)
        else {
            return;
        };
        let Some(pending) = self.queue.remove(index) else {
            return;
        };
        let answer = match (
            result,
            evaluate_held(
                &pending.incoming.requester,
                global,
                source,
                &pending.incoming.names,
                pending.held,
            ),
        ) {
            (Err(_), _) => Answer::Denied(Denied::Touch),
            (Ok(()), Verdict::Answer(answer, _)) => answer,
            (Ok(()), Verdict::Unlock) => Answer::Locked,
            // Touched for this level (or a looser one now): the values.
            (Ok(()), Verdict::Ask(_)) => match source {
                Some(source) => {
                    deliver(source, &pending.incoming, pending.level);
                    self.settle(now);
                    return;
                }
                None => Answer::Locked,
            },
        };
        send(&pending.incoming, answer, Some(pending.level));
        self.settle(now);
    }

    /// The request the card shows.
    pub fn front(&self) -> Option<&Pending> {
        self.queue.front()
    }

    /// How many more wait behind it.
    pub fn waiting(&self) -> usize {
        self.queue.len().saturating_sub(1)
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// The window got the focus: "Allow" waits the arming delay again, so the click or key
    /// that brought the window forward cannot approve.
    pub fn rearm(&mut self, now: Instant) {
        if let Some(front) = self.queue.front_mut() {
            if front.phase == Phase::Ask {
                let at = front.armed_at.map_or(now, |at| at.max(now));
                front.armed_at = Some(at.max(now + ARM_DELAY));
            }
        }
    }

    /// Whether "Allow" on the front card may be used now.
    pub fn armed(&self, now: Instant) -> bool {
        self.queue
            .front()
            .and_then(|front| front.armed_at.filter(|_| front.phase == Phase::Ask))
            .is_some_and(|at| now >= at)
    }

    /// When the front card asks and has not yet: "Allow" is armed after the delay, and the
    /// time to answer starts.
    fn settle(&mut self, now: Instant) {
        if let Some(front) = self.queue.front_mut() {
            if front.phase == Phase::Ask && front.armed_at.is_none() {
                front.armed_at = Some(now + ARM_DELAY);
                front.deadline = now + ASK_TIMEOUT;
            }
        }
    }
}

/// Answers an approved request with its values: at once, or from a thread when a source has
/// to read them there ([`Source::fetch`]).
fn deliver(source: &dyn Source, incoming: &Incoming, level: Approval) {
    if !approved_reads(&incoming.requester, &incoming.names, level) {
        return send(
            incoming,
            Answer::Denied(Denied::Blocked),
            Some(Approval::Blocked),
        );
    }
    let Some(fetch) = source.fetch(&incoming.names) else {
        return send(incoming, values(source, &incoming.names), Some(level));
    };
    let reply = incoming.clone();
    let count = incoming.names.len();
    let spawned = std::thread::Builder::new()
        .name("secrets-fetch".to_owned())
        .spawn(move || {
            let answer = match fetch() {
                Ok(values) if values.len() == count => Answer::Values(values),
                Ok(_) => Answer::Locked,
                Err(FetchError::NotFound(index)) => Answer::NotFound(index),
                Err(FetchError::Locked) => Answer::Locked,
            };
            send(&reply, answer, Some(level));
        });
    if spawned.is_err() {
        send(incoming, Answer::Busy, Some(level));
    }
}

fn send(incoming: &Incoming, answer: Answer, level: Option<Approval>) {
    // The socket thread may have given up; then nobody waits for this answer.
    let _ = incoming.reply.try_send(Reply { answer, level });
}
