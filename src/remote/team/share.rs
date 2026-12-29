// SPDX-License-Identifier: GPL-3.0-or-later
//! Sharing over a relay (the team library source "Relay"): folders, rights, folder keys and
//! the end-to-end encrypted objects, on top of the verified team log of `ledger.rs`.
//!
//! - **Folders** are created with a fresh folder key (epoch 0) and their name sealed with it
//!   (`seal_name`); the key is then wrapped for every current reader with a published storage
//!   key (`FolderKey` entries), this device first.
//! - **Trust, not roles** ([`super::trust`]): keys go only to, are taken only from, and objects
//!   count only of members in this device's trust set (itself, members bound to its paired
//!   Own/Trusted devices, members confirmed by those). The relay's roles never count.
//! - **New readers** get the key (and the older epochs' keys this device holds, so they can
//!   read older objects) only after a person clicks "Confirm device" on the "new device with
//!   access" notice ([`Op::Confirm`]): that appends a `Vouch` when needed, then the wraps.
//!   Nothing is wrapped for a new recipient automatically.
//! - **Rekey**: when a reader that held the key lost READ, the log marks the folder; a writer
//!   who manages it makes a new key (epoch + 1) before it writes – for itself and the trusted
//!   readers confirmed in the folder since their last loss of access, nobody new. An epoch
//!   started by a member outside the trust set is never written with: a manager rekeys first,
//!   others get a clear problem.
//! - **Objects** are sealed with the current epoch's key (`Envelope::seal`); every received
//!   envelope passes `State::check_envelope` before `Envelope::open`. A `Conflict` never
//!   overwrites: this device's version is stored as a new object "<name> (conflict …)".
//! - Unwrapped folder keys live in memory only ([`Keys`]); the storage key's seed stays in the
//!   keyring (`keys.rs`); envelopes are cached as received ([`super::cache`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use patina_link::team::trust::storage_key_hash;

use patina_link::kem::KemSecretKey;
use patina_link::team::crypto::{self, Envelope, FolderKey, Kind, Plaintext};
use patina_link::team::wire::{Membership, ObjectInfo, Reply, ReplyError, Request};
use patina_link::team::{
    valid_name, Action, ApplyContext, Features, FolderId, MemberId, ObjectId, Proposal, Rights,
    Role, State, Status, TeamError,
};
use zeroize::Zeroizing;

use super::cache::{self, Objects};
use super::ledger::{self, Context, Problem, Slot};
use super::transport::Transport;
use super::trust::{new_devices, Anchors, NewDevice, Trust, TrustSet};
use crate::i18n::{fill, tr};
use crate::remote::paths::client::LinkError;

/// The unwrapped folder keys of one relay, per (folder, epoch): in memory only.
pub type Keys = BTreeMap<(FolderId, u32), FolderKey>;

/// The most list pages fetched per folder (2048 objects each).
const MAX_LIST_PAGES: usize = 16;

/// A body that is never printed by `Debug`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Body(pub Zeroizing<Vec<u8>>);

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Body({} bytes)", self.0.len())
    }
}

/// What a sharing job does (after syncing the log).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// Only sync: the log, the keys for new readers, the objects.
    Sync,
    /// A root folder (`parent: None`, Admins) or a subfolder (MANAGE on the parent).
    CreateFolder {
        parent: Option<FolderId>,
        name: String,
    },
    /// Sets (`None`: back to inheriting) a member's rights on a folder.
    Rights {
        folder: FolderId,
        member: MemberId,
        rights: Option<Rights>,
    },
    /// "Confirm device" on the "new device with access" notice: `member` (which must be in this
    /// device's trust set) gets a `Vouch` when needed, then the current and older keys of
    /// `folder` and of every subfolder where it reads and this device manages.
    Confirm { folder: FolderId, member: MemberId },
    /// Stores an object: new (`base: None`) or a new version of `(object, version)`.
    Put {
        folder: FolderId,
        base: Option<(ObjectId, u64)>,
        kind: Kind,
        name: String,
        body: Body,
    },
    /// Deletes an object if it still has `base_version`.
    Delete {
        folder: FolderId,
        object: ObjectId,
        base_version: u64,
    },
}

/// Why a sharing step failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareError {
    /// The log, the connection or the relay (see [`Problem`]).
    Team(Problem),
    /// This device holds no key for the folder (yet).
    NoKey,
    /// The key wrapped for this device does not match its epoch's commitment in the log: it
    /// is not used (a manager or the relay handed over a different key).
    BadKey,
    /// The folder waits for a new key and this device does not manage it.
    NeedsManager,
    /// Encrypting failed (no randomness, a name or body over the limits).
    Crypto,
    /// A folder name that is not one.
    BadName,
    /// This device is no Active member with sharing at the relay.
    NoSharing,
    /// The object changed meanwhile (a delete of an older version).
    Changed,
    /// "Confirm device" for a member this device does not trust end to end.
    Unconfirmed,
    /// The folder's current epoch was started by a member outside the trust set and this
    /// device does not manage the folder.
    UntrustedEpoch,
}

impl From<Problem> for ShareError {
    fn from(p: Problem) -> Self {
        ShareError::Team(p)
    }
}

impl From<LinkError> for ShareError {
    fn from(e: LinkError) -> Self {
        ShareError::Team(Problem::Link(e))
    }
}

