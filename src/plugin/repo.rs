// SPDX-License-Identifier: GPL-3.0-or-later
//! Repositories of API 7 packages: static folders with a signed list, as in 2.x.
//!
//! ```text
//! <base>/repo.pub                  the repository's public key (`sign::public_file`)
//! <base>/index.json                the list ("format": 7)
//! <base>/index.json.sig            its signature (`sign::CONTEXT_INDEX`)
//! <base>/files/<id>-<version>.patina-plugin
//! ```
//!
//! What the user pins is the key's **fingerprint**, not the key; the key file is fetched and
//! only used when its fingerprint is the pinned one. A list signed with another key is
//! `KeyChanged`; an older list than the last accepted one is `Rollback`. Every package must
//! match its entry (size, SHA-256, signer, manifest) before anything is written. Only packages of
//! API 7 can be listed or installed: a list of 2.x packages (`"format": 1`) is refused as such.
//!
//! Plain Rust without I/O (the network and the files are the app's).

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use super::archive::{self, Package};
use super::manifest::{self, valid_plugin_id};
use super::net;
use super::sign;

/// The largest list that is read, and the most plugins it may name.
pub const MAX_INDEX: u64 = 1 << 20;
pub const MAX_ENTRIES: usize = 500;
/// The longest relative path of a package in a repository.
pub const MAX_FILE_PATH: usize = 200;

/// SHA-256 as 64 lower-case hex digits.
pub fn sha256_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest.as_ref() {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

/// A one-line text: not empty, no white space at either end, nothing hidden, at most `max`
/// characters (the rules of manifest texts).
pub(crate) fn one_line(text: &str, max: usize) -> bool {
    !text.is_empty()
        && text.trim() == text
        && text.chars().count() <= max
        && !text.chars().any(crate::cleantext::is_hidden)
}

/// A path below a repository: 1 to 3 segments of `[a-z0-9][a-z0-9._-]{0,99}`, no `..`, at most
/// [`MAX_FILE_PATH`] characters.
pub fn valid_rel_path(rel: &str) -> bool {
    let segments: Vec<&str> = rel.split('/').collect();
    rel.len() <= MAX_FILE_PATH
        && !rel.contains("..")
        && (1..=3).contains(&segments.len())
        && segments.iter().all(|segment| {
            let bytes = segment.as_bytes();
            !bytes.is_empty()
                && bytes.len() <= 100
                && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
                && bytes
                    .iter()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(b))
        })
}

/// The path of a package in a list: [`valid_rel_path`] ending with `.patina-plugin`.
pub fn valid_file_path(rel: &str) -> bool {
    valid_rel_path(rel) && rel.ends_with(".patina-plugin")
}

#[allow(
    dead_code,
    reason = "the repository client is not wired into the app yet"
)]
/// What a list can do for a plugin, given the installed version (if any).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    Install,
    Update {
        from: String,
    },
    /// The installed version is not a plain `X.Y.Z`: may be replaced.
    Replace {
        from: String,
    },
    Installed,
    /// The list has an older version than the installed one: never installed from it.
    Older {
        installed: String,
    },
}

/// The format of the list is the plugin API it lists.
pub const FORMAT: u32 = super::manifest::API;
pub const KEY_FILE: &str = "repo.pub";
pub const INDEX: &str = "index.json";
pub const INDEX_SIG: &str = "index.json.sig";
pub const MAX_REPO_NAME: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexEntry {
    pub id: String,
    /// Plain `X.Y.Z`.
    pub version: String,
    pub name: String,
    pub description: String,
    pub authors: Vec<String>,
    pub license: String,
    pub rights: Vec<String>,
    /// `name=host[:port]`, the targets of `net.fetch`.
    pub net: Vec<String>,
    /// Relative to the repository (`valid_file_path`).
    pub file: String,
    pub size: u64,
    /// SHA-256 of the whole file, 64 lower-case hex digits.
    pub sha256: String,
    /// The signer's fingerprint.
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    pub name: String,
    /// Unix seconds; never lower than the last accepted list of the repository.
    pub generated: u64,
    pub entries: Vec<IndexEntry>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    format: u32,
    name: String,
    generated: u64,
    plugins: Vec<IndexEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepoError {
    /// A repository address that is not `https://` and a DNS name and a plain path.
    BadUrl,
    /// A repository address with `http://`.
    HttpsOnly,
    TooLarge,
    NotUtf8,
    BadJson(String),
    /// A list of 2.x packages (or any other format than 7).
    OtherFormat(u64),
    /// A member that breaks a rule (its name).
    Invalid(String),
    Duplicate(String),
    /// The key file's fingerprint is not the pinned one.
    KeyChanged,
    BadSignature(String),
    Rollback {
        seen: u64,
        got: u64,
    },
    Unsigned,
    Archive(String),
    Size,
    Checksum,
    /// The package's signer is not the one the list names.
    PackageKey,
    /// The package says something else than the list (the member).
    Mismatch(&'static str),
}

impl fmt::Display for RepoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RepoError::BadUrl => write!(f, "the address is not valid (https://, a name, no query)"),
            RepoError::HttpsOnly => write!(f, "repositories are reached with https:// only"),
            RepoError::TooLarge => write!(f, "the list is too large"),
            RepoError::NotUtf8 => write!(f, "the list is not text"),
            RepoError::BadJson(e) => write!(f, "the list is not valid: {e}"),
            RepoError::OtherFormat(n) => write!(f, "the list has format {n}; Patina 3 reads format {FORMAT} (a repository of plugins for Patina 2 is not usable)"),
            RepoError::Invalid(what) => write!(f, "the list has an invalid {what}"),
            RepoError::Duplicate(id) => write!(f, "the list names the plugin {id} twice"),
            RepoError::KeyChanged => write!(f, "the repository key is not the pinned one; remove the repository and add it again if you trust the change"),
            RepoError::BadSignature(e) => write!(f, "the list's signature is wrong: {e}"),
            RepoError::Rollback { seen, got } => write!(f, "the list is older ({got}) than the last one seen ({seen})"),
            RepoError::Unsigned => write!(f, "the package is not signed; a repository lists signed packages only"),
            RepoError::Archive(e) => write!(f, "{e}"),
            RepoError::Size => write!(f, "the package has another size than the list says"),
            RepoError::Checksum => write!(f, "the package has another checksum than the list says"),
            RepoError::PackageKey => write!(f, "the package is signed with another key than the list says"),
            RepoError::Mismatch(m) => write!(f, "the package says another {m} than the list"),
        }
    }
}

