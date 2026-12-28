//! Pairing two devices: a one-time code (typed, or scanned as a QR code), CPace to confirm
//! it, a hybrid post-quantum KEM for the keys, signed identities, and a short authentication
//! string (SAS) the users compare before the pairing is stored.
//!
//! Roles: the **responder** shows the code ([`PairingInvite`]); the **initiator** enters or
//! scans it.
//!
//! ```text
//! P1  I -> R : suites, index_I, sid, ek (ephemeral hybrid KEM key), Ya (CPace share),
//!             c = SHA3-256(label || N_I) (commitment to the initiator's SAS nonce)
//! P2  R -> I : index_R, ct = Encaps(ek), Yb, AEAD_r2i(identity_R, sig_R(th2))
//! P3  I -> R : AEAD_i2r(identity_I, sig_I(th3), N_I)
//! ```
//!
//! - `th2 = SHA-512(label || P1 body || index_R || ct || Yb)`; the keys are
//!   `HKDF-SHA-512(salt = th2, ikm = ss_KEM || ISK_CPace)`. CPace only confirms the code: a
//!   wrong code gives another `ISK`, so P2 does not decrypt and the pairing fails; the
//!   confidentiality rests on the hybrid KEM as well, so it stays post-quantum.
//! - Each side signs the transcript hash with its device key (proof of possession of the key
//!   in its identity) and sends its identity encrypted.
//! - CPace allows one guess per run, and an invite is used for exactly one run: an attacker who
//!   guesses wrong burns the code. A wrong code reveals nothing about the right one.
//! - A QR invite also carries the responder's fingerprint; the initiator refuses any other
//!   responder, so a leaked QR code cannot be raced by a third device.
//! - The SAS (8 digits) is `Expand(prk, "sas" || th3 || N_I)`: equal digits on both screens
//!   mean both devices hold the same keys and saw the same messages. Commit, then reveal
//!   (Vaudenay's SAS-MCA, CRYPTO 2005; as ZRTP's hash commitment): the initiator commits to
//!   `N_I` in P1 and reveals it in P3, so neither side can pick its share of the SAS after
//!   seeing the other's (a man in the middle could otherwise vary its last message until the
//!   SAS of its two pairings matched). The responder's share, P2, goes out before `N_I` is known.
//! - The [`PairingRecord`] holds the peer's identity and the 256-bit pair secret that every
//!   later handshake mixes in.

use std::fmt;

use zeroize::Zeroizing;

use crate::codec::{base32_decode, base32_encode, group};
use crate::cpace::CPace;
use crate::error::{Error, Result};
use crate::frame::{build, split, FrameKind};
use crate::handshake::PairSecret;
use crate::identity::{DeviceIdentity, Fingerprint, PublicIdentity, PUBLIC_IDENTITY_LEN};
use crate::kem::{KemCiphertext, KemPublicKey, KemSecretKey, KEM_CIPHERTEXT_LEN, KEM_PUBLIC_LEN};
use crate::primitives::{
    ct_eq, hkdf_expand, hkdf_extract, hkdf_key, open, random_array, seal, sha3_256, sha512_parts,
    Key, HASH_LEN, TAG_LEN,
};
use crate::relay::{AddressKey, RelayAddress};
use crate::sign::{Signature, HYBRID_SIG_LEN};
use crate::suite::{negotiate, Suite, PROTOCOL_VERSION, SUPPORTED_SUITES};
use crate::wire::{Reader, Writer};

const TRANSCRIPT_LABEL: &[u8] = b"patina-link pairing v1";
const SIG_CONTEXT: &[u8] = b"patina-link pairing signature v1";
const COMMIT_LABEL: &[u8] = b"patina-link pairing commit v1";
const NONCE_LEN: usize = 32;
const QR_PREFIX: &str = "PATINA-PAIR1:";
const SHORT_SECRET_BITS: u32 = 40;
const SHORT_RENDEZVOUS_BITS: u32 = 20;
const QR_SECRET_LEN: usize = 32;
const MAX_RELAY_HINT: usize = 255;
const MAX_SUITES: usize = 16;

