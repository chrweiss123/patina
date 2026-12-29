// SPDX-License-Identifier: GPL-3.0-or-later
//! The verified team log of one relay and everything that changes it: [`Ledger`] (verified
//! entries, the folded [`State`], the local cache), [`Slot`] (a relay's ledger plus what the
//! last sync saw), [`sync`] and [`act`].
//!
//! **Verification.** Every entry the relay sends is applied with [`State::apply`] (both
//! signatures, the hash chain, every rule) to a copy of the state; only when a whole page
//! verified is it taken over. The genesis hash is pinned on first sight and the newest head
//! after every sync (keyring, `keys.rs`): another genesis, a shorter log or a fork is a hard
//! error and nothing is applied.
//!
//! **Changes.** [`act`] signs a [`Proposal`] with the device's access key on the head it just
//! verified and sends `Append`; a `Stale` answer (somebody else appended first) means sync and
//! sign again, at most [`MAX_TRIES`] times. `Throttled` waits and tries again, at most
//! [`MAX_THROTTLED`] times with a doubling wait and only within the job's deadline;
//! `QuotaExceeded` (the member's daily log budget or the admins' reserve at the end of the
//! log) is shown and never tried again on its own.

use std::path::{Path, PathBuf};

use patina_link::kem::KemSecretKey;
use patina_link::sign::{VerifyingKey, HYBRID_PUBLIC_LEN};
use patina_link::team::wire::{
    InviteCode, Membership, PendingDevice, Reply, ReplyError, Request, StatusReply,
};
use patina_link::team::{
    Action, AdminCode, ApplyContext, Entry, Features, Hash, MemberId, Proposal, Settings, State,
    TeamError, MAX_ENTRY_LEN,
};
use patina_link::AccessKey;
use patina_relay::teamstore::MAX_LOG_BYTES;
use zeroize::Zeroizing;

use super::keys::{TeamItem, TeamKeys};
use super::transport::{Limit, Transport, JOB_LOG_BYTES};
use crate::i18n::{fill, tr};
use crate::remote::paths::client::LinkError;
use crate::remote::paths::relays::RelayFingerprint;

/// How often an action is signed again after `Stale` answers.
pub const MAX_TRIES: usize = 3;
/// How often an `Append` is sent again after `Throttled` answers.
pub const MAX_THROTTLED: u32 = 2;
/// The first wait after `Throttled` (doubled each time).
const THROTTLE_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(20)
} else {
    std::time::Duration::from_secs(2)
};
/// The size budget of one log page asked for.
const PAGE_BYTES: u32 = 100 * 1024;
/// The most log pages one sync fetches (a runaway relay cannot keep it busy forever).
const MAX_PAGES: usize = 10_000;
/// The beginning of a cache file.
const CACHE_MAGIC: &[u8] = b"PATINA-TEAM-CACHE-1\0";
/// What precedes the entries in a cache file: [`CACHE_MAGIC`] and the relay key.
pub(super) const CACHE_HEADER_LEN: u64 = (CACHE_MAGIC.len() + HYBRID_PUBLIC_LEN) as u64;
/// The largest cache file read: the header and a full log. The entries follow it as the relay
/// counts them against its own log cap (each with its 4-byte length, Σ(4 + entry) ≤
/// `MAX_LOG_BYTES`), so a log at the cap still loads.
pub(super) const MAX_CACHE_BYTES: u64 = CACHE_HEADER_LEN + MAX_LOG_BYTES;

