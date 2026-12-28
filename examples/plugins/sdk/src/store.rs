// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plugin's own key-value store (plugin API 3: `api = 3` in the manifest; no right needed).
//!
//! Text values under text keys that stay between calls and across restarts of Patina: filters
//! the user set up, a cache of the last list, what was seen already. Patina keeps one store per
//! plugin, at most [`MAX_STORE`] bytes ([`MAX_STORE_KEY`] per key); a system policy may allow
//! less. A call reads what it wrote at once; Patina keeps the call's changes only if the call
//! ends without a trap (a panic, running out of time), and writes them to disk shortly after.
//!
//! ```
//! use patina_plugin_sdk::store;
//!
//! store::set("filter", "disk").unwrap();
//! assert_eq!(store::get("filter").unwrap().as_deref(), Some("disk"));
//! store::set_json("seen", &vec![1, 2, 3]).unwrap();
//! assert_eq!(store::get_json::<Vec<u32>>("seen").unwrap(), Some(vec![1, 2, 3]));
//! assert_eq!(store::keys("").unwrap(), ["filter", "seen"]);
//! store::clear().unwrap();
//! ```
//!
//! In WebAssembly these functions call Patina (they are the only imports a plugin may have,
//! and only with `api = 3`; a module of API 1 or 2 that uses them is refused). Elsewhere, as in
//! the plugin's own tests, they work on a store in memory with the same limits, one per thread.

use serde::de::DeserializeOwned;
use serde::Serialize;

pub use crate::limits::{MAX_STORE, MAX_STORE_KEY, STORE_ENTRY_COST};

/// Why a store operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// The key is empty or longer than [`MAX_STORE_KEY`] bytes.
    BadKey,
    /// The value is no valid text.
    BadValue,
    /// The store would hold more than its limit ([`MAX_STORE`] or what the policy allows).
    Full,
    /// The plugin has no store (a policy turned it off, or Patina could not read it).
    Unavailable,
    /// The plugin's memory had no room for the value.
    NoMemory,
    /// The value is no JSON of the asked type ([`get_json`]), or could not be written as JSON.
    Json,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            StoreError::BadKey => "the key is empty or longer than 1024 bytes",
            StoreError::BadValue => "the value is not valid UTF-8 text",
            StoreError::Full => "the plugin's store is full",
            StoreError::Unavailable => "the plugin has no store",
            StoreError::NoMemory => "no memory for the value",
            StoreError::Json => "the value is not the expected JSON",
        })
    }
}

impl std::error::Error for StoreError {}

/// The value of `key`, if there is one.
pub fn get(key: &str) -> Result<Option<String>, StoreError> {
    backend::get(key)
}

/// Sets `key` to `value` (replacing what was there).
pub fn set(key: &str, value: &str) -> Result<(), StoreError> {
    backend::set(key, value)
}

/// Removes `key`; whether it was there.
pub fn delete(key: &str) -> Result<bool, StoreError> {
    backend::delete(key)
}

/// The keys that start with `prefix` (`""`: all of them), sorted.
pub fn keys(prefix: &str) -> Result<Vec<String>, StoreError> {
    backend::keys(prefix)
}

/// Removes every key.
pub fn clear() -> Result<(), StoreError> {
    backend::clear()
}

/// The value of `key` read as JSON of type `T`.
pub fn get_json<T: DeserializeOwned>(key: &str) -> Result<Option<T>, StoreError> {
    get(key)?
        .map(|text| serde_json::from_str(&text).map_err(|_| StoreError::Json))
        .transpose()
}

/// Sets `key` to `value` as JSON.
pub fn set_json<T: Serialize + ?Sized>(key: &str, value: &T) -> Result<(), StoreError> {
    set(
        key,
        &serde_json::to_string(value).map_err(|_| StoreError::Json)?,
    )
}

/// The calls into Patina.
#[cfg(target_arch = "wasm32")]
mod backend {
    use super::StoreError;

    // What Patina's functions return (Patina checks that these are its own).
    const NOT_FOUND: i32 = -1;
    const BAD_KEY: i32 = -2;
    const NO_MEMORY: i32 = -3;
    const BAD_VALUE: i32 = -4;
    const FULL: i32 = -5;
    const UNAVAILABLE: i32 = -6;

    fn error(code: i32) -> StoreError {
        match code {
            BAD_KEY => StoreError::BadKey,
            BAD_VALUE => StoreError::BadValue,
            FULL => StoreError::Full,
            NO_MEMORY => StoreError::NoMemory,
            UNAVAILABLE => StoreError::Unavailable,
            _ => StoreError::Unavailable,
        }
    }

    #[link(wasm_import_module = "patina")]
    unsafe extern "C" {
        fn store_get(key: i32, key_len: i32) -> i64;
        fn store_set(key: i32, key_len: i32, value: i32, value_len: i32) -> i32;
        fn store_delete(key: i32, key_len: i32) -> i32;
        fn store_keys(prefix: i32, prefix_len: i32) -> i64;
        fn store_clear() -> i32;
    }

    fn place(text: &str) -> (i32, i32) {
        (text.as_ptr() as i32, text.len() as i32)
    }

    /// The bytes Patina put into memory from `patina_alloc` (`ptr << 32 | len`).
    fn taken(packed: i64) -> Result<Vec<u8>, StoreError> {
        if packed < 0 {
            return Err(error(packed as i32));
        }
        let (ptr, len) = (
            (packed as u64 >> 32) as usize,
            (packed as u64 & 0xffff_ffff) as usize,
        );
        if len == 0 {
            return Ok(Vec::new());
        }
        // SAFETY: Patina wrote `len` bytes to memory `crate::abi::alloc(len)` handed out: a
        // leaked `Vec<u8>` of exactly `len` bytes, owned by nobody else.
        Ok(unsafe { Vec::from_raw_parts(ptr as *mut u8, len, len) })
    }

