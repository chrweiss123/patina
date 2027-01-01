// SPDX-License-Identifier: GPL-3.0-or-later
//! The plaintext of one entry (what a record decrypts to). The layout is the one of the
//! version 1 vault per entry, with the name in front, and zero bytes up to a multiple of 256:
//!
//! ```text
//! u8 length, name | u32 length, value | u8 0|1 (+ u16 length, user name)
//! u32 length, note | u8 approval (0 free, 1 confirm, 2 confirm-touch, 3 blocked)
//! i64 created, i64 changed (Unix seconds) | u16 count, per reference: u16 length, text
//! ```
//!
//! Decoding checks every limit again and accepts one encoding only (no empty user name, no
//! stray padding), so a record that decodes encodes to the same bytes.

use zeroize::Zeroizing;

use super::super::vault::{
    Approval, Entry, LockedBytes, SecretName, SecretValue, MAX_NOTE, MAX_REFERENCE, MAX_USED_IN,
    MAX_USER, MAX_VALUE,
};
use super::format::{MAX_RECORD_PLAINTEXT, PAD};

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

/// The padded plaintext of an entry in locked memory; `None` if it is too large.
pub fn encode(name: &SecretName, entry: &Entry) -> Option<LockedBytes> {
    let content = entry_len(name, entry);
    let padded = content.div_ceil(PAD) * PAD;
    if padded > MAX_RECORD_PLAINTEXT {
        return None;
    }
    let mut buf = LockedBytes::zeroed(padded);
    // Written through a plain slice cursor; the buffer is already zero for the padding.
    let bytes = buf.as_mut_slice();
    let mut at = 0;
    let mut put = |piece: &[u8]| {
        bytes[at..at + piece.len()].copy_from_slice(piece);
        at += piece.len();
    };
    put(&[name.as_str().len() as u8]);
    put(name.as_str().as_bytes());
    put(&(entry.value.len() as u32).to_be_bytes());
    put(entry.value.as_bytes());
    match &entry.user {
        None => put(&[0]),
        Some(user) => {
            put(&[1]);
            put(&(user.len() as u16).to_be_bytes());
            put(user.as_bytes());
        }
    }
    put(&(entry.note.len() as u32).to_be_bytes());
    put(entry.note.as_bytes());
    put(&[entry.approval.code()]);
    put(&entry.created.to_be_bytes());
    put(&entry.changed.to_be_bytes());
    put(&(entry.used_in.len() as u16).to_be_bytes());
    for reference in &entry.used_in {
        put(&(reference.len() as u16).to_be_bytes());
        put(reference.as_bytes());
    }
    debug_assert_eq!(at, content);
    Some(buf)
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

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }
}

fn text(bytes: &[u8], max: usize, line: bool) -> Option<Zeroizing<String>> {
    if bytes.len() > max {
        return None;
    }
    let text = Zeroizing::new(std::str::from_utf8(bytes).ok()?.to_owned());
    let bad = |c: char| c.is_control() && (line || (c != '\n' && c != '\t'));
    (!text.chars().any(bad)).then_some(text)
}

/// The entry of a decrypted record; `None` if it is not well-formed.
pub fn decode(plaintext: &[u8]) -> Option<(SecretName, Entry)> {
    if plaintext.is_empty()
        || !plaintext.len().is_multiple_of(PAD)
        || plaintext.len() > MAX_RECORD_PLAINTEXT
    {
        return None;
    }
    let mut r = Reader {
        bytes: plaintext,
        at: 0,
    };
    let len = usize::from(r.u8()?);
    let name = SecretName::stored(std::str::from_utf8(r.take(len)?).ok()?).ok()?;
    let len = usize::try_from(r.u32()?).ok()?;
    if len == 0 || len > MAX_VALUE {
        return None;
    }
    let value = SecretValue::from_locked(LockedBytes::from_slice(r.take(len)?));
    let user = match r.u8()? {
        0 => None,
        1 => {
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
    // Only zero padding up to the next multiple, no more than one block of it.
    let rest = &plaintext[r.at..];
    let minimal = r.at.div_ceil(PAD) * PAD == plaintext.len();
    (minimal && rest.iter().all(|b| *b == 0)).then_some((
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
    ))
}