/// A one-time pairing invite: where to meet (a rendezvous address at a relay, or on the direct
/// path) and the secret code.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingInvite {
    /// The responder's temporary address for this pairing.
    pub rendezvous: RelayAddress,
    /// The key that owns [`PairingInvite::rendezvous`] (see [`PairingInvite::rendezvous_key`]).
    rendezvous_key: Option<AddressKey>,
    secret: Zeroizing<Vec<u8>>,
    short: Zeroizing<Option<u64>>,
    /// The responder's fingerprint (QR invites only).
    pub responder: Option<Fingerprint>,
    /// Free text naming the relay to meet at (QR invites only; not authenticated, just a hint).
    pub relay_hint: Option<String>,
}

impl fmt::Debug for PairingInvite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PairingInvite(at {:?})", self.rendezvous)
    }
}

/// The rendezvous key of a typed invite: derived from the 20-bit rendezvous id alone (never
/// from the secret), so both sides know it and the address reveals nothing about the secret.
fn short_rendezvous(id: u64) -> AddressKey {
    let mut input = b"patina-link pairing rendezvous key v1".to_vec();
    input.extend_from_slice(&id.to_be_bytes());
    AddressKey::from_bytes(&sha3_256(&input))
}

impl PairingInvite {
    /// A typed invite: 12 characters (`ABCD-EFGH-JKMN`), of which the first 4 name the
    /// rendezvous and the other 8 are a 40-bit secret.
    pub fn new_short() -> Result<Self> {
        let r = random_array::<8>()?;
        let bits = u64::from_be_bytes(*r) >> (64 - SHORT_RENDEZVOUS_BITS - SHORT_SECRET_BITS);
        Ok(Self::from_short_bits(bits))
    }

    fn from_short_bits(bits: u64) -> Self {
        let id = bits >> SHORT_SECRET_BITS;
        let secret = bits & ((1 << SHORT_SECRET_BITS) - 1);
        let key = short_rendezvous(id);
        Self {
            rendezvous: key.address(),
            rendezvous_key: Some(key),
            secret: Zeroizing::new(secret.to_be_bytes()[3..].to_vec()),
            short: Zeroizing::new(Some(bits)),
            responder: None,
            relay_hint: None,
        }
    }

    /// A QR invite: a random rendezvous address, a 256-bit secret and the responder's
    /// fingerprint.
    pub fn new_qr(responder: Fingerprint, relay_hint: Option<String>) -> Result<Self> {
        if relay_hint
            .as_ref()
            .is_some_and(|h| h.len() > MAX_RELAY_HINT)
        {
            return Err(Error::TooLarge);
        }
        let key = AddressKey::generate()?;
        Ok(Self {
            rendezvous: key.address(),
            rendezvous_key: Some(key),
            secret: Zeroizing::new(random_array::<QR_SECRET_LEN>()?.to_vec()),
            short: Zeroizing::new(None),
            responder: Some(responder),
            relay_hint,
        })
    }

    /// The key the responder registers [`PairingInvite::rendezvous`] with at a relay (see
    /// [`AddressKey::register`]). A typed invite derives it from its rendezvous id, so both
    /// sides have it; a QR invite has a random one that only the device that made the invite
    /// knows (`None` after parsing a QR code).
    pub fn rendezvous_key(&self) -> Option<&AddressKey> {
        self.rendezvous_key.as_ref()
    }

    /// The typed form (`None` for QR invites).
    pub fn short_code(&self) -> Option<Zeroizing<String>> {
        let bits = (*self.short)?;
        // 60 bits = 12 base32 characters: encode the 64-bit value shifted to the top and keep 12.
        let s = Zeroizing::new(base32_encode(&(bits << 4).to_be_bytes()));
        Some(Zeroizing::new(group(&s[..12], 4)))
    }

