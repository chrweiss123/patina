//! The team on the relay: the verified team log in memory, the rules of the `Team` frames
//! (management and shared storage) and the connection rules once a team exists.
//!
//! The relay holds no extra power here. Every change of the team is an entry signed by a member's
//! access key; the relay only checks it with the same rules every client applies
//! (`patina_link::team::State`), countersigns it and stores it before it answers. The one thing
//! only the relay can authorize is an entry that carries a valid one-time admin code (`Genesis`,
//! `AdminByCode`), and that is visible to every member in the log.
//!
//! The log is verified completely when the relay starts (both signatures of every entry, the
//! hash chain and every rule): a damaged or manipulated log stops the relay, it is never
//! shortened or repaired silently.
//!
//! The log only grows, up to [`MAX_LOG_BYTES`]. So that no member can fill it and lock the
//! team out, a member who is not an Admin may add at most `member_log_bytes_per_day` in 24 hours
//! (counted from the entries' times and actors, so a restart changes nothing), and the last
//! `admin_log_reserve_bytes` of the cap are kept for the Admin entries that restore control.

use crate::config::Storage;
use crate::store::Store;
use crate::teamstore::{PutError, TeamStore, MAX_LOG_BYTES};
use patina_link::relay::{AccessVerifier, RelayError};
use patina_link::sign::{SigningKey, VerifyingKey, HYBRID_SIG_LEN};
use patina_link::team::crypto::Envelope;
use patina_link::team::wire::{
    InviteCode, ObjectInfo, PendingDevice, Reply, ReplyError, Request, StatusReply, MAX_BODY_LEN,
    MAX_LIST, MAX_PAGE_ENTRIES, MAX_PENDING,
};
use patina_link::team::{
    valid_name, Action, ApplyContext, Entry, Features, FolderId, MemberId, ObjectId, Rights, Role,
    State, Status, TeamError,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

/// Appends an Admin may make in a burst, and how many more per second after it (a rekey of a
/// folder with many readers needs one entry per reader).
const ADMIN_RATE: Rate = Rate {
    burst: 600.0,
    per_sec: 10.0,
};
/// The same for everybody else (their bytes are also limited per day).
const MEMBER_RATE: Rate = Rate {
    burst: 120.0,
    per_sec: 2.0,
};
/// The window of the per-member log budget (seconds).
const BUDGET_WINDOW: u64 = 24 * 3600;
/// Room for the encoding around the entries of a log page.
const PAGE_OVERHEAD: usize = 64;
/// How long a device stays in the approval queue without connecting (seconds): after that its
/// entry goes, and it comes back when the device connects again.
pub const PENDING_MAX_AGE: u64 = 30 * 24 * 3600;

/// What a connection with an access key may do, by the team log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// No team yet: everything works as without one.
    NoTeam,
    /// An Active member with these features.
    Member(Features),
    /// Not a member (yet): waits for approval; only team Status and GetLog.
    Pending,
    /// Blocked or removed: refused at the door.
    Refused,
}

/// What the relay needs besides the team to answer a request.
pub struct Ctx<'a> {
    /// The relay identity (countersigns entries).
    pub identity: &'a SigningKey,
    /// store.json (admin code).
    pub store: &'a Store,
    /// `[storage]` limits.
    pub limits: &'a Storage,
    /// Whether an access key is valid at this relay (config file or redeemed invitation).
    pub known: &'a dyn Fn(&AccessVerifier) -> bool,
    /// Unix seconds now.
    pub now: u64,
    /// The relay's log line sink.
    pub log: &'a dyn Fn(&str),
}

/// The answer to a team request.
pub struct Outcome {
    /// The encoded reply.
    pub body: Vec<u8>,
    /// A wrong admin code: counted in the brake like a wrong access proof.
    pub failed_attempt: bool,
    /// Access keys that were just blocked or removed: their connections end now.
    pub revoke: Vec<AccessVerifier>,
}

impl Outcome {
    fn reply(reply: Reply) -> Self {
        Self {
            body: reply.encode(),
            failed_attempt: false,
            revoke: Vec::new(),
        }
    }

    fn error(e: ReplyError) -> Self {
        Self::reply(Reply::Error(e))
    }
}

pub struct Team {
    files: TeamStore,
    inner: Mutex<Inner>,
}

struct Inner {
    state: State,
    log: Vec<Entry>,
    objects: HashMap<FolderId, BTreeMap<ObjectId, ObjectInfo>>,
    rate: HashMap<MemberId, (f64, Instant)>,
    /// Size of log.bin (every entry with its 4-byte length).
    log_bytes: u64,
    /// Per actor: (entry time, record bytes) of its entries of about the last 24 hours.
    spent: HashMap<MemberId, Vec<(u64, u64)>>,
}

#[derive(Clone, Copy)]
struct Rate {
    burst: f64,
    per_sec: f64,
}

