// SPDX-License-Identifier: GPL-3.0-or-later
//! Everything after the outer header of a KDBX 4.x file, in the order it must happen:
//!
//! 1. the header's SHA-256 (damage) and HMAC-SHA256 (wrong key or a changed file);
//! 2. the HMAC-SHA256 block stream: every block's HMAC is checked, the stream must end with
//!    its empty final block, and only then is anything decrypted;
//! 3. decryption (AES-256-CBC with PKCS#7 padding through aws-lc-rs, or ChaCha20);
//! 4. gzip (flate2), the inner header (the key of the inner ChaCha20 stream; attachments are
//!    skipped unread) and the XML.
//!
//! Every buffer that holds plaintext is a [`Zeroizing`] one and never grows by moving
//! (buffers are reserved before they are written, or copied into a larger wiped one).

use std::io::Read;

use aws_lc_rs::cipher::{DecryptionContext, PaddedBlockDecryptingKey, UnboundCipherKey, AES_256};
use aws_lc_rs::{constant_time, digest, hmac};
use chacha20::cipher::{KeyIvInit, StreamCipher, StreamCipherSeek};
use zeroize::Zeroizing;

use super::super::ProviderError;
use super::header::{Cipher, Cursor, Header};

/// Most bytes of everything the payload decompresses to (attachments included).
pub const MAX_DECOMPRESSED: u64 = 512 << 20;
/// Most bytes of the XML document.
pub const MAX_XML: usize = 64 << 20;
/// Most bytes of an inner header field other than an attachment.
const MAX_INNER_FIELD: usize = 1 << 20;
/// Most attachments in the inner header.
const MAX_ATTACHMENTS: usize = 100_000;

/// The keys of one file, derived from its master seed and the transformed key.
pub struct Keys {
    cipher: Zeroizing<[u8; 32]>,
    hmac: Zeroizing<[u8; 64]>,
}

impl Keys {
    pub fn new(master_seed: &[u8; 32], transformed: &[u8; 32]) -> Keys {
        let mut input = Zeroizing::new([0u8; 65]);
        input[..32].copy_from_slice(master_seed);
        input[32..64].copy_from_slice(transformed);
        let mut cipher = Zeroizing::new([0u8; 32]);
        cipher.copy_from_slice(digest::digest(&digest::SHA256, &input[..64]).as_ref());
        input[64] = 1;
        let mut hmac = Zeroizing::new([0u8; 64]);
        hmac.copy_from_slice(digest::digest(&digest::SHA512, &input[..]).as_ref());
        Keys { cipher, hmac }
    }

    /// The HMAC key of block `index` (`u64::MAX`: the header).
    fn block_key(&self, index: u64) -> hmac::Key {
        let mut input = Zeroizing::new([0u8; 72]);
        input[..8].copy_from_slice(&index.to_le_bytes());
        input[8..].copy_from_slice(&self.hmac[..]);
        let key = digest::digest(&digest::SHA512, &input[..]);
        hmac::Key::new(hmac::HMAC_SHA256, key.as_ref())
    }
}

/// Checks the header's hash and HMAC (`file[header.len..]` holds them); returns where the
/// block stream starts.
pub fn check_header(file: &[u8], header: &Header, keys: &Keys) -> Result<usize, ProviderError> {
    let end = header.len;
    let stored = file
        .get(end..end + 64)
        .ok_or(ProviderError::Corrupt("header"))?;
    let hash = digest::digest(&digest::SHA256, &file[..end]);
    constant_time::verify_slices_are_equal(hash.as_ref(), &stored[..32])
        .map_err(|_| ProviderError::Corrupt("header"))?;
    hmac::verify(&keys.block_key(u64::MAX), &file[..end], &stored[32..])
        .map_err(|_| ProviderError::WrongKey)?;
    Ok(end + 64)
}

/// Checks every block of the HMAC block stream that starts at `start` and moves their data
/// to the front of `file` (in place, nothing allocated); `file` ends up as the ciphertext.
/// A stream without its final empty block, a block past the end or with a wrong HMAC is an
/// error (and `file` is to be dropped).
pub fn unblock(file: &mut Vec<u8>, start: usize, keys: &Keys) -> Result<(), ProviderError> {
    const WHAT: &str = "block stream";
    let mut read = start;
    let mut write = 0usize;
    let mut index = 0u64;
    loop {
        let head = file
            .get(read..read + 36)
            .ok_or(ProviderError::Corrupt(WHAT))?;
        let mut tag = [0u8; 32];
        tag.copy_from_slice(&head[..32]);
        let size_bytes = [head[32], head[33], head[34], head[35]];
        let size = usize::try_from(i32::from_le_bytes(size_bytes))
            .map_err(|_| ProviderError::Corrupt(WHAT))?;
        let data_start = read + 36;
        let data_end = data_start
            .checked_add(size)
            .filter(|end| *end <= file.len())
            .ok_or(ProviderError::Corrupt(WHAT))?;
        let mut context = hmac::Context::with_key(&keys.block_key(index));
        context.update(&index.to_le_bytes());
        context.update(&size_bytes);
        context.update(&file[data_start..data_end]);
        let computed = context.sign();
        if constant_time::verify_slices_are_equal(computed.as_ref(), &tag).is_err() {
            return Err(ProviderError::Corrupt(WHAT));
        }
        if size == 0 {
            // The final block; anything after it is not part of the file (KeePass ignores
            // it too).
            file.truncate(write);
            return Ok(());
        }
        file.copy_within(data_start..data_end, write);
        write += size;
        read = data_end;
        index += 1;
    }
}

