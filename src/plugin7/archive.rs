// SPDX-License-Identifier: GPL-3.0-or-later
//! The package file `.patina-plugin`: a plain ustar archive read by the strict reader of
//! `crate::ustar` (regular files only, no folders, links, long names or name prefixes, every
//! name once), so nothing in an archive can choose where something lands.
//!
//! ```text
//! plugin.toml          the manifest
//! plugin.wasm          the component (or main.lua and the files of `modules`)
//! l10n/en.ftl ...      the texts, as listed in [l10n]
//! icon.png             optional, as named by `icon`
//! HASHES               "<sha256>  <name>" for every file above, sorted by name
//! plugin.pub           the signer's public key   } both or neither
//! plugin.sig           the signature of HASHES   }
//! ```
//!
//! Every member must be named by the manifest (or be one of the fixed four): a package with a
//! stray file is refused. The archive is not compressed, so no size can be a lie about what
//! follows: the declared size of a member is checked against its limit before anything is read,
//! and the whole file against [`MAX_ARCHIVE`]. Packing is deterministic (sorted members, fixed
//! owner and time); a signed package differs from the unsigned one in `plugin.sig` only, which
//! changes from one signing to the next (ML-DSA signs hedged).

use std::collections::BTreeMap;
use std::fmt;

use super::manifest::{self, Manifest, ManifestError, MAX_MANIFEST};
use super::sign::{self, SigningKey};
use crate::ustar::{self, TarError};

pub const MAX_ARCHIVE: u64 = 24 << 20;
/// The largest component; the same limit as the host's (`patina_plugin_host::limits`).
pub const MAX_COMPONENT: usize = 8 << 20;
pub const MAX_SCRIPT: usize = 256 << 10;
pub const MAX_FTL: usize = 256 << 10;
pub const MAX_ICON: usize = 64 << 10;
pub const MAX_HASHES: usize = 16 << 10;
/// plugin.toml, HASHES, the two signature files, and the files the manifest can name.
pub const MAX_MEMBERS: usize = 4 + 1 + 1 + manifest::MAX_MODULES + manifest::MAX_L10N;

pub const HASHES: &str = "HASHES";
pub const PUBLIC_KEY: &str = "plugin.pub";
pub const SIGNATURE: &str = "plugin.sig";
/// A component: the core module header with version 13 and layer 1.
pub const COMPONENT_MAGIC: &[u8; 8] = b"\0asm\x0d\0\x01\0";
pub const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArchiveError {
    /// The ustar layer: what is wrong with the file.
    Tar(String),
    Manifest(ManifestError),
    /// plugin.toml names a file the package does not hold.
    Missing(String),
    /// The package holds a file plugin.toml does not name.
    Unlisted(String),
    NoHashes,
    /// HASHES does not match the files (the first that differs).
    Hashes(String),
    /// Only one of plugin.pub and plugin.sig.
    PartialSignature,
    Signature(String),
    /// A file that is not what its name says (a core module, not a PNG, not text).
    Content(String, &'static str),
    /// Packing: a file is larger than its limit.
    TooLarge(String),
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArchiveError::Tar(e) => write!(f, "{e}"),
            ArchiveError::Manifest(e) => write!(f, "{e}"),
            ArchiveError::Missing(n) => write!(
                f,
                "plugin.toml names \"{n}\" but the package does not hold it"
            ),
            ArchiveError::Unlisted(n) => write!(
                f,
                "the package holds \"{n}\", which plugin.toml does not name; remove it or name it"
            ),
            ArchiveError::NoHashes => write!(f, "the package has no HASHES file"),
            ArchiveError::Hashes(n) => write!(
                f,
                "the hash of \"{n}\" does not match HASHES (the package was changed)"
            ),
            ArchiveError::PartialSignature => {
                write!(f, "the package has only one of plugin.pub and plugin.sig")
            }
            ArchiveError::Signature(e) => write!(f, "signature: {e}"),
            ArchiveError::Content(n, what) => write!(f, "\"{n}\" {what}"),
            ArchiveError::TooLarge(n) => write!(f, "\"{n}\" is larger than a package may hold"),
        }
    }
}

impl std::error::Error for ArchiveError {}

