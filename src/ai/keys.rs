// SPDX-License-Identifier: GPL-3.0-or-later
//! The API keys of the AI providers: in the system keyring (Secret Service, `keyring.rs`), the
//! same store as the tokens of plugins, never in a file, a log or the settings.
//!
//! One item per provider in the slot `ai:<id>` (plugin names have no `:`, so no plugin's token
//! is in one of these slots), bound to the attribute [`KEY_ATTR`]. Reading never asks the user to
//! unlock the keyring; saving and removing follow a click and may.
//!
//! A key is bound to the address it was saved for: the item holds a fingerprint of the URL
//! before the key ([`bind`]), and a key is only handed out for that URL ([`unbind`]). A key
//! saved for another address (or by an older Patina, without one) is never sent: the user
//! enters it again. The wiki token of the documentation upload is bound the same way.

use crate::i18n::tr;
use crate::plugin::secret::{SecretError, SecretStore, Token, TokenState};

/// The key attribute of every provider's item.
pub const KEY_ATTR: &str = "ai-provider";
/// Hex digits of the URL's fingerprint kept before a key.
const FINGERPRINT: usize = 32;

/// The keyring slot of provider `id`.
pub fn slot(id: &str) -> String {
    format!("ai:{id}")
}

/// The fingerprint of `url` (its form without blanks and trailing slashes).
fn fingerprint(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    crate::plugin::repo::sha256_hex(url.as_bytes())[..FINGERPRINT].to_owned()
}

/// `secret` as the keyring keeps it, bound to `url`; `None` when it gets too long.
pub fn bind(url: &str, secret: &Token) -> Option<Token> {
    Token::new(&format!("{}#{}", fingerprint(url), secret.expose()))
}

/// What the keyring kept, read for `url`: the secret when it was saved for `url`, `None` when
/// it was saved for another address or without one.
pub fn unbind(url: &str, kept: &Token) -> Option<Token> {
    kept.expose()
        .split_once('#')
        .filter(|(print, _)| *print == fingerprint(url))
        .and_then(|(_, secret)| Token::new(secret))
}

/// A key of this provider is saved, but for another address.
fn other_address() -> SecretError {
    SecretError::Failed(
        tr("The API key was saved for another address of this provider; enter it again in Settings → AI assistant.")
            .to_owned(),
    )
}

/// The key of provider `id` for its URL `url`, if one is saved (for another address: an error).
pub fn get(store: &dyn SecretStore, id: &str, url: &str) -> Result<Option<Token>, SecretError> {
    match store.get(&slot(id), KEY_ATTR)? {
        None => Ok(None),
        Some(kept) => unbind(url, &kept).map(Some).ok_or_else(other_address),
    }
}

/// Whether a key for `url` is saved (one for another address counts as none).
pub fn state(store: &dyn SecretStore, id: &str, url: &str) -> Result<TokenState, SecretError> {
    match store.get(&slot(id), KEY_ATTR) {
        Ok(Some(kept)) if unbind(url, &kept).is_some() => Ok(TokenState::Set),
        Ok(_) => Ok(TokenState::NotSet),
        Err(SecretError::Locked) => Ok(TokenState::Locked),
        Err(error) => Err(error),
    }
}

/// Saves `key` for provider `id` at `url` (named `name` in the keyring's list).
pub fn set(
    store: &dyn SecretStore,
    id: &str,
    name: &str,
    url: &str,
    key: &Token,
) -> Result<(), SecretError> {
    let label = format!("Patina AI provider “{name}”: API key");
    let bound = bind(url, key)
        .ok_or_else(|| SecretError::Failed(tr("The key is too long to be saved.").to_owned()))?;
    store.set(&slot(id), KEY_ATTR, &label, &bound)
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
        let url = "https://api.example.org/v1";
        set(&store, "p1", "Cloud", url, &key).unwrap();
        assert_eq!(get(&store, "p1", url), Ok(Some(key.clone())));
        assert_eq!(
            get(&store, "p1", "https://api.example.org/v1/"),
            Ok(Some(key))
        );
        assert_eq!(get(&store, "p2", url), Ok(None));
        assert_eq!(state(&store, "p1", url), Ok(TokenState::Set));
        assert_eq!(store.kept("ai:p1").len(), 1);
        assert!(store.kept("p1").is_empty(), "never a plugin's slot");
        delete(&store, "p1").unwrap();
        assert_eq!(state(&store, "p1", url), Ok(TokenState::NotSet));
        assert_eq!(
            get(&MemoryStore::missing(), "p1", url),
            Err(SecretError::Unavailable)
        );
    }

    #[test]
    fn a_key_is_bound_to_the_address_it_was_saved_for() {
        let store = MemoryStore::default();
        let key = Token::new("sk-test-1").unwrap();
        set(&store, "p1", "Cloud", "https://a.example/v1", &key).unwrap();
        assert!(get(&store, "p1", "https://b.example/v1").is_err());
        assert_eq!(
            state(&store, "p1", "https://b.example/v1"),
            Ok(TokenState::NotSet)
        );
        // Saved without an address (an older Patina): never handed out.
        store.set("ai:p1", KEY_ATTR, "old", &key).unwrap();
        assert!(get(&store, "p1", "https://a.example/v1").is_err());
        let long = Token::new(&"k".repeat(crate::plugin::secret::MAX_TOKEN)).unwrap();
        assert!(bind("https://a.example", &long).is_none());
    }
}