/// Bytes an entry takes in log.bin.
fn record_len(entry_len: usize) -> u64 {
    4 + entry_len as u64
}

/// What `me` added to the log within [`BUDGET_WINDOW`] before `now` (older records are
/// forgotten here).
fn spent_today(spent: &mut HashMap<MemberId, Vec<(u64, u64)>>, me: &MemberId, now: u64) -> u64 {
    let Some(records) = spent.get_mut(me) else {
        return 0;
    };
    records.retain(|&(time, _)| time.saturating_add(BUDGET_WINDOW) > now);
    records.iter().map(|&(_, bytes)| bytes).sum()
}

/// The entries that let Admins take back control; only they may use the log's reserve.
fn restores_control(action: &Action) -> bool {
    matches!(
        action,
        Action::Block { .. }
            | Action::Remove { .. }
            | Action::SetRole { .. }
            | Action::SetFeatures { .. }
            | Action::SetSettings { .. }
    )
}

/// The envelope in an object file's `bytes`, if they are one whole envelope of exactly
/// `folder` and `object`. What fails this is damaged: [`Team::open`] serves no such file and a
/// backup leaves it out (so that every backup can be restored), both with a warning.
/// The size cap is checked by the reader ([`crate::config::MAX_OBJECT_BYTES_CAP`]).
pub(crate) fn stored_envelope(
    folder: &FolderId,
    object: &ObjectId,
    bytes: &[u8],
) -> Option<Envelope> {
    Envelope::decode(bytes)
        .ok()
        .filter(|e| e.folder == *folder && e.object == *object)
}

/// Decodes and verifies raw log entries for the relay with public key `relay`: links, both
/// signatures and every rule, as a client does. The state at the head, or which entry fails
/// and why.
pub fn verify_log(relay: &VerifyingKey, raw: &[Vec<u8>]) -> Result<(State, Vec<Entry>), String> {
    let mut state = State::new(relay);
    let mut entries = Vec::with_capacity(raw.len());
    for (i, bytes) in raw.iter().enumerate() {
        let entry = Entry::decode(bytes)
            .map_err(|e| format!("team log entry {i} does not decode: {e:?}"))?;
        state
            .apply(&entry, ApplyContext::CLIENT)
            .map_err(|e| format!("team log entry {i} is refused: {e}"))?;
        entries.push(entry);
    }
    Ok((state, entries))
}

fn rejected(e: TeamError) -> ReplyError {
    ReplyError::from(e)
}

impl Team {
    /// Loads and verifies the team of the state folder `dir` (relay public key `relay`), and
    /// indexes the stored objects. A log that fails is an error: the relay must not start on
    /// it. An object file that cannot be read or decoded is left out of the index (clients do
    /// not see it) and named through `warn`: one damaged file does not keep the relay down.
    pub fn open(
        dir: &std::path::Path,
        relay: &VerifyingKey,
        warn: &dyn Fn(&str),
    ) -> Result<Self, String> {
        let files = TeamStore::open(dir)?;
        let raw = files.load()?;
        let (state, log) = verify_log(relay, &raw).map_err(|e| {
            format!(
                "{e}: the team log (team/log.bin) is damaged or was changed. The relay does not \
                 start on it; restore a backup (`patina-relay restore`)"
            )
        })?;
        let now = crate::store::now();
        let mut log_bytes = 0;
        let mut spent: HashMap<MemberId, Vec<(u64, u64)>> = HashMap::new();
        for (bytes, entry) in raw.iter().zip(&log) {
            let size = record_len(bytes.len());
            log_bytes += size;
            if entry.time.saturating_add(BUDGET_WINDOW) > now {
                spent
                    .entry(entry.actor_id())
                    .or_default()
                    .push((entry.time, size));
            }
        }
        let mut objects: HashMap<FolderId, BTreeMap<ObjectId, ObjectInfo>> = HashMap::new();
        for folder in files.folders()? {
            for (object, _) in files.list(&folder)? {
                let name = format!(
                    "team/objects/{}/{}",
                    crate::teamstore::hex_id(&folder),
                    crate::teamstore::hex_id(&object)
                );
                let env = match files.get(&folder, &object) {
                    Ok(Some(bytes)) => stored_envelope(&folder, &object, &bytes),
                    // Gone since it was listed.
                    Ok(None) => continue,
                    Err(e) => {
                        warn(&format!(
                            "team object {name} skipped (clients do not see it): {e}"
                        ));
                        continue;
                    }
                };
                let Some(env) = env else {
                    warn(&format!(
                        "team object {name} skipped (clients do not see it): damaged; remove \
                         the file or restore a backup"
                    ));
                    continue;
                };
                objects
                    .entry(folder)
                    .or_default()
                    .insert(object, info(&env));
            }
        }
        Ok(Self {
            files,
            inner: Mutex::new(Inner {
                state,
                log,
                objects,
                rate: HashMap::new(),
                log_bytes,
                spent,
            }),
        })
    }

