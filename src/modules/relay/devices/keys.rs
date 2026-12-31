// SPDX-License-Identifier: GPL-3.0-or-later
//! The secrets of the remote access in the system keyring (the Secret Service, as for plugin
//! tokens and VPN keys, see `keyring.rs`), never in a file:
//!
//! - this device's identity: the seeds of its root key, device key and KEM keys
//!   (`DeviceIdentity::secret_bytes`), one item;
//! - per paired device the 256-bit pair secret from the pairing, one item each, found by the
//!   device's fingerprint.
//!
//! Reading never asks to unlock the keyring unless `ask` is set (that follows a click); saving
//! and removing follow clicks and may ask. Secrets read are handed out in `Zeroizing` buffers.

use std::collections::HashMap;

use patina_link::{Fingerprint, PairSecret};
#[cfg(not(fuzzing))]
use patina_relay::codes::hex;
use zeroize::Zeroizing;

use crate::i18n::tr;
#[cfg(not(fuzzing))]
use crate::keyring::{store_error, Keyring};
use crate::plugin::secret::SecretError;

#[cfg(not(fuzzing))]
pub(crate) const IDENTITY_SCHEMA: &str = "io.github.chrweiss123.Patina.RemoteIdentity";
#[cfg(not(fuzzing))]
pub(crate) const PAIR_SCHEMA: &str = "io.github.chrweiss123.Patina.RemotePairSecret";
#[cfg(not(fuzzing))]
const CONTENT_TYPE: &str = "application/octet-stream";

/// Where the secrets of the remote access are kept (tests: in memory).
pub trait Vault: Send + Sync {
    /// This device's identity secret; `Ok(None)` when there is none yet.
    fn identity(&self, ask: bool) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError>;
    fn set_identity(&self, secret: &[u8]) -> Result<(), SecretError>;
    /// The pair secret of the device with `fingerprint`; `Ok(None)` when there is none.
    fn pair_secret(
        &self,
        fingerprint: &Fingerprint,
        ask: bool,
    ) -> Result<Option<PairSecret>, SecretError>;
    fn set_pair_secret(
        &self,
        fingerprint: &Fingerprint,
        name: &str,
        secret: &PairSecret,
    ) -> Result<(), SecretError>;
    fn delete_pair_secret(&self, fingerprint: &Fingerprint) -> Result<(), SecretError>;
}

/// What a keyring failure means for the remote access.
pub fn message(error: &SecretError) -> String {
    match error {
        SecretError::Unavailable => tr(
            "No system keyring (Secret Service) found. Remote access keeps its keys only there.",
        )
        .to_owned(),
        other => other.message(),
    }
}

#[cfg(not(fuzzing))]
impl Keyring {
    /// The one item with `attributes` (unlocking it first when `ask`), its secret (also for
    /// the relay credentials, `remote/paths/access.rs`).
    pub(crate) fn read_item(
        &self,
        attributes: HashMap<&str, &str>,
        ask: bool,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        let service = self.connect()?;
        let found = service.search_items(attributes).map_err(store_error)?;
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
        Ok(Some(Zeroizing::new(
            item.get_secret().map_err(store_error)?,
        )))
    }

    /// Saves one item with `attributes` (replacing every other with them).
    pub(crate) fn write_item(
        &self,
        label: &str,
        attributes: HashMap<&str, &str>,
        secret: &[u8],
        content_type: &str,
    ) -> Result<(), SecretError> {
        let service = self.connect()?;
        let collection = service.get_default_collection().map_err(store_error)?;
        collection.unlock().map_err(store_error)?;
        let created = collection
            .create_item(label, attributes.clone(), secret, true, content_type)
            .map_err(store_error)?;
        // A keyring that does not replace items keeps the old one too: remove it.
        let found = service.search_items(attributes).map_err(store_error)?;
        for item in found.unlocked.iter().chain(&found.locked) {
            if item.item_path != created.item_path {
                item.delete().map_err(store_error)?;
            }
        }
        Ok(())
    }

    pub(crate) fn delete_items(&self, attributes: HashMap<&str, &str>) -> Result<(), SecretError> {
        let service = self.connect()?;
        let found = service.search_items(attributes).map_err(store_error)?;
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

#[cfg(not(fuzzing))]
fn identity_attributes() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        ("xdg:schema", IDENTITY_SCHEMA),
        ("application", "patina"),
        ("patina-remote", "identity"),
    ])
}

#[cfg(not(fuzzing))]
fn pair_attributes(fingerprint: &str) -> HashMap<&str, &str> {
    HashMap::from([
        ("xdg:schema", PAIR_SCHEMA),
        ("application", "patina"),
        ("patina-remote-device", fingerprint),
    ])
}

#[cfg(not(fuzzing))]
fn pair_secret_of(bytes: &[u8]) -> Result<PairSecret, SecretError> {
    let bytes: &[u8; 32] = bytes.try_into().map_err(|_| {
        SecretError::Failed(tr("The saved key of a paired device is not valid.").to_owned())
    })?;
    Ok(PairSecret::from_bytes(bytes))
}