    /// The QR form: `PATINA-PAIR1:` and base32 of rendezvous, secret, fingerprint and hint.
    pub fn qr_payload(&self) -> Zeroizing<String> {
        let hint = self.relay_hint.as_deref().unwrap_or("");
        // Exactly sized buffers: a reallocation would leave an unwiped copy of the secret.
        let mut w = Writer::with_capacity(16 + 4 + self.secret.len() + 1 + 32 + 4 + hint.len());
        w.raw(&self.rendezvous.0).bytes(&self.secret);
        match &self.responder {
            Some(fp) => w.u8(1).raw(&fp.0),
            None => w.u8(0),
        };
        w.str(hint);
        let bytes = Zeroizing::new(w.finish());
        let encoded = Zeroizing::new(base32_encode(&bytes));
        let mut out = Zeroizing::new(String::with_capacity(QR_PREFIX.len() + encoded.len()));
        out.push_str(QR_PREFIX);
        out.push_str(&encoded);
        out
    }

    /// Parses either form.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if let Some(rest) = text
            .get(..QR_PREFIX.len())
            .filter(|p| p.eq_ignore_ascii_case(QR_PREFIX))
            .map(|_| &text[QR_PREFIX.len()..])
        {
            // The length is not known in advance: decode greedily.
            let clean = code_chars(rest);
            let len = clean.len() * 5 / 8;
            let bytes =
                Zeroizing::new(base32_decode(&clean, len).ok_or(Error::Malformed("pairing code"))?);
            let mut r = Reader::new(&bytes);
            let rendezvous = RelayAddress(r.array("rendezvous")?);
            let secret = r.bytes(64, "secret")?;
            // At least the 40 bits of a typed code (a typed invite may be shown as a QR code too).
            if secret.len() < 5 {
                return Err(Error::Malformed("secret"));
            }
            let secret = Zeroizing::new(secret.to_vec());
            let responder = match r.u8("fingerprint flag")? {
                0 => None,
                1 => Some(Fingerprint(r.array("fingerprint")?)),
                _ => return Err(Error::Malformed("fingerprint flag")),
            };
            let hint = r.str(MAX_RELAY_HINT, "relay hint")?;
            r.finish("pairing code")?;
            return Ok(Self {
                rendezvous,
                rendezvous_key: None,
                secret,
                short: Zeroizing::new(None),
                responder,
                relay_hint: (!hint.is_empty()).then(|| hint.to_string()),
            });
        }
        let clean = code_chars(text);
        if clean.len() != 12 {
            return Err(Error::Malformed("pairing code"));
        }
        // 12 characters of 5 bits: the 60 bits of rendezvous id and secret.
        let mut bits: u64 = 0;
        for c in clean.chars() {
            bits = (bits << 5)
                | u64::from(crate::codec::value(c).ok_or(Error::Malformed("pairing code"))?);
        }
        Ok(Self::from_short_bits(bits))
    }

    fn channel_id(&self) -> Vec<u8> {
        let mut ci = TRANSCRIPT_LABEL.to_vec();
        ci.extend_from_slice(&self.rendezvous.0);
        ci
    }
}

/// The characters of a code without hyphens and white space, in one buffer that is wiped.
fn code_chars(text: &str) -> Zeroizing<String> {
    let mut clean = Zeroizing::new(String::with_capacity(text.len()));
    clean.extend(text.chars().filter(|c| *c != '-' && !c.is_whitespace()));
    clean
}

/// The short authentication string both users compare: 8 decimal digits.
#[derive(Clone, PartialEq, Eq)]
pub struct Sas(String);

/// The initiator's commitment to its SAS nonce: `SHA3-256(label || nonce)`.
fn commitment(nonce: &[u8; NONCE_LEN]) -> [u8; 32] {
    sha3_256(&[COMMIT_LABEL, nonce].concat())
}

impl Sas {
    /// `Expand(prk, "sas" || th3 || nonce_I, 8)`: everything in it is fixed before the
    /// initiator reveals its nonce, and the nonce was committed to before P2 (see the module).
    fn derive(prk: &[u8], th3: &[u8; HASH_LEN], nonce: &[u8; NONCE_LEN]) -> Self {
        let mut info = b"sas".to_vec();
        info.extend_from_slice(th3);
        info.extend_from_slice(nonce);
        let mut out = [0u8; 8];
        hkdf_expand(prk, &info, &mut out);
        let n = u64::from_be_bytes(out) % 100_000_000;
        Self(format!("{:04} {:04}", n / 10_000, n % 10_000))
    }

    /// The digits as shown: `1234 5678`.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sas {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Sas {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sas({})", self.0)
    }
}

