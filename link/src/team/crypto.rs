//! The cryptography of the shared storage: folder keys, their wrapping for members, objects
//! and folder names. The relay only ever holds what these functions output.
//!
//! - Folder key: 32 random bytes per (folder, epoch).
//! - Wrap: `(ct, ss) = Encaps(recipient storage key)` with the hybrid KEM (ML-KEM-1024 +
//!   FrodoKEM-1344 + X25519); `k = HKDF-SHA-512(salt = "", ikm = ss, info)` with
//!   `info = "patina-team-wrap-v1" || relay_fp || folder || epoch || recipient`;
//!   `wrapped = ct || XChaCha20-Poly1305(k, random nonce, folder key, aad = info)`.
//! - Object: `k = HKDF-SHA-512(salt = "", ikm = folder key, info = "patina-team-object-v1" ||
//!   folder || object)`, random 192-bit nonce per encryption, `aad = folder || object ||
//!   version || epoch || writer`; the writer signs the whole envelope with its access key.
//! - Name: like an object with `info = aad = "patina-team-name-v1" || folder || epoch ||
//!   name_rev`, the name padded to 64 bytes (the length does not show). `name_rev` is the
//!   name's revision in the log (0 at creation, + 1 per rename), so a sealed name opens only
//!   at the place in the folder's history it was made for: an older name put in the log again
//!   (by anyone who may rename, also without the key) does not open.
//!
//! Random 192-bit nonces never repeat in practice (XChaCha20's purpose), so no counter state
//! is needed across devices. Every key and every plaintext (object bodies and names) is
//! wiped when dropped; a folder name is wiped inside [`open_name`], the returned `String` is
//! for display.

use zeroize::{Zeroize, Zeroizing};

use super::entry::sign_with_access;
use super::types::{
    is_format_char, FolderId, Hash, KeyCommit, MemberId, ObjectId, MAX_NAME_LEN, SEALED_NAME_LEN,
};
use crate::error::{Error, Result};
use crate::kem::{KemCiphertext, KemPublicKey, KemSecretKey, KEM_CIPHERTEXT_LEN};
use crate::primitives::{
    ct_eq, hkdf_extract, hkdf_key, random_array, sha3_256, xopen, xseal, Key, TAG_LEN, XNONCE_LEN,
};
use crate::relay::AccessKey;
use crate::sign::{Signature, VerifyingKey, HYBRID_SIG_LEN};
use crate::wire::{Reader, Writer};

const WRAP_LABEL: &[u8] = b"patina-team-wrap-v1";
const OBJECT_LABEL: &[u8] = b"patina-team-object-v1";
const NAME_LABEL: &[u8] = b"patina-team-name-v1";
const COMMIT_LABEL: &[u8] = b"patina-team-key-commit-v1";
pub(crate) const ENVELOPE_CONTEXT: &[u8] = b"patina-team-envelope-v1";

/// Largest sealed object (nonce, ciphertext and tag) the protocol carries: 100 KiB, so an
/// envelope fits a relay frame (128 KiB). Relays may set a lower limit.
pub const MAX_OBJECT_BYTES: usize = 100 * 1024;
/// Largest plaintext encoding (padding included).
pub const MAX_PLAINTEXT_LEN: usize = MAX_OBJECT_BYTES - XNONCE_LEN - TAG_LEN;
/// Plaintexts are padded to a multiple of this, so sizes show only roughly.
pub const PAD: usize = 256;
/// Longest object name in bytes.
pub const MAX_OBJECT_NAME_LEN: usize = 256;

/// One folder key (32 random bytes), wiped when dropped.
#[derive(Clone)]
pub struct FolderKey(Key);

impl std::fmt::Debug for FolderKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FolderKey(..)")
    }
}

impl FolderKey {
    /// A fresh random key (a new folder or a new epoch).
    pub fn generate() -> Result<Self> {
        Ok(Self(random_array::<32>()?))
    }

    /// The key of stored bytes (keyring or encrypted cache).
    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        Self(Zeroizing::new(*bytes))
    }

    /// The raw bytes (for the keyring or the encrypted cache only).
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn derive(&self, info: &[u8]) -> Key {
        kdf(self.0.as_ref(), info)
    }
}

/// `HKDF-SHA-512(salt = "", ikm, info)` into a 256-bit key.
fn kdf(ikm: &[u8], info: &[u8]) -> Key {
    let prk = hkdf_extract(&[], ikm);
    hkdf_key(prk.as_ref(), info)
}

