//! The handshake between two paired devices: **pqIKpsk1 with key confirmation**, the IK
//! pattern of PQNoise (Angel, Dowling, Hülsing, Schwabe, Weber: "Post Quantum Noise", ACM CCS
//! 2022) instantiated with the hybrid KEM of [`crate::kem`], plus the pre-shared pair secret
//! of the pairing (Noise `psk1` modifier) and a third message for key confirmation.
//!
//! ```text
//! pre-message:  <- s                        (the initiator knows the responder's static KEM
//!                                            key from pairing / the last handshake)
//! message 1:    -> e, skem, s, psk, payload (payload: timestamp)
//! message 2:    <- ekem, skem, payload      (payload: responder identity)
//! message 3:    -> payload                  (key confirmation)
//! ```
//!
//! - `e`: the initiator's ephemeral KEM key, sent in clear and hashed.
//! - `skem` (message 1): the initiator encapsulates to the responder's static KEM key; only the
//!   real responder can derive the keys of everything that follows (responder authentication),
//!   and the initiator's identity `s` is encrypted under it: a passive or active attacker
//!   never sees who connects (identity hiding; post-quantum).
//! - `ekem`: the responder encapsulates to `e` – forward secrecy: once both forget `e`, a
//!   later theft of the static keys does not reveal the session.
//! - `skem` (message 2): the responder encapsulates to the initiator's static KEM key
//!   (initiator authentication); this ciphertext travels encrypted.
//! - `psk` (Noise `psk1`): the 256-bit pair secret from the pairing is mixed in right after the
//!   initiator's identity, so the timestamp and everything after it depend on it: nobody without
//!   the pair secret can produce an accepted message 1, and even a break of every KEM does not
//!   open a session without it.
//! - Message 3 proves to the responder that the initiator completed the handshake (and holds
//!   its static key) before the responder trusts it, e.g. before it asks its user.
//!
//! **Transcript and downgrade**: the prologue hashes the protocol version and the initiator's
//! whole list of offered suites; the responder's choice is hashed in message 2. Every
//! encryption uses the transcript hash as associated data, so changing the version or the list
//! breaks the next decryption. Offers without an acceptable suite are refused.
//!
//! **Unknown devices**: the responder decrypts message 1; if the sender is not paired (or
//! anything else fails: a downgrade, a malformed message), [`Responder::accept`] returns an
//! error and the responder must not answer at all.
//!
//! **Replay**: message 1 carries a timestamp (nanoseconds since the Unix epoch, chosen by the
//! initiator), authenticated by the pair secret; the responder refuses any timestamp not above
//! the last one it accepted from that peer and stores the new one *before* it answers (as
//! WireGuard does with TAI64N), so a recorded message 1 gets no second answer, whether its
//! handshake finished or not. A retry is a new handshake with a new, larger timestamp.

use std::time::Instant;

use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::frame::{build, split, FrameKind};
use crate::identity::{DeviceIdentity, Fingerprint, PublicIdentity, PUBLIC_IDENTITY_LEN};
use crate::kem::{KemCiphertext, KemPublicKey, KemSecretKey, KEM_CIPHERTEXT_LEN, KEM_PUBLIC_LEN};
use crate::primitives::{random_array, TAG_LEN};
use crate::session::{Role, Session};
use crate::suite::{negotiate, Suite, PROTOCOL_VERSION, SUPPORTED_SUITES};
use crate::symmetric::Symmetric;
use crate::wire::{Reader, Writer};

const PROTOCOL_NAME: &[u8] =
    b"PatinaLink1_pqIKpsk1confirm_MLKEM1024FrodoKEM1344X25519_ChaChaPoly_SHA512";
const MAX_OFFERED_SUITES: usize = 16;
const CONFIRM: &[u8] = b"patina-link confirm";

/// The 256-bit secret two devices share after pairing; mixed into every handshake.
#[derive(Clone)]
pub struct PairSecret(pub(crate) Zeroizing<[u8; 32]>);

impl PairSecret {
    /// The secret of stored bytes (from the keyring).
    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        Self(Zeroizing::new(*bytes))
    }

    /// The bytes, for the keyring only.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for PairSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairSecret(..)")
    }
}

/// What the responder knows about a paired device (returned by its lookup).
#[derive(Clone, Debug)]
pub struct KnownPeer {
    /// The pinned identity (latest seen).
    pub identity: PublicIdentity,
    /// The pair secret.
    pub secret: PairSecret,
    /// The highest handshake timestamp accepted from this peer so far (0 if none).
    pub last_timestamp: u64,
}

