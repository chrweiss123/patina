// SPDX-License-Identifier: GPL-3.0-or-later
//! The keys of the VPN profiles in the system keyring (the Secret Service, as for plugin
//! tokens, see `keyring.rs`): one item per profile with the private key and the preshared keys
//! (see [`Secrets::to_text`]). They are written nowhere else, and read only when a tunnel starts.
//! Every call follows a click of the user, so the keyring may ask to be unlocked.

use std::collections::HashMap;

use crate::keyring::{store_error, Keyring};
use crate::plugin::secret::SecretError;

use super::Secrets;

/// The schema of the items (the `xdg:schema` attribute).
const SCHEMA: &str = "io.github.chrweiss123.Patina.VpnKeys";

fn attributes(profile: &str) -> HashMap<&str, &str> {
    HashMap::from([
        ("xdg:schema", SCHEMA),
        ("application", "patina"),
        ("patina-vpn", profile),
    ])
}

/// Where the keys of the profiles are kept (tests: a store in memory).
pub trait KeyStore: Send + Sync {
    /// The keys of `profile` with `peers` peers; `Ok(None)` when none are saved.
    fn get(&self, profile: &str, peers: usize) -> Result<Option<Secrets>, SecretError>;
    fn set(&self, profile: &str, secrets: &Secrets) -> Result<(), SecretError>;
    fn delete(&self, profile: &str) -> Result<(), SecretError>;
}

impl KeyStore for Keyring {
    fn get(&self, profile: &str, peers: usize) -> Result<Option<Secrets>, SecretError> {
        let service = self.connect()?;
        let found = service
            .search_items(attributes(profile))
            .map_err(store_error)?;
        if found.unlocked.is_empty() && !found.locked.is_empty() {
            // Starting a tunnel is a click: the keyring may ask.
            let items: Vec<_> = found.locked.iter().collect();
            service.unlock_all(&items).map_err(store_error)?;
        }
        let Some(item) = found.unlocked.first().or(found.locked.first()) else {
            return Ok(None);
        };
        let mut secret = item.get_secret().map_err(store_error)?;
        let secrets = std::str::from_utf8(&secret)
            .ok()
            .and_then(|text| Secrets::from_text(text, peers));
        super::wipe(&mut secret);
        secrets.map(Some).ok_or_else(|| {
            SecretError::Failed(
                crate::i18n::tr("The keys saved for this VPN profile are not valid.").to_owned(),
            )
        })
    }

    fn set(&self, profile: &str, secrets: &Secrets) -> Result<(), SecretError> {
        let service = self.connect()?;
        let collection = service.get_default_collection().map_err(store_error)?;
        collection.unlock().map_err(store_error)?;
        let mut text = secrets.to_text().into_bytes();
        let label = format!("Patina VPN profile “{profile}”: WireGuard keys");
        let created = collection.create_item(
            &label,
            attributes(profile),
            &text,
            true,
            "text/plain",
        );
        super::wipe(&mut text);
        let created = created.map_err(store_error)?;
        // A keyring that does not replace items keeps the old one too: remove it.
        let found = service
            .search_items(attributes(profile))
            .map_err(store_error)?;
        for item in found.unlocked.iter().chain(&found.locked) {
            if item.item_path != created.item_path {
                item.delete().map_err(store_error)?;
            }
        }
        Ok(())
    }

    fn delete(&self, profile: &str) -> Result<(), SecretError> {
        let service = self.connect()?;
        let found = service
            .search_items(attributes(profile))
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

/// Tests: keys in memory.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryStore(pub std::sync::Mutex<HashMap<String, String>>);

#[cfg(test)]
impl KeyStore for MemoryStore {
    fn get(&self, profile: &str, peers: usize) -> Result<Option<Secrets>, SecretError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(profile)
            .and_then(|text| Secrets::from_text(text, peers)))
    }

    fn set(&self, profile: &str, secrets: &Secrets) -> Result<(), SecretError> {
        self.0
            .lock()
            .unwrap()
            .insert(profile.to_owned(), secrets.to_text());
        Ok(())
    }

    fn delete(&self, profile: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().remove(profile);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_kept_per_profile_in_the_keyring() {
        let Some(bus) = crate::keyring::tests::start(true) else {
            return;
        };
        let keyring = Keyring::at(&bus.address);
        let secrets = Secrets {
            private_key: [3; 32],
            preshared: vec![Some([4; 32])],
        };
        assert_eq!(keyring.get("office", 1), Ok(None));
        keyring.set("office", &secrets).unwrap();
        assert_eq!(keyring.get("office", 1), Ok(Some(secrets.clone())));
        assert_eq!(keyring.get("lab", 1), Ok(None));
        // Saved again: still one item.
        keyring.set("office", &secrets).unwrap();
        let service = keyring.connect().unwrap();
        let all = service.search_items(attributes("office")).unwrap();
        assert_eq!(all.unlocked.len() + all.locked.len(), 1);
        keyring.delete("office").unwrap();
        assert_eq!(keyring.get("office", 1), Ok(None));
    }
}
