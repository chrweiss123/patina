// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: a small package and keys made in the test.

use std::collections::BTreeMap;

use super::archive::{self, Package, COMPONENT_MAGIC, PNG_MAGIC};
use super::sign::SigningKey;

pub const MANIFEST: &str = r#"id = "demo"
name = "Demo"
version = "1.0.0"
api = 7
authors = ["Jane Doe"]
license = "MIT"
description = "A demo plugin."
component = "plugin.wasm"
icon = "icon.png"

[[rights]]
id = "dock.command"
why = "Adds a command."

[[rights]]
id = "net.fetch"
why = "Reads the list."

[docks]
command = ["hello"]

[net]
api = "api.example.org"

[l10n]
files = ["l10n/en.ftl", "l10n/de.ftl"]
"#;

pub fn component() -> Vec<u8> {
    [COMPONENT_MAGIC.as_slice(), b"component body"].concat()
}

pub fn files() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        ("plugin.wasm".to_owned(), component()),
        (
            "icon.png".to_owned(),
            [PNG_MAGIC.as_slice(), b"png"].concat(),
        ),
        ("l10n/en.ftl".to_owned(), b"cmd-hello = Hello\n".to_vec()),
        (
            "l10n/de.ftl".to_owned(),
            "cmd-hello = Hallo\n".as_bytes().to_vec(),
        ),
    ])
}

pub fn key() -> SigningKey {
    SigningKey::generate().unwrap()
}

pub fn package(manifest: &str, key: Option<&SigningKey>) -> Package {
    archive::pack(manifest, files(), key).unwrap()
}

/// The package file of `MANIFEST`, signed with `key`.
pub fn signed_bytes(key: &SigningKey) -> Vec<u8> {
    package(MANIFEST, Some(key)).to_bytes().unwrap()
}

pub fn unsigned_bytes() -> Vec<u8> {
    package(MANIFEST, None).to_bytes().unwrap()
}

#[allow(
    dead_code,
    reason = "the repository client is not wired into the app yet"
)]
/// The same package with another version (`1.0.0` replaced).
pub fn version(v: &str, key: &SigningKey) -> Vec<u8> {
    package(
        &MANIFEST.replace("version = \"1.0.0\"", &format!("version = \"{v}\"")),
        Some(key),
    )
    .to_bytes()
    .unwrap()
}

/// A manifest of the plugin `demo` that asks for `rights` (without dock rights) and declares
/// the network targets `net` (`name`, `host`); its only file is plugin.wasm.
pub fn manifest(version: &str, rights: &[&str], net: &[(&str, &str)]) -> String {
    let mut m = format!(
        "id = \"demo\"\nname = \"Demo\"\nversion = \"{version}\"\napi = 7\nauthors = [\"Jane Doe\"]\nlicense = \"MIT\"\ndescription = \"A demo plugin.\"\ncomponent = \"plugin.wasm\"\n"
    );
    for r in rights {
        m += &format!("\n[[rights]]\nid = \"{r}\"\nwhy = \"Because.\"\n");
    }
    if !net.is_empty() {
        m += "\n[net]\n";
        for (name, host) in net {
            m += &format!("{name} = \"{host}\"\n");
        }
    }
    m
}

/// A package of [`manifest`], signed if `key` is given.
pub fn small(manifest: &str, key: Option<&SigningKey>) -> Vec<u8> {
    let files = BTreeMap::from([("plugin.wasm".to_owned(), component())]);
    archive::pack(manifest, files, key)
        .unwrap()
        .to_bytes()
        .unwrap()
}

/// Two fingerprints of keys that exist nowhere (for lists of keys in tests).
pub const KEY_A: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
pub const KEY_B: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
