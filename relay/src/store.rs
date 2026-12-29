//! The only file the relay writes while it runs: `store.json` in the state folder. It holds
//! open invitations (SHA-384 of the code) and the access keys redeemed from them (their
//! verifiers: a hash of the public half; the secret stays on the device), with expiry times and
//! ids, and the hash of the one-time admin code while it is unused. No addresses, no client
//! addresses, no traffic. (The team log and the shared objects live in `team/`, see
//! `teamstore.rs`.)
//!
//! The `invite`, `revoke` and `keys` commands change the same file while the relay runs; a lock
//! file serialises them, and every change is written to a temporary file and renamed into place
//! so a crash never leaves half a store.

use crate::codes::{self, Hash};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const STORE_FILE: &str = "store.json";
const LOCK_FILE: &str = "store.lock";
/// Held by `serve` for its whole run (see [`serve_lock`]).
const SERVE_LOCK_FILE: &str = "serve.lock";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Invite {
    pub sha384: String,
    /// Unix seconds.
    pub expires: u64,
    pub uses_left: u32,
    /// The id the redeemed access keys get (with a number when used more than once).
    pub name: String,
    /// The id (hex) of the team log's `Invite` entry when an Admin made it in Patina; `None`
    /// for `patina-relay invite`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
}

impl Invite {
    /// What names an invitation in `invites` and `withdraw`: the first 12 hex digits of its
    /// hash (nothing about the code can be learnt from it).
    pub fn id(&self) -> &str {
        self.sha384.get(..12).unwrap_or(&self.sha384)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredKey {
    pub id: String,
    /// SHA3-256 of the key's public half (`patina_link::relay::AccessVerifier`), hex.
    pub verifier: String,
    pub created: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Data {
    #[serde(default)]
    pub invites: Vec<Invite>,
    #[serde(default)]
    pub keys: Vec<StoredKey>,
    /// SHA-384 (labelled, hex) of the unused one-time admin code; gone once it is used.
    /// Missing in stores of older relays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_code: Option<String>,
    /// When the admin code stops working (Unix seconds). A code without it (stores of 2.3
    /// test builds) counts as expired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_code_expires: Option<u64>,
}

impl Data {
    /// The hash of the admin code while it is unused and not expired.
    fn open_admin_code(&self, now: u64) -> Option<codes::Hash> {
        if self.admin_code_expires.is_none_or(|until| now >= until) {
            return None;
        }
        codes::parse_hex(self.admin_code.as_deref()?)
    }
}

/// An admin code taken by [`Store::admin_code_take`]: it goes back into the store when this is
/// dropped without [`TakenAdminCode::keep`] (the entry it was for was not written).
pub struct TakenAdminCode<'a> {
    store: &'a Store,
    hash: String,
    expires: u64,
    kept: bool,
}

impl TakenAdminCode<'_> {
    /// The code did its work: it stays used up.
    pub fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for TakenAdminCode<'_> {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        // Back only when no new code was issued meanwhile; a failure leaves it used up,
        // which is the safe side (`patina-relay admin-code` issues a new one).
        let _ = self.store.update(|data| {
            if data.admin_code.is_none() {
                data.admin_code = Some(self.hash.clone());
                data.admin_code_expires = Some(self.expires);
            }
        });
    }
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
pub(crate) struct Locked(#[allow(dead_code, reason = "held only for its lock")] File);

/// The lock of the state folder `dir` (see [`Store::lock`]).
pub(crate) fn lock_dir(dir: &Path) -> Result<Locked, String> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join(LOCK_FILE))
        .map_err(|e| format!("store lock: {e}"))?;
    file.lock().map_err(|e| format!("store lock: {e}"))?;
    Ok(Locked(file))
}