#[cfg(not(fuzzing))]
impl Vault for Keyring {
    fn identity(&self, ask: bool) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        self.read_item(identity_attributes(), ask)
    }

    fn set_identity(&self, secret: &[u8]) -> Result<(), SecretError> {
        self.write_item(
            "Patina remote access: this device's keys",
            identity_attributes(),
            secret,
            CONTENT_TYPE,
        )
    }

    fn pair_secret(
        &self,
        fingerprint: &Fingerprint,
        ask: bool,
    ) -> Result<Option<PairSecret>, SecretError> {
        let hex = hex(&fingerprint.0);
        self.read_item(pair_attributes(&hex), ask)?
            .map(|bytes| pair_secret_of(&bytes))
            .transpose()
    }

    fn set_pair_secret(
        &self,
        fingerprint: &Fingerprint,
        name: &str,
        secret: &PairSecret,
    ) -> Result<(), SecretError> {
        let hex = hex(&fingerprint.0);
        let label = format!("Patina remote access: paired device “{name}”");
        self.write_item(
            &label,
            pair_attributes(&hex),
            secret.as_bytes(),
            CONTENT_TYPE,
        )
    }

    fn delete_pair_secret(&self, fingerprint: &Fingerprint) -> Result<(), SecretError> {
        let hex = hex(&fingerprint.0);
        self.delete_items(pair_attributes(&hex))
    }
}

/// The keyring of the session (tests: one in memory).
#[cfg(not(any(test, fuzzing)))]
pub fn session_vault() -> std::sync::Arc<dyn Vault> {
    std::sync::Arc::new(Keyring::session())
}

#[cfg(test)]
pub fn session_vault() -> std::sync::Arc<dyn Vault> {
    std::sync::Arc::new(MemoryVault::default())
}

/// Tests: secrets in memory.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryVault {
    pub identity: std::sync::Mutex<Option<Vec<u8>>>,
    pub pairs: std::sync::Mutex<HashMap<[u8; 32], [u8; 32]>>,
}

#[cfg(test)]
impl Vault for MemoryVault {
    fn identity(&self, _ask: bool) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        Ok(self.identity.lock().unwrap().clone().map(Zeroizing::new))
    }

    fn set_identity(&self, secret: &[u8]) -> Result<(), SecretError> {
        *self.identity.lock().unwrap() = Some(secret.to_vec());
        Ok(())
    }

    fn pair_secret(
        &self,
        fingerprint: &Fingerprint,
        _ask: bool,
    ) -> Result<Option<PairSecret>, SecretError> {
        Ok(self
            .pairs
            .lock()
            .unwrap()
            .get(&fingerprint.0)
            .map(PairSecret::from_bytes))
    }

    fn set_pair_secret(
        &self,
        fingerprint: &Fingerprint,
        _name: &str,
        secret: &PairSecret,
    ) -> Result<(), SecretError> {
        self.pairs
            .lock()
            .unwrap()
            .insert(fingerprint.0, *secret.as_bytes());
        Ok(())
    }

    fn delete_pair_secret(&self, fingerprint: &Fingerprint) -> Result<(), SecretError> {
        self.pairs.lock().unwrap().remove(&fingerprint.0);
        Ok(())
    }
}

#[cfg(all(test, not(fuzzing)))]
mod tests {
    use super::*;

    #[test]
    fn identity_and_pair_secrets_are_kept_in_the_keyring() {
        let Some(bus) = crate::keyring::tests::start(true) else {
            return;
        };
        let keyring = Keyring::at(&bus.address);
        assert_eq!(keyring.identity(false), Ok(None));
        keyring.set_identity(&[7; 96]).unwrap();
        keyring.set_identity(&[8; 96]).unwrap();
        assert_eq!(
            keyring
                .identity(false)
                .unwrap()
                .as_deref()
                .map(Vec::as_slice),
            Some(&[8u8; 96][..])
        );
        let service = keyring.connect().unwrap();
        let all = service.search_items(identity_attributes()).unwrap();
        assert_eq!(all.unlocked.len() + all.locked.len(), 1, "one item");
        let laptop = Fingerprint([1; 32]);
        let phone = Fingerprint([2; 32]);
        keyring
            .set_pair_secret(&laptop, "Laptop", &PairSecret::from_bytes(&[9; 32]))
            .unwrap();
        assert_eq!(
            keyring
                .pair_secret(&laptop, false)
                .unwrap()
                .map(|s| *s.as_bytes()),
            Some([9; 32])
        );
        assert!(keyring.pair_secret(&phone, false).unwrap().is_none());
        keyring.delete_pair_secret(&laptop).unwrap();
        assert!(keyring.pair_secret(&laptop, false).unwrap().is_none());
        // Locked: reading without asking says so and does not ask.
        keyring
            .set_pair_secret(&phone, "Phone", &PairSecret::from_bytes(&[3; 32]))
            .unwrap();
        service.get_default_collection().unwrap().lock().unwrap();
        assert!(matches!(
            keyring.pair_secret(&phone, false),
            Err(SecretError::Locked)
        ));
    }
}
