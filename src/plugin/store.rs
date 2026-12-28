// SPDX-License-Identifier: GPL-3.0-or-later
//! The key-value store of a plugin (plugin API 3): text values under text keys that stay
//! between calls and across restarts, one store per plugin, in its own folder
//! (`$XDG_DATA_HOME/patina/plugin-data/<name>/store.json`, folder 700, file 600).
//!
//! The plugin reaches it through five host functions of the runtime (`plugin_rt.rs`: get, set,
//! delete, list the keys, clear), not through its request and answer: a value of a megabyte or
//! more would otherwise go through every request, and a read would cost another call of the
//! plugin. A call's changes are kept aside ([`Txn`]: the call reads what it wrote) and go into
//! the copy in memory when the call ends without a trap. The file is written later, off the
//! calling thread: the first change schedules a write after [`DEBOUNCE`], which takes every
//! change made until then (atomic: temp file, flushed, rename).
//! Patina writes what is left when it quits ([`flush_all`]).
//!
//! Limits are only there against a plugin that would fill the disk or the memory: [`MAX_TOTAL`]
//! per plugin (a policy may lower it), keys of at most [`MAX_KEY`] bytes. A store file that
//! cannot be read is set aside (renamed, never deleted) and the plugin starts with an empty
//! store; a file of a newer format is left alone and the store is unavailable. Removing the
//! plugin removes its store; updates keep it (not one from another publisher); an export never
//! contains it.
//!
//! Plain Rust (the fuzz crate compiles it: `parse` and `serialize`).

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The folder (in Patina's data folder) with one folder per plugin that has data.
pub const DIR: &str = "plugin-data";
/// The store file in the plugin's folder.
pub const FILE: &str = "store.json";
/// The format version of the store file.
pub const VERSION: u64 = 1;
/// The most one store holds, counted as [`cost`]: 16 MiB (a policy may lower it).
pub const MAX_TOTAL: usize = 16 << 20;
/// The longest key, in bytes.
pub const MAX_KEY: usize = 1024;
/// What every entry costs on top of its key and value: millions of empty values cannot fill
/// the memory either.
pub const ENTRY_COST: usize = 32;
/// The largest store file that is read: [`MAX_TOTAL`] with every byte escaped (`\u0001` is six
/// bytes for one) and room for the frame.
const MAX_FILE: u64 = (MAX_TOTAL as u64) * 6 + (64 << 10);
/// How long after the first change the file is written (the changes until then go with it).
pub const DEBOUNCE: Duration = Duration::from_millis(500);
/// How long after a failed write the file is written again (tests: at once after the pause).
const RETRY: Duration = if cfg!(test) {
    DEBOUNCE
} else {
    Duration::from_secs(10)
};

// What the host functions return for the plugin (the SDK has the same numbers). A get or a
// list of the keys returns the place of its result (`ptr << 32 | len`, never negative), the
// others 0 (delete: 1 when the key was there).
/// The key is not in the store (get).
pub const NOT_FOUND: i32 = -1;
/// The key is empty, longer than [`MAX_KEY`] or not UTF-8.
pub const BAD_KEY: i32 = -2;
/// The plugin's `patina_alloc` gave no memory for the result.
pub const NO_MEMORY: i32 = -3;
/// The value is not UTF-8.
pub const BAD_VALUE: i32 = -4;
/// The store would hold more than its limit.
pub const FULL: i32 = -5;
/// The plugin has no store (no data folder, a store file of a newer format, the policy).
pub const UNAVAILABLE: i32 = -6;

/// Why a store operation failed (the plugin gets [`StoreError::code`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    BadKey,
    BadValue,
    Full,
    Unavailable,
}

impl StoreError {
    pub fn code(self) -> i32 {
        match self {
            StoreError::BadKey => BAD_KEY,
            StoreError::BadValue => BAD_VALUE,
            StoreError::Full => FULL,
            StoreError::Unavailable => UNAVAILABLE,
        }
    }
}

/// The folder of plugin `name`'s data.
pub fn dir(data_dir: &Path, name: &str) -> PathBuf {
    data_dir.join(DIR).join(name)
}

/// What an entry counts towards the limit.
pub fn cost(key: &str, value: &str) -> usize {
    key.len() + value.len() + ENTRY_COST
}

/// A key as the plugin passed it: 1 to [`MAX_KEY`] bytes of UTF-8.
pub fn check_key(key: &[u8]) -> Result<&str, StoreError> {
    if key.is_empty() || key.len() > MAX_KEY {
        return Err(StoreError::BadKey);
    }
    std::str::from_utf8(key).map_err(|_| StoreError::BadKey)
}

/// The entries of a store and what they cost together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entries {
    map: BTreeMap<String, String>,
    used: usize,
}