/// The commitment to the folder key of `epoch`:
/// `SHA3-256("patina-team-key-commit-v1" || relay_fp || folder || u32 epoch || key)` (all
/// fields of fixed length). The entry that starts an epoch carries it (`Action::Folder` for
/// epoch 0, the first `Action::FolderKey` of a later epoch); clients refuse an unwrapped key
/// that does not match, so a manager (or the operator's admin) cannot hand a new reader a
/// different key under the same epoch.
pub fn key_commitment(
    key: &FolderKey,
    relay_fp: &Hash,
    folder: &FolderId,
    epoch: u32,
) -> KeyCommit {
    let mut w = Writer::new();
    w.raw(COMMIT_LABEL)
        .raw(relay_fp)
        .raw(folder)
        .u32(epoch)
        .raw(key.as_bytes());
    let data = Zeroizing::new(w.finish());
    sha3_256(&data)
}

/// Whether `key` matches the commitment `commit` of its epoch (constant time).
pub fn key_matches(
    key: &FolderKey,
    commit: &KeyCommit,
    relay_fp: &Hash,
    folder: &FolderId,
    epoch: u32,
) -> bool {
    ct_eq(&key_commitment(key, relay_fp, folder, epoch), commit)
}

/// Whether `name` is a valid object name: 1..=256 bytes without control or format characters.
fn valid_object_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_OBJECT_NAME_LEN
        && !name.chars().any(|c| c.is_control() || is_format_char(c))
}

fn wrap_info(relay_fp: &Hash, folder: &FolderId, epoch: u32, recipient: &MemberId) -> Vec<u8> {
    let mut w = Writer::new();
    w.raw(WRAP_LABEL)
        .raw(relay_fp)
        .raw(folder)
        .u32(epoch)
        .raw(&recipient.0);
    w.finish()
}

/// Wraps a folder key for one recipient's storage key (the `wrapped` of `Action::FolderKey`).
pub fn wrap_folder_key(
    key: &FolderKey,
    recipient_key: &KemPublicKey,
    relay_fp: &Hash,
    folder: &FolderId,
    epoch: u32,
    recipient: &MemberId,
) -> Result<Vec<u8>> {
    let (ct, ss) = recipient_key.encapsulate()?;
    let info = wrap_info(relay_fp, folder, epoch, recipient);
    let k = kdf(ss.as_ref(), &info);
    let sealed = xseal(&k, &info, key.as_bytes())?;
    let mut out = Vec::with_capacity(KEM_CIPHERTEXT_LEN + sealed.len());
    out.extend_from_slice(ct.as_bytes());
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// Unwraps a folder key with the own storage key; fails on anything not made for exactly this
/// relay, folder, epoch and member.
pub fn unwrap_folder_key(
    wrapped: &[u8],
    storage_key: &KemSecretKey,
    relay_fp: &Hash,
    folder: &FolderId,
    epoch: u32,
    me: &MemberId,
) -> Result<FolderKey> {
    if wrapped.len() != super::types::WRAPPED_KEY_LEN {
        return Err(Error::Decrypt);
    }
    let (ct, sealed) = wrapped.split_at(KEM_CIPHERTEXT_LEN);
    let ss = storage_key.decapsulate(&KemCiphertext::from_bytes(ct)?)?;
    let info = wrap_info(relay_fp, folder, epoch, me);
    let k = kdf(ss.as_ref(), &info);
    let plain = xopen(&k, &info, sealed)?;
    let bytes: &[u8; 32] = plain.as_slice().try_into().map_err(|_| Error::Decrypt)?;
    Ok(FolderKey::from_bytes(bytes))
}

fn name_info(folder: &FolderId, epoch: u32, name_rev: u32) -> Vec<u8> {
    let mut w = Writer::new();
    w.raw(NAME_LABEL).raw(folder).u32(epoch).u32(name_rev);
    w.finish()
}

/// Seals a folder name (at most 64 bytes) with the folder key of `epoch` for the name's
/// revision `name_rev` (`Action::Folder`): always [`SEALED_NAME_LEN`] bytes.
pub fn seal_name(
    key: &FolderKey,
    folder: &FolderId,
    epoch: u32,
    name_rev: u32,
    name: &str,
) -> Result<Vec<u8>> {
    if !super::types::valid_name(name) {
        return Err(Error::Malformed("folder name"));
    }
    let mut padded = Zeroizing::new([0u8; 1 + MAX_NAME_LEN]);
    padded[0] = name.len() as u8;
    padded[1..=name.len()].copy_from_slice(name.as_bytes());
    let info = name_info(folder, epoch, name_rev);
    xseal(&key.derive(&info), &info, padded.as_ref())
}

/// Opens [`seal_name`]; fails on a name sealed for another folder, epoch or revision.
pub fn open_name(
    key: &FolderKey,
    folder: &FolderId,
    epoch: u32,
    name_rev: u32,
    sealed: &[u8],
) -> Result<String> {
    if sealed.len() != SEALED_NAME_LEN {
        return Err(Error::Decrypt);
    }
    let info = name_info(folder, epoch, name_rev);
    let padded = xopen(&key.derive(&info), &info, sealed)?;
    let len = usize::from(padded[0]);
    if len > MAX_NAME_LEN || padded[1 + len..].iter().any(|&b| b != 0) {
        return Err(Error::Malformed("folder name"));
    }
    let name =
        std::str::from_utf8(&padded[1..=len]).map_err(|_| Error::Malformed("folder name"))?;
    if !super::types::valid_name(name) {
        return Err(Error::Malformed("folder name"));
    }
    Ok(name.to_string())
}

/// What an object holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Kind {
    /// A snippet.
    Snippet = 1,
    /// A runbook.
    Runbook = 2,
    /// Anything else.
    Other = 3,
}