/// The result of a pairing, to store once the users confirmed that the SAS matches.
#[derive(Clone, Debug)]
pub struct PairingRecord {
    /// The peer's verified identity.
    pub peer: PublicIdentity,
    /// The pair secret for every later handshake (keyring only).
    pub secret: PairSecret,
    /// The SAS to compare.
    pub sas: Sas,
}

struct Keys {
    prk: Zeroizing<[u8; HASH_LEN]>,
    i2r: Key,
    r2i: Key,
}

fn derive_keys(th2: &[u8; HASH_LEN], kem_ss: &[u8], isk: &[u8]) -> Keys {
    let mut ikm = Zeroizing::new(Vec::with_capacity(kem_ss.len() + isk.len()));
    ikm.extend_from_slice(kem_ss);
    ikm.extend_from_slice(isk);
    let prk = hkdf_extract(th2, &ikm);
    let i2r = hkdf_key(prk.as_ref(), b"pairing i2r");
    let r2i = hkdf_key(prk.as_ref(), b"pairing r2i");
    Keys { prk, i2r, r2i }
}

/// `AEAD(identity || sig(th) || trailer)`; the trailer is the initiator's revealed nonce in P3
/// and empty in P2.
fn sealed_identity(
    me: &DeviceIdentity,
    th: &[u8; HASH_LEN],
    key: &Key,
    aad: &[u8],
    trailer: &[u8],
) -> Result<Vec<u8>> {
    let sig = me.sign(SIG_CONTEXT, th)?;
    let mut w = Writer::with_capacity(PUBLIC_IDENTITY_LEN + HYBRID_SIG_LEN + trailer.len());
    w.raw(&me.public().to_bytes())
        .raw(sig.as_bytes())
        .raw(trailer);
    seal(key, 0, aad, &w.finish())
}

/// Opens [`sealed_identity`] with a trailer of `N` bytes.
fn open_identity<const N: usize>(
    sealed: &[u8],
    th: &[u8; HASH_LEN],
    key: &Key,
    aad: &[u8],
) -> Result<(PublicIdentity, Zeroizing<[u8; N]>)> {
    let plain = open(key, 0, aad, sealed)?;
    let mut r = Reader::new(&plain);
    let id = PublicIdentity::from_bytes(r.raw(PUBLIC_IDENTITY_LEN, "identity")?)?;
    let sig = Signature::from_bytes(r.raw(HYBRID_SIG_LEN, "signature")?)?;
    let trailer = Zeroizing::new(r.array::<N>("nonce")?);
    r.finish("pairing identity")?;
    id.verify()?;
    id.device.signing_key.verify(SIG_CONTEXT, th, &sig)?;
    Ok((id, trailer))
}

fn finish_record(
    keys: &Keys,
    th3: &[u8; HASH_LEN],
    sealed3: &[u8],
    nonce: &[u8; NONCE_LEN],
    peer: PublicIdentity,
) -> PairingRecord {
    let th_final = sha512_parts(&[th3, sealed3]);
    let mut info = b"pair secret".to_vec();
    info.extend_from_slice(&th_final);
    let mut secret = Zeroizing::new([0u8; 32]);
    hkdf_expand(keys.prk.as_ref(), &info, secret.as_mut());
    PairingRecord {
        peer,
        secret: PairSecret(secret),
        sas: Sas::derive(keys.prk.as_ref(), th3, nonce),
    }
}

/// The device that entered or scanned the code.
pub struct PairingInitiator {
    invite: PairingInvite,
    cpace: CPace,
    kem: KemSecretKey,
    nonce: Zeroizing<[u8; NONCE_LEN]>,
    p1_body: Vec<u8>,
    local_index: u32,
}

impl fmt::Debug for PairingInitiator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PairingInitiator({:?})", self.invite)
    }
}

/// The initiator after P2: the record and the last message.
#[derive(Debug)]
pub struct PairingInitiatorDone {
    /// The pairing result (compare the SAS before storing it).
    pub record: PairingRecord,
    /// P3 – send it.
    pub finish: Vec<u8>,
}

fn random_index() -> Result<u32> {
    loop {
        let i = u32::from_be_bytes(*random_array::<4>()?);
        if i != 0 {
            return Ok(i);
        }
    }
}

