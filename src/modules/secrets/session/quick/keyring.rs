// SPDX-License-Identifier: GPL-3.0-or-later
//! `Q` in the system keyring (Secret Service), mode "keyring".

use std::collections::HashMap;

use zeroize::Zeroizing;

use super::{KeyHolder, QuickError, Unavailable};
use crate::keyring::Keyring;
use crate::modules::secrets::session::settings::QuickMode;

const SCHEMA: &str = "io.github.chrweiss123.Patina.QuickUnlock";

pub struct KeyringHolder {
    keyring: Keyring,
}

impl KeyringHolder {
    #[cfg(not(test))]
    pub fn session() -> KeyringHolder {
        KeyringHolder {
            keyring: Keyring::session(),
        }
    }

    #[cfg(test)]
    pub fn at(address: &str) -> KeyringHolder {
        KeyringHolder {
            keyring: Keyring::at(address),
        }
    }
}

fn attributes(label: &str) -> HashMap<&str, &str> {
    HashMap::from([
        ("xdg:schema", SCHEMA),
        ("application", "patina"),
        ("patina-quick", label),
    ])
}

fn failed(err: secret_service::Error) -> QuickError {
    use crate::plugin::secret::SecretError;
    match crate::keyring::store_error(err) {
        SecretError::Unavailable | SecretError::Locked => {
            QuickError::Unavailable(Unavailable::Keyring)
        }
        _ => QuickError::Failed,
    }
}

impl KeyHolder for KeyringHolder {
    fn mode(&self) -> QuickMode {
        QuickMode::Keyring
    }

    fn available(&self) -> Result<(), Unavailable> {
        let service = self.keyring.connect().map_err(|_| Unavailable::Keyring)?;
        let collection = service
            .get_default_collection()
            .map_err(|_| Unavailable::Keyring)?;
        // A locked keyring asks the user for the password: not something to do behind their
        // back in a lock that just happened.
        match collection.is_locked() {
            Ok(false) => Ok(()),
            _ => Err(Unavailable::Keyring),
        }
    }

    fn put(&self, label: &str, key: &[u8; 32]) -> Result<(), QuickError> {
        let service = self
            .keyring
            .connect()
            .map_err(|_| QuickError::Unavailable(Unavailable::Keyring))?;
        let collection = service.get_default_collection().map_err(failed)?;
        if collection.is_locked().map_err(failed)? {
            return Err(QuickError::Unavailable(Unavailable::Keyring));
        }
        collection
            .create_item(
                "Patina quick unlock",
                attributes(label),
                key,
                true,
                "application/octet-stream",
            )
            .map_err(failed)?;
        Ok(())
    }

    fn get(&self, label: &str) -> Result<Option<Zeroizing<[u8; 32]>>, QuickError> {
        let service = self
            .keyring
            .connect()
            .map_err(|_| QuickError::Unavailable(Unavailable::Keyring))?;
        let found = service.search_items(attributes(label)).map_err(failed)?;
        let Some(item) = found.unlocked.first() else {
            return if found.locked.is_empty() {
                Ok(None)
            } else {
                Err(QuickError::Unavailable(Unavailable::Keyring))
            };
        };
        let secret = Zeroizing::new(item.get_secret().map_err(failed)?);
        let key: [u8; 32] = secret
            .as_slice()
            .try_into()
            .map_err(|_| QuickError::Failed)?;
        Ok(Some(Zeroizing::new(key)))
    }

    fn labels(&self) -> Vec<String> {
        let Ok(service) = self.keyring.connect() else {
            return Vec::new();
        };
        let mine = HashMap::from([("xdg:schema", SCHEMA), ("application", "patina")]);
        let Ok(found) = service.search_items(mine) else {
            return Vec::new();
        };
        found
            .unlocked
            .iter()
            .chain(&found.locked)
            .filter_map(|item| item.get_attributes().ok()?.remove("patina-quick"))
            .collect()
    }

    fn delete(&self, label: &str) {
        let Ok(service) = self.keyring.connect() else {
            return;
        };
        let Ok(found) = service.search_items(attributes(label)) else {
            return;
        };
        for item in found.unlocked.iter().chain(&found.locked) {
            if item.delete().is_err() {
                log::warn!("secrets: a quick unlock key could not be removed from the keyring");
            }
        }
    }
}
