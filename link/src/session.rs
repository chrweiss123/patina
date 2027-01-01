//! An established session: encrypted frames in both directions, a replay window, and key
//! updates by time and data volume.
//!
//! Transport frame body (after the [`crate::frame`] header):
//!
//! ```text
//! epoch u32 | counter u64 | ChaCha20-Poly1305(key[direction][epoch], nonce = counter,
//!                                           aad = header || epoch || counter, inner)
//! inner = type u8 | data
//! ```
//!
//! **Replay protection**: each direction counts its frames per key epoch; the receiver keeps a
//! sliding window of [`REPLAY_WINDOW`] counters (RFC 6479 style) and refuses anything seen or
//! older than the window.
//!
//! **Key update** (rekey): one side sends a fresh ephemeral hybrid KEM key (`RekeyRequest`),
//! the other encapsulates to it (`RekeyReply`); both mix the new shared secret into the
//! session root with HKDF-SHA-512 and switch to keys of the next epoch. Every update therefore
//! brings new post-quantum key material (forward secrecy and healing after a key leak), not
//! only a hash ratchet. If both start at once, the handshake initiator's request wins. A key
//! update is due after [`Limits::rekey_after`], [`Limits::rekey_after_bytes`] or
//! [`Limits::rekey_after_messages`]; a session that goes on without one is refused data after the
//! `reject_*` limits (key updates and the close stay possible).

use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::frame::{build, split, FrameKind, HEADER_LEN, MAX_PAYLOAD_LEN};
use crate::identity::Fingerprint;
use crate::kem::{KemCiphertext, KemPublicKey, KemSecretKey, KEM_CIPHERTEXT_LEN, KEM_PUBLIC_LEN};
use crate::primitives::{hkdf_64, hkdf_extract, hkdf_key, open, seal, Key, HASH_LEN};
use crate::suite::Suite;

/// Size of the replay window in frames.
pub const REPLAY_WINDOW: u64 = 4096;

const INNER_DATA: u8 = 0;
const INNER_REKEY_REQUEST: u8 = 1;
const INNER_REKEY_REPLY: u8 = 2;
const INNER_CLOSE: u8 = 3;

/// When keys must be updated, and when a session without an update is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// A key update is due after this time in one epoch.
    pub rekey_after: Duration,
    /// A key update is due after this many bytes sent in one epoch.
    pub rekey_after_bytes: u64,
    /// Sending is refused after this time in one epoch ([`Error::Expired`]).
    pub reject_after: Duration,
    /// Sending is refused after this many bytes in one epoch.
    pub reject_after_bytes: u64,
    /// A key update is due at this frame counter in one epoch.
    pub rekey_after_messages: u64,
    /// Data is refused (sending and receiving) at this frame counter in one epoch; key updates
    /// and the close stay possible for [`CONTROL_FRAMES_PAST_LIMIT`] further frames.
    pub reject_after_messages: u64,
}

/// How many key update and close frames may still follow once the frame counter reached
/// [`Limits::reject_after_messages`], so a session at its limit can always rekey or close.
pub const CONTROL_FRAMES_PAST_LIMIT: u64 = 16;

impl Default for Limits {
    /// Update every 10 minutes, 1 GiB or 2^31 frames; refuse data after 15 minutes, 2 GiB or
    /// 2^32 frames.
    fn default() -> Self {
        Self {
            rekey_after: Duration::from_secs(600),
            rekey_after_bytes: 1 << 30,
            reject_after: Duration::from_secs(900),
            reject_after_bytes: 2 << 30,
            rekey_after_messages: 1 << 31,
            reject_after_messages: 1 << 32,
        }
    }
}

impl Limits {
    /// The frame counter at which nothing more is sent or accepted in an epoch.
    fn control_limit(&self) -> u64 {
        self.reject_after_messages
            .saturating_add(CONTROL_FRAMES_PAST_LIMIT)
    }
}

/// Which side of the handshake this session was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Started the handshake.
    Initiator,
    /// Answered it.
    Responder,
}

