//! The team state: the fold of the log. The relay and every client run the same
//! [`State::apply`], so a client accepts exactly the history the rules allow, whatever the
//! relay claims.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::entry::{genesis_prev, relay_fingerprint, Entry, Proposal};
use super::types::{
    valid_name, Action, Features, FolderId, Hash, InviteId, KeyCommit, MemberId, Rights, Role,
    Settings, Status, MAX_DEPTH, MAX_FOLDERS, MAX_MEMBERS, SEALED_NAME_LEN, WRAPPED_KEY_LEN,
};
use crate::kem::KemPublicKey;
use crate::sign::{Signature, SigningKey, VerifyingKey};

/// Why an entry was refused. Stable codes (they travel in `wire::Reply`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
#[non_exhaustive]
pub enum TeamError {
    /// A signature (actor or relay) does not verify.
    BadSignature = 1,
    /// `seq` or `prev` do not continue the log.
    BadLink = 2,
    /// Genesis is missing (first entry) or repeated (later entry).
    Genesis = 3,
    /// The action needs the relay's authorization (a valid admin code) and has none.
    NeedsCode = 4,
    /// The actor is not an Active member.
    NotActive = 5,
    /// The actor's role or rights do not allow the action.
    NotAuthorized = 6,
    /// The action would leave the team without an Active Admin.
    LastAdmin = 7,
    /// The member does not exist (or is not in the state the action needs).
    UnknownMember = 8,
    /// The member already exists (approve) or was removed for good.
    MemberExists = 9,
    /// The folder does not exist.
    UnknownFolder = 10,
    /// The folder id is taken, or a rename changes the parent.
    FolderExists = 11,
    /// The epoch is not allowed (future epoch, or not 0 on creation).
    BadEpoch = 12,
    /// The recipient of a folder key is not Active, has no READ or no storage key.
    BadRecipient = 13,
    /// The invitation id is taken or unknown.
    BadInvite = 14,
    /// A limit (members, folders, depth) is reached.
    Limit = 15,
    /// The action changes nothing (e.g. blocking a blocked member).
    NoChange = 16,
    /// The values are inconsistent (e.g. an invalid name).
    Invalid = 17,
    /// The folder waits for a new key epoch (a reader lost access); no writes until then.
    NeedsRekey = 18,
    /// The log does not extend the state this client verified before (rollback or fork).
    Rollback = 19,
}

impl TeamError {
    /// The error of a stable code.
    pub fn from_code(code: u8) -> Option<Self> {
        use TeamError::*;
        Some(match code {
            1 => BadSignature,
            2 => BadLink,
            3 => Genesis,
            4 => NeedsCode,
            5 => NotActive,
            6 => NotAuthorized,
            7 => LastAdmin,
            8 => UnknownMember,
            9 => MemberExists,
            10 => UnknownFolder,
            11 => FolderExists,
            12 => BadEpoch,
            13 => BadRecipient,
            14 => BadInvite,
            15 => Limit,
            16 => NoChange,
            17 => Invalid,
            18 => NeedsRekey,
            19 => Rollback,
            _ => return None,
        })
    }

    /// The stable code.
    pub fn code(self) -> u8 {
        self as u8
    }
}

impl fmt::Display for TeamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TeamError::BadSignature => "signature does not verify",
            TeamError::BadLink => "entry does not continue the log",
            TeamError::Genesis => "genesis missing or repeated",
            TeamError::NeedsCode => "needs a valid admin code",
            TeamError::NotActive => "not an active member",
            TeamError::NotAuthorized => "not authorized",
            TeamError::LastAdmin => "the last admin cannot be demoted, blocked or removed",
            TeamError::UnknownMember => "unknown member",
            TeamError::MemberExists => "member exists or was removed",
            TeamError::UnknownFolder => "unknown folder",
            TeamError::FolderExists => "folder exists",
            TeamError::BadEpoch => "epoch not allowed",
            TeamError::BadRecipient => "recipient may not receive the folder key",
            TeamError::BadInvite => "invitation id taken or unknown",
            TeamError::Limit => "team limit reached",
            TeamError::NoChange => "the action changes nothing",
            TeamError::Invalid => "invalid values",
            TeamError::NeedsRekey => "the folder needs a new key first",
            TeamError::Rollback => "the log does not extend the verified one (rollback or fork)",
        })
    }
}

impl std::error::Error for TeamError {}

/// Result of the team rules.
pub type TeamResult<T> = std::result::Result<T, TeamError>;

/// What only the caller knows when applying an entry.
#[derive(Clone, Copy, Debug, Default)]
pub struct ApplyContext {
    /// The action carries the relay's authorization: on the relay, true only when the
    /// request's one-time admin code was valid; on a client, true for every entry (the relay's
    /// countersignature is that authorization – the operator can always make himself Admin,
    /// and everyone sees it in the log). Only `Genesis` and `AdminByCode` look at it.
    pub relay_authorized: bool,
}

impl ApplyContext {
    /// The context of a client verifying the relay's log.
    pub const CLIENT: Self = Self {
        relay_authorized: true,
    };
}

/// A member as the log knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The role.
    pub role: Role,
    /// Active, Blocked or Removed.
    pub status: Status,
    /// Display name from the approval (empty for Admins by code).
    pub name: String,
    /// Feature override (`None` = the default features).
    pub features: Option<Features>,
    /// The public access key, once the member signed an entry (needed to check its writes).
    pub public: Option<VerifyingKey>,
    /// The published storage key.
    pub storage_key: Option<KemPublicKey>,
    /// seq of the entry that made it a member.
    pub since: u64,
    /// Entry time of its last `StorageKey` (a member replaces its storage key at most once per
    /// [`STORAGE_KEY_INTERVAL`]).
    pub storage_key_time: Option<u64>,
    /// seq of its last `AdminByCode`: an Admin made by whoever holds the relay's admin code
    /// (possibly the operator). [`State::missing_keys`] leaves such members out, so no client
    /// hands them folder keys without a person deciding to (see the module docs).
    pub admin_by_code: Option<u64>,
    /// Its newest binding to a paired device (`Action::Bind`); only clients that paired with
    /// that device can verify it (`trust`).
    pub binding: Option<Signature>,
}

