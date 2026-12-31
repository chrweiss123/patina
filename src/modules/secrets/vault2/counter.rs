// SPDX-License-Identifier: GPL-3.0-or-later
//! The rollback counter: where Patina remembers, outside the vault file, how new the newest
//! vault file it has seen is, so that an old copy put in its place is noticed. The counter and
//! the KDF "mark" of the file are also stored in the system keyring (Secret Service); a
//! [`CounterStore`] is that place. Without a keyring the vault says so ([`super::KeyringState`])
//! and relies on the file alone.

#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use std::sync::Mutex;

use super::format::Id;

/// What is remembered of a vault: the highest counter written or seen, and the strongest key
/// derivation (memory, passes) one of its password locks has had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub counter: u64,
    pub mem_kib: u32,
    pub passes: u32,
}

impl Mark {
    /// `counter:mem:passes`, the text stored in the keyring.
    pub fn to_text(self) -> String {
        format!("{}:{}:{}", self.counter, self.mem_kib, self.passes)
    }

    pub fn from_text(text: &str) -> Option<Mark> {
        let mut parts = text.trim().split(':');
        let mark = Mark {
            counter: parts.next()?.parse().ok()?,
            mem_kib: parts.next()?.parse().ok()?,
            passes: parts.next()?.parse().ok()?,
        };
        parts.next().is_none().then_some(mark)
    }
}

/// Why the keyring gave nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CounterError {
    /// No Secret Service on the bus.
    Unavailable,
    /// The keyring is locked and was not unlocked.
    Locked,
    Failed,
}

/// The place the counter is kept. Blocking; called from the thread that works on the vault.
pub trait CounterStore: Send + Sync {
    fn get(&self, vault_id: &Id) -> Result<Option<Mark>, CounterError>;
    /// Stores `mark`; an existing one is replaced. The vault only ever raises it by itself;
    /// a restore from a backup never lowers it either (it writes a counter above it).
    fn set(&self, vault_id: &Id, mark: Mark) -> Result<(), CounterError>;
}

/// A counter store in memory: for tests, and for a session without a keyring when the caller
/// wants the check to work at least until Patina ends.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryCounters {
    marks: Mutex<HashMap<Id, Mark>>,
    /// Tests: pretend there is no keyring.
    pub unavailable: bool,
}

#[cfg(test)]
impl MemoryCounters {
    /// A store that acts as if the keyring were missing.
    pub fn without_keyring() -> MemoryCounters {
        MemoryCounters {
            unavailable: true,
            ..Default::default()
        }
    }
}

#[cfg(test)]
impl CounterStore for MemoryCounters {
    fn get(&self, vault_id: &Id) -> Result<Option<Mark>, CounterError> {
        if self.unavailable {
            return Err(CounterError::Unavailable);
        }
        Ok(self
            .marks
            .lock()
            .map_err(|_| CounterError::Failed)?
            .get(vault_id)
            .copied())
    }

    fn set(&self, vault_id: &Id, mark: Mark) -> Result<(), CounterError> {
        if self.unavailable {
            return Err(CounterError::Unavailable);
        }
        self.marks
            .lock()
            .map_err(|_| CounterError::Failed)?
            .insert(*vault_id, mark);
        Ok(())
    }
}

#[cfg(not(fuzzing))]
pub use keyring_store::SecretServiceCounters;

#[cfg(not(fuzzing))]
mod keyring_store {
    use super::{CounterError, CounterStore, Id, Mark};
    use crate::keyring::Keyring;

    const SCHEMA: &str = "io.github.chrweiss123.Patina.VaultCounter";

    /// The counter in the Secret Service of the session (one item per vault).
    pub struct SecretServiceCounters {
        keyring: Keyring,
    }

    impl SecretServiceCounters {
        #[cfg(not(test))]
        pub fn session() -> SecretServiceCounters {
            SecretServiceCounters {
                keyring: Keyring::session(),
            }
        }

        #[cfg(test)]
        pub fn at(address: &str) -> SecretServiceCounters {
            SecretServiceCounters {
                keyring: Keyring::at(address),
            }
        }
    }

    fn hex(id: &Id) -> String {
        id.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn error(err: secret_service::Error) -> CounterError {
        use crate::plugin::secret::SecretError;
        match crate::keyring::store_error(err) {
            SecretError::Unavailable => CounterError::Unavailable,
            SecretError::Locked => CounterError::Locked,
            _ => CounterError::Failed,
        }
    }

    impl CounterStore for SecretServiceCounters {
        fn get(&self, vault_id: &Id) -> Result<Option<Mark>, CounterError> {
            let service = self
                .keyring
                .connect()
                .map_err(|_| CounterError::Unavailable)?;
            let id = hex(vault_id);
            let found = service
                .search_items(std::collections::HashMap::from([
                    ("xdg:schema", SCHEMA),
                    ("application", "patina"),
                    ("patina-vault", id.as_str()),
                ]))
                .map_err(error)?;
            let Some(item) = found.unlocked.first() else {
                return if found.locked.is_empty() {
                    Ok(None)
                } else {
                    Err(CounterError::Locked)
                };
            };
            let secret = item.get_secret().map_err(error)?;
            std::str::from_utf8(&secret)
                .ok()
                .and_then(Mark::from_text)
                .map(Some)
                .ok_or(CounterError::Failed)
        }

        fn set(&self, vault_id: &Id, mark: Mark) -> Result<(), CounterError> {
            let service = self
                .keyring
                .connect()
                .map_err(|_| CounterError::Unavailable)?;
            let collection = service.get_default_collection().map_err(error)?;
            // Never unlock it here: that opens the keyring's password dialog and blocks the
            // thread of every write. A locked keyring is "no keyring" (the page says so).
            if collection.is_locked().map_err(error)? {
                return Err(CounterError::Locked);
            }
            let id = hex(vault_id);
            collection
                .create_item(
                    "Patina vault counter",
                    std::collections::HashMap::from([
                        ("xdg:schema", SCHEMA),
                        ("application", "patina"),
                        ("patina-vault", id.as_str()),
                    ]),
                    mark.to_text().as_bytes(),
                    true,
                    "text/plain",
                )
                .map_err(error)?;
            Ok(())
        }
    }
}
