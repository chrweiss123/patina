//! The only file the relay writes while it runs: `store.json` in the state folder. It holds
//! open invitations and the access keys redeemed from them, both only as SHA-384 hashes, with
//! expiry times and ids. No addresses, no client addresses, no traffic.
//!
//! The `invite`, `revoke` and `keys` commands change the same file while the relay runs; a lock
//! file serialises them, and every change is written to a temporary file and renamed into place
//! so a crash never leaves half a store.

use crate::codes::{self, Hash};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const STORE_FILE: &str = "store.json";
const LOCK_FILE: &str = "store.lock";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Invite {
    pub sha384: String,
    /// Unix seconds.
    pub expires: u64,
    pub uses_left: u32,
    /// The id the redeemed access keys get (with a number when used more than once).
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredKey {
    pub id: String,
    pub sha384: String,
    pub created: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Data {
    #[serde(default)]
    pub invites: Vec<Invite>,
    #[serde(default)]
    pub keys: Vec<StoredKey>,
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub struct Store {
    dir: PathBuf,
}

/// Held while the store is read and changed; released on drop.
struct Locked(#[allow(dead_code)] File);

impl Store {
    /// The store in `dir`, which is created (0700) when missing.
    pub fn open(dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        // A command run by another user (root, say) would leave files the relay cannot read.
        let owner = std::os::unix::fs::MetadataExt::uid(
            &fs::metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?,
        );
        // SAFETY: geteuid has no preconditions and cannot fail.
        let me = unsafe { libc::geteuid() };
        if owner != me {
            return Err(format!(
                "{} belongs to user {owner}: run patina-relay as that user",
                dir.display()
            ));
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("cannot protect {}: {e}", dir.display()))?;
        Ok(Self {
            dir: dir.to_path_buf(),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn lock(&self) -> Result<Locked, String> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.dir.join(LOCK_FILE))
            .map_err(|e| format!("store lock: {e}"))?;
        file.lock().map_err(|e| format!("store lock: {e}"))?;
        Ok(Locked(file))
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join(STORE_FILE)
    }

    fn read_unlocked(&self) -> Result<Data, String> {
        match fs::read(self.path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("store: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Data::default()),
            Err(e) => Err(format!("store: {e}")),
        }
    }

    fn write_unlocked(&self, data: &Data) -> Result<(), String> {
        let tmp = self.dir.join(".store.json.tmp");
        let _ = fs::remove_file(&tmp);
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)
            .map_err(|e| format!("store: {e}"))?;
        let text = serde_json::to_vec_pretty(data).map_err(|e| format!("store: {e}"))?;
        file.write_all(&text)
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("store: {e}"))?;
        fs::rename(&tmp, self.path()).map_err(|e| format!("store: {e}"))
    }

    pub fn read(&self) -> Result<Data, String> {
        let _lock = self.lock()?;
        self.read_unlocked()
    }

    /// Read, change and write back under the lock; expired invitations are dropped on the way.
    pub fn update<T>(&self, change: impl FnOnce(&mut Data) -> T) -> Result<T, String> {
        let _lock = self.lock()?;
        let mut data = self.read_unlocked()?;
        let now = now();
        data.invites.retain(|i| i.expires > now && i.uses_left > 0);
        let out = change(&mut data);
        self.write_unlocked(&data)?;
        Ok(out)
    }

    /// A new invitation; returns the code to hand out (shown once, never stored).
    pub fn invite(
        &self,
        name: &str,
        valid_secs: u64,
        uses: u32,
    ) -> Result<zeroize::Zeroizing<String>, String> {
        if !codes::valid_id(name) || uses == 0 || valid_secs == 0 {
            return Err("invite: bad name, uses or validity".into());
        }
        let (code, hash) = codes::new_invite_code();
        self.update(|data| {
            data.invites.push(Invite {
                sha384: codes::hex(&hash),
                expires: now().saturating_add(valid_secs),
                uses_left: uses,
                name: name.to_string(),
            })
        })?;
        Ok(code)
    }

    /// Redeems a typed invitation code: a new access key (text, id), or `None` when the code is
    /// unknown, used up or expired.
    pub fn redeem(
        &self,
        hash: &Hash,
    ) -> Result<Option<(zeroize::Zeroizing<String>, String)>, String> {
        self.update(|data| {
            let parsed: Vec<(Hash, usize)> = data
                .invites
                .iter()
                .enumerate()
                .filter_map(|(i, inv)| Some((codes::parse_hash(&inv.sha384)?, i)))
                .collect();
            let index = codes::find(hash, parsed.iter().map(|(h, i)| (h, *i)))?;
            let invite = &mut data.invites[index];
            invite.uses_left -= 1;
            let base = invite.name.clone();
            let mut id = base.clone();
            let mut n = 2;
            while data.keys.iter().any(|k| k.id == id) {
                id = format!("{base}-{n}");
                n += 1;
            }
            let (text, key_hash) = codes::new_access_key();
            data.keys.push(StoredKey {
                id: id.clone(),
                sha384: codes::hex(&key_hash),
                created: now(),
            });
            Some((text, id))
        })
    }

    /// Removes the redeemed access key `id`; whether it existed.
    pub fn revoke(&self, id: &str) -> Result<bool, String> {
        self.update(|data| {
            let before = data.keys.len();
            data.keys.retain(|k| k.id != id);
            before != data.keys.len()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "patina-relay-store-{}-{}",
            std::process::id(),
            codes::hex(codes::random::<6>().as_ref())
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_invitation_is_redeemed_once_and_only_its_hash_is_stored() {
        let dir = temp();
        let store = Store::open(&dir).unwrap();
        let code = store.invite("laptop", 3600, 1).unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(!text.contains(code.as_str()));
        let hash = codes::invite_hash(&code).unwrap();
        let (key, id) = store.redeem(&hash).unwrap().unwrap();
        assert_eq!(id, "laptop");
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(!text.contains(&key[5..]));
        assert!(store.redeem(&hash).unwrap().is_none());
        assert!(store.read().unwrap().invites.is_empty());
        let mode = fs::metadata(store.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(store.revoke("laptop").unwrap());
        assert!(store.read().unwrap().keys.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn expired_invitations_cannot_be_redeemed() {
        let dir = temp();
        let store = Store::open(&dir).unwrap();
        let code = store.invite("pc", 3600, 2).unwrap();
        store
            .update(|d| d.invites.iter_mut().for_each(|i| i.expires = 1))
            .unwrap();
        assert!(store
            .redeem(&codes::invite_hash(&code).unwrap())
            .unwrap()
            .is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_reused_invitation_gives_distinct_ids() {
        let dir = temp();
        let store = Store::open(&dir).unwrap();
        let hash = codes::invite_hash(&store.invite("pc", 3600, 2).unwrap()).unwrap();
        let first = store.redeem(&hash).unwrap().unwrap().1;
        let second = store.redeem(&hash).unwrap().unwrap().1;
        assert_eq!((first.as_str(), second.as_str()), ("pc", "pc-2"));
        fs::remove_dir_all(dir).unwrap();
    }
}
