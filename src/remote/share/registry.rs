// SPDX-License-Identifier: GPL-3.0-or-later
//! The sharing's device store in the running application: the [`Registry`] of
//! `remote/devices` (paired devices, running connections, the evidence log), and the
//! [`ConnectionControl`] through which it tells the sharing about connections it ended.
//!
//! Connection ids are the registry's: the connection layer hands the sharing the registry's
//! [`ConnectionId`] of every connection ([`Registry::outgoing_as`], [`AccessGate::admit`]).
//!
//! [`AccessGate::admit`]: crate::remote::devices::access::AccessGate::admit

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use patina_link::{Fingerprint, Grant, Rights, TrustLevel};

use super::hub::{ConnId, Device, Devices, GuestInvite, InviteState};
use crate::i18n::tr;
use crate::remote::devices::access::{ConnectionControl, ConnectionId, Ending, Registry};
use crate::remote::devices::evidence::Event;
use crate::remote::devices::pairing::{Job, Phase, Rendezvous};

/// A guest's one-time code and the pairing behind it.
struct Pending {
    job: Job,
    /// The guest's end (Unix seconds).
    until: u64,
    /// Stored (the guest's fingerprint) or failed; set by the background thread that writes
    /// the pair secret into the keyring.
    outcome: Arc<Mutex<Option<Result<Fingerprint, String>>>>,
}

impl Pending {
    fn outcome(&self) -> Option<Result<Fingerprint, String>> {
        self.outcome
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn set(&self, outcome: Result<Fingerprint, String>) {
        *self.outcome.lock().unwrap_or_else(|p| p.into_inner()) = Some(outcome);
    }
}

/// [`Devices`] on the registry.
pub struct RegistryDevices {
    registry: Registry,
    rendezvous: Option<Arc<dyn Rendezvous>>,
    invites: BTreeMap<u64, Pending>,
    next: u64,
}

impl RegistryDevices {
    pub fn new(registry: Registry) -> Self {
        Self {
            registry,
            rendezvous: None,
            invites: BTreeMap::new(),
            next: 0,
        }
    }
}

impl Devices for RegistryDevices {
    fn device(&self, peer: &Fingerprint) -> Option<Device> {
        self.devices()
            .into_iter()
            .find(|device| device.fingerprint.ct_eq(peer))
    }

    fn devices(&self) -> Vec<Device> {
        self.registry
            .list()
            .into_iter()
            .filter(|listed| !listed.blocked && !listed.expired)
            .filter_map(|listed| {
                let level = listed.allowed_level?;
                Some(Device {
                    fingerprint: listed.fingerprint,
                    name: listed.name,
                    grant: Grant {
                        level,
                        rights: listed.grant.rights.intersection(level.max_rights()),
                        expires_at: listed.grant.expires_at,
                    },
                })
            })
            .collect()
    }

    fn allows(&self, conn: ConnId, peer: &Fingerprint, right: Rights, _now: u64) -> bool {
        // The registry reads the clock itself.
        self.registry
            .sharing_allows(ConnectionId(conn), peer, right)
    }

    fn invite_guest(&mut self, until: u64) -> Result<GuestInvite, String> {
        let me = self.registry.identity().ok_or_else(|| {
            tr("Create the keys of this device first (Settings, Remote access).").to_owned()
        })?;
        let rendezvous = self
            .rendezvous
            .clone()
            .ok_or_else(|| tr("No relay or direct path is set up for pairing yet.").to_owned())?;
        let job = Job::show(me, rendezvous, true)?;
        let code = job
            .shown
            .as_ref()
            .and_then(|shown| shown.typed.clone())
            .ok_or_else(|| tr("No pairing code could be made.").to_owned())?;
        self.next += 1;
        self.invites.insert(
            self.next,
            Pending {
                job,
                until,
                outcome: Arc::default(),
            },
        );
        Ok(GuestInvite {
            id: self.next,
            code,
        })
    }

