//! The relay end to end on loopback: a real relay on 127.0.0.1 with a throwaway state folder,
//! blocking clients as Patina would use them.

use patina_link::frame::MAX_FRAME_LEN;
use patina_link::relay::{Guard, RelayAddress, RelayError, RelayFrame, RELAY_PROTOCOL_VERSION};
use patina_link::{AccessKey, AddressKey};
use patina_relay::client::{Client, Error, Mode, Options};
use patina_relay::codes;
use patina_relay::config::Config;
use patina_relay::identity::{Identity, IDENTITY_FILE};
use patina_relay::server::{self, Relay};
use patina_relay::store::Store;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::WebSocket;

struct TestRelay {
    runtime: Option<tokio::runtime::Runtime>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    relay: Arc<Relay>,
    port: u16,
    dir: PathBuf,
    logs: Arc<Mutex<Vec<String>>>,
    fingerprint: String,
}

impl Drop for TestRelay {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_secs(2));
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "patina-relay-test-{}-{}",
        std::process::id(),
        codes::hex(codes::random::<6>().as_ref())
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A relay in `mode` with `extra` config lines (listen keys first, then other tables).
fn start(mode: &str, listen_extra: &str, rest: &str) -> TestRelay {
    let dir = temp_dir();
    let text = format!(
        "state_dir = \"state\"\n[listen]\naddress = \"127.0.0.1:0\"\nmode = \"{mode}\"\n\
         {listen_extra}\n{rest}"
    );
    std::fs::write(dir.join("relay.toml"), &text).unwrap();
    let config = Config::load(&dir.join("relay.toml")).unwrap();
    let store = Store::open(&config.state_dir).unwrap();
    let identity = Identity::generate().unwrap();
    std::fs::write(config.state_dir.join(IDENTITY_FILE), &*identity.to_file()).unwrap();
    let fingerprint = identity.fingerprint();
    let logs = Arc::new(Mutex::new(Vec::new()));
    let sink_logs = Arc::clone(&logs);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (relay, port) = runtime.block_on(async {
        let listener = server::bind(&config.listen).unwrap();
        let port = listener.local_addr().unwrap().port();
        let relay = Arc::new(
            Relay::new(
                config,
                identity,
                store,
                Arc::new(move |line: &str| sink_logs.lock().unwrap().push(line.to_string())),
            )
            .unwrap(),
        );
        tokio::spawn(Arc::clone(&relay).serve(listener, async {
            let _ = stopped.await;
        }));
        (relay, port)
    });
    TestRelay {
        runtime: Some(runtime),
        stop: Some(stop),
        relay,
        port,
        dir,
        logs,
        fingerprint,
    }
}

impl TestRelay {
    fn options(&self, mode: Mode) -> Options {
        Options {
            host: "localhost".into(),
            port: self.port,
            mode,
            fingerprint: self.fingerprint.clone(),
            timeout: Duration::from_secs(10),
        }
    }

    fn store(&self) -> Store {
        Store::open(&self.dir.join("state")).unwrap()
    }

    /// A client that redeemed a fresh invitation.
    fn joined(&self, mode: Mode) -> (Client, AccessKey) {
        let code = self.store().invite("dev", 3600, 1).unwrap();
        let mut client = Client::connect(&self.options(mode)).unwrap();
        let key = client.redeem(&code).unwrap();
        (client, key)
    }

    fn logs(&self) -> String {
        self.logs.lock().unwrap().join("\n")
    }
}

fn tls() -> Mode {
    Mode::Tls
}

/// Registers the address of a fresh key that is also the device's own.
fn fresh(client: &mut Client) -> Result<RelayAddress, Error> {
    let key = AddressKey::generate().unwrap();
    client.register(&key, &key)
}