fn random_index() -> Result<u32> {
    loop {
        let r = random_array::<4>()?;
        let i = u32::from_be_bytes(*r);
        if i != 0 {
            return Ok(i);
        }
    }
}

fn prologue(sym: &mut Symmetric, offered: &[u16]) {
    let mut w = Writer::new();
    w.u8(PROTOCOL_VERSION).u8(offered.len() as u8);
    for s in offered {
        w.u16(*s);
    }
    sym.mix_hash(&w.finish());
}

/// The initiator after sending message 1.
pub struct Initiator {
    sym: Symmetric,
    e: KemSecretKey,
    s: KemSecretKey,
    peer: PublicIdentity,
    local_index: u32,
    offered: Vec<u16>,
}

impl std::fmt::Debug for Initiator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Initiator(to {:?})", self.peer.fingerprint())
    }
}

/// What the initiator has after message 2.
#[derive(Debug)]
pub struct InitiatorDone {
    /// The session.
    pub session: Session,
    /// Message 3 – send it.
    pub finish: Vec<u8>,
    /// The responder's identity as it sent it; differs from the pinned one after a rotation
    /// (already checked against the pinned root): store it.
    pub peer_identity: PublicIdentity,
    /// Whether `peer_identity` differs from the pinned one.
    pub peer_rotated: bool,
}

impl Initiator {
    /// Starts a handshake with a paired device. `timestamp` must grow with every handshake
    /// to that peer, a retry included (nanoseconds since the Unix epoch, or the last one + 1):
    /// the responder answers each timestamp at most once. Returns the state and message 1.
    pub fn start(
        me: &DeviceIdentity,
        peer: &PublicIdentity,
        psk: &PairSecret,
        timestamp: u64,
    ) -> Result<(Self, Vec<u8>)> {
        let offered: Vec<u16> = SUPPORTED_SUITES.iter().map(|s| s.id()).collect();
        Self::start_offering(me, peer, psk, timestamp, &offered)
    }

    /// [`Initiator::start`] with an explicit suite list (tests of the downgrade refusal).
    #[doc(hidden)]
    pub fn start_offering(
        me: &DeviceIdentity,
        peer: &PublicIdentity,
        psk: &PairSecret,
        timestamp: u64,
        offered: &[u16],
    ) -> Result<(Self, Vec<u8>)> {
        if offered.is_empty() || offered.len() > MAX_OFFERED_SUITES {
            return Err(Error::Downgrade);
        }
        let local_index = random_index()?;
        let e = KemSecretKey::generate()?;
        let e_pub = e.public_key();
        let mut sym = Symmetric::new(PROTOCOL_NAME);
        prologue(&mut sym, offered);
        sym.mix_hash(peer.kem.kem_key.as_bytes());
        sym.mix_hash(&local_index.to_be_bytes());
        sym.mix_hash(e_pub.as_bytes());
        let (ct1, ss1) = peer.kem.kem_key.encapsulate()?;
        sym.mix_hash(ct1.as_bytes());
        sym.mix_key(ss1.as_ref());
        let enc_s = sym.encrypt_and_hash(&me.public().to_bytes())?;
        sym.mix_key_and_hash(psk.as_bytes());
        let enc_ts = sym.encrypt_and_hash(&timestamp.to_be_bytes())?;

        let mut w = Writer::with_capacity(
            8 + KEM_PUBLIC_LEN + KEM_CIPHERTEXT_LEN + enc_s.len() + enc_ts.len(),
        );
        w.u8(offered.len() as u8);
        for s in offered {
            w.u16(*s);
        }
        w.u32(local_index)
            .raw(e_pub.as_bytes())
            .raw(ct1.as_bytes())
            .raw(&enc_s)
            .raw(&enc_ts);
        let frame = build(FrameKind::HandshakeInit, 0, &w.finish())?;
        Ok((
            Self {
                sym,
                e,
                s: me.kem_secret().clone(),
                peer: peer.clone(),
                local_index,
                offered: offered.to_vec(),
            },
            frame,
        ))
    }

    /// Our session index (the `receiver` of message 2).
    pub fn local_index(&self) -> u32 {
        self.local_index
    }