impl Entries {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.map.get(key).map(String::as_str)
    }

    /// Removes `key`; whether it was there.
    pub fn delete(&mut self, key: &str) -> bool {
        match self.map.remove(key) {
            Some(old) => {
                self.used -= cost(key, &old);
                true
            }
            None => false,
        }
    }

    /// The keys that start with `prefix`, sorted.
    pub fn keys(&self, prefix: &str) -> Vec<&str> {
        self.map
            .range::<str, _>((
                std::ops::Bound::Included(prefix),
                std::ops::Bound::Unbounded,
            ))
            .map(|(key, _)| key.as_str())
            .take_while(|key| key.starts_with(prefix))
            .collect()
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.used = 0;
    }

    /// Sets `key` without a limit (a [`Txn`] checked it).
    fn put(&mut self, key: String, value: String) {
        self.delete(&key);
        self.used += cost(&key, &value);
        self.map.insert(key, value);
    }

    /// What the entries cost together ([`cost`]).
    pub fn used(&self) -> usize {
        self.used
    }
}

/// The store file as it is written.
#[derive(Serialize)]
struct FileOut<'a> {
    version: u64,
    entries: &'a BTreeMap<String, String>,
}

/// The store file as it is read (after its version).
#[derive(Deserialize)]
struct FileIn {
    entries: BTreeMap<String, String>,
}

/// Why a store file is not used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// Not a store file (or a broken one): set aside, the plugin starts empty.
    Corrupt(String),
    /// A store file of a newer Patina: left alone, the store is unavailable.
    Newer(u64),
}

/// Reads a store file. Every key is a valid key; the entries may cost more than a lowered
/// limit (nothing a plugin saved is dropped), never more than [`MAX_FILE`] allows.
pub fn parse(bytes: &[u8]) -> Result<Entries, Unreadable> {
    if bytes.len() as u64 > MAX_FILE {
        return Err(Unreadable::Corrupt("the file is too large".to_owned()));
    }
    #[derive(Deserialize)]
    struct Version {
        version: u64,
    }
    // The version first: a newer format may look different in every other way.
    let version = serde_json::from_slice::<Version>(bytes)
        .map_err(|err| Unreadable::Corrupt(err.to_string()))?
        .version;
    if version > VERSION {
        return Err(Unreadable::Newer(version));
    }
    if version < VERSION {
        return Err(Unreadable::Corrupt(format!("unknown version {version}")));
    }
    let file: FileIn =
        serde_json::from_slice(bytes).map_err(|err| Unreadable::Corrupt(err.to_string()))?;
    let mut used = 0;
    for (key, value) in &file.entries {
        check_key(key.as_bytes()).map_err(|_| Unreadable::Corrupt("an invalid key".to_owned()))?;
        used += cost(key, value);
    }
    Ok(Entries {
        map: file.entries,
        used,
    })
}

/// The store file of `entries` (read back by [`parse`] to the same entries).
pub fn serialize(entries: &Entries) -> Vec<u8> {
    let file = FileOut {
        version: VERSION,
        entries: &entries.map,
    };
    serde_json::to_vec(&file).unwrap_or_default()
}

/// The store of one plugin, shared by the runtime (which calls it from the plugin's host
/// functions) and the app (which writes it when Patina quits and removes it with the plugin).
pub struct Store {
    /// The plugin, for the log.
    name: String,
    /// The store file (`None`: kept in memory only, as for `--check-plugin`).
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
    /// Held while the file is written or removed; true once the store is removed: then it is
    /// never written again.
    removed: Mutex<bool>,
}