/// Why a sync or an action failed (shown to the user as [`Problem::message`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The connection failed or the relay refused it (blocked, pending, protocol version …).
    Link(LinkError),
    /// The keyring could not be read or written.
    Keyring(String),
    /// The relay's log does not verify (signature, chain or rule): nothing was applied.
    Verify(TeamError),
    /// The relay shows another genesis than the pinned one.
    GenesisChanged,
    /// The relay shows a shorter log or a fork of the one verified before.
    Rollback,
    /// The relay answered something the request does not allow.
    Protocol,
    /// The relay refused the request.
    Refused(ReplyError),
    /// Our own check refused the action before sending it.
    Rule(TeamError),
    /// Still `Stale` after [`MAX_TRIES`].
    Stale,
    /// A switch was clicked on a page that showed an older state: the field it switches has
    /// changed meanwhile, so nothing was signed ([`act_on_state`]).
    Changed,
    /// The admin code is not one (wrong length or characters).
    BadCodeFormat,
    /// The job hit its deadline or its log cap (`transport::Bounded`).
    Limit(Limit),
    /// `QuotaExceeded` on Append: this member's daily log budget is used up, or the log is
    /// nearly full (only Admins' control entries still fit). Never tried again on its own.
    LogQuota,
}

impl From<LinkError> for Problem {
    fn from(e: LinkError) -> Self {
        Problem::Link(e)
    }
}

impl Problem {
    /// For the page (translated).
    pub fn message(&self) -> String {
        match self {
            Problem::Link(e) => e.message(),
            Problem::Keyring(e) => e.clone(),
            Problem::Verify(e) => fill(
                tr("The relay's management log does not verify ({error}); nothing of it was used."),
                &[("error", &e.to_string())],
            ),
            Problem::GenesisChanged => tr("The relay shows a different management log than the one pinned for it (another genesis). Nothing was used; ask the relay's operator.").to_owned(),
            Problem::Rollback => tr("The relay shows an older or forked management log than the one verified before. Nothing was used.").to_owned(),
            Problem::Protocol => tr("The relay broke the protocol.").to_owned(),
            Problem::Refused(e) => refused(e),
            Problem::Rule(e) => rule(*e),
            Problem::Stale => tr("The log kept changing while signing; try again.").to_owned(),
            Problem::Changed => tr("Somebody changed this meanwhile, so nothing was signed. Look at the current state and switch it again if it is still needed.").to_owned(),
            Problem::BadCodeFormat => tr("This is not an admin code: 25 letters and digits, as patina-relay printed it.").to_owned(),
            Problem::Limit(Limit::Deadline) => tr("The relay did not finish in time, so Patina stopped. Nothing unverified was used, and what verified is kept: the next sync continues there.").to_owned(),
            Problem::Limit(Limit::LogBytes) => fill(
                tr("The relay sent more than {mib} MiB of management log at once, so Patina stopped. Nothing unverified was used, and what verified is kept: the next sync continues there."),
                &[("mib", &(JOB_LOG_BYTES / (1024 * 1024)).to_string())],
            ),
            Problem::LogQuota => tr("The relay accepts no more changes from this device for now: its daily budget for log entries is used up, or the log is nearly full and only admins can still block, remove or change roles and features. Patina does not try again on its own; try tomorrow or ask an admin.").to_owned(),
        }
    }
}

fn rule(e: TeamError) -> String {
    match e {
        TeamError::NotAuthorized => tr("Not authorized: your role does not allow this.").to_owned(),
        TeamError::NotActive => tr("This device is not an active member of the relay.").to_owned(),
        TeamError::LastAdmin => {
            tr("The last admin cannot be demoted, blocked or removed.").to_owned()
        }
        TeamError::NoChange => tr("That changes nothing.").to_owned(),
        TeamError::Limit => tr("A limit of the team is reached (members, folders, folder depth), or this device changed its storage key less than a day ago.").to_owned(),
        e => fill(
            tr("Refused by the rules: {error}"),
            &[("error", &e.to_string())],
        ),
    }
}

