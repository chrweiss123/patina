// SPDX-License-Identifier: GPL-3.0-or-later
//! The vault file, version 1 (see docs/formats.md, "Secrets vault").
//!
//! ```text
//! "PATINA-SECRETS-VAULT 1\n"        magic line, 23 bytes
//! u8   1                             KDF: Argon2id version 0x13
//! u32  memory (KiB), u32 passes, u32 lanes
//! [32] Argon2 salt
//! u8   1                             AEAD: XChaCha20-Poly1305
//! [24] nonce                         fresh from the OS for every write
//! u8   0 | 1                         second factor: none | FIDO2 hmac-secret
//!      if 1: u16 length, credential id (1..=1024 bytes),
//!            [32] hmac-secret salt, [65] credential public key (P-256, uncompressed)
//! u32  length of the ciphertext (with its 16-byte tag)
//! ...  ciphertext
//! ```
//!
//! Numbers are big-endian. Everything before the ciphertext is the associated data of the
//! encryption, so no header field can be changed or swapped without the decryption failing;
//! nothing may follow the ciphertext. A header that cannot be read, parameters outside the
//! limits and a failed decryption are one and the same error to the caller ([`OpenError::Unlock`]),
//! whatever was changed; only the magic line (another file, another version) and the size
//! limit are told apart.
//!
//! The plaintext lists the entries sorted by name, then zero bytes up to the next multiple of
//! 1 KiB, so the file size shows the size of the vault only roughly:
//!
//! ```text
//! u32 count, then per entry:
//!   u8 length, name | u32 length, value | u8 0|1 (+ u16 length, user name)
//!   u32 length, note | u8 approval (0 free, 1 confirm, 2 confirm-touch, 3 blocked)
//!   i64 created, i64 changed (Unix seconds) | u16 count, per reference: u16 length, text
//! ```

use std::collections::BTreeMap;

use chacha20poly1305::aead::{AeadInPlace, KeyInit};
use chacha20poly1305::{Tag, XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use super::fido::{Credential, CREDENTIAL_ID_MAX, PUBLIC_KEY_LEN};
use super::kdf::{KdfParams, Policy, KEY_LEN, SALT_LEN};
use super::memory::{LockedBytes, SecretValue};
use super::model::{
    Approval, Entry, MAX_ENTRIES, MAX_NOTE, MAX_REFERENCE, MAX_USED_IN, MAX_USER, MAX_VALUE,
};
use super::name::SecretName;

/// The magic line of version 1.
pub const MAGIC: &[u8] = b"PATINA-SECRETS-VAULT 1\n";
/// Largest vault file.
pub const MAX_FILE: usize = 16 * 1024 * 1024;
/// Largest plaintext (the entries' limits keep a full vault below it).
pub const MAX_PLAINTEXT: usize = MAX_FILE - 4096;
pub const NONCE_LEN: usize = 24;
pub const TAG_LEN: usize = 16;
pub const FIDO_SALT_LEN: usize = 32;
/// The plaintext is padded to a multiple of this.
const PAD: usize = 1024;
const KDF_ARGON2ID: u8 = 1;
const AEAD_XCHACHA20POLY1305: u8 = 1;
const FACTOR_NONE: u8 = 0;
const FACTOR_FIDO2: u8 = 1;

/// The security key part of the header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FidoHeader {
    pub credential: Credential,
    /// The salt sent with every `hmac-secret` request.
    pub salt: [u8; FIDO_SALT_LEN],
}

/// The header without the nonce and the length (which every write sets anew).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub kdf: KdfParams,
    pub salt: [u8; SALT_LEN],
    pub fido: Option<FidoHeader>,
}

/// Why a file did not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// No vault file of a version this Patina reads (the magic line).
    Format,
    /// Larger than [`MAX_FILE`].
    TooLarge,
    /// The header asks the key derivation for more memory, passes or lanes than Patina ever
    /// writes ([`super::kdf::CEILING`]): a damaged or hostile file, refused before any work.
    Params,
    /// Wrong password, wrong security key, or the file was changed: never told apart.
    Unlock,
}