/// What a received frame turned out to be. Its debug output shows only the length of data.
#[derive(PartialEq, Eq)]
pub enum Incoming {
    /// Application data (wiped when dropped).
    Data(Zeroizing<Vec<u8>>),
    /// The peer started a key update and it was applied: send this frame back.
    Reply(Vec<u8>),
    /// The peer answered our key update: the next epoch's keys are in use.
    RekeyDone,
    /// A frame that needed no action (e.g. a key update request that lost a race).
    Nothing,
    /// The peer closed the session.
    Closed,
}

impl std::fmt::Debug for Incoming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Incoming::Data(d) => write!(f, "Data({} bytes)", d.len()),
            Incoming::Reply(r) => write!(f, "Reply({} bytes)", r.len()),
            Incoming::RekeyDone => f.write_str("RekeyDone"),
            Incoming::Nothing => f.write_str("Nothing"),
            Incoming::Closed => f.write_str("Closed"),
        }
    }
}

/// Read-only facts about a session, for the security status of a connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    /// The algorithm suite.
    pub suite: Suite,
    /// The verified peer.
    pub peer: Fingerprint,
    /// Our role in the handshake.
    pub role: Role,
    /// The current key epoch (0 after the handshake, +1 per key update).
    pub epoch: u32,
    /// The handshake transcript hash (channel binding for higher layers).
    pub handshake_hash: [u8; HASH_LEN],
}

struct Recv {
    epoch: u32,
    key: Key,
    highest: u64,
    bitmap: Box<[u64; (REPLAY_WINDOW / 64) as usize]>,
    seen_any: bool,
}

impl Recv {
    fn new(epoch: u32, key: Key) -> Self {
        Self {
            epoch,
            key,
            highest: 0,
            bitmap: Box::new([0; (REPLAY_WINDOW / 64) as usize]),
            seen_any: false,
        }
    }

    /// Whether `counter` would be fresh (no state change).
    fn fresh(&self, counter: u64) -> bool {
        if !self.seen_any || counter > self.highest {
            return true;
        }
        if self.highest - counter >= REPLAY_WINDOW {
            return false;
        }
        let bit = counter % REPLAY_WINDOW;
        self.bitmap[(bit / 64) as usize] & (1 << (bit % 64)) == 0
    }

    /// Marks `counter` as seen (after it authenticated).
    fn mark(&mut self, counter: u64) {
        if !self.seen_any || counter > self.highest {
            let start = if self.seen_any { self.highest + 1 } else { 0 };
            // Clear the bits of the counters skipped over (at most the whole window).
            if counter - start >= REPLAY_WINDOW || !self.seen_any {
                self.bitmap.fill(0);
            } else {
                for c in start..counter {
                    let bit = c % REPLAY_WINDOW;
                    self.bitmap[(bit / 64) as usize] &= !(1 << (bit % 64));
                }
            }
            self.highest = counter;
            self.seen_any = true;
        }
        let bit = counter % REPLAY_WINDOW;
        self.bitmap[(bit / 64) as usize] |= 1 << (bit % 64);
    }
}

struct Send {
    epoch: u32,
    key: Key,
    counter: u64,
    bytes: u64,
    since: Instant,
}

/// An established, mutually authenticated session. Created by the handshake; no I/O.
pub struct Session {
    role: Role,
    suite: Suite,
    peer: Fingerprint,
    local_index: u32,
    remote_index: u32,
    handshake_hash: [u8; HASH_LEN],
    root: Zeroizing<[u8; HASH_LEN]>,
    send: Send,
    recv: Recv,
    recv_previous: Option<Recv>,
    pending_rekey: Option<KemSecretKey>,
    limits: Limits,
    closed: bool,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Session({:?}, {:?}, epoch {})",
            self.role, self.peer, self.send.epoch
        )
    }
}

fn epoch_keys(root: &[u8; HASH_LEN], epoch: u32, role: Role) -> (Key, Key) {
    let mut i2r = b"i2r".to_vec();
    i2r.extend_from_slice(&epoch.to_be_bytes());
    let mut r2i = b"r2i".to_vec();
    r2i.extend_from_slice(&epoch.to_be_bytes());
    let i2r = hkdf_key(root, &i2r);
    let r2i = hkdf_key(root, &r2i);
    match role {
        Role::Initiator => (i2r, r2i),
        Role::Responder => (r2i, i2r),
    }
}

