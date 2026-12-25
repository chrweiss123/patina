// SPDX-License-Identifier: GPL-3.0-or-later
//! The API token of a plugin (manifest `[secret]`): kept in the system keyring (Secret Service,
//! `keyring.rs`), never anywhere else, and never shown to the plugin. Patina reads it for a
//! request that asks for it and puts it into the header the manifest names, only for the servers
//! the token is bound to.
//!
//! A secret settings field (`settings.rs`) is one more token of the plugin in a slot of its own
//! ([`slot`]); everything below holds for each of them.
//!
//! One token per plugin, bound to the plugin's name and its signing key (another key: the token is
//! not found). An unsigned plugin has no key, so an install that does not keep the token (an
//! unsigned file, another key) removes it first. Without a keyring nothing is stored: there is no
//! fallback to a file or memory.
//!
//! Plain Rust (compiled in the fuzz crate too); the keyring itself is behind [`SecretStore`].

use crate::i18n::{fill, tr};

/// The longest token (bytes).
pub const MAX_TOKEN: usize = 4096;

/// A token as it may go into a header: 1 to [`MAX_TOKEN`] visible ASCII characters (no space,
/// no control characters: nothing can end the header line).
pub fn valid_token(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_TOKEN && text.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// A checked token. Its `Debug` shows nothing of it, and it has no `Display` or `Serialize`.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    /// `None` unless [`valid_token`].
    pub fn new(text: &str) -> Option<Token> {
        valid_token(text).then(|| Token(text.to_owned()))
    }

    /// The token itself, for the header and for scrubbing responses.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(***)")
    }
}

/// What the user types into the token field of the settings, before it is checked. Its `Debug`
/// shows nothing of it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretText(String);

impl SecretText {
    pub fn new(text: String) -> SecretText {
        SecretText(text)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The token, if the text is one (surrounding white space of a paste is dropped).
    pub fn token(&self) -> Option<Token> {
        Token::new(self.0.trim())
    }
}

impl std::fmt::Debug for SecretText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretText(***)")
    }
}

/// Whether a plugin's token is in the keyring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenState {
    Set,
    NotSet,
    /// It may be there, but the keyring is locked.
    Locked,
}

/// Why the keyring could not do it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretError {
    /// No Secret Service on the session bus (or no session bus).
    Unavailable,
    /// The keyring is locked (background calls never ask to unlock it).
    Locked,
    /// Anything else, with what the keyring said.
    Failed(String),
}

impl SecretError {
    pub fn message(&self) -> String {
        match self {
            SecretError::Unavailable => tr(
                "No system keyring (Secret Service) found. Patina does not save the token anywhere else.",
            )
            .to_owned(),
            SecretError::Locked => tr("The keyring is locked.").to_owned(),
            SecretError::Failed(detail) => fill(
                tr("The keyring failed: {error}"),
                &[("error", &super::shown(detail, 200))],
            ),
        }
    }
}

/// The keyring attribute a token is bound to: the plugin's public key line, or `unsigned`.
pub fn key_attr(key: Option<&str>) -> String {
    key.unwrap_or("unsigned").to_owned()
}

/// The keyring slot of a token (the `plugin` of [`SecretStore`]): `<plugin>` for the `[secret]`
/// token, `<plugin>/<field>` for a secret settings field. Plugin names have no `/`, so no slot
/// of one plugin is another plugin's.
pub fn slot(plugin: &str, setting: Option<&str>) -> String {
    match setting {
        Some(key) => format!("{plugin}/{key}"),
        None => plugin.to_owned(),
    }
}

