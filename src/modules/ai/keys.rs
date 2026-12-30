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

use std::collections::BTreeSet;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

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
fn bind(url: &str, secret: &Token) -> Option<Token> {
    Token::new(&format!("{}#{}", fingerprint(url), secret.expose()))
}

/// What the keyring kept, read for `url`: the secret when it was saved for `url`, `None` when
/// it was saved for another address or without one.
fn unbind(url: &str, kept: &Token) -> Option<Token> {
    kept.expose()
        .split_once('#')
        .filter(|(print, _)| *print == fingerprint(url))
        .and_then(|(_, secret)| Token::new(secret))
}

/// The secret in `slot` for `url`, if one is saved; one saved for another address (or without
/// one) is the error `other_address`, never handed out.
pub fn get_bound(
    store: &dyn SecretStore,
    slot: &str,
    attr: &str,
    url: &str,
    other_address: &str,
) -> Result<Option<Token>, SecretError> {
    match store.get(slot, attr)? {
        None => Ok(None),
        Some(kept) => unbind(url, &kept)
            .map(Some)
            .ok_or_else(|| SecretError::Failed(other_address.to_owned())),
    }
}

/// Saves `secret` in `slot`, bound to `url` (named `label` in the keyring's list).
pub fn set_bound(
    store: &dyn SecretStore,
    slot: &str,
    attr: &str,
    label: &str,
    url: &str,
    secret: &Token,
) -> Result<(), SecretError> {
    let bound = bind(url, secret)
        .ok_or_else(|| SecretError::Failed(tr("The key is too long to be saved.").to_owned()))?;
    store.set(slot, attr, label, &bound)
}

/// The key of provider `id` for its URL `url`, if one is saved (for another address: an error).
pub fn get(store: &dyn SecretStore, id: &str, url: &str) -> Result<Option<Token>, SecretError> {
    get_bound(
        store,
        &slot(id),
        KEY_ATTR,
        url,
        tr("The API key was saved for another address of this provider; enter it again in Settings → AI assistant."),
    )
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

/// The keyring work of the providers' keys and the wiki tokens, run one job after another in the order it was
/// queued (each still on a thread of its own, never the window's): a removal queued before a
/// save never ends after it, and a reading sees every change queued before it.
#[derive(Default)]
pub struct Queue {
    state: Mutex<Turns>,
    turned: Condvar,
}

#[derive(Default)]
struct Turns {
    /// The number the next ticket gets.
    next: u64,
    /// The ticket whose job may run now.
    turn: u64,
    /// Tickets done (or dropped without running) before their turn came.
    done: BTreeSet<u64>,
}

/// A place in the [`Queue`]; dropped (run or not), it lets the next one go.
pub struct Ticket {
    queue: Arc<Queue>,
    number: u64,
}

impl Queue {
    pub fn ticket(self: &Arc<Self>) -> Ticket {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let number = state.next;
        state.next += 1;
        Ticket {
            queue: Arc::clone(self),
            number,
        }
    }
}

impl Ticket {
    /// Waits for this ticket's turn and runs `work`.
    pub fn run<T>(self, work: impl FnOnce() -> T) -> T {
        let queue = &self.queue;
        let mut state = queue.state.lock().unwrap_or_else(PoisonError::into_inner);
        while state.turn != self.number {
            state = queue
                .turned
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(state);
        work()
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut state = self
            .queue
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.done.insert(self.number);
        loop {
            let turn = state.turn;
            if !state.done.remove(&turn) {
                break;
            }
            state.turn += 1;
        }
        self.queue.turned.notify_all();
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
    set_bound(store, &slot(id), KEY_ATTR, &label, url, key)
}

pub fn delete(store: &dyn SecretStore, id: &str) -> Result<(), SecretError> {
    store.delete(&slot(id))
}

/// The result of removing a secret: without a keyring there is nothing to remove.
pub fn forgotten(result: Result<(), SecretError>) -> Result<(), SecretError> {
    match result {
        Err(SecretError::Unavailable) => Ok(()),
        other => other,
    }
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
    fn the_queue_runs_in_order_and_a_dropped_ticket_holds_nothing_up() {
        let queue = Arc::new(Queue::default());
        let (first, second, third) = (queue.ticket(), queue.ticket(), queue.ticket());
        let order = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&order);
        let last = std::thread::spawn(move || third.run(|| seen.lock().unwrap().push(3)));
        drop(first);
        second.run(|| order.lock().unwrap().push(2));
        last.join().unwrap();
        assert_eq!(*order.lock().unwrap(), [2, 3]);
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
