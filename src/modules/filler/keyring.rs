// SPDX-License-Identifier: GPL-3.0-or-later
//! The system keyring for the password filler (`password.rs`): the same Secret Service
//! connection as the plugin tokens (`keyring.rs`), reading items of any application by their
//! attributes. Searching and reading labels never ask to unlock anything; reading a secret
//! and unlocking follow a click or the shortcut.
//!
//! Limit: the `secret-service` crate decrypts the secret into buffers of its own that it does
//! not overwrite; Patina overwrites its copy ([`Secret`]) once it is written.

use std::collections::HashMap;

use crate::keyring::{store_error, Keyring};
use crate::modules::filler::password::{Item, PasswordStore, Secret};
use crate::plugin::secret::SecretError;

impl PasswordStore for Keyring {
    fn search(&self, attributes: &[(&str, &str)]) -> Result<Vec<Item>, SecretError> {
        let service = self.connect()?;
        let found = service
            .search_items(attributes.iter().copied().collect::<HashMap<_, _>>())
            .map_err(store_error)?;
        let mut items = Vec::new();
        for item in &found.unlocked {
            items.push(Item {
                id: item.item_path.to_string(),
                label: item.get_label().map_err(store_error)?,
                attributes: item.get_attributes().map_err(store_error)?,
                locked: false,
            });
        }
        for item in &found.locked {
            items.push(Item {
                id: item.item_path.to_string(),
                label: String::new(),
                attributes: HashMap::new(),
                locked: true,
            });
        }
        Ok(items)
    }

    fn secret(&self, id: &str) -> Result<Secret, SecretError> {
        let service = self.connect()?;
        let path = zbus::OwnedObjectPath::try_from(id.to_owned())
            .map_err(|error| SecretError::Failed(error.to_string()))?;
        let item = service.get_item_by_path(path).map_err(store_error)?;
        if item.is_locked().map_err(store_error)? {
            return Err(SecretError::Locked);
        }
        item.get_secret().map(Secret::new).map_err(store_error)
    }

    fn unlock(&self, ids: &[String]) -> Result<(), SecretError> {
        let service = self.connect()?;
        let mut items = Vec::new();
        for id in ids {
            let path = zbus::OwnedObjectPath::try_from(id.clone())
                .map_err(|error| SecretError::Failed(error.to_string()))?;
            items.push(service.get_item_by_path(path).map_err(store_error)?);
        }
        let items: Vec<_> = items.iter().collect();
        service.unlock_all(&items).map_err(store_error)
    }
}
