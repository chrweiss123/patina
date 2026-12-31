// SPDX-License-Identifier: GPL-3.0-or-later
//! The bytes of a vault file (version 2): what they are and how they are cut apart. No keys
//! here; docs/vault-format.md is the description this code follows. Numbers are big-endian.
//!
//! ```text
//! preamble   "PTNVAULT" | u16 2 | [16] vault id | u8 cipher                       27 bytes
//! state      u64 counter | u32 mark memory KiB | u32 mark passes | u32 entries | u8 locks
//! locks      per lock: u16 header length | header | u16 blob length | sealed key
//! records    per entry: u32 length | [16] entry id | sealed entry
//! seal       [64] HMAC-SHA-512 over every byte before it, under a key made from the vault key
//! ```
//!
//! [`parse`] checks the structure and the sizes only; it never needs a key, so it is the
//! function the fuzz target calls. Whether the bytes are authentic is for [`super::Vault`].

use super::aead::Cipher;
use super::crypto::TAG_LEN;
use super::kdf::{KdfParams, Policy, KDF_ARGON2ID_V13, SALT_LEN};
use super::Error;

pub const MAGIC: &[u8; 8] = b"PTNVAULT";
pub const VERSION: u16 = 2;
pub const PREAMBLE_LEN: usize = 8 + 2 + 16 + 1;
pub const STATE_LEN: usize = 8 + 4 + 4 + 4 + 1;
pub const MAX_FILE: usize = 16 * 1024 * 1024;
pub const MAX_LOCKS: usize = 16;
pub const MAX_LABEL: usize = 64;
pub const MAX_DESCRIPTOR: usize = 1100;
/// Entry plaintexts are padded to a multiple of this.
pub const PAD: usize = 256;
/// The largest entry plaintext (an entry's limits keep it below).
pub const MAX_RECORD_PLAINTEXT: usize = 128 * 1024;

const KIND_PASSWORD: u8 = 1;
const KIND_RECOVERY: u8 = 2;

pub type Id = [u8; 16];

/// What stays the same from the creation of a vault key to its replacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preamble {
    pub vault_id: Id,
    pub cipher: Cipher,
}

impl Preamble {
    pub fn encode(&self) -> [u8; PREAMBLE_LEN] {
        let mut out = [0u8; PREAMBLE_LEN];
        out[..8].copy_from_slice(MAGIC);
        out[8..10].copy_from_slice(&VERSION.to_be_bytes());
        out[10..26].copy_from_slice(&self.vault_id);
        out[26] = self.cipher.id();
        out
    }
}

/// What changes with every write; covered by the seal only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    /// Grows with every write (see "Rollback" in the format document).
    pub counter: u64,
    /// The strongest Argon2id memory and passes a password lock of this vault ever had.
    pub mark_mem_kib: u32,
    pub mark_passes: u32,
    pub entries: u32,
    pub locks: u8,
}

impl State {
    pub fn encode(&self) -> [u8; STATE_LEN] {
        let mut out = [0u8; STATE_LEN];
        out[..8].copy_from_slice(&self.counter.to_be_bytes());
        out[8..12].copy_from_slice(&self.mark_mem_kib.to_be_bytes());
        out[12..16].copy_from_slice(&self.mark_passes.to_be_bytes());
        out[16..20].copy_from_slice(&self.entries.to_be_bytes());
        out[20] = self.locks;
        out
    }
}

/// What a second factor is (the device part is not in this module).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactorKind {
    /// FIDO2 `hmac-secret`: the descriptor names the credential and the salt.
    Fido2HmacSecret,
    /// A key file: the descriptor is a hint for the user (a name), the secret is its hash.
    KeyFile,
}

impl FactorKind {
    pub fn id(self) -> u8 {
        match self {
            FactorKind::Fido2HmacSecret => 1,
            FactorKind::KeyFile => 2,
        }
    }

    pub fn from_id(id: u8) -> Option<FactorKind> {
        [FactorKind::Fido2HmacSecret, FactorKind::KeyFile]
            .into_iter()
            .find(|kind| kind.id() == id)
    }
}

/// The public description of a second factor, as stored in the lock's header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactorRef {
    pub kind: FactorKind,
    pub descriptor: Vec<u8>,
}

/// What opens a lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlotKind {
    /// The password (through Argon2id), plus the factor if there is one.
    Password {
        kdf: KdfParams,
        salt: [u8; SALT_LEN],
        factor: Option<FactorRef>,
    },
    /// The recovery code.
    Recovery,
}

