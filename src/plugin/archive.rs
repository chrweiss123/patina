// SPDX-License-Identifier: GPL-3.0-or-later
//! The `.patina-plugin` file: a plain ustar archive (`tar --format=ustar`) with a fixed set of
//! members.
//!
//! Only a small, strict subset is read: regular files with one of the names below (no folders,
//! no paths, no links, no pax or GNU long-name headers), octal sizes, a valid header checksum, no
//! member twice. Patina writes the files itself under fixed names, so nothing in an archive can
//! choose where something lands.

use crate::i18n::{fill, tr};
use crate::ustar::{self, TarError};

/// The largest archive that is read at all (generous since API 3: real plugins with their
/// libraries; only against reading a runaway file into memory).
pub const MAX_ARCHIVE: u64 = 32 << 20;
pub const MAX_WASM: usize = 16 << 20;
pub const MAX_MANIFEST: usize = 64 << 10;
/// Keys and signatures.
pub const MAX_SMALL: usize = 4096;

pub const MANIFEST: &str = "manifest.toml";
pub const WASM: &str = "plugin.wasm";
pub const PUBLIC_KEY: &str = "minisign.pub";
pub const MANIFEST_SIG: &str = "manifest.toml.minisig";
pub const WASM_SIG: &str = "plugin.wasm.minisig";

/// The start of a WebAssembly core module, version 1 (a component has another version).
pub const WASM_MAGIC: &[u8; 8] = b"\0asm\x01\0\0\0";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Archive {
    pub manifest: String,
    pub wasm: Vec<u8>,
    pub signature: Option<SignatureFiles>,
}

/// The three files of a signed plugin: all of them or none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureFiles {
    pub public_key: String,
    pub manifest_sig: String,
    pub wasm_sig: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArchiveError {
    NotTar,
    BadHeader,
    Checksum,
    /// A member that is not allowed (name shown as printable text).
    Member(String),
    Duplicate(String),
    TooLarge,
    Missing(&'static str),
    PartialSignature,
    NotWasm,
    NotUtf8(&'static str),
}

impl ArchiveError {
    pub fn message(&self) -> String {
        match self {
            ArchiveError::NotTar => tr("This is not a Patina plugin file.").to_owned(),
            ArchiveError::BadHeader | ArchiveError::Checksum => {
                tr("The plugin file is damaged.").to_owned()
            }
            ArchiveError::Member(name) => fill(
                tr("The plugin file contains “{name}”, which is not allowed."),
                &[("name", name)],
            ),
            ArchiveError::Duplicate(name) => fill(
                tr("The plugin file contains “{name}” twice."),
                &[("name", name)],
            ),
            ArchiveError::TooLarge => tr("The plugin file is too large.").to_owned(),
            ArchiveError::Missing(name) => {
                fill(tr("The plugin file has no “{name}”."), &[("name", name)])
            }
            ArchiveError::PartialSignature => {
                tr("The plugin file is only partly signed.").to_owned()
            }
            ArchiveError::NotWasm => tr("plugin.wasm is not a WebAssembly module.").to_owned(),
            ArchiveError::NotUtf8(name) => fill(
                tr("“{name}” in the plugin file is not text."),
                &[("name", name)],
            ),
        }
    }
}

/// The allowed member names, with their size limits.
const MEMBERS: [(&str, usize); 5] = [
    (MANIFEST, MAX_MANIFEST),
    (WASM, MAX_WASM),
    (PUBLIC_KEY, MAX_SMALL),
    (MANIFEST_SIG, MAX_SMALL),
    (WASM_SIG, MAX_SMALL),
];

fn allowed(name: &str) -> Option<usize> {
    MEMBERS
        .into_iter()
        .find(|(known, _)| *known == name)
        .map(|(_, limit)| limit)
}

impl From<TarError> for ArchiveError {
    fn from(error: TarError) -> Self {
        match error {
            TarError::NotTar => ArchiveError::NotTar,
            TarError::BadHeader => ArchiveError::BadHeader,
            TarError::Checksum => ArchiveError::Checksum,
            TarError::Member(name) => ArchiveError::Member(name),
            TarError::Duplicate(name) => ArchiveError::Duplicate(name),
            TarError::TooLarge | TarError::TooMany => ArchiveError::TooLarge,
        }
    }
}

/// Reads a plugin archive.
pub fn parse(bytes: &[u8]) -> Result<Archive, ArchiveError> {
    let members = ustar::read(bytes, MAX_ARCHIVE, MEMBERS.len(), allowed)?;
    let get = |name: &str| {
        members
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, data)| *data)
    };
    let text = |name: &'static str, data: &[u8]| {
        String::from_utf8(data.to_vec()).map_err(|_| ArchiveError::NotUtf8(name))
    };
    let manifest = text(
        MANIFEST,
        get(MANIFEST).ok_or(ArchiveError::Missing(MANIFEST))?,
    )?;
    let wasm = get(WASM).ok_or(ArchiveError::Missing(WASM))?;
    if !wasm.starts_with(WASM_MAGIC) {
        return Err(ArchiveError::NotWasm);
    }
    let signature = match (get(PUBLIC_KEY), get(MANIFEST_SIG), get(WASM_SIG)) {
        (None, None, None) => None,
        (Some(key), Some(manifest_sig), Some(wasm_sig)) => Some(SignatureFiles {
            public_key: text(PUBLIC_KEY, key)?,
            manifest_sig: text(MANIFEST_SIG, manifest_sig)?,
            wasm_sig: text(WASM_SIG, wasm_sig)?,
        }),
        _ => return Err(ArchiveError::PartialSignature),
    };
    Ok(Archive {
        manifest,
        wasm: wasm.to_vec(),
        signature,
    })
}

