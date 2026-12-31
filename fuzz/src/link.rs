// SPDX-License-Identifier: GPL-3.0-or-later
//! The end-to-end protocol of remote access and live sharing (crate `patina-link`, a normal
//! path dependency here): its parsers, the handshake state machine and pairing.
//!
//! Besides "never panics", the targets check what the protocol promises: decoders are
//! canonical (what decodes encodes to the same bytes), a handshake never accepts an offer
//! without the post-quantum suite, and no changed byte of a handshake or pairing message
//! ever leads to a completed handshake or pairing.

use std::sync::OnceLock;
use std::time::Instant;

use patina_link::frame::FrameHeader;
use patina_link::handshake::{Initiator, KnownPeer, PairSecret, Responder};
use patina_link::identity::{DeviceIdentity, Fingerprint, PublicIdentity};
use patina_link::pairing::{PairingInitiator, PairingInvite, PairingResponder};
use patina_link::relay::{AccessKey, RelayAddress, RelayFrame, StreamDecoder};
use patina_link::{Control, Incoming};

fn alice() -> &'static DeviceIdentity {
    static A: OnceLock<DeviceIdentity> = OnceLock::new();
    A.get_or_init(|| DeviceIdentity::generate(1).expect("identity"))
}

fn bob() -> &'static DeviceIdentity {
    static B: OnceLock<DeviceIdentity> = OnceLock::new();
    B.get_or_init(|| DeviceIdentity::generate(2).expect("identity"))
}

fn psk() -> PairSecret {
    PairSecret::from_bytes(&[7; 32])
}

fn alice_known() -> Option<KnownPeer> {
    Some(KnownPeer {
        identity: alice().public().clone(),
        secret: psk(),
        last_timestamp: 0,
    })
}

/// XORs the bytes of `edits` (groups of four: a 24-bit position and the value) into `msg`;
/// whether the message differs afterwards (two edits of one byte may cancel out). 24 bits
/// reach every byte of the largest messages (about 107 KB with FrodoKEM-1344).
fn apply(msg: &mut [u8], edits: &[u8]) -> bool {
    let original = msg.to_vec();
    for edit in edits.chunks_exact(4) {
        let at = u32::from_be_bytes([0, edit[0], edit[1], edit[2]]) as usize;
        if let Some(byte) = msg.get_mut(at % original.len().max(1)) {
            *byte ^= edit[3];
        }
    }
    msg != original.as_slice()
}

/// First byte picks the parser: link frame header, relay frame, relay byte stream, control
/// message, public identity, or the text forms (fingerprint, address, access key code).
pub fn link_protocol(data: &[u8]) {
    let Some((&select, rest)) = data.split_first() else {
        return;
    };
    match select % 6 {
        0 => {
            if let Ok(h) = FrameHeader::peek(rest) {
                assert!(rest.len() >= 6);
                assert_eq!(h.receiver == 0, rest[1] == 1 || rest[1] == 5);
            }
        }
        1 => {
            if let Ok(f) = RelayFrame::decode(rest) {
                assert_eq!(f.encode(), rest, "relay frames are canonical");
            }
        }
        2 => {
            let mut d = StreamDecoder::new();
            let mut frames = 0;
            for chunk in rest.chunks(7) {
                d.push(chunk);
                loop {
                    match d.next_frame() {
                        Ok(Some(f)) => {
                            frames += 1;
                            assert!(f.encode().len() <= rest.len());
                        }
                        Ok(None) => break,
                        Err(_) => return,
                    }
                }
            }
            assert!(frames <= rest.len() / 5 + 1);
        }
        3 => {
            if let Ok(Some(m)) = Control::decode(rest) {
                assert_eq!(m.encode(), rest, "control messages are canonical");
            }
        }
        4 => {
            if let Ok(id) = PublicIdentity::from_bytes(rest) {
                assert_eq!(id.to_bytes(), rest);
                // Random certificates never verify.
                assert!(
                    id.verify().is_err()
                        || rest == alice().public().to_bytes()
                        || rest == bob().public().to_bytes()
                );
            }
        }
        _ => {
            let text = String::from_utf8_lossy(rest);
            if let Some(fp) = Fingerprint::parse(&text) {
                assert_eq!(Fingerprint::parse(&fp.to_string()), Some(fp));
            }
            if let Some(a) = RelayAddress::parse(&text) {
                assert_eq!(RelayAddress::parse(&a.to_string()), Some(a));
            }
            if let Some(k) = AccessKey::from_code(&text) {
                assert_eq!(
                    AccessKey::from_code(&k.to_code()).map(|k| k.id()),
                    Some(k.id())
                );
            }
        }
    }
}