    /// What the access key `key` may do now.
    pub fn access(&self, key: &AccessVerifier) -> Access {
        let inner = self.inner.lock().unwrap();
        access_of(&inner.state, &MemberId(*key))
    }

    /// The check at the door: a blocked or removed key is refused; a key that is no member
    /// goes into the approval queue (named `name`, its access key id). `Ok(Some(..))`: admitted,
    /// but the queue could not be written (worth a log line).
    pub fn admit(&self, key: &AccessVerifier, name: &str) -> Result<Option<String>, RelayError> {
        match self.access(key) {
            Access::Refused => Err(RelayError::Blocked),
            Access::Pending => {
                let name = if valid_name(name) { name } else { "device" };
                Ok(self.files.add_pending(key, name).err())
            }
            _ => Ok(None),
        }
    }

    /// Whether the key may register addresses and send (`Register`, `Send`): always without
    /// a team; with one, Active members with REMOTE or SHARE_SESSION (the relay cannot tell
    /// the two apart: both are end-to-end encrypted).
    pub fn may_forward(&self, key: &AccessVerifier) -> Result<(), RelayError> {
        match self.access(key) {
            Access::NoTeam => Ok(()),
            Access::Member(f)
                if f.contains(Features::REMOTE) || f.contains(Features::SHARE_SESSION) =>
            {
                Ok(())
            }
            Access::Member(_) => Err(RelayError::AccessDenied),
            Access::Pending => Err(RelayError::Pending),
            Access::Refused => Err(RelayError::Blocked),
        }
    }

    /// Puts connected keys that are no members into the approval queue (those that connected
    /// before the team existed); `keys` = verifier and access key id.
    pub fn queue_waiting(&self, keys: &[(AccessVerifier, String)]) -> Result<(), String> {
        let waiting: Vec<(String, String)> = keys
            .iter()
            .filter(|(k, _)| self.access(k) == Access::Pending)
            .map(|(k, id)| {
                let name = if valid_name(id) {
                    id.as_str()
                } else {
                    "device"
                };
                (crate::codes::hex(k), name.to_string())
            })
            .collect();
        if waiting.is_empty() {
            return Ok(());
        }
        self.files.update_pending(|queue| {
            for (hex, name) in waiting {
                if !queue.iter().any(|p| p.verifier == hex) {
                    queue.push(crate::teamstore::PendingKey {
                        verifier: hex,
                        name,
                        since: crate::store::now(),
                    });
                }
            }
        })
    }

    /// Drops the queue entries that wait for nothing any more: keys that are members now
    /// (approved, blocked or removed), keys no longer valid at this relay (`valid`: revoked or
    /// never redeemed) and entries older than [`PENDING_MAX_AGE`] of keys that are not
    /// connected now (`connected`). How many went.
    ///
    /// `valid` was read at `valid_at` (unix seconds, taken before the read): an entry queued
    /// at or after that moment may belong to a key redeemed since, so it is not dropped for
    /// missing from `valid`; the next sweep, with a fresh read, decides.
    pub fn prune_pending(
        &self,
        valid: &HashSet<AccessVerifier>,
        valid_at: u64,
        connected: &HashSet<AccessVerifier>,
        now: u64,
    ) -> Result<usize, String> {
        let inner = self.inner.lock().unwrap();
        let keep = |p: &crate::teamstore::PendingKey| {
            crate::codes::parse_hex::<32>(&p.verifier).is_some_and(|key| {
                inner.state.status_of(&MemberId(key)).is_none()
                    && (valid.contains(&key) || p.since >= valid_at)
                    && (connected.contains(&key) || p.since.saturating_add(PENDING_MAX_AGE) > now)
            })
        };
        // Read first (from memory): written only when something goes.
        if self.files.with_pending(|queue| queue.iter().all(keep))? {
            return Ok(0);
        }
        self.files.update_pending(|queue| {
            let before = queue.len();
            queue.retain(keep);
            before - queue.len()
        })
    }

    /// Every blocked or removed member (their connections are ended).
    pub fn refused(&self) -> HashSet<AccessVerifier> {
        let inner = self.inner.lock().unwrap();
        inner
            .state
            .members()
            .iter()
            .filter(|(_, m)| m.status != Status::Active)
            .map(|(id, _)| id.0)
            .collect()
    }