fn tar_error(e: TarError) -> ArchiveError {
    ArchiveError::Tar(match e {
        TarError::NotTar => "this is not a Patina plugin file".to_owned(),
        TarError::BadHeader | TarError::Checksum => "the plugin file is damaged".to_owned(),
        TarError::Member(n) => format!("the plugin file contains \"{n}\", which is not allowed (only the files plugin.toml names, in the folder l10n/ at most)"),
        TarError::Duplicate(n) => format!("the plugin file contains \"{n}\" twice"),
        TarError::TooLarge => "the plugin file, or a file in it, is too large".to_owned(),
        TarError::TooMany => format!("the plugin file holds more than {MAX_MEMBERS} files"),
    })
}

/// The size limit of a member by its name, `None` for a name a package never holds.
pub fn member_limit(name: &str) -> Option<usize> {
    match name {
        manifest_name if manifest_name == super::MANIFEST => Some(MAX_MANIFEST),
        HASHES => Some(MAX_HASHES),
        PUBLIC_KEY => Some(sign::MAX_PUBLIC_FILE),
        SIGNATURE => Some(sign::MAX_SIGNATURE_FILE),
        n if manifest::valid_l10n(n) => Some(MAX_FTL),
        n if manifest::valid_file(n, "wasm") => Some(MAX_COMPONENT),
        n if manifest::valid_file(n, "lua") => Some(MAX_SCRIPT),
        n if manifest::valid_file(n, "png") => Some(MAX_ICON),
        _ => None,
    }
}

/// A package, read and checked: structure, hashes, signature and manifest.
#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub manifest: Manifest,
    pub manifest_text: String,
    /// The files plugin.toml names, by name.
    pub files: BTreeMap<String, Vec<u8>>,
    /// The hash list as written.
    pub hashes: String,
    /// The text of plugin.pub and plugin.sig, if signed.
    pub signature: Option<(String, String)>,
    /// The signer's fingerprint (`sign::fingerprint`), if signed. Valid when `open` returned.
    pub signer: Option<String>,
}

impl Package {
    /// The archive members in the order they are written: by name.
    fn members(&self) -> Vec<(&str, &[u8])> {
        let mut m: BTreeMap<&str, &[u8]> = BTreeMap::new();
        m.insert(super::MANIFEST, self.manifest_text.as_bytes());
        m.insert(HASHES, self.hashes.as_bytes());
        for (n, d) in &self.files {
            m.insert(n, d);
        }
        if let Some((p, s)) = &self.signature {
            m.insert(PUBLIC_KEY, p.as_bytes());
            m.insert(SIGNATURE, s.as_bytes());
        }
        m.into_iter().collect()
    }

    /// The `.patina-plugin` file.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ArchiveError> {
        ustar::write(&self.members()).map_err(tar_error)
    }
}

/// The hash list of `members` (plugin.toml and the named files; not HASHES or the signature).
pub fn hash_list<'a>(members: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> String {
    let sorted: BTreeMap<&str, &[u8]> = members.into_iter().collect();
    sorted
        .into_iter()
        .map(|(n, d)| format!("{}  {n}\n", crate::plugin::repo::sha256_hex(d)))
        .collect()
}

/// Reads a package file.
pub fn open(bytes: &[u8]) -> Result<Package, ArchiveError> {
    let members = ustar::read(bytes, MAX_ARCHIVE, MAX_MEMBERS, member_limit).map_err(tar_error)?;
    assemble(&members)
}

