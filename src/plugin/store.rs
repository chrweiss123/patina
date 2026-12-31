// SPDX-License-Identifier: GPL-3.0-or-later
//! The key-value store of a plugin (plugin API 7, right `store`): bytes under text keys that stay
//! between calls and across restarts, one store per plugin, in its own folder
//! (`<data>/plugin-data/<id>/store.json`, folder 700, file 600).
//!
//! The host functions of the plugin worker (`plugin_app/host.rs`) call it directly. The file is
//! written later, off the calling thread: the first change schedules a write after [`DEBOUNCE`],
//! which takes every change made until then (atomic: temp file, flushed, rename). Patina writes
//! what is left when it quits ([`flush_all`]).
//!
//! Limits are only there against a plugin that would fill the disk or the memory: [`MAX_TOTAL`]
//! per plugin (a policy may lower it), keys of at most [`MAX_KEY`] bytes. A store file that cannot
//! be read is set aside (renamed, never deleted) and the plugin starts with an empty store; a file
//! of a newer format is left alone and the store is unavailable. Removing the plugin removes its
//! store; an export never contains it.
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
pub const MAX_KEY: usize = 512;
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

/// Why a store operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    BadKey,
    Full,
    /// No data folder, a store file of a newer format, a link in the way, the policy.
    Unavailable,
}

/// The folder of plugin `id`'s data.
pub fn dir(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join(DIR).join(id)
}

/// What an entry counts towards the limit.
pub fn cost(key: &str, value: &[u8]) -> usize {
    key.len() + value.len() + ENTRY_COST
}

/// A key as the plugin passed it: 1 to [`MAX_KEY`] bytes.
pub fn check_key(key: &str) -> Result<&str, StoreError> {
    if key.is_empty() || key.len() > MAX_KEY {
        return Err(StoreError::BadKey);
    }
    Ok(key)
}

/// The entries of a store and what they cost together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entries {
    map: BTreeMap<String, Vec<u8>>,
    used: usize,
}