struct Inner {
    limit: usize,
    /// `None` until the first operation reads the file; `Err`: unavailable.
    entries: Option<Result<Entries, ()>>,
    /// Changed since the file was last written.
    dirty: bool,
    /// A write is scheduled.
    scheduled: bool,
    /// The plugin was told once in the log that its store is full.
    full_logged: bool,
    /// The last write failed (said once in the log until a write works again).
    write_failed: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // A panic of a host function holding the lock leaves the entries as they were.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    fn new(name: &str, path: Option<PathBuf>, limit: usize) -> Store {
        Store {
            name: name.to_owned(),
            path,
            inner: Mutex::new(Inner {
                limit: limit.min(MAX_TOTAL),
                entries: if limit == 0 { Some(Err(())) } else { None },
                dirty: false,
                scheduled: false,
                full_logged: false,
                write_failed: false,
            }),
            removed: Mutex::new(false),
        }
    }

    /// A store that is never written to a file (checks of a plugin, tests).
    pub fn memory(name: &str, limit: usize) -> Arc<Store> {
        Arc::new(Store::new(name, None, limit))
    }

    /// Runs `f` on the entries, read from the file first if they are not yet.
    fn with<R>(
        &self,
        f: impl FnOnce(&mut Entries, &mut Inner) -> Result<R, StoreError>,
    ) -> Result<R, StoreError> {
        let mut inner = lock(&self.inner);
        if inner.entries.is_none() {
            inner.entries = Some(self.load());
        }
        let mut entries = match inner.entries.take() {
            Some(Ok(entries)) => entries,
            other => {
                inner.entries = other;
                return Err(StoreError::Unavailable);
            }
        };
        let result = f(&mut entries, &mut inner);
        inner.entries = Some(Ok(entries));
        result
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<String>, StoreError> {
        let key = check_key(key)?;
        self.with(|entries, _| Ok(entries.get(key).map(str::to_owned)))
    }

    /// Tests: sets `key` as one call of the plugin would.
    #[cfg(test)]
    pub fn set(self: &Arc<Self>, key: &[u8], value: Vec<u8>) -> Result<(), StoreError> {
        let mut txn = Txn::new(self.clone());
        txn.set(key, value)?;
        txn.commit();
        Ok(())
    }

    /// The keys that start with `prefix` (at most [`MAX_KEY`] bytes; empty: all), sorted.
    pub fn keys(&self, prefix: &[u8]) -> Result<Vec<String>, StoreError> {
        if prefix.len() > MAX_KEY {
            return Err(StoreError::BadKey);
        }
        let prefix = std::str::from_utf8(prefix).map_err(|_| StoreError::BadKey)?;
        self.with(|entries, _| {
            Ok(entries
                .keys(prefix)
                .into_iter()
                .map(str::to_owned)
                .collect())
        })
    }

    /// The length of `key`'s value, if it is there.
    fn value_len(&self, key: &str) -> Result<Option<usize>, StoreError> {
        self.with(|entries, _| Ok(entries.get(key).map(str::len)))
    }

    /// What the entries cost together, and the limit.
    fn usage(&self) -> Result<(usize, usize), StoreError> {
        self.with(|entries, inner| Ok((entries.used(), inner.limit)))
    }

    /// Says once in the log that the store is full.
    fn note_full(&self, used: usize) {
        let mut inner = lock(&self.inner);
        if !inner.full_logged {
            inner.full_logged = true;
            log::info!(
                target: "patina::plugins",
                "plugins: the store of {} is full ({used} of {} bytes)",
                self.name,
                inner.limit
            );
        }
    }

    /// Notes a change and schedules the write of the file (once until it is written).
    fn changed(self: &Arc<Self>, inner: &mut Inner) {
        inner.dirty = true;
        self.schedule(inner, DEBOUNCE);
    }

    /// Writes the file after `delay` on a thread of its own, unless that is scheduled already.
    fn schedule(self: &Arc<Self>, inner: &mut Inner, delay: Duration) {
        if inner.scheduled || self.path.is_none() {
            return;
        }
        inner.scheduled = true;
        let store = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("patina-plugin-store".into())
            .spawn(move || {
                std::thread::sleep(delay);
                store.flush();
            });
        if spawned.is_err() {
            // No thread: the next change tries again, and quitting writes it.
            inner.scheduled = false;
        }
    }

    /// Writes the file now if anything changed since it was last written (and the store is
    /// not removed); a write that fails is tried again after [`RETRY`].
    pub fn flush(self: &Arc<Self>) {
        if !self.write_out() {
            let mut inner = lock(&self.inner);
            self.schedule(&mut inner, RETRY);
        }
    }

    /// [`Store::flush`] without trying again: false when the write failed (the store stays
    /// changed).
    fn write_out(&self) -> bool {
        let Some(path) = &self.path else {
            return true;
        };
        let removed = lock(&self.removed);
        if *removed {
            return true;
        }
        let bytes = {
            let mut inner = lock(&self.inner);
            inner.scheduled = false;
            match &inner.entries {
                Some(Ok(entries)) if inner.dirty => {
                    let bytes = serialize(entries);
                    inner.dirty = false;
                    bytes
                }
                _ => return true,
            }
        };
        let result = write(path, &bytes);
        let mut inner = lock(&self.inner);
        match result {
            Ok(()) => {
                inner.write_failed = false;
                true
            }
            Err(error) => {
                if !std::mem::replace(&mut inner.write_failed, true) {
                    log::warn!(
                        target: "patina::plugins",
                        "plugins: the store of {} could not be written: {error}; it is tried again",
                        self.name
                    );
                }
                inner.dirty = true;
                false
            }
        }
    }

    /// Reads the store file: missing is empty, unreadable is set aside (empty), newer or a
    /// folder that is a link is unavailable.
    fn load(&self) -> Result<Entries, ()> {
        let Some(path) = &self.path else {
            return Ok(Entries::default());
        };
        if !folders_ok(path) {
            log::warn!(
                target: "patina::plugins",
                "plugins: the data folder of {} is not a plain folder; its store is not used",
                self.name
            );
            return Err(());
        }
        let bytes = match read(path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(Entries::default()),
            Err(error) => {
                log::warn!(
                    target: "patina::plugins",
                    "plugins: the store of {} could not be read: {error}",
                    self.name
                );
                return Err(());
            }
        };
        match parse(&bytes) {
            Ok(entries) => Ok(entries),
            Err(Unreadable::Newer(version)) => {
                log::warn!(
                    target: "patina::plugins",
                    "plugins: the store of {} has the newer format {version}; it is not used",
                    self.name
                );
                Err(())
            }
            Err(Unreadable::Corrupt(why)) => {
                let aside = set_aside(path);
                log::warn!(
                    target: "patina::plugins",
                    "plugins: the store of {} could not be read ({why}); kept as {} and started \
                     empty",
                    self.name,
                    aside.as_deref().map_or("-".into(), |path| path.display().to_string())
                );
                Ok(Entries::default())
            }
        }
    }
}

