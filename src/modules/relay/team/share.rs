// SPDX-License-Identifier: GPL-3.0-or-later
//! Sharing over a relay (the team library source "Relay"): folders, rights, folder keys and
//! the end-to-end encrypted objects, on top of the verified team log of `ledger.rs`.
//!
//! - **Folders** are created with a fresh folder key (epoch 0) and their name sealed with it
//!   (`seal_name`); the key is then wrapped for every current reader with a published storage
//!   key (`FolderKey` entries), this device first.
//! - **Checked, not roles** ([`super::trust`]): keys go only to, are taken only from, and
//!   objects count only of members this device checked itself (itself and members bound to
//!   its paired Own/Trusted devices). The relay's roles never count, and nobody checks devices
//!   for others.
//! - **New readers** get the key (and the older epochs' keys this device holds, so they can
//!   read older objects) only after a person clicks "Confirm device" on the "new device with
//!   access" notice ([`Op::Confirm`]), offered only for checked members. Nothing is wrapped
//!   for a new recipient automatically.
//! - **Rekey**: when a reader that held the key lost READ, the log marks the folder; a writer
//!   who manages it makes a new key (epoch + 1) before it writes – for itself and the checked
//!   readers confirmed in the folder since their last loss of access, nobody new. Readers this
//!   device did not check get it from the members who checked them: their sync wraps the
//!   current key for the readers they confirmed ([`Run::rewrap_holders`]). A manager whose
//!   current key is missing or comes from a device it did not check, while it held an older
//!   one, rekeys before it writes; others get a clear problem.
//! - **Objects** are sealed with the current epoch's key (`Envelope::seal`); every received
//!   envelope passes `State::check_envelope` before `Envelope::open`. A `Conflict` never
//!   overwrites: this device's version is stored as a new object "<name> (conflict …)".
//! - Unwrapped folder keys live in memory only ([`Keys`]); the storage key's seed stays in the
//!   keyring (`keys.rs`); envelopes are cached as received ([`super::cache`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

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
use super::share_page::Notice;
use super::transport::Transport;
use super::trust::{new_devices, Anchors, NewDevice, TrustSet};
use crate::i18n::tr;
use crate::remote::paths::client::LinkError;

/// An unwrapped folder key and who wrapped it for this device: a cached key is used only
/// while that wrapper still passes the rule of [`Run::checked_key`] (an unpairing, a block or
/// the end of a pairing takes effect without a restart).
#[derive(Clone)]
pub struct CachedKey {
    pub key: FolderKey,
    pub wrapper: MemberId,
}

impl std::fmt::Debug for CachedKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachedKey")
            .field("wrapper", &self.wrapper)
            .finish_non_exhaustive()
    }
}

/// The unwrapped folder keys of one relay, per (folder, epoch): in memory only.
pub type Keys = BTreeMap<(FolderId, u32), CachedKey>;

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
    /// "Confirm device" on the "new device with access" notice: `member` (which this device
    /// must have checked itself: a paired Own/Trusted device) gets the current and older keys
    /// of `folder` and of every subfolder where it reads and this device manages. `seen`: the
    /// log position ([`Library::seq`]) of the library the notice was shown from; a member
    /// that lost access at or after it is not confirmed by this click.
    Confirm {
        folder: FolderId,
        member: MemberId,
        seen: u64,
    },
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
    /// "Confirm device" for a member this device did not check end to end itself.
    Unconfirmed,
    /// "Confirm device" gave the member no key of the folder: its access changed after the
    /// state the page showed (a loss, no longer checked, rights), or it holds none anyway.
    NotConfirmed,
    /// This device's key of the folder's current epoch comes from a member it did not check
    /// (or it has none while it held an older one), and it does not manage the folder.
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
            ShareError::Unconfirmed => tr("You did not check this device: pair with it (Remote access → Devices, with the 8-digit comparison) to confirm it.").to_owned(),
            ShareError::NotConfirmed => tr("Not confirmed: the device's access changed in the meantime. Check it again.").to_owned(),
            ShareError::UntrustedEpoch => tr("The folder's current key comes from a device you did not check: it is not used. Somebody who manages the folder has to renew its key.").to_owned(),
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
    /// The key of the current epoch was wrapped by a member this device did not check: not
    /// used.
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
    /// The log position (next sequence number) of the state this library was built from.
    pub seq: u64,
}

