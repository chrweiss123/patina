// SPDX-License-Identifier: GPL-3.0-or-later
//! The file as one piece of data: building the bytes of a vault from its parts and reading the
//! entries back out of a parsed file. Pure (no files, no keyring): the fuzz target and the tests
//! call these directly.

use std::collections::{BTreeMap, HashSet};

use zeroize::Zeroizing;

use super::super::vault::{Entry, LockedBytes, SecretName};
use super::aead::{self, Context};
use super::crypto::{hkdf_sha512, hmac_sha512, hmac_sha512_verify, KEY_LEN, TAG_LEN};
use super::entry;
use super::format::{encode_body, Id, Parsed, Preamble, SlotHeader, SlotOut, State, MAX_FILE};
use super::{Error, MAX_ENTRIES};

/// The entries of an open vault: name to (record id, entry).
pub type Entries = BTreeMap<SecretName, (Id, Entry)>;

fn seal_key(vk: &LockedBytes, vault_id: &Id) -> Zeroizing<[u8; KEY_LEN]> {
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    hkdf_sha512(
        vault_id,
        vk.as_slice(),
        &[b"patina vault v2 file seal\0"],
        &mut *key,
    );
    key
}

fn record_aad(preamble: &Preamble, id: &Id) -> Vec<u8> {
    let mut aad = Vec::with_capacity(50);
    aad.extend_from_slice(&preamble.encode());
    aad.extend_from_slice(id);
    aad.extend_from_slice(b"entry");
    aad
}

/// The bytes of a vault file: `slots` with their sealed vault keys, every entry sealed
/// anew under `vk` (fresh salt and nonce each), the seal at the end. `state` gives the counter
/// and the mark; the counts are set here.
pub fn build(
    preamble: &Preamble,
    state: &State,
    slots: &[(SlotHeader, Vec<u8>)],
    entries: &Entries,
    vk: &LockedBytes,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<Vec<u8>, Error> {
    if entries.len() > MAX_ENTRIES {
        return Err(Error::Full);
    }
    let total = entries.len();
    let mut records: Vec<(Id, Vec<u8>)> = Vec::with_capacity(total);
    for (done, (name, (id, entry))) in entries.iter().enumerate() {
        let plaintext = entry::encode(name, entry).ok_or(Error::Full)?;
        let aad = record_aad(preamble, id);
        let ctx = Context {
            vault_id: &preamble.vault_id,
            id,
            aad: &aad,
        };
        let sealed = aead::seal(preamble.cipher, vk.as_slice(), &ctx, plaintext.as_slice())?;
        records.push((*id, sealed));
        progress(done + 1, total);
    }
    // By id, not by name: the order of the file says nothing about the names.
    records.sort_unstable_by_key(|(id, _)| *id);
    let state = State {
        entries: u32::try_from(total).map_err(|_| Error::Full)?,
        locks: u8::try_from(slots.len()).map_err(|_| Error::Full)?,
        ..*state
    };
    let outs: Vec<SlotOut<'_>> = slots
        .iter()
        .map(|(header, sealed)| SlotOut { header, sealed })
        .collect();
    let mut file = encode_body(preamble, &state, &outs, &records);
    let tag = hmac_sha512(&*seal_key(vk, &preamble.vault_id), &[&file]);
    file.extend_from_slice(&tag);
    if file.len() > MAX_FILE {
        return Err(Error::Full);
    }
    Ok(file)
}

/// Checks the seal of a parsed file with `vk` (constant time), then opens every record. Any
/// failure of authenticity is [`Error::Unlock`]; a file that is authentic but whose entries
/// are ill-formed is [`Error::Corrupt`].
pub fn open_records(parsed: &Parsed<'_>, vk: &LockedBytes) -> Result<Entries, Error> {
    if vk.len() != KEY_LEN || parsed.seal.len() != TAG_LEN {
        return Err(Error::Unlock);
    }
    if !hmac_sha512_verify(
        &*seal_key(vk, &parsed.preamble.vault_id),
        &[parsed.body],
        parsed.seal,
    ) {
        return Err(Error::Unlock);
    }
    let mut entries = Entries::new();
    let mut folded = HashSet::new();
    for record in &parsed.records {
        let aad = record_aad(&parsed.preamble, &record.id);
        let ctx = Context {
            vault_id: &parsed.preamble.vault_id,
            id: &record.id,
            aad: &aad,
        };
        let plain = aead::open(parsed.preamble.cipher, vk.as_slice(), &ctx, record.sealed)?;
        let (name, entry) = entry::decode(&plain).ok_or(Error::Corrupt)?;
        if !folded.insert(name.as_str().to_ascii_lowercase()) {
            return Err(Error::Corrupt);
        }
        entries.insert(name, (record.id, entry));
    }
    Ok(entries)
}