fn refused(e: &ReplyError) -> String {
    match e {
        ReplyError::NotAuthorized => {
            tr("Not authorized: your role does not allow this.").to_owned()
        }
        ReplyError::Blocked => tr("This device's access key is blocked at this relay.").to_owned(),
        ReplyError::Pending => {
            tr("This device waits for approval by the relay's admins.").to_owned()
        }
        ReplyError::NotActive => tr("This device is not an active member of the relay.").to_owned(),
        ReplyError::Stale { .. } => {
            tr("The log kept changing while signing; try again.").to_owned()
        }
        ReplyError::BadCode => tr("The admin code is wrong or used up.").to_owned(),
        ReplyError::Throttled => tr("Too many attempts; try again later.").to_owned(),
        ReplyError::NoTeam => tr("Management is not active at this relay.").to_owned(),
        ReplyError::Rejected(TeamError::Invalid) => tr("The relay refused the values. If this device's clock is off by more than 10 minutes, set it right and try again.").to_owned(),
        ReplyError::Rejected(e) => rule(*e),
        e => fill(
            tr("The relay refused: {reason}"),
            &[("reason", &format!("{e:?}"))],
        ),
    }
}

/// The verified log of one relay.
#[derive(Clone)]
pub struct Ledger {
    entries: Vec<Entry>,
    state: State,
}

impl Ledger {
    /// The empty log of the relay with this identity key.
    pub fn new(relay_key: &VerifyingKey) -> Self {
        Self {
            entries: Vec::new(),
            state: State::new(relay_key),
        }
    }

    /// The folded state at the head.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// The verified entries, oldest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn relay_key(&self) -> &VerifyingKey {
        self.state.relay_key()
    }

    /// Whether the log passes through `pin` = `(next_seq, head)` (a shorter log or a fork does
    /// not).
    fn passes(&self, pin: (u64, Hash)) -> bool {
        match pin.0 {
            0 => true,
            n => usize::try_from(n - 1)
                .ok()
                .and_then(|i| self.entries.get(i))
                .is_some_and(|e| e.hash() == pin.1),
        }
    }

    /// The cache file's bytes: the relay key, then each entry with its length.
    fn encode(&self) -> Vec<u8> {
        let mut out = CACHE_MAGIC.to_vec();
        out.extend_from_slice(self.relay_key().as_bytes());
        for e in &self.entries {
            let bytes = e.encode();
            out.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(0).to_be_bytes());
            out.extend_from_slice(&bytes);
        }
        out
    }

    /// Reads and verifies a cache file of the relay with this key; `None` for anything that
    /// does not verify (the log is fetched again then).
    fn decode(bytes: &[u8], relay_key: &VerifyingKey) -> Option<Self> {
        let rest = bytes.strip_prefix(CACHE_MAGIC)?;
        let key_len = relay_key.as_bytes().len();
        if rest.get(..key_len)? != relay_key.as_bytes() {
            return None;
        }
        let mut rest = &rest[key_len..];
        let mut ledger = Self::new(relay_key);
        while !rest.is_empty() {
            let len = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
            if len > MAX_ENTRY_LEN {
                return None;
            }
            let entry = Entry::decode(rest.get(4..4 + len)?).ok()?;
            ledger.state.apply(&entry, ApplyContext::CLIENT).ok()?;
            ledger.entries.push(entry);
            rest = &rest[4 + len..];
        }
        Some(ledger)
    }
}

/// The cache file of a relay in `dir`.
pub fn cache_path(dir: &Path, relay: &RelayFingerprint) -> PathBuf {
    let name: String = relay.as_str().chars().filter(|c| *c != ':').collect();
    dir.join(format!("{name}.log"))
}

fn load_cache(dir: &Path, relay: &RelayFingerprint, key: &VerifyingKey) -> Option<Ledger> {
    read_cache(&cache_path(dir, relay), key, MAX_CACHE_BYTES)
}

/// Reads and verifies the cache file at `path`, at most `cap` bytes of it: `None` for one
/// that is longer (it was not written by this version).
pub(super) fn read_cache(path: &Path, key: &VerifyingKey, cap: u64) -> Option<Ledger> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > cap {
        return None;
    }
    Ledger::decode(&bytes, key)
}

fn save_cache(dir: &Path, relay: &RelayFingerprint, ledger: &Ledger) {
    use std::io::Write;
    let bytes = ledger.encode();
    // A cache that cannot be written is fetched again next time: not worth an error.
    let _ = crate::config::write_atomic(&cache_path(dir, relay), |f| f.write_all(&bytes));
}