    pub fn get(key: &str) -> Result<Option<String>, StoreError> {
        let (ptr, len) = place(key);
        // SAFETY: Patina reads `len` bytes at `ptr`, which `key` holds.
        let packed = unsafe { store_get(ptr, len) };
        if packed == i64::from(NOT_FOUND) {
            return Ok(None);
        }
        String::from_utf8(taken(packed)?)
            .map(Some)
            .map_err(|_| StoreError::BadValue)
    }

    pub fn set(key: &str, value: &str) -> Result<(), StoreError> {
        let ((kptr, klen), (vptr, vlen)) = (place(key), place(value));
        // SAFETY: Patina reads the bytes of `key` and `value` only.
        match unsafe { store_set(kptr, klen, vptr, vlen) } {
            0 => Ok(()),
            code => Err(error(code)),
        }
    }

    pub fn delete(key: &str) -> Result<bool, StoreError> {
        let (ptr, len) = place(key);
        // SAFETY: Patina reads the bytes of `key` only.
        match unsafe { store_delete(ptr, len) } {
            code @ (0 | 1) => Ok(code == 1),
            code => Err(error(code)),
        }
    }

    pub fn keys(prefix: &str) -> Result<Vec<String>, StoreError> {
        let (ptr, len) = place(prefix);
        // SAFETY: Patina reads the bytes of `prefix` only.
        let bytes = taken(unsafe { store_keys(ptr, len) })?;
        serde_json::from_slice(&bytes).map_err(|_| StoreError::Json)
    }

    pub fn clear() -> Result<(), StoreError> {
        // SAFETY: no memory is passed.
        match unsafe { store_clear() } {
            0 => Ok(()),
            code => Err(error(code)),
        }
    }
}

/// Outside WebAssembly (tests): a store in memory per thread, with Patina's limits.
#[cfg(not(target_arch = "wasm32"))]
mod backend {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use super::{StoreError, MAX_STORE, MAX_STORE_KEY, STORE_ENTRY_COST};

    thread_local! {
        static STORE: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
    }

    fn checked(key: &str) -> Result<&str, StoreError> {
        if key.is_empty() || key.len() > MAX_STORE_KEY {
            return Err(StoreError::BadKey);
        }
        Ok(key)
    }

    fn cost(key: &str, value: &str) -> usize {
        key.len() + value.len() + STORE_ENTRY_COST
    }

    pub fn get(key: &str) -> Result<Option<String>, StoreError> {
        let key = checked(key)?;
        Ok(STORE.with(|store| store.borrow().get(key).cloned()))
    }

    pub fn set(key: &str, value: &str) -> Result<(), StoreError> {
        let key = checked(key)?;
        STORE.with(|store| {
            let mut store = store.borrow_mut();
            let used: usize = store.iter().map(|(key, value)| cost(key, value)).sum();
            let old = store.get(key).map_or(0, |old| cost(key, old));
            let new = cost(key, value);
            if new > old && used - old + new > MAX_STORE {
                return Err(StoreError::Full);
            }
            store.insert(key.to_owned(), value.to_owned());
            Ok(())
        })
    }

    pub fn delete(key: &str) -> Result<bool, StoreError> {
        let key = checked(key)?;
        Ok(STORE.with(|store| store.borrow_mut().remove(key).is_some()))
    }

    pub fn keys(prefix: &str) -> Result<Vec<String>, StoreError> {
        if prefix.len() > MAX_STORE_KEY {
            return Err(StoreError::BadKey);
        }
        Ok(STORE.with(|store| {
            store
                .borrow()
                .keys()
                .filter(|key| key.starts_with(prefix))
                .cloned()
                .collect()
        }))
    }

    pub fn clear() -> Result<(), StoreError> {
        STORE.with(|store| store.borrow_mut().clear());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_delete_keys_and_clear() {
        clear().unwrap();
        assert_eq!(get("a"), Ok(None));
        set("filter/1", "disk").unwrap();
        set("filter/2", "").unwrap();
        set("list", &"x".repeat(1 << 20)).unwrap();
        assert_eq!(get("filter/1").unwrap().as_deref(), Some("disk"));
        assert_eq!(get("filter/2").unwrap().as_deref(), Some(""));
        assert_eq!(keys("filter/").unwrap(), ["filter/1", "filter/2"]);
        assert_eq!(delete("filter/1"), Ok(true));
        assert_eq!(delete("filter/1"), Ok(false));
        clear().unwrap();
        assert_eq!(keys("").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn json_values_and_limits() {
        clear().unwrap();
        set_json("seen", &[1, 2]).unwrap();
        assert_eq!(get_json::<Vec<u8>>("seen"), Ok(Some(vec![1, 2])));
        assert_eq!(get_json::<String>("seen"), Err(StoreError::Json));
        assert_eq!(get_json::<String>("missing"), Ok(None));
        assert_eq!(set("", "x"), Err(StoreError::BadKey));
        assert_eq!(
            set(&"k".repeat(MAX_STORE_KEY + 1), "x"),
            Err(StoreError::BadKey)
        );
        assert_eq!(set("big", &"x".repeat(MAX_STORE)), Err(StoreError::Full));
        assert_eq!(StoreError::Full.to_string(), "the plugin's store is full");
    }
}