/// A folder as the log knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// Parent folder (`None` = root).
    pub parent: Option<FolderId>,
    /// The current key epoch.
    pub epoch: u32,
    /// The sealed name (`crypto::seal_name`).
    pub name_sealed: Vec<u8>,
    /// Epoch of the key of `name_sealed`.
    pub name_epoch: u32,
    /// The revision `name_sealed` was sealed for: 0 from the creation, + 1 per rename.
    pub name_rev: u32,
    /// Explicit rights (absent = inherit).
    pub rights: BTreeMap<MemberId, Rights>,
    /// Somebody who holds the current key lost READ: writes wait for a new epoch.
    pub needs_rekey: bool,
    /// Wrapped keys per epoch and recipient (for the recipient's current storage key).
    pub keys: BTreeMap<u32, BTreeMap<MemberId, Vec<u8>>>,
    /// Everybody who ever received the key of an epoch (also for a replaced storage key), and
    /// whoever made it (the folder's creator for epoch 0, the member that started a later
    /// epoch): the rekey rule looks here, and only holders may wrap an epoch's key.
    pub held: BTreeMap<u32, BTreeSet<MemberId>>,
    /// The key commitment of every epoch (`crypto::key_commitment`), from the entry that
    /// started it. Clients refuse an unwrapped key that does not match.
    pub commits: BTreeMap<u32, KeyCommit>,
    /// Who started each epoch: the creator for epoch 0, else the actor of the first
    /// `FolderKey` of that epoch.
    pub started_by: BTreeMap<u32, MemberId>,
    /// Who wrapped each key: (epoch, recipient) → actor of the newest wrap. Clients unwrap
    /// only keys wrapped by members they checked.
    pub wrapped_by: BTreeMap<(u32, MemberId), MemberId>,
    /// The seq of each member's last loss of READ on this folder (rights taken or inherited
    /// away, a demotion, a block, a removal).
    pub lost: BTreeMap<MemberId, u64>,
    /// The members that **count** in this folder, folded in log order: the creator from the
    /// creation; a member R once a different member W wraps it a key of a counting epoch
    /// while W counts (after R's last loss, as the fold is in order); any loss of READ takes
    /// R out. Self-wraps and relay roles never make anybody count. Clients hand keys on only
    /// to counting members and take keys only from counting wraps ([`super::trust`]).
    pub counting: BTreeSet<MemberId>,
    /// The epochs that count: the creation's, and every epoch whose starter counted when it
    /// started it.
    pub counted_epochs: BTreeSet<u32>,
    /// The newest wrap of (epoch, recipient) counts: its wrapper counted at the wrap and the
    /// epoch counts. (A later wrap of the same pair that does not count removes it.)
    pub counted_wraps: BTreeSet<(u32, MemberId)>,
    /// (epoch, member) → the seq of the newest counting way the member got that epoch's key
    /// (the creation, starting a counting epoch while counting, or a counting wrap). Objects
    /// count only from a key got this way after the writer's last loss
    /// ([`State::check_envelope`]).
    pub counted_keys: BTreeMap<(u32, MemberId), u64>,
}

impl Folder {
    /// Whether `member` got the key of `epoch` in a counting way ([`Folder::counted_keys`])
    /// later in the log than its last loss of READ here, if it had one.
    fn counted_key_since_loss(&self, epoch: u32, member: &MemberId) -> bool {
        let lost = self.lost.get(member);
        self.counted_keys
            .get(&(epoch, *member))
            .is_some_and(|at| lost.is_none_or(|l| at > l))
    }
}

/// An invitation as the log knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    /// Label.
    pub name: String,
    /// Expiry (unix seconds).
    pub expires: u64,
    /// Number of uses.
    pub uses: u32,
    /// Withdrawn by an Admin.
    pub withdrawn: bool,
}

/// How often a member may replace its storage key (seconds of entry time): once a day. The
/// first publication is free. Every replacement makes managers wrap the current keys again, so
/// unlimited rotations would let one member fill the log.
pub const STORAGE_KEY_INTERVAL: u64 = 24 * 60 * 60;

/// The fold of the log.
#[derive(Clone, Debug)]
pub struct State {
    relay: VerifyingKey,
    relay_fp: Hash,
    next_seq: u64,
    head: Hash,
    genesis: Option<Hash>,
    settings: Settings,
    members: BTreeMap<MemberId, Member>,
    folders: BTreeMap<FolderId, Folder>,
    invites: BTreeMap<InviteId, Invite>,
}

/// Checks a whole log as a client: links, both signatures and every rule. The result is the
/// state at the head. Pin [`State::genesis_hash`] on first contact.
pub fn verify_chain<'a>(
    relay: &VerifyingKey,
    entries: impl IntoIterator<Item = &'a Entry>,
) -> TeamResult<State> {
    let mut state = State::new(relay);
    for e in entries {
        state.apply(e, ApplyContext::CLIENT)?;
    }
    Ok(state)
}

/// [`verify_chain`] for a client that verified this relay's log before: the log must pass
/// through `pin` = the `(next_seq, head)` it reached then (and may extend it). A relay showing
/// a shortened log or a fork fails with [`TeamError::Rollback`]. Pin `(1, genesis hash)` on
/// first contact and the newest `(next_seq, head)` after every verification.
pub fn verify_chain_pinned<'a>(
    relay: &VerifyingKey,
    entries: impl IntoIterator<Item = &'a Entry>,
    pin: (u64, Hash),
) -> TeamResult<State> {
    let mut state = State::new(relay);
    let mut passed = pin.0 == 0 && pin.1 == state.head;
    for e in entries {
        state.apply(e, ApplyContext::CLIENT)?;
        if state.next_seq == pin.0 {
            if state.head != pin.1 {
                return Err(TeamError::Rollback);
            }
            passed = true;
        }
    }
    if passed {
        Ok(state)
    } else {
        Err(TeamError::Rollback)
    }
}