impl Drop for Store {
    /// The last handle goes (the plugin was turned off or updated): what is not yet written is
    /// (a scheduled write holds a handle, so this is only left after a thread could not start).
    fn drop(&mut self) {
        self.write_out();
    }
}

/// The changes one call of a plugin makes to its store. What the call reads includes them; the
/// store gets them only with [`Txn::commit`], which the runtime does when the call ended without
/// a trap: a call that fails half-way changes nothing (as it changes nothing else).
pub struct Txn {
    store: Arc<Store>,
    /// The call cleared the store first.
    cleared: bool,
    /// Set (`Some`) or deleted (`None`) keys.
    changes: BTreeMap<String, Option<String>>,
    /// What the store holds with the changes ([`cost`]), once needed.
    used: Option<usize>,
}

impl Txn {
    pub fn new(store: Arc<Store>) -> Txn {
        Txn {
            store,
            cleared: false,
            changes: BTreeMap::new(),
            used: None,
        }
    }

    /// The length of `key`'s value as the call sees it.
    fn visible_len(&self, key: &str) -> Result<Option<usize>, StoreError> {
        match self.changes.get(key) {
            Some(change) => Ok(change.as_ref().map(String::len)),
            None if self.cleared => Ok(None),
            None => self.store.value_len(key),
        }
    }

    /// What the store holds with the changes, and its limit.
    fn usage(&mut self) -> Result<(usize, usize), StoreError> {
        let (used, limit) = self.store.usage()?;
        Ok((*self.used.get_or_insert(used), limit))
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<String>, StoreError> {
        let key = check_key(key)?;
        match self.changes.get(key) {
            Some(change) => Ok(change.clone()),
            None if self.cleared => {
                // Unavailable stays unavailable.
                self.store.usage()?;
                Ok(None)
            }
            None => self.store.get(key.as_bytes()),
        }
    }

    /// Sets `key` to `value`; a change that makes nothing larger is always allowed.
    pub fn set(&mut self, key: &[u8], value: Vec<u8>) -> Result<(), StoreError> {
        let key = check_key(key)?;
        let value = String::from_utf8(value).map_err(|_| StoreError::BadValue)?;
        let (used, limit) = self.usage()?;
        let old = self
            .visible_len(key)?
            .map_or(0, |len| key.len() + len + ENTRY_COST);
        let new = cost(key, &value);
        // Another call may have committed since `used` was counted (two runtimes during a
        // reload): never below zero.
        let after = used.saturating_sub(old) + new;
        if new > old && after > limit {
            self.store.note_full(used);
            return Err(StoreError::Full);
        }
        self.changes.insert(key.to_owned(), Some(value));
        self.used = Some(after);
        Ok(())
    }

    /// Removes `key`; whether it was there.
    pub fn delete(&mut self, key: &[u8]) -> Result<bool, StoreError> {
        let key = check_key(key)?;
        let (used, _) = self.usage()?;
        let Some(len) = self.visible_len(key)? else {
            return Ok(false);
        };
        self.changes.insert(key.to_owned(), None);
        self.used = Some(used.saturating_sub(key.len() + len + ENTRY_COST));
        Ok(true)
    }

    /// The keys that start with `prefix` (at most [`MAX_KEY`] bytes; empty: all), sorted.
    pub fn keys(&self, prefix: &[u8]) -> Result<Vec<String>, StoreError> {
        let mut keys: std::collections::BTreeSet<String> = if self.cleared {
            self.store.usage()?;
            Default::default()
        } else {
            self.store.keys(prefix)?.into_iter().collect()
        };
        let prefix = std::str::from_utf8(prefix).map_err(|_| StoreError::BadKey)?;
        let changed = self
            .changes
            .range::<str, _>((
                std::ops::Bound::Included(prefix),
                std::ops::Bound::Unbounded,
            ))
            .take_while(|(key, _)| key.starts_with(prefix));
        for (key, change) in changed {
            match change {
                Some(_) => keys.insert(key.clone()),
                None => keys.remove(key),
            };
        }
        Ok(keys.into_iter().collect())
    }

    pub fn clear(&mut self) -> Result<(), StoreError> {
        self.store.usage()?;
        self.cleared = true;
        self.changes.clear();
        self.used = Some(0);
        Ok(())
    }

    /// Gives the store the call's changes (and schedules the write of the file).
    pub fn commit(self) {
        if !self.cleared && self.changes.is_empty() {
            return;
        }
        let Txn {
            store,
            cleared,
            changes,
            ..
        } = self;
        let _ = store.with(|entries, inner| {
            if cleared {
                entries.clear();
            }
            for (key, change) in changes {
                match change {
                    Some(value) => entries.put(key, value),
                    None => {
                        entries.delete(&key);
                    }
                }
            }
            store.changed(inner);
            Ok(())
        });
    }
}

/// Whether the plugin's folder and `plugin-data` above it are plain folders (or missing), not
/// links: the store never writes or reads through a link.
fn folders_ok(path: &Path) -> bool {
    path.ancestors().skip(1).take(2).all(|dir| {
        fs::symlink_metadata(dir).map_or_else(
            |err| err.kind() == io::ErrorKind::NotFound,
            |meta| meta.is_dir(),
        )
    })
}

/// Why the store file of plugin `name` would not be used, for `patina --check-config` (read
/// only: nothing is set aside); `None` when it is missing or usable.
pub fn check(data_dir: &Path, name: &str) -> Option<Unreadable> {
    let path = dir(data_dir, name).join(FILE);
    if !folders_ok(&path) {
        return Some(Unreadable::Corrupt(
            "the data folder is not a plain folder".to_owned(),
        ));
    }
    match read(&path) {
        Ok(None) => None,
        Ok(Some(bytes)) => parse(&bytes).err(),
        Err(error) => Some(Unreadable::Corrupt(error.to_string())),
    }
}

/// The bytes of the store file; `None` when it is missing. A link, a FIFO or anything else
/// that is not a regular file reads as a file that is not a store file (empty bytes).
fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
    {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) if err.raw_os_error() == Some(libc::ELOOP) => return Ok(Some(Vec::new())),
        other => other?,
    };
    if !file.metadata()?.is_file() {
        return Ok(Some(Vec::new()));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

/// Renames an unreadable store file to `store.json.corrupt-<seconds>` (`-<seconds>-<n>` when
/// that is taken: an earlier one is never replaced; a link is renamed, not followed); its new
/// path.
fn set_aside(path: &Path) -> Option<PathBuf> {
    let base = format!("{FILE}.corrupt-{}", crate::clock::now_secs());
    let aside = (0..1000)
        .map(|n| match n {
            0 => path.with_file_name(&base),
            n => path.with_file_name(format!("{base}-{n}")),
        })
        .find(|aside| fs::symlink_metadata(aside).is_err())?;
    fs::rename(path, &aside).ok().map(|()| aside)
}

/// Writes the store file atomically (folder 700, file 600, flushed before the rename), never
/// through a link.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if !folders_ok(path) {
        return Err(io::Error::other("the data folder is not a plain folder"));
    }
    crate::config::write_atomic(path, |file| io::Write::write_all(file, bytes))
}