impl ShareError {
    /// For the page (translated).
    pub fn message(&self) -> String {
        match self {
            ShareError::Team(Problem::Refused(ReplyError::TooLarge)) => {
                tr("Too large for the relay.").to_owned()
            }
            ShareError::Team(Problem::Refused(ReplyError::QuotaExceeded)) => {
                tr("The relay's storage is full.").to_owned()
            }
            ShareError::Team(p) => p.message(),
            ShareError::NoKey => tr("This device has no key for this folder yet: somebody who manages the folder has to confirm this device.").to_owned(),
            ShareError::BadKey => tr("The folder key handed to this device does not match the key recorded in the log, so it was not used. To fix it, somebody who manages the folder takes this device's access away and grants it again (that renews the key).").to_owned(),
            ShareError::NeedsManager => tr("A member lost access to this folder: somebody who manages it has to renew its key before anything can be written.").to_owned(),
            ShareError::Crypto => tr("Encrypting failed (too large?).").to_owned(),
            ShareError::BadName => tr("A name has 1 to 64 characters and no control or invisible formatting characters.").to_owned(),
            ShareError::NoSharing => tr("This device is no active member with sharing at this relay.").to_owned(),
            ShareError::Changed => tr("It was changed by somebody else meanwhile and was not deleted; look at the new version first.").to_owned(),
            ShareError::Unconfirmed => tr("This device is not confirmed end to end: pair with it (Remote access → Devices, with the 8-digit comparison) or ask a member who did to confirm it.").to_owned(),
            ShareError::UntrustedEpoch => tr("The folder's current key comes from a device nobody here confirmed: it is not used. Somebody who manages the folder has to renew its key.").to_owned(),
        }
    }
}

type Result<T> = std::result::Result<T, ShareError>;

/// The sync status of a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncStatus {
    InSync,
    /// The last sync brought this many new, changed or removed objects.
    Changes(usize),
    /// This device stored a conflict copy here (since the last sync by hand).
    Conflict,
    /// This device may read but holds no key of the current epoch yet.
    WaitingForKey,
    /// The current epoch was started by a member outside the trust set: not used.
    UntrustedKey,
    NoAccess,
}

impl SyncStatus {
    pub fn label(self) -> String {
        match self {
            SyncStatus::InSync => tr("In sync").to_owned(),
            SyncStatus::Changes(n) => crate::i18n::count_text(n, "1 change", "{count} changes"),
            SyncStatus::Conflict => tr("Conflict copy made").to_owned(),
            SyncStatus::WaitingForKey => tr("Waiting for the key").to_owned(),
            SyncStatus::UntrustedKey => tr("Key from an unconfirmed device").to_owned(),
            SyncStatus::NoAccess => tr("No access").to_owned(),
        }
    }
}

/// A folder as the library shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderView {
    pub id: FolderId,
    pub parent: Option<FolderId>,
    pub depth: usize,
    /// `None`: this device holds no key to open the name.
    pub name: Option<String>,
    /// This device's effective rights.
    pub rights: Rights,
    pub status: SyncStatus,
}

/// What an object holds, as far as this device can tell.
#[derive(Clone, PartialEq, Eq)]
pub enum Content {
    Open {
        kind: Kind,
        name: String,
        body: Body,
    },
    /// The writer no longer may write here (or never held the key): not opened.
    Unverified,
    /// No key for the object's epoch.
    NoKey,
}

impl std::fmt::Debug for Content {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Content::Open { kind, name, body } => write!(f, "Open({kind:?}, {name:?}, {body:?})"),
            Content::Unverified => f.write_str("Unverified"),
            Content::NoKey => f.write_str("NoKey"),
        }
    }
}

/// An object as the library shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemView {
    pub folder: FolderId,
    pub object: ObjectId,
    pub version: u64,
    pub content: Content,
}

/// One relay's shared folders and objects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Library {
    /// Depth-first, siblings by name.
    pub folders: Vec<FolderView>,
    pub items: Vec<ItemView>,
    /// This device is an Admin (may create root folders).
    pub admin: bool,
    /// This device's trust set (the trust state of every member).
    pub trust: TrustSet,
    /// The "new device with access" notices, per folder and member.
    pub new_devices: Vec<NewDevice>,
    /// This device trusts nobody else yet: show the hint to pair devices.
    pub pair_hint: bool,
}

/// What a finished job hands back (beside the slot).
#[derive(Debug, Default)]
pub struct Done {
    pub keys: Keys,
    pub library: Option<Library>,
    /// The outcome for the user: text, error.
    pub notice: Option<(String, bool)>,
    /// A conflict copy was stored in this folder.
    pub conflict: Option<FolderId>,
}

/// A sharing job: the operation, the keys known so far, where the result goes.
#[derive(Clone)]
pub struct Work {
    pub op: Op,
    pub keys: Keys,
    /// This device's identity and its paired devices that count for trust.
    pub anchors: Arc<Anchors>,
    pub out: Arc<Mutex<Option<Done>>>,
}

impl std::fmt::Debug for Work {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Work")
            .field("op", &self.op)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Work {
    fn eq(&self, other: &Self) -> bool {
        self.op == other.op && Arc::ptr_eq(&self.out, &other.out)
    }
}

/// Everything a step needs.
struct Run<'a, 'b> {
    slot: &'a mut Slot,
    link: &'a mut dyn Transport,
    ctx: &'a Context<'b>,
    keys: Keys,
    storage: KemSecretKey,
    anchors: Arc<Anchors>,
    /// The trust set of the state with this head (computed again when the log moved).
    trust: Option<(patina_link::team::Hash, TrustSet)>,
}

fn me(ctx: &Context) -> MemberId {
    MemberId(ctx.access_key.verifier())
}

impl Run<'_, '_> {
    fn state(&self) -> Result<&State> {
        self.slot
            .ledger
            .as_ref()
            .map(|l| l.state())
            .ok_or(ShareError::Team(Problem::Protocol))
    }

    fn me(&self) -> MemberId {
        me(self.ctx)
    }

    fn act(&mut self, action: Action) -> Result<()> {
        ledger::act(self.slot, self.link, self.ctx, action, None)?;
        Ok(())
    }