/// Held while `serve` runs; released when it ends (also on a crash: the kernel drops it).
pub struct ServeLock(#[allow(dead_code, reason = "held only for its lock")] File);

/// The lock `serve` holds for its whole run, so `restore` (and a second relay) can tell that
/// a relay runs on the state folder `dir`. `None` when another process holds it.
pub fn serve_lock(dir: &Path) -> Result<Option<ServeLock>, String> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join(SERVE_LOCK_FILE))
        .map_err(|e| format!("serve lock: {e}"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(ServeLock(file))),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(format!("serve lock: {e}")),
    }
}

/// Checks that an existing folder belongs to this user and has mode 0700.
pub(crate) fn check_private_dir(dir: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    let owner = std::os::unix::fs::MetadataExt::uid(&meta);
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    if owner != me {
        return Err(format!(
            "{} belongs to user {owner}: run patina-relay as that user",
            dir.display()
        ));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode != 0o700 {
        return Err(format!(
            "{} has mode {mode:o}, it must be 0700 (only this user)",
            dir.display()
        ));
    }
    Ok(())
}

impl Store {
    /// The store in `dir`, which is created (0700) when missing. An existing folder is never
    /// changed: it must belong to this user and have mode 0700, else it is refused.
    pub fn open(dir: &Path) -> Result<Self, String> {
        if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        match fs::DirBuilder::new().mode(0o700).create(dir) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(format!("cannot create {}: {e}", dir.display()))
            }
            _ => {}
        }
        let meta = fs::metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if !meta.is_dir() {
            return Err(format!("{} is not a folder", dir.display()));
        }
        // A command run by another user (root, say) would leave files the relay cannot read.
        let owner = std::os::unix::fs::MetadataExt::uid(&meta);
        // SAFETY: geteuid has no preconditions and cannot fail.
        let me = unsafe { libc::geteuid() };
        if owner != me {
            return Err(format!(
                "{} belongs to user {owner}: run patina-relay as that user",
                dir.display()
            ));
        }
        let mode = meta.permissions().mode() & 0o777;
        if mode != 0o700 {
            return Err(format!(
                "{} has mode {mode:o}, it must be 0700 (only this user): chmod 700 it, or name \
                 a new folder",
                dir.display()
            ));
        }
        Ok(Self {
            dir: dir.to_path_buf(),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Takes the lock of the whole state folder (store.json and `team/`). Not reentrant:
    /// never take it twice in one thread.
    pub(crate) fn lock(&self) -> Result<Locked, String> {
        lock_dir(&self.dir)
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
        fs::rename(&tmp, self.path()).map_err(|e| format!("store: {e}"))?;
        // The rename itself is durable only once the folder is: else a crash could bring back
        // a revoked key or a used invitation.
        File::open(&self.dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|e| format!("store: {e}"))
    }

    pub fn read(&self) -> Result<Data, String> {
        let _lock = self.lock()?;
        self.read_unlocked()
    }

    /// The raw bytes of store.json (`None` when there is none), for a backup taken under the
    /// lock the caller holds.
    pub(crate) fn raw_unlocked(&self) -> Result<Option<Vec<u8>>, String> {
        match fs::read(self.path()) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("store: {e}")),
        }
    }

    /// A new one-time admin code (replacing an unused one) that works for the default 24
    /// hours; returns the code to show once. Only its hash is stored.
    pub fn new_admin_code(&self) -> Result<zeroize::Zeroizing<String>, String> {
        self.new_admin_code_valid(crate::config::Admin::default().code_valid_secs)
    }

    /// [`Store::new_admin_code`] with a code that works for `valid_secs` (`[admin]`).
    pub fn new_admin_code_valid(
        &self,
        valid_secs: u64,
    ) -> Result<zeroize::Zeroizing<String>, String> {
        let (code, hash) = codes::new_admin_code();
        let expires = now().saturating_add(valid_secs);
        self.update(|data| {
            data.admin_code = Some(codes::hex(&hash));
            data.admin_code_expires = Some(expires);
        })?;
        Ok(code)
    }

    /// Whether an unused admin code exists that has not expired.
    pub fn admin_code_open(&self) -> Result<bool, String> {
        Ok(self.admin_code_until()?.is_some())
    }

    /// When the unused admin code stops working; `None` when there is none or it expired.
    pub fn admin_code_until(&self) -> Result<Option<u64>, String> {
        let data = self.read()?;
        Ok(data.open_admin_code(now()).and(data.admin_code_expires))
    }

    /// Checks a typed admin code against the stored hash (constant time) and, when it
    /// matches and has not expired, takes it out of the store (written durably before this
    /// returns): a code works once, also when several requests race. The caller keeps it
    /// ([`TakenAdminCode::keep`]) once the entry it was for is written; dropped instead, it
    /// goes back. `None` for a wrong, malformed, expired or used code; the caller counts
    /// that as a failed attempt in the brake.
    pub fn admin_code_take(&self, typed: &str) -> Result<Option<TakenAdminCode<'_>>, String> {
        // A malformed code is compared against a hash all the same (no timing difference).
        let parsed = codes::admin_code_hash(typed);
        let valid = parsed.is_some();
        let hash = parsed.unwrap_or([0; codes::HASH_LEN]);
        let now = now();
        // Built after the lock is released: its drop takes the lock again.
        let taken = self.update(|data| {
            let stored = data.open_admin_code(now);
            let found = codes::find(&hash, stored.iter().map(|h| (h, ()))).is_some() && valid;
            if !found {
                return None;
            }
            Some((data.admin_code.take()?, data.admin_code_expires.take()?))
        })?;
        Ok(taken.map(|(hash, expires)| TakenAdminCode {
            store: self,
            hash,
            expires,
            kept: false,
        }))
    }

    /// Read, change and write back under the lock; expired invitations are dropped on the way.
    /// Nothing is written when nothing changed (a failed redeem, say).
    pub fn update<T>(&self, change: impl FnOnce(&mut Data) -> T) -> Result<T, String> {
        let _lock = self.lock()?;
        let read = self.read_unlocked()?;
        let mut data = read.clone();
        let now = now();
        data.invites.retain(|i| i.expires > now && i.uses_left > 0);
        let out = change(&mut data);
        if data != read {
            self.write_unlocked(&data)?;
        }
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
                team: None,
            })
        })?;
        Ok(code)
    }

    /// Redeems a typed invitation code for the access key with `verifier`: its new id (never
    /// one of `taken`, the ids in the config file), or `None` when the code is unknown, used up
    /// or expired.
    pub fn redeem(
        &self,
        hash: &Hash,
        verifier: &[u8; 32],
        taken: &[String],
    ) -> Result<Option<String>, String> {
        self.update(|data| {
            let parsed: Vec<(Hash, usize)> = data
                .invites
                .iter()
                .enumerate()
                .filter_map(|(i, inv)| Some((codes::parse_hex(&inv.sha384)?, i)))
                .collect();
            let index = codes::find(hash, parsed.iter().map(|(h, i)| (h, *i)))?;
            let invite = &mut data.invites[index];
            invite.uses_left -= 1;
            let base = invite.name.clone();
            let mut id = base.clone();
            let mut n = 2;
            while data.keys.iter().any(|k| k.id == id) || taken.contains(&id) {
                id = format!("{base}-{n}");
                n += 1;
            }
            data.keys.retain(|k| k.verifier != codes::hex(verifier));
            data.keys.push(StoredKey {
                id: id.clone(),
                verifier: codes::hex(verifier),
                created: now(),
            });
            Some(id)
        })
    }

    /// Withdraws the open invitation whose id ([`Invite::id`]) is `id`; whether it existed.
    pub fn withdraw(&self, id: &str) -> Result<bool, String> {
        self.update(|data| {
            let before = data.invites.len();
            data.invites.retain(|i| i.id() != id);
            before != data.invites.len()
        })
    }

    /// Adds an invitation that an Admin made in Patina (team log entry `team`, hex): the hash of
    /// the code the Admin's device made. Refused when the code is malformed or the entry's
    /// invitation exists.
    pub fn team_invite(
        &self,
        code: &str,
        name: &str,
        expires: u64,
        uses: u32,
        team: &str,
    ) -> Result<bool, String> {
        let Some(hash) = codes::invite_hash(code) else {
            return Ok(false);
        };
        let hex = codes::hex(&hash);
        self.update(|data| {
            if data
                .invites
                .iter()
                .any(|i| i.sha384 == hex || i.team.as_deref() == Some(team))
            {
                return false;
            }
            data.invites.push(Invite {
                sha384: hex,
                expires,
                uses_left: uses,
                name: name.to_string(),
                team: Some(team.to_string()),
            });
            true
        })
    }

    /// Withdraws the invitation of team log entry `team` (hex); whether it was open.
    pub fn team_withdraw(&self, team: &str) -> Result<bool, String> {
        self.update(|data| {
            let before = data.invites.len();
            data.invites.retain(|i| i.team.as_deref() != Some(team));
            before != data.invites.len()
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

    /// A fresh path for a state folder (not created: `Store::open` makes it).
    fn temp() -> PathBuf {
        std::env::temp_dir().join(format!(
            "patina-relay-store-{}-{}",
            std::process::id(),
            codes::hex(codes::random::<6>().as_ref())
        ))
    }

    #[test]
    fn a_new_folder_is_private_and_an_existing_one_is_never_changed() {
        let dir = temp();
        Store::open(&dir).unwrap();
        let mode = |d: &Path| fs::metadata(d).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        Store::open(&dir).unwrap();
        // Readable by others: refused and left as it is (it may be a folder like /var/lib).
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let err = Store::open(&dir).err().unwrap();
        assert!(err.contains("0700"), "{err}");
        assert_eq!(mode(&dir), 0o755);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_invitation_is_redeemed_once_and_only_its_hash_is_stored() {
        let dir = temp();
        let store = Store::open(&dir).unwrap();
        let code = store.invite("laptop", 3600, 1).unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(!text.contains(code.as_str()));
        let hash = codes::invite_hash(&code).unwrap();
        let id = store.redeem(&hash, &[7; 32], &[]).unwrap().unwrap();
        assert_eq!(id, "laptop");
        assert!(store.redeem(&hash, &[8; 32], &[]).unwrap().is_none());
        assert_eq!(store.read().unwrap().keys[0].verifier, codes::hex(&[7; 32]));
        assert!(store.read().unwrap().invites.is_empty());
        let mode = fs::metadata(store.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(store.revoke("laptop").unwrap());
        assert!(store.read().unwrap().keys.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_redeem_leaves_the_store_untouched() {
        use std::os::unix::fs::MetadataExt;
        let dir = temp();
        let store = Store::open(&dir).unwrap();
        store.invite("pc", 3600, 1).unwrap();
        let inode = || fs::metadata(store.path()).unwrap().ino();
        let before = inode();
        let unknown = codes::invite_hash(&codes::new_invite_code().0).unwrap();
        assert!(store.redeem(&unknown, &[1; 32], &[]).unwrap().is_none());
        assert_eq!(inode(), before, "store.json was rewritten");
        fs::remove_dir_all(dir).unwrap();
    }

    /// Whether `typed` is the open admin code; used up when it is.
    fn use_code(store: &Store, typed: &str) -> bool {
        store
            .admin_code_take(typed)
            .unwrap()
            .map(|t| t.keep())
            .is_some()
    }

    #[test]
    fn an_admin_code_works_once_and_only_its_hash_is_stored() {
        let dir = temp();
        let store = Store::open(&dir).unwrap();
        assert_eq!(store.admin_code_until().unwrap(), None);
        assert!(!use_code(&store, "anything"));
        let first = store.new_admin_code().unwrap();
        // A new code replaces an unused one.
        let code = store.new_admin_code().unwrap();
        assert!(!use_code(&store, &first));
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(!text.contains(code.as_str()) && !text.contains(&code.replace('-', "")));
        let until = store.admin_code_until().unwrap().unwrap();
        assert!(until > now() + 86_000 && until <= now() + 86_400);
        assert!(!use_code(&store, "short"));
        assert!(use_code(&store, &code.to_lowercase()));
        // Used: the second attempt fails, and the hash is gone from the file.
        assert!(!use_code(&store, &code));
        assert_eq!(store.admin_code_until().unwrap(), None);
        assert!(!fs::read_to_string(store.path())
            .unwrap()
            .contains("admin_code"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_admin_code_expires() {
        let dir = temp();
        let store = Store::open(&dir).unwrap();
        let code = store.new_admin_code_valid(3600).unwrap();
        store
            .update(|d| d.admin_code_expires = Some(now() - 1))
            .unwrap();
        assert_eq!(store.admin_code_until().unwrap(), None);
        assert!(!use_code(&store, &code));
        // Without an expiry (a store of a 2.3 test build): expired as well.
        let code = store.new_admin_code().unwrap();
        store.update(|d| d.admin_code_expires = None).unwrap();
        assert!(!use_code(&store, &code));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_taken_admin_code_comes_back_unless_kept() {
        let dir = temp();
        let store = Store::open(&dir).unwrap();
        let code = store.new_admin_code().unwrap();
        let until = store.admin_code_until().unwrap();
        let taken = store.admin_code_take(&code).unwrap().unwrap();
        // Taken: nobody else can use it meanwhile.
        assert!(store.admin_code_take(&code).unwrap().is_none());
        assert_eq!(store.admin_code_until().unwrap(), None);
        // The entry failed: the code works again, with its old expiry.
        drop(taken);
        assert_eq!(store.admin_code_until().unwrap(), until);
        // A code issued meanwhile is never overwritten by the one that comes back.
        let taken = store.admin_code_take(&code).unwrap().unwrap();
        let newer = store.new_admin_code().unwrap();
        drop(taken);
        assert!(!use_code(&store, &code));
        assert!(use_code(&store, &newer));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_serve_lock_is_held_once() {
        let dir = temp();
        Store::open(&dir).unwrap();
        let held = serve_lock(&dir).unwrap().expect("free");
        assert!(serve_lock(&dir).unwrap().is_none());
        drop(held);
        assert!(serve_lock(&dir).unwrap().is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_store_of_an_older_relay_still_loads() {
        let dir = temp();
        let store = Store::open(&dir).unwrap();
        // store.json as relay 2.2 wrote it: no admin code field.
        fs::write(
            store.path(),
            r#"{"invites":[],"keys":[{"id":"pc","verifier":"ab","created":5}]}"#,
        )
        .unwrap();
        let data = store.read().unwrap();
        assert_eq!(data.keys[0].id, "pc");
        assert_eq!(data.admin_code, None);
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
            .redeem(&codes::invite_hash(&code).unwrap(), &[1; 32], &[])
            .unwrap()
            .is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_reused_invitation_gives_distinct_ids() {
        let dir = temp();
        let store = Store::open(&dir).unwrap();
        let hash = codes::invite_hash(&store.invite("pc", 3600, 2).unwrap()).unwrap();
        let first = store.redeem(&hash, &[1; 32], &[]).unwrap().unwrap();
        let second = store.redeem(&hash, &[2; 32], &[]).unwrap().unwrap();
        assert_eq!((first.as_str(), second.as_str()), ("pc", "pc-2"));
        // Nor does a redeemed key take the id of a key in the config file.
        let hash = codes::invite_hash(&store.invite("tab", 3600, 1).unwrap()).unwrap();
        let config = ["tab".to_string(), "tab-2".to_string()];
        assert_eq!(
            store.redeem(&hash, &[3; 32], &config).unwrap().unwrap(),
            "tab-3"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