    /// One team request of a connection authenticated with `key`.
    pub fn handle(&self, ctx: &Ctx<'_>, key: &AccessVerifier, body: &[u8]) -> Outcome {
        let Ok(req) = Request::decode(body) else {
            return Outcome::error(ReplyError::Malformed);
        };
        let me = MemberId(*key);
        let mut inner = self.inner.lock().unwrap();
        let access = access_of(&inner.state, &me);
        match (&req, access) {
            (_, Access::Refused) => return Outcome::error(ReplyError::Blocked),
            (Request::Status | Request::GetLog { .. }, _) => {}
            // An admin code is the way in: genesis, or Admin by a new code (also for a key that
            // waits for approval).
            (
                Request::Append {
                    admin_code: Some(_),
                    ..
                },
                _,
            ) => {}
            // Genesis without a code: answered with `NeedsCode`.
            (Request::Append { proposal, .. }, Access::NoTeam)
                if matches!(proposal.action, Action::Genesis { .. }) => {}
            (_, Access::NoTeam) => return Outcome::error(ReplyError::NoTeam),
            (_, Access::Pending) => return Outcome::error(ReplyError::Pending),
            (_, Access::Member(_)) => {}
        }
        let result = match req {
            Request::Status => Ok(self.status(&inner.state, &me)),
            Request::GetLog {
                from_seq,
                max_bytes,
            } => Ok(log_page(&inner.log, from_seq, max_bytes)),
            Request::Append {
                proposal,
                admin_code,
            } => return self.append(ctx, &mut inner, &me, proposal, admin_code, None),
            Request::AppendInvite { proposal, code } => {
                return self.append(ctx, &mut inner, &me, proposal, None, Some(code))
            }
            Request::Pending => self.pending(ctx, &inner.state, &me),
            Request::List { folder, after } => list(&inner, &me, &folder, after),
            Request::Get { folder, object } => self.get(&inner, &me, &folder, &object),
            Request::Put {
                envelope,
                base_version,
            } => self.put(ctx, &mut inner, &me, envelope, base_version),
            Request::Delete {
                folder,
                object,
                base_version,
            } => self.delete(ctx, &mut inner, &me, &folder, &object, base_version),
        };
        match result {
            Ok(reply) => Outcome::reply(reply),
            Err(e) => Outcome::error(e),
        }
    }

