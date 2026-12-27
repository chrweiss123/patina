// SPDX-License-Identifier: GPL-3.0-or-later
//! Contact addresses: where a paired device finds this device at a relay the first time,
//! without a directory and without telling anybody else.
//!
//! For every pairing and every relay, both devices can compute the same address key from the
//! pair secret: `HKDF-SHA-512(salt = "patina contact address v1", ikm = pair secret,
//! info = relay fingerprint ‖ responder fingerprint)`, 32 bytes, the seed of a
//! `patina_link::AddressKey`. The responder registers that address (proving the key, as for
//! any address); the initiator sends its handshake there from its own random address. So:
//!
//! - a relay sees an address per pairing and relay, never one that recurs at another relay
//!   (the relay's fingerprint is in the derivation) or for another pairing;
//! - only the two devices of a pairing know the address, and only they can register it;
//! - blocking or removing a device takes its contact addresses away at the next refresh.
//!
//! The answers come from the responder's own random address at that relay (`access.rs`).

use std::sync::Arc;

use patina_link::{AddressKey, Fingerprint, PairSecret};
use ring::hkdf;
use zeroize::Zeroizing;

use super::relays::{Addr, Paths, Relay, RelayFingerprint};
use crate::remote::devices::access::Registry;

/// The most contact addresses registered at one relay (the relay allows 64 addresses per
/// connection by default; the device's own address and some room stay free).
pub const MAX_CONTACTS: usize = 48;

/// The contact address keys this device registers at a relay.
pub type Contacts = Arc<dyn Fn(&Relay) -> Vec<AddressKey> + Send + Sync>;

/// No contact addresses (tests, the pairing).
pub fn none() -> Contacts {
    Arc::new(|_| Vec::new())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Len32;

impl hkdf::KeyType for Len32 {
    fn len(&self) -> usize {
        32
    }
}

/// The contact address key of the pairing with `secret` for `responder` at `relay`.
pub fn contact_key(
    secret: &PairSecret,
    relay: &RelayFingerprint,
    responder: &Fingerprint,
) -> AddressKey {
    let prk =
        hkdf::Salt::new(hkdf::HKDF_SHA512, b"patina contact address v1").extract(secret.as_bytes());
    let info = [relay.as_str().as_bytes(), &responder.0];
    let mut seed = Zeroizing::new([0u8; 32]);
    prk.expand(&info, Len32)
        .and_then(|okm| okm.fill(seed.as_mut()))
        .expect("32 bytes are within HKDF-SHA-512's output limit");
    AddressKey::from_bytes(&seed)
}

/// The contact address of `responder` at `relay` (the initiator's side).
pub fn contact_address(
    secret: &PairSecret,
    relay: &RelayFingerprint,
    responder: &Fingerprint,
) -> Addr {
    contact_key(secret, relay, responder).address().0
}

/// The contact addresses of this device (the responder) for its paired devices that are not
/// blocked and whose relay list (if the user gave one) includes the relay. Read anew at every
/// call: a new pairing, a block or a removal counts at the next refresh.
pub fn of_registry(registry: Registry, paths: Paths) -> Contacts {
    Arc::new(move |relay: &Relay| {
        let Some(me) = registry.fingerprint() else {
            return Vec::new();
        };
        registry
            .list()
            .into_iter()
            .filter(|d| !d.blocked && !d.expired && d.allowed_level.is_some())
            .filter(|d| {
                paths
                    .route(&hex(&d.fingerprint.0))
                    .is_none_or(|r| r.relays.is_empty() || r.relays.contains(&relay.name))
            })
            .filter_map(|d| registry.peer(&d.fingerprint))
            .take(MAX_CONTACTS)
            .map(|peer| contact_key(&peer.secret, &relay.fingerprint, &me))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use patina_link::TrustLevel;

    use super::*;
    use crate::remote::devices::book::tests::identities;
    use crate::remote::paths::endpoint::tests::target;
    use crate::remote::paths::relays::tests::relay;

    #[test]
    fn both_sides_compute_the_same_address_and_it_differs_per_relay_pairing_and_direction() {
        let secret = PairSecret::from_bytes(&[1; 32]);
        let other = PairSecret::from_bytes(&[2; 32]);
        let (pc, laptop) = (identities()[0].fingerprint(), identities()[1].fingerprint());
        let a = RelayFingerprint::parse(&format!("{:064x}", 1)).unwrap();
        let b = RelayFingerprint::parse(&format!("{:064x}", 2)).unwrap();
        let here = contact_address(&secret, &a, &pc);
        assert_eq!(here, contact_key(&secret, &a, &pc).address().0);
        assert_ne!(here, contact_address(&secret, &b, &pc));
        assert_ne!(here, contact_address(&other, &a, &pc));
        assert_ne!(here, contact_address(&secret, &a, &laptop));
    }

    #[test]
    fn the_registry_gives_contacts_only_for_devices_that_may_connect() {
        let registry = target(TrustLevel::Own);
        let laptop = identities()[1].fingerprint();
        let mut r = relay("home");
        r.fingerprint = RelayFingerprint::parse(&format!("{:064x}", 7)).unwrap();
        let contacts = of_registry(registry.clone(), Paths::default());
        let keys = contacts(&r);
        assert_eq!(keys.len(), 1);
        let secret = PairSecret::from_bytes(&[1; 32]);
        assert_eq!(
            keys[0].address().0,
            contact_address(&secret, &r.fingerprint, &identities()[0].fingerprint())
        );
        // A device limited to other relays has no contact address here.
        let mut paths = Paths::default();
        paths
            .devices
            .push(crate::remote::paths::relays::DeviceRoute {
                device: hex(&laptop.0),
                relays: vec!["work".into()],
                ..Default::default()
            });
        assert!(of_registry(registry.clone(), paths)(&r).is_empty());
        registry.set_blocked(&laptop, true);
        assert!(contacts(&r).is_empty());
    }
}