impl State {
    /// Whether this state is exactly at `pin` = `(next_seq, head)`.
    pub fn is_at(&self, pin: (u64, Hash)) -> bool {
        self.next_seq == pin.0 && self.head == pin.1
    }

    /// The empty state (no genesis yet) of the relay with this identity key.
    pub fn new(relay: &VerifyingKey) -> Self {
        Self {
            relay: relay.clone(),
            relay_fp: relay_fingerprint(relay),
            next_seq: 0,
            head: genesis_prev(relay),
            genesis: None,
            settings: Settings::default(),
            members: BTreeMap::new(),
            folders: BTreeMap::new(),
            invites: BTreeMap::new(),
        }
    }

    // ---- applying -------------------------------------------------------------------------

    /// Checks a proposal against the head and the rules without changing anything: the
    /// actor's signature, `seq`/`prev`, and the authorization. The relay calls this before it
    /// countersigns.
    pub fn check(&self, p: &Proposal, ctx: ApplyContext) -> TeamResult<()> {
        if p.seq != self.next_seq || p.prev != self.head {
            return Err(TeamError::BadLink);
        }
        p.verify_actor(&self.relay_fp)
            .map_err(|_| TeamError::BadSignature)?;
        self.authorize(&p.actor_id(), &p.action, p.time, ctx)
    }

    /// Applies a countersigned entry: relay signature, [`State::check`], then the change.
    /// On an error nothing changes.
    pub fn apply(&mut self, e: &Entry, ctx: ApplyContext) -> TeamResult<()> {
        e.verify_relay(&self.relay)
            .map_err(|_| TeamError::BadSignature)?;
        self.check(e, ctx)?;
        self.commit(e);
        Ok(())
    }

    /// The relay's path: checks the proposal, countersigns it with the relay identity and
    /// applies it (one signature check fewer than `check` + `apply`). Returns the entry to
    /// append to the log.
    pub fn accept(
        &mut self,
        p: Proposal,
        relay_identity: &SigningKey,
        ctx: ApplyContext,
    ) -> TeamResult<Entry> {
        self.check(&p, ctx)?;
        let e = p
            .countersign(relay_identity)
            .map_err(|_| TeamError::BadSignature)?;
        self.commit(&e);
        Ok(e)
    }

    fn commit(&mut self, e: &Entry) {
        let actor = e.actor_id();
        self.mutate(&actor, &e.actor, &e.action, e.seq, e.time);
        if let Some(m) = self.members.get_mut(&actor) {
            m.public.get_or_insert_with(|| e.actor.clone());
        }
        let hash = e.hash();
        if e.seq == 0 {
            self.genesis = Some(hash);
        }
        self.head = hash;
        self.next_seq += 1;
    }

    fn active_admins(&self) -> usize {
        self.members
            .values()
            .filter(|m| m.status == Status::Active && m.role == Role::Admin)
            .count()
    }

    fn is_last_admin(&self, member: &MemberId) -> bool {
        self.members.get(member).is_some_and(|m| {
            m.status == Status::Active && m.role == Role::Admin && self.active_admins() == 1
        })
    }

    fn depth(&self, folder: &FolderId) -> usize {
        let mut depth = 0;
        let mut at = Some(*folder);
        while let Some(f) = at {
            depth += 1;
            at = self.folders.get(&f).and_then(|f| f.parent);
            if depth > MAX_DEPTH + 1 {
                break;
            }
        }
        depth
    }