/// Writes a ustar archive like `tar --format=ustar` (tests, fuzz seeds and the test fixtures).
/// The member names used with it are the fixed ones above, which always fit.
#[cfg(any(test, fuzzing))]
pub fn write(members: &[(&str, &[u8])]) -> Vec<u8> {
    ustar::write(members).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ustar::{checksum, BLOCK};

    const MANIFEST_TEXT: &[u8] = b"api = 1\n";

    fn plain() -> Vec<u8> {
        write(&[(MANIFEST, MANIFEST_TEXT), (WASM, WASM_MAGIC)])
    }

    /// Changes header bytes of the first member and fixes its checksum again.
    fn patch(mut archive: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
        archive[at..at + bytes.len()].copy_from_slice(bytes);
        let sum = checksum(&archive[..BLOCK]);
        archive[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        archive
    }

    #[test]
    fn a_written_archive_reads_back() {
        let archive = parse(&plain()).unwrap();
        assert_eq!(archive.manifest, "api = 1\n");
        assert_eq!(archive.wasm, WASM_MAGIC);
        assert_eq!(archive.signature, None);
        let signed = write(&[
            (WASM, WASM_MAGIC),
            (PUBLIC_KEY, b"k"),
            (MANIFEST, MANIFEST_TEXT),
            (MANIFEST_SIG, b"m"),
            (WASM_SIG, b"w"),
        ]);
        let archive = parse(&signed).unwrap();
        let signature = archive.signature.unwrap();
        assert_eq!(
            (
                signature.public_key.as_str(),
                signature.manifest_sig.as_str(),
                signature.wasm_sig.as_str()
            ),
            ("k", "m", "w")
        );
        // Without the closing zero blocks it still reads (some writers stop after the last member).
        let mut short = plain();
        short.truncate(short.len() - 2 * BLOCK);
        assert!(parse(&short).is_ok());
    }

    #[test]
    fn gnu_tar_magic_is_accepted() {
        let archive = patch(plain(), 257, b"ustar  \0");
        assert!(parse(&archive).is_ok());
    }

    #[test]
    fn every_refusal() {
        assert_eq!(parse(b""), Err(ArchiveError::NotTar));
        assert_eq!(parse(&[0u8; 1024]), Err(ArchiveError::NotTar));
        assert_eq!(parse(b"PK\x03\x04 a zip file"), Err(ArchiveError::NotTar));
        let mut bad_sum = plain();
        bad_sum[0] = b'x';
        assert_eq!(parse(&bad_sum), Err(ArchiveError::Checksum));
        for (name, typeflag) in [
            ("../manifest.toml", b'0'),
            ("dir/plugin.wasm", b'0'),
            ("plugins", b'5'),
            ("manifest.toml", b'2'),
            ("manifest.toml", b'1'),
            ("PaxHeader", b'x'),
            ("././@LongLink", b'L'),
            ("README", b'0'),
        ] {
            let archive = write(&[(name, b"x"), (WASM, WASM_MAGIC)]);
            let archive = patch(archive, 156, &[typeflag]);
            assert!(
                matches!(parse(&archive), Err(ArchiveError::Member(_))),
                "{name} {typeflag}"
            );
        }
        let prefixed = patch(plain(), 345, b"dir");
        assert!(matches!(parse(&prefixed), Err(ArchiveError::Member(_))));
        let twice = write(&[
            (MANIFEST, MANIFEST_TEXT),
            (WASM, WASM_MAGIC),
            (MANIFEST, MANIFEST_TEXT),
        ]);
        assert_eq!(parse(&twice), Err(ArchiveError::Duplicate(MANIFEST.into())));
        let big = vec![b'#'; MAX_MANIFEST + 1];
        assert_eq!(
            parse(&write(&[(MANIFEST, &big), (WASM, WASM_MAGIC)])),
            Err(ArchiveError::TooLarge)
        );
        let base256 = patch(plain(), 124, &[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8]);
        assert_eq!(parse(&base256), Err(ArchiveError::BadHeader));
        let huge = patch(plain(), 124, b"77777777777\0");
        assert_eq!(parse(&huge), Err(ArchiveError::TooLarge));
        let mut cut = plain();
        cut.truncate(BLOCK + 3);
        assert_eq!(parse(&cut), Err(ArchiveError::BadHeader));
        assert_eq!(
            parse(&write(&[(WASM, WASM_MAGIC)])),
            Err(ArchiveError::Missing(MANIFEST))
        );
        assert_eq!(
            parse(&write(&[(MANIFEST, MANIFEST_TEXT)])),
            Err(ArchiveError::Missing(WASM))
        );
        assert_eq!(
            parse(&write(&[
                (MANIFEST, MANIFEST_TEXT),
                (WASM, b"\0asm\x0d\0\x01\0")
            ])),
            Err(ArchiveError::NotWasm),
            "a component is not a core module"
        );
        assert_eq!(
            parse(&write(&[(MANIFEST, b"\xff"), (WASM, WASM_MAGIC)])),
            Err(ArchiveError::NotUtf8(MANIFEST))
        );
        assert_eq!(
            parse(&write(&[
                (MANIFEST, MANIFEST_TEXT),
                (WASM, WASM_MAGIC),
                (PUBLIC_KEY, b"k")
            ])),
            Err(ArchiveError::PartialSignature)
        );
        let oversized = vec![0u8; MAX_ARCHIVE as usize + 1];
        assert_eq!(parse(&oversized), Err(ArchiveError::TooLarge));
        assert!(ArchiveError::Member("x".into()).message().contains('x'));
    }
}