/// The authenticated, readable part of a lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotHeader {
    pub id: Id,
    /// Unix seconds.
    pub created: i64,
    /// A name for the user ("YubiKey, blue"). Not secret: the file shows it.
    pub label: String,
    pub kind: SlotKind,
}

impl SlotHeader {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(160);
        out.push(match self.kind {
            SlotKind::Password { .. } => KIND_PASSWORD,
            SlotKind::Recovery => KIND_RECOVERY,
        });
        out.extend_from_slice(&self.id);
        out.extend_from_slice(&self.created.to_be_bytes());
        out.push(self.label.len() as u8);
        out.extend_from_slice(self.label.as_bytes());
        if let SlotKind::Password { kdf, salt, factor } = &self.kind {
            out.push(KDF_ARGON2ID_V13);
            out.extend_from_slice(&kdf.mem_kib.to_be_bytes());
            out.extend_from_slice(&kdf.passes.to_be_bytes());
            out.push(kdf.lanes as u8);
            out.extend_from_slice(salt);
            match factor {
                None => out.push(0),
                Some(factor) => {
                    out.push(factor.kind.id());
                    out.extend_from_slice(&(factor.descriptor.len() as u16).to_be_bytes());
                    out.extend_from_slice(&factor.descriptor);
                }
            }
        }
        out
    }
}

/// A lock as parsed: its header (and the bytes of it), and the sealed vault key.
#[derive(Debug)]
pub struct Slot<'a> {
    pub header: SlotHeader,
    pub header_bytes: &'a [u8],
    pub sealed: &'a [u8],
}

/// An entry as parsed.
#[derive(Debug)]
pub struct Record<'a> {
    pub id: Id,
    pub sealed: &'a [u8],
}

/// A file cut apart (structure checked, nothing authenticated).
#[derive(Debug)]
pub struct Parsed<'a> {
    pub preamble: Preamble,
    pub state: State,
    pub slots: Vec<Slot<'a>>,
    pub records: Vec<Record<'a>>,
    /// Every byte before the seal.
    pub body: &'a [u8],
    pub seal: &'a [u8],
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

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.array()?))
    }

    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_be_bytes(self.array()?))
    }

    fn done(&self) -> bool {
        self.at == self.bytes.len()
    }
}

fn parse_header(bytes: &[u8]) -> Option<SlotHeader> {
    let mut r = Reader { bytes, at: 0 };
    let kind = r.u8()?;
    let id = r.array()?;
    let created = r.i64()?;
    let label_len = usize::from(r.u8()?);
    if label_len > MAX_LABEL {
        return None;
    }
    let label = std::str::from_utf8(r.take(label_len)?).ok()?.to_owned();
    if label.chars().any(char::is_control) {
        return None;
    }
    let kind = match kind {
        KIND_PASSWORD => {
            if r.u8()? != KDF_ARGON2ID_V13 {
                return None;
            }
            let kdf = KdfParams {
                mem_kib: r.u32()?,
                passes: r.u32()?,
                lanes: u32::from(r.u8()?),
            };
            let salt = r.array()?;
            let factor = match r.u8()? {
                0 => None,
                id => {
                    let kind = FactorKind::from_id(id)?;
                    let len = usize::from(r.u16()?);
                    if !(1..=MAX_DESCRIPTOR).contains(&len) {
                        return None;
                    }
                    Some(FactorRef {
                        kind,
                        descriptor: r.take(len)?.to_vec(),
                    })
                }
            };
            SlotKind::Password { kdf, salt, factor }
        }
        KIND_RECOVERY => SlotKind::Recovery,
        _ => return None,
    };
    r.done().then_some(SlotHeader {
        id,
        created,
        label,
        kind,
    })
}