/// First byte picks: arbitrary bytes as message 1, as message 2 or as a transport frame; or a
/// real handshake whose message 1, 2 or 3 is changed by the rest (position/value edits).
pub fn link_handshake(data: &[u8]) {
    let Some((&select, rest)) = data.split_first() else {
        return;
    };
    let now = Instant::now();
    match select % 6 {
        0 => {
            if Responder::accept(bob(), rest, |_| alice_known(), |_, _| true).is_ok() {
                // Only a real initiator's message 1 is accepted, and never without the
                // post-quantum suite in the offer.
                let n = usize::from(rest.get(6).copied().unwrap_or(0));
                let offered: Vec<u16> = (0..n)
                    .filter_map(|i| rest.get(7 + 2 * i..9 + 2 * i))
                    .map(|b| u16::from_be_bytes([b[0], b[1]]))
                    .collect();
                assert!(offered.contains(&0x0001), "downgrade accepted");
            }
        }
        1 => {
            let (init, _) = Initiator::start(alice(), bob().public(), &psk(), 5).expect("start");
            assert!(
                init.read_response(rest, now).is_err(),
                "random message 2 accepted"
            );
        }
        2 => {
            let (init, mut m1) =
                Initiator::start(alice(), bob().public(), &psk(), 5).expect("start");
            let changed = apply(&mut m1, rest);
            if let Ok((resp, m2)) = Responder::accept(bob(), &m1, |_| alice_known(), |_, _| true) {
                assert!(!changed, "changed message 1 accepted");
                let done = init.read_response(&m2, now).expect("message 2");
                resp.finish(&done.finish, now).expect("message 3");
            } else {
                assert!(changed, "unchanged message 1 refused");
            }
        }
        3 => {
            let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 5).expect("start");
            let (_, mut m2) =
                Responder::accept(bob(), &m1, |_| alice_known(), |_, _| true).expect("accept");
            let changed = apply(&mut m2, rest);
            assert_eq!(init.read_response(&m2, now).is_ok(), !changed, "message 2");
        }
        4 => {
            let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 5).expect("start");
            let (resp, m2) =
                Responder::accept(bob(), &m1, |_| alice_known(), |_, _| true).expect("accept");
            let mut done = init.read_response(&m2, now).expect("message 2");
            let changed = apply(&mut done.finish, rest);
            assert_eq!(
                resp.finish(&done.finish, now).is_ok(),
                !changed,
                "message 3"
            );
        }
        _ => {
            let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 5).expect("start");
            let (resp, m2) =
                Responder::accept(bob(), &m1, |_| alice_known(), |_, _| true).expect("accept");
            let done = init.read_response(&m2, now).expect("message 2");
            let mut a = done.session;
            let mut b = resp.finish(&done.finish, now).expect("message 3");
            // Arbitrary bytes behind a correct header never authenticate.
            let mut frame = vec![1, 4];
            frame.extend_from_slice(&b.local_index().to_be_bytes());
            frame.extend_from_slice(rest);
            assert!(b.decrypt(&frame, now).is_err(), "forged frame accepted");
            // A real frame, changed, is refused; unchanged, it reads back; a second time, it is a replay.
            let mut f = a.encrypt(rest, now).expect("encrypt");
            let original = f.clone();
            let changed = apply(&mut f, rest);
            match b.decrypt(&f, now) {
                Ok(Incoming::Data(d)) => {
                    assert!(!changed);
                    assert_eq!(d.as_slice(), rest);
                }
                Ok(other) => panic!("unexpected {other:?}"),
                Err(_) => assert!(changed),
            }
            if !changed {
                assert!(b.decrypt(&original, now).is_err(), "replay accepted");
            }
        }
    }
}

