// SPDX-License-Identifier: GPL-3.0-or-later
//! The API keys of the AI providers: in the system keyring (Secret Service, `keyring.rs`), the
//! same store as the tokens of plugins, never in a file, a log or the settings.
//!
//! One item per provider in the slot `ai:<id>` (plugin names have no `:`, so no plugin's token
//! is in one of these slots), bound to the attribute [`KEY_ATTR`]. Reading never asks the user to
//! unlock the keyring; saving and removing follow a click and may.

use crate::plugin::secret::{SecretError, SecretStore, Token, TokenState};

/// The key attribute of every provider's item.
pub const KEY_ATTR: &str = "ai-provider";

/// The keyring slot of provider `id`.
pub fn slot(id: &str) -> String {
    format!("ai:{id}")
}

/// The key of provider `id`, if one is saved.
pub fn get(store: &dyn SecretStore, id: &str) -> Result<Option<Token>, SecretError> {
    store.get(&slot(id), KEY_ATTR)
}

pub fn state(store: &dyn SecretStore, id: &str) -> Result<TokenState, SecretError> {
    store.state(&slot(id), KEY_ATTR)
}

/// Saves `key` for provider `id` (named `name` in the keyring's list).
pub fn set(store: &dyn SecretStore, id: &str, name: &str, key: &Token) -> Result<(), SecretError> {
    let label = format!("Patina AI provider “{name}”: API key");
    store.set(&slot(id), KEY_ATTR, &label, key)
}

pub fn delete(store: &dyn SecretStore, id: &str) -> Result<(), SecretError> {
    store.delete(&slot(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::secret::MemoryStore;

    #[test]
    fn a_key_lives_in_its_providers_slot_only() {
        let store = MemoryStore::default();
        let key = Token::new("sk-test-1").unwrap();
        set(&store, "p1", "Cloud", &key).unwrap();
        assert_eq!(get(&store, "p1"), Ok(Some(key)));
        assert_eq!(get(&store, "p2"), Ok(None));
        assert_eq!(state(&store, "p1"), Ok(TokenState::Set));
        assert_eq!(store.kept("ai:p1").len(), 1);
        assert!(store.kept("p1").is_empty(), "never a plugin's slot");
        delete(&store, "p1").unwrap();
        assert_eq!(state(&store, "p1"), Ok(TokenState::NotSet));
        assert_eq!(
            get(&MemoryStore::missing(), "p1"),
            Err(SecretError::Unavailable)
        );
    }
}
