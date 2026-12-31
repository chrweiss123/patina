// SPDX-License-Identifier: GPL-3.0-or-later
//! What relay management keeps per relay in the system keyring, one item per relay (its own
//! schema, next to the relay's access item of `remote/paths/access.rs`):
//!
//! - the pinned genesis hash of the relay's team log (trust on first use; a different
//!   genesis later is a hard error),
//! - the newest verified head `(next_seq, hash)` (a relay that later shows a shorter log or
//!   a fork is refused, also when the local cache was deleted),
//! - the seed of this device's storage key at that relay (a hybrid KEM key, `link::kem`; its
//!   public half is published in the log, folder keys are wrapped for it).
//!
//! Only the seed is secret; the pins are kept here because the keyring is where the relay's
//! other per-relay data lives and it goes away with the relay.

use std::collections::HashMap;

use patina_link::kem::{KemSecretKey, KEM_SEED_LEN};
use patina_link::team::Hash;
use patina_relay::codes::hex;
use zeroize::Zeroizing;

use crate::keyring::Keyring;
use crate::plugin::secret::SecretError;
use crate::remote::paths::relays::RelayFingerprint;

/// The schema of the items (the `xdg:schema` attribute).
pub(crate) const SCHEMA: &str = "io.github.chrweiss123.Patina.RelayTeam";

fn attributes(relay: &RelayFingerprint) -> HashMap<&str, &str> {
    HashMap::from([
        ("xdg:schema", SCHEMA),
        ("application", "patina"),
        ("patina-relay", relay.as_str()),
    ])
}

/// The keyring item of one relay. Every field is optional: a relay without a team has none.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct TeamItem {
    /// The pinned genesis hash.
    pub genesis: Option<Hash>,
    /// The newest verified `(next_seq, head)`.
    pub head: Option<(u64, Hash)>,
    /// The seed of the storage key.
    pub storage_seed: Option<Zeroizing<[u8; KEM_SEED_LEN]>>,
}

impl std::fmt::Debug for TeamItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamItem")
            .field("genesis", &self.genesis.map(|g| hex(&g[..8])))
            .field("head", &self.head.map(|(n, _)| n))
            .finish_non_exhaustive()
    }
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != 2 * N {
        return None;
    }
    let mut out = [0u8; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

impl TeamItem {
    /// The storage key (from the seed), if one was made.
    pub fn storage_key(&self) -> Option<KemSecretKey> {
        self.storage_seed
            .as_ref()
            .map(|seed| KemSecretKey::from_seed(seed))
    }

    /// The text kept in the keyring.
    pub(crate) fn to_text(&self) -> Zeroizing<String> {
        let mut text = Zeroizing::new(String::with_capacity(400));
        if let Some(g) = &self.genesis {
            text.extend(["genesis=", &hex(g), "\n"]);
        }
        if let Some((n, h)) = &self.head {
            text.extend(["head=", &n.to_string(), ":", &hex(h), "\n"]);
        }
        if let Some(seed) = &self.storage_seed {
            let seed_hex = Zeroizing::new(hex(seed.as_ref()));
            text.extend(["storage_seed=", &seed_hex, "\n"]);
        }
        text
    }

    pub(crate) fn from_text(text: &str) -> Option<Self> {
        let mut item = Self::default();
        for line in text.lines() {
            match line.split_once('=')? {
                ("genesis", v) => item.genesis = Some(unhex::<48>(v)?),
                ("head", v) => {
                    let (n, h) = v.split_once(':')?;
                    item.head = Some((n.parse().ok()?, unhex::<48>(h)?));
                }
                ("storage_seed", v) => {
                    item.storage_seed = Some(Zeroizing::new(unhex::<KEM_SEED_LEN>(v)?))
                }
                _ => return None,
            }
        }
        Some(item)
    }
}

/// Where the team items are kept (tests: in memory).
pub trait TeamKeys: Send + Sync {
    /// The item of `relay` (empty if none); `ask`: the keyring may ask to be unlocked.
    fn get(&self, relay: &RelayFingerprint, ask: bool) -> Result<TeamItem, SecretError>;
    fn set(&self, relay: &RelayFingerprint, item: &TeamItem) -> Result<(), SecretError>;
    fn delete(&self, relay: &RelayFingerprint) -> Result<(), SecretError>;
}

impl TeamKeys for Keyring {
    fn get(&self, relay: &RelayFingerprint, ask: bool) -> Result<TeamItem, SecretError> {
        let Some(secret) = self.read_item(attributes(relay), ask)? else {
            return Ok(TeamItem::default());
        };
        std::str::from_utf8(&secret)
            .ok()
            .and_then(TeamItem::from_text)
            .ok_or_else(|| {
                SecretError::Failed(
                    crate::i18n::tr("The management data saved for this relay is not valid.")
                        .to_owned(),
                )
            })
    }

    fn set(&self, relay: &RelayFingerprint, item: &TeamItem) -> Result<(), SecretError> {
        let text = item.to_text();
        let label = format!("Patina relay {}: management", relay.short());
        self.write_item(&label, attributes(relay), text.as_bytes(), "text/plain")
    }

    fn delete(&self, relay: &RelayFingerprint) -> Result<(), SecretError> {
        self.delete_items(attributes(relay))
    }
}

/// The keyring of the session (tests: one in memory).
#[cfg(not(test))]
pub fn session_keys() -> std::sync::Arc<dyn TeamKeys> {
    std::sync::Arc::new(Keyring::session())
}

#[cfg(test)]
pub fn session_keys() -> std::sync::Arc<dyn TeamKeys> {
    std::sync::Arc::new(MemoryKeys::default())
}

/// Tests: team items in memory.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryKeys(pub std::sync::Mutex<HashMap<String, String>>);

#[cfg(test)]
impl TeamKeys for MemoryKeys {
    fn get(&self, relay: &RelayFingerprint, _ask: bool) -> Result<TeamItem, SecretError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(relay.as_str())
            .and_then(|t| TeamItem::from_text(t))
            .unwrap_or_default())
    }

    fn set(&self, relay: &RelayFingerprint, item: &TeamItem) -> Result<(), SecretError> {
        self.0
            .lock()
            .unwrap()
            .insert(relay.as_str().to_owned(), item.to_text().to_string());
        Ok(())
    }

    fn delete(&self, relay: &RelayFingerprint) -> Result<(), SecretError> {
        self.0.lock().unwrap().remove(relay.as_str());
        Ok(())
    }
}