    /// Reads message 2; returns the session and message 3.
    pub fn read_response(mut self, frame: &[u8], now: Instant) -> Result<InitiatorDone> {
        let (header, body) = split(frame, FrameKind::HandshakeResponse)?;
        if header.receiver != self.local_index {
            return Err(Error::UnknownPeer);
        }
        let mut r = Reader::new(body);
        let suite_id = r.u16("suite")?;
        let suite = Suite::from_id(suite_id).ok_or(Error::Downgrade)?;
        // The responder must pick from our offer, and the first suite of our offer that it
        // knows is what it would pick; this build only accepts suites of its own list.
        if !self.offered.contains(&suite_id) || !SUPPORTED_SUITES.contains(&suite) {
            return Err(Error::Downgrade);
        }
        let remote_index = r.u32("sender index")?;
        if remote_index == 0 {
            return Err(Error::Malformed("sender index"));
        }
        let ct2 = KemCiphertext::from_bytes(r.raw(KEM_CIPHERTEXT_LEN, "ekem")?)?;
        let enc_ct3 = r.raw(KEM_CIPHERTEXT_LEN + TAG_LEN, "skem")?;
        let enc_id = r.raw(PUBLIC_IDENTITY_LEN + TAG_LEN, "responder identity")?;
        r.finish("handshake response")?;

        self.sym.mix_hash(&suite_id.to_be_bytes());
        self.sym.mix_hash(&remote_index.to_be_bytes());
        self.sym.mix_hash(ct2.as_bytes());
        let ss2 = self.e.decapsulate(&ct2)?;
        self.sym.mix_key(ss2.as_ref());
        let ct3 = self.sym.decrypt_and_hash(enc_ct3)?;
        let ss3 = self.s.decapsulate(&KemCiphertext::from_bytes(&ct3)?)?;
        self.sym.mix_key(ss3.as_ref());
        let id_bytes = self.sym.decrypt_and_hash(enc_id)?;
        let peer_identity = PublicIdentity::from_bytes(&id_bytes)?;
        let peer_rotated = self.peer.check_update(&peer_identity)?;
        let enc_confirm = self.sym.encrypt_and_hash(CONFIRM)?;
        let finish = build(FrameKind::HandshakeFinish, remote_index, &enc_confirm)?;
        let session = Session::new(
            Role::Initiator,
            suite,
            self.peer.fingerprint(),
            self.local_index,
            remote_index,
            self.sym.hash(),
            self.sym.split_root(),
            now,
        );
        Ok(InitiatorDone {
            session,
            finish,
            peer_identity,
            peer_rotated,
        })
    }
}

/// The responder after message 1, waiting for message 3.
pub struct Responder {
    sym: Symmetric,
    suite: Suite,
    peer: PublicIdentity,
    peer_rotated: bool,
    current_kem: bool,
    timestamp: u64,
    local_index: u32,
    remote_index: u32,
}

impl std::fmt::Debug for Responder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Responder(from {:?})", self.peer.fingerprint())
    }
}