/// The plaintext of an object; the name and the body are wiped when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct Plaintext {
    /// What it is.
    pub kind: Kind,
    /// Its name (1..=256 bytes, no control characters).
    pub name: String,
    /// The content.
    pub body: Zeroizing<Vec<u8>>,
}

impl Drop for Plaintext {
    fn drop(&mut self) {
        // The name is plaintext too (the body wipes itself).
        self.name.zeroize();
    }
}

impl std::fmt::Debug for Plaintext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plaintext")
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("body_len", &self.body.len())
            .finish()
    }
}

fn padded_len(len: usize) -> usize {
    len.div_ceil(PAD).max(1) * PAD
}

impl Plaintext {
    /// The canonical encoding: kind, name, body, then zeros up to a multiple of [`PAD`].
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        if !valid_object_name(&self.name) {
            return Err(Error::Malformed("object name"));
        }
        let mut w = Writer::with_capacity(self.body.len() + self.name.len() + PAD + 9);
        w.u8(self.kind as u8).str(&self.name).bytes(&self.body);
        let mut out = Zeroizing::new(w.finish());
        let total = padded_len(out.len());
        if total > MAX_PLAINTEXT_LEN {
            return Err(Error::TooLarge);
        }
        out.resize(total, 0);
        Ok(out)
    }

    /// Strict decoding (the padding must be exactly what [`Plaintext::encode`] adds).
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_PLAINTEXT_LEN {
            return Err(Error::TooLarge);
        }
        let mut r = Reader::new(bytes);
        let kind = match r.u8("kind")? {
            1 => Kind::Snippet,
            2 => Kind::Runbook,
            3 => Kind::Other,
            _ => return Err(Error::Malformed("kind")),
        };
        let name = r.str(MAX_OBJECT_NAME_LEN, "object name")?;
        if !valid_object_name(name) {
            return Err(Error::Malformed("object name"));
        }
        let body = r.bytes(MAX_PLAINTEXT_LEN, "body")?;
        let used = 1 + 4 + name.len() + 4 + body.len();
        let pad = r.rest();
        if used + pad.len() != padded_len(used) || pad.iter().any(|&b| b != 0) {
            return Err(Error::Malformed("padding"));
        }
        Ok(Self {
            kind,
            name: name.to_string(),
            body: Zeroizing::new(body.to_vec()),
        })
    }
}

/// An encrypted object as the relay stores it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    /// The folder.
    pub folder: FolderId,
    /// The object.
    pub object: ObjectId,
    /// Version (1 = first; each write + 1).
    pub version: u64,
    /// Epoch of the folder key.
    pub epoch: u32,
    /// The writer.
    pub writer: MemberId,
    /// nonce || ciphertext || tag (at most [`MAX_OBJECT_BYTES`]).
    pub sealed: Vec<u8>,
    /// The writer's signature (access key) over everything above and the relay.
    pub writer_sig: Signature,
}