impl std::error::Error for RepoError {}

fn check_entry(e: &IndexEntry) -> Result<(), RepoError> {
    let bad = |what: &str| Err(RepoError::Invalid(format!("{what} of {:?}", e.id)));
    if !valid_plugin_id(&e.id) {
        return Err(RepoError::Invalid("id".to_owned()));
    }
    if crate::updater::parse_version(&e.version).is_none() || e.version.len() > 20 {
        return bad("version");
    }
    if !one_line(&e.name, manifest::MAX_NAME)
        || !one_line(&e.description, manifest::MAX_DESCRIPTION)
        || !one_line(&e.license, manifest::MAX_LICENSE)
    {
        return bad("name, description or license");
    }
    if e.authors.is_empty()
        || e.authors.len() > manifest::MAX_AUTHORS
        || !e.authors.iter().all(|a| one_line(a, manifest::MAX_AUTHOR))
    {
        return bad("authors");
    }
    let unique = |list: &[String]| list.iter().collect::<BTreeSet<_>>().len() == list.len();
    if e.rights.len() > manifest::MAX_RIGHTS
        || !unique(&e.rights)
        || !e.rights.iter().all(|r| manifest::right_known(r))
    {
        return bad("rights");
    }
    let target_ok = |t: &String| {
        t.split_once('=').is_some_and(|(name, host)| {
            !name.is_empty()
                && name.len() <= manifest::MAX_TARGET_NAME
                && net::parse_host_entry(host).is_some_and(|h| h.id() == host)
        })
    };
    if e.net.len() > manifest::MAX_TARGETS || !unique(&e.net) || !e.net.iter().all(target_ok) {
        return bad("net");
    }
    if !valid_file_path(&e.file) {
        return bad("file");
    }
    if !(1..=archive::MAX_ARCHIVE).contains(&e.size) {
        return bad("size");
    }
    if !sign::fingerprint_ok(&e.sha256) || !sign::fingerprint_ok(&e.key) {
        return bad("sha256 or key");
    }
    Ok(())
}

/// Reads `index.json`; anything wrong refuses the whole list (the author tool writes it, so a
/// broken entry is a broken list).
pub fn parse_index(bytes: &[u8]) -> Result<Index, RepoError> {
    if bytes.len() as u64 > MAX_INDEX {
        return Err(RepoError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| RepoError::NotUtf8)?;
    // The format first: a list of another format has other members.
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| RepoError::BadJson(e.to_string()))?;
    match value.get("format").and_then(serde_json::Value::as_u64) {
        Some(n) if n == u64::from(FORMAT) => {}
        Some(n) => return Err(RepoError::OtherFormat(n)),
        None => return Err(RepoError::Invalid("format".to_owned())),
    }
    let raw: Raw = serde_json::from_value(value).map_err(|e| RepoError::BadJson(e.to_string()))?;
    if !one_line(&raw.name, MAX_REPO_NAME) {
        return Err(RepoError::Invalid("name".to_owned()));
    }
    if raw.plugins.len() > MAX_ENTRIES {
        return Err(RepoError::Invalid("plugins (too many)".to_owned()));
    }
    let mut ids = BTreeSet::new();
    for e in &raw.plugins {
        if !ids.insert(e.id.as_str()) {
            return Err(RepoError::Duplicate(e.id.clone()));
        }
        check_entry(e)?;
    }
    Ok(Index {
        name: raw.name,
        generated: raw.generated,
        entries: raw.plugins,
    })
}