/// Decrypts the ciphertext in `buffer` in place; `buffer` ends up as the plaintext.
pub fn decrypt(buffer: &mut Vec<u8>, header: &Header, keys: &Keys) -> Result<(), ProviderError> {
    match header.cipher {
        Cipher::Aes256Cbc => {
            let iv: [u8; 16] = header
                .iv
                .as_slice()
                .try_into()
                .map_err(|_| ProviderError::Corrupt("header"))?;
            let key = UnboundCipherKey::new(&AES_256, &keys.cipher[..])
                .and_then(PaddedBlockDecryptingKey::cbc_pkcs7)
                .map_err(|_| ProviderError::Failed("AES".to_owned()))?;
            let plain_len = key
                .decrypt(buffer.as_mut_slice(), DecryptionContext::Iv128(iv.into()))
                .map_err(|_| ProviderError::Corrupt("encrypted data"))?
                .len();
            buffer.truncate(plain_len);
        }
        Cipher::ChaCha20 => {
            let nonce: [u8; 12] = header
                .iv
                .as_slice()
                .try_into()
                .map_err(|_| ProviderError::Corrupt("header"))?;
            let mut cipher = chacha20::ChaCha20::new(
                chacha20::Key::from_slice(&keys.cipher[..]),
                chacha20::Nonce::from_slice(&nonce),
            );
            cipher
                .try_apply_keystream(buffer.as_mut_slice())
                .map_err(|_| ProviderError::TooLarge("file size"))?;
        }
    }
    Ok(())
}

/// The inner random stream that hides protected values in the XML.
pub struct InnerStream {
    key: Zeroizing<[u8; 32]>,
    nonce: [u8; 12],
}

impl InnerStream {
    /// ChaCha20 with key and nonce from SHA-512 of the inner header's key.
    pub fn new(material: &[u8]) -> InnerStream {
        let hash = digest::digest(&digest::SHA512, material);
        let mut key = Zeroizing::new([0u8; 32]);
        key.copy_from_slice(&hash.as_ref()[..32]);
        let mut nonce = [0u8; 12];
        nonce.copy_from_slice(&hash.as_ref()[32..44]);
        InnerStream { key, nonce }
    }

    /// XORs `data` with the stream at `offset` (the bytes of every protected value before it).
    pub fn apply(&self, offset: u64, data: &mut [u8]) -> Result<(), ProviderError> {
        let mut cipher = chacha20::ChaCha20::new(
            chacha20::Key::from_slice(&self.key[..]),
            chacha20::Nonce::from_slice(&self.nonce),
        );
        cipher
            .try_seek(offset)
            .map_err(|_| ProviderError::Corrupt("protected value"))?;
        cipher
            .try_apply_keystream(data)
            .map_err(|_| ProviderError::Corrupt("protected value"))
    }
}

/// The decrypted payload: the inner stream and the XML document.
pub struct Inner {
    pub stream: InnerStream,
    pub xml: Zeroizing<Vec<u8>>,
}

/// A reader that fails once more than `left` bytes came through.
struct Limited<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.left = self
            .left
            .checked_sub(n as u64)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::FileTooLarge))?;
        Ok(n)
    }
}

/// Reads exactly `n` bytes into `buf` (which has room).
fn read_exact(reader: &mut impl Read, buf: &mut [u8]) -> Result<(), ProviderError> {
    reader.read_exact(buf).map_err(read_error)
}

fn read_error(error: std::io::Error) -> ProviderError {
    if error.kind() == std::io::ErrorKind::FileTooLarge {
        ProviderError::TooLarge("decompressed size")
    } else {
        ProviderError::Corrupt("compressed data")
    }
}

/// Skips `n` bytes without keeping them.
fn skip(reader: &mut impl Read, n: u64) -> Result<(), ProviderError> {
    let copied = std::io::copy(&mut reader.take(n), &mut std::io::sink()).map_err(read_error)?;
    if copied == n {
        Ok(())
    } else {
        Err(ProviderError::Corrupt("inner header"))
    }
}

