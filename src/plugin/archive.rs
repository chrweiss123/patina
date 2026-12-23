// SPDX-License-Identifier: GPL-3.0-or-later
//! The `.patina-plugin` file: a plain ustar archive (`tar --format=ustar`) with a fixed set of
//! members.
//!
//! Only a small, strict subset is read: regular files with one of the names below (no folders,
//! no paths, no links, no pax or GNU long-name headers), octal sizes, a valid header checksum, no
//! member twice. Patina writes the files itself under fixed names, so nothing in an archive can
//! choose where something lands.

use crate::i18n::{fill, tr};

/// The largest archive that is read at all.
pub const MAX_ARCHIVE: u64 = 8 << 20;
pub const MAX_WASM: usize = 4 << 20;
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

const BLOCK: usize = 512;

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
fn allowed(name: &[u8]) -> Option<(&'static str, usize)> {
    [
        (MANIFEST, MAX_MANIFEST),
        (WASM, MAX_WASM),
        (PUBLIC_KEY, MAX_SMALL),
        (MANIFEST_SIG, MAX_SMALL),
        (WASM_SIG, MAX_SMALL),
    ]
    .into_iter()
    .find(|(known, _)| known.as_bytes() == name)
}

/// The text of a NUL-padded field.
fn field(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..end]
}

/// An octal number field: digits, then only NUL or space. Base-256 and empty fields are refused.
fn octal(bytes: &[u8]) -> Option<u64> {
    let digits = bytes
        .iter()
        .position(|&b| b == 0 || b == b' ')
        .unwrap_or(bytes.len());
    if digits == 0 || bytes[digits..].iter().any(|&b| b != 0 && b != b' ') {
        return None;
    }
    let mut value: u64 = 0;
    for &b in &bytes[..digits] {
        if !(b'0'..=b'7').contains(&b) {
            return None;
        }
        value = value.checked_mul(8)?.checked_add(u64::from(b - b'0'))?;
    }
    Some(value)
}

/// The header checksum: the sum of all bytes with the checksum field read as spaces.
fn checksum(header: &[u8]) -> u64 {
    header
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            if (148..156).contains(&i) {
                32
            } else {
                u64::from(b)
            }
        })
        .sum()
}

/// Reads a plugin archive.
pub fn parse(bytes: &[u8]) -> Result<Archive, ArchiveError> {
    if bytes.len() as u64 > MAX_ARCHIVE {
        return Err(ArchiveError::TooLarge);
    }
    let mut members: Vec<(&'static str, &[u8])> = Vec::new();
    let mut pos = 0usize;
    loop {
        let Some(header) = pos.checked_add(BLOCK).and_then(|end| bytes.get(pos..end)) else {
            // The end of the data right after a member counts as the end of the archive.
            if pos == bytes.len() && !members.is_empty() {
                break;
            }
            return Err(if members.is_empty() {
                ArchiveError::NotTar
            } else {
                ArchiveError::BadHeader
            });
        };
        if header.iter().all(|&b| b == 0) {
            if members.is_empty() {
                return Err(ArchiveError::NotTar);
            }
            break;
        }
        let magic = &header[257..265];
        if magic != b"ustar\x0000" && magic != b"ustar  \0" {
            return Err(if members.is_empty() {
                ArchiveError::NotTar
            } else {
                ArchiveError::BadHeader
            });
        }
        if octal(&header[148..156]) != Some(checksum(header)) {
            return Err(ArchiveError::Checksum);
        }
        let raw_name = field(&header[0..100]);
        let shown = || crate::hosts::printable(&String::from_utf8_lossy(raw_name));
        let typeflag = header[156];
        if !(typeflag == b'0' || typeflag == 0) || header[345..500].iter().any(|&b| b != 0) {
            return Err(ArchiveError::Member(shown()));
        }
        let Some((name, limit)) = allowed(raw_name) else {
            return Err(ArchiveError::Member(shown()));
        };
        let size = octal(&header[124..136]).ok_or(ArchiveError::BadHeader)?;
        let size = usize::try_from(size).map_err(|_| ArchiveError::TooLarge)?;
        if size > limit {
            return Err(ArchiveError::TooLarge);
        }
        if members.iter().any(|(known, _)| *known == name) {
            return Err(ArchiveError::Duplicate(name.to_owned()));
        }
        let start = pos + BLOCK;
        let data = start
            .checked_add(size)
            .and_then(|end| bytes.get(start..end))
            .ok_or(ArchiveError::BadHeader)?;
        members.push((name, data));
        let padded = size.div_ceil(BLOCK) * BLOCK;
        pos = start.checked_add(padded).ok_or(ArchiveError::BadHeader)?;
        if pos > bytes.len() {
            return Err(ArchiveError::BadHeader);
        }
    }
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
#[cfg(any(test, fuzzing))]
pub fn write(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data) in members {
        let mut header = [0u8; BLOCK];
        let name = name.as_bytes();
        header[..name.len().min(100)].copy_from_slice(&name[..name.len().min(100)]);
        header[100..108].copy_from_slice(b"0000600\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[156] = b'0';
        header[257..265].copy_from_slice(b"ustar\x0000");
        let sum = checksum(&header);
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(BLOCK) * BLOCK, 0);
    }
    out.resize(out.len() + 2 * BLOCK, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn octal_fields_are_strict() {
        assert_eq!(octal(b"00000000017\0"), Some(15));
        assert_eq!(octal(b"17 \0"), Some(15));
        assert_eq!(octal(b"\0\0\0"), None);
        assert_eq!(octal(b" 17"), None);
        assert_eq!(octal(b"18\0"), None);
        assert_eq!(octal(b"1 7"), None);
        assert_eq!(octal(&[b'7'; 30]), None, "overflow");
    }
}
