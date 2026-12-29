//! Relay management ("team") and the shared storage: the signed, append-only team log, the
//! rules every relay and client apply to it, the cryptography of shared folders, and the
//! bodies of the relay's `Team` frames. Pure computation – no I/O, no threads, no clock.
//!
//! **What.** A relay's members are the devices' access keys for that relay ([`MemberId`] =
//! the key's verifier; no device identity reaches the relay). Every change – approving a
//! device, roles, blocking, features, settings, folders, rights, folder keys – is an
//! [`Entry`] of a hash chain: signed by the acting member's access key (hybrid Ed25519 +
//! ML-DSA-87, committing to `seq` and the previous hash) and countersigned by the relay
//! identity. [`State`] is the fold of the log; [`State::apply`] enforces who may do what.
//!
//! **Why.** The relay operator must not be able to rewrite history or act as a member
//! unnoticed: clients verify the whole chain with the same rules ([`verify_chain`]) and pin
//! the genesis hash on first contact. Shared objects are end-to-end encrypted with per-folder
//! keys ([`crypto`]) that are wrapped for each reader's storage key with the hybrid KEM
//! (ML-KEM-1024 + FrodoKEM-1344 + X25519).
//!
//! **Threat model, short.** The relay sees member verifiers, roles, rights, display names of
//! approved devices and invitations, the folder tree shape, object ids, versions, sizes
//! (padded) and times – never folder or object names, contents or keys. The operator can
//! always make a device Admin with a new admin code (relay CLI); that shows in the log as
//! `AdminByCode` for every member. The relay can withhold entries or objects (availability)
//! but not forge or reorder them; clients pin the newest verified head
//! ([`verify_chain_pinned`]) so a shortened or forked log fails. A removed member keeps what it
//! already decrypted and old folder keys; it cannot read anything written after the rekey.
//!
//! **The operator and folder keys.** Roles at the relay never decide who gets a folder key:
//! the operator can always make a device Admin (`AdminByCode`, flagged in
//! [`Member::admin_by_code`]) or bring in devices of its own. Clients hand keys only to, take
//! keys only from, and trust objects only of members in their own trust set ([`trust`]):
//! itself, members bound to its paired Own/Trusted devices (`Bind`), and members confirmed by
//! those (`Vouch`). A new recipient gets a key only after a person on a trusted device clicked
//! "Confirm device"; an epoch started by a member outside the set is not used for writing.

mod code;
pub mod crypto;
mod entry;
mod state;
pub mod trust;
mod types;
pub mod wire;

#[cfg(test)]
mod tests;

pub use code::{AdminCode, ADMIN_CODE_CHARS};
pub use entry::{genesis_prev, relay_fingerprint, Entry, Proposal, MAX_CLOCK_SKEW, MAX_ENTRY_LEN};
pub use state::{
    verify_chain, verify_chain_pinned, ApplyContext, Folder, Invite, Member, State, TeamError,
    TeamResult, STORAGE_KEY_INTERVAL,
};
pub use types::{
    is_format_char, valid_name, Action, Features, FolderId, Hash, InviteId, KeyCommit, MemberId,
    ObjectId, Rights, Role, Settings, Status, MAX_DEPTH, MAX_FOLDERS, MAX_MEMBERS, MAX_NAME_LEN,
    SEALED_NAME_LEN, WRAPPED_KEY_LEN,
};