/// A parsed file: the header, the nonce and where the parts are.
#[derive(Debug)]
pub struct Parsed<'a> {
    pub header: Header,
    nonce: [u8; NONCE_LEN],
    /// Everything before the ciphertext (the associated data).
    aad: &'a [u8],
    ciphertext: &'a [u8],
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let part = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(part)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.array()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.array()?))
    }

    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_be_bytes(self.array()?))
    }

    fn rest(&self) -> &'a [u8] {
        &self.bytes[self.at.min(self.bytes.len())..]
    }
}

/// Reads the header of `file`; checks the parameters against `policy`.
pub fn parse<'a>(file: &'a [u8], policy: &Policy) -> Result<Parsed<'a>, OpenError> {
    if file.len() > MAX_FILE {
        return Err(OpenError::TooLarge);
    }
    if !file.starts_with(MAGIC) {
        // A cut-off magic line is a damaged vault (as any other cut), not another file.
        let cut_off = file.len() < MAGIC.len() && MAGIC.starts_with(file);
        return Err(if cut_off {
            OpenError::Unlock
        } else {
            OpenError::Format
        });
    }
    parse_after_magic(file, policy).ok_or_else(|| {
        if asks_too_much(file) {
            OpenError::Params
        } else {
            OpenError::Unlock
        }
    })
}

/// Whether the key derivation parameters in the header of `file` (after the magic line) are
/// above the ceiling. Looked at only for a file that does not parse, to tell it from a wrong
/// password.
fn asks_too_much(file: &[u8]) -> bool {
    let mut r = Reader {
        bytes: file,
        at: MAGIC.len(),
    };
    let params = (|| {
        (r.u8()? == KDF_ARGON2ID).then_some(())?;
        Some(KdfParams {
            m_kib: r.u32()?,
            t: r.u32()?,
            p: r.u32()?,
        })
    })();
    params.is_some_and(|params| !super::kdf::within_ceiling(params))
}

fn parse_after_magic<'a>(file: &'a [u8], policy: &Policy) -> Option<Parsed<'a>> {
    let mut r = Reader {
        bytes: file,
        at: MAGIC.len(),
    };
    if r.u8()? != KDF_ARGON2ID {
        return None;
    }
    let kdf = KdfParams {
        m_kib: r.u32()?,
        t: r.u32()?,
        p: r.u32()?,
    };
    if !policy.acceptable(kdf) {
        return None;
    }
    let salt = r.array()?;
    if r.u8()? != AEAD_XCHACHA20POLY1305 {
        return None;
    }
    let nonce = r.array()?;
    let fido = match r.u8()? {
        FACTOR_NONE => None,
        FACTOR_FIDO2 => {
            let len = usize::from(r.u16()?);
            if !(1..=CREDENTIAL_ID_MAX).contains(&len) {
                return None;
            }
            let id = r.take(len)?.to_vec();
            let salt = r.array()?;
            let public: [u8; PUBLIC_KEY_LEN] = r.array()?;
            if public[0] != 0x04 {
                return None;
            }
            Some(FidoHeader {
                credential: Credential { id, public },
                salt,
            })
        }
        _ => return None,
    };
    let len = usize::try_from(r.u32()?).ok()?;
    let aad_end = r.at;
    let ciphertext = r.rest();
    // Exactly the ciphertext follows: nothing missing, nothing appended.
    if len != ciphertext.len() || len < TAG_LEN + PAD {
        return None;
    }
    Some(Parsed {
        header: Header { kdf, salt, fido },
        nonce,
        aad: &file[..aad_end],
        ciphertext,
    })
}