impl Responder {
    /// Reads message 1. `lookup` finds a paired device by fingerprint (return `None` for
    /// unknown or blocked devices). `remember` is called once message 1 is authenticated by
    /// the pair secret and its timestamp is above `last_timestamp`: it must check again that
    /// the timestamp is above the stored one, store it (persistently) and return `true`, all
    /// under one lock (two handshakes at once); `false` refuses the message as a replay. So the
    /// timestamp is stored before message 2 goes out, and a recorded message 1 is never
    /// answered twice. On success returns the state and message 2. On **any** error the caller
    /// sends nothing at all (the sender is not authenticated yet), and it should slow down
    /// further attempts from the same address.
    pub fn accept(
        me: &DeviceIdentity,
        frame: &[u8],
        lookup: impl FnOnce(&Fingerprint) -> Option<KnownPeer>,
        remember: impl FnOnce(&Fingerprint, u64) -> bool,
    ) -> Result<(Self, Vec<u8>)> {
        let (_, body) = split(frame, FrameKind::HandshakeInit)?;
        let mut r = Reader::new(body);
        let n = r.u8("suite count")? as usize;
        if n == 0 || n > MAX_OFFERED_SUITES {
            return Err(Error::Downgrade);
        }
        let mut offered = Vec::with_capacity(n);
        for _ in 0..n {
            offered.push(r.u16("suite")?);
        }
        let suite = negotiate(&offered)?;
        let remote_index = r.u32("sender index")?;
        if remote_index == 0 {
            return Err(Error::Malformed("sender index"));
        }
        let e_pub = KemPublicKey::from_bytes(r.raw(KEM_PUBLIC_LEN, "e")?)?;
        let ct1 = KemCiphertext::from_bytes(r.raw(KEM_CIPHERTEXT_LEN, "skem")?)?;
        let enc_s = r.raw(PUBLIC_IDENTITY_LEN + TAG_LEN, "initiator identity")?;
        let enc_ts = r.raw(8 + TAG_LEN, "timestamp")?;
        r.finish("handshake init")?;

        // Try the current static KEM key, then the previous one (grace after a rotation).
        let mut found = None;
        for (index, key) in me.kem_keys().enumerate() {
            let mut sym = Symmetric::new(PROTOCOL_NAME);
            prologue(&mut sym, &offered);
            sym.mix_hash(key.public_key().as_bytes());
            sym.mix_hash(&remote_index.to_be_bytes());
            sym.mix_hash(e_pub.as_bytes());
            sym.mix_hash(ct1.as_bytes());
            let ss1 = key.decapsulate(&ct1)?;
            sym.mix_key(ss1.as_ref());
            if let Ok(s) = sym.decrypt_and_hash(enc_s) {
                found = Some((sym, s, index == 0));
                break;
            }
        }
        let (mut sym, s_bytes, current_kem) = found.ok_or(Error::Decrypt)?;
        let claimed = PublicIdentity::from_bytes(&s_bytes).map_err(|_| Error::UnknownPeer)?;
        let known = lookup(&claimed.fingerprint()).ok_or(Error::UnknownPeer)?;
        let peer_rotated = known.identity.check_update(&claimed).map_err(|e| match e {
            Error::Replay => Error::Replay,
            _ => Error::UnknownPeer,
        })?;
        sym.mix_key_and_hash(known.secret.as_bytes());
        let ts = sym.decrypt_and_hash(enc_ts)?;
        let mut tsb = [0u8; 8];
        tsb.copy_from_slice(&ts);
        let timestamp = u64::from_be_bytes(tsb);
        if timestamp <= known.last_timestamp || !remember(&claimed.fingerprint(), timestamp) {
            return Err(Error::Replay);
        }

        let local_index = random_index()?;
        sym.mix_hash(&suite.id().to_be_bytes());
        sym.mix_hash(&local_index.to_be_bytes());
        let (ct2, ss2) = e_pub.encapsulate()?;
        sym.mix_hash(ct2.as_bytes());
        sym.mix_key(ss2.as_ref());
        let (ct3, ss3) = claimed.kem.kem_key.encapsulate()?;
        let enc_ct3 = sym.encrypt_and_hash(ct3.as_bytes())?;
        sym.mix_key(ss3.as_ref());
        let enc_id = sym.encrypt_and_hash(&me.public().to_bytes())?;

        let mut w = Writer::with_capacity(6 + KEM_CIPHERTEXT_LEN + enc_ct3.len() + enc_id.len());
        w.u16(suite.id())
            .u32(local_index)
            .raw(ct2.as_bytes())
            .raw(&enc_ct3)
            .raw(&enc_id);
        let frame = build(FrameKind::HandshakeResponse, remote_index, &w.finish())?;
        Ok((
            Self {
                sym,
                suite,
                peer: claimed,
                peer_rotated,
                current_kem,
                timestamp,
                local_index,
                remote_index,
            },
            frame,
        ))
    }

    /// The initiator's identity (already checked against the pinned root). Not yet
    /// confirmed: trust it only after [`Responder::finish`].
    pub fn peer(&self) -> &PublicIdentity {
        &self.peer
    }

    /// Whether the initiator's identity differs from the pinned one (a rotation): store
    /// [`Responder::peer`] after `finish` succeeded.
    pub fn peer_rotated(&self) -> bool {
        self.peer_rotated
    }

    /// Whether the initiator used this device's current static KEM key (not the previous one
    /// of a rotation): it holds the current public identity.
    pub fn used_current_kem(&self) -> bool {
        self.current_kem
    }

    /// The timestamp of message 1 (already stored through `remember` in [`Responder::accept`]).
    pub fn timestamp(&self) -> u64 {
        self.timestamp
    }

    /// Our session index (the `receiver` of message 3).
    pub fn local_index(&self) -> u32 {
        self.local_index
    }

    /// Reads message 3: the initiator is now authenticated; returns the session.
    pub fn finish(mut self, frame: &[u8], now: Instant) -> Result<Session> {
        let (header, body) = split(frame, FrameKind::HandshakeFinish)?;
        if header.receiver != self.local_index {
            return Err(Error::UnknownPeer);
        }
        let confirm = self.sym.decrypt_and_hash(body)?;
        if confirm.as_slice() != CONFIRM {
            return Err(Error::Decrypt);
        }
        Ok(Session::new(
            Role::Responder,
            self.suite,
            self.peer.fingerprint(),
            self.local_index,
            self.remote_index,
            self.sym.hash(),
            self.sym.split_root(),
            now,
        ))
    }
}
