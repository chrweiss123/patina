//! The end-to-end trust anchor of sharing: which members a client hands folder keys to and
//! takes them from. The relay's roles never count here – the relay (and whoever holds its
//! admin code) can make any device a member or an Admin, so only a check between the devices
//! themselves decides.
//!
//! - **Binding.** A member proves which paired device it is with [`Action::Bind`]: a signature
//!   by the device key of its identity (`link::identity`, the key paired peers pin) over
//!   [`binding_message`] – this relay, the member and its storage key. Only the signature goes
//!   into the log, never the device key: the relay holds no device keys to test it with, so it
//!   cannot link a member to a device or the devices of two relays to each other. A peer that
//!   paired with the device (8-digit comparison) tests the signature against the device keys
//!   it pinned with the level Own or Trusted.
//! - **Vouch.** [`Action::Vouch`] confirms another member for its current storage key;
//!   [`Action::Unvouch`] withdraws the actor's own vouch.
//! - **The trust set** of a client ([`trusted`]): itself, every Active member whose binding
//!   verifies against one of its anchors (the device keys of its paired Own/Trusted devices
//!   that are not blocked or expired), and – closed over – every Active member vouched for by
//!   a member already in the set other than the client itself, for the storage key it has now.
//!   The client's own vouches never count for itself: its own trust comes from its anchors
//!   only, so unpairing a device takes its member out at once. A new storage key needs a new
//!   binding or vouch; a removed or blocked voucher, or an unpaired or blocked device, takes
//!   its members out again. A block voids the member's binding and every vouch for it or by
//!   it (`State`), so an Unblock alone brings nobody back.
//! - **Confirmed in a folder** ([`confirmed_in`]): a member of the set holds or held a key of
//!   the folder that a member of the set wrapped, for an epoch a member of the set started,
//!   later in the log than its last loss of READ on the folder. Only such members get a
//!   folder's new keys without a new "Confirm device".

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::state::State;
use super::types::{FolderId, Hash, MemberId, Status};
use crate::error::Result;
use crate::identity::DeviceIdentity;
use crate::kem::KemPublicKey;
use crate::primitives::sha384;
use crate::sign::{Signature, VerifyingKey};
use crate::wire::Writer;

/// The signature context of a binding.
pub const BIND_CONTEXT: &[u8] = b"patina-team-bind-v1";
/// The label of [`storage_key_hash`].
const STORAGE_KEY_LABEL: &[u8] = b"patina-team-storage-key-v1";

/// The hash of a storage key that bindings and vouches name.
pub fn storage_key_hash(key: &KemPublicKey) -> Hash {
    let mut m = Vec::with_capacity(STORAGE_KEY_LABEL.len() + key.as_bytes().len());
    m.extend_from_slice(STORAGE_KEY_LABEL);
    m.extend_from_slice(key.as_bytes());
    sha384(&m)
}

/// What a binding signs: `relay_fp || member || storage_key_hash` (under [`BIND_CONTEXT`]).
pub fn binding_message(relay_fp: &Hash, member: &MemberId, storage_key: &Hash) -> Vec<u8> {
    let mut w = Writer::with_capacity(48 + 32 + 48);
    w.raw(relay_fp).raw(&member.0).raw(storage_key);
    w.finish()
}

/// This device's binding to `member` (its own access key's member id) at the relay of
/// `relay_fp`, for its storage key.
pub fn sign_binding(
    device: &DeviceIdentity,
    relay_fp: &Hash,
    member: &MemberId,
    storage_key: &KemPublicKey,
) -> Result<Signature> {
    device.sign(
        BIND_CONTEXT,
        &binding_message(relay_fp, member, &storage_key_hash(storage_key)),
    )
}

/// Whether `sig` binds `member` with `storage_key` at the relay of `relay_fp` to the device
/// whose device key is `device_key`.
pub fn binding_verifies(
    device_key: &VerifyingKey,
    relay_fp: &Hash,
    member: &MemberId,
    storage_key: &KemPublicKey,
    sig: &Signature,
) -> bool {
    device_key
        .verify(
            BIND_CONTEXT,
            &binding_message(relay_fp, member, &storage_key_hash(storage_key)),
            sig,
        )
        .is_ok()
}

/// Why a member is in a client's trust set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The client itself.
    Me,
    /// Its binding verifies against the anchor with this index.
    Paired(usize),
    /// Confirmed (for its current storage key) by this member of the set.
    Vouched(MemberId),
}

/// The trust set of the client `me`, given the device keys of its anchors (paired devices with
/// the level Own or Trusted that are not blocked). See the module docs.
pub fn trusted(state: &State, me: &MemberId, anchors: &[VerifyingKey]) -> BTreeMap<MemberId, Why> {
    let mut set = BTreeMap::new();
    if state.status_of(me) == Some(Status::Active) {
        set.insert(*me, Why::Me);
    }
    // Active members with a storage key, and its hash.
    let candidates: BTreeMap<MemberId, Hash> = state
        .members()
        .iter()
        .filter(|(_, m)| m.status == Status::Active)
        .filter_map(|(id, m)| Some((*id, storage_key_hash(m.storage_key.as_ref()?))))
        .collect();
    for (id, m) in state.members() {
        if set.contains_key(id) || !candidates.contains_key(id) {
            continue;
        }
        let (Some(sig), Some(key)) = (&m.binding, &m.storage_key) else {
            continue;
        };
        if let Some(i) = anchors
            .iter()
            .position(|a| binding_verifies(a, state.relay_fp(), id, key, sig))
        {
            set.insert(*id, Why::Paired(i));
        }
    }
    // voucher → the members it vouched for, for their current storage key.
    let mut vouched: BTreeMap<MemberId, BTreeSet<MemberId>> = BTreeMap::new();
    for (id, hash) in &candidates {
        if let Some(m) = state.member(id) {
            for (voucher, h) in &m.vouches {
                // The client's own vouches are for others; its own trust is its anchors.
                if h == hash && voucher != me {
                    vouched.entry(*voucher).or_default().insert(*id);
                }
            }
        }
    }
    let mut queue: VecDeque<MemberId> = set.keys().copied().collect();
    while let Some(voucher) = queue.pop_front() {
        for id in vouched.get(&voucher).into_iter().flatten() {
            if !set.contains_key(id) {
                set.insert(*id, Why::Vouched(voucher));
                queue.push_back(*id);
            }
        }
    }
    set
}

/// Whether `member` is confirmed in `folder` for a client whose trust set is `trusted`: it is
/// in the set and holds or held a key of the folder that a member of the set wrapped, for an
/// epoch a member of the set started, later in the log than its last loss of READ on the
/// folder (`Folder::lost`). A loss (rights taken or inherited away, a block, a removal) voids
/// every confirmation before it, whatever gives the access back: only a new wrap by a trusted
/// member – "Confirm device" – counts again.
pub fn confirmed_in(
    state: &State,
    folder: &FolderId,
    member: &MemberId,
    trusted: impl Fn(&MemberId) -> bool,
) -> bool {
    let Some(f) = state.folder(folder) else {
        return false;
    };
    let lost = f.lost.get(member).copied();
    trusted(member)
        && f.wrapped_by.iter().any(|((epoch, recipient), wrapper)| {
            recipient == member
                && trusted(wrapper)
                && f.started_by.get(epoch).is_some_and(&trusted)
                && f.wrapped_at
                    .get(&(*epoch, *recipient))
                    .is_some_and(|at| lost.is_none_or(|l| *at > l))
        })
}