impl PairingInitiator {
    /// Starts pairing with the code the user entered; returns the state and P1 (send it to
    /// the invite's rendezvous address).
    pub fn start(invite: PairingInvite) -> Result<(Self, Vec<u8>)> {
        let sid = random_array::<16>()?;
        let cpace = CPace::start(&invite.secret, &invite.channel_id(), sid.as_ref())?;
        let kem = KemSecretKey::generate()?;
        let nonce = random_array::<NONCE_LEN>()?;
        let local_index = random_index()?;
        let mut w = Writer::new();
        w.u8(SUPPORTED_SUITES.len() as u8);
        for s in SUPPORTED_SUITES {
            w.u16(s.id());
        }
        w.u32(local_index)
            .raw(sid.as_ref())
            .raw(kem.public_key().as_bytes())
            .raw(cpace.share())
            .raw(&commitment(&nonce));
        let p1_body = w.finish();
        let frame = build(FrameKind::PairingInit, 0, &p1_body)?;
        Ok((
            Self {
                invite,
                cpace,
                kem,
                nonce,
                p1_body,
                local_index,
            },
            frame,
        ))
    }

    /// Our session index (the `receiver` of P2).
    pub fn local_index(&self) -> u32 {
        self.local_index
    }

    /// Reads P2. A wrong code fails here with [`Error::Decrypt`].
    pub fn read_response(self, me: &DeviceIdentity, frame: &[u8]) -> Result<PairingInitiatorDone> {
        let (header, body) = split(frame, FrameKind::PairingResponse)?;
        if header.receiver != self.local_index {
            return Err(Error::UnknownPeer);
        }
        let mut r = Reader::new(body);
        let remote_index = r.u32("index")?;
        let ct = r.raw(KEM_CIPHERTEXT_LEN, "ciphertext")?;
        let yb: [u8; 32] = r.array("share")?;
        let sealed2 = r.rest();
        let th2 = sha512_parts(&[
            TRANSCRIPT_LABEL,
            &[PROTOCOL_VERSION],
            &self.p1_body,
            &remote_index.to_be_bytes(),
            ct,
            &yb,
        ]);
        let ss = self.kem.decapsulate(&KemCiphertext::from_bytes(ct)?)?;
        let isk = self.cpace.finish(&yb, true, b"", b"")?;
        let keys = derive_keys(&th2, ss.as_ref(), isk.as_ref());
        let (peer, _) = open_identity::<0>(sealed2, &th2, &keys.r2i, &header.encode())?;
        if let Some(expected) = &self.invite.responder {
            if !expected.ct_eq(&peer.fingerprint()) {
                return Err(Error::UnknownPeer);
            }
        }
        if peer.root == me.public().root {
            return Err(Error::UnknownPeer);
        }
        let th3 = sha512_parts(&[&th2, sealed2]);
        let header3 = crate::frame::FrameHeader {
            kind: FrameKind::PairingFinish,
            receiver: remote_index,
        };
        // P3 reveals the nonce committed to in P1.
        let sealed3 = sealed_identity(me, &th3, &keys.i2r, &header3.encode(), &*self.nonce)?;
        let record = finish_record(&keys, &th3, &sealed3, &self.nonce, peer);
        let finish = build(FrameKind::PairingFinish, remote_index, &sealed3)?;
        Ok(PairingInitiatorDone { record, finish })
    }
}

/// The device that showed the code. One invite serves exactly one attempt.
pub struct PairingResponder {
    invite: PairingInvite,
}

/// The responder after P1, waiting for P3.
pub struct PairingResponderWait {
    keys: Keys,
    th3: [u8; HASH_LEN],
    commitment: [u8; 32],
    local_index: u32,
    initiator_index: u32,
}

impl fmt::Debug for PairingResponder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PairingResponder({:?})", self.invite)
    }
}

impl fmt::Debug for PairingResponderWait {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PairingResponderWait({})", self.local_index)
    }
}

impl PairingResponder {
    /// Waits for the initiator of this invite.
    pub fn new(invite: PairingInvite) -> Self {
        Self { invite }
    }