/// What one relay's management looks like after the last sync.
#[derive(Clone, Default)]
pub struct Slot {
    /// The verified log (once connected or loaded from the cache).
    pub ledger: Option<Ledger>,
    /// What the relay said about this device.
    pub status: Option<StatusReply>,
    /// The approval queue (approvers only).
    pub pending: Vec<PendingDevice>,
    /// This device's member id at the relay.
    pub me: Option<MemberId>,
    /// The genesis pinned for the relay.
    pub genesis: Option<Hash>,
    /// The last problem (cleared by a successful sync).
    pub problem: Option<Problem>,
    /// A sync or action is running.
    pub busy: bool,
    /// The invitation line made by the last job (shown once, never kept).
    pub invitation: Option<Zeroizing<String>>,
}

/// What a sync or an action needs besides the connection.
pub struct Context<'a> {
    pub relay: &'a RelayFingerprint,
    pub access_key: &'a AccessKey,
    pub keys: &'a dyn TeamKeys,
    /// The folder of the cache files (`None`: no cache).
    pub cache: Option<&'a Path>,
    /// Unix seconds.
    pub now: u64,
    /// The keyring may ask to be unlocked (after a click).
    pub ask: bool,
}

impl Context<'_> {
    fn me(&self) -> MemberId {
        MemberId(self.access_key.verifier())
    }

    fn item(&self) -> Result<TeamItem, Problem> {
        self.keys
            .get(self.relay, self.ask)
            .map_err(|e| Problem::Keyring(e.message()))
    }

    fn set_item(&self, item: &TeamItem) -> Result<(), Problem> {
        self.keys
            .set(self.relay, item)
            .map_err(|e| Problem::Keyring(e.message()))
    }
}

/// Fetches the status, the new log entries (verified) and, for approvers, the queue.
/// On any error nothing of the log is taken over.
pub fn refresh(slot: &mut Slot, link: &mut dyn Transport, ctx: &Context) -> Result<(), Problem> {
    let relay_key = link.relay_key().clone();
    if patina_relay::identity::fingerprint(&relay_key) != ctx.relay.as_str() {
        return Err(LinkError::Identity.into());
    }
    let mut ledger = match slot.ledger.take() {
        Some(l) if l.relay_key() == &relay_key => l,
        _ => ctx
            .cache
            .and_then(|dir| load_cache(dir, ctx.relay, &relay_key))
            .unwrap_or_else(|| Ledger::new(&relay_key)),
    };
    let result = fetch(&mut ledger, link, ctx);
    let status = match result {
        Ok(status) => status,
        Err(e) => {
            // The verified part stays as it was.
            slot.ledger = Some(ledger);
            return Err(e);
        }
    };
    slot.me = Some(ctx.me());
    slot.genesis = ledger.state.genesis_hash();
    let approver = status.team && ledger.state.can_approve(&ctx.me());
    slot.ledger = Some(ledger);
    slot.pending = if approver {
        match link.request(&Request::Pending)? {
            Reply::PendingList(list) => list,
            Reply::Error(ReplyError::NotAuthorized) => Vec::new(),
            Reply::Error(e) => return Err(Problem::Refused(e)),
            _ => return Err(Problem::Protocol),
        }
    } else {
        Vec::new()
    };
    slot.status = Some(status);
    Ok(())
}

