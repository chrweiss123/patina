// SPDX-License-Identifier: GPL-3.0-or-later
//! Signatures of plugins and the keys Patina remembers (trust on first use).
//!
//! A signed plugin carries `minisign.pub` and one minisign signature each for `manifest.toml`
//! and `plugin.wasm` (`examples/plugins/pack.sh` makes them). The module's signature binds the
//! pair: its trusted comment is `patina-plugin manifest <signature line of manifest.toml.minisig>`,
//! so a manifest and a module signed for different versions or plugins (with the same key) do not
//! verify together. The key of the first installed version of a plugin is remembered in
//! `plugin-keys.toml`; a later version signed with another key is called out as a danger, and so
//! is an unsigned one.

use super::archive::SignatureFiles;
use super::valid_name;
use crate::config::{parse_line, quote, Line, Value};
use crate::i18n::tr;

/// The largest key store that is read.
pub const MAX_KEYS_FILE: u64 = 256 << 10;

/// How an archive's signature relates to what Patina knows about the plugin.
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

    /// The signing key, if signed.
    pub fn key(&self) -> Option<&str> {
        match self {
            Trust::Unsigned { .. } => None,
            Trust::NewKey { key } | Trust::Known { key } => Some(key),
            Trust::Changed { new, .. } => Some(new),
        }
    }
}

/// The key line of a `minisign.pub` file (its second line), checked to be a minisign key.
pub fn key_line(public_key_file: &str) -> Result<String, String> {
    let line = public_key_file
        .lines()
        .nth(1)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .ok_or_else(|| tr("minisign.pub is not a minisign public key").to_owned())?;
    minisign_verify::PublicKey::from_base64(line)
        .map_err(|_| tr("minisign.pub is not a minisign public key").to_owned())?;
    Ok(line.to_owned())
}

/// The trusted comment the module's signature must carry: it names the manifest's signature
/// (the second line of `manifest.toml.minisig`).
pub fn binding(manifest_sig: &str) -> String {
    let line = manifest_sig.lines().nth(1).unwrap_or_default().trim();
    format!("patina-plugin manifest {line}")
}

/// Verifies both signatures with the archive's key and that they were made for each other;
/// returns the key line.
pub fn verify(sig: &SignatureFiles, manifest: &[u8], wasm: &[u8]) -> Result<String, String> {
    let key = key_line(&sig.public_key)?;
    let check = |what: &str, data: &[u8], signature: &str| {
        crate::updater::check_signature(&sig.public_key, data, signature)
            .map_err(|error| format!("{what}: {error}"))
    };
    check(super::archive::MANIFEST, manifest, &sig.manifest_sig)?;
    let module = check(super::archive::WASM, wasm, &sig.wasm_sig)?;
    // The comment is signed with the module: it was made for exactly this manifest.
    if module.trusted_comment() != binding(&sig.manifest_sig) {
        return Err(
            tr("The signatures of the manifest and the module do not belong together.").to_owned(),
        );
    }
    Ok(key)
}

/// One remembered key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyEntry {
    pub plugin: String,
    pub key: String,
    /// Unix seconds.
    pub added: u64,
}

/// The remembered keys, one per plugin name.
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
/// skipped; the first entry of a plugin wins.
pub fn parse(text: &str) -> KeyStore {
    parse_with(text, |key| {
        minisign_verify::PublicKey::from_base64(key).is_ok()
    })
}