    fn invite_state(&self, id: u64) -> InviteState {
        let Some(pending) = self.invites.get(&id) else {
            return InviteState::Failed(tr("The code is no longer valid.").to_owned());
        };
        match pending.outcome() {
            Some(Ok(peer)) => return InviteState::Paired(peer),
            Some(Err(why)) => return InviteState::Failed(why),
            None => {}
        }
        match pending.job.phase() {
            Phase::Waiting => InviteState::Waiting,
            Phase::Compare(digits) => InviteState::Compare(digits),
            Phase::Failed(why) => InviteState::Failed(why),
        }
    }

    fn confirm_invite(&mut self, id: u64, matches: bool) -> Result<(), String> {
        let Some(pending) = self.invites.get_mut(&id) else {
            return Err(tr("The code is no longer valid.").to_owned());
        };
        if !matches {
            pending.job.abort();
            self.registry.pairing_aborted("the digits differed");
            pending.set(Err(
                tr("The digits differed: the code is used up.").to_owned()
            ));
            return Ok(());
        }
        let record = pending
            .job
            .confirm()
            .ok_or_else(|| tr("The pairing is no longer there; start again.").to_owned())?;
        let grant = Grant {
            level: TrustLevel::Guest,
            // The right to type is a ceiling only: the sharer releases it per share.
            rights: TrustLevel::Guest.max_rights(),
            expires_at: Some(pending.until),
        };
        let name = format!("{} {id}", tr("Guest"));
        // The keyring (D-Bus, perhaps an unlock prompt) never on the UI thread.
        let (registry, outcome) = (self.registry.clone(), pending.outcome.clone());
        std::thread::spawn(move || {
            let stored = registry
                .store_pairing(&record, &name, grant)
                .map(|()| record.peer.fingerprint());
            *outcome.lock().unwrap_or_else(|p| p.into_inner()) = Some(stored);
        });
        Ok(())
    }

    fn cancel_invite(&mut self, id: u64) {
        if let Some(pending) = self.invites.remove(&id) {
            if !matches!(pending.outcome(), Some(Ok(_))) {
                pending.job.abort();
            }
        }
    }

    fn end_guest_grants(&mut self) {
        let now = crate::clock::now_secs();
        for listed in self.registry.list() {
            if listed.grant.level == TrustLevel::Guest && !listed.expired {
                let grant = Grant {
                    expires_at: Some(now),
                    ..listed.grant
                };
                // Refused only where the policy keeps guests out anyway.
                let _ = self.registry.set_grant(&listed.fingerprint, grant);
            }
        }
        self.registry.sweep();
    }

    fn end_all(&mut self) {
        self.registry.end(None);
    }

    fn accept_peer_key(&mut self, _peer: &Fingerprint) {
        // The registry pins a rotation that is valid under the pinned root key by itself;
        // the user's answer only lets the sharing go on (and is logged by the hub).
    }

    fn record(&mut self, entry: &str) {
        self.registry.record(&Event::Sharing {
            text: entry.to_owned(),
        });
    }