    /// Appends `action` only while `still` holds for the verified state it is signed on (a
    /// `Stale` answer means: sync, look again, sign again); `Ok(false)` when it no longer
    /// holds — somebody else got there first.
    fn act_if(&mut self, action: Action, still: impl Fn(&State) -> bool) -> Result<bool> {
        for _ in 0..ledger::MAX_TRIES {
            ledger::refresh(self.slot, self.link, self.ctx)?;
            let state = self.state()?;
            if !still(state) {
                return Ok(false);
            }
            let proposal = Proposal::sign_as_actor(
                self.ctx.access_key,
                state.relay_fp(),
                state.next_seq(),
                state.head(),
                self.ctx.now,
                action.clone(),
            )
            .map_err(|_| ShareError::Team(Problem::Protocol))?;
            state
                .check(&proposal, ApplyContext::default())
                .map_err(|e| ShareError::Team(Problem::Rule(e)))?;
            match self.ask(&Request::Append {
                proposal,
                admin_code: None,
            })? {
                Reply::Appended { .. } => {
                    ledger::refresh(self.slot, self.link, self.ctx)?;
                    return Ok(true);
                }
                Reply::Error(ReplyError::Stale { .. }) => continue,
                // The daily log budget or the admins' reserve: said plainly, never retried.
                Reply::Error(ReplyError::QuotaExceeded) => {
                    return Err(ShareError::Team(Problem::LogQuota))
                }
                Reply::Error(e) => return Err(ShareError::Team(Problem::Refused(e))),
                _ => return Err(ShareError::Team(Problem::Protocol)),
            }
        }
        Err(ShareError::Team(Problem::Stale))
    }

    fn ask(&mut self, request: &Request) -> Result<Reply> {
        Ok(self.link.request(request)?)
    }

    /// This device's trust set for the verified state now.
    fn trust(&mut self) -> TrustSet {
        let Some(state) = self.slot.ledger.as_ref().map(|l| l.state()) else {
            return TrustSet::default();
        };
        let head = state.head();
        if let Some((h, set)) = &self.trust {
            if *h == head {
                return set.clone();
            }
        }
        let set = TrustSet::compute(state, &me(self.ctx), &self.anchors);
        self.trust = Some((head, set.clone()));
        set
    }

    /// Whether the folder's `epoch` was started by a member of the trust set.
    fn trusted_epoch(&mut self, folder: &FolderId, epoch: u32) -> bool {
        let trust = self.trust();
        self.slot.ledger.as_ref().is_some_and(|l| {
            l.state()
                .epoch_starter(folder, epoch)
                .is_some_and(|s| trust.contains(s))
        })
    }

    /// The folder key of `epoch`, unwrapped once and then kept in memory – only for an epoch
    /// started by a trusted member, and unwrapped only when a trusted member wrapped it.
    fn key(&mut self, folder: &FolderId, epoch: u32) -> Option<FolderKey> {
        self.checked_key(folder, epoch).ok()
    }

    /// [`Self::key`], saying why there is none: [`ShareError::UntrustedEpoch`] for an epoch
    /// started outside the trust set, [`ShareError::NoKey`] without a wrap by a trusted member,
    /// [`ShareError::BadKey`] when the unwrapped key does not match the commitment the entry
    /// that started its epoch put in the log (such a key is never used or kept).
    fn checked_key(&mut self, folder: &FolderId, epoch: u32) -> Result<FolderKey> {
        if !self.trusted_epoch(folder, epoch) {
            return Err(ShareError::UntrustedEpoch);
        }
        if let Some(k) = self.keys.get(&(*folder, epoch)) {
            return Ok(k.clone());
        }
        let trust = self.trust();
        let state = self.slot.ledger.as_ref().ok_or(ShareError::NoKey)?.state();
        let me = me(self.ctx);
        if !state
            .wrapper_of(folder, epoch, &me)
            .is_some_and(|w| trust.contains(w))
        {
            return Err(ShareError::NoKey);
        }
        let wrapped = state
            .wrapped_key(folder, epoch, &me)
            .ok_or(ShareError::NoKey)?;
        let key =
            crypto::unwrap_folder_key(wrapped, &self.storage, state.relay_fp(), folder, epoch, &me)
                .map_err(|_| ShareError::NoKey)?;
        match state.key_commit(folder, epoch) {
            Some(c) if crypto::key_matches(&key, c, state.relay_fp(), folder, epoch) => {}
            _ => return Err(ShareError::BadKey),
        }
        self.keys.insert((*folder, epoch), key.clone());
        Ok(key)
    }

    /// Wraps the key of `epoch` for `member` and appends it.
    fn give(&mut self, folder: FolderId, epoch: u32, member: MemberId) -> Result<()> {
        let key = self.checked_key(&folder, epoch)?;
        self.give_key(&key, folder, epoch, member)
    }

    fn give_key(
        &mut self,
        key: &FolderKey,
        folder: FolderId,
        epoch: u32,
        member: MemberId,
    ) -> Result<()> {
        let action = self.wrap(key, folder, epoch, member)?;
        // Another manager may have handed it over meanwhile: then nothing is left to do.
        self.act_if(action, |s| s.wrapped_key(&folder, epoch, &member).is_none())?;
        Ok(())
    }

    /// The `FolderKey` action of `key` for `member`.
    fn wrap(
        &self,
        key: &FolderKey,
        folder: FolderId,
        epoch: u32,
        member: MemberId,
    ) -> Result<Action> {
        let state = self.state()?;
        let public = state
            .storage_key_of(&member)
            .ok_or(ShareError::Team(Problem::Rule(TeamError::BadRecipient)))?
            .clone();
        let wrapped =
            crypto::wrap_folder_key(key, &public, state.relay_fp(), &folder, epoch, &member)
                .map_err(|_| ShareError::Crypto)?;
        Ok(Action::FolderKey {
            folder,
            epoch,
            recipient: member,
            wrapped,
            commit: None,
        })
    }