/// First byte picks: text as a pairing code, arbitrary bytes as P1 / P2 / P3, or a real
/// pairing whose P1, P2 or P3 is changed by the rest (position/value edits).
pub fn link_pairing(data: &[u8]) {
    let Some((&select, rest)) = data.split_first() else {
        return;
    };
    match select % 7 {
        0 => {
            if let Ok(invite) = PairingInvite::parse(&String::from_utf8_lossy(rest)) {
                let back = PairingInvite::parse(&invite.qr_payload()).expect("QR form");
                assert_eq!(back.rendezvous, invite.rendezvous);
                if let Some(code) = invite.short_code() {
                    assert_eq!(PairingInvite::parse(&code).expect("short form"), invite);
                }
            }
        }
        1 => {
            let invite = PairingInvite::new_short().expect("invite");
            // Anything may get an answer (P1 is not authenticated), but never a record.
            let _ = PairingResponder::new(invite).accept(bob(), rest);
        }
        2 => {
            let invite = PairingInvite::new_short().expect("invite");
            let (init, _) = PairingInitiator::start(invite).expect("start");
            assert!(
                init.read_response(alice(), rest).is_err(),
                "random P2 accepted"
            );
        }
        k => {
            let invite = PairingInvite::new_short().expect("invite");
            let code = invite.short_code().expect("code");
            let responder = PairingResponder::new(invite);
            let (init, mut p1) =
                PairingInitiator::start(PairingInvite::parse(&code).expect("code")).expect("start");
            let mut changed = false;
            if k == 3 {
                changed = apply(&mut p1, rest);
            }
            let Ok((wait, mut p2)) = responder.accept(bob(), &p1) else {
                assert!(changed, "unchanged P1 refused");
                return;
            };
            if k == 4 {
                changed = apply(&mut p2, rest);
            }
            let Ok(done) = init.read_response(alice(), &p2) else {
                assert!(changed, "unchanged P2 refused");
                return;
            };
            assert!(!changed, "changed P1 or P2 accepted");
            let mut p3 = done.finish;
            if k >= 5 {
                changed = apply(&mut p3, rest);
            }
            match wait.finish(bob(), &p3) {
                Ok(record) => {
                    assert!(!changed, "changed P3 accepted");
                    assert_eq!(record.sas, done.record.sas);
                    assert_eq!(record.secret.as_bytes(), done.record.secret.as_bytes());
                }
                Err(_) => assert!(changed, "unchanged P3 refused"),
            }
        }
    }
}