fn encode_header(header: &Header, nonce: &[u8; NONCE_LEN], ciphertext_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(MAGIC);
    out.push(KDF_ARGON2ID);
    out.extend_from_slice(&header.kdf.m_kib.to_be_bytes());
    out.extend_from_slice(&header.kdf.t.to_be_bytes());
    out.extend_from_slice(&header.kdf.p.to_be_bytes());
    out.extend_from_slice(&header.salt);
    out.push(AEAD_XCHACHA20POLY1305);
    out.extend_from_slice(nonce);
    match &header.fido {
        None => out.push(FACTOR_NONE),
        Some(fido) => {
            out.push(FACTOR_FIDO2);
            // The id's length is checked when the credential is made (at most 1024).
            let len = u16::try_from(fido.credential.id.len()).unwrap_or(u16::MAX);
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(&fido.credential.id);
            out.extend_from_slice(&fido.salt);
            out.extend_from_slice(&fido.credential.public);
        }
    }
    let len = u32::try_from(ciphertext_len).unwrap_or(u32::MAX);
    out.extend_from_slice(&len.to_be_bytes());
    out
}

fn cipher(key: &LockedBytes) -> Option<XChaCha20Poly1305> {
    if key.len() != KEY_LEN {
        return None;
    }
    XChaCha20Poly1305::new_from_slice(key.as_slice()).ok()
}

/// Encrypts `plaintext` (it becomes the ciphertext in place) under `key` with `nonce`; the
/// whole file.
pub fn seal(
    key: &LockedBytes,
    header: &Header,
    nonce: [u8; NONCE_LEN],
    mut plaintext: LockedBytes,
) -> Option<Vec<u8>> {
    let mut file = encode_header(header, &nonce, plaintext.len() + TAG_LEN);
    let tag = cipher(key)?
        .encrypt_in_place_detached(XNonce::from_slice(&nonce), &file, plaintext.as_mut_slice())
        .ok()?;
    file.extend_from_slice(plaintext.as_slice());
    file.extend_from_slice(&tag);
    Some(file)
}

/// Decrypts a parsed file with `key`; the plaintext in locked memory.
pub fn open(key: &LockedBytes, parsed: &Parsed<'_>) -> Result<LockedBytes, OpenError> {
    let (body, tag) = parsed
        .ciphertext
        .split_at(parsed.ciphertext.len() - TAG_LEN);
    let mut plaintext = LockedBytes::from_slice(body);
    let cipher = cipher(key).ok_or(OpenError::Unlock)?;
    cipher
        .decrypt_in_place_detached(
            XNonce::from_slice(&parsed.nonce),
            parsed.aad,
            plaintext.as_mut_slice(),
            Tag::from_slice(tag),
        )
        .map_err(|_| OpenError::Unlock)?;
    Ok(plaintext)
}

/// The nonce of a parsed file (tests: every write has a fresh one).
#[cfg(test)]
pub fn nonce_of(parsed: &Parsed<'_>) -> [u8; NONCE_LEN] {
    parsed.nonce
}

struct Writer<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl Writer<'_> {
    fn put(&mut self, bytes: &[u8]) {
        // The size was computed by `encoded_len`; a mismatch would be a bug, never input.
        let end = self.at + bytes.len();
        self.out[self.at..end].copy_from_slice(bytes);
        self.at = end;
    }
}

fn entry_len(name: &SecretName, entry: &Entry) -> usize {
    1 + name.as_str().len()
        + 4
        + entry.value.len()
        + 1
        + entry.user.as_ref().map_or(0, |user| 2 + user.len())
        + 4
        + entry.note.len()
        + 1
        + 16
        + 2
        + entry.used_in.iter().map(|r| 2 + r.len()).sum::<usize>()
}

/// The size of the plaintext of these entries before padding.
pub fn content_len(entries: &BTreeMap<SecretName, Entry>) -> usize {
    4 + entries
        .iter()
        .map(|(name, entry)| entry_len(name, entry))
        .sum::<usize>()
}