/// What a finished job hands back (beside the slot).
#[derive(Debug, Default)]
pub struct Done {
    pub keys: Keys,
    pub library: Option<Library>,
    /// The outcome for the user.
    pub notice: Option<Notice>,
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
    /// The log position of the verified state before this job's sync: an upper bound for
    /// the position a click names (`Op::Confirm::seen`; the slot may have moved past the
    /// page through a management job, so the click's own position is the one that counts).
    base: u64,
}

/// Whom a wrap goes to, checked again on every state it is signed on (also after a `Stale`
/// answer: the log may have moved between the decision and the entry).
#[derive(Clone, Copy, Debug)]
enum To {
    /// This device itself.
    Me,
    /// A member a click on "Confirm device" names. `since`: the log position the click was
    /// based on.
    Confirmed { since: u64 },
    /// A member that gets keys without a click (rekey, re-wrap): it must still count in the
    /// folder. `since`: the log position the recipient list was made on.
    Counting { since: u64 },
}

/// Whether `member` may still get a key of `folder` under `to` on the state `s`: Active,
/// READ there now, no loss of READ there at or after `since`, checked by this device
/// (`trust`) and, for [`To::Counting`], still counting there. A revoked member whose access
/// came back meanwhile fails: it needs a new "Confirm device".
fn may_still_get(
    s: &State,
    trust: &TrustSet,
    folder: &FolderId,
    member: &MemberId,
    to: To,
) -> bool {
    let since = match to {
        To::Me => return true,
        To::Confirmed { since } | To::Counting { since } => since,
    };
    s.may_read(member, folder).is_ok()
        && s.folder(folder)
            .is_some_and(|f| f.lost.get(member).is_none_or(|l| *l < since))
        && trust.contains(member)
        && (matches!(to, To::Confirmed { .. }) || s.counts(folder, member))
}

fn me(ctx: &Context) -> MemberId {
    MemberId(ctx.access_key.verifier())
}

