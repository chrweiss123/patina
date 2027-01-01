// SPDX-License-Identifier: GPL-3.0-or-later
//! The local cache of a relay's shared objects: the envelopes exactly as the relay sent them
//! (end-to-end sealed, so the file holds ciphertext only), one file per relay in Patina's state
//! folder (`team/<relay>.objects`, folder 700, file 600). No folder key, no storage key and no
//! plaintext is ever written here: the keys stay in the keyring (the storage key's seed) or
//! in memory (unwrapped folder keys), the plaintexts in memory. Removing the relay removes
//! the file ([`path`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use patina_link::team::crypto::Envelope;
use patina_link::team::{FolderId, ObjectId};

use crate::remote::paths::relays::RelayFingerprint;

/// The beginning of a cache file.
const MAGIC: &[u8] = b"PATINA-TEAM-OBJECTS-1\0";
/// The largest cache file read (like the relay's default storage quota).
const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// The largest envelope read from the file (the sealed bytes plus signature and header).
const MAX_ENVELOPE: usize = 128 * 1024;
/// The start of a record of an object that left the relay's list (no envelope starts so).
const GONE_TAG: &[u8; 4] = b"GONE";
/// Tag, folder, object, version.
const GONE_LEN: usize = 4 + 16 + 16 + 8;
/// Most objects remembered as gone.
const MAX_GONE: usize = 65_536;

/// The cache file of `relay` in `dir` (the team folder).
pub fn path(dir: &Path, relay: &RelayFingerprint) -> PathBuf {
    let name: String = relay.as_str().chars().filter(|c| *c != ':').collect();
    dir.join(format!("{name}.objects"))
}

/// The cached envelopes of one relay.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Objects {
    pub map: BTreeMap<(FolderId, ObjectId), Envelope>,
    /// The last version seen of objects that left the cache (the relay no longer listed them,
    /// or their folder became unreadable). Object ids are random and never used again, so a
    /// relay that shows such an object again (after withholding it, or restored from a backup)
    /// shows an old version: it needs a newer one than this to come back.
    gone: BTreeMap<(FolderId, ObjectId), u64>,
}

impl Objects {
    /// Whether `version` of an object brings nothing new: the cache holds it or a newer one,
    /// or the object left the cache at a newer one (the same version may come back, as when a
    /// folder becomes readable again).
    pub fn stale(&self, folder: &FolderId, object: &ObjectId, version: u64) -> bool {
        let key = (*folder, *object);
        self.map.get(&key).is_some_and(|e| e.version >= version)
            || self.gone.get(&key).is_some_and(|&v| v > version)
    }

    /// Takes `keys` out of the cache, remembering their versions as gone.
    fn forget(&mut self, keys: Vec<(FolderId, ObjectId)>) {
        for key in keys {
            if let Some(env) = self.map.remove(&key) {
                let version = self.gone.get(&key).copied().unwrap_or(0).max(env.version);
                self.gone.insert(key, version);
            }
        }
        // shortcut: the smallest ids are forgotten first beyond the cap, not the oldest; a
        // device that saw more than 65 536 objects go could show one of those old again.
        while self.gone.len() > MAX_GONE {
            self.gone.pop_first();
        }
    }

    /// Keeps of `folder` only the objects in `listed`.
    pub fn keep_listed(
        &mut self,
        folder: &FolderId,
        listed: &std::collections::BTreeSet<ObjectId>,
    ) {
        let out: Vec<_> = self
            .of(folder)
            .filter(|e| !listed.contains(&e.object))
            .map(|e| (e.folder, e.object))
            .collect();
        self.forget(out);
    }

    /// The envelopes of one folder.
    pub fn of(&self, folder: &FolderId) -> impl Iterator<Item = &Envelope> {
        let folder = *folder;
        self.map
            .range((folder, [0; 16])..=(folder, [0xff; 16]))
            .map(|(_, e)| e)
    }