    /// The pure authorization of `action` by `actor` (nothing changes).
    fn authorize(
        &self,
        actor: &MemberId,
        action: &Action,
        time: u64,
        ctx: ApplyContext,
    ) -> TeamResult<()> {
        use TeamError::*;
        let first = self.next_seq == 0;
        match action {
            Action::Genesis { .. } => {
                if !first {
                    return Err(Genesis);
                }
                return if ctx.relay_authorized {
                    Ok(())
                } else {
                    Err(NeedsCode)
                };
            }
            _ if first => return Err(Genesis),
            Action::AdminByCode => {
                if !ctx.relay_authorized {
                    return Err(NeedsCode);
                }
                return match self.members.get(actor).map(|m| (m.status, m.role)) {
                    Some((Status::Active, Role::Admin)) => Err(NoChange),
                    Some((Status::Blocked | Status::Removed, _)) => Err(NotActive),
                    _ if !self.members.contains_key(actor) && self.members.len() >= MAX_MEMBERS => {
                        Err(Limit)
                    }
                    _ => Ok(()),
                };
            }
            _ => {}
        }
        let me = self.members.get(actor).ok_or(NotActive)?;
        if me.status != Status::Active {
            return Err(NotActive);
        }
        let admin = me.role == Role::Admin;
        let need_admin = || if admin { Ok(()) } else { Err(NotAuthorized) };
        let target = |m: &MemberId| -> TeamResult<&Member> {
            match self.members.get(m) {
                Some(t) if t.status != Status::Removed => Ok(t),
                _ => Err(UnknownMember),
            }
        };
        match action {
            // Handled (and returned) above.
            Action::Genesis { .. } | Action::AdminByCode => Err(Invalid),
            Action::Approve { member, name } => {
                if !self.can_approve(actor) {
                    return Err(NotAuthorized);
                }
                if !valid_name(name) {
                    return Err(Invalid);
                }
                if self.members.contains_key(member) {
                    return Err(MemberExists);
                }
                if self.members.len() >= MAX_MEMBERS {
                    return Err(Limit);
                }
                Ok(())
            }
            Action::SetRole { member, role } => {
                need_admin()?;
                let t = target(member)?;
                if t.role == *role {
                    return Err(NoChange);
                }
                if *role != Role::Admin && self.is_last_admin(member) {
                    return Err(LastAdmin);
                }
                Ok(())
            }
            Action::Block { member } | Action::Unblock { member } => {
                let t = target(member)?;
                let allowed = admin || (me.role == Role::Approver && t.role == Role::Member);
                if !allowed {
                    return Err(NotAuthorized);
                }
                let block = matches!(action, Action::Block { .. });
                match (block, t.status) {
                    (true, Status::Active) if self.is_last_admin(member) => Err(LastAdmin),
                    (true, Status::Active) | (false, Status::Blocked) => Ok(()),
                    _ => Err(NoChange),
                }
            }
            Action::Remove { member } => {
                need_admin()?;
                target(member)?;
                if self.is_last_admin(member) {
                    return Err(LastAdmin);
                }
                Ok(())
            }
            Action::SetFeatures { member, features } => {
                need_admin()?;
                match member {
                    None if features.is_none() => Err(Invalid),
                    None => Ok(()),
                    Some(m) => target(m).map(|_| ()),
                }
            }
            Action::SetSettings { .. } => need_admin(),
            Action::Invite { id, name, .. } => {
                need_admin()?;
                if !valid_name(name) {
                    return Err(Invalid);
                }
                if self.invites.contains_key(id) {
                    return Err(BadInvite);
                }
                Ok(())
            }
            Action::Withdraw { id } => {
                need_admin()?;
                match self.invites.get(id) {
                    Some(i) if !i.withdrawn => Ok(()),
                    _ => Err(BadInvite),
                }
            }
            Action::StorageKey { kem_public } => {
                if me.storage_key.as_ref() == Some(kem_public) {
                    return Err(NoChange);
                }
                // A replacement at most once a day (by entry time; the first one is free).
                if me.storage_key.is_some()
                    && me
                        .storage_key_time
                        .is_some_and(|t| time < t.saturating_add(STORAGE_KEY_INTERVAL))
                {
                    return Err(Limit);
                }
                Ok(())
            }
            Action::Bind { sig } => {
                if me.storage_key.is_none() {
                    return Err(Invalid);
                }
                if me.binding.as_ref() == Some(sig) {
                    return Err(NoChange);
                }
                Ok(())
            }
            Action::Folder {
                id,
                parent,
                epoch,
                name_rev,
                name_sealed,
                commit,
            } => {
                if name_sealed.len() != SEALED_NAME_LEN {
                    return Err(Invalid);
                }
                if let Some(existing) = self.folders.get(id) {
                    // Rename: same parent, MANAGE on the folder, sealed with the current key
                    // (never with one a former reader still holds) for the next revision of
                    // the name, and no key commitment (epoch 0's is in the log).
                    if existing.parent != *parent {
                        return Err(FolderExists);
                    }
                    if commit.is_some() {
                        return Err(Invalid);
                    }
                    // Only a member that holds a genuine key renames: it counts here and got
                    // the current key in a counting way since its last loss of READ (as a
                    // writer of objects must). A manager nobody confirmed here (an admin by
                    // code) holds no key; it could only put an older sealed name back.
                    if !self.effective_rights(actor, id).contains(Rights::MANAGE)
                        || !existing.counting.contains(actor)
                        || !existing.counted_key_since_loss(existing.epoch, actor)
                    {
                        return Err(NotAuthorized);
                    }
                    if existing.needs_rekey {
                        return Err(NeedsRekey);
                    }
                    if *epoch != existing.epoch {
                        return Err(BadEpoch);
                    }
                    // The revision is part of the name's key and AAD: one sealed for an
                    // earlier place in the history no longer opens.
                    if Some(*name_rev) != existing.name_rev.checked_add(1) {
                        return Err(Invalid);
                    }
                    return Ok(());
                }
                if *epoch != 0 {
                    return Err(BadEpoch);
                }
                if *name_rev != 0 {
                    return Err(Invalid);
                }
                // The creation commits to the key of epoch 0.
                if commit.is_none() {
                    return Err(Invalid);
                }
                if self.folders.len() >= MAX_FOLDERS {
                    return Err(Limit);
                }
                match parent {
                    None => need_admin(),
                    Some(p) => {
                        if !self.folders.contains_key(p) {
                            return Err(UnknownFolder);
                        }
                        // A subfolder is part of its parent for the parent's readers: only a
                        // creator that counts in the parent (a counting member confirmed it
                        // there) makes one. Otherwise a manager nobody confirmed there (an
                        // admin by code) would hold the key of a folder inside someone else's.
                        if !self.effective_rights(actor, p).contains(Rights::MANAGE)
                            || !self.counts(p, actor)
                        {
                            return Err(NotAuthorized);
                        }
                        if self.depth(p) >= MAX_DEPTH {
                            return Err(Limit);
                        }
                        Ok(())
                    }
                }
            }
            Action::Rights {
                folder,
                member,
                rights,
            } => {
                let f = self.folders.get(folder).ok_or(UnknownFolder)?;
                if !self
                    .effective_rights(actor, folder)
                    .contains(Rights::MANAGE)
                {
                    return Err(NotAuthorized);
                }
                let t = target(member)?;
                if f.rights.get(member).copied() == *rights {
                    return Err(NoChange);
                }
                // Nobody but an Admin changes the rights of someone who manages this folder
                // already (effective MANAGE on the folder itself, explicit or inherited): no
                // locking out of peers (co-managers of the same folder) or superiors.
                // Lowering one's own rights is always allowed.
                if !admin && member != actor {
                    let held = if t.role == Role::Admin {
                        Rights::MANAGE
                    } else {
                        self.path_rights(member, folder, None)
                    };
                    if held.contains(Rights::MANAGE) {
                        return Err(NotAuthorized);
                    }
                }
                // Nobody grants more than they hold: on every folder of the subtree, whatever
                // the member's explicit rights gain must be held by the actor there. (Explicit
                // rights regardless of the member's status and role: they apply again once a
                // blocked member is unblocked or an Admin demoted.)
                for sub in self.subtree(folder) {
                    let before = self.path_rights(member, &sub, None);
                    let after = self.path_rights(member, &sub, Some((folder, *rights)));
                    let gained = after.minus(before);
                    if !self.effective_rights(actor, &sub).contains(gained) {
                        return Err(NotAuthorized);
                    }
                }
                Ok(())
            }
            Action::FolderKey {
                folder,
                epoch,
                recipient,
                wrapped,
                commit,
            } => {
                if wrapped.len() != WRAPPED_KEY_LEN {
                    return Err(Invalid);
                }
                let f = self.folders.get(folder).ok_or(UnknownFolder)?;
                if !self
                    .effective_rights(actor, folder)
                    .contains(Rights::MANAGE)
                {
                    return Err(NotAuthorized);
                }
                if *epoch > f.epoch.saturating_add(1) {
                    return Err(BadEpoch);
                }
                // The entry that starts an epoch commits to its key; every other wrap does not
                // (the epoch's commitment is in the log), and only a holder of the epoch's key
                // wraps it (it cannot hand out what it does not hold).
                if *epoch > f.epoch {
                    if commit.is_none() {
                        return Err(Invalid);
                    }
                } else {
                    if commit.is_some() {
                        return Err(Invalid);
                    }
                    if !f.held.get(epoch).is_some_and(|h| h.contains(actor)) {
                        return Err(NotAuthorized);
                    }
                }
                if f.keys.get(epoch).is_some_and(|k| k.contains_key(recipient)) {
                    return Err(NoChange);
                }
                let r = self.members.get(recipient).ok_or(BadRecipient)?;
                if r.status != Status::Active
                    || r.storage_key.is_none()
                    || !self
                        .effective_rights(recipient, folder)
                        .contains(Rights::READ)
                {
                    return Err(BadRecipient);
                }
                Ok(())
            }
        }
    }