/// The padded plaintext of `entries`, in locked memory. `None` if it is too large.
pub fn encode_entries(entries: &BTreeMap<SecretName, Entry>) -> Option<LockedBytes> {
    let content = content_len(entries);
    let padded = content.div_ceil(PAD).max(1) * PAD;
    if padded > MAX_PLAINTEXT || entries.len() > MAX_ENTRIES {
        return None;
    }
    let mut buf = LockedBytes::zeroed(padded);
    let mut w = Writer {
        out: buf.as_mut_slice(),
        at: 0,
    };
    w.put(&(entries.len() as u32).to_be_bytes());
    for (name, entry) in entries {
        w.put(&[name.as_str().len() as u8]);
        w.put(name.as_str().as_bytes());
        w.put(&(entry.value.len() as u32).to_be_bytes());
        w.put(entry.value.as_bytes());
        match &entry.user {
            None => w.put(&[0]),
            Some(user) => {
                w.put(&[1]);
                w.put(&(user.len() as u16).to_be_bytes());
                w.put(user.as_bytes());
            }
        }
        w.put(&(entry.note.len() as u32).to_be_bytes());
        w.put(entry.note.as_bytes());
        w.put(&[entry.approval.code()]);
        w.put(&entry.created.to_be_bytes());
        w.put(&entry.changed.to_be_bytes());
        w.put(&(entry.used_in.len() as u16).to_be_bytes());
        for reference in &entry.used_in {
            w.put(&(reference.len() as u16).to_be_bytes());
            w.put(reference.as_bytes());
        }
    }
    debug_assert_eq!(w.at, content);
    Some(buf)
}

fn text(bytes: &[u8], max: usize, line: bool) -> Option<Zeroizing<String>> {
    if bytes.len() > max {
        return None;
    }
    let text = Zeroizing::new(std::str::from_utf8(bytes).ok()?.to_owned());
    let bad = |c: char| c.is_control() && (line || (c != '\n' && c != '\t'));
    (!text.chars().any(bad)).then_some(text)
}