/// Cuts `file` apart. Parameters outside `policy` are refused here, before any key work
/// ([`Error::Params`]); the other failures are [`Error::Format`] (not a version 2 vault) and
/// [`Error::Corrupt`] (a vault that is cut off, padded or ill-formed).
pub fn parse<'a>(file: &'a [u8], policy: &Policy) -> Result<Parsed<'a>, Error> {
    if file.len() > MAX_FILE {
        return Err(Error::TooLarge);
    }
    if !file.starts_with(MAGIC) {
        return Err(if file.len() < MAGIC.len() && MAGIC.starts_with(file) {
            Error::Corrupt
        } else {
            Error::Format
        });
    }
    let mut r = Reader {
        bytes: file,
        at: MAGIC.len(),
    };
    if r.u16().ok_or(Error::Corrupt)? != VERSION {
        return Err(Error::Format);
    }
    let corrupt = || Error::Corrupt;
    let vault_id = r.array().ok_or_else(corrupt)?;
    let cipher = Cipher::from_id(r.u8().ok_or_else(corrupt)?).ok_or_else(corrupt)?;
    let state = State {
        counter: r.u64().ok_or_else(corrupt)?,
        mark_mem_kib: r.u32().ok_or_else(corrupt)?,
        mark_passes: r.u32().ok_or_else(corrupt)?,
        entries: r.u32().ok_or_else(corrupt)?,
        locks: r.u8().ok_or_else(corrupt)?,
    };
    let lock_count = usize::from(state.locks);
    let entry_count = state.entries as usize;
    if lock_count == 0 || lock_count > MAX_LOCKS || entry_count > super::MAX_ENTRIES {
        return Err(Error::Corrupt);
    }
    let wrapped_len = cipher.sealed_len(super::crypto::KEY_LEN);
    let mut slots: Vec<Slot<'a>> = Vec::with_capacity(lock_count);
    for _ in 0..lock_count {
        let header_len = usize::from(r.u16().ok_or_else(corrupt)?);
        let header_bytes = r.take(header_len).ok_or_else(corrupt)?;
        let header = parse_header(header_bytes).ok_or_else(corrupt)?;
        let blob_len = usize::from(r.u16().ok_or_else(corrupt)?);
        if blob_len != wrapped_len {
            return Err(Error::Corrupt);
        }
        let sealed = r.take(blob_len).ok_or_else(corrupt)?;
        if slots.iter().any(|slot| slot.header.id == header.id)
            || (header.kind == SlotKind::Recovery
                && slots
                    .iter()
                    .any(|slot| slot.header.kind == SlotKind::Recovery))
        {
            return Err(Error::Corrupt);
        }
        if let SlotKind::Password { kdf, salt, .. } = &header.kind {
            if !policy.acceptable(*kdf) {
                return Err(Error::Params);
            }
            // All password locks of a vault share salt and parameters (they are written together),
            // so one Argon2id run opens whichever lock fits and a file cannot make Patina run
            // the key derivation once per lock.
            let same = |slot: &Slot<'_>| match &slot.header.kind {
                SlotKind::Password {
                    kdf: k, salt: s, ..
                } => k == kdf && s == salt,
                SlotKind::Recovery => true,
            };
            if !slots.iter().all(same) {
                return Err(Error::Corrupt);
            }
        }
        slots.push(Slot {
            header,
            header_bytes,
            sealed,
        });
    }
    let mut records: Vec<Record<'a>> = Vec::with_capacity(entry_count.min(1024));
    for _ in 0..entry_count {
        let len = r.u32().ok_or_else(corrupt)? as usize;
        let body = r.take(len).ok_or_else(corrupt)?;
        let (id, sealed) = body.split_first_chunk::<16>().ok_or_else(corrupt)?;
        let plain = cipher.plaintext_len(sealed.len()).ok_or_else(corrupt)?;
        if plain == 0 || !plain.is_multiple_of(PAD) || plain > MAX_RECORD_PLAINTEXT {
            return Err(Error::Corrupt);
        }
        records.push(Record { id: *id, sealed });
    }
    // A set of ids: a repeated one is a record that was copied.
    let mut ids: Vec<&Id> = records.iter().map(|record| &record.id).collect();
    ids.sort_unstable();
    if ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(Error::Corrupt);
    }
    let body_end = r.at;
    let seal = r.take(TAG_LEN).ok_or_else(corrupt)?;
    if !r.done() {
        return Err(Error::Corrupt);
    }
    Ok(Parsed {
        preamble: Preamble { vault_id, cipher },
        state,
        slots,
        records,
        body: &file[..body_end],
        seal,
    })
}

/// A lock ready to be written: header, and the sealed vault key.
pub struct SlotOut<'a> {
    pub header: &'a SlotHeader,
    pub sealed: &'a [u8],
}

/// Everything before the seal.
pub fn encode_body(
    preamble: &Preamble,
    state: &State,
    slots: &[SlotOut<'_>],
    records: &[(Id, Vec<u8>)],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&preamble.encode());
    out.extend_from_slice(&state.encode());
    for slot in slots {
        let header = slot.header.encode();
        out.extend_from_slice(&(header.len() as u16).to_be_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(&(slot.sealed.len() as u16).to_be_bytes());
        out.extend_from_slice(slot.sealed);
    }
    for (id, sealed) in records {
        out.extend_from_slice(&((16 + sealed.len()) as u32).to_be_bytes());
        out.extend_from_slice(id);
        out.extend_from_slice(sealed);
    }
    out
}