    /// The change of an authorized action (cannot fail).
    fn mutate(
        &mut self,
        actor: &MemberId,
        actor_key: &VerifyingKey,
        action: &Action,
        seq: u64,
        time: u64,
    ) {
        let new_member = |role, name: &str| Member {
            role,
            status: Status::Active,
            name: name.to_string(),
            features: None,
            public: None,
            storage_key: None,
            storage_key_time: None,
            since: seq,
            admin_by_code: None,
            binding: None,
        };
        // Who might lose READ (checked for rekeying afterwards), and where it reads now.
        let mut affected: Option<MemberId> = None;
        let reading: Vec<FolderId> = match action {
            Action::SetRole { member, .. }
            | Action::Block { member }
            | Action::Remove { member }
            | Action::Rights { member, .. } => self.readable(member),
            _ => Vec::new(),
        };
        match action {
            Action::Genesis { settings } => {
                self.settings = *settings;
                self.members.insert(*actor, new_member(Role::Admin, ""));
            }
            Action::AdminByCode => {
                let m = self
                    .members
                    .entry(*actor)
                    .or_insert_with(|| new_member(Role::Admin, ""));
                m.role = Role::Admin;
                m.status = Status::Active;
                m.admin_by_code = Some(seq);
            }
            Action::Approve { member, name } => {
                self.members.insert(*member, new_member(Role::Member, name));
            }
            Action::SetRole { member, role } => {
                if let Some(m) = self.members.get_mut(member) {
                    m.role = *role;
                }
                affected = Some(*member);
            }
            Action::Block { member } => {
                if let Some(m) = self.members.get_mut(member) {
                    m.status = Status::Blocked;
                }
                affected = Some(*member);
            }
            Action::Unblock { member } => {
                if let Some(m) = self.members.get_mut(member) {
                    m.status = Status::Active;
                }
            }
            Action::Remove { member } => {
                if let Some(m) = self.members.get_mut(member) {
                    m.status = Status::Removed;
                }
                affected = Some(*member);
            }
            Action::SetFeatures { member, features } => match member {
                None => {
                    if let Some(f) = features {
                        self.settings.default_features = *f;
                    }
                }
                Some(m) => {
                    if let Some(m) = self.members.get_mut(m) {
                        m.features = *features;
                    }
                }
            },
            Action::SetSettings { settings } => self.settings = *settings,
            Action::Invite {
                id,
                name,
                expires,
                uses,
            } => {
                self.invites.insert(
                    *id,
                    Invite {
                        name: name.clone(),
                        expires: *expires,
                        uses: *uses,
                        withdrawn: false,
                    },
                );
            }
            Action::Withdraw { id } => {
                if let Some(i) = self.invites.get_mut(id) {
                    i.withdrawn = true;
                }
            }
            Action::StorageKey { kem_public } => {
                if let Some(m) = self.members.get_mut(actor) {
                    m.storage_key = Some(kem_public.clone());
                    m.storage_key_time = Some(time);
                    m.public = Some(actor_key.clone());
                }
                // Keys wrapped for the previous storage key are of no use any more: the member
                // shows up in `missing_keys` again. (`held` keeps them for the rekey rule.)
                for f in self.folders.values_mut() {
                    for holders in f.keys.values_mut() {
                        holders.remove(actor);
                    }
                }
            }
            Action::Folder {
                id,
                parent,
                epoch,
                name_rev,
                name_sealed,
                commit,
            } => match self.folders.get_mut(id) {
                Some(f) => {
                    f.name_sealed = name_sealed.clone();
                    f.name_epoch = *epoch;
                    f.name_rev = *name_rev;
                }
                None => {
                    self.folders.insert(
                        *id,
                        Folder {
                            parent: *parent,
                            epoch: *epoch,
                            name_sealed: name_sealed.clone(),
                            name_epoch: *epoch,
                            name_rev: *name_rev,
                            rights: BTreeMap::new(),
                            needs_rekey: false,
                            keys: BTreeMap::new(),
                            // The creator made the key of epoch 0.
                            held: BTreeMap::from([(*epoch, BTreeSet::from([*actor]))]),
                            commits: commit.iter().map(|c| (*epoch, *c)).collect(),
                            started_by: BTreeMap::from([(*epoch, *actor)]),
                            wrapped_by: BTreeMap::new(),
                            lost: BTreeMap::new(),
                            // Whoever creates a folder makes its key and counts in it.
                            counting: BTreeSet::from([*actor]),
                            counted_epochs: BTreeSet::from([*epoch]),
                            counted_wraps: BTreeSet::new(),
                            counted_keys: BTreeMap::from([((*epoch, *actor), seq)]),
                        },
                    );
                }
            },
            Action::Rights {
                folder,
                member,
                rights,
            } => {
                if let Some(f) = self.folders.get_mut(folder) {
                    match rights {
                        Some(r) => f.rights.insert(*member, *r),
                        None => f.rights.remove(member),
                    };
                }
                affected = Some(*member);
            }
            Action::FolderKey {
                folder,
                epoch,
                recipient,
                wrapped,
                commit,
            } => {
                if let Some(f) = self.folders.get_mut(folder) {
                    // Whether the wrapper counts here before this entry.
                    let counts = f.counting.contains(actor);
                    if *epoch > f.epoch {
                        f.epoch = *epoch;
                        f.needs_rekey = false;
                        // Whoever starts an epoch made its key.
                        f.held.entry(*epoch).or_default().insert(*actor);
                        if let Some(c) = commit {
                            f.commits.insert(*epoch, *c);
                        }
                        f.started_by.insert(*epoch, *actor);
                        // An epoch counts only if its starter counts when it starts it.
                        if counts {
                            f.counted_epochs.insert(*epoch);
                            f.counted_keys.insert((*epoch, *actor), seq);
                        }
                    }
                    f.wrapped_by.insert((*epoch, *recipient), *actor);
                    if counts && f.counted_epochs.contains(epoch) {
                        f.counted_wraps.insert((*epoch, *recipient));
                        f.counted_keys.insert((*epoch, *recipient), seq);
                        // A self-wrap changes nothing: the wrapper counts already.
                        f.counting.insert(*recipient);
                    } else {
                        f.counted_wraps.remove(&(*epoch, *recipient));
                    }
                    f.keys
                        .entry(*epoch)
                        .or_default()
                        .insert(*recipient, wrapped.clone());
                    f.held.entry(*epoch).or_default().insert(*recipient);
                }
            }
            Action::Bind { sig } => {
                if let Some(m) = self.members.get_mut(actor) {
                    m.binding = Some(sig.clone());
                }
            }
        }
        if let Some(m) = affected {
            // A loss of READ – where the member read or counted before – is on record and
            // takes it out of the counting members.
            let lost: Vec<FolderId> = self
                .folders
                .iter()
                .filter(|(id, f)| {
                    (reading.contains(id) || f.counting.contains(&m))
                        && !self.effective_rights(&m, id).contains(Rights::READ)
                })
                .map(|(id, _)| *id)
                .collect();
            for id in lost {
                if let Some(f) = self.folders.get_mut(&id) {
                    f.lost.insert(m, seq);
                    f.counting.remove(&m);
                }
            }
            self.flag_rekey(&m);
        }
    }