impl Session {
    #[allow(
        clippy::too_many_arguments,
        reason = "internal constructor called by the handshake only"
    )]
    pub(crate) fn new(
        role: Role,
        suite: Suite,
        peer: Fingerprint,
        local_index: u32,
        remote_index: u32,
        handshake_hash: [u8; HASH_LEN],
        root: Zeroizing<[u8; HASH_LEN]>,
        now: Instant,
    ) -> Self {
        let (send_key, recv_key) = epoch_keys(&root, 0, role);
        Self {
            role,
            suite,
            peer,
            local_index,
            remote_index,
            handshake_hash,
            root,
            send: Send {
                epoch: 0,
                key: send_key,
                counter: 0,
                bytes: 0,
                since: now,
            },
            recv: Recv::new(0, recv_key),
            recv_previous: None,
            pending_rekey: None,
            limits: Limits::default(),
            closed: false,
        }
    }

    /// Uses other limits (tests, or a stricter policy).
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    /// Facts for the security status.
    pub fn info(&self) -> SessionInfo {
        SessionInfo {
            suite: self.suite,
            peer: self.peer,
            role: self.role,
            epoch: self.send.epoch,
            handshake_hash: self.handshake_hash,
        }
    }

    /// Our session index (what the peer puts in its frames' `receiver`).
    pub fn local_index(&self) -> u32 {
        self.local_index
    }

    /// The peer's session index.
    pub fn remote_index(&self) -> u32 {
        self.remote_index
    }

    /// Whether a key update is due (and none is under way).
    pub fn needs_rekey(&self, now: Instant) -> bool {
        self.pending_rekey.is_none()
            && (now.saturating_duration_since(self.send.since) >= self.limits.rekey_after
                || self.send.bytes >= self.limits.rekey_after_bytes
                || self.send.counter >= self.limits.rekey_after_messages)
    }

    /// When the next key update is due at the latest (by time).
    pub fn next_rekey_at(&self) -> Instant {
        self.send.since + self.limits.rekey_after
    }

    /// Whether `close` was called or the peer closed.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    fn seal_inner(&mut self, kind: u8, data: &[u8], now: Instant) -> Result<Vec<u8>> {
        if self.closed {
            return Err(Error::State);
        }
        if data.len() > MAX_PAYLOAD_LEN {
            return Err(Error::TooLarge);
        }
        // Key updates and the close must stay possible at the time, volume and frame limits
        // (else a session at its limit could never recover); only data counts and is refused
        // there. Past the frame limit a few control frames remain, then nothing at all.
        let is_data = kind == INNER_DATA;
        if self.send.counter >= self.limits.control_limit()
            || (is_data
                && (self.send.counter >= self.limits.reject_after_messages
                    || now.saturating_duration_since(self.send.since) >= self.limits.reject_after
                    || self.send.bytes >= self.limits.reject_after_bytes))
        {
            return Err(Error::Expired);
        }
        let mut inner = Zeroizing::new(Vec::with_capacity(1 + data.len()));
        inner.push(kind);
        inner.extend_from_slice(data);
        let header = crate::frame::FrameHeader {
            kind: FrameKind::Transport,
            receiver: self.remote_index,
        }
        .encode();
        let mut aad = Vec::with_capacity(HEADER_LEN + 12);
        aad.extend_from_slice(&header);
        aad.extend_from_slice(&self.send.epoch.to_be_bytes());
        aad.extend_from_slice(&self.send.counter.to_be_bytes());
        let ct = seal(&self.send.key, self.send.counter, &aad, &inner)?;
        let mut body = Vec::with_capacity(12 + ct.len());
        body.extend_from_slice(&aad[HEADER_LEN..]);
        body.extend_from_slice(&ct);
        self.send.counter += 1;
        if is_data {
            self.send.bytes = self.send.bytes.saturating_add(data.len() as u64);
        }
        build(FrameKind::Transport, self.remote_index, &body)
    }

    /// Encrypts application data (at most [`MAX_PAYLOAD_LEN`] bytes) into a frame.
    pub fn encrypt(&mut self, data: &[u8], now: Instant) -> Result<Vec<u8>> {
        self.seal_inner(INNER_DATA, data, now)
    }

    /// Starts a key update: returns the request frame to send.
    pub fn start_rekey(&mut self, now: Instant) -> Result<Vec<u8>> {
        if self.pending_rekey.is_some() {
            return Err(Error::State);
        }
        let kem = KemSecretKey::generate()?;
        let frame = self.seal_inner(INNER_REKEY_REQUEST, kem.public_key().as_bytes(), now)?;
        self.pending_rekey = Some(kem);
        Ok(frame)
    }

    /// Closes the session: returns the frame that tells the peer.
    pub fn close(&mut self, now: Instant) -> Result<Vec<u8>> {
        let f = self.seal_inner(INNER_CLOSE, &[], now)?;
        self.closed = true;
        Ok(f)
    }

    fn advance(&mut self, ss: &[u8], now: Instant) {
        let epoch = self.send.epoch.wrapping_add(1);
        let prk = hkdf_extract(self.root.as_ref(), ss);
        let mut info = b"rekey".to_vec();
        info.extend_from_slice(&epoch.to_be_bytes());
        self.root = hkdf_64(prk.as_ref(), &info);
        let (send_key, recv_key) = epoch_keys(&self.root, epoch, self.role);
        self.send = Send {
            epoch,
            key: send_key,
            counter: 0,
            bytes: 0,
            since: now,
        };
        let old = std::mem::replace(&mut self.recv, Recv::new(epoch, recv_key));
        self.recv_previous = Some(old);
    }

    /// Decrypts a transport frame. Anything that does not authenticate, is replayed or
    /// belongs to an unknown epoch is refused (and must be dropped silently).
    pub fn decrypt(&mut self, frame: &[u8], now: Instant) -> Result<Incoming> {
        if self.closed {
            return Err(Error::State);
        }
        let (header, body) = split(frame, FrameKind::Transport)?;
        if header.receiver != self.local_index {
            return Err(Error::UnknownPeer);
        }
        if body.len() < 12 {
            return Err(Error::Malformed("transport frame"));
        }
        let epoch = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
        let mut c = [0u8; 8];
        c.copy_from_slice(&body[4..12]);
        let counter = u64::from_be_bytes(c);
        if counter >= self.limits.control_limit() {
            return Err(Error::Replay);
        }
        let current = epoch == self.recv.epoch;
        let recv = if current {
            &mut self.recv
        } else {
            match self.recv_previous.as_mut() {
                Some(p) if p.epoch == epoch => p,
                _ => return Err(Error::Decrypt),
            }
        };
        if !recv.fresh(counter) {
            return Err(Error::Replay);
        }
        let aad = &frame[..HEADER_LEN + 12];
        let inner = open(&recv.key, counter, aad, &body[12..])?;
        recv.mark(counter);
        if current && epoch != 0 {
            // The peer uses the new epoch: the old keys are no longer needed.
            self.recv_previous = None;
        }
        let (&kind, data) = inner.split_first().ok_or(Error::Malformed("inner frame"))?;
        if kind == INNER_DATA && counter >= self.limits.reject_after_messages {
            return Err(Error::Malformed("data past the frame limit"));
        }
        // A key update of the previous epoch is always one that lost a crossing (both sides
        // asked, the reply overtook the other request): answering it would move this side one
        // epoch past the peer for good.
        if !current && matches!(kind, INNER_REKEY_REQUEST | INNER_REKEY_REPLY) {
            return Ok(Incoming::Nothing);
        }
        match kind {
            INNER_DATA => Ok(Incoming::Data(Zeroizing::new(data.to_vec()))),
            INNER_REKEY_REQUEST => {
                if data.len() != KEM_PUBLIC_LEN {
                    return Err(Error::Malformed("rekey request"));
                }
                if self.pending_rekey.is_some() {
                    if self.role == Role::Initiator {
                        // Our own request wins; the peer drops its request on receiving ours.
                        return Ok(Incoming::Nothing);
                    }
                    self.pending_rekey = None;
                }
                let ek = KemPublicKey::from_bytes(data)?;
                let (ct, ss) = ek.encapsulate()?;
                // The reply still goes out under the old keys; then both switch.
                let reply = self.seal_inner(INNER_REKEY_REPLY, ct.as_bytes(), now)?;
                self.advance(ss.as_ref(), now);
                Ok(Incoming::Reply(reply))
            }
            INNER_REKEY_REPLY => {
                if data.len() != KEM_CIPHERTEXT_LEN {
                    return Err(Error::Malformed("rekey reply"));
                }
                let kem = self.pending_rekey.take().ok_or(Error::State)?;
                let ss = kem.decapsulate(&KemCiphertext::from_bytes(data)?)?;
                self.advance(ss.as_ref(), now);
                Ok(Incoming::RekeyDone)
            }
            INNER_CLOSE => {
                self.closed = true;
                Ok(Incoming::Closed)
            }
            _ => Err(Error::Malformed("inner frame type")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kem::{MLKEM_CT_LEN, MLKEM_EK_LEN, X25519_LEN};

    fn pair() -> (Session, Session) {
        let now = Instant::now();
        let fp = Fingerprint([1; 32]);
        let root = || Zeroizing::new([9u8; HASH_LEN]);
        let suite = Suite::MlKem1024FrodoKem1344X25519;
        (
            Session::new(Role::Initiator, suite, fp, 1, 2, [0; HASH_LEN], root(), now),
            Session::new(Role::Responder, suite, fp, 2, 1, [0; HASH_LEN], root(), now),
        )
    }

    /// A key update whose KEM key or ciphertext lacks a component (the FrodoKEM part, as an
    /// older two-component build would send it) or is cut short is refused, and the keys stay.
    #[test]
    fn rekey_without_every_kem_component_is_refused() {
        let now = Instant::now();
        let (mut a, mut b) = pair();
        let mut two = vec![0u8; MLKEM_EK_LEN + X25519_LEN];
        two[..MLKEM_EK_LEN].copy_from_slice(
            &KemSecretKey::generate().unwrap().public_key().as_bytes()[..MLKEM_EK_LEN],
        );
        for bad in [two, vec![0u8; KEM_PUBLIC_LEN - 1]] {
            let f = a.seal_inner(INNER_REKEY_REQUEST, &bad, now).unwrap();
            assert_eq!(
                b.decrypt(&f, now).unwrap_err(),
                Error::Malformed("rekey request")
            );
        }
        a.start_rekey(now).unwrap();
        for len in [MLKEM_CT_LEN + X25519_LEN, KEM_CIPHERTEXT_LEN - 1] {
            let f = b
                .seal_inner(INNER_REKEY_REPLY, &vec![0u8; len], now)
                .unwrap();
            assert_eq!(
                a.decrypt(&f, now).unwrap_err(),
                Error::Malformed("rekey reply")
            );
        }
        // Still the first keys on both sides.
        assert_eq!((a.info().epoch, b.info().epoch), (0, 0));
        let f = a.encrypt(b"still", now).unwrap();
        assert!(matches!(b.decrypt(&f, now), Ok(Incoming::Data(_))));
    }

    /// The frame counter triggers a key update well before its limit, and at the limit only
    /// data is refused: the key update and the close still go through on both sides.
    #[test]
    fn rekey_and_close_stay_possible_at_the_message_limit() {
        let now = Instant::now();
        let (mut a, mut b) = pair();
        let limits = Limits {
            rekey_after_messages: 2,
            reject_after_messages: 3,
            ..Limits::default()
        };
        a.set_limits(limits);
        b.set_limits(limits);
        for i in 0..3 {
            assert_eq!(a.needs_rekey(now), i >= 2, "frame {i}");
            let f = a.encrypt(b"x", now).unwrap();
            assert!(matches!(b.decrypt(&f, now), Ok(Incoming::Data(_))));
        }
        assert_eq!(a.encrypt(b"y", now), Err(Error::Expired));
        let req = a.start_rekey(now).unwrap();
        let Ok(Incoming::Reply(reply)) = b.decrypt(&req, now) else {
            panic!("no reply at the limit");
        };
        assert_eq!(a.decrypt(&reply, now), Ok(Incoming::RekeyDone));
        assert!(!a.needs_rekey(now));
        let f = a.encrypt(b"z", now).unwrap();
        assert!(matches!(b.decrypt(&f, now), Ok(Incoming::Data(_))));

        // A peer that sends data past the limit is refused (silently); the close still works.
        let (mut a, mut b) = pair();
        a.set_limits(Limits {
            reject_after_messages: 10,
            ..limits
        });
        b.set_limits(limits);
        for _ in 0..3 {
            let f = a.encrypt(b"x", now).unwrap();
            b.decrypt(&f, now).unwrap();
        }
        let late = a.encrypt(b"late", now).unwrap();
        let err = b.decrypt(&late, now).unwrap_err();
        assert!(err.is_silent(), "{err:?}");
        a.set_limits(limits);
        let close = a.close(now).unwrap();
        assert_eq!(b.decrypt(&close, now), Ok(Incoming::Closed));
    }

    /// Both sides start a key update at once and the responder's reply overtakes its own
    /// request (a path failover, or a relay that reorders): the late request of the old epoch
    /// is not answered, both end in the same epoch and data flows both ways.
    #[test]
    fn a_crossed_key_update_whose_reply_overtakes_the_request_keeps_the_session() {
        let now = Instant::now();
        let (mut i, mut r) = pair();
        let ri = i.start_rekey(now).unwrap();
        let rr = r.start_rekey(now).unwrap();
        // The initiator's request wins at the responder, whose reply arrives first.
        let Ok(Incoming::Reply(reply)) = r.decrypt(&ri, now) else {
            panic!("the responder did not answer");
        };
        assert_eq!(i.decrypt(&reply, now), Ok(Incoming::RekeyDone));
        // The responder's own request of the old epoch comes late: dropped, not answered.
        assert_eq!(i.decrypt(&rr, now), Ok(Incoming::Nothing));
        assert_eq!((i.info().epoch, r.info().epoch), (1, 1));
        for _ in 0..2 {
            let f = i.encrypt(b"to r", now).unwrap();
            assert!(matches!(r.decrypt(&f, now), Ok(Incoming::Data(d)) if d.as_slice() == b"to r"));
            let f = r.encrypt(b"to i", now).unwrap();
            assert!(matches!(i.decrypt(&f, now), Ok(Incoming::Data(d)) if d.as_slice() == b"to i"));
        }
        // The next key update works as usual.
        let req = r.start_rekey(now).unwrap();
        let Ok(Incoming::Reply(reply)) = i.decrypt(&req, now) else {
            panic!("no reply");
        };
        assert_eq!(r.decrypt(&reply, now), Ok(Incoming::RekeyDone));
        assert_eq!((i.info().epoch, r.info().epoch), (2, 2));
    }

    /// Decrypted data never shows up in debug output (logs, panics).
    #[test]
    fn data_is_not_in_debug_output() {
        let d = format!("{:?}", Incoming::Data(Zeroizing::new(b"hunter2".to_vec())));
        assert!(!d.contains("104, 117"), "{d}");
        assert!(!d.contains("hunter2"), "{d}");
        assert!(d.contains("7 bytes"), "{d}");
    }

    #[test]
    fn replay_window() {
        let mut r = Recv::new(0, Zeroizing::new([0; 32]));
        assert!(r.fresh(5));
        r.mark(5);
        assert!(!r.fresh(5));
        assert!(r.fresh(4));
        r.mark(4);
        assert!(!r.fresh(4));
        r.mark(5 + REPLAY_WINDOW);
        assert!(!r.fresh(5), "outside the window");
        assert!(r.fresh(REPLAY_WINDOW + 4));
        r.mark(REPLAY_WINDOW + 4);
        assert!(!r.fresh(REPLAY_WINDOW + 4));
        // A big jump clears the window.
        r.mark(10 * REPLAY_WINDOW);
        assert!(r.fresh(10 * REPLAY_WINDOW - 1));
        assert!(!r.fresh(9 * REPLAY_WINDOW));
    }
}