    /// Hands the current key (and the older ones this device can use) to `member`.
    fn give_all(&mut self, folder: FolderId, member: MemberId) -> Result<()> {
        let state = self.state()?;
        let current = state.current_epoch(&folder).ok_or(ShareError::NoKey)?;
        let mine = state.epochs_of(&folder, &self.me());
        let theirs = state.epochs_of(&folder, &member);
        let mut epochs: Vec<u32> = mine.difference(&theirs).copied().collect();
        if !theirs.contains(&current) && !epochs.contains(&current) {
            epochs.push(current);
        }
        // The current epoch first: that is the one that counts.
        epochs.sort_by_key(|e| (*e != current, std::cmp::Reverse(*e)));
        for epoch in epochs {
            // Older keys this device cannot use (untrusted epoch or wrapper) are left out.
            if epoch != current && self.key(&folder, epoch).is_none() {
                continue;
            }
            self.give(folder, epoch, member)?;
        }
        Ok(())
    }

    /// Whether `member` is confirmed for `folder` since its last loss of access there
    /// (`patina_link::team::trust::confirmed_in`): it holds or held a key of the folder that a
    /// trusted member wrapped, for an epoch a trusted member started, later in the log than
    /// the last time it lost READ there. Only such members get keys without a new "Confirm
    /// device" (rekeys, re-wraps after a new storage key) – being trusted (paired, vouched) is
    /// not enough on its own, and access given back by anyone (an Unblock, rights) does not
    /// restore it.
    fn confirmed_here(&mut self, folder: &FolderId, member: &MemberId) -> bool {
        let trust = self.trust();
        self.slot.ledger.as_ref().is_some_and(|l| {
            patina_link::team::trust::confirmed_in(l.state(), folder, member, |m| trust.contains(m))
        })
    }

    /// Wraps the current key again for trusted readers that held it already but published a
    /// new storage key since and are confirmed here since their last loss of access (no new
    /// recipients), where this device manages.
    fn rewrap_holders(&mut self, folder: FolderId) -> Result<()> {
        let trust = self.trust();
        let state = self.state()?;
        let me = self.me();
        if !state
            .effective_rights(&me, &folder)
            .contains(Rights::MANAGE)
            || state.needs_rekey(&folder)
        {
            return Ok(());
        }
        let Some(epoch) = state.current_epoch(&folder) else {
            return Ok(());
        };
        let again: Vec<MemberId> = state
            .readers_of(&folder)
            .into_iter()
            .filter(|m| {
                *m != me
                    && trust.contains(m)
                    && state.held(&folder, epoch, m)
                    && state.wrapped_key(&folder, epoch, m).is_none()
                    && state.storage_key_of(m).is_some()
                    && state.status_of(m) == Some(Status::Active)
            })
            .collect();
        let again: Vec<MemberId> = again
            .into_iter()
            .filter(|m| self.confirmed_here(&folder, m))
            .collect();
        if again.is_empty() || self.key(&folder, epoch).is_none() {
            return Ok(());
        }
        for member in again {
            self.give(folder, epoch, member)?;
        }
        Ok(())
    }

    /// A new key (epoch + 1): for this device first, then for the trusted readers confirmed
    /// for this folder since their last loss of access ([`Self::confirmed_here`]), and
    /// `extra`, a member just confirmed – nobody else: a new recipient needs "Confirm
    /// device", whatever its role, and also when it is trusted already. Who held the previous
    /// epoch does not count (anyone with MANAGE, also the relay's admin code, can start one
    /// for anyone).
    fn rekey(&mut self, folder: FolderId, extra: Option<MemberId>) -> Result<()> {
        let trust = self.trust();
        let state = self.state()?;
        let me = self.me();
        let old = state.current_epoch(&folder).ok_or(ShareError::NoKey)?;
        let new = old + 1;
        let relay_fp = *state.relay_fp();
        let readers: Vec<MemberId> = state
            .readers_of(&folder)
            .into_iter()
            .filter(|m| {
                state.status_of(m) == Some(Status::Active)
                    && state.storage_key_of(m).is_some()
                    && (*m == me || trust.contains(m))
            })
            .collect();
        let mut readers: Vec<MemberId> = readers
            .into_iter()
            .filter(|m| *m == me || Some(*m) == extra || self.confirmed_here(&folder, m))
            .collect();
        readers.sort_by_key(|m| *m != me);
        if readers.first() != Some(&me) {
            return Err(ShareError::NoSharing);
        }
        let key = FolderKey::generate().map_err(|_| ShareError::Crypto)?;
        let mut readers = readers.into_iter();
        let Some(first) = readers.next() else {
            return Ok(());
        };
        // The entry that starts the epoch goes in only on a log still at the old epoch: when
        // another manager rekeyed meanwhile, theirs counts (two keys for one epoch would
        // split the folder). The key is kept only once its epoch is in the log.
        let mut start = self.wrap(&key, folder, new, first)?;
        if let Action::FolderKey { commit, .. } = &mut start {
            *commit = Some(crypto::key_commitment(&key, &relay_fp, &folder, new));
        }
        if !self.act_if(start, |s| s.current_epoch(&folder) == Some(old))? {
            return Ok(());
        }
        self.keys.insert((folder, new), key.clone());
        for member in readers {
            self.give_key(&key, folder, new, member)?;
        }
        Ok(())
    }

    /// Whether this device must renew the folder's key before writing: a reader lost access,
    /// or the current epoch was started by a member outside the trust set.
    fn must_rekey(&mut self, folder: FolderId) -> Result<bool> {
        let state = self.state()?;
        let epoch = state.current_epoch(&folder).ok_or(ShareError::NoKey)?;
        let flagged = state.needs_rekey(&folder);
        Ok(flagged || !self.trusted_epoch(&folder, epoch))
    }

    /// Rekeys every folder of the subtree that waits for it and that this device manages.
    fn tidy(&mut self, folder: FolderId) -> Result<()> {
        let state = self.state()?;
        let me = self.me();
        let mut all = vec![folder];
        all.extend(state.subtree(&folder).into_iter().filter(|f| *f != folder));
        for f in all {
            let state = self.state()?;
            if !state.effective_rights(&me, &f).contains(Rights::MANAGE) {
                continue;
            }
            if state.needs_rekey(&f) {
                self.rekey(f, None)?;
            }
        }
        Ok(())
    }

