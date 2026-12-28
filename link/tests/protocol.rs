//! End-to-end tests of handshake, session and pairing over in-memory byte messages.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use patina_link::handshake::InitiatorDone;
use patina_link::identity::DeviceIdentity;
use patina_link::pairing::PairingInitiatorDone;
use patina_link::session::{Incoming, Limits};
use patina_link::{
    Error, Initiator, KnownPeer, PairSecret, PairingInitiator, PairingInvite, PairingResponder,
    Responder, Session,
};

fn alice() -> &'static DeviceIdentity {
    static A: OnceLock<DeviceIdentity> = OnceLock::new();
    A.get_or_init(|| DeviceIdentity::generate(1_700_000_000).unwrap())
}

fn bob() -> &'static DeviceIdentity {
    static B: OnceLock<DeviceIdentity> = OnceLock::new();
    B.get_or_init(|| DeviceIdentity::generate(1_700_000_001).unwrap())
}

fn mallory() -> &'static DeviceIdentity {
    static M: OnceLock<DeviceIdentity> = OnceLock::new();
    M.get_or_init(|| DeviceIdentity::generate(1_700_000_002).unwrap())
}

fn psk() -> PairSecret {
    PairSecret::from_bytes(&[42; 32])
}

fn known(id: &DeviceIdentity, last: u64) -> KnownPeer {
    KnownPeer {
        identity: id.public().clone(),
        secret: psk(),
        last_timestamp: last,
    }
}

/// A full handshake alice → bob.
fn connect() -> (Session, Session) {
    let now = Instant::now();
    let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 10).unwrap();
    let (resp, m2) = Responder::accept(
        bob(),
        &m1,
        |fp| (*fp == alice().fingerprint()).then(|| known(alice(), 0)),
        |_, _| true,
    )
    .unwrap();
    assert_eq!(resp.timestamp(), 10);
    let InitiatorDone {
        session,
        finish,
        peer_rotated,
        ..
    } = init.read_response(&m2, now).unwrap();
    assert!(!peer_rotated);
    let bob_session = resp.finish(&finish, now).unwrap();
    (session, bob_session)
}

fn data(i: Incoming) -> Vec<u8> {
    match i {
        Incoming::Data(d) => d.to_vec(),
        other => panic!("expected data, got {other:?}"),
    }
}

#[test]
fn handshake_and_transport() {
    let now = Instant::now();
    let (mut a, mut b) = connect();
    assert_eq!(a.info().peer, bob().fingerprint());
    assert_eq!(b.info().peer, alice().fingerprint());
    assert_eq!(a.info().handshake_hash, b.info().handshake_hash);
    assert!(a.info().suite.is_post_quantum());
    let f = a.encrypt(b"ls -l\n", now).unwrap();
    assert_eq!(data(b.decrypt(&f, now).unwrap()), b"ls -l\n");
    let g = b.encrypt(b"total 0\n", now).unwrap();
    assert_eq!(data(a.decrypt(&g, now).unwrap()), b"total 0\n");
    // Close.
    let c = a.close(now).unwrap();
    assert_eq!(b.decrypt(&c, now).unwrap(), Incoming::Closed);
    assert!(b.encrypt(b"x", now).is_err());
}

#[test]
fn replayed_frames_are_refused() {
    let now = Instant::now();
    let (mut a, mut b) = connect();
    let f1 = a.encrypt(b"one", now).unwrap();
    let f2 = a.encrypt(b"two", now).unwrap();
    assert_eq!(data(b.decrypt(&f2, now).unwrap()), b"two");
    assert_eq!(
        data(b.decrypt(&f1, now).unwrap()),
        b"one",
        "reordering inside the window is fine"
    );
    assert_eq!(b.decrypt(&f1, now), Err(Error::Replay));
    assert_eq!(b.decrypt(&f2, now), Err(Error::Replay));
    assert!(Error::Replay.is_silent());
}

#[test]
fn tampered_frames_fail() {
    let now = Instant::now();
    let (mut a, mut b) = connect();
    let f = a.encrypt(b"secret", now).unwrap();
    for i in 0..f.len() {
        let mut bad = f.clone();
        bad[i] ^= 0x01;
        assert!(b.decrypt(&bad, now).is_err(), "byte {i}");
    }
    assert_eq!(data(b.decrypt(&f, now).unwrap()), b"secret");
}