impl Entries {
    pub fn get(&self, key: &str) -> Option<&[u8]> {
        self.map.get(key).map(Vec::as_slice)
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

    #[cfg(any(test, fuzzing))]
    /// What the entries cost together ([`cost`]).
    pub fn used(&self) -> usize {
        self.used
    }

    /// Sets `key` unless the limit would be passed (the old value of `key` is not counted).
    fn put(&mut self, key: &str, value: &[u8], limit: usize) -> Result<(), StoreError> {
        let old = self.map.get(key).map_or(0, |old| cost(key, old));
        if self.used - old + cost(key, value) > limit {
            return Err(StoreError::Full);
        }
        self.delete(key);
        self.used += cost(key, value);
        self.map.insert(key.to_owned(), value.to_vec());
        Ok(())
    }
}

/// A value in the file: text as it is, other bytes in base64 (`{"b64": ".."}`).
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum FileValue {
    Text(String),
    Bytes { b64: String },
}

/// The store file as it is written.
#[derive(Serialize)]
struct FileOut {
    version: u64,
    entries: BTreeMap<String, FileValue>,
}

/// The store file as it is read (after its version).
#[derive(Deserialize)]
struct FileIn {
    entries: BTreeMap<String, FileValue>,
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
    let mut entries = Entries::default();
    for (key, value) in file.entries {
        check_key(&key).map_err(|_| Unreadable::Corrupt("an invalid key".to_owned()))?;
        let value = match value {
            FileValue::Text(text) => text.into_bytes(),
            FileValue::Bytes { b64 } => crate::base64::decode(&b64)
                .ok_or_else(|| Unreadable::Corrupt("a value is not base64".to_owned()))?,
        };
        entries.used += cost(&key, &value);
        entries.map.insert(key, value);
    }
    Ok(entries)
}

/// The store file of `entries` (read back by [`parse`] to the same entries).
pub fn serialize(entries: &Entries) -> Vec<u8> {
    let file = FileOut {
        version: VERSION,
        entries: entries
            .map
            .iter()
            .map(|(key, value)| {
                let value = match std::str::from_utf8(value) {
                    Ok(text) => FileValue::Text(text.to_owned()),
                    Err(_) => FileValue::Bytes {
                        b64: crate::base64::encode(value),
                    },
                };
                (key.clone(), value)
            })
            .collect(),
    };
    serde_json::to_vec(&file).unwrap_or_default()
}

/// The store of one plugin, shared by the host functions of the worker and the app (which
/// writes it when Patina quits and removes it with the plugin).
pub struct Store {
    /// The plugin, for the log.
    name: String,
    /// The store file (`None`: kept in memory only, as in tests).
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
                write_failed: false,
            }),
            removed: Mutex::new(false),
        }
    }

    /// A store that is never written to a file (tests).
    pub fn memory(name: &str, limit: usize) -> Arc<Store> {
        Arc::new(Store::new(name, None, limit))
    }

    /// Runs `f` on the entries, read from the file first if they are not yet.
    fn with<R>(
        self: &Arc<Self>,
        f: impl FnOnce(&mut Entries, usize) -> Result<(R, bool), StoreError>,
    ) -> Result<R, StoreError> {
        let mut inner = lock(&self.inner);
        if inner.entries.is_none() {
            inner.entries = Some(self.load());
        }
        let limit = inner.limit;
        let Some(Ok(entries)) = inner.entries.as_mut() else {
            return Err(StoreError::Unavailable);
        };
        let (result, changed) = f(entries, limit)?;
        if changed {
            inner.dirty = true;
            self.schedule(&mut inner, DEBOUNCE);
        }
        Ok(result)
    }

    pub fn get(self: &Arc<Self>, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let key = check_key(key)?;
        self.with(|entries, _| Ok((entries.get(key).map(<[u8]>::to_vec), false)))
    }

    pub fn set(self: &Arc<Self>, key: &str, value: &[u8]) -> Result<(), StoreError> {
        let key = check_key(key)?;
        self.with(|entries, limit| entries.put(key, value, limit).map(|()| ((), true)))
    }

    /// Removes `key`; whether it was there.
    pub fn delete(self: &Arc<Self>, key: &str) -> Result<bool, StoreError> {
        let key = check_key(key)?;
        self.with(|entries, _| {
            let had = entries.delete(key);
            Ok((had, had))
        })
    }

    /// The keys that start with `prefix` (at most [`MAX_KEY`] bytes; empty: all), sorted.
    pub fn keys(self: &Arc<Self>, prefix: &str) -> Result<Vec<String>, StoreError> {
        if prefix.len() > MAX_KEY {
            return Err(StoreError::BadKey);
        }
        self.with(|entries, _| {
            Ok((
                entries
                    .keys(prefix)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                false,
            ))
        })
    }

    pub fn clear(self: &Arc<Self>) -> Result<(), StoreError> {
        self.with(|entries, _| {
            entries.clear();
            Ok(((), true))
        })
    }

    #[cfg(test)]
    /// What the entries cost together, and the limit.
    pub fn usage(self: &Arc<Self>) -> Result<(usize, usize), StoreError> {
        self.with(|entries, limit| Ok(((entries.used(), limit), false)))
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
        assert_eq!(store.get("a"), Ok(None));
        store.set("filter/1", b"{\"on\":true}").unwrap();
        store.set("filter/2", b"x").unwrap();
        store.set("bytes", &[0xff, 0, 1]).unwrap();
        assert_eq!(
            store.get("filter/1").unwrap().as_deref(),
            Some(&b"{\"on\":true}"[..])
        );
        assert_eq!(store.get("bytes").unwrap().unwrap(), vec![0xff, 0, 1]);
        assert_eq!(
            store.keys("filter/"),
            Ok(vec!["filter/1".into(), "filter/2".into()])
        );
        assert_eq!(store.keys("").unwrap().len(), 3);
        assert_eq!(store.keys("zzz"), Ok(Vec::new()));
        assert_eq!(store.delete("filter/1"), Ok(true));
        assert_eq!(store.delete("filter/1"), Ok(false));
        store.clear().unwrap();
        assert_eq!(store.keys(""), Ok(Vec::new()));
        assert_eq!(store.usage(), Ok((0, MAX_TOTAL)));
    }

    #[test]
    fn keys_are_checked_and_the_limit_counts_keys_values_and_entries() {
        let store = Store::memory("demo", 200);
        assert_eq!(store.set("", b"x"), Err(StoreError::BadKey));
        assert_eq!(
            store.set(&"k".repeat(MAX_KEY + 1), b"x"),
            Err(StoreError::BadKey)
        );
        store.set("a", &[0; 100]).unwrap();
        assert_eq!(store.set("b", &[0; 100]), Err(StoreError::Full));
        // A value replaced counts once.
        store.set("a", &[0; 120]).unwrap();
        assert_eq!(store.usage(), Ok((1 + 120 + ENTRY_COST, 200)));
        // No store at all.
        let none = Store::memory("demo", 0);
        assert_eq!(none.get("a"), Err(StoreError::Unavailable));
        assert_eq!(none.set("a", b""), Err(StoreError::Unavailable));
    }

    #[test]
    fn the_file_reads_back_and_keeps_its_modes() {
        let data = TempDir::new();
        let store = open(data.path(), "demo", MAX_TOTAL);
        store.set("a", b"text").unwrap();
        store.set("b", &[0xc3, 0x28]).unwrap();
        store.flush();
        let path = file(data.path());
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        let entries = parse(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(entries.get("a"), Some(&b"text"[..]));
        assert_eq!(entries.get("b"), Some(&[0xc3, 0x28][..]));
    }

    #[test]
    fn changes_are_written_after_a_pause_and_when_patina_quits() {
        let data = TempDir::new();
        let store = open(data.path(), "demo", MAX_TOTAL);
        store.set("a", b"1").unwrap();
        assert!(!file(data.path()).exists());
        // The write follows the pause; wait for it, however busy the machine is.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !file(data.path()).exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(DEBOUNCE);
        }
        assert!(file(data.path()).exists());
        store.set("b", b"2").unwrap();
        flush_all();
        let entries = parse(&fs::read(file(data.path())).unwrap()).unwrap();
        assert_eq!(entries.keys(""), ["a", "b"]);
    }

    #[test]
    fn a_corrupt_file_is_set_aside_and_a_newer_one_is_left_alone() {
        let data = TempDir::new();
        let path = file(data.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"{ not json").unwrap();
        let store = open(data.path(), "demo", MAX_TOTAL);
        assert_eq!(store.keys(""), Ok(Vec::new()));
        let aside = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().contains("corrupt"));
        assert!(aside);
        let other = TempDir::new();
        let path = file(other.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"{\"version\":99}").unwrap();
        let newer = open(other.path(), "demo", MAX_TOTAL);
        assert_eq!(newer.get("a"), Err(StoreError::Unavailable));
        assert_eq!(fs::read(&path).unwrap(), b"{\"version\":99}");
    }

    #[test]
    fn a_link_is_never_followed() {
        let data = TempDir::new();
        let elsewhere = TempDir::new();
        fs::create_dir_all(data.path().join(DIR)).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), dir(data.path(), "demo")).unwrap();
        let store = open(data.path(), "demo", MAX_TOTAL);
        assert_eq!(store.set("a", b"1"), Err(StoreError::Unavailable));
        assert!(fs::read_dir(elsewhere.path()).unwrap().next().is_none());
    }

    #[test]
    fn removing_the_plugin_removes_its_store_for_good() {
        let data = TempDir::new();
        let store = open(data.path(), "demo", MAX_TOTAL);
        store.set("a", b"1").unwrap();
        store.flush();
        store.set("b", b"2").unwrap();
        remove(data.path(), "demo").unwrap();
        assert!(fs::symlink_metadata(dir(data.path(), "demo")).is_err());
        store.flush();
        assert_eq!(store.set("c", b""), Err(StoreError::Unavailable));
        std::thread::sleep(DEBOUNCE * 2);
        assert!(fs::symlink_metadata(dir(data.path(), "demo")).is_err());
        let fresh = open(data.path(), "demo", MAX_TOTAL);
        assert_eq!(fresh.get("a"), Ok(None));
        assert!(remove(data.path(), "../x").is_err());
        remove(data.path(), "never-installed").unwrap();
    }

    #[test]
    fn files_read_back_to_the_same_entries() {
        let mut entries = Entries::default();
        entries.put("a", b"x", MAX_TOTAL).unwrap();
        entries.put("ü/\u{0}", b"\"\\\n", MAX_TOTAL).unwrap();
        entries.put("raw", &[0xff, 0xfe], MAX_TOTAL).unwrap();
        let bytes = serialize(&entries);
        assert_eq!(parse(&bytes), Ok(entries));
        for bad in [
            &b""[..],
            b"[]",
            b"{\"version\":1}",
            b"{\"version\":0,\"entries\":{}}",
            b"{\"version\":1,\"entries\":{\"\":\"x\"}}",
            b"{\"version\":1,\"entries\":{\"a\":1}}",
            b"{\"version\":1,\"entries\":{\"a\":{\"b64\":\"***\"}}}",
        ] {
            assert!(matches!(parse(bad), Err(Unreadable::Corrupt(_))), "{bad:?}");
        }
        assert_eq!(parse(b"{\"version\":7}"), Err(Unreadable::Newer(7)));
    }
}