/// The stores in use, by their file: a plugin loaded again (turned off and on, updated) gets
/// the same store, with what it wrote and what is not yet in the file.
fn open_stores() -> &'static Mutex<HashMap<PathBuf, Weak<Store>>> {
    static OPEN: std::sync::OnceLock<Mutex<HashMap<PathBuf, Weak<Store>>>> =
        std::sync::OnceLock::new();
    OPEN.get_or_init(Mutex::default)
}

/// The store of plugin `name` in Patina's data folder `data_dir`, holding at most `limit`
/// (0: no store, every operation is `UNAVAILABLE`). The file is read with the first operation.
pub fn open(data_dir: &Path, name: &str, limit: usize) -> Arc<Store> {
    let path = dir(data_dir, name).join(FILE);
    let mut open = lock(open_stores());
    open.retain(|_, store| store.strong_count() > 0);
    if let Some(store) = open.get(&path).and_then(Weak::upgrade) {
        let mut inner = lock(&store.inner);
        inner.limit = limit.min(MAX_TOTAL);
        if limit == 0 {
            inner.entries = Some(Err(()));
        }
        drop(inner);
        return store;
    }
    let store = Arc::new(Store::new(name, Some(path.clone()), limit));
    open.insert(path, Arc::downgrade(&store));
    store
}

/// Writes every store with changes (when Patina quits).
pub fn flush_all() {
    let stores: Vec<Arc<Store>> = lock(open_stores())
        .values()
        .filter_map(Weak::upgrade)
        .collect();
    for store in stores {
        store.flush();
    }
}