    /// The invite (to show its code).
    pub fn invite(&self) -> &PairingInvite {
        &self.invite
    }

    /// Reads P1 and answers with P2. Consumes the invite: whatever happens, the code is used
    /// up (one guess per code).
    pub fn accept(
        self,
        me: &DeviceIdentity,
        frame: &[u8],
    ) -> Result<(PairingResponderWait, Vec<u8>)> {
        let (_, body) = split(frame, FrameKind::PairingInit)?;
        let mut r = Reader::new(body);
        let n = r.u8("suite count")? as usize;
        if n == 0 || n > MAX_SUITES {
            return Err(Error::Downgrade);
        }
        let mut offered = Vec::with_capacity(n);
        for _ in 0..n {
            offered.push(r.u16("suite")?);
        }
        let _suite: Suite = negotiate(&offered)?;
        let initiator_index = r.u32("index")?;
        if initiator_index == 0 {
            return Err(Error::Malformed("index"));
        }
        let sid: [u8; 16] = r.array("sid")?;
        let ek = KemPublicKey::from_bytes(r.raw(KEM_PUBLIC_LEN, "kem key")?)?;
        let ya: [u8; 32] = r.array("share")?;
        let commitment: [u8; 32] = r.array("commitment")?;
        r.finish("pairing init")?;

        let cpace = CPace::start(&self.invite.secret, &self.invite.channel_id(), &sid)?;
        let yb = *cpace.share();
        let isk = cpace.finish(&ya, false, b"", b"")?;
        let (ct, ss) = ek.encapsulate()?;
        let local_index = random_index()?;
        let th2 = sha512_parts(&[
            TRANSCRIPT_LABEL,
            &[PROTOCOL_VERSION],
            body,
            &local_index.to_be_bytes(),
            ct.as_bytes(),
            &yb,
        ]);
        let keys = derive_keys(&th2, ss.as_ref(), isk.as_ref());
        let header2 = crate::frame::FrameHeader {
            kind: FrameKind::PairingResponse,
            receiver: initiator_index,
        };
        let sealed2 = sealed_identity(me, &th2, &keys.r2i, &header2.encode(), &[])?;
        let th3 = sha512_parts(&[&th2, &sealed2]);
        let mut w = Writer::with_capacity(4 + KEM_CIPHERTEXT_LEN + 32 + sealed2.len());
        w.u32(local_index).raw(ct.as_bytes()).raw(&yb).raw(&sealed2);
        let frame = build(FrameKind::PairingResponse, initiator_index, &w.finish())?;
        Ok((
            PairingResponderWait {
                keys,
                th3,
                commitment,
                local_index,
                initiator_index,
            },
            frame,
        ))
    }
}

impl PairingResponderWait {
    /// Our session index (the `receiver` of P3).
    pub fn local_index(&self) -> u32 {
        self.local_index
    }

    /// The initiator's index.
    pub fn initiator_index(&self) -> u32 {
        self.initiator_index
    }