/// Checks the members of a package (read from an archive or from the install folder).
pub fn assemble(members: &[(&str, &[u8])]) -> Result<Package, ArchiveError> {
    let get = |name: &str| members.iter().find(|(n, _)| *n == name).map(|(_, d)| *d);
    let text = |name: &str, data: &[u8]| {
        String::from_utf8(data.to_vec())
            .map_err(|_| ArchiveError::Content(name.to_owned(), "is not UTF-8 text"))
    };
    let manifest_bytes = get(super::MANIFEST).ok_or_else(|| {
        ArchiveError::Manifest(ManifestError {
            at: String::new(),
            message: "the package has no plugin.toml".to_owned(),
        })
    })?;
    let manifest_text = text(super::MANIFEST, manifest_bytes)?;
    let manifest = manifest::parse(&manifest_text).map_err(ArchiveError::Manifest)?;

    // The files: exactly those the manifest names.
    let wanted = manifest.files();
    let fixed = [super::MANIFEST, HASHES, PUBLIC_KEY, SIGNATURE];
    if let Some((n, _)) = members
        .iter()
        .find(|(n, _)| !fixed.contains(n) && !wanted.iter().any(|w| w == n))
    {
        return Err(ArchiveError::Unlisted((*n).to_owned()));
    }
    let mut files = BTreeMap::new();
    for name in &wanted {
        let data = get(name).ok_or_else(|| ArchiveError::Missing(name.clone()))?;
        files.insert(name.clone(), data.to_vec());
    }

    // The hash list is the one the files give.
    let hashes = text(HASHES, get(HASHES).ok_or(ArchiveError::NoHashes)?)?;
    let mut hashed: Vec<(&str, &[u8])> = vec![(super::MANIFEST, manifest_bytes)];
    hashed.extend(files.iter().map(|(n, d)| (n.as_str(), d.as_slice())));
    let expected = hash_list(hashed.iter().copied());
    if hashes != expected {
        // Name the first file whose line differs.
        let mut have = hashes.lines();
        let culprit = expected
            .lines()
            .find(|l| have.next() != Some(l))
            .and_then(|l| l.split_once("  ").map(|(_, n)| n.to_owned()))
            .unwrap_or_else(|| HASHES.to_owned());
        return Err(ArchiveError::Hashes(culprit));
    }

    // What the files are.
    if let manifest::Entry::Component(c) = &manifest.entry {
        if !files[c].starts_with(COMPONENT_MAGIC) {
            return Err(ArchiveError::Content(
                c.clone(),
                "is not a WebAssembly component (a core module must be turned into a component, see the plugin documentation)",
            ));
        }
    }
    if let Some(icon) = &manifest.icon {
        if !files[icon].starts_with(PNG_MAGIC) {
            return Err(ArchiveError::Content(icon.clone(), "is not a PNG image"));
        }
    }
    for n in manifest
        .l10n
        .iter()
        .chain(manifest.modules.iter())
        .chain(match &manifest.entry {
            manifest::Entry::Script(s) => Some(s),
            manifest::Entry::Component(_) => None,
        })
    {
        text(n, &files[n])?;
    }

    // The signature.
    let (signature, signer) = match (get(PUBLIC_KEY), get(SIGNATURE)) {
        (None, None) => (None, None),
        (Some(p), Some(s)) => {
            let (p, s) = (text(PUBLIC_KEY, p)?, text(SIGNATURE, s)?);
            let fp = sign::verify(&p, &s, sign::CONTEXT_PACKAGE, hashes.as_bytes())
                .map_err(|e| ArchiveError::Signature(e.to_string()))?;
            (Some((p, s)), Some(fp))
        }
        _ => return Err(ArchiveError::PartialSignature),
    };
    Ok(Package {
        manifest,
        manifest_text,
        files,
        hashes,
        signature,
        signer,
    })
}

/// Makes a package of plugin.toml's text and the files it names, signed if `key` is given. What
/// is made is read back with [`assemble`], so a package that does not open is never written.
pub fn pack(
    manifest_text: &str,
    files: BTreeMap<String, Vec<u8>>,
    key: Option<&SigningKey>,
) -> Result<Package, ArchiveError> {
    for (name, data) in &files {
        if member_limit(name).is_none_or(|max| data.len() > max) {
            return Err(ArchiveError::TooLarge(name.clone()));
        }
    }
    let mut hashed: Vec<(&str, &[u8])> = vec![(super::MANIFEST, manifest_text.as_bytes())];
    hashed.extend(files.iter().map(|(n, d)| (n.as_str(), d.as_slice())));
    let hashes = hash_list(hashed.iter().copied());
    let mut members = hashed;
    members.push((HASHES, hashes.as_bytes()));
    let signature = key
        .map(|key| {
            sign::sign(key, sign::CONTEXT_PACKAGE, hashes.as_bytes())
                .map(|s| (sign::public_file(&key.verifying_key()), s))
                .map_err(|e| ArchiveError::Signature(e.to_string()))
        })
        .transpose()?;
    if let Some((p, s)) = &signature {
        members.push((PUBLIC_KEY, p.as_bytes()));
        members.push((SIGNATURE, s.as_bytes()));
    }
    assemble(&members)
}

#[cfg(test)]
mod tests;