/// Removes the store of plugin `name` (with the plugin): the open one is never written again
/// and the plugin's data folder goes (a link in its place is removed, not followed).
pub fn remove(data_dir: &Path, name: &str) -> io::Result<()> {
    if !super::valid_name(name) {
        return Err(io::Error::other("invalid plugin name"));
    }
    let folder = dir(data_dir, name);
    let path = folder.join(FILE);
    let held = lock(open_stores())
        .remove(&path)
        .as_ref()
        .and_then(Weak::upgrade);
    // Held until the folder is gone: a write that waits for it finds the store removed.
    let _removed = held.as_ref().map(|store| {
        let mut removed = lock(&store.removed);
        *removed = true;
        let mut inner = lock(&store.inner);
        inner.entries = Some(Err(()));
        inner.dirty = false;
        removed
    });
    match fs::symlink_metadata(&folder) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&folder),
        Ok(_) => fs::remove_file(&folder),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn file(data: &Path) -> PathBuf {
        dir(data, "demo").join(FILE)
    }

    #[test]
    fn set_get_delete_list_and_clear() {
        let store = Store::memory("demo", MAX_TOTAL);
        assert_eq!(store.get(b"a"), Ok(None));
        store.set(b"filter/1", b"{\"on\":true}".to_vec()).unwrap();
        store.set(b"filter/2", b"x".to_vec()).unwrap();
        store
            .set(b"list", "ä".repeat(1 << 19).into_bytes())
            .unwrap();
        assert_eq!(
            store.get(b"filter/1").unwrap().as_deref(),
            Some("{\"on\":true}")
        );
        assert_eq!(store.get(b"list").unwrap().unwrap().len(), 1 << 20);
        assert_eq!(
            store.keys(b"filter/"),
            Ok(vec!["filter/1".into(), "filter/2".into()])
        );
        assert_eq!(store.keys(b"").unwrap().len(), 3);
        assert_eq!(store.keys(b"zzz"), Ok(Vec::new()));
        let mut txn = Txn::new(store.clone());
        assert_eq!(txn.delete(b"filter/1"), Ok(true));
        assert_eq!(txn.delete(b"filter/1"), Ok(false));
        txn.commit();
        assert_eq!(store.get(b"filter/1"), Ok(None));
        store.set(b"filter/2", b"y".to_vec()).unwrap();
        assert_eq!(store.get(b"filter/2").unwrap().as_deref(), Some("y"));
        let mut txn = Txn::new(store.clone());
        txn.clear().unwrap();
        txn.commit();
        assert_eq!(store.keys(b""), Ok(Vec::new()));
    }

    #[test]
    fn keys_and_values_are_checked() {
        let store = Store::memory("demo", MAX_TOTAL);
        assert_eq!(store.set(b"", b"x".to_vec()), Err(StoreError::BadKey));
        let long = vec![b'k'; MAX_KEY + 1];
        assert_eq!(store.set(&long, b"x".to_vec()), Err(StoreError::BadKey));
        assert_eq!(store.get(&long), Err(StoreError::BadKey));
        assert_eq!(store.keys(&long), Err(StoreError::BadKey));
        assert_eq!(store.set(b"\xff", b"x".to_vec()), Err(StoreError::BadKey));
        assert_eq!(store.set(b"k", b"\xff".to_vec()), Err(StoreError::BadValue));
        store.set(&vec![b'k'; MAX_KEY], Vec::new()).unwrap();
        assert_eq!(StoreError::Full.code(), FULL);
        assert_eq!(StoreError::Unavailable.code(), UNAVAILABLE);
    }

    #[test]
    fn the_limit_counts_keys_values_and_entries() {
        let store = Store::memory("demo", 100);
        store.set(b"a", vec![b'x'; 100 - 1 - ENTRY_COST]).unwrap();
        assert_eq!(store.set(b"b", Vec::new()), Err(StoreError::Full));
        // Smaller or equal changes always go, the full store is still read.
        store.set(b"a", b"small".to_vec()).unwrap();
        store.set(b"b", Vec::new()).unwrap();
        assert_eq!(store.get(b"a").unwrap().as_deref(), Some("small"));
        // A limit of 0 (the policy) is no store at all.
        let none = Store::memory("demo", 0);
        assert_eq!(none.get(b"a"), Err(StoreError::Unavailable));
        assert_eq!(none.set(b"a", Vec::new()), Err(StoreError::Unavailable));
    }

    #[test]
    fn the_file_reads_back_and_keeps_its_modes() {
        let data = TempDir::new();
        let store = open(data.path(), "demo", MAX_TOTAL);
        store
            .set(b"k", "line\n\"quoted\" \u{1}".as_bytes().to_vec())
            .unwrap();
        store.set(b"big", vec![b'z'; 1 << 20]).unwrap();
        store.flush();
        assert_eq!(mode(&file(data.path())), 0o600);
        assert_eq!(mode(&dir(data.path(), "demo")), 0o700);
        // Loaded again after Patina restarted (no store open any more).
        drop(store);
        let again = open(data.path(), "demo", MAX_TOTAL);
        assert_eq!(
            again.get(b"k").unwrap().as_deref(),
            Some("line\n\"quoted\" \u{1}")
        );
        assert_eq!(again.get(b"big").unwrap().unwrap().len(), 1 << 20);
        // Opened while still open: the same store, with what is not written yet.
        again.set(b"new", b"1".to_vec()).unwrap();
        let same = open(data.path(), "demo", MAX_TOTAL);
        assert!(Arc::ptr_eq(&again, &same));
        assert_eq!(same.get(b"new").unwrap().as_deref(), Some("1"));
    }

    #[test]
    fn changes_are_written_after_a_pause_and_when_patina_quits() {
        let data = TempDir::new();
        let store = open(data.path(), "demo", MAX_TOTAL);
        store.set(b"a", b"1".to_vec()).unwrap();
        // Not on the calling thread.
        assert!(fs::symlink_metadata(file(data.path())).is_err());
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while fs::symlink_metadata(file(data.path())).is_err() {
            assert!(std::time::Instant::now() < deadline, "never written");
            std::thread::sleep(Duration::from_millis(20));
        }
        // What `flush_all` writes at the end, before the pause is over.
        store.set(b"b", b"2".to_vec()).unwrap();
        flush_all();
        let entries = parse(&fs::read(file(data.path())).unwrap()).unwrap();
        assert_eq!(entries.get("b"), Some("2"));
    }

    /// A write that fails (the disk full, the folder blocked) is tried again later, not only
    /// with the next change or when Patina quits.
    #[test]
    fn a_failed_write_is_tried_again() {
        let data = TempDir::new();
        let store = open(data.path(), "failing", MAX_TOTAL);
        store.set(b"a", b"1".to_vec()).unwrap();
        // A file where the folder `plugin-data` belongs (before the pause is over): the write
        // fails.
        fs::write(data.path().join(DIR), b"x").unwrap();
        let path = dir(data.path(), "failing").join(FILE);
        std::thread::sleep(DEBOUNCE * 2);
        fs::remove_file(data.path().join(DIR)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while fs::symlink_metadata(&path).is_err() {
            assert!(std::time::Instant::now() < deadline, "never written");
            std::thread::sleep(Duration::from_millis(20));
        }
        let entries = parse(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(entries.get("a"), Some("1"));
    }

    #[test]
    fn a_write_leaves_no_partial_file() {
        let data = TempDir::new();
        let path = file(data.path());
        let store = open(data.path(), "demo", MAX_TOTAL);
        store.set(b"a", vec![b'0'; 1 << 20]).unwrap();
        store.flush();
        // A reader always finds a whole store, the old one or the new one.
        let writer = {
            let store = store.clone();
            std::thread::spawn(move || {
                for round in 1..=20u8 {
                    store.set(b"a", vec![b'0' + round % 10; 1 << 20]).unwrap();
                    store.flush();
                }
            })
        };
        while !writer.is_finished() {
            let entries = parse(&fs::read(&path).unwrap()).expect("a whole store file");
            assert_eq!(entries.get("a").unwrap().len(), 1 << 20);
        }
        writer.join().unwrap();
        // No temp file is left next to it.
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from(FILE)]);
    }

    #[test]
    fn a_corrupt_file_is_set_aside_and_the_store_starts_empty() {
        let data = TempDir::new();
        let path = file(data.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"{\"version\":1,\"entries\":{\"a\":").unwrap();
        let store = open(data.path(), "demo", MAX_TOTAL);
        assert_eq!(store.get(b"a"), Ok(None));
        let aside: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(aside.len(), 1);
        assert!(aside[0].starts_with("store.json.corrupt-"), "{aside:?}");
        store.set(b"a", b"1".to_vec()).unwrap();
        store.flush();
        assert_eq!(
            parse(&fs::read(&path).unwrap()).unwrap().get("a"),
            Some("1")
        );
    }

    /// Two broken files within one second are both kept.
    #[test]
    fn a_file_set_aside_never_replaces_an_earlier_one() {
        let data = TempDir::new();
        let path = file(data.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut kept = Vec::new();
        for text in ["first", "second", "third"] {
            fs::write(&path, text).unwrap();
            kept.push(set_aside(&path).unwrap());
        }
        let texts: Vec<String> = kept
            .iter()
            .map(|aside| fs::read_to_string(aside).unwrap())
            .collect();
        assert_eq!(texts, ["first", "second", "third"]);
    }

    #[test]
    fn a_link_is_never_followed() {
        let data = TempDir::new();
        let target = data.path().join("elsewhere");
        fs::write(&target, b"{\"version\":1,\"entries\":{\"a\":\"secret\"}}").unwrap();
        let path = file(data.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        let store = open(data.path(), "demo", MAX_TOTAL);
        assert_eq!(
            store.get(b"a"),
            Ok(None),
            "the link was set aside, not read"
        );
        store.set(b"a", b"mine".to_vec()).unwrap();
        store.flush();
        assert!(fs::read_to_string(&target).unwrap().contains("secret"));
        assert!(!fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        // A data folder that is a link: no store.
        let other = TempDir::new();
        fs::create_dir_all(other.path().join(DIR)).unwrap();
        std::os::unix::fs::symlink(data.path(), dir(other.path(), "demo")).unwrap();
        let linked = open(other.path(), "demo", MAX_TOTAL);
        assert_eq!(linked.get(b"a"), Err(StoreError::Unavailable));
    }

    #[test]
    fn a_newer_file_is_left_alone() {
        let data = TempDir::new();
        let path = file(data.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let newer = b"{\"version\":2,\"data\":[]}";
        fs::write(&path, newer).unwrap();
        let store = open(data.path(), "demo", MAX_TOTAL);
        assert_eq!(store.get(b"a"), Err(StoreError::Unavailable));
        assert_eq!(store.set(b"a", Vec::new()), Err(StoreError::Unavailable));
        store.flush();
        assert_eq!(fs::read(&path).unwrap(), newer);
    }

    #[test]
    fn removing_the_plugin_removes_its_store_for_good() {
        let data = TempDir::new();
        let store = open(data.path(), "demo", MAX_TOTAL);
        store.set(b"a", b"1".to_vec()).unwrap();
        store.flush();
        store.set(b"b", b"2".to_vec()).unwrap();
        remove(data.path(), "demo").unwrap();
        assert!(fs::symlink_metadata(dir(data.path(), "demo")).is_err());
        // A late write of the old store (its plugin was still running) makes nothing again.
        store.flush();
        assert_eq!(store.set(b"c", Vec::new()), Err(StoreError::Unavailable));
        std::thread::sleep(DEBOUNCE * 2);
        assert!(fs::symlink_metadata(dir(data.path(), "demo")).is_err());
        // Installed again: a new, empty store.
        let fresh = open(data.path(), "demo", MAX_TOTAL);
        assert_eq!(fresh.get(b"a"), Ok(None));
        assert!(remove(data.path(), "../x").is_err());
        remove(data.path(), "never-installed").unwrap();
    }

    #[test]
    fn a_call_sees_its_changes_and_the_store_gets_them_only_on_commit() {
        let store = Store::memory("demo", 200);
        store.set(b"a", b"1".to_vec()).unwrap();
        store.set(b"b", b"2".to_vec()).unwrap();
        let mut txn = Txn::new(store.clone());
        txn.set(b"c", b"3".to_vec()).unwrap();
        assert_eq!(txn.delete(b"a"), Ok(true));
        assert_eq!(txn.delete(b"a"), Ok(false));
        assert_eq!(txn.get(b"c").unwrap().as_deref(), Some("3"));
        assert_eq!(txn.get(b"a"), Ok(None));
        assert_eq!(txn.keys(b""), Ok(vec!["b".into(), "c".into()]));
        // The limit counts the changes: 200 bytes are full after b, c and 100 more.
        assert_eq!(txn.set(b"d", vec![b'x'; 200]), Err(StoreError::Full));
        // Not committed (the call trapped): the store is as it was.
        drop(txn);
        assert_eq!(store.keys(b""), Ok(vec!["a".into(), "b".into()]));
        let mut txn = Txn::new(store.clone());
        txn.clear().unwrap();
        assert_eq!(txn.keys(b""), Ok(Vec::new()));
        assert_eq!(txn.get(b"b"), Ok(None));
        txn.set(b"z", vec![b'x'; 100]).unwrap();
        txn.commit();
        assert_eq!(store.keys(b""), Ok(vec!["z".into()]));
        assert_eq!(store.usage(), Ok((1 + 100 + ENTRY_COST, 200)));
        // Without a store, a call's operations say so.
        let mut none = Txn::new(Store::memory("demo", 0));
        assert_eq!(none.get(b"a"), Err(StoreError::Unavailable));
        assert_eq!(none.set(b"a", Vec::new()), Err(StoreError::Unavailable));
        assert_eq!(none.clear(), Err(StoreError::Unavailable));
        assert_eq!(none.keys(b""), Err(StoreError::Unavailable));
    }

    /// Two calls at once (a call of the runtime before a reload still runs while the new one
    /// starts the plugin): what one commits is not in what the other counted.
    #[test]
    fn a_call_that_counted_before_another_committed_never_counts_below_zero() {
        let store = Store::memory("demo", MAX_TOTAL);
        let mut late = Txn::new(store.clone());
        late.set(b"y", b"1".to_vec()).unwrap();
        let mut early = Txn::new(store.clone());
        early.set(b"x", vec![b'x'; 1000]).unwrap();
        early.commit();
        assert_eq!(late.delete(b"x"), Ok(true));
        late.set(b"x", vec![b'x'; 10]).unwrap();
        late.commit();
        assert_eq!(store.get(b"x").unwrap().as_deref(), Some("xxxxxxxxxx"));
    }

    /// A plugin built with the SDK reads its codes: they must be these (the SDK's limits are
    /// checked in `api.rs`).
    #[test]
    fn the_sdk_knows_the_store() {
        let sdk = include_str!("../../examples/plugins/sdk/src/store.rs");
        for (name, code) in [
            ("NOT_FOUND", NOT_FOUND),
            ("BAD_KEY", BAD_KEY),
            ("NO_MEMORY", NO_MEMORY),
            ("BAD_VALUE", BAD_VALUE),
            ("FULL", FULL),
            ("UNAVAILABLE", UNAVAILABLE),
        ] {
            let line = format!("const {name}: i32 = {code};");
            assert!(sdk.contains(&line), "{line}");
        }
    }

    #[test]
    fn files_read_back_to_the_same_entries() {
        let mut entries = Entries::default();
        entries.put("a".into(), "x".into());
        entries.put("ü/\u{0}".into(), "\"\\\n".into());
        let bytes = serialize(&entries);
        assert_eq!(parse(&bytes), Ok(entries));
        for bad in [
            &b""[..],
            b"[]",
            b"{\"version\":1}",
            b"{\"version\":0,\"entries\":{}}",
            b"{\"version\":1,\"entries\":{\"\":\"x\"}}",
            b"{\"version\":1,\"entries\":{\"a\":1}}",
        ] {
            assert!(matches!(parse(bad), Err(Unreadable::Corrupt(_))), "{bad:?}");
        }
        assert_eq!(parse(b"{\"version\":7}"), Err(Unreadable::Newer(7)));
    }
}