/// The log part of [`refresh`]: on success `ledger` is at the relay's head.
///
/// Progress is kept: every entry is verified (both signatures, the chain, every rule, the
/// pins) before it joins `ledger`, and what verified is written to the cache (and the head pin
/// moved forward) every [`SAVE_PAGES`] pages and when the job ends, also when it ends early at
/// its byte or time limit. The next job continues there, so the per-job limits only slow a
/// first sync of a big log down, they never block it. An entry that does not verify, a fork or
/// another genesis is a hard error: then nothing of this job is kept, and after a fork or
/// another genesis a cache that had not reached the pinned head yet is dropped as well.
fn fetch(
    ledger: &mut Ledger,
    link: &mut dyn Transport,
    ctx: &Context,
) -> Result<StatusReply, Problem> {
    let status = match link.request(&Request::Status)? {
        Reply::Status(s) => s,
        Reply::Error(e) => return Err(Problem::Refused(e)),
        _ => return Err(Problem::Protocol),
    };
    let item = ctx.item()?;
    let local = ledger.state.next_seq();
    if !status.team {
        if local > 0 || item.genesis.is_some() {
            return Err(Problem::Rollback);
        }
        return Ok(status);
    }
    if status.next_seq < local {
        return Err(Problem::Rollback);
    }
    // What we start from must pass the pinned head if it reaches it already.
    if let Some(pin) = item.head {
        if local >= pin.0 && !ledger.passes(pin) {
            return Err(Problem::Rollback);
        }
    }
    let mut saved = local;
    let before = ledger.state.clone();
    let result = fetch_pages(ledger, link, ctx, &status, &item, &mut saved);
    match result {
        Err(Problem::Rollback | Problem::GenesisChanged | Problem::Verify(_)) => {
            // Nothing of this job stays; after a fork or another genesis neither does a cache
            // short of the pinned head (it may hold the forked part).
            let forked = !matches!(result, Err(Problem::Verify(_)));
            if forked && item.head.is_some_and(|pin| local < pin.0) {
                *ledger = Ledger::new(ledger.relay_key());
                if let Some(dir) = ctx.cache {
                    let _ = std::fs::remove_file(cache_path(dir, ctx.relay));
                }
            } else {
                ledger.entries.truncate(local as usize);
                ledger.state = before;
            }
            result.map(|()| status)
        }
        other => {
            // Keep the verified progress, also when the job stopped at a limit.
            persist(ledger, ctx, &item, &mut saved)?;
            other.map(|()| status)
        }
    }
}

/// How many log pages are fetched between two saves of the cache (about 64 MiB).
const SAVE_PAGES: usize = 640;

/// The page loop of [`fetch`]: appends every verified entry to `ledger` right away.
fn fetch_pages(
    ledger: &mut Ledger,
    link: &mut dyn Transport,
    ctx: &Context,
    status: &StatusReply,
    item: &TeamItem,
    saved: &mut u64,
) -> Result<(), Problem> {
    for page in 1..=MAX_PAGES {
        if ledger.state.next_seq() >= status.next_seq {
            break;
        }
        let (entries, more) = match link.request(&Request::GetLog {
            from_seq: ledger.state.next_seq(),
            max_bytes: PAGE_BYTES,
        })? {
            Reply::LogPage { entries, more } => (entries, more),
            Reply::Error(e) => return Err(Problem::Refused(e)),
            _ => return Err(Problem::Protocol),
        };
        if entries.is_empty() {
            return Err(Problem::Protocol);
        }
        for e in entries {
            let next = ledger.state.next_seq();
            // The pins are checked before an entry joins: another genesis, or another entry
            // at the pinned head's place (a fork), never gets in.
            if next == 0 && item.genesis.is_some_and(|g| g != e.hash()) {
                return Err(Problem::GenesisChanged);
            }
            if item
                .head
                .is_some_and(|pin| pin.0 == next + 1 && pin.1 != e.hash())
            {
                return Err(Problem::Rollback);
            }
            ledger
                .state
                .apply(&e, ApplyContext::CLIENT)
                .map_err(Problem::Verify)?;
            ledger.entries.push(e);
        }
        if page % SAVE_PAGES == 0 {
            persist(ledger, ctx, item, saved)?;
        }
        if !more {
            break;
        }
    }
    if ledger.state.next_seq() < status.next_seq {
        return Err(Problem::Protocol);
    }
    // The whole log is shorter than the pinned head: a rollback (checked after the pages, so
    // that another genesis is told as such).
    if item.head.is_some_and(|pin| ledger.state.next_seq() < pin.0) {
        return Err(Problem::Rollback);
    }
    // A relay that shows another head at the same length forked the log.
    if ledger.state.next_seq() == status.next_seq && ledger.state.head() != status.head {
        return Err(Problem::Rollback);
    }
    if ledger.state.genesis_hash().is_none() {
        return Err(Problem::Protocol);
    }
    Ok(())
}

