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
    let (resp, m2) = Responder::accept(bob(), &m1, |fp| {
        (*fp == alice().fingerprint()).then(|| known(alice(), 0))
    })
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
    assert!(Responder::accept(bob(), &m1, |_| Some(known(alice(), 19))).is_ok());
    let err = Responder::accept(bob(), &m1, |_| Some(known(alice(), 20))).unwrap_err();
    assert_eq!(err, Error::Replay);
    assert!(err.is_silent());
}

#[test]
fn unknown_initiator_gets_no_answer() {
    let (_init, m1) = Initiator::start(mallory(), bob().public(), &psk(), 1).unwrap();
    let err = Responder::accept(bob(), &m1, |fp| {
        (*fp == alice().fingerprint()).then(|| known(alice(), 0))
    })
    .unwrap_err();
    assert_eq!(err, Error::UnknownPeer);
    assert!(err.is_silent());
    // A message for another responder does not even decrypt.
    let (_init, m1) = Initiator::start(alice(), mallory().public(), &psk(), 1).unwrap();
    let err = Responder::accept(bob(), &m1, |_| Some(known(alice(), 0))).unwrap_err();
    assert!(err.is_silent());
}

#[test]
fn wrong_pair_secret_fails() {
    let now = Instant::now();
    let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 10).unwrap();
    let (_resp, m2) = Responder::accept(bob(), &m1, |_| {
        Some(KnownPeer {
            secret: PairSecret::from_bytes(&[1; 32]),
            ..known(alice(), 0)
        })
    })
    .unwrap();
    assert_eq!(init.read_response(&m2, now).unwrap_err(), Error::Decrypt);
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
    let (_resp, m2) = Responder::accept(bob(), &m1, |_| Some(known(alice(), 0))).unwrap();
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
            Responder::accept(bob(), &bad, |_| Some(known(alice(), 0))).is_err(),
            "byte {i}"
        );
    }
    let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 11).unwrap();
    let (_resp, m2) = Responder::accept(bob(), &m1, |_| Some(known(alice(), 0))).unwrap();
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
        Responder::accept(bob(), &m1, |_| Some(known(alice(), 0))).unwrap_err(),
        Error::Downgrade
    );
    // Removing a suite from the offer on the way changes the transcript: bob cannot decrypt.
    let (_init, m1) =
        Initiator::start_offering(alice(), bob().public(), &psk(), 10, &[0x7777, 0x0001]).unwrap();
    let mut stripped = m1[..6].to_vec();
    stripped.push(1);
    stripped.extend_from_slice(&m1[6 + 1 + 2..]);
    assert!(Responder::accept(bob(), &stripped, |_| Some(known(alice(), 0))).is_err());
    // A responder choosing a suite the initiator did not offer is refused.
    let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 12).unwrap();
    let (_resp, mut m2) = Responder::accept(bob(), &m1, |_| Some(known(alice(), 0))).unwrap();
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
    let (resp, m2) = Responder::accept(bob(), &m1, |_| Some(known(alice(), 0))).unwrap();
    assert!(resp.peer_rotated());
    assert_eq!(resp.peer(), a2.public());
    let done = init.read_response(&m2, now).unwrap();
    resp.finish(&done.finish, now).unwrap();

    // Bob rotates his KEM key; alice still has the old one pinned: the grace key answers.
    let mut b2 = DeviceIdentity::from_parts(&bob().secret_bytes(), bob().public().clone()).unwrap();
    b2.rotate_kem_key(1_700_000_600).unwrap();
    let (init, m1) = Initiator::start(alice(), bob().public(), &psk(), 31).unwrap();
    let (resp, m2) = Responder::accept(&b2, &m1, |_| Some(known(alice(), 0))).unwrap();
    let done = init.read_response(&m2, now).unwrap();
    assert!(done.peer_rotated);
    assert_eq!(&done.peer_identity, b2.public());
    resp.finish(&done.finish, now).unwrap();
    // After the grace period the old key no longer answers.
    b2.forget_previous_kem_key();
    let (_init, m1) = Initiator::start(alice(), bob().public(), &psk(), 32).unwrap();
    assert!(Responder::accept(&b2, &m1, |_| Some(known(alice(), 0))).is_err());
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
