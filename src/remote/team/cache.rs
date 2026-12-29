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

/// The cache file of `relay` in `dir` (the team folder).
pub fn path(dir: &Path, relay: &RelayFingerprint) -> PathBuf {
    let name: String = relay.as_str().chars().filter(|c| *c != ':').collect();
    dir.join(format!("{name}.objects"))
}

/// The cached envelopes of one relay.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Objects {
    pub map: BTreeMap<(FolderId, ObjectId), Envelope>,
}

impl Objects {
    /// The cached version of an object.
    pub fn version(&self, folder: &FolderId, object: &ObjectId) -> Option<u64> {
        self.map.get(&(*folder, *object)).map(|e| e.version)
    }

    /// The envelopes of one folder.
    pub fn of(&self, folder: &FolderId) -> impl Iterator<Item = &Envelope> {
        let folder = *folder;
        self.map
            .range((folder, [0; 16])..=(folder, [0xff; 16]))
            .map(|(_, e)| e)
    }

    /// Forgets every envelope of a folder.
    pub fn drop_folder(&mut self, folder: &FolderId) {
        self.map.retain(|(f, _), _| f != folder);
    }

    /// Keeps only the folders in `keep`.
    pub fn retain_folders(&mut self, keep: impl Fn(&FolderId) -> bool) {
        self.map.retain(|(f, _), _| keep(f));
    }

    pub fn insert(&mut self, env: Envelope) {
        self.map.insert((env.folder, env.object), env);
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        for env in self.map.values() {
            let bytes = env.encode();
            out.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(0).to_be_bytes());
            out.extend_from_slice(&bytes);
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
            if let Ok(env) = Envelope::decode(&rest[4..4 + len]) {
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