/// [`parse`] with the rule for a key: minisign key lines for API 1 to 5, fingerprints for API 7
/// (`plugin7::sign::fingerprint_ok`).
pub fn parse_with(text: &str, key_ok: fn(&str) -> bool) -> KeyStore {
    fn flush(
        store: &mut KeyStore,
        plugin: Option<String>,
        key: Option<String>,
        added: u64,
        key_ok: fn(&str) -> bool,
    ) {
        if let (Some(plugin), Some(key)) = (plugin, key) {
            if valid_name(&plugin) && key_ok(&key) && store.get(&plugin).is_none() {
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
                flush(&mut store, plugin.take(), key.take(), added, key_ok);
                added = 0;
                in_entry = name == "key";
            }
            Some(Line::Table(_)) => {
                flush(&mut store, plugin.take(), key.take(), added, key_ok);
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
    flush(&mut store, plugin, key, added, key_ok);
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

/// How the archive's signature (`signed`: its verified key line) relates to the remembered key.
/// `installed_signed`: the version installed now is signed. An unsigned file counts as a step
/// down also when only the remembered key says the plugin was signed (it was removed since).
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
    use super::super::fixtures;
    use super::*;

    #[test]
    fn valid_signatures_give_the_key() {
        let key = verify(
            &fixtures::signature_a(),
            fixtures::MANIFEST.as_bytes(),
            fixtures::WASM,
        )
        .unwrap();
        assert_eq!(key, fixtures::KEY_A);
    }

    #[test]
    fn tampered_or_foreign_signatures_fail() {
        let sig = fixtures::signature_a();
        assert!(verify(&sig, b"api = 2\n", fixtures::WASM).is_err());
        let mut wasm = fixtures::WASM.to_vec();
        wasm.push(0);
        assert!(verify(&sig, fixtures::MANIFEST.as_bytes(), &wasm).is_err());
        // The signatures of key B with the public key of A.
        let mixed = SignatureFiles {
            public_key: fixtures::PUB_A.to_owned(),
            ..fixtures::signature_b()
        };
        assert!(verify(&mixed, fixtures::MANIFEST.as_bytes(), fixtures::WASM).is_err());
        // Manifest and wasm signatures swapped.
        let swapped = SignatureFiles {
            manifest_sig: sig.wasm_sig.clone(),
            wasm_sig: sig.manifest_sig.clone(),
            ..sig.clone()
        };
        assert!(verify(&swapped, fixtures::MANIFEST.as_bytes(), fixtures::WASM).is_err());
        let garbage = SignatureFiles {
            public_key: "untrusted comment: x\nnot a key\n".into(),
            ..sig.clone()
        };
        assert!(verify(&garbage, fixtures::MANIFEST.as_bytes(), fixtures::WASM).is_err());
    }

    #[test]
    fn manifest_and_module_of_different_versions_do_not_verify_together() {
        let v1 = fixtures::signature_a();
        let v2 = fixtures::signature_a2();
        let manifest_v2 = fixtures::MANIFEST_V2.as_bytes();
        assert_eq!(
            verify(&v2, manifest_v2, fixtures::WASM_V2).unwrap(),
            fixtures::KEY_A
        );
        // Each signature is valid for its file, with the same key, but they were not made for
        // each other: the old module under the new manifest, and the other way round.
        for (manifest_sig, wasm_sig, manifest, wasm) in [
            (&v2.manifest_sig, &v1.wasm_sig, manifest_v2, fixtures::WASM),
            (
                &v1.manifest_sig,
                &v2.wasm_sig,
                fixtures::MANIFEST.as_bytes(),
                fixtures::WASM_V2,
            ),
        ] {
            let mixed = SignatureFiles {
                manifest_sig: manifest_sig.clone(),
                wasm_sig: wasm_sig.clone(),
                ..v1.clone()
            };
            let error = verify(&mixed, manifest, wasm).unwrap_err();
            assert!(error.contains("do not belong together"), "{error}");
        }
    }

    #[test]
    fn trust_on_first_use() {
        let mut store = KeyStore::default();
        assert_eq!(
            assess(&store, "demo", Some(fixtures::KEY_A), false),
            Trust::NewKey {
                key: fixtures::KEY_A.into()
            }
        );
        store.set("demo", fixtures::KEY_A, 5);
        assert_eq!(
            assess(&store, "demo", Some(fixtures::KEY_A), true),
            Trust::Known {
                key: fixtures::KEY_A.into()
            }
        );
        let changed = assess(&store, "demo", Some(fixtures::KEY_B), true);
        assert_eq!(
            changed,
            Trust::Changed {
                old: fixtures::KEY_A.into(),
                new: fixtures::KEY_B.into()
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
            assess(&store, "other", Some(fixtures::KEY_A), false),
            Trust::NewKey {
                key: fixtures::KEY_A.into()
            },
            "keys are per plugin"
        );
    }

    #[test]
    fn the_key_store_reads_back_and_skips_broken_entries() {
        let mut store = KeyStore::default();
        store.set("demo", fixtures::KEY_A, 1_700_000_000);
        store.set("other", fixtures::KEY_B, 7);
        let text = serialize(&store);
        assert_eq!(parse(&text), store);
        store.set("demo", fixtures::KEY_B, 9);
        assert_eq!(store.get("demo"), Some(fixtures::KEY_B));
        assert_eq!(store.entries().len(), 2);
        let broken = format!(
            "[[key]]\nplugin = \"Bad Name\"\nkey = \"{}\"\n[[key]]\nplugin = \"x\"\nkey = \"nope\"\n[[key]]\nplugin = \"y\"\n[other]\nplugin = \"z\"\nkey = \"{}\"\n",
            fixtures::KEY_A,
            fixtures::KEY_A
        );
        assert_eq!(parse(&broken), KeyStore::default());
    }

    #[test]
    fn key_line_wants_a_real_key() {
        assert_eq!(key_line(fixtures::PUB_A).unwrap(), fixtures::KEY_A);
        assert!(key_line("only one line").is_err());
        assert!(key_line("comment\nRWQ\n").is_err());
    }
}
