// SPDX-License-Identifier: GPL-3.0-or-later
//! Relay management ("team") on Patina's side; the rules and the cryptography are
//! `patina_link::team`, the relay side is `patina-relay` (see `docs/relay-management.md`).
//!
//! Per registered relay Patina keeps a [`ledger::Slot`]: the team log as verified so far
//! (both signatures, the hash chain and every rule, through `State::apply`), the genesis hash
//! and newest head pinned in the keyring ([`keys`]), the relay's answer about this device and,
//! for approvers, the approval queue. [`ledger::sync`] brings it up to date over a short
//! connection ([`transport`]); [`ledger::act`] signs one change with this device's access key
//! for that relay and appends it (signing again on `Stale`). Verified entries are cached in
//! Patina's state folder (`team/<relay>.log`, mode 600): they are signed public data and are
//! verified again when loaded.
//!
//! **For the team library (shared storage).** What it needs from here:
//! - the verified state of a relay: [`app::Manager::slot`] → [`ledger::Slot::ledger`] →
//!   [`ledger::Ledger::state`] (folders, rights, epochs, wrapped keys, members' keys),
//! - this device's member id: `MemberId(access_key.verifier())` ([`ledger::Slot::me`]),
//! - this device's storage key: [`ledger::storage_key`] (made and kept in the keyring on first
//!   use; published by [`ledger::sync`] once the device is an Active member) – with it
//!   `patina_link::team::crypto::unwrap_folder_key` opens the folder keys of
//!   `State::wrapped_key`,
//! - changes (folders, rights, folder keys): [`ledger::act`] with the `Action`,
//! - other requests (List/Get/Put/Delete) go over the same [`transport::Transport`]; check
//!   envelopes with `State::check_envelope` before `Envelope::open`, and hand out, take and
//!   trust folder keys only along this device's end-to-end trust set ([`trust`]) – the
//!   relay's roles never count.

pub mod app;
pub mod cache;
pub mod keys;
pub mod ledger;
pub mod page;
pub mod share;
pub mod share_app;
pub mod share_page;
pub mod transport;
pub mod trust;
pub mod trust_page;
pub mod view;

#[cfg(test)]
mod share_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod trust_tests;