    /// Keeps only the folders in `keep`.
    pub fn retain_folders(&mut self, keep: impl Fn(&FolderId) -> bool) {
        let out: Vec<_> = self.map.keys().filter(|(f, _)| !keep(f)).copied().collect();
        self.forget(out);
    }

    pub fn insert(&mut self, env: Envelope) {
        self.gone.remove(&(env.folder, env.object));
        self.map.insert((env.folder, env.object), env);
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        for env in self.map.values() {
            let bytes = env.encode();
            out.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(0).to_be_bytes());
            out.extend_from_slice(&bytes);
        }
        for ((folder, object), version) in &self.gone {
            out.extend_from_slice(&(GONE_LEN as u32).to_be_bytes());
            out.extend_from_slice(GONE_TAG);
            out.extend_from_slice(folder);
            out.extend_from_slice(object);
            out.extend_from_slice(&version.to_be_bytes());
        }
        out
    }

    /// Reads a cache file's bytes; whatever does not decode is left out (fetched again).
    fn decode(bytes: &[u8]) -> Self {
        let mut objects = Self::default();
        let Some(mut rest) = bytes.strip_prefix(MAGIC) else {
            return objects;
        };
        while rest.len() >= 4 {
            let len = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
            if len > MAX_ENVELOPE || rest.len() < 4 + len {
                break;
            }
            let record = &rest[4..4 + len];
            if let Some(gone) = record.strip_prefix(GONE_TAG).filter(|_| len == GONE_LEN) {
                let id =
                    |at: usize| -> [u8; 16] { gone[at..at + 16].try_into().expect("16 bytes") };
                let version = u64::from_be_bytes(gone[32..40].try_into().expect("8 bytes"));
                let key = (id(0), id(16));
                if objects.gone.len() < MAX_GONE && !objects.map.contains_key(&key) {
                    objects.gone.insert(key, version);
                }
            } else if let Ok(env) = Envelope::decode(record) {
                objects.insert(env);
            }
            rest = &rest[4 + len..];
        }
        objects
    }
}

/// Loads the cache of `relay` (empty without one).
pub fn load(dir: &Path, relay: &RelayFingerprint) -> Objects {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path(dir, relay)) else {
        return Objects::default();
    };
    let mut bytes = Vec::new();
    if file.take(MAX_BYTES).read_to_end(&mut bytes).is_err() {
        return Objects::default();
    }
    Objects::decode(&bytes)
}

/// Writes the cache of `relay` (atomically, mode 600 in a folder of mode 700). A cache that
/// cannot be written is fetched again next time: not worth an error.
pub fn save(dir: &Path, relay: &RelayFingerprint, objects: &Objects) {
    use std::io::Write;
    let bytes = objects.encode();
    if let Err(e) = crate::config::write_atomic(&path(dir, relay), |f| f.write_all(&bytes)) {
        log::warn!("relay library: the cache could not be written: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The versions of gone objects survive the file, and a reader of 3.3.0 or older skips
    /// their records (they are no envelope); a record that is neither is skipped too.
    #[test]
    fn gone_objects_round_trip_and_older_readers_skip_them() {
        let mut objects = Objects::default();
        objects.gone.insert(([1; 16], [2; 16]), 7);
        objects.gone.insert(([1; 16], [3; 16]), u64::MAX);
        let bytes = objects.encode();
        assert_eq!(Objects::decode(&bytes), objects);
        assert!(Envelope::decode(&bytes[MAGIC.len() + 4..MAGIC.len() + 4 + GONE_LEN]).is_err());
        assert!(objects.stale(&[1; 16], &[2; 16], 6));
        assert!(
            !objects.stale(&[1; 16], &[2; 16], 7),
            "the same version may come back"
        );
        assert!(!objects.stale(&[1; 16], &[9; 16], 1));
        let mut odd = bytes.clone();
        odd.extend_from_slice(&5u32.to_be_bytes());
        odd.extend_from_slice(b"GONE!");
        assert_eq!(Objects::decode(&odd), objects);
    }
}