    /// The folders `member` reads now.
    fn readable(&self, member: &MemberId) -> Vec<FolderId> {
        self.folders
            .keys()
            .filter(|id| self.effective_rights(member, id).contains(Rights::READ))
            .copied()
            .collect()
    }

    /// The rekey rule: every folder whose *current* key `member` holds but which it can no
    /// longer read needs a new epoch before the next write. (A member that lost READ but never
    /// held the current key cannot read new objects anyway.)
    fn flag_rekey(&mut self, member: &MemberId) {
        let lost: Vec<FolderId> = self
            .folders
            .iter()
            .filter(|(id, f)| {
                f.held
                    .get(&f.epoch)
                    .is_some_and(|holders| holders.contains(member))
                    && !self.effective_rights(member, id).contains(Rights::READ)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in lost {
            if let Some(f) = self.folders.get_mut(&id) {
                f.needs_rekey = true;
            }
        }
    }

    // ---- queries --------------------------------------------------------------------------

    /// Whether the team exists (genesis applied). Before it, the relay works as in 2.2.
    pub fn is_active(&self) -> bool {
        self.genesis.is_some()
    }

    /// Hash of entry 0 (what clients pin per relay).
    pub fn genesis_hash(&self) -> Option<Hash> {
        self.genesis
    }

    /// seq of the next entry.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Hash of the last entry ([`genesis_prev`] before genesis): the next entry's `prev`.
    pub fn head(&self) -> Hash {
        self.head
    }

    /// The relay fingerprint used in signatures and key derivation.
    pub fn relay_fp(&self) -> &Hash {
        &self.relay_fp
    }

    /// The relay identity key.
    pub fn relay_key(&self) -> &VerifyingKey {
        &self.relay
    }

    /// The settings.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Every member the log knows (also Blocked and Removed).
    pub fn members(&self) -> &BTreeMap<MemberId, Member> {
        &self.members
    }

    /// One member.
    pub fn member(&self, member: &MemberId) -> Option<&Member> {
        self.members.get(member)
    }

    /// Every folder.
    pub fn folders(&self) -> &BTreeMap<FolderId, Folder> {
        &self.folders
    }

    /// One folder.
    pub fn folder(&self, folder: &FolderId) -> Option<&Folder> {
        self.folders.get(folder)
    }

    /// The children of a folder (`None` = the root folders), in id order.
    pub fn children(&self, parent: Option<&FolderId>) -> Vec<FolderId> {
        self.folders
            .iter()
            .filter(|(_, f)| f.parent.as_ref() == parent)
            .map(|(id, _)| *id)
            .collect()
    }

    /// The folder and every folder below it (the folder first, then in id order).
    pub fn subtree(&self, folder: &FolderId) -> Vec<FolderId> {
        if !self.folders.contains_key(folder) {
            return Vec::new();
        }
        let below = |mut at: Option<FolderId>| {
            for _ in 0..=MAX_DEPTH {
                match at {
                    Some(id) if id == *folder => return true,
                    Some(id) => at = self.folders.get(&id).and_then(|f| f.parent),
                    None => return false,
                }
            }
            false
        };
        let mut out = vec![*folder];
        out.extend(
            self.folders
                .iter()
                .filter(|(id, f)| *id != folder && below(f.parent))
                .map(|(id, _)| *id),
        );
        out
    }

    /// The invitations the log recorded.
    pub fn invites(&self) -> &BTreeMap<InviteId, Invite> {
        &self.invites
    }

    /// A member's role (also for Blocked members; `None` for unknown and removed ones).
    pub fn role_of(&self, member: &MemberId) -> Option<Role> {
        self.members
            .get(member)
            .filter(|m| m.status != Status::Removed)
            .map(|m| m.role)
    }

    /// A member's status (`None` = not a member: unknown or still waiting).
    pub fn status_of(&self, member: &MemberId) -> Option<Status> {
        self.members.get(member).map(|m| m.status)
    }

    /// A member's features: Admins all, non-Active members none, else the override or the
    /// default.
    pub fn features_of(&self, member: &MemberId) -> Features {
        match self.members.get(member) {
            Some(m) if m.status == Status::Active => {
                if m.role == Role::Admin {
                    Features::ALL
                } else {
                    m.features.unwrap_or(self.settings.default_features)
                }
            }
            _ => Features::NONE,
        }
    }

    /// Whether a member may approve waiting devices.
    pub fn can_approve(&self, member: &MemberId) -> bool {
        self.members.get(member).is_some_and(|m| {
            m.status == Status::Active
                && (m.role != Role::Member || self.settings.members_can_approve)
        })
    }

    /// Effective rights: Admin → all; not Active → none; else the explicit entry of the nearest
    /// folder on the path from `folder` up to its root that has one; none without any.
    pub fn effective_rights(&self, member: &MemberId, folder: &FolderId) -> Rights {
        match self.members.get(member) {
            Some(m) if m.status == Status::Active => {
                if m.role == Role::Admin {
                    return if self.folders.contains_key(folder) {
                        Rights::MANAGE
                    } else {
                        Rights::NONE
                    };
                }
            }
            _ => return Rights::NONE,
        }
        self.path_rights(member, folder, None)
    }

    /// The explicit rights of the nearest folder on the path up that has an entry for
    /// `member` (status and role not considered), optionally as if `assume.0` had `assume.1`.
    fn path_rights(
        &self,
        member: &MemberId,
        folder: &FolderId,
        assume: Option<(&FolderId, Option<Rights>)>,
    ) -> Rights {
        let mut at = Some(*folder);
        let mut steps = 0;
        while let Some(id) = at {
            let Some(f) = self.folders.get(&id) else {
                return Rights::NONE;
            };
            let explicit = match assume {
                Some((a, r)) if *a == id => r,
                _ => f.rights.get(member).copied(),
            };
            if let Some(r) = explicit {
                return r;
            }
            at = f.parent;
            steps += 1;
            if steps > MAX_DEPTH {
                break;
            }
        }
        Rights::NONE
    }

    /// Whether writes to the folder wait for a rekey.
    pub fn needs_rekey(&self, folder: &FolderId) -> bool {
        self.folders.get(folder).is_some_and(|f| f.needs_rekey)
    }

    /// The folder's current key epoch.
    pub fn current_epoch(&self, folder: &FolderId) -> Option<u32> {
        self.folders.get(folder).map(|f| f.epoch)
    }

    /// Every Active member with READ on the folder (the recipients of a new key).
    pub fn readers_of(&self, folder: &FolderId) -> Vec<MemberId> {
        self.members
            .keys()
            .filter(|m| self.effective_rights(m, folder).contains(Rights::READ))
            .copied()
            .collect()
    }

    /// Readers of the folder that hold no key of the current epoch yet (they wait for a
    /// `FolderKey`), only those with a storage key, and never Admins made by an admin code
    /// (whoever holds the relay's admin code – possibly its operator – must not get folder
    /// keys automatically; a person decides, and wraps for them explicitly).
    pub fn missing_keys(&self, folder: &FolderId) -> Vec<MemberId> {
        let Some(f) = self.folders.get(folder) else {
            return Vec::new();
        };
        let holders = f.keys.get(&f.epoch);
        self.readers_of(folder)
            .into_iter()
            .filter(|m| {
                self.members
                    .get(m)
                    .is_some_and(|m| m.storage_key.is_some() && m.admin_by_code.is_none())
                    && !holders.is_some_and(|h| h.contains_key(m))
            })
            .collect()
    }

    /// Who started the folder's `epoch` (see [`Folder::started_by`]).
    pub fn epoch_starter(&self, folder: &FolderId, epoch: u32) -> Option<&MemberId> {
        self.folders.get(folder)?.started_by.get(&epoch)
    }

    /// Who wrapped the key of `epoch` that `recipient` holds now (see [`Folder::wrapped_by`]).
    pub fn wrapper_of(
        &self,
        folder: &FolderId,
        epoch: u32,
        recipient: &MemberId,
    ) -> Option<&MemberId> {
        let f = self.folders.get(folder)?;
        f.keys.get(&epoch)?.get(recipient)?;
        f.wrapped_by.get(&(epoch, *recipient))
    }

    /// Whether `member` counts in the folder now (see [`Folder::counting`]).
    pub fn counts(&self, folder: &FolderId, member: &MemberId) -> bool {
        self.folders
            .get(folder)
            .is_some_and(|f| f.counting.contains(member))
    }

    /// The wrapper of the newest wrap of `epoch` for `recipient` if that wrap counts (see
    /// [`Folder::counted_wraps`]): its wrapper counted at the wrap and the epoch counts. Also
    /// after a new storage key of the recipient (the wrap itself is history).
    pub fn counted_wrapper(
        &self,
        folder: &FolderId,
        epoch: u32,
        recipient: &MemberId,
    ) -> Option<&MemberId> {
        let f = self.folders.get(folder)?;
        if !f.counted_wraps.contains(&(epoch, *recipient)) {
            return None;
        }
        f.wrapped_by.get(&(epoch, *recipient))
    }

    /// Whether `member` ever received the key of `epoch` (also for a replaced storage key).
    pub fn held(&self, folder: &FolderId, epoch: u32, member: &MemberId) -> bool {
        self.folders
            .get(folder)
            .and_then(|f| f.held.get(&epoch))
            .is_some_and(|h| h.contains(member))
    }

    /// A member's published storage key.
    pub fn storage_key_of(&self, member: &MemberId) -> Option<&KemPublicKey> {
        self.members.get(member)?.storage_key.as_ref()
    }

    /// A member's public access key (known once it signed an entry): checks its envelopes.
    pub fn member_key(&self, member: &MemberId) -> Option<&VerifyingKey> {
        self.members.get(member)?.public.as_ref()
    }

    /// The folder key of `epoch` wrapped for `member`.
    pub fn wrapped_key(&self, folder: &FolderId, epoch: u32, member: &MemberId) -> Option<&[u8]> {
        self.folders
            .get(folder)?
            .keys
            .get(&epoch)?
            .get(member)
            .map(Vec::as_slice)
    }

    /// The key commitment of a folder's epoch (from the entry that started it).
    pub fn key_commit(&self, folder: &FolderId, epoch: u32) -> Option<&KeyCommit> {
        self.folders.get(folder)?.commits.get(&epoch)
    }

    /// The epochs of a folder for which `member` holds a key.
    pub fn epochs_of(&self, folder: &FolderId, member: &MemberId) -> BTreeSet<u32> {
        self.folders
            .get(folder)
            .map(|f| {
                f.keys
                    .iter()
                    .filter(|(_, h)| h.contains_key(member))
                    .map(|(e, _)| *e)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether `member` may store an object sealed with the key of `epoch` in the folder now:
    /// Active, WRITE, SHARE_STORAGE, no rekey pending, and `epoch` the current one (a writer
    /// with a stale log would otherwise seal with a key a removed member holds). The relay's
    /// check for `Put`; also the client's before it writes.
    pub fn may_write(&self, member: &MemberId, folder: &FolderId, epoch: u32) -> TeamResult<()> {
        if self.status_of(member) != Some(Status::Active) {
            return Err(TeamError::NotActive);
        }
        if !self.folders.contains_key(folder) {
            return Err(TeamError::UnknownFolder);
        }
        if !self
            .effective_rights(member, folder)
            .contains(Rights::WRITE)
            || !self.features_of(member).contains(Features::SHARE_STORAGE)
        {
            return Err(TeamError::NotAuthorized);
        }
        if self.needs_rekey(folder) {
            return Err(TeamError::NeedsRekey);
        }
        if self.current_epoch(folder) != Some(epoch) {
            return Err(TeamError::BadEpoch);
        }
        Ok(())
    }

    /// A client's check of an envelope it received, before it opens it: the folder exists,
    /// the writer is an Active member with WRITE now, the epoch is not in the future and the
    /// writer counts at that epoch: it got the epoch's key in a counting way (see
    /// [`Folder::counted_keys`]) later in the log than its last loss of READ on the folder,
    /// if it had one. Returns the writer's public access key for
    /// [`super::crypto::Envelope::open`]. Objects of writers who lost access since fail here
    /// (show them as unverified): a removed or blocked member still holds old keys and could
    /// otherwise, with a colluding relay (and an Unblock), slip in objects under an old epoch.
    pub fn check_envelope(&self, env: &super::crypto::Envelope) -> TeamResult<&VerifyingKey> {
        let f = self
            .folders
            .get(&env.folder)
            .ok_or(TeamError::UnknownFolder)?;
        if self.status_of(&env.writer) != Some(Status::Active) {
            return Err(TeamError::NotActive);
        }
        if !self
            .effective_rights(&env.writer, &env.folder)
            .contains(Rights::WRITE)
        {
            return Err(TeamError::NotAuthorized);
        }
        if env.epoch > f.epoch {
            return Err(TeamError::BadEpoch);
        }
        // The writer counts at its write epoch: it got that epoch's key in a counting way
        // (`Folder::counted_keys`), later than its last loss of READ here. A writer that lost
        // access since (a block undone by an Unblock, rights taken and given back) or that
        // holds the key only from an epoch it or another non-counting member started (the
        // operator, a member never confirmed here) wrote outside its access.
        if !f.counted_key_since_loss(env.epoch, &env.writer) {
            return Err(TeamError::BadEpoch);
        }
        self.member_key(&env.writer).ok_or(TeamError::UnknownMember)
    }

    /// Whether `member` may list and fetch objects of the folder.
    pub fn may_read(&self, member: &MemberId, folder: &FolderId) -> TeamResult<()> {
        if self.status_of(member) != Some(Status::Active) {
            return Err(TeamError::NotActive);
        }
        if !self.folders.contains_key(folder) {
            return Err(TeamError::UnknownFolder);
        }
        if !self.effective_rights(member, folder).contains(Rights::READ) {
            return Err(TeamError::NotAuthorized);
        }
        Ok(())
    }
}