#[test]
fn replayed_handshake_is_refused() {
    let (_init, m1) = Initiator::start(alice(), bob().public(), &psk(), 20).unwrap();
    // The first time is fine; once bob stored timestamp 20, the same message is a replay.
    assert!(Responder::accept(bob(), &m1, |_| Some(known(alice(), 19)), |_, _| true).is_ok());
    let err = Responder::accept(bob(), &m1, |_| Some(known(alice(), 20)), |_, _| true).unwrap_err();
    assert_eq!(err, Error::Replay);
    assert!(err.is_silent());
}

#[test]
fn unknown_initiator_gets_no_answer() {
    let (_init, m1) = Initiator::start(mallory(), bob().public(), &psk(), 1).unwrap();
    let err = Responder::accept(
        bob(),
        &m1,
        |fp| (*fp == alice().fingerprint()).then(|| known(alice(), 0)),
        |_, _| true,
    )
    .unwrap_err();
    assert_eq!(err, Error::UnknownPeer);
    assert!(err.is_silent());
    // A message for another responder does not even decrypt.
    let (_init, m1) = Initiator::start(alice(), mallory().public(), &psk(), 1).unwrap();
    let err = Responder::accept(bob(), &m1, |_| Some(known(alice(), 0)), |_, _| true).unwrap_err();
    assert!(err.is_silent());
}

/// Nothing a stranger sends to `Responder::accept` is ever answered: every error it can return
/// is silent, a malformed, oversized or downgraded message 1 included.
#[test]
fn every_error_of_message_1_is_silent() {
    let (_init, m1) =
        Initiator::start_offering(alice(), bob().public(), &psk(), 10, &[0x7777]).unwrap();
    let err = Responder::accept(bob(), &m1, |_| Some(known(alice(), 0)), |_, _| true).unwrap_err();
    assert_eq!(err, Error::Downgrade);
    assert!(err.is_silent());
    let (_init, m1) = Initiator::start(alice(), bob().public(), &psk(), 10).unwrap();
    let err =
        Responder::accept(bob(), &m1[..20], |_| Some(known(alice(), 0)), |_, _| true).unwrap_err();
    assert!(matches!(err, Error::Malformed(_)) && err.is_silent());
    for e in [
        Error::Malformed("x"),
        Error::TooLarge,
        Error::UnsupportedVersion(9),
        Error::Downgrade,
        Error::Decrypt,
        Error::BadSignature,
        Error::UnknownPeer,
        Error::Replay,
        Error::State,
        Error::Rng,
        Error::Crypto("x"),
    ] {
        assert!(e.is_silent(), "{e:?}");
    }
    assert!(!Error::Expired.is_silent());
}

/// Message 1 is bound to the pair secret: without it nobody can produce an accepted message 1
/// (and so nobody can push a peer's stored handshake timestamp).
#[test]
fn message_1_needs_the_pair_secret() {
    let wrong = PairSecret::from_bytes(&[1; 32]);
    let (_init, m1) = Initiator::start(alice(), bob().public(), &wrong, 10).unwrap();
    let err = Responder::accept(bob(), &m1, |_| Some(known(alice(), 0)), |_, _| true).unwrap_err();
    assert_eq!(err, Error::Decrypt);
}