    /// Reads P3: the record to confirm with the SAS.
    pub fn finish(self, me: &DeviceIdentity, frame: &[u8]) -> Result<PairingRecord> {
        let (header, sealed3) = split(frame, FrameKind::PairingFinish)?;
        if header.receiver != self.local_index {
            return Err(Error::UnknownPeer);
        }
        if sealed3.len() < TAG_LEN {
            return Err(Error::Decrypt);
        }
        let (peer, nonce) =
            open_identity::<NONCE_LEN>(sealed3, &self.th3, &self.keys.i2r, &header.encode())?;
        // The revealed nonce must be the one committed to in P1.
        if !ct_eq(&commitment(&nonce), &self.commitment) {
            return Err(Error::Decrypt);
        }
        if peer.root == me.public().root {
            return Err(Error::UnknownPeer);
        }
        Ok(finish_record(&self.keys, &self.th3, sealed3, &nonce, peer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{FrameHeader, HEADER_LEN};
    use crate::identity::tests::{alice, bob};

    /// A second responder state, as if the same P1 had been answered twice (tests only).
    fn duplicate(w: &PairingResponderWait) -> PairingResponderWait {
        PairingResponderWait {
            keys: Keys {
                prk: w.keys.prk.clone(),
                i2r: w.keys.i2r.clone(),
                r2i: w.keys.r2i.clone(),
            },
            th3: w.th3,
            commitment: w.commitment,
            local_index: w.local_index,
            initiator_index: w.initiator_index,
        }
    }

    /// A man in the middle who knows the code is the initiator towards the real responder and
    /// sends P3 last: it must not be able to vary P3 (here: a fresh signature, same content)
    /// until the SAS matches the one of its other leg. The SAS is fixed before P3.
    #[test]
    fn the_last_message_cannot_grind_the_sas() {
        let invite = PairingInvite::new_short().unwrap();
        let code = invite.short_code().unwrap();
        let (init, p1) = PairingInitiator::start(PairingInvite::parse(&code).unwrap()).unwrap();
        let (wait, p2) = PairingResponder::new(invite).accept(bob(), &p1).unwrap();
        let done = init.read_response(alice(), &p2).unwrap();
        let header = FrameHeader::peek(&done.finish).unwrap().encode();
        let plain = open(&wait.keys.i2r, 0, &header, &done.finish[HEADER_LEN..]).unwrap();
        let mut other = plain.to_vec();
        let sig = alice().sign(SIG_CONTEXT, &wait.th3).unwrap();
        other[PUBLIC_IDENTITY_LEN..PUBLIC_IDENTITY_LEN + HYBRID_SIG_LEN]
            .copy_from_slice(sig.as_bytes());
        assert_ne!(other, plain.to_vec(), "ML-DSA signs hedged");
        let receiver = wait.local_index;
        let sealed = seal(&wait.keys.i2r, 0, &header, &other).unwrap();
        let ground = build(FrameKind::PairingFinish, receiver, &sealed).unwrap();
        let second = duplicate(&wait);
        let first = wait.finish(bob(), &done.finish).unwrap();
        let other = second.finish(bob(), &ground).unwrap();
        assert_eq!(first.sas, done.record.sas);
        assert_eq!(other.sas, first.sas, "the SAS depends on the bytes of P3");
    }

    /// P3 must reveal the nonce committed to in P1; another nonce (which would let the
    /// initiator choose its SAS contribution after P2) is refused, and P1 needs the commitment.
    #[test]
    fn the_revealed_nonce_must_match_the_commitment() {
        let invite = PairingInvite::new_short().unwrap();
        let code = invite.short_code().unwrap();
        let (init, p1) = PairingInitiator::start(PairingInvite::parse(&code).unwrap()).unwrap();
        let without = &p1[..p1.len() - 32];
        assert!(PairingResponder::new(invite.clone())
            .accept(bob(), without)
            .is_err());
        let (wait, p2) = PairingResponder::new(invite).accept(bob(), &p1).unwrap();
        let done = init.read_response(alice(), &p2).unwrap();
        let header = FrameHeader::peek(&done.finish).unwrap().encode();
        let mut plain = open(&wait.keys.i2r, 0, &header, &done.finish[HEADER_LEN..])
            .unwrap()
            .to_vec();
        let last = plain.len() - 1;
        plain[last] ^= 1;
        let sealed = seal(&wait.keys.i2r, 0, &header, &plain).unwrap();
        let forged = build(FrameKind::PairingFinish, wait.local_index, &sealed).unwrap();
        let second = duplicate(&wait);
        assert_eq!(wait.finish(bob(), &forged).unwrap_err(), Error::Decrypt);
        assert!(second.finish(bob(), &done.finish).is_ok());
    }

    /// The copies of a pairing code wipe themselves: the stored typed code, and the QR text is
    /// built in one exactly sized buffer (no reallocation leaves a copy of the secret behind).
    #[test]
    fn code_copies_are_wiped() {
        fn wipes<T: zeroize::ZeroizeOnDrop>(_: &T) {}
        let typed = PairingInvite::new_short().unwrap();
        wipes(&typed.short);
        wipes(&typed.secret);
        let code = typed.short_code().unwrap();
        assert_eq!(code.capacity(), code.len());
        let qr = PairingInvite::new_qr(Fingerprint([1; 32]), Some("relay".into()))
            .unwrap()
            .qr_payload();
        assert_eq!(qr.capacity(), qr.len());
    }
}