/// The `FolderKey` action of `key` for `member`, wrapped for the storage key `member` has in
/// `state` (the state the action is signed on, see `Run::act_if`).
fn wrap(
    state: &State,
    key: &FolderKey,
    folder: FolderId,
    epoch: u32,
    member: MemberId,
) -> Result<Action> {
    let public = state
        .storage_key_of(&member)
        .ok_or(ShareError::Team(Problem::Rule(TeamError::BadRecipient)))?;
    let wrapped = crypto::wrap_folder_key(key, public, state.relay_fp(), &folder, epoch, &member)
        .map_err(|_| ShareError::Crypto)?;
    Ok(Action::FolderKey {
        folder,
        epoch,
        recipient: member,
        wrapped,
        commit: None,
    })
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

    /// Appends the action `build` makes from the verified state it is signed on; `Ok(false)`
    /// when `build` makes none (`Ok(None)`: it no longer applies — somebody else got there
    /// first). A `Stale` answer means: sync, look again, build and sign again — so the action
    /// is always made from the state it goes in on (a wrap is for the recipient's storage key
    /// in that state, never for one replaced meanwhile), and the relay appends it only on
    /// exactly that log head.
    fn act_if(
        &mut self,
        mut build: impl FnMut(&State, &TrustSet) -> Result<Option<Action>>,
    ) -> Result<bool> {
        for _ in 0..ledger::MAX_TRIES {
            ledger::refresh(self.slot, self.link, self.ctx)?;
            let trust = self.trust();
            let state = self.state()?;
            let Some(action) = build(state, &trust)? else {
                return Ok(false);
            };
            let proposal = Proposal::sign_as_actor(
                self.ctx.access_key,
                state.relay_fp(),
                state.next_seq(),
                state.head(),
                self.ctx.now,
                action,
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

    /// The folder key of `epoch`, unwrapped once and then kept in memory – only under the
    /// rule of [`Self::checked_key`].
    fn key(&mut self, folder: &FolderId, epoch: u32) -> Option<FolderKey> {
        self.checked_key(folder, epoch).ok()
    }

    /// [`Self::key`], saying why there is none. A key counts only when all of these hold:
    /// - the wrap for this device was made by this device or a member it checked (else
    ///   [`ShareError::UntrustedEpoch`]; no wrap at all: [`ShareError::NoKey`]);
    /// - that wrap counts in the folder (`State::counted_wrapper`): its wrapper counted there
    ///   at the wrap and the epoch's starter counted when it started it – an epoch the
    ///   operator or a member never confirmed in the folder started does not (else
    ///   [`ShareError::UntrustedEpoch`]);
    /// - the unwrapped key matches the commitment the entry that started its epoch put in
    ///   the log (else [`ShareError::BadKey`]; such a key is never used or kept).
    ///
    /// A cached key is checked again against the same rule with its stored wrapper (the trust
    /// set moves with unpairing, blocks and expiries); one that fails is dropped. Every honest
    /// client hands on only keys it accepted under this rule.
    fn checked_key(&mut self, folder: &FolderId, epoch: u32) -> Result<FolderKey> {
        let trust = self.trust();
        let state = self.slot.ledger.as_ref().ok_or(ShareError::NoKey)?.state();
        let me = me(self.ctx);
        if let Some(c) = self.keys.get(&(*folder, epoch)) {
            if trust.contains(&c.wrapper)
                && state.counted_wrapper(folder, epoch, &me) == Some(&c.wrapper)
            {
                return Ok(c.key.clone());
            }
            self.keys.remove(&(*folder, epoch));
        }
        let wrapper = match state.wrapper_of(folder, epoch, &me) {
            None => return Err(ShareError::NoKey),
            Some(w) if !trust.contains(w) => return Err(ShareError::UntrustedEpoch),
            Some(w) => *w,
        };
        if state.counted_wrapper(folder, epoch, &me) != Some(&wrapper) {
            return Err(ShareError::UntrustedEpoch);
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
        self.keys.insert(
            (*folder, epoch),
            CachedKey {
                key: key.clone(),
                wrapper,
            },
        );
        Ok(key)
    }

    /// Wraps the key of `epoch` for `member` and appends it.
    fn give(&mut self, folder: FolderId, epoch: u32, member: MemberId, to: To) -> Result<()> {
        let key = self.checked_key(&folder, epoch)?;
        self.give_key(&key, folder, epoch, member, to)
    }

    /// Appends the wrap of `key` for `member` while `member` still may get it
    /// ([`may_still_get`]) on the state it is signed on; otherwise nothing is appended. The
    /// wrap is made on that state too ([`Self::act_if`]): for the storage key `member` has
    /// there.
    fn give_key(
        &mut self,
        key: &FolderKey,
        folder: FolderId,
        epoch: u32,
        member: MemberId,
        to: To,
    ) -> Result<()> {
        self.act_if(|s, trust| {
            // Another manager may have handed it over meanwhile: then nothing is left to do.
            if s.wrapped_key(&folder, epoch, &member).is_some()
                || !may_still_get(s, trust, &folder, &member, to)
            {
                return Ok(None);
            }
            wrap(s, key, folder, epoch, member).map(Some)
        })?;
        Ok(())
    }

    /// Hands the current key (and the older ones this device can use) to `member`.
    fn give_all(&mut self, folder: FolderId, member: MemberId, to: To) -> Result<()> {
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
            self.give(folder, epoch, member, to)?;
        }
        Ok(())
    }

    /// Whether `member` is confirmed for `folder` (`patina_link::team::trust::confirmed_in`):
    /// this device checked it and it counts in the folder – a counting member wrapped it a
    /// key of a counting epoch after its last loss of READ there. Only such members get keys
    /// without a new "Confirm device" (rekeys, re-wraps) – being checked (paired) is not
    /// enough on its own, a key it holds from its own or another non-counting member's epoch
    /// does not count, and access given back by anyone (an Unblock, rights) restores
    /// nothing.
    fn confirmed_here(&mut self, folder: &FolderId, member: &MemberId) -> bool {
        let trust = self.trust();
        self.slot.ledger.as_ref().is_some_and(|l| {
            patina_link::team::trust::confirmed_in(l.state(), folder, member, |m| trust.contains(m))
        })
    }

    /// Wraps the current key for the checked readers confirmed here since their last loss of
    /// access that hold no wrap of it (no new recipients): after a new storage key, and when
    /// another manager's rekey left them out because it did not check them. Where this device
    /// manages and holds the current key.
    fn rewrap_holders(&mut self, folder: FolderId) -> Result<()> {
        let trust = self.trust();
        let state = self.state()?;
        let me = self.me();
        if !state
            .effective_rights(&me, &folder)
            .contains(Rights::MANAGE)
            || state.needs_rekey(&folder)
            || !state.counts(&folder, &me)
        {
            return Ok(());
        }
        let Some(epoch) = state.current_epoch(&folder) else {
            return Ok(());
        };
        let since = state.next_seq();
        let again: Vec<MemberId> = state
            .readers_of(&folder)
            .into_iter()
            .filter(|m| {
                *m != me
                    && trust.contains(m)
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
            self.give(folder, epoch, member, To::Counting { since })?;
        }
        Ok(())
    }

    /// A new key (epoch + 1): for this device first, then for the trusted readers confirmed
    /// for this folder since their last loss of access ([`Self::confirmed_here`]), and
    /// `extra`, a member just confirmed (with the log position its click was based on) –
    /// nobody else: a new recipient needs "Confirm device", whatever its role, and also when
    /// it is trusted already. Every recipient is checked again when its wrap is signed
    /// ([`may_still_get`]). Who held the previous
    /// epoch does not count (anyone with MANAGE, also the relay's admin code, can start one
    /// for anyone). Only a device that counts in the folder starts one ([`ShareError::NoKey`]
    /// otherwise: its epoch would not count), and it keeps the new key only once the log
    /// carries this key's commitment for the new epoch.
    fn rekey(&mut self, folder: FolderId, extra: Option<(MemberId, u64)>) -> Result<()> {
        let trust = self.trust();
        let state = self.state()?;
        let me = self.me();
        if !state.counts(&folder, &me) {
            return Err(ShareError::NoKey);
        }
        let since = state.next_seq();
        let to = |m: &MemberId| match extra {
            Some((e, base)) if e == *m => To::Confirmed { since: base },
            _ if *m == me => To::Me,
            _ => To::Counting { since },
        };
        let extra = extra.map(|(m, _)| m);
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
        let started = self.act_if(|s, _| {
            if s.current_epoch(&folder) != Some(old) {
                return Ok(None);
            }
            let mut start = wrap(s, &key, folder, new, first)?;
            if let Action::FolderKey { commit, .. } = &mut start {
                *commit = Some(crypto::key_commitment(&key, &relay_fp, &folder, new));
            }
            Ok(Some(start))
        })?;
        if !started {
            return Ok(());
        }
        self.cache_own(&key, folder, new)?;
        for member in readers {
            self.give_key(&key, folder, new, member, to(&member))?;
        }
        Ok(())
    }

    /// Caches a key this device made (a new folder, a rekey) once the log carries its
    /// commitment for `epoch` and this device's own wrap of it.
    fn cache_own(&mut self, key: &FolderKey, folder: FolderId, epoch: u32) -> Result<()> {
        let state = self.state()?;
        let me = self.me();
        match state.key_commit(&folder, epoch) {
            Some(c) if crypto::key_matches(key, c, state.relay_fp(), &folder, epoch) => {}
            _ => return Err(ShareError::BadKey),
        }
        if state.wrapper_of(&folder, epoch, &me) != Some(&me) {
            return Err(ShareError::NoKey);
        }
        self.keys.insert(
            (folder, epoch),
            CachedKey {
                key: key.clone(),
                wrapper: me,
            },
        );
        Ok(())
    }

    /// Whether this device must renew the folder's key before writing: a reader lost access,
    /// or this device has no usable key of the current epoch (none, or one from a device it did
    /// not check – an epoch the operator started) while it holds a usable older one.
    fn must_rekey(&mut self, folder: FolderId) -> Result<bool> {
        let me = self.me();
        let state = self.state()?;
        let epoch = state.current_epoch(&folder).ok_or(ShareError::NoKey)?;
        if state.needs_rekey(&folder) {
            return Ok(true);
        }
        let older: Vec<u32> = state
            .epochs_of(&folder, &me)
            .into_iter()
            .filter(|e| *e < epoch)
            .collect();
        if self.key(&folder, epoch).is_some() {
            return Ok(false);
        }
        Ok(older.into_iter().any(|e| self.key(&folder, e).is_some()))
    }

    /// Rekeys every folder of the subtree that waits for it and that this device manages.
    fn tidy(&mut self, folder: FolderId) -> Result<()> {
        let state = self.state()?;
        let me = self.me();
        let mut all = vec![folder];
        all.extend(state.subtree(&folder).into_iter().filter(|f| *f != folder));
        for f in all {
            let state = self.state()?;
            if !state.effective_rights(&me, &f).contains(Rights::MANAGE) || !state.counts(&f, &me) {
                continue;
            }
            if state.needs_rekey(&f) {
                self.rekey(f, None)?;
            }
        }
        Ok(())
    }

    /// "Confirm device" for a member this device checked: the keys of `folder` and its
    /// subfolders where it reads and this device manages and counts: the wrap by this device
    /// makes the member count there. A current wrap the member holds that does not count, or
    /// that is by a member this device did not check (it cannot be replaced), is answered
    /// with a new epoch that includes it.
    /// `seen`: the log position the page showed (never later than the state before this job,
    /// `base`); a member that lost access at or after it is not confirmed by the click.
    fn confirm(&mut self, folder: FolderId, member: MemberId, seen: u64) -> Result<()> {
        let since = seen.min(self.base);
        let trust = self.trust();
        let me = self.me();
        if member == me || !trust.contains(&member) {
            return Err(ShareError::Unconfirmed);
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
                || !state.counts(&f, &me)
            {
                continue;
            }
            let Some(epoch) = state.current_epoch(&f) else {
                continue;
            };
            let foreign = state.wrapper_of(&f, epoch, &member).is_some_and(|w| {
                !trust.contains(w) || state.counted_wrapper(&f, epoch, &member) != Some(w)
            });
            let missing = state.wrapped_key(&f, epoch, &member).is_none();
            let renew = self.must_rekey(f)?;
            // A folder whose key this device does not hold (somebody else's) is not its to
            // hand on.
            if !renew && self.key(&f, epoch).is_none() {
                continue;
            }
            // The click was based on the state the page showed (`since`): a member that lost
            // access after it is not confirmed by it.
            let to = To::Confirmed { since };
            if renew || foreign {
                self.rekey(f, Some((member, since)))?;
            } else if missing {
                self.give_all(f, member, to)?;
            }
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
        let name_sealed =
            crypto::seal_name(&key, &id, 0, 0, name).map_err(|_| ShareError::Crypto)?;
        let commit = crypto::key_commitment(&key, self.state()?.relay_fp(), &id, 0);
        self.act(Action::Folder {
            id,
            parent,
            epoch: 0,
            name_rev: 0,
            name_sealed,
            commit: Some(commit),
        })?;
        let me = self.me();
        self.give_key(&key, id, 0, me, To::Me)?;
        self.cache_own(&key, id, 0)?;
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
            None => Ok((plaintext.name.clone(), false)),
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
                    if state.needs_rekey(&folder) {
                        return Err(ShareError::NeedsManager);
                    }
                    // No usable key of the current epoch: one from an unchecked device, or
                    // none yet (a member who checked this device hands it on).
                    let epoch = state.current_epoch(&folder).ok_or(ShareError::NoKey)?;
                    return Err(match self.checked_key(&folder, epoch) {
                        Err(ShareError::UntrustedEpoch) => ShareError::UntrustedEpoch,
                        _ => ShareError::NoKey,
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
            // A version at the end of the range (only a writer could have stored it) has no
            // successor: the relay would refuse any.
            let version = base_version
                .checked_add(1)
                .ok_or(ShareError::Team(Problem::Protocol))?;
            let envelope = Envelope::seal(
                self.ctx.access_key,
                &key,
                &relay_fp,
                folder,
                object,
                version,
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
                let seen = objects.version(&folder, &info.object);
                // An older version than this device saw (a relay restored from a backup, or
                // one that plays an old object back) never replaces it: the next write would
                // build on the old one and drop the newer content for good.
                if seen.is_some_and(|v| v >= info.version) {
                    continue;
                }
                match self.ask(&Request::Get {
                    folder,
                    object: info.object,
                })? {
                    Reply::Object(env) if env.folder == folder && env.object == info.object => {
                        if seen.is_some_and(|v| v >= env.version) {
                            continue;
                        }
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
            seq: state.next_seq(),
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
                    crypto::open_name(
                        &k,
                        &id,
                        folder.name_epoch,
                        folder.name_rev,
                        &folder.name_sealed,
                    )
                    .ok()
                });
                let rights = state.effective_rights(me, &id);
                let status = if state.may_read(me, &id).is_err() {
                    SyncStatus::NoAccess
                } else if let Err(e) = self.checked_key(&id, folder.epoch) {
                    if e == ShareError::UntrustedEpoch {
                        SyncStatus::UntrustedKey
                    } else {
                        SyncStatus::WaitingForKey
                    }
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
    fn op(&mut self, op: Op) -> Result<(Option<Notice>, Option<FolderId>)> {
        let done = |notice: Notice| Ok((Some(notice), None));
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
                done(Notice::named(
                    tr("Folder “{name}” created."),
                    &[("name", name.trim())],
                    false,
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
                done(Notice::plain(tr("Rights changed.").to_owned(), false))
            }
            Op::Confirm {
                folder,
                member,
                seen,
            } => {
                self.confirm(folder, member, seen)?;
                // Said only when the member now holds a counting key of the folder's current
                // epoch (the notice is gone); otherwise nothing confirmed it and it stays.
                let state = self.state()?;
                let holds = state.current_epoch(&folder).is_some_and(|e| {
                    state.wrapped_key(&folder, e, &member).is_some()
                        && state.counts(&folder, &member)
                });
                if !holds {
                    return Err(ShareError::NotConfirmed);
                }
                done(Notice::plain(
                    tr("The device was confirmed and got the folder key.").to_owned(),
                    false,
                ))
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
                    (stored, false) => done(Notice::named(
                        tr("Shared “{name}”."),
                        &[("name", &stored)],
                        false,
                    )),
                    (copy, true) => Ok((
                        Some(Notice::named(
                            tr("“{name}” was changed by somebody else meanwhile. Nothing was overwritten: yours was stored as “{copy}”."),
                            &[("name", &name), ("copy", &copy)],
                            true,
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
                    done(Notice::plain(tr("Deleted.").to_owned(), false))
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
    // The last verified state, before this job looks again.
    let shown = slot.ledger.as_ref().map(|l| l.state().next_seq());
    let synced = ledger::sync(slot, link, ctx);
    if let Err(e) = synced {
        done.notice = Some(Notice::plain(e.message(), true));
        if let Ok(mut out) = work.out.lock() {
            *out = Some(done);
        }
        return Err(e);
    }
    if !can_share(slot) {
        done.notice = Some(Notice::plain(ShareError::NoSharing.message(), true));
        if let Ok(mut out) = work.out.lock() {
            *out = Some(done);
        }
        return Ok(());
    }
    let storage = match ledger::storage_key(ctx) {
        Ok(k) => k,
        Err(e) => {
            done.notice = Some(Notice::plain(e.message(), true));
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
        base: 0,
    };
    run.base = match shown {
        Some(seq) => seq,
        None => run.state().map(|s| s.next_seq()).unwrap_or(0),
    };
    // This device's binding first, so its paired devices recognise it.
    if let Err(e) = run.bind() {
        done.notice = Some(Notice::plain(e.message(), true));
    }
    match run.op(work.op) {
        Ok((notice, conflict)) => {
            if notice.is_some() {
                done.notice = notice;
            }
            done.conflict = conflict;
        }
        Err(e) => done.notice = Some(Notice::plain(e.message(), true)),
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
            if done.notice.as_ref().is_none_or(|n| !n.error) {
                done.notice = Some(Notice::plain(e.message(), true));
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