/// The responder stores the timestamp when it accepts message 1 (through `remember`), so a
/// recorded message 1 whose handshake never finished gets no second answer; a retry with a new
/// timestamp does.
#[test]
fn message_1_of_an_unfinished_handshake_cannot_be_replayed() {
    use std::cell::Cell;
    let stored = Cell::new(0u64);
    let accept = |m1: &[u8]| {
        Responder::accept(
            bob(),
            m1,
            |_| Some(known(alice(), stored.get())),
            |fp, ts| {
                assert_eq!(*fp, alice().fingerprint());
                let fresh = ts > stored.get();
                if fresh {
                    stored.set(ts);
                }
                fresh
            },
        )
    };
    let (_init, m1) = Initiator::start(alice(), bob().public(), &psk(), 10).unwrap();
    assert!(accept(&m1).is_ok());
    assert_eq!(stored.get(), 10, "stored before message 2");
    assert_eq!(accept(&m1).unwrap_err(), Error::Replay);
    let (_init, retry) = Initiator::start(alice(), bob().public(), &psk(), 11).unwrap();
    assert!(accept(&retry).is_ok());
    // A handshake that lost the race against a newer one under the caller's lock is refused.
    let (_init, m1) = Initiator::start(alice(), bob().public(), &psk(), 12).unwrap();
    let err = Responder::accept(bob(), &m1, |_| Some(known(alice(), 0)), |_, _| false);
    assert_eq!(err.unwrap_err(), Error::Replay);
    // Nothing is stored for a message 1 without the pair secret.
    let wrong = PairSecret::from_bytes(&[1; 32]);
    let (_init, m1) = Initiator::start(alice(), bob().public(), &wrong, 20).unwrap();
    assert!(accept(&m1).is_err());
    assert_eq!(stored.get(), 11);
}

#[test]
fn wrong_pair_secret_fails() {
    // The responder holds another pair secret: message 1 does not decrypt (no answer).
    let (_init, m1) = Initiator::start(alice(), bob().public(), &psk(), 10).unwrap();
    let err = Responder::accept(
        bob(),
        &m1,
        |_| {
            Some(KnownPeer {
                secret: PairSecret::from_bytes(&[1; 32]),
                ..known(alice(), 0)
            })
        },
        |_, _| panic!("nothing is stored"),
    )
    .unwrap_err();
    assert_eq!(err, Error::Decrypt);
    assert!(err.is_silent());
}

#[test]
fn initiator_identity_never_in_plaintext() {
    let (_init, m1) = Initiator::start(alice(), bob().public(), &psk(), 10).unwrap();
    let id = alice().public();
    let fp = alice().fingerprint();
    for needle in [
        &id.root.as_bytes()[..],
        &id.device.signing_key.as_bytes()[..32],
        &id.kem.kem_key.as_bytes()[1568..],
        &fp.0[..],
    ] {
        assert!(
            !m1.windows(needle.len()).any(|w| w == needle),
            "identity bytes visible on the wire"
        );
    }
    // Nor is the responder's identity visible in message 2.
    let (_resp, m2) =
        Responder::accept(bob(), &m1, |_| Some(known(alice(), 0)), |_, _| true).unwrap();
    let rid = bob().public();
    for needle in [
        &rid.root.as_bytes()[..],
        &rid.device.signing_key.as_bytes()[..32],
    ] {
        assert!(!m2.windows(needle.len()).any(|w| w == needle));
    }
}

#[test]
fn tampered_handshake_transcript_fails() {
    let now = Instant::now();
    let (_init, m1) = Initiator::start(alice(), bob().public(), &psk(), 10).unwrap();
    // Any changed byte of message 1 (after the header) makes it undecryptable or invalid.
    for i in [7, 8, 12, 13, 600, 1700, 3300, m1.len() - 1] {
        let mut bad = m1.clone();
        bad[i] ^= 0x01;
        assert!(
            Responder::accept(bob(), &bad, |_| Some(known(alice(), 0)), |_, _| true).is_err(),
            "byte {i}"
        );
    }
    let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 11).unwrap();
    let (_resp, m2) =
        Responder::accept(bob(), &m1, |_| Some(known(alice(), 0)), |_, _| true).unwrap();
    let mut bad = m2.clone();
    bad[9] ^= 0x01; // inside the sender index
    assert!(init.read_response(&bad, now).is_err());
}