/// Writes the verified log to the cache (when it grew since `saved`) and moves the pins: the
/// genesis on first sight, the head only forward and only once the log passed the old pin.
fn persist(
    ledger: &Ledger,
    ctx: &Context,
    item: &TeamItem,
    saved: &mut u64,
) -> Result<(), Problem> {
    let head = (ledger.state.next_seq(), ledger.state.head());
    if head.0 != *saved {
        if let Some(dir) = ctx.cache {
            save_cache(dir, ctx.relay, ledger);
        }
        *saved = head.0;
    }
    let Some(genesis) = ledger.state.genesis_hash() else {
        return Ok(());
    };
    let past_pin = item.head.is_none_or(|pin| head.0 >= pin.0);
    if item.genesis != Some(genesis) || (past_pin && item.head.is_none_or(|h| h.0 < head.0)) {
        // Read again right before writing (another window may have changed the item, e.g.
        // made the storage key): only the pins change, and the head only forward.
        let mut fresh = ctx.item()?;
        fresh.genesis = Some(genesis);
        if past_pin && fresh.head.is_none_or(|h| h.0 < head.0) {
            fresh.head = Some(head);
        }
        ctx.set_item(&fresh)?;
    }
    Ok(())
}

/// [`refresh`], then publishes this device's storage key once it is an Active member without
/// it (the key is made and kept in the keyring on first need).
pub fn sync(slot: &mut Slot, link: &mut dyn Transport, ctx: &Context) -> Result<(), Problem> {
    refresh(slot, link, ctx)?;
    let me = ctx.me();
    let active = slot
        .status
        .as_ref()
        .is_some_and(|s| s.membership == Membership::Active);
    if !active {
        return Ok(());
    }
    let public = storage_key(ctx)?.public_key();
    let published = slot
        .ledger
        .as_ref()
        .and_then(|l| l.state.storage_key_of(&me))
        .is_some_and(|k| k.as_bytes() == public.as_bytes());
    if published {
        return Ok(());
    }
    act(
        slot,
        link,
        ctx,
        Action::StorageKey { kem_public: public },
        None,
    )
}

/// This device's storage key at the relay, made (and kept) on first use.
pub fn storage_key(ctx: &Context) -> Result<KemSecretKey, Problem> {
    let mut item = ctx.item()?;
    if let Some(key) = item.storage_key() {
        return Ok(key);
    }
    let key = KemSecretKey::generate().map_err(|_| Problem::Protocol)?;
    item.storage_seed = Some(Zeroizing::new(*key.seed()));
    ctx.set_item(&item)?;
    Ok(key)
}

/// What travels with an `Append` besides the proposal.
#[derive(Clone, Debug)]
enum Extra {
    None,
    /// The one-time admin code (`Genesis`, `AdminByCode`).
    AdminCode(AdminCode),
    /// The invitation's code (`Invite`, sent as `AppendInvite`).
    Invite(InviteCode),
}

/// Signs `action` on the verified head and appends it; `Stale` → sync and sign again, at most
/// [`MAX_TRIES`] times. `admin_code` only for `Genesis` and `AdminByCode`.
pub fn act(
    slot: &mut Slot,
    link: &mut dyn Transport,
    ctx: &Context,
    action: Action,
    admin_code: Option<AdminCode>,
) -> Result<(), Problem> {
    let extra = admin_code.map_or(Extra::None, Extra::AdminCode);
    append(slot, link, ctx, &|_| Ok(action.clone()), extra)
}

/// Like [`act`], but the action is made by `derive` from the verified state it is signed on,
/// on every try again (after the sync before it and after each `Stale`): a change of one field
/// keeps what others changed meanwhile, and `derive` stops with an error (nothing signed) when
/// the field itself no longer is what the page showed.
pub fn act_on_state(
    slot: &mut Slot,
    link: &mut dyn Transport,
    ctx: &Context,
    derive: &dyn Fn(&State) -> Result<Action, Problem>,
) -> Result<(), Problem> {
    append(slot, link, ctx, derive, Extra::None)
}