    /// "Confirm device": a `Vouch` for `member` unless a trusted member vouched for its
    /// current storage key already, then the keys of `folder` and its subfolders where it
    /// reads and this device manages. A wrap somebody untrusted made for it first (it cannot
    /// be replaced) is answered with a new epoch that includes it.
    fn confirm(&mut self, folder: FolderId, member: MemberId) -> Result<()> {
        let trust = self.trust();
        let me = self.me();
        if member == me || !trust.contains(&member) {
            return Err(ShareError::Unconfirmed);
        }
        let state = self.state()?;
        let hash = storage_key_hash(
            state
                .storage_key_of(&member)
                .ok_or(ShareError::Team(Problem::Rule(TeamError::BadRecipient)))?,
        );
        if !matches!(trust.of(&member), Trust::Vouched { .. }) {
            let vouch = Action::Vouch {
                member,
                storage_key: hash,
            };
            self.act_if(vouch, |s| {
                s.member(&member)
                    .is_some_and(|m| m.vouches.get(&me) != Some(&hash))
            })?;
        }
        let mut all = vec![folder];
        all.extend(
            self.state()?
                .subtree(&folder)
                .into_iter()
                .filter(|f| *f != folder),
        );
        for f in all {
            let trust = self.trust();
            let state = self.state()?;
            if !state.effective_rights(&me, &f).contains(Rights::MANAGE)
                || state.may_read(&member, &f).is_err()
            {
                continue;
            }
            let Some(epoch) = state.current_epoch(&f) else {
                continue;
            };
            let foreign = state
                .wrapper_of(&f, epoch, &member)
                .is_some_and(|w| !trust.contains(w));
            let missing = state.wrapped_key(&f, epoch, &member).is_none();
            if self.must_rekey(f)? || foreign {
                self.rekey(f, Some(member))?;
            } else if missing {
                self.give_all(f, member)?;
            }
        }
        Ok(())
    }

    /// Vouches for the members recognised by their binding to one of this device's paired
    /// devices (pairing with the 8-digit comparison is the end-to-end check), so members who
    /// trust this device trust them too – the way the first Admin, made by code, becomes
    /// trusted through its own paired devices. Nothing is wrapped here.
    fn vouch_paired(&mut self) -> Result<()> {
        let trust = self.trust();
        let state = self.state()?;
        let me = self.me();
        let todo: Vec<(MemberId, patina_link::team::Hash)> = state
            .members()
            .iter()
            .filter(|(id, _)| matches!(trust.of(id), Trust::Paired { .. }))
            .filter_map(|(id, m)| {
                let hash = storage_key_hash(m.storage_key.as_ref()?);
                (m.vouches.get(&me) != Some(&hash)).then_some((*id, hash))
            })
            .collect();
        for (member, hash) in todo {
            self.act_if(
                Action::Vouch {
                    member,
                    storage_key: hash,
                },
                |s| {
                    s.member(&member).is_some_and(|m| {
                        m.status == Status::Active
                            && m.vouches.get(&me) != Some(&hash)
                            && m.storage_key.as_ref().map(storage_key_hash) == Some(hash)
                    })
                },
            )?;
        }
        Ok(())
    }

    /// Withdraws this device's vouches for members it no longer recognises through a paired
    /// device (unpaired, blocked, expired or lowered to Guest under Remote access → Devices,
    /// or bound to another storage key since), so members who trust this device stop trusting
    /// them through it. Nothing when this device's identity is not available (then the paired
    /// devices are not known either).
    fn unvouch_unpaired(&mut self) -> Result<()> {
        if self.anchors.own.is_none() {
            return Ok(());
        }
        let trust = self.trust();
        let state = self.state()?;
        let me = self.me();
        let todo: Vec<MemberId> = state
            .members()
            .iter()
            .filter(|(id, m)| {
                m.status == Status::Active
                    && m.vouches.contains_key(&me)
                    && !matches!(trust.of(id), Trust::Paired { .. })
            })
            .map(|(id, _)| *id)
            .collect();
        for member in todo {
            self.act_if(Action::Unvouch { member }, |s| {
                s.member(&member)
                    .is_some_and(|m| m.status != Status::Removed && m.vouches.contains_key(&me))
            })?;
        }
        Ok(())
    }

    /// Publishes this device's binding (its device key's signature over this relay, its
    /// member id and its storage key) unless the log holds one that still verifies.
    fn bind(&mut self) -> Result<()> {
        let Some(own) = self.anchors.own.clone() else {
            return Ok(());
        };
        let state = self.state()?;
        let me = self.me();
        let Some(member) = state.member(&me) else {
            return Ok(());
        };
        let Some(storage) = member.storage_key.clone() else {
            return Ok(());
        };
        let device_key = &own.public().device.signing_key;
        let relay_fp = *state.relay_fp();
        if member.binding.as_ref().is_some_and(|sig| {
            patina_link::team::trust::binding_verifies(device_key, &relay_fp, &me, &storage, sig)
        }) {
            return Ok(());
        }
        let sig = patina_link::team::trust::sign_binding(&own, &relay_fp, &me, &storage)
            .map_err(|_| ShareError::Crypto)?;
        self.act(Action::Bind { sig })
    }

    fn create_folder(&mut self, parent: Option<FolderId>, name: &str) -> Result<FolderId> {
        let name = name.trim();
        if !valid_name(name) {
            return Err(ShareError::BadName);
        }
        let id = *patina_relay::codes::random::<16>();
        let key = FolderKey::generate().map_err(|_| ShareError::Crypto)?;
        let name_sealed = crypto::seal_name(&key, &id, 0, name).map_err(|_| ShareError::Crypto)?;
        let commit = crypto::key_commitment(&key, self.state()?.relay_fp(), &id, 0);
        self.act(Action::Folder {
            id,
            parent,
            epoch: 0,
            name_sealed,
            commit: Some(commit),
        })?;
        self.keys.insert((id, 0), key);
        let me = self.me();
        self.give(id, 0, me)?;
        Ok(id)
    }