/// The hybrid primitives of the protocol on their own (KEM ML-KEM-1024 + FrodoKEM-1344 +
/// X25519, signature Ed25519 + ML-DSA-87): first byte picks the object, the rest is a list of
/// position/value edits applied to a genuine one (arbitrary lengths are tried too). What the
/// parsers accept encodes back to the same bytes; a changed ciphertext never gives the secret
/// of the original, a changed signature, message or context never verifies, an unchanged one
/// always does.
pub fn hybrid_crypto(data: &[u8]) {
    use patina_link::kem::{KemCiphertext, KemPublicKey, KemSecretKey, KEM_ENCAPS_RANDOMNESS_LEN};
    use patina_link::sign::{Signature, SigningKey, VerifyingKey};

    struct Fixture {
        kem: KemSecretKey,
        ct: KemCiphertext,
        ss: [u8; 32],
        sig_key: SigningKey,
        vk: VerifyingKey,
        sig: Signature,
    }
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    const CONTEXT: &[u8] = b"fuzz";
    const MESSAGE: &[u8] = b"hybrid fuzz message";
    let f = FIXTURE.get_or_init(|| {
        let kem = KemSecretKey::from_seed(&[0x11; 32]);
        let (ct, ss) = kem
            .public_key()
            .encapsulate_derand(&[0x22; KEM_ENCAPS_RANDOMNESS_LEN])
            .expect("encapsulate");
        let sig_key = SigningKey::from_seed(&[0x33; 64]);
        let sig = sig_key.sign(CONTEXT, MESSAGE).expect("sign");
        Fixture {
            kem,
            ct,
            ss: *ss,
            vk: sig_key.verifying_key(),
            sig_key,
            sig,
        }
    });
    let Some((&select, rest)) = data.split_first() else {
        return;
    };
    match select % 6 {
        0 => {
            // Arbitrary bytes: only the exact length can parse, and then reads back unchanged.
            if let Ok(k) = KemPublicKey::from_bytes(rest) {
                assert_eq!(k.as_bytes().as_slice(), rest);
            }
            if let Ok(c) = KemCiphertext::from_bytes(rest) {
                assert_eq!(c.as_bytes().as_slice(), rest);
            }
            if let Ok(k) = VerifyingKey::from_bytes(rest) {
                assert_eq!(k.as_bytes().as_slice(), rest);
            }
            if let Ok(s) = Signature::from_bytes(rest) {
                assert_eq!(s.as_bytes().as_slice(), rest);
            }
        }
        1 => {
            let mut bytes = f.kem.public_key().as_bytes().to_vec();
            apply(&mut bytes, rest);
            if let Ok(k) = KemPublicKey::from_bytes(&bytes) {
                assert_eq!(k.as_bytes().as_slice(), bytes.as_slice());
            }
            // Cut or extended by the first edit byte: never accepted.
            let cut = usize::from(rest.first().copied().unwrap_or(1)).clamp(1, 255);
            let genuine = f.kem.public_key();
            assert!(KemPublicKey::from_bytes(&genuine.as_bytes()[cut..]).is_err());
            assert!(
                KemPublicKey::from_bytes(&[genuine.as_bytes().as_slice(), &[0]].concat()).is_err()
            );
        }
        2 => {
            let mut bytes = f.ct.as_bytes().to_vec();
            let changed = apply(&mut bytes, rest);
            let ct = KemCiphertext::from_bytes(&bytes).expect("length unchanged");
            match f.kem.decapsulate(&ct) {
                // Implicit rejection: another ciphertext never gives the secret of this one.
                Ok(ss) => assert_eq!(*ss == f.ss, !changed, "decapsulation"),
                Err(_) => assert!(changed, "genuine ciphertext refused"),
            }
        }
        3 => {
            let mut bytes = f.sig.as_bytes().to_vec();
            let changed = apply(&mut bytes, rest);
            let sig = Signature::from_bytes(&bytes).expect("length unchanged");
            assert_eq!(
                f.vk.verify(CONTEXT, MESSAGE, &sig).is_ok(),
                !changed,
                "signature"
            );
        }
        4 => {
            // The verifying key changed: never verifies (only an unchanged key does).
            let mut bytes = f.vk.as_bytes().to_vec();
            let changed = apply(&mut bytes, rest);
            let vk = VerifyingKey::from_bytes(&bytes).expect("length unchanged");
            assert_eq!(
                vk.verify(CONTEXT, MESSAGE, &f.sig).is_ok(),
                !changed,
                "verifying key"
            );
        }
        _ => {
            // Context and message from the input: a fresh signature verifies under exactly
            // them; contexts above 255 bytes are refused.
            let (ctx, msg) = rest.split_at(rest.len() / 2);
            match f.sig_key.sign(ctx, msg) {
                Ok(sig) => {
                    assert!(ctx.len() <= 255);
                    f.vk.verify(ctx, msg, &sig).expect("fresh signature");
                    assert!(f.vk.verify(msg, ctx, &sig).is_err() || msg == ctx);
                    assert!(
                        f.vk.verify(CONTEXT, MESSAGE, &sig).is_err()
                            || (ctx, msg) == (CONTEXT, MESSAGE)
                    );
                }
                Err(_) => assert!(ctx.len() > 255),
            }
        }
    }
}