    /// The queue (kept in memory by [`TeamStore`], so a request never reads the file under
    /// the team lock) without the keys that are members by now.
    fn queue(&self, state: &State) -> Vec<PendingDevice> {
        self.files
            .with_pending(|queue| {
                queue
                    .iter()
                    .filter_map(|p| {
                        let member = MemberId(crate::codes::parse_hex(&p.verifier)?);
                        (state.status_of(&member).is_none()).then(|| PendingDevice {
                            member,
                            name: if valid_name(&p.name) {
                                p.name.clone()
                            } else {
                                "device".into()
                            },
                            since: p.since,
                        })
                    })
                    .take(MAX_PENDING)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn status(&self, state: &State, me: &MemberId) -> Reply {
        let (waiting, len) = if state.is_active() {
            // Counted in place: no copy of the queue for a status.
            self.files
                .with_pending(|queue| {
                    let mut waiting = false;
                    let mut len = 0usize;
                    for p in queue {
                        let Some(key) = crate::codes::parse_hex::<32>(&p.verifier) else {
                            continue;
                        };
                        let member = MemberId(key);
                        if state.status_of(&member).is_none() {
                            waiting |= member == *me;
                            len += 1;
                        }
                    }
                    (waiting, len.min(MAX_PENDING))
                })
                .unwrap_or_default()
        } else {
            (false, 0)
        };
        let len = u32::try_from(len).unwrap_or(u32::MAX);
        Reply::Status(StatusReply::of(state, me, waiting, len))
    }

    fn pending(&self, ctx: &Ctx<'_>, state: &State, me: &MemberId) -> Result<Reply, ReplyError> {
        if !state.can_approve(me) {
            return Err(ReplyError::NotAuthorized);
        }
        Ok(Reply::PendingList(
            self.queue(state)
                .into_iter()
                .filter(|p| (ctx.known)(&p.member.0))
                .collect(),
        ))
    }

    fn append(
        &self,
        ctx: &Ctx<'_>,
        inner: &mut Inner,
        me: &MemberId,
        proposal: patina_link::team::Proposal,
        admin_code: Option<patina_link::team::AdminCode>,
        invite: Option<InviteCode>,
    ) -> Outcome {
        // Only the connection's own key acts: nobody hands in what another member signed.
        if proposal.actor_id() != *me {
            return Outcome::error(ReplyError::NotAuthorized);
        }
        let admin = inner.state.role_of(me) == Some(Role::Admin);
        let rate = if admin { ADMIN_RATE } else { MEMBER_RATE };
        if !take_token(&mut inner.rate, me, rate) {
            return Outcome::error(ReplyError::Throttled);
        }
        if !proposal.time_ok(ctx.now) {
            return Outcome::error(ReplyError::Rejected(TeamError::Invalid));
        }
        // An invitation comes with its code, and only an invitation.
        if matches!(proposal.action, Action::Invite { .. }) != invite.is_some() {
            return Outcome::error(ReplyError::Malformed);
        }
        let by_code = matches!(
            proposal.action,
            Action::Genesis { .. } | Action::AdminByCode
        );
        let state = &inner.state;
        let checked = match (&by_code, &admin_code) {
            (true, None) => Err(TeamError::NeedsCode),
            (false, Some(_)) => return Outcome::error(ReplyError::Malformed),
            _ => state.check(
                &proposal,
                ApplyContext {
                    relay_authorized: by_code,
                },
            ),
        };
        if let Err(e) = checked {
            return Outcome::error(ReplyError::for_append(e, state));
        }
        match &proposal.action {
            // Only an access key of this relay can be approved (no ghosts in the team).
            Action::Approve { member, .. } if !(ctx.known)(&member.0) => {
                return Outcome::error(rejected(TeamError::UnknownMember));
            }
            Action::Invite { expires, .. } if *expires <= ctx.now => {
                return Outcome::error(rejected(TeamError::Invalid));
            }
            _ => {}
        }
        // Room in the log: the budget of a non-Admin, then the reserve.
        let size = record_len(proposal.encode().len() + HYBRID_SIG_LEN);
        if !admin
            && !by_code
            && spent_today(&mut inner.spent, me, ctx.now).saturating_add(size)
                > ctx.limits.member_log_bytes_per_day
        {
            (ctx.log)(&format!(
                "team log: daily budget of {} used up ({})",
                me.short(),
                proposal.action.kind()
            ));
            return Outcome::error(ReplyError::QuotaExceeded);
        }
        let after = inner.log_bytes.saturating_add(size);
        let open_part = MAX_LOG_BYTES.saturating_sub(ctx.limits.admin_log_reserve_bytes);
        if after > MAX_LOG_BYTES
            || (after > open_part && !by_code && !(admin && restores_control(&proposal.action)))
        {
            (ctx.log)(&format!(
                "team log: {} of {MAX_LOG_BYTES} bytes used, {} by {} refused (only Admins may \
                 block, remove or change roles, features and settings now)",
                inner.log_bytes,
                proposal.action.kind(),
                me.short()
            ));
            return Outcome::error(ReplyError::QuotaExceeded);
        }
        // The code is checked (and taken) last, so a stale or refused entry never burns it;
        // it goes back when the entry is not written (dropped before `keep` below).
        let mut taken_code = None;
        if let Some(code) = &admin_code {
            match ctx.store.admin_code_take(code.as_str()) {
                Ok(Some(taken)) => taken_code = Some(taken),
                Ok(None) => {
                    return Outcome {
                        failed_attempt: true,
                        ..Outcome::error(ReplyError::BadCode)
                    }
                }
                Err(e) => {
                    (ctx.log)(&format!("store: {e}"));
                    return Outcome::error(ReplyError::Internal);
                }
            }
        }
        let action = proposal.action.clone();
        let Ok(entry) = proposal.countersign(ctx.identity) else {
            return Outcome::error(ReplyError::Internal);
        };
        // The code's hash goes into store.json first (like `patina-relay invite`); it is taken
        // out again when the entry cannot be written.
        let invite_id = match (&action, &invite) {
            (
                Action::Invite {
                    id,
                    name,
                    expires,
                    uses,
                },
                Some(code),
            ) => {
                let team = crate::codes::hex(id);
                match ctx.store.team_invite(
                    code.as_str(),
                    &store_name(name),
                    *expires,
                    *uses,
                    &team,
                ) {
                    Ok(true) => Some(team),
                    Ok(false) => return Outcome::error(ReplyError::Malformed),
                    Err(e) => {
                        (ctx.log)(&format!("store: {e}"));
                        return Outcome::error(ReplyError::Internal);
                    }
                }
            }
            _ => None,
        };
        // On disk (synced) before it counts or is acknowledged.
        let encoded = entry.encode();
        if let Err(e) = self.files.append(&encoded) {
            (ctx.log)(&format!("team log: {e}"));
            if let Some(team) = &invite_id {
                let _ = ctx.store.team_withdraw(team);
            }
            return Outcome::error(ReplyError::Internal);
        }
        if let Some(taken) = taken_code {
            taken.keep();
            (ctx.log)(&format!(
                "admin code used: {} by {}",
                action.kind(),
                me.short()
            ));
        }
        if let Action::Withdraw { id } = &action {
            if let Err(e) = ctx.store.team_withdraw(&crate::codes::hex(id)) {
                (ctx.log)(&format!("store: {e}"));
            }
        }
        if let Err(e) = inner.state.apply(
            &entry,
            ApplyContext {
                relay_authorized: by_code,
            },
        ) {
            (ctx.log)(&format!("team log: a checked entry did not apply: {e}"));
            return Outcome::error(ReplyError::Internal);
        }
        let size = record_len(encoded.len());
        inner.log_bytes += size;
        inner.spent.entry(*me).or_default().push((entry.time, size));
        let seq = entry.seq;
        let hash = entry.hash();
        inner.log.push(entry);
        (ctx.log)(&format!(
            "team entry {seq}: {} by {}",
            action.kind(),
            me.short()
        ));
        let mut revoke = Vec::new();
        let leaves_queue = match &action {
            Action::Approve { member, .. } => Some(*member),
            Action::Genesis { .. } | Action::AdminByCode => Some(*me),
            Action::Block { member } | Action::Remove { member } => {
                revoke.push(member.0);
                Some(*member)
            }
            _ => None,
        };
        if let Some(m) = leaves_queue {
            let hex = crate::codes::hex(&m.0);
            if let Err(e) = self
                .files
                .update_pending(|q| q.retain(|p| p.verifier != hex))
            {
                (ctx.log)(&format!("pending: {e}"));
            }
        }
        Outcome {
            revoke,
            ..Outcome::reply(Reply::Appended { seq, hash })
        }
    }

    fn get(
        &self,
        inner: &Inner,
        me: &MemberId,
        folder: &FolderId,
        object: &ObjectId,
    ) -> Result<Reply, ReplyError> {
        inner.state.may_read(me, folder).map_err(rejected)?;
        if !inner
            .objects
            .get(folder)
            .is_some_and(|o| o.contains_key(object))
        {
            return Err(ReplyError::NotFound);
        }
        let bytes = self
            .files
            .get(folder, object)
            .map_err(|_| ReplyError::Internal)?
            .ok_or(ReplyError::NotFound)?;
        Envelope::decode(&bytes)
            .map(Reply::Object)
            .map_err(|_| ReplyError::Internal)
    }

    fn put(
        &self,
        ctx: &Ctx<'_>,
        inner: &mut Inner,
        me: &MemberId,
        env: Envelope,
        base_version: u64,
    ) -> Result<Reply, ReplyError> {
        let state = &inner.state;
        // The writer is the connection's member, with WRITE, SHARE_STORAGE, the folder's
        // current epoch (whose key it holds) and no rekey pending.
        if env.writer != *me {
            return Err(ReplyError::NotAuthorized);
        }
        state
            .may_write(me, &env.folder, env.epoch)
            .map_err(rejected)?;
        let writer_key = state.check_envelope(&env).map_err(rejected)?;
        env.verify(writer_key, state.relay_fp())
            .map_err(|_| rejected(TeamError::BadSignature))?;
        // One size everywhere: the object as it is stored, the sealed bytes with the envelope
        // around them (ids and the writer's signature, about 4.8 KB). Reads, the index at
        // start, backups and restores cap that same size.
        let bytes = env.encode();
        if bytes.len() > ctx.limits.max_object_bytes {
            return Err(ReplyError::TooLarge);
        }
        let current = inner
            .objects
            .get(&env.folder)
            .and_then(|o| o.get(&env.object))
            .map(|i| i.version);
        match current {
            None if base_version == 0 => {}
            Some(v) if v == base_version && base_version != 0 => {}
            v => {
                return Err(ReplyError::Conflict {
                    current_version: v.unwrap_or(0),
                })
            }
        }
        if Some(env.version) != base_version.checked_add(1) {
            return Err(rejected(TeamError::Invalid));
        }
        match self.files.put(&env.folder, &env.object, &bytes, ctx.limits) {
            Ok(()) => {}
            Err(PutError::TooLarge) => return Err(ReplyError::TooLarge),
            Err(PutError::QuotaExceeded) => return Err(ReplyError::QuotaExceeded),
            Err(PutError::Io(e)) => {
                (ctx.log)(&format!("team storage: {e}"));
                return Err(ReplyError::Internal);
            }
        }
        inner
            .objects
            .entry(env.folder)
            .or_default()
            .insert(env.object, info(&env));
        Ok(Reply::Stored {
            version: env.version,
        })
    }

    fn delete(
        &self,
        ctx: &Ctx<'_>,
        inner: &mut Inner,
        me: &MemberId,
        folder: &FolderId,
        object: &ObjectId,
        base_version: u64,
    ) -> Result<Reply, ReplyError> {
        let state = &inner.state;
        state.may_read(me, folder).map_err(rejected)?;
        if !state.effective_rights(me, folder).contains(Rights::WRITE)
            || !state.features_of(me).contains(Features::SHARE_STORAGE)
        {
            return Err(ReplyError::NotAuthorized);
        }
        let current = inner
            .objects
            .get(folder)
            .and_then(|o| o.get(object))
            .map(|i| i.version)
            .ok_or(ReplyError::NotFound)?;
        if current != base_version {
            return Err(ReplyError::Conflict {
                current_version: current,
            });
        }
        if let Err(e) = self.files.delete(folder, object) {
            (ctx.log)(&format!("team storage: {e}"));
            return Err(ReplyError::Internal);
        }
        if let Some(o) = inner.objects.get_mut(folder) {
            o.remove(object);
        }
        Ok(Reply::Deleted)
    }
}

/// The id of the access keys an invitation gives (letters, digits, `-`, `_`, `.`; at most 32),
/// made from its display name.
fn store_name(name: &str) -> String {
    let id: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    if crate::codes::valid_id(&id) && id.chars().any(|c| c.is_ascii_alphanumeric()) {
        id
    } else {
        "invited".into()
    }
}

fn access_of(state: &State, me: &MemberId) -> Access {
    if !state.is_active() {
        return Access::NoTeam;
    }
    match state.status_of(me) {
        Some(Status::Active) => Access::Member(state.features_of(me)),
        Some(Status::Blocked | Status::Removed) => Access::Refused,
        None => Access::Pending,
    }
}

fn info(env: &Envelope) -> ObjectInfo {
    ObjectInfo {
        object: env.object,
        version: env.version,
        epoch: env.epoch,
        size: u32::try_from(env.size()).unwrap_or(u32::MAX),
    }
}

fn take_token(rate: &mut HashMap<MemberId, (f64, Instant)>, me: &MemberId, limit: Rate) -> bool {
    let now = Instant::now();
    let (tokens, at) = rate.entry(*me).or_insert((limit.burst, now));
    *tokens = (*tokens + now.duration_since(*at).as_secs_f64() * limit.per_sec).min(limit.burst);
    *at = now;
    if *tokens >= 1.0 {
        *tokens -= 1.0;
        true
    } else {
        false
    }
}

fn log_page(log: &[Entry], from_seq: u64, max_bytes: u32) -> Reply {
    let budget = (max_bytes as usize).min(MAX_BODY_LEN - PAGE_OVERHEAD);
    let from = usize::try_from(from_seq)
        .unwrap_or(usize::MAX)
        .min(log.len());
    let mut entries = Vec::new();
    let mut size = 0usize;
    let mut more = false;
    for e in &log[from..] {
        let len = e.encode().len() + 4;
        // At least one entry (an entry always fits a body), then within the budget.
        if entries.len() >= MAX_PAGE_ENTRIES || (!entries.is_empty() && size + len > budget) {
            more = true;
            break;
        }
        size += len;
        entries.push(e.clone());
    }
    Reply::LogPage { entries, more }
}

fn list(
    inner: &Inner,
    me: &MemberId,
    folder: &FolderId,
    after: Option<ObjectId>,
) -> Result<Reply, ReplyError> {
    inner.state.may_read(me, folder).map_err(rejected)?;
    let Some(objects) = inner.objects.get(folder) else {
        return Ok(Reply::Objects {
            items: Vec::new(),
            more: false,
        });
    };
    let range = match after {
        Some(a) => {
            objects.range::<ObjectId, _>((std::ops::Bound::Excluded(a), std::ops::Bound::Unbounded))
        }
        None => objects.range::<ObjectId, _>(..),
    };
    let mut items: Vec<ObjectInfo> = range.take(MAX_LIST + 1).map(|(_, i)| *i).collect();
    let more = items.len() > MAX_LIST;
    items.truncate(MAX_LIST);
    Ok(Reply::Objects { items, more })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_tokens_run_out_and_come_back() {
        let mut rate = HashMap::new();
        let me = MemberId([1; 32]);
        for _ in 0..MEMBER_RATE.burst as usize {
            assert!(take_token(&mut rate, &me, MEMBER_RATE));
        }
        assert!(!take_token(&mut rate, &me, MEMBER_RATE));
        // Another member has its own bucket; an Admin's is larger.
        assert!(take_token(&mut rate, &MemberId([2; 32]), MEMBER_RATE));
        let admin = MemberId([3; 32]);
        for _ in 0..ADMIN_RATE.burst as usize {
            assert!(take_token(&mut rate, &admin, ADMIN_RATE));
        }
        assert!(!take_token(&mut rate, &admin, ADMIN_RATE));
        rate.get_mut(&me).unwrap().1 -= std::time::Duration::from_secs(1);
        assert!(take_token(&mut rate, &me, MEMBER_RATE));
    }

    #[test]
    fn the_log_budget_counts_the_last_24_hours() {
        let me = MemberId([1; 32]);
        let mut spent = HashMap::new();
        assert_eq!(spent_today(&mut spent, &me, 100_000), 0);
        spent.insert(me, vec![(10_000, 500), (50_000, 300), (90_000, 200)]);
        assert_eq!(spent_today(&mut spent, &me, 96_399), 500 + 300 + 200);
        // The first record is exactly a day old at 96 400: forgotten.
        assert_eq!(spent_today(&mut spent, &me, 96_400), 300 + 200);
        assert_eq!(spent[&me].len(), 2);
        assert_eq!(spent_today(&mut spent, &me, 10_000_000), 0);
        assert_eq!(spent_today(&mut spent, &MemberId([2; 32]), 0), 0);
    }

    #[test]
    fn only_control_entries_may_use_the_reserve() {
        let m = MemberId([1; 32]);
        assert!(restores_control(&Action::Block { member: m }));
        assert!(restores_control(&Action::Remove { member: m }));
        assert!(!restores_control(&Action::Unblock { member: m }));
        assert!(!restores_control(&Action::AdminByCode));
        assert!(!restores_control(&Action::Withdraw { id: [0; 8] }));
    }

    #[test]
    fn the_queue_drops_members_revoked_and_stale_keys() {
        use crate::teamstore::PendingKey;
        use patina_link::team::{genesis_prev, relay_fingerprint, Proposal, Settings};
        let dir = std::env::temp_dir().join(format!(
            "patina-relay-queue-{}-{}",
            std::process::id(),
            crate::codes::hex(crate::codes::random::<6>().as_ref())
        ));
        let store = Store::open(&dir).unwrap();
        let identity = crate::identity::Identity::generate().unwrap();
        let relay = identity.key().verifying_key();
        let team = Team::open(&dir, &relay, &|_| {}).unwrap();
        // A team with one Admin (by the admin code).
        let admin = patina_link::AccessKey::generate().unwrap();
        let now = crate::store::now();
        let proposal = Proposal::sign_as_actor(
            &admin,
            &relay_fingerprint(&relay),
            0,
            genesis_prev(&relay),
            now,
            Action::Genesis {
                settings: Settings::default(),
            },
        )
        .unwrap();
        let code = store.new_admin_code().unwrap();
        let limits = Storage::default();
        let known = |_: &AccessVerifier| true;
        let log = |_: &str| {};
        let ctx = Ctx {
            identity: identity.key(),
            store: &store,
            limits: &limits,
            known: &known,
            now,
            log: &log,
        };
        let body = Request::Append {
            proposal,
            admin_code: Some(patina_link::team::AdminCode::parse(&code).unwrap()),
        }
        .encode();
        let reply = Reply::decode(&team.handle(&ctx, &admin.verifier(), &body).body).unwrap();
        assert!(matches!(reply, Reply::Appended { .. }), "{reply:?}");
        let old = now - PENDING_MAX_AGE;
        let entry = |key: [u8; 32], since: u64| PendingKey {
            verifier: crate::codes::hex(&key),
            name: "device".into(),
            since,
        };
        // The Admin (a member now, as after a failed queue write), a fresh key, a revoked
        // one, an old one, an old one that is connected right now, garbage, and a key queued
        // after the key list was read (redeemed since, so not in `valid` yet).
        let read_at = now - 1;
        team.files
            .update_pending(|q| {
                q.push(entry(admin.verifier(), now));
                q.push(entry([1; 32], now));
                q.push(entry([2; 32], read_at - 1));
                q.push(entry([3; 32], old));
                q.push(entry([4; 32], old));
                q.push(entry([5; 32], read_at));
                q.push(PendingKey {
                    verifier: "zz".into(),
                    name: "x".into(),
                    since: now,
                });
            })
            .unwrap();
        let valid: HashSet<AccessVerifier> = [admin.verifier(), [1; 32], [3; 32], [4; 32]].into();
        let connected: HashSet<AccessVerifier> = [[4; 32]].into();
        assert_eq!(
            team.prune_pending(&valid, read_at, &connected, now)
                .unwrap(),
            4
        );
        let left = || -> Vec<String> {
            team.files
                .pending()
                .unwrap()
                .into_iter()
                .map(|p| p.verifier)
                .collect()
        };
        assert_eq!(
            left(),
            vec![
                crate::codes::hex(&[1; 32]),
                crate::codes::hex(&[4; 32]),
                crate::codes::hex(&[5; 32])
            ]
        );
        // Nothing more to drop: nothing is written.
        assert_eq!(
            team.prune_pending(&valid, read_at, &connected, now)
                .unwrap(),
            0
        );
        // A later sweep whose read is newer than the entry: a key still missing from it is
        // not valid, and its entry goes.
        assert_eq!(team.prune_pending(&valid, now, &connected, now).unwrap(), 1);
        assert_eq!(
            left(),
            vec![crate::codes::hex(&[1; 32]), crate::codes::hex(&[4; 32])]
        );
        // A status (from memory) counts only the waiting keys, for an approver; a waiting key
        // sees that it waits.
        let status = |key: &AccessVerifier| {
            let body = team.handle(&ctx, key, &Request::Status.encode()).body;
            match Reply::decode(&body).unwrap() {
                Reply::Status(s) => s,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(status(&admin.verifier()).pending, 2);
        assert_eq!(
            status(&[1; 32]).membership,
            patina_link::team::wire::Membership::Pending
        );
        assert_eq!(
            status(&[2; 32]).membership,
            patina_link::team::wire::Membership::None
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invitation_names_become_key_ids() {
        assert_eq!(store_name("Laptop Anna"), "Laptop-Anna");
        assert_eq!(store_name("Büro"), "B-ro");
        assert_eq!(store_name("---"), "invited");
        assert_eq!(store_name(""), "invited");
        assert_eq!(store_name(&"x".repeat(40)).len(), 32);
    }
}