    /// Stores an object; on `Conflict` this device's version goes in as a new object.
    /// Returns the name it was stored under and whether that is a conflict copy.
    fn put(
        &mut self,
        folder: FolderId,
        base: Option<(ObjectId, u64)>,
        plaintext: Plaintext,
    ) -> Result<(String, bool)> {
        match self.put_once(folder, base, &plaintext)? {
            None => Ok((plaintext.name, false)),
            Some(_) => {
                let name = conflict_name(&plaintext.name, self.ctx.now);
                let copy = Plaintext {
                    kind: plaintext.kind,
                    body: renamed_body(plaintext.kind, &plaintext.body, &name),
                    name: name.clone(),
                };
                match self.put_once(folder, None, &copy)? {
                    None => Ok((name, true)),
                    Some(_) => Err(ShareError::Team(Problem::Protocol)),
                }
            }
        }
    }

    /// One `Put` (a rekey first when the folder waits for one); `Some(current)` on conflict.
    fn put_once(
        &mut self,
        folder: FolderId,
        base: Option<(ObjectId, u64)>,
        plaintext: &Plaintext,
    ) -> Result<Option<u64>> {
        let me = self.me();
        for _ in 0..ledger::MAX_TRIES {
            if self.must_rekey(folder)? {
                let state = self.state()?;
                if !state
                    .effective_rights(&me, &folder)
                    .contains(Rights::MANAGE)
                {
                    return Err(if state.needs_rekey(&folder) {
                        ShareError::NeedsManager
                    } else {
                        ShareError::UntrustedEpoch
                    });
                }
                self.rekey(folder, None)?;
                continue;
            }
            let state = self.state()?;
            let epoch = state.current_epoch(&folder).ok_or(ShareError::NoKey)?;
            state
                .may_write(&me, &folder, epoch)
                .map_err(|e| ShareError::Team(Problem::Rule(e)))?;
            let relay_fp = *state.relay_fp();
            let key = self.checked_key(&folder, epoch)?;
            let (object, base_version) = match base {
                Some(b) => b,
                None => (*patina_relay::codes::random::<16>(), 0),
            };
            let envelope = Envelope::seal(
                self.ctx.access_key,
                &key,
                &relay_fp,
                folder,
                object,
                base_version + 1,
                epoch,
                plaintext,
            )
            .map_err(|_| ShareError::Crypto)?;
            match self.ask(&Request::Put {
                envelope,
                base_version,
            })? {
                Reply::Stored { .. } => return Ok(None),
                Reply::Error(ReplyError::Conflict { current_version }) => {
                    return Ok(Some(current_version))
                }
                // Somebody changed the folder's key or rights meanwhile: sync, then again.
                Reply::Error(ReplyError::NeedsRekey)
                | Reply::Error(ReplyError::Rejected(TeamError::BadEpoch)) => {
                    ledger::refresh(self.slot, self.link, self.ctx)?;
                }
                Reply::Error(e) => return Err(ShareError::Team(Problem::Refused(e))),
                _ => return Err(ShareError::Team(Problem::Protocol)),
            }
        }
        Err(ShareError::Team(Problem::Stale))
    }

    /// Deletes an object; `false` when it changed meanwhile (nothing deleted).
    fn delete(&mut self, folder: FolderId, object: ObjectId, base_version: u64) -> Result<bool> {
        match self.ask(&Request::Delete {
            folder,
            object,
            base_version,
        })? {
            Reply::Deleted | Reply::Error(ReplyError::NotFound) => Ok(true),
            Reply::Error(ReplyError::Conflict { .. }) => Ok(false),
            Reply::Error(e) => Err(ShareError::Team(Problem::Refused(e))),
            _ => Err(ShareError::Team(Problem::Protocol)),
        }
    }

    /// Every object of a folder the relay lists (paged).
    fn list(&mut self, folder: FolderId) -> Result<Vec<ObjectInfo>> {
        let mut all = Vec::new();
        let mut after = None;
        for _ in 0..MAX_LIST_PAGES {
            match self.ask(&Request::List { folder, after })? {
                Reply::Objects { items, more } => {
                    after = items.last().map(|i| i.object);
                    all.extend(items);
                    if !more || after.is_none() {
                        return Ok(all);
                    }
                }
                Reply::Error(e) => return Err(ShareError::Team(Problem::Refused(e))),
                _ => return Err(ShareError::Team(Problem::Protocol)),
            }
        }
        Ok(all)
    }

    /// Brings the cache up to date with what the relay holds; per folder the number of
    /// changes it found.
    fn fetch(&mut self, objects: &mut Objects) -> Result<BTreeMap<FolderId, usize>> {
        let state = self.state()?;
        let me = self.me();
        let folders: Vec<FolderId> = state.folders().keys().copied().collect();
        let readable: BTreeSet<FolderId> = folders
            .iter()
            .filter(|f| state.may_read(&me, f).is_ok())
            .copied()
            .collect();
        objects.retain_folders(|f| readable.contains(f));
        let mut changes = BTreeMap::new();
        for folder in readable {
            let listed = self.list(folder)?;
            let ids: BTreeSet<ObjectId> = listed.iter().map(|i| i.object).collect();
            let before = objects.of(&folder).count();
            objects
                .map
                .retain(|(f, o), _| *f != folder || ids.contains(o));
            let mut n = before - objects.of(&folder).count();
            for info in listed {
                if objects.version(&folder, &info.object) == Some(info.version) {
                    continue;
                }
                match self.ask(&Request::Get {
                    folder,
                    object: info.object,
                })? {
                    Reply::Object(env) if env.folder == folder && env.object == info.object => {
                        objects.insert(env);
                        n += 1;
                    }
                    Reply::Error(ReplyError::NotFound) => {}
                    Reply::Error(e) => return Err(ShareError::Team(Problem::Refused(e))),
                    _ => return Err(ShareError::Team(Problem::Protocol)),
                }
            }
            changes.insert(folder, n);
        }
        Ok(changes)
    }