    fn set_rendezvous(&mut self, rendezvous: Option<Arc<dyn Rendezvous>>) {
        self.rendezvous = rendezvous;
    }
}

/// What the registry tells the sharing: connections it ended (blocked, removed, expired,
/// policy, stopped). Rights changes need no message: the sharing asks the registry for every
/// frame and every tick.
#[derive(Default)]
pub struct ShareControl {
    ended: Mutex<Vec<ConnId>>,
}

impl ShareControl {
    /// The connections ended since the last call.
    pub fn take(&self) -> Vec<ConnId> {
        std::mem::take(&mut *self.ended.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

impl ConnectionControl for ShareControl {
    fn end(&self, id: ConnectionId, _why: Ending) {
        self.ended
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(id.0);
    }

    fn rights_changed(&self, _: ConnectionId, _: Rights, _: Option<u64>) {}
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use patina_link::PairSecret;
    use zeroize::Zeroizing;

    use super::*;
    use crate::plugin::secret::SecretError;
    use crate::remote::devices::access::tests::{pair, registry};
    use crate::remote::devices::access::AccessGate;
    use crate::remote::devices::book::tests::identities;
    use crate::remote::devices::keys::{MemoryVault, Vault};
    use crate::remote::devices::pairing::memory::{Meeting, Shared};
    use crate::remote::devices::policy::DeviceRules;
    use crate::remote::paths::endpoint::tests::copy;
    use crate::remote::paths::pool::tests::wait_for;

    /// A keyring that takes its time to store a pair secret (as with an unlock prompt).
    struct SlowVault(MemoryVault);

    impl Vault for SlowVault {
        fn identity(&self, ask: bool) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
            self.0.identity(ask)
        }
        fn set_identity(&self, secret: &[u8]) -> Result<(), SecretError> {
            self.0.set_identity(secret)
        }
        fn pair_secret(
            &self,
            fingerprint: &Fingerprint,
            ask: bool,
        ) -> Result<Option<PairSecret>, SecretError> {
            self.0.pair_secret(fingerprint, ask)
        }
        fn set_pair_secret(
            &self,
            fingerprint: &Fingerprint,
            name: &str,
            secret: &PairSecret,
        ) -> Result<(), SecretError> {
            std::thread::sleep(Duration::from_millis(1500));
            self.0.set_pair_secret(fingerprint, name, secret)
        }
        fn delete_pair_secret(&self, fingerprint: &Fingerprint) -> Result<(), SecretError> {
            self.0.delete_pair_secret(fingerprint)
        }
    }

    #[test]
    fn confirming_a_guest_code_does_not_wait_for_the_keyring() {
        let registry = Registry::open(
            None,
            Arc::new(SlowVault(MemoryVault::default())),
            DeviceRules::unrestricted(),
            None,
            &mut Vec::new(),
        );
        registry.install_identity(copy(0)).unwrap();
        let mut devices = RegistryDevices::new(registry.clone());
        let meeting = Arc::new(Meeting::default());
        devices.set_rendezvous(Some(Arc::new(Shared(meeting.clone()))));
        let invite = devices
            .invite_guest(crate::clock::now_secs() + 3600)
            .unwrap();
        let _guest =
            Job::enter(Arc::new(copy(1)), Arc::new(Shared(meeting)), &invite.code).unwrap();
        wait_for("digits", || {
            matches!(devices.invite_state(invite.id), InviteState::Compare(_))
        });
        let started = Instant::now();
        devices.confirm_invite(invite.id, true).unwrap();
        assert!(
            started.elapsed() < Duration::from_millis(1000),
            "the UI thread waited for the keyring"
        );
        let guest = identities()[1].fingerprint();
        wait_for("paired", || {
            devices.invite_state(invite.id) == InviteState::Paired(guest)
        });
        assert!(registry.lookup(&guest).is_some());
    }

    #[test]
    fn the_registry_decides_ends_guests_and_logs_shares() {
        let registry = registry();
        let control = Arc::new(ShareControl::default());
        registry.add_control(control.clone());
        let own = pair(&registry, 1, TrustLevel::Own);
        let guest = pair(&registry, 2, TrustLevel::Guest);
        let mut devices = RegistryDevices::new(registry.clone());
        assert_eq!(devices.devices().len(), 2);
        assert_eq!(
            devices.device(&guest).unwrap().grant.rights,
            Rights::VIEW.union(Rights::TYPE)
        );
        // Every frame asks the registry: an outgoing connection to the own device.
        let identity = registry.peer(&own).unwrap().identity;
        let conn = registry
            .outgoing_as(None, &identity, "direct", Rights::VIEW, None)
            .unwrap();
        assert!(devices.allows(conn.0, &own, Rights::TYPE, 0));
        assert!(!devices.allows(conn.0, &guest, Rights::VIEW, 0));
        // The guest's grant ends (screen lock): it is no longer let in.
        devices.end_guest_grants();
        assert!(devices.device(&guest).is_none());
        assert!(registry.lookup(&guest).is_none());
        // Without a rendezvous no code is made; nothing is left behind.
        assert!(devices.invite_guest(u64::MAX).is_err());
        assert!(matches!(devices.invite_state(1), InviteState::Failed(_)));
        // The emergency stop ends every connection; the sharing hears of it.
        devices.end_all();
        assert!(registry.connections().is_empty());
        assert_eq!(control.take(), [conn.0]);
        devices.record("Pane \"build\" offered to Laptop");
        assert!(registry
            .written()
            .iter()
            .any(|line| line == "remote access: sharing: Pane \"build\" offered to Laptop"));
    }
}
