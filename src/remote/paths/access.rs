// SPDX-License-Identifier: GPL-3.0-or-later
//! The relay credentials in the system keyring (the Secret Service, as for plugin tokens and VPN
//! keys, see `keyring.rs`): one item per relay identity with the relay's access key and the
//! secret of this device's random address at that relay.
//!
//! Both are per relay and separate from the device identity: a relay never sees a device key,
//! and two relays never see the same access key or address, so they cannot link the device.
//! The address secret is what the relay derives the address from (`register`); a new one is a
//! new, unlinkable address ([`Credentials::new_address`]).
//!
//! Reads for the background (the session service while the window is closed) never ask to
//! unlock the keyring; reads that follow a click may.

use std::collections::HashMap;

use zeroize::Zeroizing;

use crate::keyring::{store_error, Keyring};
use crate::plugin::secret::SecretError;

use super::relays::RelayFingerprint;

/// The schema of the items (the `xdg:schema` attribute).
const SCHEMA: &str = "io.github.chrweiss123.Patina.RelayAccess";

fn attributes(relay: &RelayFingerprint) -> HashMap<&str, &str> {
    HashMap::from([
        ("xdg:schema", SCHEMA),
        ("application", "patina"),
        ("patina-relay", relay.as_str()),
    ])
}

/// What this device holds for one relay.
pub struct Credentials {
    /// The access key as the relay printed it (`prk1-…`).
    pub access_key: Zeroizing<String>,
    /// The secret of this device's address at the relay.
    pub address_secret: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credentials(..)")
    }
}

/// 32 fresh random bytes from the system.
pub fn random32() -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), out.as_mut())
        .expect("the system random generator failed");
    out
}

impl Credentials {
    /// Credentials with a fresh random address.
    pub fn new(access_key: Zeroizing<String>) -> Self {
        Self {
            access_key,
            address_secret: random32(),
        }
    }

    /// A new random address at the same relay (the old one is given up).
    pub fn new_address(&mut self) {
        self.address_secret = random32();
    }

    /// The text kept in the keyring.
    fn to_text(&self) -> Zeroizing<String> {
        let mut text = Zeroizing::new(String::with_capacity(160));
        text.push_str("key=");
        text.push_str(&self.access_key);
        text.push_str("\naddress=");
        for b in self.address_secret.iter() {
            text.push_str(&format!("{b:02x}"));
        }
        text.push('\n');
        text
    }

    fn from_text(text: &str) -> Option<Self> {
        let mut key = None;
        let mut secret = None;
        for line in text.lines() {
            match line.split_once('=') {
                Some(("key", v)) if !v.is_empty() && v.len() <= 256 => {
                    key = Some(Zeroizing::new(v.to_owned()))
                }
                Some(("address", v)) if v.len() == 64 && v.is_ascii() => {
                    let mut out = Zeroizing::new([0u8; 32]);
                    for (i, b) in out.iter_mut().enumerate() {
                        *b = u8::from_str_radix(&v[i * 2..i * 2 + 2], 16).ok()?;
                    }
                    secret = Some(out);
                }
                _ => return None,
            }
        }
        Some(Self {
            access_key: key?,
            address_secret: secret?,
        })
    }
}

/// Where relay credentials are kept (tests: in memory).
pub trait AccessStore: Send + Sync {
    /// The credentials for `relay`; `ask`: the keyring may ask to be unlocked (after a click).
    fn get(&self, relay: &RelayFingerprint, ask: bool) -> Result<Option<Credentials>, SecretError>;
    fn set(&self, relay: &RelayFingerprint, credentials: &Credentials) -> Result<(), SecretError>;
    fn delete(&self, relay: &RelayFingerprint) -> Result<(), SecretError>;
}

impl AccessStore for Keyring {
    fn get(&self, relay: &RelayFingerprint, ask: bool) -> Result<Option<Credentials>, SecretError> {
        let service = self.connect()?;
        let found = service
            .search_items(attributes(relay))
            .map_err(store_error)?;
        if found.unlocked.is_empty() && !found.locked.is_empty() {
            if !ask {
                return Err(SecretError::Locked);
            }
            let items: Vec<_> = found.locked.iter().collect();
            service.unlock_all(&items).map_err(store_error)?;
        }
        let Some(item) = found.unlocked.first().or(found.locked.first()) else {
            return Ok(None);
        };
        let secret = Zeroizing::new(item.get_secret().map_err(store_error)?);
        std::str::from_utf8(&secret)
            .ok()
            .and_then(Credentials::from_text)
            .map(Some)
            .ok_or_else(|| {
                SecretError::Failed(
                    crate::i18n::tr("The access key saved for this relay is not valid.").to_owned(),
                )
            })
    }