fn append(
    slot: &mut Slot,
    link: &mut dyn Transport,
    ctx: &Context,
    derive: &dyn Fn(&State) -> Result<Action, Problem>,
    extra: Extra,
) -> Result<(), Problem> {
    let mut tries = 0;
    let mut throttled = 0;
    while tries < MAX_TRIES {
        tries += 1;
        refresh(slot, link, ctx)?;
        let ledger = slot.ledger.as_ref().ok_or(Problem::Protocol)?;
        let state = ledger.state();
        let action = derive(state)?;
        let proposal = Proposal::sign_as_actor(
            ctx.access_key,
            state.relay_fp(),
            state.next_seq(),
            state.head(),
            ctx.now,
            action,
        )
        .map_err(|_| Problem::Protocol)?;
        let local = ApplyContext {
            relay_authorized: matches!(extra, Extra::AdminCode(_)),
        };
        state.check(&proposal, local).map_err(Problem::Rule)?;
        let request = match &extra {
            Extra::None => Request::Append {
                proposal,
                admin_code: None,
            },
            Extra::AdminCode(code) => Request::Append {
                proposal,
                admin_code: Some(code.clone()),
            },
            Extra::Invite(code) => Request::AppendInvite {
                proposal,
                code: code.clone(),
            },
        };
        match link.request(&request)? {
            Reply::Appended { .. } => return refresh(slot, link, ctx),
            Reply::Error(ReplyError::Stale { .. }) => continue,
            Reply::Error(ReplyError::QuotaExceeded) => return Err(Problem::LogQuota),
            Reply::Error(ReplyError::Throttled) => {
                let wait = THROTTLE_WAIT * 2u32.pow(throttled);
                let in_time = link.remaining().is_none_or(|left| left > wait);
                if throttled >= MAX_THROTTLED || !in_time {
                    return Err(Problem::Refused(ReplyError::Throttled));
                }
                throttled += 1;
                // Not a Stale try: signed again on the head after the wait.
                tries -= 1;
                std::thread::sleep(wait);
            }
            Reply::Error(e) => return Err(Problem::Refused(e)),
            _ => return Err(Problem::Protocol),
        }
    }
    Err(Problem::Stale)
}

/// Creates an invitation (Admin): a fresh code made here, its hash kept by the relay, the
/// event (id, label, expiry, uses) in the log. Returns the code, to hand over once.
pub fn invite(
    slot: &mut Slot,
    link: &mut dyn Transport,
    ctx: &Context,
    name: &str,
    uses: u32,
    valid_secs: u64,
) -> Result<Zeroizing<String>, Problem> {
    let (code, _) = patina_relay::codes::new_invite_code();
    let wire_code = InviteCode::new(&code).ok_or(Problem::Protocol)?;
    let id = *patina_relay::codes::random::<8>();
    let action = Action::Invite {
        id,
        name: name.to_owned(),
        expires: ctx.now.saturating_add(valid_secs),
        uses,
    };
    append(
        slot,
        link,
        ctx,
        &|_| Ok(action.clone()),
        Extra::Invite(wire_code),
    )?;
    Ok(code)
}

/// Activates management with an admin code: `Genesis` on a relay without a team (this device
/// becomes its first Admin; approved devices get every feature by default), else
/// `AdminByCode` (visible to every member).
pub fn activate(
    slot: &mut Slot,
    link: &mut dyn Transport,
    ctx: &Context,
    code: &str,
) -> Result<(), Problem> {
    let code = AdminCode::parse(code).ok_or(Problem::BadCodeFormat)?;
    refresh(slot, link, ctx)?;
    let team = slot.status.as_ref().is_some_and(|s| s.team);
    let action = if team {
        Action::AdminByCode
    } else {
        Action::Genesis {
            settings: Settings {
                default_features: Features::ALL,
                ..Settings::default()
            },
        }
    };
    act(slot, link, ctx, action, Some(code))?;
    sync(slot, link, ctx)
}