#[test]
fn downgrade_is_refused() {
    // An offer without the post-quantum suite is refused by the responder.
    let r = Initiator::start_offering(alice(), bob().public(), &psk(), 10, &[0x7777]);
    let (_init, m1) = r.unwrap();
    assert_eq!(
        Responder::accept(bob(), &m1, |_| Some(known(alice(), 0)), |_, _| true).unwrap_err(),
        Error::Downgrade
    );
    // Removing a suite from the offer on the way changes the transcript: bob cannot decrypt.
    let (_init, m1) =
        Initiator::start_offering(alice(), bob().public(), &psk(), 10, &[0x7777, 0x0001]).unwrap();
    let mut stripped = m1[..6].to_vec();
    stripped.push(1);
    stripped.extend_from_slice(&m1[6 + 1 + 2..]);
    assert!(Responder::accept(bob(), &stripped, |_| Some(known(alice(), 0)), |_, _| true).is_err());
    // A responder choosing a suite the initiator did not offer is refused.
    let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 12).unwrap();
    let (_resp, mut m2) =
        Responder::accept(bob(), &m1, |_| Some(known(alice(), 0)), |_, _| true).unwrap();
    m2[6..8].copy_from_slice(&0x7777u16.to_be_bytes());
    assert_eq!(
        init.read_response(&m2, Instant::now()).unwrap_err(),
        Error::Downgrade
    );
}

#[test]
fn rekey_works_both_sides_and_old_keys_end() {
    let (mut a, mut b) = connect();
    let t0 = Instant::now();
    let limits = Limits {
        rekey_after: Duration::from_secs(10),
        rekey_after_bytes: 100,
        reject_after: Duration::from_secs(20),
        reject_after_bytes: 200,
        rekey_after_messages: 500,
        reject_after_messages: 1000,
    };
    a.set_limits(limits);
    b.set_limits(limits);
    assert!(!a.needs_rekey(t0));
    assert!(a.needs_rekey(t0 + Duration::from_secs(10)), "by time");
    let f = a.encrypt(&[0u8; 100], t0).unwrap();
    b.decrypt(&f, t0).unwrap();
    assert!(a.needs_rekey(t0), "by volume");

    // Initiated by a.
    let old_frame = a.encrypt(b"old epoch", t0).unwrap();
    let req = a.start_rekey(t0).unwrap();
    let reply = match b.decrypt(&req, t0).unwrap() {
        Incoming::Reply(r) => r,
        other => panic!("{other:?}"),
    };
    assert_eq!(b.info().epoch, 1);
    // b still reads a's frames of the old epoch that were under way.
    assert_eq!(data(b.decrypt(&old_frame, t0).unwrap()), b"old epoch");
    assert_eq!(a.decrypt(&reply, t0).unwrap(), Incoming::RekeyDone);
    assert_eq!(a.info().epoch, 1);
    assert!(!a.needs_rekey(t0));
    let f = a.encrypt(b"new epoch", t0).unwrap();
    assert_eq!(data(b.decrypt(&f, t0).unwrap()), b"new epoch");
    let g = b.encrypt(b"back", t0).unwrap();
    assert_eq!(data(a.decrypt(&g, t0).unwrap()), b"back");
    // Once the new epoch is in use, frames of the old one are refused.
    assert!(b.decrypt(&old_frame, t0).is_err());

    // Initiated by b, then both at once (the initiator's request wins).
    let req = b.start_rekey(t0).unwrap();
    let reply = match a.decrypt(&req, t0).unwrap() {
        Incoming::Reply(r) => r,
        other => panic!("{other:?}"),
    };
    assert_eq!(b.decrypt(&reply, t0).unwrap(), Incoming::RekeyDone);
    assert_eq!((a.info().epoch, b.info().epoch), (2, 2));
    let ra = a.start_rekey(t0).unwrap();
    let rb = b.start_rekey(t0).unwrap();
    assert_eq!(a.decrypt(&rb, t0).unwrap(), Incoming::Nothing);
    let reply = match b.decrypt(&ra, t0).unwrap() {
        Incoming::Reply(r) => r,
        other => panic!("{other:?}"),
    };
    assert_eq!(a.decrypt(&reply, t0).unwrap(), Incoming::RekeyDone);
    assert_eq!((a.info().epoch, b.info().epoch), (3, 3));
    let f = b.encrypt(b"ok", t0).unwrap();
    assert_eq!(data(a.decrypt(&f, t0).unwrap()), b"ok");

    // Without a key update, sending stops at the hard limits.
    assert_eq!(
        a.encrypt(b"late", t0 + Duration::from_secs(21)),
        Err(Error::Expired)
    );
}