    fn set(&self, relay: &RelayFingerprint, credentials: &Credentials) -> Result<(), SecretError> {
        let service = self.connect()?;
        let collection = service.get_default_collection().map_err(store_error)?;
        collection.unlock().map_err(store_error)?;
        let text = credentials.to_text();
        let label = format!("Patina relay {}: access key", relay.short());
        let created = collection
            .create_item(
                &label,
                attributes(relay),
                text.as_bytes(),
                true,
                "text/plain",
            )
            .map_err(store_error)?;
        // A keyring that does not replace items keeps the old one too: remove it.
        let found = service
            .search_items(attributes(relay))
            .map_err(store_error)?;
        for item in found.unlocked.iter().chain(&found.locked) {
            if item.item_path != created.item_path {
                item.delete().map_err(store_error)?;
            }
        }
        Ok(())
    }

    fn delete(&self, relay: &RelayFingerprint) -> Result<(), SecretError> {
        let service = self.connect()?;
        let found = service
            .search_items(attributes(relay))
            .map_err(store_error)?;
        if !found.locked.is_empty() {
            let items: Vec<_> = found.locked.iter().collect();
            service.unlock_all(&items).map_err(store_error)?;
        }
        for item in found.unlocked.iter().chain(&found.locked) {
            item.delete().map_err(store_error)?;
        }
        Ok(())
    }
}

/// Tests: credentials in memory.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryStore(pub std::sync::Mutex<HashMap<String, String>>);

#[cfg(test)]
impl AccessStore for MemoryStore {
    fn get(
        &self,
        relay: &RelayFingerprint,
        _ask: bool,
    ) -> Result<Option<Credentials>, SecretError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(relay.as_str())
            .and_then(|text| Credentials::from_text(text)))
    }

    fn set(&self, relay: &RelayFingerprint, credentials: &Credentials) -> Result<(), SecretError> {
        self.0
            .lock()
            .unwrap()
            .insert(relay.as_str().to_owned(), credentials.to_text().to_string());
        Ok(())
    }

    fn delete(&self, relay: &RelayFingerprint) -> Result<(), SecretError> {
        self.0.lock().unwrap().remove(relay.as_str());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::paths::relays::tests::FP;

    #[test]
    fn credentials_round_trip_and_addresses_are_fresh() {
        let mut c = Credentials::new(Zeroizing::new("prk1-00ff".into()));
        let text = c.to_text();
        let back = Credentials::from_text(&text).unwrap();
        assert_eq!(*back.access_key, "prk1-00ff");
        assert_eq!(*back.address_secret, *c.address_secret);
        let old = *c.address_secret;
        c.new_address();
        assert_ne!(old, *c.address_secret);
        assert!(Credentials::from_text("key=a\nother=b\n").is_none());
        assert!(Credentials::from_text("key=a\n").is_none());
        assert_eq!(format!("{c:?}"), "Credentials(..)");
    }

    #[test]
    fn credentials_are_kept_per_relay_in_the_keyring() {
        let Some(bus) = crate::keyring::tests::start(true) else {
            return;
        };
        let keyring = Keyring::at(&bus.address);
        let relay = RelayFingerprint::parse(FP).unwrap();
        assert!(keyring.get(&relay, true).unwrap().is_none());
        let c = Credentials::new(Zeroizing::new("prk1-abcd".into()));
        keyring.set(&relay, &c).unwrap();
        keyring.set(&relay, &c).unwrap();
        let back = keyring.get(&relay, false).unwrap().unwrap();
        assert_eq!(*back.access_key, "prk1-abcd");
        assert_eq!(*back.address_secret, *c.address_secret);
        keyring.delete(&relay).unwrap();
        assert!(keyring.get(&relay, true).unwrap().is_none());
    }
}