    /// The library as this device sees it (opens what it may).
    fn view(&mut self, objects: &Objects, changes: &BTreeMap<FolderId, usize>) -> Library {
        let Ok(state) = self.state() else {
            return Library::default();
        };
        let state = state.clone();
        let me = self.me();
        let trust = self.trust();
        let mut items = Vec::new();
        for env in objects.map.values() {
            let content = match state.check_envelope(env) {
                Err(_) => Content::Unverified,
                // Objects of writers outside the trust set are never opened as theirs.
                Ok(_) if !trust.contains(&env.writer) => Content::Unverified,
                Ok(writer) => match self.key(&env.folder, env.epoch) {
                    None => Content::NoKey,
                    Some(key) => match env.open(&key, writer, state.relay_fp()) {
                        Ok(p) => Content::Open {
                            kind: p.kind,
                            name: p.name.clone(),
                            body: Body(p.body.clone()),
                        },
                        Err(_) => Content::Unverified,
                    },
                },
            };
            items.push(ItemView {
                folder: env.folder,
                object: env.object,
                version: env.version,
                content,
            });
        }
        items.sort_by_key(|i| match &i.content {
            Content::Open { name, .. } => (0, name.to_lowercase()),
            _ => (1, String::new()),
        });
        let mut folders = Vec::new();
        self.walk(&state, &me, None, 0, changes, &mut folders);
        let with_key: BTreeSet<FolderId> = state
            .folders()
            .iter()
            .map(|(id, f)| (*id, f.epoch))
            .collect::<Vec<_>>()
            .into_iter()
            .filter(|(id, epoch)| self.key(id, *epoch).is_some())
            .map(|(id, _)| id)
            .collect();
        Library {
            folders,
            items,
            admin: state.role_of(&me) == Some(Role::Admin)
                && state.status_of(&me) == Some(Status::Active),
            new_devices: new_devices(&state, &me, &trust, &|f| with_key.contains(f)),
            pair_hint: trust.only_me(),
            trust,
        }
    }

    fn walk(
        &mut self,
        state: &State,
        me: &MemberId,
        parent: Option<FolderId>,
        depth: usize,
        changes: &BTreeMap<FolderId, usize>,
        out: &mut Vec<FolderView>,
    ) {
        if depth > patina_link::team::MAX_DEPTH {
            return;
        }
        let mut children: Vec<FolderView> = state
            .children(parent.as_ref())
            .into_iter()
            .filter_map(|id| {
                let folder = state.folder(&id)?;
                let name = self.key(&id, folder.name_epoch).and_then(|k| {
                    crypto::open_name(&k, &id, folder.name_epoch, &folder.name_sealed).ok()
                });
                let rights = state.effective_rights(me, &id);
                let status = if state.may_read(me, &id).is_err() {
                    SyncStatus::NoAccess
                } else if !self.trusted_epoch(&id, folder.epoch) {
                    SyncStatus::UntrustedKey
                } else if self.key(&id, folder.epoch).is_none() {
                    SyncStatus::WaitingForKey
                } else {
                    match changes.get(&id).copied().unwrap_or(0) {
                        0 => SyncStatus::InSync,
                        n => SyncStatus::Changes(n),
                    }
                };
                Some(FolderView {
                    id,
                    parent,
                    depth,
                    name,
                    rights,
                    status,
                })
            })
            .collect();
        children.sort_by_key(|f| (f.name.is_none(), f.name.as_deref().map(str::to_lowercase)));
        for child in children {
            let id = child.id;
            out.push(child);
            self.walk(state, me, Some(id), depth + 1, changes, out);
        }
    }