fn object_aad(
    folder: &FolderId,
    object: &ObjectId,
    version: u64,
    epoch: u32,
    writer: &MemberId,
) -> Vec<u8> {
    let mut w = Writer::new();
    w.raw(folder)
        .raw(object)
        .u64(version)
        .u32(epoch)
        .raw(&writer.0);
    w.finish()
}

fn object_info(folder: &FolderId, object: &ObjectId) -> Vec<u8> {
    let mut w = Writer::new();
    w.raw(OBJECT_LABEL).raw(folder).raw(object);
    w.finish()
}

impl Envelope {
    /// Encrypts and signs an object with the writer's access key.
    #[allow(
        clippy::too_many_arguments,
        reason = "every field of the envelope is an input"
    )]
    pub fn seal(
        access_key: &AccessKey,
        key: &FolderKey,
        relay_fp: &Hash,
        folder: FolderId,
        object: ObjectId,
        version: u64,
        epoch: u32,
        plaintext: &Plaintext,
    ) -> Result<Self> {
        let writer = MemberId(access_key.verifier());
        let encoded = plaintext.encode()?;
        let aad = object_aad(&folder, &object, version, epoch, &writer);
        let sealed = xseal(&key.derive(&object_info(&folder, &object)), &aad, &encoded)?;
        let mut env = Self {
            folder,
            object,
            version,
            epoch,
            writer,
            sealed,
            writer_sig: Signature::from_bytes(&[0; HYBRID_SIG_LEN])?,
        };
        env.writer_sig = sign_with_access(access_key, ENVELOPE_CONTEXT, &env.signed(relay_fp))?;
        Ok(env)
    }

    pub(crate) fn signed(&self, relay_fp: &Hash) -> Vec<u8> {
        let mut w = Writer::new();
        w.raw(relay_fp)
            .raw(&self.folder)
            .raw(&self.object)
            .u64(self.version)
            .u32(self.epoch)
            .raw(&self.writer.0)
            .bytes(&self.sealed);
        w.finish()
    }

    /// Checks the writer's signature with its public access key (`State::member_key`), which
    /// must belong to `writer`.
    pub fn verify(&self, writer_key: &VerifyingKey, relay_fp: &Hash) -> Result<()> {
        if MemberId::of(writer_key) != self.writer {
            return Err(Error::BadSignature);
        }
        writer_key.verify(ENVELOPE_CONTEXT, &self.signed(relay_fp), &self.writer_sig)
    }

    /// Checks the signature, then decrypts with the folder key of the envelope's epoch.
    pub fn open(
        &self,
        key: &FolderKey,
        writer_key: &VerifyingKey,
        relay_fp: &Hash,
    ) -> Result<Plaintext> {
        self.verify(writer_key, relay_fp)?;
        let aad = object_aad(
            &self.folder,
            &self.object,
            self.version,
            self.epoch,
            &self.writer,
        );
        let plain = xopen(
            &key.derive(&object_info(&self.folder, &self.object)),
            &aad,
            &self.sealed,
        )?;
        Plaintext::decode(&plain)
    }

    /// The size the relay counts (the sealed bytes).
    pub fn size(&self) -> usize {
        self.sealed.len()
    }

    /// The canonical encoding.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_capacity(self.sealed.len() + HYBRID_SIG_LEN + 96);
        self.write(&mut w);
        w.finish()
    }

    pub(crate) fn write(&self, w: &mut Writer) {
        w.raw(&self.folder)
            .raw(&self.object)
            .u64(self.version)
            .u32(self.epoch)
            .raw(&self.writer.0)
            .bytes(&self.sealed)
            .raw(self.writer_sig.as_bytes());
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self> {
        let folder = r.array::<16>("folder")?;
        let object = r.array::<16>("object")?;
        let version = r.u64("version")?;
        let epoch = r.u32("epoch")?;
        let writer = MemberId(r.array::<32>("writer")?);
        let sealed = r.bytes(MAX_OBJECT_BYTES, "sealed object")?;
        if sealed.len() < XNONCE_LEN + TAG_LEN {
            return Err(Error::Malformed("sealed object"));
        }
        Ok(Self {
            folder,
            object,
            version,
            epoch,
            writer,
            sealed: sealed.to_vec(),
            writer_sig: Signature::from_bytes(r.raw(HYBRID_SIG_LEN, "writer signature")?)?,
        })
    }

    /// Strict decoding.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes);
        let e = Self::read(&mut r)?;
        r.finish("envelope")?;
        Ok(e)
    }
}