/// Decompresses (when `gzip`) the plaintext and reads the inner header and the XML.
pub fn inner(plain: &[u8], gzip: bool) -> Result<Inner, ProviderError> {
    inner_limited(plain, gzip, MAX_DECOMPRESSED)
}

fn inner_limited(plain: &[u8], gzip: bool, limit: u64) -> Result<Inner, ProviderError> {
    if gzip {
        let mut reader = Limited {
            inner: flate2::read::GzDecoder::new(plain),
            left: limit,
        };
        inner_from(&mut reader)
    } else {
        let mut slice = plain;
        inner_from(&mut slice)
    }
}

fn inner_from(reader: &mut impl Read) -> Result<Inner, ProviderError> {
    const WHAT: &str = "inner header";
    let mut stream_id = None;
    let mut stream_key: Option<Zeroizing<Vec<u8>>> = None;
    let mut attachments = 0usize;
    loop {
        let mut head = [0u8; 5];
        read_exact(reader, &mut head)?;
        let mut cursor = Cursor::new(&head);
        let id = cursor.u8(WHAT)?;
        let size = cursor.len_i32(WHAT)?;
        match id {
            0 => {
                if size > MAX_INNER_FIELD {
                    return Err(ProviderError::Corrupt(WHAT));
                }
                skip(reader, size as u64)?;
                break;
            }
            1 => {
                if stream_id.is_some() || size != 4 {
                    return Err(ProviderError::Corrupt(WHAT));
                }
                let mut value = [0u8; 4];
                read_exact(reader, &mut value)?;
                stream_id = Some(u32::from_le_bytes(value));
            }
            2 => {
                if stream_key.is_some() || size == 0 || size > 1024 {
                    return Err(ProviderError::Corrupt(WHAT));
                }
                let mut key = Zeroizing::new(vec![0u8; size]);
                read_exact(reader, &mut key)?;
                stream_key = Some(key);
            }
            3 => {
                attachments += 1;
                if attachments > MAX_ATTACHMENTS {
                    return Err(ProviderError::TooLarge("number of attachments"));
                }
                skip(reader, size as u64)?;
            }
            _ => {
                if size > MAX_INNER_FIELD {
                    return Err(ProviderError::Corrupt(WHAT));
                }
                skip(reader, size as u64)?;
            }
        }
    }
    match stream_id {
        Some(3) => {}
        Some(2) => return Err(ProviderError::Unsupported("the Salsa20 inner stream")),
        Some(_) => return Err(ProviderError::Unsupported("this inner stream")),
        None => return Err(ProviderError::Corrupt(WHAT)),
    }
    let key = stream_key.ok_or(ProviderError::Corrupt(WHAT))?;
    let xml =
        super::super::read_wiped(reader, MAX_XML, "XML size").map_err(|error| match error {
            ProviderError::Failed(_) => ProviderError::Corrupt("compressed data"),
            other => other,
        })?;
    Ok(Inner {
        stream: InnerStream::new(&key),
        xml,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The block stream for `data` in blocks of `block` bytes (the writer's side, for tests).
    pub(crate) fn blocks(data: &[u8], block: usize, keys: &Keys) -> Vec<u8> {
        let mut out = Vec::new();
        let mut chunks: Vec<&[u8]> = data.chunks(block.max(1)).collect();
        chunks.push(&[]);
        for (index, chunk) in (0u64..).zip(chunks) {
            let size = (chunk.len() as u32).to_le_bytes();
            let mut context = hmac::Context::with_key(&keys.block_key(index));
            context.update(&index.to_le_bytes());
            context.update(&size);
            context.update(chunk);
            out.extend_from_slice(context.sign().as_ref());
            out.extend_from_slice(&size);
            out.extend_from_slice(chunk);
        }
        out
    }

    /// The hash and HMAC that follow a header (the writer's side, for tests).
    pub(crate) fn header_tail(header: &[u8], keys: &Keys) -> Vec<u8> {
        let mut out = digest::digest(&digest::SHA256, header).as_ref().to_vec();
        out.extend_from_slice(hmac::sign(&keys.block_key(u64::MAX), header).as_ref());
        out
    }

    fn keys() -> Keys {
        Keys::new(&[1; 32], &[2; 32])
    }

    /// The inner stream of the inner header key `material`.
    pub(crate) fn stream_for(material: &[u8]) -> InnerStream {
        InnerStream::new(material)
    }

    #[test]
    fn the_block_stream_is_checked_and_joined_in_place() {
        let data: Vec<u8> = (0..10_000).map(|i| (i % 253) as u8).collect();
        let stream = blocks(&data, 4096, &keys());
        let mut file = b"HEAD".to_vec();
        file.extend_from_slice(&stream);
        file.extend_from_slice(b"trailing bytes are ignored");
        unblock(&mut file, 4, &keys()).unwrap();
        assert_eq!(file, data);
    }

    #[test]
    fn any_changed_dropped_or_reordered_block_is_refused() {
        let data: Vec<u8> = (0..9000).map(|i| (i % 251) as u8).collect();
        let stream = blocks(&data, 3000, &keys());
        // Every single byte changed (tag, size or data).
        for at in (0..stream.len()).step_by(97) {
            let mut changed = stream.clone();
            changed[at] ^= 0x40;
            assert!(unblock(&mut changed, 0, &keys()).is_err(), "byte {at}");
        }
        // Without the final block (cut at the end of a data block), with a block left out,
        // with two blocks swapped, with another key.
        let full = 36 + 3000;
        let cut = stream[..3 * full].to_vec();
        let mut dropped = stream[..full].to_vec();
        dropped.extend_from_slice(&stream[2 * full..]);
        let mut swapped = stream[full..2 * full].to_vec();
        swapped.extend_from_slice(&stream[..full]);
        swapped.extend_from_slice(&stream[2 * full..]);
        for mut case in [cut, dropped, swapped] {
            assert_eq!(
                unblock(&mut case, 0, &keys()),
                Err(ProviderError::Corrupt("block stream"))
            );
        }
        let mut other_key = stream.clone();
        assert!(unblock(&mut other_key, 0, &Keys::new(&[1; 32], &[3; 32])).is_err());
        // A negative size and one past the end.
        let mut negative = stream.clone();
        negative[32..36].copy_from_slice(&(-5i32).to_le_bytes());
        assert!(unblock(&mut negative, 0, &keys()).is_err());
        let mut huge = stream;
        huge[32..36].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(unblock(&mut huge, 0, &keys()).is_err());
    }

    fn inner_header(stream_id: u32, key: &[u8], attachments: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut field = |id: u8, data: &[u8]| {
            out.push(id);
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
        };
        field(1, &stream_id.to_le_bytes());
        field(2, key);
        for a in attachments {
            field(3, a);
        }
        field(0, b"");
        out
    }

    #[test]
    fn the_inner_header_and_xml_are_read_and_attachments_skipped() {
        let mut plain = inner_header(3, &[9; 64], &[b"\x01attachment one", b"\x00two"]);
        plain.extend_from_slice(b"<KeePassFile/>");
        let read = inner(&plain, false).unwrap();
        assert_eq!(read.xml.as_slice(), b"<KeePassFile/>");
        // gzip, as KeePass writes it.
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, &plain).unwrap();
        let compressed = encoder.finish().unwrap();
        assert_eq!(
            inner(&compressed, true).unwrap().xml.as_slice(),
            b"<KeePassFile/>"
        );
        // Salsa20 or no stream: refused; no key; a truncated stream.
        let salsa = inner_header(2, &[9; 32], &[]);
        assert_eq!(
            inner(&salsa, false).err(),
            Some(ProviderError::Unsupported("the Salsa20 inner stream"))
        );
        let mut no_key = Vec::new();
        no_key.extend_from_slice(&[1, 4, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(inner(&no_key, false).is_err());
        assert!(inner(&plain[..7], false).is_err());
        assert!(inner(b"not gzip", true).is_err());
    }

    #[test]
    fn a_gzip_bomb_stops_at_the_limit() {
        // Zeros inside an attachment compress to almost nothing; the limit counts them (a
        // limit of 4 MiB here for a test of reasonable speed; the real one is the same code).
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        let mut head = Vec::new();
        head.extend_from_slice(&[1, 4, 0, 0, 0, 3, 0, 0, 0]);
        head.extend_from_slice(&[2, 64, 0, 0, 0]);
        head.extend_from_slice(&[9; 64]);
        head.push(3);
        head.extend_from_slice(&(6u32 << 20).to_le_bytes());
        std::io::Write::write_all(&mut encoder, &head).unwrap();
        std::io::Write::write_all(&mut encoder, &vec![0u8; 6 << 20]).unwrap();
        let bomb = encoder.finish().unwrap();
        assert!(bomb.len() < 64 << 10);
        assert_eq!(
            inner_limited(&bomb, true, 4 << 20).err(),
            Some(ProviderError::TooLarge("decompressed size"))
        );
    }

    #[test]
    fn protected_values_use_the_stream_at_their_offset() {
        let stream = InnerStream::new(&[7; 64]);
        let mut all = vec![0u8; 100];
        stream.apply(0, &mut all).unwrap();
        let mut tail = vec![0u8; 30];
        stream.apply(70, &mut tail).unwrap();
        assert_eq!(&all[70..], &tail[..]);
    }
}