/// Where tokens are kept: the Secret Service (`keyring.rs`); tests use [`MemoryStore`]. Called on
/// background threads only.
pub trait SecretStore: Send + Sync {
    /// The token of `plugin` bound to `key`. Never asks the user to unlock anything.
    fn get(&self, plugin: &str, key: &str) -> Result<Option<Token>, SecretError>;
    /// Whether it is there. Never asks the user to unlock anything.
    fn state(&self, plugin: &str, key: &str) -> Result<TokenState, SecretError>;
    /// Saves `token` for `plugin` and `key` under `label`, in place of every token the plugin had
    /// (the keyring may ask the user to unlock it: called on a user action only).
    fn set(&self, plugin: &str, key: &str, label: &str, token: &Token) -> Result<(), SecretError>;
    /// Removes every token of `plugin` (with any key). A locked one is unlocked first, so the
    /// keyring may ask the user: called on a user action only.
    fn delete(&self, plugin: &str) -> Result<(), SecretError>;
    /// Asks the user to unlock the keyring for the token of `plugin` (a user action).
    fn unlock(&self, plugin: &str, key: &str) -> Result<(), SecretError>;
}

/// Tests: tokens in memory, as a keyring would keep them, or no keyring at all.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryStore {
    /// (plugin, key) → (label, token)
    items: std::sync::Mutex<std::collections::BTreeMap<(String, String), (String, Token)>>,
    /// Acts as a locked keyring (until the user agrees to unlock it).
    pub locked: std::sync::atomic::AtomicBool,
    /// The user cancels the keyring's question to unlock it.
    pub refuse: std::sync::atomic::AtomicBool,
    /// Acts as if there were no keyring.
    pub missing: bool,
}

#[cfg(test)]
impl MemoryStore {
    /// No keyring at all.
    pub fn missing() -> MemoryStore {
        MemoryStore {
            missing: true,
            ..MemoryStore::default()
        }
    }

    /// The labels and tokens kept for `plugin`.
    pub fn kept(&self, plugin: &str) -> Vec<(String, String)> {
        self.items
            .lock()
            .unwrap()
            .iter()
            .filter(|((name, _), _)| name == plugin)
            .map(|(_, (label, token))| (label.clone(), token.expose().to_owned()))
            .collect()
    }

