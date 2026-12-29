//! The files of the team (management and shared storage) in the state folder, as plain bytes:
//! what the bytes mean (log entries, envelopes) is the team protocol's business, this module
//! only keeps them safe on disk.
//!
//! - `team/log.bin`: the append-only team log. Each entry is its length (`u32`, big-endian)
//!   and its bytes; every append is synced before it counts. A cut-off last entry (a crash in
//!   the middle of an append) is reported as damage, never dropped silently.
//! - `team/objects/<folder>/<object>` (32 hex digits each): one encrypted envelope per file,
//!   written to a temporary file, synced and renamed into place.
//! - `team/pending.json`: the queue of access keys that wait for approval. It is kept in
//!   memory once read: while the relay runs it is the only one that changes the file (`restore`
//!   refuses then, the CLI only reads it).
//!
//! The folders have mode 0700, the files 0600, like the rest of the state folder; changes
//! happen under the state folder's lock (the one of `store.json`), so a backup taken by the
//! CLI while the relay runs sees a consistent state.

use crate::config::Storage;
use crate::store::{check_private_dir, lock_dir, now};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const TEAM_DIR: &str = "team";
pub const LOG_FILE: &str = "log.bin";
pub const OBJECTS_DIR: &str = "objects";
pub const PENDING_FILE: &str = "pending.json";
/// Largest log entry (the team protocol's cap).
pub const MAX_LOG_ENTRY_LEN: usize = 96 * 1024;
/// Largest log file that is loaded (all entries together).
pub const MAX_LOG_BYTES: u64 = 256 << 20;
/// Longest queue of pending access keys.
pub const MAX_PENDING: usize = 1000;

/// A folder id and an object id of the shared storage.
pub type Id = [u8; 16];

/// An access key that waits for approval.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingKey {
    /// The access key's verifier (`patina_link::relay::AccessVerifier`), hex.
    pub verifier: String,
    /// The name of the invitation it came with.
    pub name: String,
    /// Unix seconds.
    pub since: u64,
}

/// Why an object was not stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutError {
    /// Larger than `storage.max_object_bytes`.
    TooLarge,
    /// The relay's storage (`storage.max_total_bytes`) or the folder
    /// (`storage.max_objects_per_folder`) is full.
    QuotaExceeded,
    /// A file system error (logged by the caller, not shown to clients).
    Io(String),
}

impl std::fmt::Display for PutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PutError::TooLarge => f.write_str("object too large"),
            PutError::QuotaExceeded => f.write_str("storage quota exceeded"),
            PutError::Io(e) => write!(f, "team storage: {e}"),
        }
    }
}

pub struct TeamStore {
    /// The state folder (holds the lock).
    state: PathBuf,
    /// `state/team`.
    dir: PathBuf,
    /// Bytes of all objects, counted once and then kept up to date (`None` until counted).
    total: Mutex<Option<u64>>,
    /// The queue of pending keys as last read or written (`None` until read). Locked before
    /// the state folder's lock, never after it.
    pending: Mutex<Option<Vec<PendingKey>>>,
}

fn io(what: &Path, e: std::io::Error) -> String {
    format!("{}: {e}", what.display())
}

/// Creates `dir` with mode 0700 when missing, else checks it (owner, mode, no link).
fn private_dir(dir: &Path) -> Result<(), String> {
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {
            if let Some(parent) = dir.parent() {
                sync_dir(parent)?;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io(dir, e)),
    }
    check_private_dir(dir)
}

fn sync_dir(dir: &Path) -> Result<(), String> {
    File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| io(dir, e))
}

/// Writes `bytes` to `path` atomically: a temporary file in the same folder (0600), synced,
/// renamed over `path`, and the folder synced.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("no folder")?;
    let name = path.file_name().ok_or("no file name")?.to_string_lossy();
    let tmp = dir.join(format!(
        ".{name}.{}.tmp",
        crate::codes::hex(crate::codes::random::<6>().as_ref())
    ));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)
        .map_err(|e| io(&tmp, e))?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&tmp, path));
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(io(path, e));
    }
    sync_dir(dir)
}