fn wait_until(what: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !what() {
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn tls_negotiates_the_strongest_hybrid_post_quantum_group() {
    let relay = start("tls", "", "");
    let client = Client::connect(&relay.options(tls())).unwrap();
    assert_eq!(client.info.group.as_deref(), Some("secp384r1MLKEM1024"));
    assert!(client.info.pq && client.info.bound);
    assert_eq!(client.info.fingerprint, relay.fingerprint);

    // A client that prefers X25519MLKEM768 still gets a hybrid group.
    let provider =
        patina_relay::tls::provider(vec![rustls::crypto::aws_lc_rs::kx_group::X25519MLKEM768]);
    let group = raw_handshake(relay.port, provider).unwrap();
    assert_eq!(group, rustls::NamedGroup::X25519MLKEM768);
}

/// A TLS handshake with `provider`; the negotiated group, or the error.
fn raw_handshake(
    port: u16,
    provider: rustls::crypto::CryptoProvider,
) -> Result<rustls::NamedGroup, String> {
    #[derive(Debug)]
    struct AnyCert;
    impl rustls::client::danger::ServerCertVerifier for AnyCert {
        fn verify_server_cert(
            &self,
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &[rustls::pki_types::CertificateDer<'_>],
            _: &rustls::pki_types::ServerName<'_>,
            _: &[u8],
            _: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _: &[u8],
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            rustls::crypto::aws_lc_rs::default_provider()
                .signature_verification_algorithms
                .supported_schemes()
        }
    }
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCert))
        .with_no_client_auth();
    let mut conn =
        rustls::ClientConnection::new(Arc::new(config), "localhost".try_into().unwrap()).unwrap();
    let mut tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    while conn.is_handshaking() {
        conn.complete_io(&mut tcp).map_err(|e| e.to_string())?;
    }
    Ok(conn.negotiated_key_exchange_group().unwrap().name())
}

#[test]
fn a_classical_key_exchange_is_refused_in_every_tls_mode() {
    use rustls::crypto::aws_lc_rs::kx_group;
    for mode in ["tls", "wss"] {
        let relay = start(mode, "", "");
        for group in [kx_group::X25519, kx_group::SECP384R1, kx_group::SECP256R1] {
            let classical = patina_relay::tls::provider(vec![group]);
            assert!(raw_handshake(relay.port, classical).is_err(), "{mode}");
        }
        // Offered both, the hybrid group is taken.
        let both = patina_relay::tls::provider(vec![kx_group::X25519, kx_group::X25519MLKEM768]);
        assert_eq!(
            raw_handshake(relay.port, both).unwrap(),
            rustls::NamedGroup::X25519MLKEM768
        );
    }
}

#[test]
fn a_wrong_pinned_identity_stops_before_the_access_key() {
    let relay = start("tls", "", "");
    let mut options = relay.options(tls());
    options.fingerprint = Identity::generate().unwrap().fingerprint();
    assert!(matches!(Client::connect(&options), Err(Error::Identity)));
    assert!(!relay.logs().contains("denied"));
}

#[test]
fn an_invitation_is_redeemed_once_and_its_key_works_later() {
    let relay = start("tls", "", "[limits]\nbrake_base_secs = 1\n");
    let code = relay.store().invite("laptop", 3600, 1).unwrap();
    let mut client = Client::connect(&relay.options(tls())).unwrap();
    let key = client.redeem(&code).unwrap();
    let stored = relay.store().read().unwrap().keys;
    assert_eq!(stored[0].id, "laptop");
    assert_eq!(stored[0].verifier, codes::hex(&key.verifier()));
    client.close();

    let mut again = Client::connect(&relay.options(tls())).unwrap();
    assert!(matches!(
        again.redeem(&code),
        Err(Error::Refused(RelayError::AccessDenied))
    ));

    // After the brake (one second, then as long again without answers).
    std::thread::sleep(Duration::from_millis(2100));
    let mut later = Client::connect(&relay.options(tls())).unwrap();
    later.auth(&key).unwrap();
}

#[test]
fn an_access_key_from_the_config_works_and_a_wrong_proof_is_refused() {
    let key = AccessKey::generate().unwrap();
    let relay = start(
        "tls",
        "",
        &format!(
            "[[access_keys]]\nid = \"pc\"\nverifier = \"{}\"\n",
            codes::hex(&key.verifier())
        ),
    );
    let mut client = Client::connect(&relay.options(tls())).unwrap();
    client.auth(&key).unwrap();
    client.ping(1).unwrap();
    assert_eq!(client.recv().unwrap(), RelayFrame::Pong(1));
    assert_eq!(relay.relay.snapshot().key_ids, ["pc"]);

    // A proof signed for another connection (other nonce and challenge) is refused.
    let mut other = Client::connect(&relay.options(tls())).unwrap();
    let stale = key.auth(&[0; 32], &[0; 32], b"", None).unwrap();
    other.send_frame(&stale).unwrap();
    assert!(matches!(
        other.recv(),
        Err(Error::Refused(RelayError::AccessDenied))
    ));
}

#[test]
fn an_unknown_access_key_is_refused_and_braked() {
    let relay = start(
        "tls",
        "",
        "[limits]\nbrake_base_secs = 2\nbrake_max_secs = 8\n",
    );
    let mut client = Client::connect(&relay.options(tls())).unwrap();
    let started = Instant::now();
    let result = client.auth(&AccessKey::generate().unwrap());
    assert!(matches!(
        result,
        Err(Error::Refused(RelayError::AccessDenied))
    ));
    assert!(started.elapsed() >= Duration::from_secs(2));
    // During the brake the address gets no answer at all.
    let mut options = relay.options(tls());
    options.timeout = Duration::from_secs(3);
    assert!(Client::connect(&options).is_err());
    assert!(relay.logs().contains("access denied"));
}

#[test]
fn frames_are_forwarded_between_addresses_only() {
    let relay = start("tls", "", "");
    let (mut a, access_a) = relay.joined(tls());
    let (mut b, _) = relay.joined(tls());
    let (own_a, own_b) = (
        AddressKey::generate().unwrap(),
        AddressKey::generate().unwrap(),
    );
    let addr_a = a.register(&own_a, &own_a).unwrap();
    let addr_b = b.register(&own_b, &own_b).unwrap();

    a.send(&addr_a, &addr_b, b"sealed frame").unwrap();
    assert_eq!(
        b.recv().unwrap(),
        RelayFrame::Deliver {
            from: addr_a,
            to: addr_b,
            payload: b"sealed frame".to_vec()
        }
    );
    b.send(&addr_b, &addr_a, b"answer").unwrap();
    assert!(
        matches!(a.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"answer")
    );
    // A link frame of the largest size passes (handshake messages are about 107 KB).
    let big = vec![0xa5; MAX_FRAME_LEN];
    b.send(&addr_b, &addr_a, &big).unwrap();
    assert!(matches!(a.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == big));

    // Nobody online at an address: the sender learns it.
    let nobody = RelayAddress::random().unwrap();
    a.send(&addr_a, &nobody, b"x").unwrap();
    assert_eq!(a.recv().unwrap(), RelayFrame::Unreachable(nobody));
    // A connection cannot send from an address that is not its own.
    b.send(&addr_a, &addr_b, b"forged").unwrap();
    assert!(matches!(
        b.recv(),
        Err(Error::Refused(RelayError::NotRegistered))
    ));
    b.close();
    wait_until(|| relay.relay.snapshot().connections == 1);
    let (mut b, _) = relay.joined(tls());
    assert_eq!(b.register(&own_b, &own_b).unwrap(), addr_b);

    // Another client cannot take a held address over, even with its address key (anyone can
    // derive the rendezvous key of a typed pairing code): its first holder keeps it.
    assert!(matches!(
        b.register(&own_a, &own_b),
        Err(Error::Refused(RelayError::AddressInUse))
    ));
    b.send(&addr_b, &addr_a, b"to the first holder").unwrap();
    assert!(
        matches!(a.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"to the first holder")
    );

    // The same device takes its address over from an old connection (back from sleep before
    // the old one timed out): frames go to the new one, and the old one is closed.
    let mut a2 = Client::connect(&relay.options(tls())).unwrap();
    a2.auth(&access_a).unwrap();
    assert_eq!(a2.register(&own_a, &own_a).unwrap(), addr_a);
    b.send(&addr_b, &addr_a, b"to the new holder").unwrap();
    assert!(
        matches!(a2.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"to the new holder")
    );
    assert!(a.recv().is_err(), "the old connection is closed");
    b.send(&addr_b, &addr_a, b"still here").unwrap();
    assert!(
        matches!(a2.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"still here")
    );
    a2.close();
    b.close();
    wait_until(|| relay.relay.snapshot().connections == 0);
    // The address of a closed connection is free again.
    let (mut c, _) = relay.joined(tls());
    assert_eq!(c.register(&own_b, &own_b).unwrap(), addr_b);
}

/// Connects once the brake on this address has run out.
fn connect_after_brake(relay: &TestRelay) -> Client {
    let mut options = relay.options(tls());
    options.timeout = Duration::from_secs(2);
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        match Client::connect(&options) {
            Ok(client) => return client,
            Err(_) => assert!(Instant::now() < end, "still braked"),
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A registration of `key` on `client`'s connection with another guard (`None`: none, as an
/// older client sends it).
fn with_guard(client: &Client, key: &AddressKey, guard: Option<Guard>) -> RelayFrame {
    let RelayFrame::Register {
        address,
        public,
        signature,
        ..
    } = client.registration(key, key).unwrap()
    else {
        panic!()
    };
    RelayFrame::Register {
        address,
        public,
        signature,
        guard,
    }
}

fn guard_of(frame: RelayFrame) -> Option<Guard> {
    let RelayFrame::Register { guard, .. } = frame else {
        panic!()
    };
    guard
}

#[test]
fn a_held_address_is_taken_over_only_with_the_guard_of_its_device() {
    let relay = start(
        "tls",
        "",
        "[limits]\nbrake_base_secs = 1\nbrake_max_secs = 1\nidle_timeout_secs = 600\n",
    );
    let (mut a, shared) = relay.joined(tls());
    // A device's own address and a contact address, whose key its paired device knows too.
    let (own_a, contact) = (
        AddressKey::generate().unwrap(),
        AddressKey::generate().unwrap(),
    );
    let addr_a = a.register(&own_a, &own_a).unwrap();
    let addr_c = a.register(&contact, &own_a).unwrap();

    // The paired device uses the same access key and derives the contact key: no takeover
    // without the device's guard, neither with its own guard nor without one.
    let mut b = Client::connect(&relay.options(tls())).unwrap();
    b.auth(&shared).unwrap();
    let own_b = AddressKey::generate().unwrap();
    let addr_b = b.register(&own_b, &own_b).unwrap();
    assert!(matches!(
        b.register(&contact, &own_b),
        Err(Error::Refused(RelayError::AddressInUse))
    ));
    b.send_frame(&with_guard(&b, &contact, None)).unwrap();
    assert!(matches!(
        b.recv(),
        Err(Error::Refused(RelayError::AddressInUse))
    ));
    b.send(&addr_b, &addr_c, b"to the holder").unwrap();
    assert!(
        matches!(a.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"to the holder")
    );

    // The device itself, with a newly redeemed access key while its old connection is still
    // open: its registrations take both addresses over at once and close the old connection.
    let (mut a2, fresh_key) = relay.joined(tls());
    assert_ne!(fresh_key.verifier(), shared.verifier());
    let started = Instant::now();
    assert_eq!(a2.register(&own_a, &own_a).unwrap(), addr_a);
    assert_eq!(a2.register(&contact, &own_a).unwrap(), addr_c);
    assert!(a.recv().is_err(), "the old connection is closed");
    assert!(
        started.elapsed() < Duration::from_secs(300),
        "no idle timeout"
    );
    b.send(&addr_b, &addr_c, b"to the new holder").unwrap();
    assert!(
        matches!(a2.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"to the new holder")
    );

    // The same registration again on the holding connection is answered, never a takeover of
    // itself: the connection stays.
    assert_eq!(a2.register(&contact, &own_a).unwrap(), addr_c);
    b.send(&addr_b, &addr_c, b"still held").unwrap();
    assert!(
        matches!(a2.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"still held")
    );

    // An address registered without a guard (an older client) is never taken over.
    let legacy = AddressKey::generate().unwrap();
    a2.send_frame(&with_guard(&a2, &legacy, None)).unwrap();
    assert_eq!(a2.recv().unwrap(), RelayFrame::Registered(legacy.address()));
    assert!(matches!(
        b.register(&legacy, &legacy),
        Err(Error::Refused(RelayError::AddressInUse))
    ));

    // A guard signed for another connection does not count: the device's genuine one from
    // a2's connection, spliced into b's registration, is a wrong proof (denied, braked).
    let genuine = guard_of(a2.registration(&contact, &own_a).unwrap());
    b.send_frame(&with_guard(&b, &contact, genuine)).unwrap();
    assert!(matches!(
        b.recv(),
        Err(Error::Refused(RelayError::AccessDenied))
    ));
    // Nor does the whole registration, replayed on another connection.
    let mut c = connect_after_brake(&relay);
    c.auth(&shared).unwrap();
    c.send_frame(&a2.registration(&contact, &own_a).unwrap())
        .unwrap();
    assert!(matches!(
        c.recv(),
        Err(Error::Refused(RelayError::AccessDenied))
    ));
    b.close();
    let mut d = connect_after_brake(&relay);
    d.auth(&shared).unwrap();
    let from = fresh(&mut d).unwrap();
    d.send(&from, &addr_c, b"still the device").unwrap();
    assert!(
        matches!(a2.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"still the device")
    );
}

#[test]
fn an_address_is_claimed_only_with_its_key() {
    let relay = start(
        "tls",
        "",
        "[limits]\nbrake_base_secs = 1\nbrake_max_secs = 1\n",
    );
    let (mut owner, access) = relay.joined(tls());
    let own = AddressKey::generate().unwrap();
    let addr = owner.register(&own, &own).unwrap();
    assert_eq!(addr, own.address());
    owner.close();
    let (mut thief, thief_access) = relay.joined(tls());
    wait_until(|| relay.relay.snapshot().addresses == 0);

    // The address is free, but a thief with a valid access key cannot claim it with another
    // key: the address is not the hash of that key. The refusal comes after the brake's wait,
    // ends the connection and brakes the client address.
    let RelayFrame::Register {
        public, signature, ..
    } = AddressKey::generate()
        .unwrap()
        .register(None, &[0; 32], &[0; 32], b"")
        .unwrap()
    else {
        panic!()
    };
    let started = Instant::now();
    thief
        .send_frame(&RelayFrame::Register {
            address: addr,
            public,
            signature,
            guard: None,
        })
        .unwrap();
    assert!(matches!(
        thief.recv(),
        Err(Error::Refused(RelayError::AccessDenied))
    ));
    assert!(started.elapsed() >= Duration::from_secs(1));
    wait_until(|| relay.relay.snapshot().connections == 0);
    assert!(relay.logs().contains("register denied key=dev"));
    let mut options = relay.options(tls());
    options.timeout = Duration::from_secs(1);
    assert!(Client::connect(&options).is_err(), "braked");

    // Nor with the owner's public key and a registration signed for another connection.
    let mut thief = connect_after_brake(&relay);
    thief.auth(&thief_access).unwrap();
    let stale = own.register(Some(&own), &[0; 32], &[0; 32], b"").unwrap();
    thief.send_frame(&stale).unwrap();
    assert!(matches!(
        thief.recv(),
        Err(Error::Refused(RelayError::AccessDenied))
    ));
    wait_until(|| relay.relay.snapshot().connections == 0);
    assert_eq!(relay.relay.snapshot().addresses, 0);

    // The owner gets the address back after a reconnect, and frames reach it.
    let mut owner = connect_after_brake(&relay);
    owner.auth(&access).unwrap();
    assert_eq!(owner.register(&own, &own).unwrap(), addr);
    let (mut other, _) = relay.joined(tls());
    let from = fresh(&mut other).unwrap();
    other.send(&from, &addr, b"for the owner").unwrap();
    assert!(
        matches!(owner.recv().unwrap(), RelayFrame::Deliver { payload, to, .. } if payload == b"for the owner" && to == addr)
    );
}

/// A connection waiting out the brake after a denied registration (up to minutes) still holds
/// the addresses it registered before: the revocation of its key ends it at once.
#[test]
fn a_revoked_key_ends_its_connection_also_while_a_denied_registration_is_braked() {
    let relay = start(
        "tls",
        "",
        "[limits]\nbrake_base_secs = 120\nbrake_max_secs = 120\n",
    );
    let (mut thief, _) = relay.joined(tls());
    fresh(&mut thief).unwrap();
    assert_eq!(relay.relay.snapshot().addresses, 1);
    let RelayFrame::Register {
        public, signature, ..
    } = AddressKey::generate()
        .unwrap()
        .register(None, &[0; 32], &[0; 32], b"")
        .unwrap()
    else {
        panic!()
    };
    thief
        .send_frame(&RelayFrame::Register {
            address: AddressKey::generate().unwrap().address(),
            public,
            signature,
            guard: None,
        })
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !relay.logs().contains("register denied key=dev") {
        assert!(Instant::now() < end, "no denied registration");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(relay.store().revoke("dev").unwrap());
    let revoked = Instant::now();
    while relay.relay.snapshot().connections != 0 || relay.relay.snapshot().addresses != 0 {
        assert!(
            revoked.elapsed() < Duration::from_secs(30),
            "the braked connection outlived the revocation"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn websocket_modes_carry_the_same_protocol() {
    for (mode, client_mode) in [
        (
            "wss",
            Mode::Wss {
                path: "/relay".into(),
            },
        ),
        ("ws", Mode::PlainWs { path: "/".into() }),
    ] {
        let relay = start(mode, "", "");
        let (mut a, _) = relay.joined(client_mode.clone());
        let (mut b, _) = relay.joined(client_mode.clone());
        assert_eq!(a.info.bound, mode == "wss");
        assert_eq!(a.info.pq, mode == "wss");
        let (own_a, own_b) = (
            AddressKey::generate().unwrap(),
            AddressKey::generate().unwrap(),
        );
        let addr_a = a.register(&own_a, &own_a).unwrap();
        let addr_b = b.register(&own_b, &own_b).unwrap();
        a.send(&addr_a, &addr_b, b"over websocket").unwrap();
        assert!(
            matches!(b.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"over websocket")
        );
        // A link frame of the largest size passes (handshake messages are about 107 KB).
        let big = vec![0x5a; MAX_FRAME_LEN];
        a.send(&addr_a, &addr_b, &big).unwrap();
        assert!(matches!(b.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == big));
    }
}

/// A WebSocket client through a trusted proxy on loopback that sends the header lines
/// `headers` (in order) and then a wrong access proof. Whether it got a hello.
fn fail_behind_proxy(relay: &TestRelay, headers: &[(&str, &str)]) -> bool {
    let mut tcp = TcpStream::connect(("127.0.0.1", relay.port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut request = tungstenite::client::IntoClientRequest::into_client_request(format!(
        "ws://localhost:{}/",
        relay.port
    ))
    .unwrap();
    for (name, value) in headers {
        let name = tungstenite::http::HeaderName::from_bytes(name.as_bytes()).unwrap();
        request.headers_mut().append(name, value.parse().unwrap());
    }
    let Ok((mut ws, _)) = tungstenite::client(request, &mut tcp) else {
        return false;
    };
    let nonce = [3; 32];
    if ws
        .send(tungstenite::Message::Binary(
            RelayFrame::ClientHello {
                version: RELAY_PROTOCOL_VERSION,
                nonce,
            }
            .encode()
            .into(),
        ))
        .is_err()
    {
        return false;
    }
    let Ok(tungstenite::Message::Binary(hello)) = ws.read() else {
        return false;
    };
    let RelayFrame::Hello { challenge, .. } = RelayFrame::decode(&hello).unwrap() else {
        panic!("no hello")
    };
    let proof = AccessKey::generate()
        .unwrap()
        .auth(&nonce, &challenge, b"", None)
        .unwrap();
    ws.send(tungstenite::Message::Binary(proof.encode().into()))
        .unwrap();
    true
}

#[test]
fn a_trusted_proxy_names_the_client_address_for_the_brake() {
    let relay = start(
        "ws",
        "trusted_proxies = [\"127.0.0.1\"]",
        "[limits]\nbrake_base_secs = 30\n",
    );
    // A client behind the proxy (X-Forwarded-For) fails once.
    assert!(fail_behind_proxy(&relay, &[(XFF, "198.51.100.7")]));
    wait_until(|| relay.logs().contains("access denied"));
    // The braked address is the forwarded one, not the proxy: others still get through.
    let (mut ok, _) = relay.joined(Mode::PlainWs { path: "/".into() });
    ok.ping(7).unwrap();
    assert_eq!(ok.recv().unwrap(), RelayFrame::Pong(7));
    assert!(!fail_behind_proxy(&relay, &[(XFF, "198.51.100.7")]));
}

#[test]
fn an_ipv4_mapped_trusted_proxy_is_the_same_address() {
    let relay = start(
        "ws",
        "trusted_proxies = [\"::ffff:127.0.0.1\"]",
        "[limits]\nbrake_base_secs = 30\n",
    );
    assert!(fail_behind_proxy(&relay, &[(XFF, "::ffff:198.51.100.7")]));
    wait_until(|| relay.logs().contains("access denied"));
    // The proxy is trusted, and the braked client is 198.51.100.7 however it is written.
    assert!(fail_behind_proxy(&relay, &[(XFF, "203.0.113.9")]));
    assert!(!fail_behind_proxy(&relay, &[(XFF, "198.51.100.7")]));
}

const XFF: &str = "x-forwarded-for";

#[test]
fn a_client_cannot_choose_its_forwarded_address() {
    let relay = start(
        "ws",
        "trusted_proxies = [\"127.0.0.1\"]",
        "[limits]\nbrake_base_secs = 30\n",
    );
    // The client sends its own header line naming someone else; the proxy appends a line of
    // its own (as HAProxy's `option forwardfor` does) with the real address.
    assert!(fail_behind_proxy(
        &relay,
        &[(XFF, "203.0.113.9"), (XFF, "198.51.100.7")]
    ));
    wait_until(|| relay.logs().contains("access denied"));
    // The real address is braked, the one the client named is not.
    assert!(!fail_behind_proxy(&relay, &[(XFF, "198.51.100.7")]));
    assert!(fail_behind_proxy(&relay, &[(XFF, "203.0.113.9")]));
}

#[test]
fn only_the_configured_forwarded_header_counts() {
    let relay = start(
        "ws",
        "trusted_proxies = [\"127.0.0.1\"]",
        "[limits]\nbrake_base_secs = 30\n",
    );
    // The proxy names clients in X-Forwarded-For (the default); an X-Real-IP line the client
    // sent itself does not count: this request is the proxy's own address.
    assert!(fail_behind_proxy(&relay, &[("x-real-ip", "203.0.113.9")]));
    wait_until(|| relay.logs().contains("access denied"));
    assert!(fail_behind_proxy(&relay, &[(XFF, "203.0.113.9")]));
    assert!(!fail_behind_proxy(&relay, &[]));

    // Configured for X-Real-IP, a client's X-Forwarded-For does not count.
    let relay = start(
        "ws",
        "trusted_proxies = [\"127.0.0.1\"]\nforwarded_header = \"x-real-ip\"",
        "[limits]\nbrake_base_secs = 30\n",
    );
    assert!(fail_behind_proxy(
        &relay,
        &[(XFF, "203.0.113.9"), ("x-real-ip", "198.51.100.7")]
    ));
    wait_until(|| relay.logs().contains("access denied"));
    assert!(!fail_behind_proxy(&relay, &[("x-real-ip", "198.51.100.7")]));
    assert!(fail_behind_proxy(&relay, &[("x-real-ip", "203.0.113.9")]));
}

/// A plain WebSocket client to `port` that has written `pings` ping frames (and then a client
/// hello) straight to the socket without reading anything.
fn ping_flood(port: u16, pings: usize) -> WebSocket<TcpStream> {
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let (mut ws, _) = tungstenite::client(format!("ws://localhost:{port}/"), tcp).unwrap();
    // Masked with a zero key, so the payload stays as it is.
    let mut ping = vec![0x89, 0x80 | 125, 0, 0, 0, 0];
    ping.extend_from_slice(&[7; 125]);
    let hello = RelayFrame::ClientHello {
        version: RELAY_PROTOCOL_VERSION,
        nonce: [1; 32],
    }
    .encode();
    let mut bulk = ping.repeat(pings);
    bulk.extend_from_slice(&[0x82, 0x80 | hello.len() as u8, 0, 0, 0, 0]);
    bulk.extend_from_slice(&hello);
    // A relay that hangs up first (its handshake time ran out while a loaded machine was still
    // writing) is what a short handshake time asks for: the caller checks the outcome.
    if let Err(err) = ws.get_mut().write_all(&bulk) {
        assert!(
            matches!(
                err.kind(),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe
            ),
            "{err}"
        );
    }
    ws
}

#[test]
fn a_ping_flood_from_a_client_that_does_not_read_is_not_buffered() {
    let relay = start("ws", "", "[limits]\nhandshake_timeout_secs = 60\n");
    let pings = 400_000;
    let mut ws = ping_flood(relay.port, pings);
    // Pongs the relay could not write were not all kept for later. Its hello ends them, or, on
    // a slow machine, its hang-up (the flood outlasted the handshake time or its buffer): the
    // pongs that came before still count.
    let mut pongs = 0;
    loop {
        match ws.read() {
            Ok(tungstenite::Message::Pong(_)) => pongs += 1,
            Ok(tungstenite::Message::Binary(_) | tungstenite::Message::Close(_))
            | Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::Io(_)) => break,
            other => panic!("{other:?}"),
        }
    }
    assert!(pongs < pings / 2, "{pongs} pongs buffered");
}

#[test]
fn a_client_that_does_not_read_gives_its_slot_back_after_the_handshake_time() {
    let relay = start(
        "ws",
        "",
        "[limits]\nhandshake_timeout_secs = 1\nmax_connections_per_ip = 1\n",
    );
    // The relay's writes to this client stall: it never reads, nor proves access.
    let stalled = ping_flood(relay.port, 400_000);
    let mut options = relay.options(Mode::PlainWs { path: "/".into() });
    options.timeout = Duration::from_secs(2);
    wait_until(|| Client::connect(&options).is_ok());
    drop(stalled);
}

/// A WebSocket frame from a client, masked with a zero key.
fn masked(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x80 | opcode];
    match payload.len() {
        n @ 0..=125 => out.push(0x80 | n as u8),
        n => {
            out.push(0x80 | 126);
            out.extend_from_slice(&u16::try_from(n).unwrap().to_be_bytes());
        }
    }
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(payload);
    out
}

#[test]
fn an_access_proof_cut_off_by_the_handshake_time_gives_the_key_slot_back() {
    let key = AccessKey::generate().unwrap();
    let relay = start(
        "ws",
        "",
        &format!(
            "[limits]\nhandshake_timeout_secs = 2\nmax_connections_per_key = 1\n\
             [[access_keys]]\nid = \"pc\"\nverifier = \"{}\"\n",
            codes::hex(&key.verifier())
        ),
    );
    // A valid proof, sent after pings whose pongs fill the way back: the relay accepts the
    // key but cannot write its answer before the handshake time runs out.
    let tcp = TcpStream::connect(("127.0.0.1", relay.port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let (mut ws, _) = tungstenite::client(format!("ws://localhost:{}/", relay.port), tcp).unwrap();
    let nonce = [5; 32];
    ws.send(tungstenite::Message::Binary(
        RelayFrame::ClientHello {
            version: RELAY_PROTOCOL_VERSION,
            nonce,
        }
        .encode()
        .into(),
    ))
    .unwrap();
    let tungstenite::Message::Binary(hello) = ws.read().unwrap() else {
        panic!("no hello")
    };
    let RelayFrame::Hello { challenge, .. } = RelayFrame::decode(&hello).unwrap() else {
        panic!("no hello")
    };
    let mut bulk = masked(0x9, &[7; 125]).repeat(400_000);
    bulk.extend_from_slice(&masked(
        0x2,
        &key.auth(&nonce, &challenge, b"", None).unwrap().encode(),
    ));
    // The relay may end the connection at the handshake time while this still writes (a
    // loaded machine does it often): a reset is the expected end here, not a failure.
    let _ = ws.get_mut().write_all(&bulk);
    std::thread::sleep(Duration::from_secs(5));
    drop(ws);
    // The key's only connection slot is free again.
    let mut options = relay.options(Mode::PlainWs { path: "/".into() });
    options.timeout = Duration::from_secs(3);
    let mut client = Client::connect(&options).unwrap();
    client.auth(&key).unwrap();
}

#[test]
fn limits_on_connections_addresses_frames_and_idleness() {
    let relay = start(
        "tls",
        "",
        "[limits]\nmax_connections_per_key = 1\nmax_addresses_per_connection = 2\n\
         bandwidth_per_key = 131136\nidle_timeout_secs = 2\n",
    );
    let (mut a, key) = relay.joined(tls());
    // A second connection with the same key.
    let mut second = Client::connect(&relay.options(tls())).unwrap();
    assert!(matches!(
        second.auth(&key),
        Err(Error::Refused(RelayError::LimitReached))
    ));

    let addr = fresh(&mut a).unwrap();
    fresh(&mut a).unwrap();
    assert!(matches!(
        fresh(&mut a),
        Err(Error::Refused(RelayError::LimitReached))
    ));

    // Bandwidth: 128 KiB/s with a burst of as much; 400 KB need about two seconds more.
    let started = Instant::now();
    for _ in 0..4 {
        a.send(&addr, &addr, &[0u8; 100_000]).unwrap();
    }
    a.ping(0).unwrap();
    while a.recv().unwrap() != RelayFrame::Pong(0) {}
    assert!(
        started.elapsed() >= Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );

    // A frame above the protocol limit ends the connection.
    // (The relay may close before the whole frame is written, so the write itself may fail.)
    let _ = a.send(&addr, &addr, &vec![0u8; MAX_FRAME_LEN + 1024]);
    let gone = (0..20).any(|_| a.recv().is_err());
    assert!(gone);

    // An idle connection is closed after idle_timeout_secs.
    wait_until(|| relay.relay.snapshot().connections == 0);
    // The clock starts before the connection: the relay's idle timer starts before the
    // authentication ends, so starting it after auth() could measure just under 2 s.
    let started = Instant::now();
    let mut idle = Client::connect(&relay.options(tls())).unwrap();
    idle.auth(&key).unwrap();
    assert!(idle.recv().is_err());
    assert!(
        started.elapsed() >= Duration::from_secs(2) && started.elapsed() < Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn connections_per_client_address_and_handshake_time_are_limited() {
    let relay = start(
        "tls",
        "",
        "[limits]\nmax_connections_per_ip = 1\nhandshake_timeout_secs = 1\n",
    );
    let first = Client::connect(&relay.options(tls())).unwrap();
    let mut options = relay.options(tls());
    options.timeout = Duration::from_secs(3);
    assert!(Client::connect(&options).is_err());
    drop(first);
    // A client that says nothing is dropped after the handshake time.
    wait_until(|| Client::connect(&options).is_ok());
    let mut silent = TcpStream::connect(("127.0.0.1", relay.port)).unwrap();
    silent
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let started = Instant::now();
    let mut buf = [0u8; 16];
    assert!(matches!(silent.read(&mut buf), Ok(0) | Err(_)));
    assert!(started.elapsed() < Duration::from_secs(4));
    let _ = silent.write_all(b"late");
}

#[test]
fn a_revoked_key_ends_its_connections() {
    let relay = start("tls", "", "");
    let code = relay.store().invite("phone", 3600, 1).unwrap();
    let mut client = Client::connect(&relay.options(tls())).unwrap();
    client.redeem(&code).unwrap();
    assert!(relay.store().revoke("phone").unwrap());
    let started = Instant::now();
    assert!(client.recv().is_err());
    assert!(started.elapsed() < Duration::from_secs(8));
}

/// A client that redeemed an invitation named `name` and gives up after a second (so a flood of
/// frames ends when the relay stops taking them). On a loaded machine the set-up itself may
/// take that second: it is tried again with a new invitation.
fn impatient(relay: &TestRelay, name: &str) -> Client {
    let mut options = relay.options(tls());
    options.timeout = Duration::from_secs(1);
    let mut last = None;
    for _ in 0..10 {
        let code = relay.store().invite(name, 3600, 1).unwrap();
        let set_up = Client::connect(&options).and_then(|mut client| {
            client.redeem(&code)?;
            Ok(client)
        });
        match set_up {
            Ok(client) => return client,
            Err(error) => last = Some(error),
        }
    }
    panic!("no client after ten tries: {last:?}");
}

/// Sends large frames from `from` to `to` until the relay stops taking them.
fn flood(client: &mut Client, from: &RelayAddress, to: &RelayAddress) {
    for _ in 0..200 {
        if client.send(from, to, &[0u8; 120_000]).is_err() {
            break;
        }
    }
}

#[test]
fn a_revoked_key_ends_its_connections_also_when_they_stop_reading() {
    let relay = start("tls", "", "[limits]\nbandwidth_per_key = 104857600\n");
    let code = relay.store().invite("phone", 3600, 1).unwrap();
    let mut phone = Client::connect(&relay.options(tls())).unwrap();
    phone.redeem(&code).unwrap();
    let to = fresh(&mut phone).unwrap();
    // Another device floods the phone, which reads nothing: the relay's writes to it stall.
    let mut other = impatient(&relay, "dev");
    let from = fresh(&mut other).unwrap();
    flood(&mut other, &from, &to);
    std::thread::sleep(Duration::from_secs(1));
    assert!(relay.store().revoke("phone").unwrap());
    wait_until(|| relay.relay.snapshot().key_ids == ["dev"]);
    drop(phone);
}

#[test]
fn a_revoked_key_ends_its_connections_also_while_a_receiver_is_slow() {
    let relay = start("tls", "", "[limits]\nbandwidth_per_key = 104857600\n");
    // A receiver that reads nothing: frames for it wait in the relay.
    let (mut slow, _) = relay.joined(tls());
    let to = fresh(&mut slow).unwrap();
    let mut phone = impatient(&relay, "phone");
    let from = fresh(&mut phone).unwrap();
    flood(&mut phone, &from, &to);
    std::thread::sleep(Duration::from_secs(1));
    // The phone's frames wait for the receiver; its revocation still ends it at once: within
    // the sweep (2 s) and the close (2 s), well before a frame gives up on the receiver (10 s).
    assert!(relay.store().revoke("phone").unwrap());
    let started = Instant::now();
    while relay.relay.snapshot().key_ids != ["dev"] {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "still connected"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        started.elapsed() < Duration::from_secs(9),
        "{:?}",
        started.elapsed()
    );
    drop((phone, slow));
}

/// Every file below `dir`, relative.
fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(
                files(&path)
                    .into_iter()
                    .map(|f| format!("{}/{f}", path.file_name().unwrap().to_string_lossy())),
            );
        } else {
            out.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    out.sort();
    out
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Two paired devices run the real end-to-end handshake and a session through the relay. The
/// relay holds and logs nothing but counts and access key ids, and nothing it forwards contains
/// an identity, a fingerprint or the plaintext.
#[test]
fn the_relay_sees_no_plaintext_or_identities() {
    use patina_link::identity::DeviceIdentity;
    use patina_link::session::Incoming;
    use patina_link::{Initiator, InitiatorDone, KnownPeer, PairSecret, Responder};

    let relay = start("tls", "", "");
    let (mut a, key_a) = relay.joined(tls());
    let (mut b, _) = relay.joined(tls());
    let (own_a, own_b) = (
        AddressKey::generate().unwrap(),
        AddressKey::generate().unwrap(),
    );
    let addr_a = a.register(&own_a, &own_a).unwrap();
    let addr_b = b.register(&own_b, &own_b).unwrap();

    let alice = DeviceIdentity::generate(1_700_000_000).unwrap();
    let bob = DeviceIdentity::generate(1_700_000_001).unwrap();
    let psk = || PairSecret::from_bytes(&[42; 32]);
    let now = Instant::now();
    // Everything the relay gets to see from the devices, frame by frame.
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut via_relay =
        |from: &mut Client, to: &mut Client, f: &RelayAddress, t: &RelayAddress, data: &[u8]| {
            seen.push(data.to_vec());
            from.send(f, t, data).unwrap();
            match to.recv().unwrap() {
                RelayFrame::Deliver { payload, .. } => payload,
                other => panic!("{other:?}"),
            }
        };
    let (init, m1) = Initiator::start(&alice, bob.public(), &psk(), 10).unwrap();
    let m1 = via_relay(&mut a, &mut b, &addr_a, &addr_b, &m1);
    let (resp, m2) = Responder::accept(
        &bob,
        &m1,
        |fp| {
            (*fp == alice.fingerprint()).then(|| KnownPeer {
                identity: alice.public().clone(),
                secret: psk(),
                last_timestamp: 0,
            })
        },
        |_, _| true,
    )
    .unwrap();
    let m2 = via_relay(&mut b, &mut a, &addr_b, &addr_a, &m2);
    let InitiatorDone {
        mut session,
        finish,
        ..
    } = init.read_response(&m2, now).unwrap();
    let finish = via_relay(&mut a, &mut b, &addr_a, &addr_b, &finish);
    let mut bob_session = resp.finish(&finish, now).unwrap();
    let secret = b"PLAINTEXT-MARKER cat /etc/shadow";
    let sealed = session.encrypt(secret, now).unwrap();
    let sealed = via_relay(&mut a, &mut b, &addr_a, &addr_b, &sealed);
    assert!(
        matches!(bob_session.decrypt(&sealed, now).unwrap(), Incoming::Data(d) if d.as_slice() == secret)
    );

    let identities = [
        alice.public().to_bytes(),
        bob.public().to_bytes(),
        alice.fingerprint().to_string().into_bytes(),
        bob.fingerprint().to_string().into_bytes(),
    ];
    for frame in &seen {
        assert!(!contains(frame, secret), "plaintext seen by the relay");
        for id in &identities {
            // Any 32-byte piece of an identity (a public key, a root key) would show it.
            assert!(
                !id.chunks(32)
                    .filter(|c| c.len() == 32)
                    .any(|c| contains(frame, c)),
                "identity material seen by the relay"
            );
        }
    }

    // In memory: counts and access key ids, nothing else.
    let snapshot = relay.relay.snapshot();
    assert_eq!(snapshot.connections, 2);
    assert_eq!(snapshot.addresses, 2);
    assert_eq!(snapshot.key_ids, ["dev", "dev-2"]);
    a.close();
    b.close();
    wait_until(|| relay.relay.snapshot().connections == 0);

    // The start line names the relay's own listening address; every other line is checked.
    let logs: String = relay
        .logs()
        .lines()
        .filter(|l| !l.contains(" listening on "))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(logs.contains("session key=dev "));
    for secret in [
        addr_a.to_string(),
        addr_b.to_string(),
        codes::hex(&addr_a.0),
        "PLAINTEXT".to_string(),
        key_a.to_code().to_string(),
        alice.fingerprint().to_string(),
        "127.0.0.1".to_string(),
    ] {
        assert!(!logs.contains(&secret), "the log shows {secret}");
    }
    // On disk: the config, the identity key, the store with hashes and its lock; nothing else.
    assert_eq!(
        files(&relay.dir),
        [
            "relay.toml",
            "state/identity.key",
            "state/store.json",
            "state/store.lock"
        ]
    );
    let store = std::fs::read(relay.dir.join("state/store.json")).unwrap();
    assert!(!contains(&store, codes::hex(key_a.as_bytes()).as_bytes()));
    assert!(!contains(&store, addr_a.to_string().as_bytes()));
}

#[test]
fn the_example_config_is_valid() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../examples/relay.toml"
    ))
    .unwrap();
    Config::parse(&text).unwrap();
}

/// Against a relay started elsewhere (the container in CI):
/// `PATINA_RELAY_SMOKE="<port> <fingerprint> <invitation code> [<admin code>]"`, relay on
/// 127.0.0.1. With an admin code the device then makes the team with a folder and one object,
/// so the relay writes its team log and an object file (CI backs them up in the container).
#[test]
#[ignore = "needs a running relay; CI starts the container for it"]
fn external_relay_smoke() {
    let spec = std::env::var("PATINA_RELAY_SMOKE").expect("PATINA_RELAY_SMOKE");
    let fields = spec.split_whitespace().collect::<Vec<_>>();
    let (port, fingerprint, code, admin_code) = match fields[..] {
        [port, fingerprint, code] => (port, fingerprint, code, None),
        [port, fingerprint, code, admin] => (port, fingerprint, code, Some(admin)),
        _ => panic!("PATINA_RELAY_SMOKE: port fingerprint code [admin-code]"),
    };
    let options = Options {
        host: "127.0.0.1".into(),
        port: port.parse().unwrap(),
        mode: Mode::Tls,
        fingerprint: fingerprint.into(),
        timeout: Duration::from_secs(10),
    };
    let mut client = Client::connect(&options).unwrap();
    assert!(client.info.pq && client.info.bound);
    let key = client.redeem(code).unwrap();
    let addr = fresh(&mut client).unwrap();
    client.send(&addr, &addr, b"through the container").unwrap();
    assert!(
        matches!(client.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"through the container")
    );
    client.close();
    let mut again = Client::connect(&options).unwrap();
    again.auth(&key).unwrap();
    if let Some(admin_code) = admin_code {
        team_smoke(&mut again, &key, admin_code);
    }
}

/// What the container smoke does with an admin code, here against a relay in-process: the
/// team log and an object file exist afterwards, so a backup makes hard links of both.
#[test]
fn the_smoke_team_leaves_a_log_and_an_object_for_the_backup() {
    let relay = start("tls", "", "");
    let (mut client, key) = relay.joined(tls());
    let code = relay.store().new_admin_code().unwrap();
    team_smoke(&mut client, &key, &code);
    let file = relay.dir.join("smoke.backup");
    let summary = patina_relay::backup::backup(&relay.dir.join("state"), &file).unwrap();
    assert_eq!((summary.log_entries, summary.objects), (4, 1));
    assert!(summary.skipped.is_empty());
}

/// The team as Patina makes it, in short: genesis with the admin code, a storage key, a root
/// folder with its key handed to the device itself, and one object in it.
fn team_smoke(client: &mut Client, key: &AccessKey, admin_code: &str) {
    use patina_link::kem::KemSecretKey;
    use patina_link::team::crypto::{
        key_commitment, seal_name, wrap_folder_key, Envelope, FolderKey, Kind, Plaintext,
    };
    use patina_link::team::wire::{Reply, Request};
    use patina_link::team::{
        relay_fingerprint, Action, AdminCode, Features, MemberId, Proposal, Settings,
    };
    fn ask(client: &mut Client, req: &Request) -> Reply {
        Reply::decode(&client.team_request(7, &req.encode()).unwrap()).unwrap()
    }
    fn append(client: &mut Client, key: &AccessKey, action: Action, code: Option<AdminCode>) {
        let fp = relay_fingerprint(client.identity().unwrap());
        let Reply::Status(s) = ask(client, &Request::Status) else {
            panic!("status")
        };
        let now = patina_relay::store::now();
        let proposal = Proposal::sign_as_actor(key, &fp, s.next_seq, s.head, now, action).unwrap();
        let reply = ask(
            client,
            &Request::Append {
                proposal,
                admin_code: code,
            },
        );
        assert!(matches!(reply, Reply::Appended { .. }), "{reply:?}");
    }
    let fp = relay_fingerprint(client.identity().unwrap());
    let me = MemberId(key.verifier());
    let settings = Settings {
        default_features: Features::ALL,
        ..Settings::default()
    };
    let code = AdminCode::parse(admin_code).expect("admin code");
    append(client, key, Action::Genesis { settings }, Some(code));
    let storage = KemSecretKey::generate().unwrap();
    let kem_public = storage.public_key();
    append(
        client,
        key,
        Action::StorageKey {
            kem_public: kem_public.clone(),
        },
        None,
    );
    let (folder, object) = ([1; 16], [2; 16]);
    let folder_key = FolderKey::generate().unwrap();
    append(
        client,
        key,
        Action::Folder {
            id: folder,
            parent: None,
            epoch: 0,
            name_rev: 0,
            name_sealed: seal_name(&folder_key, &folder, 0, 0, "ci").unwrap(),
            commit: Some(key_commitment(&folder_key, &fp, &folder, 0)),
        },
        None,
    );
    let wrapped = wrap_folder_key(&folder_key, &kem_public, &fp, &folder, 0, &me).unwrap();
    append(
        client,
        key,
        Action::FolderKey {
            folder,
            epoch: 0,
            recipient: me,
            wrapped,
            commit: None,
        },
        None,
    );
    let plain = Plaintext {
        kind: Kind::Snippet,
        name: "ci".into(),
        body: b"through the container".to_vec().into(),
    };
    let envelope = Envelope::seal(key, &folder_key, &fp, folder, object, 1, 0, &plain).unwrap();
    let reply = ask(
        client,
        &Request::Put {
            envelope,
            base_version: 0,
        },
    );
    assert_eq!(reply, Reply::Stored { version: 1 });
}

/// A hand-made relay that sends the first frame after its hello in two halves with a pause:
/// the client's read timeout strikes in the middle, the next `recv` completes the frame.
#[test]
fn a_frame_split_across_a_read_timeout_is_completed_later() {
    use patina_link::relay::relay_hello;
    let identity = Identity::generate().unwrap();
    let fingerprint = identity.fingerprint();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = patina_relay::tls::server_config().unwrap();
    let addr = RelayAddress::random().unwrap();
    let server = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let conn = rustls::ServerConnection::new(config).unwrap();
        let mut tls = rustls::StreamOwned::new(conn, tcp);
        let mut len = [0u8; 4];
        tls.read_exact(&mut len).unwrap();
        let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
        tls.read_exact(&mut body).unwrap();
        let RelayFrame::ClientHello { nonce, .. } = RelayFrame::decode(&body).unwrap() else {
            panic!("no client hello")
        };
        let exporter = tls
            .conn
            .export_keying_material(
                [0u8; patina_relay::tls::EXPORTER_LEN],
                patina_relay::tls::EXPORTER_LABEL,
                None,
            )
            .unwrap();
        let (hello, _) = relay_hello(identity.key(), &nonce, &exporter).unwrap();
        tls.write_all(&hello.encode_stream()).unwrap();
        tls.flush().unwrap();
        let frame = RelayFrame::Deliver {
            from: addr,
            to: addr,
            payload: vec![7; 5000],
        }
        .encode_stream();
        tls.write_all(&frame[..2000]).unwrap();
        tls.flush().unwrap();
        std::thread::sleep(Duration::from_millis(600));
        tls.write_all(&frame[2000..]).unwrap();
        tls.flush().unwrap();
        std::thread::sleep(Duration::from_millis(300));
    });
    let options = Options {
        host: "127.0.0.1".into(),
        port,
        mode: Mode::Tls,
        fingerprint,
        timeout: Duration::from_secs(5),
    };
    let mut client = Client::connect(&options).unwrap();
    client
        .set_read_timeout(Some(Duration::from_millis(150)))
        .unwrap();
    let mut timeouts = 0;
    let frame = loop {
        match client.recv() {
            Ok(frame) => break frame,
            Err(Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                timeouts += 1;
                assert!(timeouts < 40);
            }
            Err(e) => panic!("{e}"),
        }
    };
    assert!(
        timeouts >= 2,
        "the timeout struck in the middle of the frame"
    );
    assert!(matches!(frame, RelayFrame::Deliver { payload, .. } if payload == vec![7; 5000]));
    server.join().unwrap();
}

#[test]
fn a_probe_shows_the_fingerprint_without_a_pin_but_checks_the_signature() {
    let relay = start("tls", "", "");
    let mut options = relay.options(tls());
    options.fingerprint = String::new();
    let info = Client::probe(&options).unwrap();
    assert_eq!(info.fingerprint, relay.fingerprint);
    assert!(info.pq && info.bound);
    // Probing sends nothing beyond the client hello: no access attempt, no brake.
    assert!(!relay.logs().contains("denied"));
    // The fingerprint from the probe then works as the pin.
    options.fingerprint = info.fingerprint;
    Client::connect(&options).unwrap();
}

#[test]
fn the_invitation_link_carries_the_pin() {
    use patina_relay::client::{Invitation, InviteMode};
    let relay = start("tls", "", "");
    let code = relay.store().invite("tablet", 3600, 1).unwrap();
    let link = format!(
        "patina-relay://127.0.0.1:{}?mode=tls&fp={}&code={}",
        relay.port,
        relay.fingerprint.replace(':', ""),
        code.as_str()
    );
    let inv = Invitation::parse(&link).unwrap();
    assert_eq!(inv.mode, InviteMode::Tls);
    let options = Options {
        host: inv.host,
        port: inv.port,
        mode: Mode::Tls,
        fingerprint: inv.fingerprint,
        timeout: Duration::from_secs(10),
    };
    let mut client = Client::connect(&options).unwrap();
    client.redeem(&inv.code).unwrap();
}

#[test]
fn a_client_of_protocol_version_1_gets_a_clear_refusal() {
    let relay = start("ws", "", "");
    let tcp = TcpStream::connect(("127.0.0.1", relay.port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let (mut ws, _) = tungstenite::client(format!("ws://localhost:{}/", relay.port), tcp).unwrap();
    let hello = RelayFrame::ClientHello {
        version: 1,
        nonce: [1; 32],
    };
    ws.send(tungstenite::Message::Binary(hello.encode().into()))
        .unwrap();
    let answer = loop {
        match ws.read().unwrap() {
            tungstenite::Message::Binary(b) => break RelayFrame::decode(&b).unwrap(),
            _ => continue,
        }
    };
    assert_eq!(answer, RelayFrame::Error(RelayError::UnsupportedVersion));
    // And the relay hangs up.
    loop {
        match ws.read() {
            Ok(tungstenite::Message::Close(_)) | Err(_) => break,
            Ok(_) => continue,
        }
    }
}

/// What a hand-made relay answers to a client hello (nonce, TLS exporter).
type Answer = dyn FnOnce(&Identity, [u8; 32], &[u8]) -> RelayFrame + Send;

/// A hand-made relay on TLS that answers the client hello with `answer(nonce, exporter)`.
fn fake_relay(
    identity: Identity,
    answer: impl FnOnce(&Identity, [u8; 32], &[u8]) -> RelayFrame + Send + 'static,
) -> (u16, std::thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = patina_relay::tls::server_config().unwrap();
    let server = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let conn = rustls::ServerConnection::new(config).unwrap();
        let mut tls = rustls::StreamOwned::new(conn, tcp);
        let mut len = [0u8; 4];
        tls.read_exact(&mut len).unwrap();
        let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
        tls.read_exact(&mut body).unwrap();
        let RelayFrame::ClientHello { nonce, .. } = RelayFrame::decode(&body).unwrap() else {
            panic!("no client hello")
        };
        let exporter = tls
            .conn
            .export_keying_material(
                [0u8; patina_relay::tls::EXPORTER_LEN],
                patina_relay::tls::EXPORTER_LABEL,
                None,
            )
            .unwrap();
        let frame = answer(&identity, nonce, &exporter);
        tls.write_all(&frame.encode_stream()).unwrap();
        tls.flush().unwrap();
        std::thread::sleep(Duration::from_millis(200));
    });
    (port, server)
}

#[test]
fn a_relay_of_another_protocol_version_is_named_as_such() {
    // An older relay answers with its own version; a newer one refuses ours.
    let older = |identity: &Identity, nonce: [u8; 32], exporter: &[u8]| {
        let (hello, _) = patina_link::relay::relay_hello(identity.key(), &nonce, exporter).unwrap();
        let RelayFrame::Hello {
            challenge,
            bound,
            identity,
            signature,
            ..
        } = hello
        else {
            panic!()
        };
        RelayFrame::Hello {
            version: 1,
            challenge,
            bound,
            identity,
            signature,
        }
    };
    let newer =
        |_: &Identity, _: [u8; 32], _: &[u8]| RelayFrame::Error(RelayError::UnsupportedVersion);
    let answers: [Box<Answer>; 2] = [Box::new(older), Box::new(newer)];
    for answer in answers {
        let identity = Identity::generate().unwrap();
        let fingerprint = identity.fingerprint();
        let (port, server) = fake_relay(identity, answer);
        let options = Options {
            host: "127.0.0.1".into(),
            port,
            mode: Mode::Tls,
            fingerprint,
            timeout: Duration::from_secs(5),
        };
        let err = Client::connect(&options).err().unwrap();
        assert!(matches!(err, Error::Version), "{err:?}");
        assert!(err
            .to_string()
            .contains("update Patina and patina-relay together"));
        server.join().unwrap();
    }
}

#[test]
fn a_stranger_claiming_another_version_gets_an_identity_warning() {
    // Someone in between with their own key answers like an older relay: the pin is checked
    // before the version, so Patina warns about the identity instead of advising an update.
    let older = |identity: &Identity, nonce: [u8; 32], exporter: &[u8]| {
        let (hello, _) = patina_link::relay::relay_hello(identity.key(), &nonce, exporter).unwrap();
        let RelayFrame::Hello {
            challenge,
            bound,
            identity,
            signature,
            ..
        } = hello
        else {
            panic!()
        };
        RelayFrame::Hello {
            version: 1,
            challenge,
            bound,
            identity,
            signature,
        }
    };
    let stranger = Identity::generate().unwrap();
    let (port, server) = fake_relay(stranger, older);
    let options = Options {
        host: "127.0.0.1".into(),
        port,
        mode: Mode::Tls,
        fingerprint: Identity::generate().unwrap().fingerprint(),
        timeout: Duration::from_secs(5),
    };
    let err = Client::connect(&options).err().unwrap();
    assert!(matches!(err, Error::Identity), "{err:?}");
    server.join().unwrap();
}

#[test]
fn team_requests_are_answered_with_their_id() {
    let relay = start("tls", "", "");
    let (mut a, _) = relay.joined(tls());
    let malformed =
        patina_link::team::wire::Reply::Error(patina_link::team::wire::ReplyError::Malformed)
            .encode();
    let reply = a.team_request(5, b"status").unwrap();
    assert_eq!(reply, malformed);
    // A body beyond the cap never leaves the client.
    let big = vec![0; patina_link::relay::MAX_TEAM_BODY_LEN + 1];
    assert!(a.team_request(6, &big).is_err());
    // The largest body passes, and the connection still forwards frames afterwards.
    let max = vec![1; patina_link::relay::MAX_TEAM_BODY_LEN];
    assert_eq!(a.team_request(7, &max).unwrap(), malformed);
    let (mut b, _) = relay.joined(tls());
    let (addr_a, addr_b) = (fresh(&mut a).unwrap(), fresh(&mut b).unwrap());
    a.send(&addr_a, &addr_b, b"after team").unwrap();
    assert!(
        matches!(b.recv().unwrap(), RelayFrame::Deliver { payload, .. } if payload == b"after team")
    );
    // A reply frame sent by a device is not a request.
    a.send_frame(&RelayFrame::TeamReply {
        id: 1,
        body: vec![],
    })
    .unwrap();
    assert!(matches!(
        a.recv(),
        Err(Error::Refused(RelayError::Malformed))
    ));
}