/// Writes `index.json`: entries sorted by id, a fixed layout; the same entries give the same
/// bytes.
pub fn index_json(name: &str, generated: u64, entries: &[IndexEntry]) -> String {
    let mut plugins = entries.to_vec();
    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    let raw = Raw {
        format: FORMAT,
        name: name.to_owned(),
        generated,
        plugins,
    };
    let mut text = serde_json::to_string_pretty(&raw).unwrap_or_default();
    text.push('\n');
    text
}

/// Checks a downloaded list: the key file's fingerprint is the pinned one, the signature holds,
/// the list is readable and not older than the last accepted one.
pub fn verify_index(
    bytes: &[u8],
    sig_text: &str,
    key_text: &str,
    pinned: &str,
    last_generated: Option<u64>,
) -> Result<Index, RepoError> {
    if bytes.len() as u64 > MAX_INDEX
        || sig_text.len() > sign::MAX_SIGNATURE_FILE
        || key_text.len() > sign::MAX_PUBLIC_FILE
    {
        return Err(RepoError::TooLarge);
    }
    let key = sign::read_public(key_text).map_err(|e| RepoError::BadSignature(e.to_string()))?;
    if sign::fingerprint(&key) != pinned {
        return Err(RepoError::KeyChanged);
    }
    sign::verify(key_text, sig_text, sign::CONTEXT_INDEX, bytes)
        .map_err(|e| RepoError::BadSignature(e.to_string()))?;
    let index = parse_index(bytes)?;
    if let Some(seen) = last_generated {
        if index.generated < seen {
            return Err(RepoError::Rollback {
                seen,
                got: index.generated,
            });
        }
    }
    Ok(index)
}

/// The list entry of a package file at `file` (the author tool's `index`): signed, every rule
/// of a list entry.
pub fn entry_for(bytes: &[u8], file: &str) -> Result<IndexEntry, RepoError> {
    if !valid_file_path(file) {
        return Err(RepoError::Invalid("file".to_owned()));
    }
    if bytes.len() as u64 > archive::MAX_ARCHIVE {
        return Err(RepoError::TooLarge);
    }
    let package = archive::open(bytes).map_err(|e| RepoError::Archive(e.to_string()))?;
    let key = package.signer.clone().ok_or(RepoError::Unsigned)?;
    let m = &package.manifest;
    let entry = IndexEntry {
        id: m.id.clone(),
        version: m.version.clone(),
        name: m.name.clone(),
        description: m.description.clone(),
        authors: m.authors.clone(),
        license: m.license.clone(),
        rights: m.rights.iter().map(|r| r.id.clone()).collect(),
        net: m.net.iter().map(manifest::NetTarget::id).collect(),
        file: file.to_owned(),
        size: bytes.len() as u64,
        sha256: sha256_hex(bytes),
        key,
    };
    check_entry(&entry)?;
    Ok(entry)
}

fn sorted(list: &[String]) -> Vec<&String> {
    let mut v: Vec<&String> = list.iter().collect();
    v.sort();
    v
}

/// Checks a downloaded package against its entry and returns it opened: size, checksum,
/// signature, signer, manifest. The policy, the remembered keys and the installed version are
/// the caller's.
pub fn check_download(entry: &IndexEntry, bytes: &[u8]) -> Result<Package, RepoError> {
    if bytes.len() as u64 != entry.size {
        return Err(RepoError::Size);
    }
    if sha256_hex(bytes) != entry.sha256 {
        return Err(RepoError::Checksum);
    }
    let package = archive::open(bytes).map_err(|e| RepoError::Archive(e.to_string()))?;
    if package.signer.as_deref() != Some(entry.key.as_str()) {
        return Err(if package.signer.is_none() {
            RepoError::Unsigned
        } else {
            RepoError::PackageKey
        });
    }
    let m = &package.manifest;
    let rights: Vec<String> = m.rights.iter().map(|r| r.id.clone()).collect();
    let targets: Vec<String> = m.net.iter().map(manifest::NetTarget::id).collect();
    let mismatch = [
        ("id", m.id == entry.id),
        ("version", m.version == entry.version),
        ("name", m.name == entry.name),
        ("description", m.description == entry.description),
        ("authors", m.authors == entry.authors),
        ("license", m.license == entry.license),
        ("rights", sorted(&rights) == sorted(&entry.rights)),
        ("net targets", sorted(&targets) == sorted(&entry.net)),
    ]
    .into_iter()
    .find(|(_, same)| !same);
    match mismatch {
        Some((what, _)) => Err(RepoError::Mismatch(what)),
        None => Ok(package),
    }
}

#[allow(
    dead_code,
    reason = "the repository client is not wired into the app yet"
)]
/// What the list can do for a plugin, given the installed version (if any).
pub fn offer(entry: &IndexEntry, installed_version: Option<&str>) -> Offer {
    let Some(installed) = installed_version else {
        return Offer::Install;
    };
    let from = installed.to_owned();
    match (
        crate::updater::parse_version(installed),
        crate::updater::parse_version(&entry.version),
    ) {
        (Some(old), Some(new)) if new > old => Offer::Update { from },
        (Some(old), Some(new)) if new == old => Offer::Installed,
        (Some(_), Some(_)) => Offer::Older { installed: from },
        _ => Offer::Replace { from },
    }
}

#[cfg(test)]
mod tests;