/// Reads a file without following a link; `None` when it does not exist.
fn read_file(path: &Path, max: u64) -> Result<Option<Vec<u8>>, String> {
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(path, e)),
    };
    let len = file.metadata().map_err(|e| io(path, e))?.len();
    if len > max {
        return Err(format!("{}: {len} bytes, more than {max}", path.display()));
    }
    let mut out = Vec::with_capacity(len as usize);
    Read::take(&mut file, max + 1)
        .read_to_end(&mut out)
        .map_err(|e| io(path, e))?;
    if out.len() as u64 > max {
        return Err(format!("{}: grew beyond {max} bytes", path.display()));
    }
    Ok(Some(out))
}

/// Splits the bytes of a log file into entries; a cut-off or oversized entry is an error
/// naming its offset.
pub fn split_log(bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    let mut entries = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let Some(head) = bytes.get(at..at + 4) else {
            return Err(format!(
                "team log damaged: cut-off entry length at byte {at} (restore a backup)"
            ));
        };
        let len = u32::from_be_bytes(head.try_into().expect("4 bytes")) as usize;
        if len == 0 || len > MAX_LOG_ENTRY_LEN {
            return Err(format!(
                "team log damaged: entry of {len} bytes at byte {at} (restore a backup)"
            ));
        }
        let Some(entry) = bytes.get(at + 4..at + 4 + len) else {
            return Err(format!(
                "team log damaged: cut-off entry at byte {at} (restore a backup)"
            ));
        };
        entries.push(entry.to_vec());
        at += 4 + len;
    }
    Ok(entries)
}

pub fn hex_id(id: &Id) -> String {
    crate::codes::hex(id)
}

pub fn parse_id(text: &str) -> Option<Id> {
    // Lower case only: one name per id.
    if text.bytes().any(|b| b.is_ascii_uppercase()) {
        return None;
    }
    crate::codes::parse_hex(text)
}

