// SPDX-License-Identifier: GPL-3.0-or-later
//! Contact addresses: where a paired device finds this device at a relay the first time,
//! without a directory and without telling anybody else.
//!
//! For every pairing, relay and day, both devices can compute the same address key from the
//! pair secret: `HKDF-SHA-512(salt = "patina contact address v1", ikm = pair secret,
//! info = relay fingerprint ‖ responder fingerprint ‖ day)`, 32 bytes, the seed of a
//! `patina_link::AddressKey`; `day` is the UTC day number (Unix seconds / 86400) as 8 bytes,
//! big-endian. The responder registers that address (proving the key, as for any address);
//! the initiator sends its handshake there from its own random address. So:
//!
//! - a relay sees an address per pairing, relay and day, never one that recurs at another
//!   relay (the relay's fingerprint is in the derivation), for another pairing or on another
//!   day: relays cannot link a device's contact addresses to each other. One relay can,
//!   though: the device registers them on its one authenticated connection there (with its
//!   access key, next to its stable random address), so that relay sees which contact
//!   addresses belong to the same device, also across days (and, as any relay, who sends to
//!   them). They do not hide a device or its pairings from a relay it uses;
//! - only the two devices of a pairing know the address, and only they can register it;
//! - blocking or removing a device gives its contact addresses back at the next refresh.
//!
//! Around midnight UTC (the last and first [`OVERLAP`] of a day) the responder also holds the
//! neighbouring day's address, so clocks that differ by less than that still meet.
//!
//! The answers come from the responder's own random address at that relay (`access.rs`).

use std::sync::Arc;

use aws_lc_rs::hkdf;
use patina_link::{AddressKey, Fingerprint, PairSecret};
use zeroize::Zeroizing;

use super::relays::{Addr, Paths, Relay, RelayFingerprint};
use crate::remote::devices::access::Registry;

/// The most contact addresses registered at one relay (the relay allows 64 addresses per
/// connection by default; the device's own address and some room stay free).
pub const MAX_CONTACTS: usize = 48;

/// How long before and after midnight UTC the neighbouring day's address is held too.
pub const OVERLAP: u64 = 3600;

const DAY: u64 = 86_400;

/// The day number of `unix` seconds (for the initiator's address).
pub fn day_of(unix: u64) -> u64 {
    unix / DAY
}

/// The days whose contact addresses the responder holds at `unix` seconds: today first.
pub fn days_held(unix: u64) -> Vec<u64> {
    let (day, into) = (unix / DAY, unix % DAY);
    let mut days = vec![day];
    if into < OVERLAP {
        days.push(day.saturating_sub(1));
    }
    if into >= DAY - OVERLAP {
        days.push(day + 1);
    }
    days
}

fn unix_now() -> u64 {
    crate::clock::now_millis() / 1000
}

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

/// The contact address key of the pairing with `secret` for `responder` at `relay` on `day`.
pub fn contact_key(
    secret: &PairSecret,
    relay: &RelayFingerprint,
    responder: &Fingerprint,
    day: u64,
) -> AddressKey {
    let prk =
        hkdf::Salt::new(hkdf::HKDF_SHA512, b"patina contact address v1").extract(secret.as_bytes());
    let day = day.to_be_bytes();
    let info = [relay.as_str().as_bytes(), &responder.0, &day];
    let mut seed = Zeroizing::new([0u8; 32]);
    prk.expand(&info, Len32)
        .and_then(|okm| okm.fill(seed.as_mut()))
        .expect("32 bytes are within HKDF-SHA-512's output limit");
    AddressKey::from_bytes(&seed)
}

/// Today's contact address of `responder` at `relay` (the initiator's side).
pub fn contact_address(
    secret: &PairSecret,
    relay: &RelayFingerprint,
    responder: &Fingerprint,
) -> Addr {
    contact_key(secret, relay, responder, day_of(unix_now()))
        .address()
        .0
}

/// The contact addresses of this device (the responder) for its paired devices that are not
/// blocked and whose relay list (if the user gave one) includes the relay. Read anew at every
/// call: a new pairing, a block or a removal counts at the next refresh.
pub fn of_registry(registry: Registry, paths: Paths) -> Contacts {
    Arc::new(move |relay: &Relay| {
        let Some(me) = registry.fingerprint() else {
            return Vec::new();
        };
        let secrets: Vec<PairSecret> = registry
            .list()
            .into_iter()
            .filter(|d| !d.blocked && !d.expired && d.allowed_level.is_some())
            .filter(|d| {
                paths
                    .route(&hex(&d.fingerprint.0))
                    .is_none_or(|r| r.relays.is_empty() || r.relays.contains(&relay.name))
            })
            .filter_map(|d| registry.peer(&d.fingerprint))
            .map(|peer| peer.secret)
            .collect();
        // Today's addresses of all devices first, then the neighbouring day's.
        let mut keys = Vec::new();
        for day in days_held(unix_now()) {
            for secret in &secrets {
                if keys.len() < MAX_CONTACTS {
                    keys.push(contact_key(secret, &relay.fingerprint, &me, day));
                }
            }
        }
        keys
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
        let today = day_of(unix_now());
        assert_eq!(here, contact_key(&secret, &a, &pc, today).address().0);
        assert_ne!(
            contact_key(&secret, &a, &pc, today).address().0,
            contact_key(&secret, &a, &pc, today + 1).address().0
        );
        assert_ne!(here, contact_address(&secret, &b, &pc));
        assert_ne!(here, contact_address(&other, &a, &pc));
        assert_ne!(here, contact_address(&secret, &a, &laptop));
    }

    #[test]
    fn the_neighbouring_day_is_held_only_around_midnight() {
        let day = 20_000 * DAY;
        assert_eq!(days_held(day + DAY / 2), [20_000]);
        assert_eq!(days_held(day), [20_000, 19_999]);
        assert_eq!(days_held(day + OVERLAP - 1), [20_000, 19_999]);
        assert_eq!(days_held(day + OVERLAP), [20_000]);
        assert_eq!(days_held(day + DAY - OVERLAP), [20_000, 20_001]);
        assert_eq!(days_held(day + DAY - 1), [20_000, 20_001]);
        assert_eq!(day_of(day + DAY - 1), 20_000);
    }

    #[test]
    fn the_registry_gives_contacts_only_for_devices_that_may_connect() {
        let registry = target(TrustLevel::Own);
        let laptop = identities()[1].fingerprint();
        let mut r = relay("home");
        r.fingerprint = RelayFingerprint::parse(&format!("{:064x}", 7)).unwrap();
        let contacts = of_registry(registry.clone(), Paths::default());
        let keys = contacts(&r);
        assert_eq!(keys.len(), days_held(unix_now()).len());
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
