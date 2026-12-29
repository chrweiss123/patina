// SPDX-License-Identifier: GPL-3.0-or-later
//! The end-to-end trust anchor of relay sharing on Patina's side (the rules are
//! `patina_link::team::trust`). Roles at the relay never count: this device hands folder keys
//! only to, takes them only from, and trusts objects only of the members of its trust set –
//! itself, members bound to its paired devices with the level Own or Trusted (pairing with the
//! 8-digit comparison), and members confirmed by those.
//!
//! - [`Anchors`]: this device's identity (to sign its own binding) and the paired devices that
//!   count, taken from the device registry when a sharing job starts.
//! - [`TrustSet`]: the set for one verified state, with the [`Trust`] of every member.
//! - [`new_devices`]: per folder, the members with READ that this device does not trust yet, or
//!   that it trusts but that hold no key of the folder's current epoch ("new device with
//!   access"); keys go to them only after "Confirm device" (`share::Op::Confirm`).

use std::collections::BTreeMap;
use std::sync::Arc;

use patina_link::sign::VerifyingKey;
use patina_link::team::trust::{self as rules, Why};
use patina_link::team::{FolderId, MemberId, Rights, State, Status};
use patina_link::{DeviceIdentity, Fingerprint};

use crate::i18n::{fill, tr};

/// A paired device whose binding counts (level Own or Trusted, not blocked).
#[derive(Clone, Debug)]
pub struct Anchor {
    pub name: String,
    pub fingerprint: Fingerprint,
    /// The pinned device key of its identity.
    pub key: VerifyingKey,
}

/// What a sharing job needs to know about this device and its paired devices.
#[derive(Clone, Default)]
pub struct Anchors {
    /// This device's identity (`None`: not created yet or the keyring is locked; then no
    /// binding is published).
    pub own: Option<Arc<DeviceIdentity>>,
    pub devices: Vec<Anchor>,
}

impl std::fmt::Debug for Anchors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Anchors")
            .field("own", &self.own.as_ref().map(|i| i.fingerprint()))
            .field("devices", &self.devices.len())
            .finish()
    }
}

impl Anchors {
    /// The anchors as the device registry has them now.
    pub fn of(registry: &crate::remote::devices::access::Registry) -> Self {
        Self {
            own: registry.identity(),
            devices: registry
                .team_anchors()
                .into_iter()
                .map(|(name, fingerprint, key)| Anchor {
                    name,
                    fingerprint,
                    key,
                })
                .collect(),
        }
    }
}

/// How this device sees a member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trust {
    /// This device.
    ThisDevice,
    /// Bound to one of this device's paired devices (Own or Trusted).
    Paired {
        /// The paired device's name in Remote access → Devices.
        name: String,
        /// Its short fingerprint.
        fingerprint: String,
    },
    /// Confirmed by a member this device trusts.
    Vouched {
        by: MemberId,
        /// The voucher's display name in the log (may be empty: Admins by code).
        by_name: String,
    },
    /// Not confirmed end to end: gets no keys from this device, its keys and objects are not
    /// used.
    Unconfirmed,
}

impl Trust {
    /// Whether the member is in the trust set.
    pub fn is_trusted(&self) -> bool {
        !matches!(self, Trust::Unconfirmed)
    }

    /// The text for the page (translated).
    pub fn label(&self) -> String {
        match self {
            Trust::ThisDevice => tr("this device").to_owned(),
            Trust::Paired { name, .. } => fill(tr("paired device “{name}”"), &[("name", name)]),
            Trust::Vouched { by, by_name } => {
                let who = if by_name.is_empty() {
                    by.short()
                } else {
                    by_name.clone()
                };
                fill(tr("confirmed by {who}"), &[("who", &who)])
            }
            Trust::Unconfirmed => tr("not confirmed").to_owned(),
        }
    }
}

/// The short fingerprint of a member people compare: its access key id in groups of four.
pub fn short_fingerprint(member: &MemberId) -> String {
    let hex = member.short();
    hex.as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The trust set of this device for one verified state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustSet {
    members: BTreeMap<MemberId, Trust>,
}

impl TrustSet {
    /// Computes the set (verifies the bindings against the anchors: a few hybrid signature
    /// checks per member, so once per job, not per frame).
    pub fn compute(state: &State, me: &MemberId, anchors: &Anchors) -> Self {
        let keys: Vec<VerifyingKey> = anchors.devices.iter().map(|a| a.key.clone()).collect();
        let members = rules::trusted(state, me, &keys)
            .into_iter()
            .map(|(id, why)| {
                let trust = match why {
                    Why::Me => Trust::ThisDevice,
                    Why::Paired(i) => {
                        let a = &anchors.devices[i];
                        Trust::Paired {
                            name: a.name.clone(),
                            fingerprint: a.fingerprint.short(),
                        }
                    }
                    Why::Vouched(by) => Trust::Vouched {
                        by,
                        by_name: state
                            .member(&by)
                            .map(|m| m.name.clone())
                            .unwrap_or_default(),
                    },
                };
                (id, trust)
            })
            .collect();
        Self { members }
    }

    /// How this device sees `member`.
    pub fn of(&self, member: &MemberId) -> Trust {
        self.members
            .get(member)
            .cloned()
            .unwrap_or(Trust::Unconfirmed)
    }

    /// Whether `member` is in the set.
    pub fn contains(&self, member: &MemberId) -> bool {
        self.members.contains_key(member)
    }

    /// Whether this device trusts nobody but itself yet: then the page shows the hint to pair
    /// devices (Remote access → Devices).
    pub fn only_me(&self) -> bool {
        self.members.values().all(|t| *t == Trust::ThisDevice)
    }
}

/// A member with access to a folder whose device this device has not confirmed with a key yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewDevice {
    pub folder: FolderId,
    pub member: MemberId,
    /// Its display name in the log (may be empty: Admins by code).
    pub name: String,
    /// [`short_fingerprint`].
    pub fingerprint: String,
    pub trust: Trust,
    /// It already holds a key of the current epoch (from somebody else).
    pub has_key: bool,
    /// This device may confirm it here: the member is trusted, this device manages the folder
    /// and holds its current key from a trusted member.
    pub can_confirm: bool,
}

/// Every (folder, member) with READ where the member is not this device and either is not in
/// the trust set, or is but holds no key of the current epoch. `has_key(folder)`: this device
/// holds a usable (trusted) key of the folder's current epoch.
pub fn new_devices(
    state: &State,
    me: &MemberId,
    trust: &TrustSet,
    has_key: &dyn Fn(&FolderId) -> bool,
) -> Vec<NewDevice> {
    let mut out = Vec::new();
    for (folder, f) in state.folders() {
        let manage = state.effective_rights(me, folder).contains(Rights::MANAGE);
        let mine = has_key(folder);
        for (id, m) in state.members() {
            if id == me
                || m.status != Status::Active
                || !state.effective_rights(id, folder).contains(Rights::READ)
            {
                continue;
            }
            let t = trust.of(id);
            let held = state.wrapped_key(folder, f.epoch, id).is_some();
            if t.is_trusted() && held {
                continue;
            }
            out.push(NewDevice {
                folder: *folder,
                member: *id,
                name: m.name.clone(),
                fingerprint: short_fingerprint(id),
                can_confirm: t.is_trusted()
                    && manage
                    && mine
                    && m.storage_key.is_some()
                    && !state.needs_rekey(folder),
                trust: t,
                has_key: held,
            });
        }
    }
    out
}