#[test]
fn identity_rotation_spreads_through_the_handshake() {
    let now = Instant::now();
    let mut a2 =
        DeviceIdentity::from_parts(&alice().secret_bytes(), alice().public().clone()).unwrap();
    a2.rotate_kem_key(1_700_000_500).unwrap();
    let (init, m1) = Initiator::start(&a2, bob().public(), &psk(), 30).unwrap();
    let (resp, m2) =
        Responder::accept(bob(), &m1, |_| Some(known(alice(), 0)), |_, _| true).unwrap();
    assert!(resp.peer_rotated());
    assert!(resp.used_current_kem());
    assert_eq!(resp.peer(), a2.public());
    let done = init.read_response(&m2, now).unwrap();
    resp.finish(&done.finish, now).unwrap();

    // Bob rotates his KEM key; alice still has the old one pinned: the grace key answers.
    let mut b2 = DeviceIdentity::from_parts(&bob().secret_bytes(), bob().public().clone()).unwrap();
    b2.rotate_kem_key(1_700_000_600).unwrap();
    let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 31).unwrap();
    let (resp, m2) = Responder::accept(&b2, &m1, |_| Some(known(alice(), 0)), |_, _| true).unwrap();
    // Bob sees that alice does not hold his current key yet.
    assert!(!resp.used_current_kem());
    let done = init.read_response(&m2, now).unwrap();
    assert!(done.peer_rotated);
    assert_eq!(&done.peer_identity, b2.public());
    resp.finish(&done.finish, now).unwrap();
    // After the grace period the old key no longer answers.
    b2.forget_previous_kem_key();
    let (_init, m1) = Initiator::start(alice(), bob().public(), &psk(), 32).unwrap();
    assert!(Responder::accept(&b2, &m1, |_| Some(known(alice(), 0)), |_, _| true).is_err());
}

fn pair(
    code_for_initiator: &str,
    invite: PairingInvite,
) -> Result<(patina_link::PairingRecord, patina_link::PairingRecord), Error> {
    let responder = PairingResponder::new(invite);
    let (init, p1) = PairingInitiator::start(PairingInvite::parse(code_for_initiator)?)?;
    let (wait, p2) = responder.accept(bob(), &p1)?;
    let PairingInitiatorDone { record, finish } = init.read_response(alice(), &p2)?;
    let bob_record = wait.finish(bob(), &finish)?;
    Ok((record, bob_record))
}

#[test]
fn pairing_with_a_short_code() {
    let invite = PairingInvite::new_short().unwrap();
    let code = invite.short_code().unwrap();
    assert_eq!(code.len(), 14);
    // The rendezvous address belongs to a key both sides derive from the code.
    let key = invite.rendezvous_key().unwrap();
    assert_eq!(key.address(), invite.rendezvous);
    let parsed = PairingInvite::parse(&code).unwrap();
    assert_eq!(parsed.rendezvous_key(), Some(key));
    let (a, b) = pair(&code.to_lowercase(), invite).unwrap();
    assert_eq!(a.peer, *bob().public());
    assert_eq!(b.peer, *alice().public());
    assert_eq!(a.sas, b.sas);
    assert_eq!(a.sas.as_str().len(), 9);
    assert_eq!(a.secret.as_bytes(), b.secret.as_bytes());
}

#[test]
fn pairing_with_a_qr_code_checks_the_fingerprint() {
    let invite = PairingInvite::new_qr(bob().fingerprint(), Some("home relay".into())).unwrap();
    let qr = invite.qr_payload();
    let parsed = PairingInvite::parse(&qr).unwrap();
    assert_eq!(parsed.relay_hint.as_deref(), Some("home relay"));
    // Only the device that made the QR code holds the key of its rendezvous address.
    assert_eq!(parsed.rendezvous, invite.rendezvous);
    assert_eq!(
        invite.rendezvous_key().unwrap().address(),
        invite.rendezvous
    );
    assert!(parsed.rendezvous_key().is_none());
    let (a, b) = pair(&qr, invite.clone()).unwrap();
    assert_eq!(a.sas, b.sas);
    // A QR code naming another device is refused even with the right secret.
    let other = PairingInvite::new_qr(mallory().fingerprint(), None).unwrap();
    let mut forged = PairingInvite::parse(&other.qr_payload()).unwrap();
    forged.rendezvous = invite.rendezvous;
    // Build a QR text with bob's secret but mallory's fingerprint.
    let mut bob_secret = PairingInvite::parse(&qr).unwrap();
    bob_secret.responder = Some(mallory().fingerprint());
    assert_eq!(
        pair(&bob_secret.qr_payload(), invite).unwrap_err(),
        Error::UnknownPeer
    );
}

