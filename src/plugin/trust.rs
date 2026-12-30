// SPDX-License-Identifier: GPL-3.0-or-later
//! The signing keys Patina remembers (trust on first use).
//!
//! A signed package carries the signer's public key; what Patina remembers is its fingerprint
//! (`sign::fingerprint`), per plugin, in `plugin-keys.toml`. The key of the first installed
//! version stays the one a later version must be signed with; another key, or no signature where
//! there was one, is called out as a danger and needs an explicit "yes".

use super::manifest::valid_plugin_id;
use crate::config::{parse_line, quote, Line, Value};

/// The largest key store that is read.
pub const MAX_KEYS_FILE: u64 = 256 << 10;

/// How a package's signature relates to what Patina knows about the plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trust {
    /// No signature. `was_signed`: the installed version of this plugin is signed.
    Unsigned { was_signed: bool },
    /// Signed with a key not seen for this plugin before: it will be remembered.
    NewKey { key: String },
    /// Signed with the remembered key.
    Known { key: String },
    /// Signed with another key than the remembered one.
    Changed { old: String, new: String },
}

impl Trust {
    /// Unsigned or a changed key: the install review shows a danger.
    pub fn is_danger(&self) -> bool {
        matches!(self, Trust::Unsigned { .. } | Trust::Changed { .. })
    }

    /// The signing key (a fingerprint), if signed.
    pub fn key(&self) -> Option<&str> {
        match self {
            Trust::Unsigned { .. } => None,
            Trust::NewKey { key } | Trust::Known { key } => Some(key),
            Trust::Changed { new, .. } => Some(new),
        }
    }
}

/// One remembered key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyEntry {
    pub plugin: String,
    pub key: String,
    /// Unix seconds.
    pub added: u64,
}

/// The remembered keys, one per plugin id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyStore {
    entries: Vec<KeyEntry>,
}

impl KeyStore {
    pub fn get(&self, plugin: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|entry| entry.plugin == plugin)
            .map(|entry| entry.key.as_str())
    }

    /// Remembers `key` for `plugin` (replacing an older one).
    pub fn set(&mut self, plugin: &str, key: &str, now: u64) {
        self.entries.retain(|entry| entry.plugin != plugin);
        self.entries.push(KeyEntry {
            plugin: plugin.to_owned(),
            key: key.to_owned(),
            added: now,
        });
    }

    #[cfg(test)]
    pub fn entries(&self) -> &[KeyEntry] {
        &self.entries
    }
}

/// Reads `plugin-keys.toml` (`[[key]]` tables with `plugin`, `key`, `added`). Broken entries are
/// skipped (a key that is no fingerprint, a bad id); the first entry of a plugin wins.
pub fn parse(text: &str) -> KeyStore {
    fn flush(store: &mut KeyStore, plugin: Option<String>, key: Option<String>, added: u64) {
        if let (Some(plugin), Some(key)) = (plugin, key) {
            if valid_plugin_id(&plugin)
                && super::sign::fingerprint_ok(&key)
                && store.get(&plugin).is_none()
            {
                store.entries.push(KeyEntry { plugin, key, added });
            }
        }
    }
    let mut store = KeyStore::default();
    let (mut plugin, mut key, mut added) = (None, None, 0u64);
    let mut in_entry = false;
    for line in text.lines() {
        match parse_line(line) {
            Some(Line::TableArray(name)) => {
                flush(&mut store, plugin.take(), key.take(), added);
                added = 0;
                in_entry = name == "key";
            }
            Some(Line::Table(_)) => {
                flush(&mut store, plugin.take(), key.take(), added);
                in_entry = false;
            }
            Some(Line::Pair(name, value)) if in_entry => match (name.as_str(), value) {
                ("plugin", Value::Str(text)) => plugin = Some(text),
                ("key", Value::Str(text)) => key = Some(text),
                ("added", Value::Int(secs)) => added = u64::try_from(secs).unwrap_or(0),
                _ => {}
            },
            _ => {}
        }
    }
    flush(&mut store, plugin, key, added);
    store
}

pub fn serialize(store: &KeyStore) -> String {
    let mut out = crate::formats::header_with_version(
        "# Signing keys of plugins, remembered when a plugin was first installed (Patina).\n",
        crate::formats::Kind::PluginKeys,
    );
    for entry in &store.entries {
        out.push_str(&format!(
            "\n[[key]]\nplugin = {}\nkey = {}\nadded = {}\n",
            quote(&entry.plugin),
            quote(&entry.key),
            entry.added
        ));
    }
    out
}

/// How the package's signature (`signed`: the signer's fingerprint, already verified) relates to
/// the remembered key. `installed_signed`: the version installed now is signed. An unsigned file
/// counts as a step down also when only the remembered key says the plugin was signed (it was
/// removed since).
pub fn assess(
    store: &KeyStore,
    plugin: &str,
    signed: Option<&str>,
    installed_signed: bool,
) -> Trust {
    match (signed, store.get(plugin)) {
        (None, known) => Trust::Unsigned {
            was_signed: installed_signed || known.is_some(),
        },
        (Some(key), None) => Trust::NewKey {
            key: key.to_owned(),
        },
        (Some(key), Some(known)) if known == key => Trust::Known {
            key: key.to_owned(),
        },
        (Some(key), Some(known)) => Trust::Changed {
            old: known.to_owned(),
            new: key.to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const KEY_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn trust_on_first_use() {
        let mut store = KeyStore::default();
        assert_eq!(
            assess(&store, "demo", Some(KEY_A), false),
            Trust::NewKey { key: KEY_A.into() }
        );
        store.set("demo", KEY_A, 5);
        assert_eq!(
            assess(&store, "demo", Some(KEY_A), true),
            Trust::Known { key: KEY_A.into() }
        );
        let changed = assess(&store, "demo", Some(KEY_B), true);
        assert_eq!(
            changed,
            Trust::Changed {
                old: KEY_A.into(),
                new: KEY_B.into()
            }
        );
        assert!(changed.is_danger());
        assert_eq!(
            assess(&store, "demo", None, true),
            Trust::Unsigned { was_signed: true }
        );
        assert!(assess(&store, "other", None, false).is_danger());
        // Removed meanwhile (the key stays remembered): an unsigned file is still a step down.
        assert_eq!(
            assess(&store, "demo", None, false),
            Trust::Unsigned { was_signed: true }
        );
        assert_eq!(
            assess(&store, "other", None, false),
            Trust::Unsigned { was_signed: false }
        );
        assert_eq!(
            assess(&store, "other", Some(KEY_A), false),
            Trust::NewKey { key: KEY_A.into() },
            "keys are per plugin"
        );
    }

    #[test]
    fn the_key_store_reads_back_and_skips_broken_entries() {
        let mut store = KeyStore::default();
        store.set("demo", KEY_A, 1_700_000_000);
        store.set("other", KEY_B, 7);
        let text = serialize(&store);
        assert_eq!(parse(&text), store);
        store.set("demo", KEY_B, 9);
        assert_eq!(store.get("demo"), Some(KEY_B));
        assert_eq!(store.entries().len(), 2);
        let broken = format!(
            "[[key]]\nplugin = \"Bad Name\"\nkey = \"{KEY_A}\"\n[[key]]\nplugin = \"x\"\nkey = \"nope\"\n[[key]]\nplugin = \"y\"\n[other]\nplugin = \"z\"\nkey = \"{KEY_A}\"\n"
        );
        assert_eq!(parse(&broken), KeyStore::default());
    }
}