/// The entries of a decrypted plaintext; `None` if it is not well-formed (every limit and
/// rule of `put` is checked again, names are sorted and unique, the padding is zero).
pub fn decode_entries(plaintext: &LockedBytes) -> Option<BTreeMap<SecretName, Entry>> {
    let mut r = Reader {
        bytes: plaintext.as_slice(),
        at: 0,
    };
    let count = usize::try_from(r.u32()?).ok()?;
    if count > MAX_ENTRIES {
        return None;
    }
    let mut entries = BTreeMap::new();
    let mut folded = std::collections::HashSet::new();
    let mut last: Option<SecretName> = None;
    for _ in 0..count {
        let len = usize::from(r.u8()?);
        let name = SecretName::new(std::str::from_utf8(r.take(len)?).ok()?).ok()?;
        if last.as_ref().is_some_and(|last| *last >= name) {
            return None;
        }
        let len = usize::try_from(r.u32()?).ok()?;
        if len == 0 || len > MAX_VALUE {
            return None;
        }
        let value = SecretValue::from_locked(LockedBytes::from_slice(r.take(len)?));
        let user = match r.u8()? {
            0 => None,
            1 => {
                // Patina writes no empty user name ("0" instead): one encoding per vault.
                let len = usize::from(r.u16()?);
                if len == 0 {
                    return None;
                }
                Some(text(r.take(len)?, MAX_USER, true)?)
            }
            _ => return None,
        };
        let len = usize::try_from(r.u32()?).ok()?;
        if len > MAX_NOTE {
            return None;
        }
        let note = text(r.take(len)?, MAX_NOTE, false)?;
        let approval = Approval::from_code(r.u8()?)?;
        let created = r.i64()?;
        let changed = r.i64()?;
        let refs = usize::from(r.u16()?);
        if refs > MAX_USED_IN {
            return None;
        }
        let mut used_in = Vec::with_capacity(refs);
        for _ in 0..refs {
            let len = usize::from(r.u16()?);
            let reference = text(r.take(len)?, MAX_REFERENCE, true)?;
            if reference.trim().is_empty() {
                return None;
            }
            used_in.push(reference.as_str().to_owned());
        }
        if !folded.insert(name.as_str().to_ascii_lowercase()) {
            return None;
        }
        last = Some(name.clone());
        entries.insert(
            name,
            Entry {
                value,
                user,
                note,
                approval,
                created,
                changed,
                used_in,
            },
        );
    }
    let rest = r.rest();
    let padded_ok = plaintext.len().is_multiple_of(PAD) && rest.len() < PAD;
    (padded_ok && rest.iter().all(|b| *b == 0)).then_some(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::secrets::vault::kdf::tests::TEST_POLICY;

    fn key(byte: u8) -> LockedBytes {
        LockedBytes::from_slice(&[byte; KEY_LEN])
    }

    fn header(fido: bool) -> Header {
        Header {
            kdf: TEST_POLICY.target,
            salt: [5; SALT_LEN],
            fido: fido.then(|| FidoHeader {
                credential: Credential {
                    id: vec![0xc1; 64],
                    public: {
                        let mut p = [0x11; PUBLIC_KEY_LEN];
                        p[0] = 4;
                        p
                    },
                },
                salt: [6; FIDO_SALT_LEN],
            }),
        }
    }

    fn sample() -> BTreeMap<SecretName, Entry> {
        let mut entries = BTreeMap::new();
        for (name, value, user) in [
            ("db-prod", &b"pw-1"[..], Some("admin")),
            ("api.token", &b"\x00\xff binary"[..], None),
        ] {
            entries.insert(
                SecretName::new(name).unwrap(),
                Entry {
                    value: SecretValue::new(value),
                    user: user.map(|u| Zeroizing::new(u.to_owned())),
                    note: Zeroizing::new("first line\nsecond".to_owned()),
                    approval: Approval::Confirm,
                    created: 1_700_000_000,
                    changed: 1_700_000_100,
                    used_in: vec!["db.example.com".into(), "runbook: restart".into()],
                },
            );
        }
        entries
    }

    fn same(a: &BTreeMap<SecretName, Entry>, b: &BTreeMap<SecretName, Entry>) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|((na, ea), (nb, eb))| {
                na == nb
                    && ea.value.ct_eq(&eb.value)
                    && ea.user() == eb.user()
                    && ea.note() == eb.note()
                    && ea.approval == eb.approval
                    && ea.created == eb.created
                    && ea.changed == eb.changed
                    && ea.used_in == eb.used_in
            })
    }

    #[test]
    fn entries_round_trip_and_are_padded() {
        let entries = sample();
        let plain = encode_entries(&entries).unwrap();
        assert_eq!(plain.len() % PAD, 0);
        assert!(same(&decode_entries(&plain).unwrap(), &entries));
        let empty = encode_entries(&BTreeMap::new()).unwrap();
        assert_eq!(empty.len(), PAD);
        assert!(decode_entries(&empty).unwrap().is_empty());
    }

    #[test]
    fn malformed_plaintexts_are_refused_without_panicking() {
        let plain = encode_entries(&sample()).unwrap();
        let content = content_len(&sample());
        // Every truncation, and every single byte changed in the content.
        for cut in [0, 1, 3, 4, 10, content - 1] {
            let mut short = LockedBytes::zeroed(cut);
            short
                .as_mut_slice()
                .copy_from_slice(&plain.as_slice()[..cut]);
            assert!(decode_entries(&short).is_none(), "cut {cut}");
        }
        for at in 0..content {
            for flip in [0x01, 0x80, 0xff] {
                let mut bad = plain.clone();
                bad.as_mut_slice()[at] ^= flip;
                // Some changes keep the format (a value byte); none may panic.
                let _ = decode_entries(&bad);
            }
        }
        // Padding that is not zero.
        let mut bad = plain.clone();
        let last = bad.len() - 1;
        bad.as_mut_slice()[last] = 1;
        assert!(decode_entries(&bad).is_none());
        // Names out of order or differing only in case.
        let mut twice = BTreeMap::new();
        for name in ["Token", "token"] {
            let mut e = sample().into_values().next().unwrap();
            e.used_in.clear();
            twice.insert(SecretName::new(name).unwrap(), e);
        }
        assert!(decode_entries(&encode_entries(&twice).unwrap()).is_none());
        // A count far beyond the content.
        let mut huge = plain.clone();
        huge.as_mut_slice()[..4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(decode_entries(&huge).is_none());
        // An empty user name written as present: never written by Patina, refused (one
        // encoding per vault, so what decodes encodes back the same).
        let mut empty_user = LockedBytes::zeroed(PAD);
        let mut w = Writer {
            out: empty_user.as_mut_slice(),
            at: 0,
        };
        w.put(&1u32.to_be_bytes());
        w.put(&[1, b'a']);
        w.put(&1u32.to_be_bytes());
        w.put(b"v");
        w.put(&[1, 0, 0]);
        w.put(&0u32.to_be_bytes());
        w.put(&[0]);
        w.put(&[0; 16]);
        w.put(&[0, 0]);
        assert!(decode_entries(&empty_user).is_none());
        // The same with no user: fine, and it encodes back to the same bytes.
        let mut no_user = LockedBytes::zeroed(PAD);
        let mut w = Writer {
            out: no_user.as_mut_slice(),
            at: 0,
        };
        w.put(&1u32.to_be_bytes());
        w.put(&[1, b'a']);
        w.put(&1u32.to_be_bytes());
        w.put(b"v");
        w.put(&[0]);
        w.put(&0u32.to_be_bytes());
        w.put(&[0]);
        w.put(&[0; 16]);
        w.put(&[0, 0]);
        let entries = decode_entries(&no_user).unwrap();
        assert_eq!(
            encode_entries(&entries).unwrap().as_slice(),
            no_user.as_slice()
        );
    }

    #[test]
    fn sealed_files_open_with_the_key_only() {
        for fido in [false, true] {
            let h = header(fido);
            let plain = encode_entries(&sample()).unwrap();
            let file = seal(&key(1), &h, [9; NONCE_LEN], plain).unwrap();
            let parsed = parse(&file, &TEST_POLICY).unwrap();
            assert_eq!(parsed.header, h);
            let opened = open(&key(1), &parsed).unwrap();
            assert!(same(&decode_entries(&opened).unwrap(), &sample()));
            assert_eq!(open(&key(2), &parsed).err(), Some(OpenError::Unlock));
        }
    }

    #[test]
    fn every_header_byte_changed_is_the_same_error_as_a_wrong_key() {
        for fido in [false, true] {
            let h = header(fido);
            let file = seal(
                &key(1),
                &h,
                [9; NONCE_LEN],
                encode_entries(&sample()).unwrap(),
            )
            .unwrap();
            let header_len = file.len() - (encode_entries(&sample()).unwrap().len() + TAG_LEN);
            for at in 0..file.len() {
                for flip in [0x01u8, 0x80] {
                    let mut bad = file.clone();
                    bad[at] ^= flip;
                    let result = parse(&bad, &TEST_POLICY).and_then(|p| open(&key(1), &p));
                    let err = result.err().unwrap_or_else(|| panic!("byte {at} opened"));
                    if at < MAGIC.len() {
                        assert!(matches!(err, OpenError::Format | OpenError::Unlock), "{at}");
                    } else if (MAGIC.len() + 1..MAGIC.len() + 13).contains(&at) {
                        // A bit in the key derivation's numbers may lift them over the ceiling.
                        assert!(matches!(err, OpenError::Unlock | OpenError::Params), "{at}");
                    } else {
                        assert_eq!(err, OpenError::Unlock, "byte {at} of {header_len}");
                    }
                }
            }
        }
    }

    #[test]
    fn truncated_extended_and_oversized_files_are_refused() {
        let file = seal(
            &key(1),
            &header(true),
            [9; NONCE_LEN],
            encode_entries(&sample()).unwrap(),
        )
        .unwrap();
        for cut in 0..file.len() {
            let result = parse(&file[..cut], &TEST_POLICY).and_then(|p| open(&key(1), &p));
            assert!(result.is_err(), "cut {cut}");
            if cut >= MAGIC.len() {
                assert_eq!(result.err(), Some(OpenError::Unlock), "cut {cut}");
            }
        }
        let mut longer = file.clone();
        longer.push(0);
        assert_eq!(parse(&longer, &TEST_POLICY).err(), Some(OpenError::Unlock));
        let huge = vec![0u8; MAX_FILE + 1];
        assert_eq!(parse(&huge, &TEST_POLICY).err(), Some(OpenError::TooLarge));
        assert_eq!(
            parse(b"PATINA-SECRETS-VAULT 2\n...", &TEST_POLICY).err(),
            Some(OpenError::Format)
        );
        assert_eq!(
            parse(b"[general]\n", &TEST_POLICY).err(),
            Some(OpenError::Format)
        );
    }

    #[test]
    fn headers_outside_the_policy_are_refused_before_any_key_work() {
        let mut weak = header(false);
        weak.kdf.m_kib = TEST_POLICY.floor.m_kib - 1;
        let file = seal(
            &key(1),
            &weak,
            [9; NONCE_LEN],
            encode_entries(&sample()).unwrap(),
        )
        .unwrap();
        assert_eq!(parse(&file, &TEST_POLICY).err(), Some(OpenError::Unlock));
        // Above the ceiling (memory, passes or lanes, alone or together): said so, not "wrong
        // password", and before any key work.
        let ceiling = super::super::kdf::CEILING;
        for (m_kib, t, p) in [
            (u32::MAX, 3, 4),
            (ceiling.m_kib + 1, 3, 4),
            (ceiling.m_kib * 2, ceiling.t, ceiling.p),
            (TEST_POLICY.target.m_kib, ceiling.t + 1, 4),
            (TEST_POLICY.target.m_kib, 3, ceiling.p + 1),
            (u32::MAX, u32::MAX, u32::MAX),
        ] {
            let mut huge = header(false);
            huge.kdf = KdfParams { m_kib, t, p };
            let file = seal(
                &key(1),
                &huge,
                [9; NONCE_LEN],
                encode_entries(&sample()).unwrap(),
            )
            .unwrap();
            assert_eq!(
                parse(&file, &TEST_POLICY).err(),
                Some(OpenError::Params),
                "{m_kib} {t} {p}"
            );
            // Cut off after the parameters: still the limit that is told.
            assert_eq!(
                parse(&file[..MAGIC.len() + 13], &TEST_POLICY).err(),
                Some(OpenError::Params)
            );
        }
        // At the ceiling is allowed (the work then is the key derivation's, with a right key).
        let mut top = header(false);
        top.kdf = super::super::kdf::CEILING;
        let file = seal(
            &key(1),
            &top,
            [9; NONCE_LEN],
            encode_entries(&sample()).unwrap(),
        )
        .unwrap();
        assert_eq!(parse(&file, &TEST_POLICY).unwrap().header.kdf, top.kdf);
        // Another kind of key derivation, or too little, is no limit that was exceeded.
        let mut other = file.clone();
        other[MAGIC.len()] = 2;
        assert_eq!(parse(&other, &TEST_POLICY).err(), Some(OpenError::Unlock));
        assert_eq!(
            parse(&file[..MAGIC.len() + 5], &TEST_POLICY).err(),
            Some(OpenError::Unlock)
        );
    }
}