    /// Runs `op`; the notice for the user and the folder of a conflict copy.
    fn op(&mut self, op: Op) -> Result<(Option<String>, Option<FolderId>)> {
        let done = |text: String| Ok((Some(text), None));
        match op {
            Op::Sync => {
                let state = self.state()?;
                let me = self.me();
                let managed: Vec<FolderId> = state
                    .folders()
                    .keys()
                    .filter(|f| state.effective_rights(&me, f).contains(Rights::MANAGE))
                    .copied()
                    .collect();
                for f in managed {
                    self.rewrap_holders(f)?;
                }
                Ok((None, None))
            }
            Op::CreateFolder { parent, name } => {
                self.create_folder(parent, &name)?;
                done(fill(
                    tr("Folder “{name}” created."),
                    &[("name", name.trim())],
                ))
            }
            Op::Rights {
                folder,
                member,
                rights,
            } => {
                self.act(Action::Rights {
                    folder,
                    member,
                    rights,
                })?;
                self.tidy(folder)?;
                done(tr("Rights changed.").to_owned())
            }
            Op::Confirm { folder, member } => {
                self.confirm(folder, member)?;
                done(tr("The device was confirmed and got the folder key.").to_owned())
            }
            Op::Put {
                folder,
                base,
                kind,
                name,
                body,
            } => {
                let plaintext = Plaintext {
                    kind,
                    name: name.clone(),
                    body: body.0,
                };
                match self.put(folder, base, plaintext)? {
                    (stored, false) => done(fill(tr("Shared “{name}”."), &[("name", &stored)])),
                    (copy, true) => Ok((
                        Some(fill(
                            tr("“{name}” was changed by somebody else meanwhile. Nothing was overwritten: yours was stored as “{copy}”."),
                            &[("name", &name), ("copy", &copy)],
                        )),
                        Some(folder),
                    )),
                }
            }
            Op::Delete {
                folder,
                object,
                base_version,
            } => {
                if self.delete(folder, object, base_version)? {
                    done(tr("Deleted.").to_owned())
                } else {
                    Err(ShareError::Changed)
                }
            }
        }
    }
}

/// Whether this device can share at the relay (Active member with the sharing feature).
pub fn can_share(slot: &Slot) -> bool {
    let (Some(ledger), Some(me), Some(status)) = (&slot.ledger, &slot.me, &slot.status) else {
        return false;
    };
    status.membership == Membership::Active
        && ledger
            .state()
            .features_of(me)
            .contains(Features::SHARE_STORAGE)
}

/// A sharing job: syncs the log (`ledger::sync`), runs `work.op`, brings the cache up to date
/// and hands the library back through `work.out`. Only a failed log sync is an `Err` (it is
/// the management's problem as well); everything else is a notice.
pub fn run(
    slot: &mut Slot,
    link: &mut dyn Transport,
    ctx: &Context,
    work: Work,
) -> std::result::Result<(), Problem> {
    let mut done = Done {
        keys: work.keys.clone(),
        ..Done::default()
    };
    let synced = ledger::sync(slot, link, ctx);
    if let Err(e) = synced {
        done.notice = Some((e.message(), true));
        if let Ok(mut out) = work.out.lock() {
            *out = Some(done);
        }
        return Err(e);
    }
    if !can_share(slot) {
        done.notice = Some((ShareError::NoSharing.message(), true));
        if let Ok(mut out) = work.out.lock() {
            *out = Some(done);
        }
        return Ok(());
    }
    let storage = match ledger::storage_key(ctx) {
        Ok(k) => k,
        Err(e) => {
            done.notice = Some((e.message(), true));
            if let Ok(mut out) = work.out.lock() {
                *out = Some(done);
            }
            return Ok(());
        }
    };
    let mut run = Run {
        slot,
        link,
        ctx,
        keys: work.keys,
        storage,
        anchors: work.anchors,
        trust: None,
    };
    // This device's binding first, so its paired devices recognise it.
    if let Err(e) = run
        .bind()
        .and_then(|()| run.vouch_paired())
        .and_then(|()| run.unvouch_unpaired())
    {
        done.notice = Some((e.message(), true));
    }
    match run.op(work.op) {
        Ok((text, conflict)) => {
            if let Some(t) = text {
                done.notice = Some((t, conflict.is_some()));
            }
            done.conflict = conflict;
        }
        Err(e) => done.notice = Some((e.message(), true)),
    }
    let mut objects = ctx
        .cache
        .map(|dir| cache::load(dir, ctx.relay))
        .unwrap_or_default();
    match run.fetch(&mut objects) {
        Ok(changes) => {
            if let Some(dir) = ctx.cache {
                cache::save(dir, ctx.relay, &objects);
            }
            done.library = Some(run.view(&objects, &changes));
        }
        Err(e) => {
            if done.notice.as_ref().is_none_or(|n| !n.1) {
                done.notice = Some((e.message(), true));
            }
            done.library = Some(run.view(&objects, &BTreeMap::new()));
        }
    }
    done.keys = std::mem::take(&mut run.keys);
    if let Ok(mut out) = work.out.lock() {
        *out = Some(done);
    }
    Ok(())
}

/// "<name> (conflict yyyy-mm-dd hh:mm)" in local time, within the name limit.
pub fn conflict_name(name: &str, now: u64) -> String {
    let offset = crate::clock::local_offset(now);
    let (y, mo, d, h, mi, _) = crate::clock::civil_at(now, offset);
    let suffix = format!(" (conflict {y:04}-{mo:02}-{d:02} {h:02}:{mi:02})");
    let room = crypto::MAX_OBJECT_NAME_LEN - suffix.len();
    let mut cut = name.len().min(room);
    while !name.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{suffix}", &name[..cut])
}

/// The body of a conflict copy: a snippet carries its name inside, renamed too.
fn renamed_body(kind: Kind, body: &[u8], name: &str) -> Zeroizing<Vec<u8>> {
    use crate::library::items;
    use crate::library::layout::Kind as ItemKind;
    if kind == Kind::Snippet {
        if let Some(item) = items::parse(ItemKind::Snippet, body) {
            return Zeroizing::new(items::render(&item.renamed(name)).into_bytes());
        }
    }
    Zeroizing::new(body.to_vec())
}

/// A member's rights on a folder for the rights editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RightsRow {
    pub member: MemberId,
    pub name: String,
    pub short: String,
    pub role: Role,
    /// Set on this folder (`None`: inherits).
    pub explicit: Option<Rights>,
    /// What it inherits from the folders above.
    pub inherited: Rights,
    /// What it has in effect.
    pub effective: Rights,
    /// An Admin made by an admin code who may read but holds no key: offered "Give folder
    /// key" with a warning, never automatic.
    pub by_code_without_key: bool,
}

/// The rights editor of `folder`: every Active member but this device.
pub fn rights_rows(state: &State, me: &MemberId, folder: &FolderId) -> Vec<RightsRow> {
    let Some(f) = state.folder(folder) else {
        return Vec::new();
    };
    let inherited = |member: &MemberId| -> Rights {
        let mut at = f.parent;
        let mut steps = 0;
        while let Some(id) = at {
            let Some(up) = state.folder(&id) else {
                break;
            };
            if let Some(r) = up.rights.get(member) {
                return *r;
            }
            at = up.parent;
            steps += 1;
            if steps > patina_link::team::MAX_DEPTH {
                break;
            }
        }
        Rights::NONE
    };
    state
        .members()
        .iter()
        .filter(|(id, m)| *id != me && m.status == Status::Active)
        .map(|(id, m)| RightsRow {
            member: *id,
            name: m.name.clone(),
            short: id.short(),
            role: m.role,
            explicit: f.rights.get(id).copied(),
            inherited: inherited(id),
            effective: state.effective_rights(id, folder),
            by_code_without_key: m.admin_by_code.is_some()
                && m.storage_key.is_some()
                && state.wrapped_key(folder, f.epoch, id).is_none(),
        })
        .collect()
}

/// The label of a rights level.
pub fn rights_label(rights: Rights) -> String {
    if rights.contains(Rights::MANAGE) {
        tr("Manage").to_owned()
    } else if rights.contains(Rights::WRITE) {
        tr("Write").to_owned()
    } else if rights.contains(Rights::READ) {
        tr("Read").to_owned()
    } else {
        tr("None").to_owned()
    }
}