    fn open(&self) -> Result<(), SecretError> {
        if self.missing {
            return Err(SecretError::Unavailable);
        }
        if self.locked.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(SecretError::Locked);
        }
        Ok(())
    }

    /// A user action on a locked keyring asks to unlock it, as the Secret Service does; the user
    /// agrees unless `refuse`.
    fn ask(&self) -> Result<(), SecretError> {
        use std::sync::atomic::Ordering::Relaxed;
        if self.missing {
            return Err(SecretError::Unavailable);
        }
        if self.locked.load(Relaxed) {
            if self.refuse.load(Relaxed) {
                return Err(SecretError::Failed(
                    tr("The keyring's question was cancelled.").to_owned(),
                ));
            }
            self.locked.store(false, Relaxed);
        }
        Ok(())
    }
}

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn get(&self, plugin: &str, key: &str) -> Result<Option<Token>, SecretError> {
        self.open()?;
        let items = self.items.lock().unwrap();
        Ok(items
            .get(&(plugin.to_owned(), key.to_owned()))
            .map(|(_, token)| token.clone()))
    }

    fn state(&self, plugin: &str, key: &str) -> Result<TokenState, SecretError> {
        match self.get(plugin, key) {
            Ok(Some(_)) => Ok(TokenState::Set),
            Ok(None) => Ok(TokenState::NotSet),
            Err(SecretError::Locked) => Ok(TokenState::Locked),
            Err(error) => Err(error),
        }
    }

    fn set(&self, plugin: &str, key: &str, label: &str, token: &Token) -> Result<(), SecretError> {
        self.ask()?;
        self.delete(plugin)?;
        self.items.lock().unwrap().insert(
            (plugin.to_owned(), key.to_owned()),
            (label.to_owned(), token.clone()),
        );
        Ok(())
    }

    fn delete(&self, plugin: &str) -> Result<(), SecretError> {
        if self.missing {
            return Err(SecretError::Unavailable);
        }
        let mut items = self.items.lock().unwrap();
        // A locked token goes only once the keyring is unlocked; without one nothing is asked.
        if items.keys().any(|(name, _)| name == plugin) {
            self.ask()?;
        }
        items.retain(|(name, _), _| name != plugin);
        Ok(())
    }

    fn unlock(&self, _plugin: &str, _key: &str) -> Result<(), SecretError> {
        self.ask()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_visible_ascii_without_spaces() {
        assert!(valid_token("abc.DEF-123_~"));
        assert!(valid_token(&"x".repeat(MAX_TOKEN)));
        for bad in [
            String::new(),
            "x".repeat(MAX_TOKEN + 1),
            "a b".into(),
            "a\rb".into(),
            "a\nSet-Cookie: x".into(),
            "a\tb".into(),
            "tök".into(),
            "a\u{7f}".into(),
        ] {
            assert!(!valid_token(&bad), "{bad:?}");
            assert!(Token::new(&bad).is_none());
        }
        // A pasted token loses the white space around it, not inside.
        assert_eq!(
            SecretText::new("  tok3n\n".into()).token(),
            Token::new("tok3n")
        );
        assert!(SecretText::new("to k3n".into()).token().is_none());
    }

    #[test]
    fn nothing_of_a_token_shows_in_debug_output() {
        let token = Token::new("tok3n-secret").unwrap();
        assert_eq!(format!("{token:?}"), "Token(***)");
        let text = SecretText::new("tok3n-secret".into());
        assert_eq!(format!("{text:?}"), "SecretText(***)");
        assert_eq!(format!("{:?}", Some(text)), "Some(SecretText(***))");
        assert_eq!(key_attr(None), "unsigned");
        assert_eq!(key_attr(Some("RWQabc")), "RWQabc");
        assert_eq!(slot("feed", None), "feed");
        assert_eq!(slot("feed", Some("ticket-token")), "feed/ticket-token");
    }

    #[test]
    fn the_memory_store_keeps_one_token_per_plugin() {
        let store = MemoryStore::default();
        let token = Token::new("t1").unwrap();
        assert_eq!(store.state("feed", "K"), Ok(TokenState::NotSet));
        store.set("feed", "K", "Feed: API token", &token).unwrap();
        store
            .set("feed", "K2", "Feed: API token", &Token::new("t2").unwrap())
            .unwrap();
        assert_eq!(store.kept("feed").len(), 1, "the old one is replaced");
        assert_eq!(store.get("feed", "K"), Ok(None), "bound to the key");
        assert_eq!(store.get("other", "K2"), Ok(None), "and to the plugin");
        store
            .locked
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(store.get("feed", "K2"), Err(SecretError::Locked));
        assert_eq!(store.state("feed", "K2"), Ok(TokenState::Locked));
        store.unlock("feed", "K2").unwrap();
        assert_eq!(store.state("feed", "K2"), Ok(TokenState::Set));
        // Removing or saving while locked asks to unlock; a cancelled question keeps the token.
        use std::sync::atomic::Ordering::Relaxed;
        store.locked.store(true, Relaxed);
        store.refuse.store(true, Relaxed);
        let cancelled = Err(SecretError::Failed(
            "The keyring's question was cancelled.".to_owned(),
        ));
        assert_eq!(store.delete("feed"), cancelled);
        assert_eq!(store.set("feed", "K2", "x", &token), cancelled);
        assert_eq!(store.kept("feed").len(), 1);
        assert_eq!(store.delete("other"), Ok(()), "nothing to unlock for");
        store.refuse.store(false, Relaxed);
        store.delete("feed").unwrap();
        assert!(store.kept("feed").is_empty());
        assert_eq!(store.state("feed", "K2"), Ok(TokenState::NotSet));
        let missing = MemoryStore::missing();
        assert_eq!(missing.state("feed", "K"), Err(SecretError::Unavailable));
        assert_eq!(
            missing.set("feed", "K", "x", &token),
            Err(SecretError::Unavailable)
        );
        assert!(SecretError::Unavailable
            .message()
            .contains("Secret Service"));
    }
}