#[test]
fn wrong_pairing_code_fails_without_leaking() {
    let invite = PairingInvite::new_short().unwrap();
    let code = invite.short_code().unwrap().to_string();
    // Change one character of the secret part.
    let mut wrong: Vec<char> = code.chars().collect();
    let last = wrong.len() - 1;
    wrong[last] = if wrong[last] == '0' { '1' } else { '0' };
    let wrong: String = wrong.into_iter().collect();
    let responder = PairingResponder::new(invite);
    let (init, p1) = PairingInitiator::start(PairingInvite::parse(&wrong).unwrap()).unwrap();
    let (_wait, p2) = responder.accept(bob(), &p1).unwrap();
    assert_eq!(
        init.read_response(alice(), &p2).unwrap_err(),
        Error::Decrypt
    );
    // The responder's identity is not readable in P2.
    let rid = bob().public();
    assert!(!p2.windows(64).any(|w| w == rid.root.as_bytes()));
}

/// The size of every handshake, key update and pairing message with the three-component KEM
/// (FrodoKEM-1344 adds about 21 KiB to each KEM key and ciphertext): each one fits a link frame
/// and, wrapped for the relay, a relay frame, on the byte stream and the WebSocket alike.
#[test]
fn every_message_fits_the_frame_limits() {
    use patina_link::frame::MAX_FRAME_LEN;
    use patina_link::identity::PUBLIC_IDENTITY_LEN;
    use patina_link::kem::{KEM_CIPHERTEXT_LEN, KEM_PUBLIC_LEN};
    use patina_link::relay::{RelayAddress, RelayFrame, StreamDecoder, MAX_RELAY_FRAME_LEN};
    let now = Instant::now();
    let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 10).unwrap();
    let (resp, m2) =
        Responder::accept(bob(), &m1, |_| Some(known(alice(), 0)), |_, _| true).unwrap();
    let done = init.read_response(&m2, now).unwrap();
    let m3 = done.finish.clone();
    let mut a = done.session;
    let mut b = resp.finish(&m3, now).unwrap();
    let rekey = a.start_rekey(now).unwrap();
    let Incoming::Reply(reply) = b.decrypt(&rekey, now).unwrap() else {
        panic!("no rekey reply");
    };
    let invite = PairingInvite::new_short().unwrap();
    let code = invite.short_code().unwrap();
    let (pinit, p1) = PairingInitiator::start(PairingInvite::parse(&code).unwrap()).unwrap();
    let (wait, p2) = PairingResponder::new(invite).accept(bob(), &p1).unwrap();
    let pdone = pinit.read_response(alice(), &p2).unwrap();
    wait.finish(bob(), &pdone.finish).unwrap();

    // Message 1: header, one suite, index, e, skem, encrypted identity and timestamp.
    assert_eq!(
        m1.len(),
        6 + 1 + 2 + 4 + KEM_PUBLIC_LEN + KEM_CIPHERTEXT_LEN + PUBLIC_IDENTITY_LEN + 16 + 8 + 16
    );
    // Message 2: header, suite, index, ekem, encrypted skem, encrypted identity.
    assert_eq!(
        m2.len(),
        6 + 2 + 4 + KEM_CIPHERTEXT_LEN + KEM_CIPHERTEXT_LEN + 16 + PUBLIC_IDENTITY_LEN + 16
    );
    assert_eq!((KEM_PUBLIC_LEN, KEM_CIPHERTEXT_LEN), (23_120, 23_296));
    assert_eq!(PUBLIC_IDENTITY_LEN, 60_316);
    let sizes = [
        ("handshake 1", m1.len()),
        ("handshake 2", m2.len()),
        ("handshake 3", m3.len()),
        ("rekey request", rekey.len()),
        ("rekey reply", reply.len()),
        ("pairing 1", p1.len()),
        ("pairing 2", p2.len()),
        ("pairing 3", pdone.finish.len()),
    ];
    let from = RelayAddress::random().unwrap();
    let to = RelayAddress::random().unwrap();
    for (name, len) in sizes {
        println!("{name}: {len} bytes");
        assert!(len <= MAX_FRAME_LEN, "{name}: {len}");
    }
    for frame in [&m1, &m2, &m3, &rekey, &reply, &p1, &p2, &pdone.finish] {
        let send = RelayFrame::Send {
            from,
            to,
            payload: frame.clone(),
        };
        let bytes = send.encode();
        assert!(bytes.len() <= MAX_RELAY_FRAME_LEN);
        assert_eq!(RelayFrame::decode(&bytes).unwrap(), send);
        let mut d = StreamDecoder::new();
        d.push(&send.encode_stream());
        assert_eq!(d.next_frame().unwrap(), Some(send));
    }
    // The largest message leaves room below the limit, but not so much that the limit could
    // shrink by half.
    let largest = sizes.iter().map(|s| s.1).max().unwrap();
    assert!(largest > MAX_FRAME_LEN / 2);
}