impl TeamStore {
    /// The team files in the state folder `state` (which `Store::open` checked); `team/` and
    /// `team/objects/` are created (0700) when missing.
    pub fn open(state: &Path) -> Result<Self, String> {
        check_private_dir(state)?;
        let dir = state.join(TEAM_DIR);
        private_dir(&dir)?;
        private_dir(&dir.join(OBJECTS_DIR))?;
        Ok(Self {
            state: state.to_path_buf(),
            dir,
            total: Mutex::new(None),
            pending: Mutex::new(None),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn log_path(&self) -> PathBuf {
        self.dir.join(LOG_FILE)
    }

    fn folder_path(&self, folder: &Id) -> PathBuf {
        self.dir.join(OBJECTS_DIR).join(hex_id(folder))
    }

    fn object_path(&self, folder: &Id, object: &Id) -> PathBuf {
        self.folder_path(folder).join(hex_id(object))
    }

    // ---- the log ----

    /// Appends one entry and syncs it; on a failed write the file is cut back to where it
    /// was, so a later append never follows half an entry.
    pub fn append(&self, entry: &[u8]) -> Result<(), String> {
        if entry.is_empty() || entry.len() > MAX_LOG_ENTRY_LEN {
            return Err(format!(
                "team log: entry of {} bytes (1 to {MAX_LOG_ENTRY_LEN})",
                entry.len()
            ));
        }
        let _lock = lock_dir(&self.state)?;
        let path = self.log_path();
        let created = !path.exists();
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
            .map_err(|e| io(&path, e))?;
        let before = file.metadata().map_err(|e| io(&path, e))?.len();
        if before.saturating_add(4 + entry.len() as u64) > MAX_LOG_BYTES {
            return Err(format!("team log: full ({MAX_LOG_BYTES} bytes)"));
        }
        let mut record = Vec::with_capacity(4 + entry.len());
        record.extend_from_slice(&(entry.len() as u32).to_be_bytes());
        record.extend_from_slice(entry);
        if let Err(e) = file.write_all(&record).and_then(|()| file.sync_data()) {
            let _ = file.set_len(before).and_then(|()| file.sync_data());
            return Err(io(&path, e));
        }
        if created {
            sync_dir(&self.dir)?;
        }
        Ok(())
    }

    /// Every entry of the log, in order (empty when there is none yet). A damaged log is an
    /// error: the caller must not append to it.
    pub fn load(&self) -> Result<Vec<Vec<u8>>, String> {
        let _lock = lock_dir(&self.state)?;
        self.load_unlocked()
    }

    fn load_unlocked(&self) -> Result<Vec<Vec<u8>>, String> {
        match read_file(&self.log_path(), MAX_LOG_BYTES)? {
            Some(bytes) => split_log(&bytes),
            None => Ok(Vec::new()),
        }
    }

    // ---- objects ----

    /// Stores (or replaces) an object within the limits.
    pub fn put(
        &self,
        folder: &Id,
        object: &Id,
        bytes: &[u8],
        limits: &Storage,
    ) -> Result<(), PutError> {
        if bytes.len() > limits.max_object_bytes {
            return Err(PutError::TooLarge);
        }
        let _lock = lock_dir(&self.state).map_err(PutError::Io)?;
        let mut total = self.total.lock().unwrap();
        let current = match *total {
            Some(t) => t,
            None => self.count_total().map_err(PutError::Io)?,
        };
        let dir = self.folder_path(folder);
        let path = self.object_path(folder, object);
        let old = match fs::symlink_metadata(&path) {
            Ok(m) => Some(m.len()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(PutError::Io(io(&path, e))),
        };
        let after = current.saturating_sub(old.unwrap_or(0)) + bytes.len() as u64;
        if after > limits.max_total_bytes {
            return Err(PutError::QuotaExceeded);
        }
        if old.is_none() && dir.exists() {
            let count = self.list_folder(&dir).map_err(PutError::Io)?.len();
            if count >= limits.max_objects_per_folder {
                return Err(PutError::QuotaExceeded);
            }
        }
        private_dir(&dir).map_err(PutError::Io)?;
        write_atomic(&path, bytes).map_err(PutError::Io)?;
        *total = Some(after);
        Ok(())
    }

    /// An object's bytes; `None` when there is no such object.
    pub fn get(&self, folder: &Id, object: &Id) -> Result<Option<Vec<u8>>, String> {
        read_file(
            &self.object_path(folder, object),
            crate::config::MAX_OBJECT_BYTES_CAP as u64,
        )
    }

    /// The objects of a folder with their sizes, sorted by id.
    pub fn list(&self, folder: &Id) -> Result<Vec<(Id, u64)>, String> {
        let dir = self.folder_path(folder);
        if !dir.exists() {
            return Ok(Vec::new());
        }
        self.list_folder(&dir)
    }

    fn list_folder(&self, dir: &Path) -> Result<Vec<(Id, u64)>, String> {
        let mut out = Vec::new();
        for entry in fs::read_dir(dir).map_err(|e| io(dir, e))? {
            let entry = entry.map_err(|e| io(dir, e))?;
            let name = entry.file_name();
            // Temporary files start with a dot; nothing else lives here.
            let Some(id) = name.to_str().and_then(parse_id) else {
                continue;
            };
            let meta = entry.metadata().map_err(|e| io(&entry.path(), e))?;
            if meta.is_file() {
                out.push((id, meta.len()));
            }
        }
        out.sort();
        Ok(out)
    }

    /// The folders that hold objects, sorted.
    pub fn folders(&self) -> Result<Vec<Id>, String> {
        let dir = self.dir.join(OBJECTS_DIR);
        let mut out = Vec::new();
        for entry in fs::read_dir(&dir).map_err(|e| io(&dir, e))? {
            let entry = entry.map_err(|e| io(&dir, e))?;
            if let Some(id) = entry.file_name().to_str().and_then(parse_id) {
                if entry
                    .file_type()
                    .map_err(|e| io(&entry.path(), e))?
                    .is_dir()
                {
                    out.push(id);
                }
            }
        }
        out.sort();
        Ok(out)
    }

    /// Deletes an object; whether it existed.
    pub fn delete(&self, folder: &Id, object: &Id) -> Result<bool, String> {
        let _lock = lock_dir(&self.state)?;
        let mut total = self.total.lock().unwrap();
        let path = self.object_path(folder, object);
        let size = match fs::symlink_metadata(&path) {
            Ok(m) => m.len(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(io(&path, e)),
        };
        fs::remove_file(&path).map_err(|e| io(&path, e))?;
        sync_dir(&self.folder_path(folder))?;
        if let Some(t) = total.as_mut() {
            *t = t.saturating_sub(size);
        }
        Ok(true)
    }

    /// Bytes of all objects.
    pub fn total_bytes(&self) -> Result<u64, String> {
        let _lock = lock_dir(&self.state)?;
        let mut total = self.total.lock().unwrap();
        let t = self.count_total()?;
        *total = Some(t);
        Ok(t)
    }

    fn count_total(&self) -> Result<u64, String> {
        let mut sum = 0u64;
        for folder in self.folders()? {
            sum += self
                .list_folder(&self.folder_path(&folder))?
                .iter()
                .map(|(_, size)| size)
                .sum::<u64>();
        }
        Ok(sum)
    }

    // ---- the queue of pending access keys ----

    /// The pending access keys, oldest first.
    pub fn pending(&self) -> Result<Vec<PendingKey>, String> {
        self.with_pending(<[PendingKey]>::to_vec)
    }

    /// Looks at the queue without copying it; the file is read only the first time.
    pub fn with_pending<T>(&self, look: impl FnOnce(&[PendingKey]) -> T) -> Result<T, String> {
        let mut cache = self.pending.lock().unwrap();
        let queue = match cache.take() {
            Some(queue) => queue,
            None => {
                let _lock = lock_dir(&self.state)?;
                self.pending_unlocked()?
            }
        };
        Ok(look(cache.insert(queue)))
    }

    fn pending_unlocked(&self) -> Result<Vec<PendingKey>, String> {
        match read_file(&self.dir.join(PENDING_FILE), 1 << 20)? {
            Some(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("pending: {e}")),
            None => Ok(Vec::new()),
        }
    }

    /// Changes the queue under the lock and writes it back atomically when it changed (at
    /// most [`MAX_PENDING`] entries).
    pub fn update_pending<T>(
        &self,
        change: impl FnOnce(&mut Vec<PendingKey>) -> T,
    ) -> Result<T, String> {
        let mut cache = self.pending.lock().unwrap();
        let _lock = lock_dir(&self.state)?;
        // Until the change is written, the cache is empty (read again from the file next time).
        let before = match cache.take() {
            Some(queue) => queue,
            None => self.pending_unlocked()?,
        };
        let mut queue = before.clone();
        let out = change(&mut queue);
        if queue.len() > MAX_PENDING {
            *cache = Some(before);
            return Err(format!("pending: more than {MAX_PENDING} access keys wait"));
        }
        if queue != before {
            let text = serde_json::to_vec_pretty(&queue).map_err(|e| format!("pending: {e}"))?;
            write_atomic(&self.dir.join(PENDING_FILE), &text)?;
        }
        *cache = Some(queue);
        Ok(out)
    }

    /// Adds an access key to the queue (once; a known verifier keeps its place).
    pub fn add_pending(&self, verifier: &[u8; 32], name: &str) -> Result<(), String> {
        let hex = crate::codes::hex(verifier);
        self.update_pending(|queue| {
            if !queue.iter().any(|p| p.verifier == hex) {
                queue.push(PendingKey {
                    verifier: hex,
                    name: name.to_string(),
                    since: now(),
                });
            }
        })
    }

    /// Whether the team holds anything: log entries, objects or pending keys.
    pub fn is_empty(&self) -> Result<bool, String> {
        let _lock = lock_dir(&self.state)?;
        self.is_empty_unlocked()
    }

    pub(crate) fn is_empty_unlocked(&self) -> Result<bool, String> {
        let log = fs::symlink_metadata(self.log_path()).map_or(0, |m| m.len());
        Ok(log == 0 && self.folders()?.is_empty() && self.pending_unlocked()?.is_empty())
    }

    /// Forgets the counted total and the queue in memory (after a restore changed the files).
    pub(crate) fn forget_cached(&self) {
        *self.total.lock().unwrap() = None;
        *self.pending.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp() -> (Dir, TeamStore) {
        let dir = std::env::temp_dir().join(format!(
            "patina-relay-team-{}-{}",
            std::process::id(),
            crate::codes::hex(crate::codes::random::<6>().as_ref())
        ));
        crate::store::Store::open(&dir).unwrap();
        let team = TeamStore::open(&dir).unwrap();
        (Dir(dir), team)
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_log_appends_and_loads_in_order() {
        let (_d, team) = temp();
        assert!(team.load().unwrap().is_empty());
        assert!(team.is_empty().unwrap());
        team.append(b"first").unwrap();
        team.append(&[7; 1000]).unwrap();
        assert_eq!(team.load().unwrap(), vec![b"first".to_vec(), vec![7; 1000]]);
        assert!(!team.is_empty().unwrap());
        assert_eq!(mode(team.dir()), 0o700);
        assert_eq!(mode(&team.dir().join(LOG_FILE)), 0o600);
        assert!(team.append(b"").is_err());
        assert!(team.append(&vec![0; MAX_LOG_ENTRY_LEN + 1]).is_err());
        team.append(&vec![1; MAX_LOG_ENTRY_LEN]).unwrap();
        assert_eq!(team.load().unwrap().len(), 3);
    }

    #[test]
    fn a_cut_off_log_is_reported_not_dropped() {
        let (_d, team) = temp();
        team.append(b"one").unwrap();
        team.append(b"two").unwrap();
        let path = team.dir().join(LOG_FILE);
        let bytes = fs::read(&path).unwrap();
        for cut in [bytes.len() - 1, bytes.len() - 4, 9] {
            fs::write(&path, &bytes[..cut]).unwrap();
            let err = team.load().unwrap_err();
            assert!(err.contains("damaged"), "{err}");
        }
        // A zero or huge length is damage too.
        fs::write(&path, [0, 0, 0, 0]).unwrap();
        assert!(team.load().is_err());
        fs::write(&path, [0xff, 0xff, 0xff, 0xff, 1]).unwrap();
        assert!(team.load().is_err());
        assert_eq!(
            split_log(&bytes).unwrap(),
            vec![b"one".to_vec(), b"two".to_vec()]
        );
    }

    #[test]
    fn objects_are_put_listed_read_and_deleted() {
        let (_d, team) = temp();
        let limits = Storage::default();
        let (f, a, b) = ([1; 16], [2; 16], [3; 16]);
        assert_eq!(team.get(&f, &a).unwrap(), None);
        assert!(team.list(&f).unwrap().is_empty());
        team.put(&f, &a, b"aaa", &limits).unwrap();
        team.put(&f, &b, b"bbbbb", &limits).unwrap();
        assert_eq!(team.get(&f, &a).unwrap().unwrap(), b"aaa");
        assert_eq!(team.list(&f).unwrap(), vec![(a, 3), (b, 5)]);
        assert_eq!(team.folders().unwrap(), vec![f]);
        assert_eq!(team.total_bytes().unwrap(), 8);
        // Replaced in place: the total counts the new size only.
        team.put(&f, &a, b"a", &limits).unwrap();
        assert_eq!(team.total_bytes().unwrap(), 6);
        let path = team.dir().join(OBJECTS_DIR).join(hex_id(&f));
        assert_eq!(mode(&path), 0o700);
        assert_eq!(mode(&path.join(hex_id(&a))), 0o600);
        // No temporary files stay behind.
        assert_eq!(fs::read_dir(&path).unwrap().count(), 2);
        assert!(team.delete(&f, &a).unwrap());
        assert!(!team.delete(&f, &a).unwrap());
        assert_eq!(team.list(&f).unwrap(), vec![(b, 5)]);
        assert_eq!(team.total_bytes().unwrap(), 5);
    }

    #[test]
    fn objects_stay_within_the_limits() {
        let (_d, team) = temp();
        let limits = Storage {
            max_object_bytes: 10,
            max_total_bytes: 25,
            max_objects_per_folder: 2,
            ..Storage::default()
        };
        let f = [1; 16];
        assert_eq!(
            team.put(&f, &[1; 16], &[0; 11], &limits),
            Err(PutError::TooLarge)
        );
        team.put(&f, &[1; 16], &[0; 10], &limits).unwrap();
        team.put(&f, &[2; 16], &[0; 10], &limits).unwrap();
        // The folder is full; replacing an object is fine.
        assert_eq!(
            team.put(&f, &[3; 16], &[0; 1], &limits),
            Err(PutError::QuotaExceeded)
        );
        team.put(&f, &[2; 16], &[0; 9], &limits).unwrap();
        // The relay is full (19 + 10 > 25), in another folder too.
        assert_eq!(
            team.put(&[2; 16], &[1; 16], &[0; 10], &limits),
            Err(PutError::QuotaExceeded)
        );
        team.put(&[2; 16], &[1; 16], &[0; 6], &limits).unwrap();
        assert!(team.delete(&f, &[1; 16]).unwrap());
        team.put(&[2; 16], &[2; 16], &[0; 10], &limits).unwrap();
        // A fresh view counts the files on disk.
        let again = TeamStore::open(&team.state).unwrap();
        assert_eq!(again.total_bytes().unwrap(), 25);
    }

    #[test]
    fn the_pending_queue_is_kept_once_per_key() {
        let (_d, team) = temp();
        assert!(team.pending().unwrap().is_empty());
        team.add_pending(&[1; 32], "laptop").unwrap();
        team.add_pending(&[2; 32], "phone").unwrap();
        team.add_pending(&[1; 32], "again").unwrap();
        let queue = team.pending().unwrap();
        assert_eq!(queue.len(), 2);
        assert_eq!(queue[0].name, "laptop");
        assert_eq!(mode(&team.dir().join(PENDING_FILE)), 0o600);
        let removed = team
            .update_pending(|q| {
                let before = q.len();
                q.retain(|p| p.name != "laptop");
                before - q.len()
            })
            .unwrap();
        assert_eq!(removed, 1);
        assert_eq!(team.pending().unwrap()[0].name, "phone");
    }

    #[test]
    fn the_pending_queue_is_read_once_and_kept_in_memory() {
        let (d, team) = temp();
        team.add_pending(&[1; 32], "laptop").unwrap();
        // Requests look at the copy in memory: the file is not read again (a damaged file
        // shows only in a fresh view, e.g. after a restart).
        let path = team.dir().join(PENDING_FILE);
        fs::write(&path, b"not json").unwrap();
        assert_eq!(team.with_pending(<[PendingKey]>::len).unwrap(), 1);
        assert!(TeamStore::open(&d.0).unwrap().pending().is_err());
        // A change is written through and kept.
        team.add_pending(&[2; 32], "phone").unwrap();
        let fresh = TeamStore::open(&d.0).unwrap();
        assert_eq!(fresh.pending().unwrap(), team.pending().unwrap());
        assert_eq!(fresh.pending().unwrap().len(), 2);
        // After a restore the file counts again.
        fs::write(&path, b"[]").unwrap();
        assert_eq!(team.pending().unwrap().len(), 2);
        team.forget_cached();
        assert!(team.pending().unwrap().is_empty());
        // A refused change leaves the queue as it was.
        let err = team.update_pending(|q| {
            for i in 0..=MAX_PENDING {
                q.push(PendingKey {
                    verifier: format!("{i}"),
                    name: "x".into(),
                    since: 0,
                });
            }
        });
        assert!(err.is_err());
        assert!(team.pending().unwrap().is_empty());
    }

    #[test]
    fn a_team_folder_of_another_mode_is_refused() {
        let (d, team) = temp();
        fs::set_permissions(team.dir(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(TeamStore::open(&d.0).is_err());
        assert!(parse_id(&"AB".repeat(16)).is_none());
        assert_eq!(parse_id(&"ab".repeat(16)), Some([0xab; 16]));
    }
}