/// A handshake or pairing message whose KEM key or ciphertext lacks the FrodoKEM component
/// (as a two-component build would send it) or any other part is refused, as is one where the
/// component is replaced.
#[test]
fn a_missing_kem_component_is_refused() {
    use patina_link::kem::{FRODO_EK_LEN, KEM_PUBLIC_LEN, MLKEM_CT_LEN, MLKEM_EK_LEN};
    let lookup = |_: &_| Some(known(alice(), 0));
    // Message 1: e starts after header (6), suite count (1), one suite (2) and the index (4).
    let e = 6 + 1 + 2 + 4;
    let (_init, m1) = Initiator::start(alice(), bob().public(), &psk(), 10).unwrap();
    let mut cut = m1.clone();
    cut.drain(e + MLKEM_EK_LEN..e + MLKEM_EK_LEN + FRODO_EK_LEN);
    assert!(matches!(
        Responder::accept(bob(), &cut, lookup, |_, _| true).unwrap_err(),
        Error::Malformed(_)
    ));
    let mut cut = m1.clone();
    cut.drain(e + KEM_PUBLIC_LEN + MLKEM_CT_LEN..e + KEM_PUBLIC_LEN + MLKEM_CT_LEN + 64);
    assert!(Responder::accept(bob(), &cut, lookup, |_, _| true).is_err());
    let mut zeroed = m1.clone();
    zeroed[e + MLKEM_EK_LEN..e + MLKEM_EK_LEN + FRODO_EK_LEN].fill(0);
    assert!(Responder::accept(bob(), &zeroed, lookup, |_, _| true).is_err());
    assert!(Responder::accept(bob(), &m1[..m1.len() - 1], lookup, |_, _| true).is_err());
    // Message 2: the response ciphertext starts after header (6), suite (2) and index (4).
    let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 11).unwrap();
    let (_resp, m2) = Responder::accept(bob(), &m1, lookup, |_, _| true).unwrap();
    let mut cut = m2.clone();
    cut.drain(6 + 2 + 4 + MLKEM_CT_LEN..6 + 2 + 4 + MLKEM_CT_LEN + 100);
    assert!(init.read_response(&cut, Instant::now()).is_err());
    // Pairing message 1: the ephemeral KEM key without its FrodoKEM part.
    let invite = PairingInvite::new_short().unwrap();
    let code = invite.short_code().unwrap();
    let (_pinit, p1) = PairingInitiator::start(PairingInvite::parse(&code).unwrap()).unwrap();
    let mut cut = p1.clone();
    cut.truncate(cut.len() - FRODO_EK_LEN);
    assert!(PairingResponder::new(invite).accept(bob(), &cut).is_err());
}
