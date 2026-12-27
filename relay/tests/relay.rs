//! The relay end to end on loopback: a real relay on 127.0.0.1 with a throwaway state folder,
//! blocking clients as Patina would use them.

use patina_relay::client::{Client, Error, Mode, Options};
use patina_relay::codes;
use patina_relay::config::Config;
use patina_relay::identity::{Identity, IDENTITY_FILE};
use patina_relay::server::{self, Relay};
use patina_relay::store::Store;
use patina_relay::wire::{self, Down, Refusal};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    std::fs::write(
        config.state_dir.join(IDENTITY_FILE),
        &*identity.to_file().unwrap(),
    )
    .unwrap();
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
            pq_only: true,
            timeout: Duration::from_secs(10),
        }
    }

    fn store(&self) -> Store {
        Store::open(&self.dir.join("state")).unwrap()
    }

    /// A client that redeemed a fresh invitation.
    fn joined(&self, mode: Mode) -> (Client, zeroize::Zeroizing<String>) {
        let code = self.store().invite("dev", 3600, 1).unwrap();
        let mut client = Client::connect(&self.options(mode)).unwrap();
        let (key, _) = client.redeem(&code).unwrap();
        (client, key)
    }

    fn logs(&self) -> String {
        self.logs.lock().unwrap().join("\n")
    }
}

fn tls() -> Mode {
    Mode::Tls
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
fn a_classical_key_exchange_is_refused_unless_allowed() {
    let classical =
        || patina_relay::tls::provider(vec![rustls::crypto::aws_lc_rs::kx_group::X25519]);
    let strict = start("tls", "", "");
    assert!(raw_handshake(strict.port, classical()).is_err());

    let lenient = start("tls", "pq_only = false", "");
    assert_eq!(
        raw_handshake(lenient.port, classical()).unwrap(),
        rustls::NamedGroup::X25519
    );
    let mut options = lenient.options(tls());
    options.pq_only = false;
    let client = Client::connect(&options).unwrap();
    // Offered both, the hybrid group still wins.
    assert!(client.info.pq);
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
    let (key, id) = client.redeem(&code).unwrap();
    assert_eq!(id, "laptop");
    client.close();

    let mut again = Client::connect(&relay.options(tls())).unwrap();
    assert!(matches!(
        again.redeem(&code),
        Err(Error::Refused(Refusal::Denied))
    ));

    std::thread::sleep(Duration::from_millis(1100));
    let mut later = Client::connect(&relay.options(tls())).unwrap();
    later.auth(&codes::parse_access_key(&key).unwrap()).unwrap();
    assert!(later.max_frame > 0 && later.max_addresses > 0);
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
    let result = client.auth(&[7u8; 32]);
    assert!(matches!(result, Err(Error::Refused(Refusal::Denied))));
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
    let (mut a, _) = relay.joined(tls());
    let (mut b, _) = relay.joined(tls());
    let (sa, sb) = ([1u8; 32], [2u8; 32]);
    let addr_a = a.register(&sa).unwrap();
    let addr_b = b.register(&sb).unwrap();

    a.send(&addr_a, &addr_b, b"sealed frame").unwrap();
    match b.recv().unwrap() {
        Down::Deliver { from, to, payload } => {
            assert_eq!(
                (from, to, payload.as_slice()),
                (addr_a, addr_b, &b"sealed frame"[..])
            );
        }
        other => panic!("{other:?}"),
    }
    b.send(&addr_b, &addr_a, b"answer").unwrap();
    assert!(matches!(a.recv().unwrap(), Down::Deliver { payload, .. } if payload == b"answer"));

    // Nobody online at an address: the sender learns it.
    a.send(&addr_a, &[9; 32], b"x").unwrap();
    assert!(matches!(a.recv().unwrap(), Down::Unreachable { to } if to == [9; 32]));
    // An address held by another connection cannot be taken over.
    assert!(matches!(
        b.register(&sa),
        Err(Error::Refused(Refusal::Taken))
    ));
    // Nor can a connection send from an address that is not its own.
    b.send(&addr_a, &addr_b, b"forged").unwrap();
    assert!(matches!(b.recv(), Err(Error::Refused(Refusal::Protocol))));
    wait_until(|| relay.relay.snapshot().connections == 1);
    // The address of a closed connection is free again.
    let (mut c, _) = relay.joined(tls());
    assert_eq!(c.register(&sb).unwrap(), addr_b);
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
        let addr_a = a.register(&[3; 32]).unwrap();
        let addr_b = b.register(&[4; 32]).unwrap();
        a.send(&addr_a, &addr_b, b"over websocket").unwrap();
        assert!(
            matches!(b.recv().unwrap(), Down::Deliver { payload, .. } if payload == b"over websocket")
        );
    }
}

#[test]
fn a_trusted_proxy_names_the_client_address_for_the_brake() {
    let relay = start(
        "ws",
        "trusted_proxies = [\"127.0.0.1\"]",
        "[limits]\nbrake_base_secs = 30\n",
    );
    let failing = |forwarded: &str| {
        let mut tcp = TcpStream::connect(("127.0.0.1", relay.port)).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let request = tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://localhost:{}/",
            relay.port
        ))
        .map(|mut r| {
            r.headers_mut()
                .insert("x-forwarded-for", forwarded.parse().unwrap());
            r
        })
        .unwrap();
        let (mut ws, _) = tungstenite::client(request, &mut tcp).unwrap();
        ws.send(tungstenite::Message::Binary(
            wire::Up::Hello {
                version: 1,
                nonce: [0; 32],
            }
            .encode()
            .into(),
        ))
        .unwrap();
        let hello = ws.read();
        let _ = hello;
        ws.send(tungstenite::Message::Binary(
            wire::Up::Auth {
                key: zeroize::Zeroizing::new(vec![1; 32]),
            }
            .encode()
            .into(),
        ))
        .unwrap();
        // Braked: the answer comes after the wait, so it is not awaited here.
    };
    failing("198.51.100.7");
    wait_until(|| relay.logs().contains("access denied"));
    // The braked address is the forwarded one, not the proxy: others still get through.
    let (mut ok, _) = relay.joined(Mode::PlainWs { path: "/".into() });
    ok.ping([1; 8]).unwrap();
    assert!(matches!(ok.recv().unwrap(), Down::Pong { data } if data == [1; 8]));
}

#[test]
fn limits_on_connections_addresses_frames_and_idleness() {
    let relay = start(
        "tls",
        "",
        "[limits]\nmax_connections_per_key = 1\nmax_addresses_per_connection = 2\n\
         max_frame_bytes = 4096\nbandwidth_per_key = 8192\nidle_timeout_secs = 2\n",
    );
    let (mut a, key) = relay.joined(tls());
    // A second connection with the same key.
    let mut second = Client::connect(&relay.options(tls())).unwrap();
    let raw = codes::parse_access_key(&key).unwrap();
    assert!(matches!(
        second.auth(&raw),
        Err(Error::Refused(Refusal::Limit))
    ));

    let addr = a.register(&[1; 32]).unwrap();
    a.register(&[2; 32]).unwrap();
    assert!(matches!(
        a.register(&[3; 32]),
        Err(Error::Refused(Refusal::Limit))
    ));

    // Bandwidth: 8 KiB/s with a burst of 8 KiB; 24 KiB need about two seconds more.
    let started = Instant::now();
    for _ in 0..8 {
        a.send(&addr, &addr, &[0u8; 3000]).unwrap();
    }
    a.ping([0; 8]).unwrap();
    loop {
        if let Down::Pong { .. } = a.recv().unwrap() {
            break;
        }
    }
    assert!(
        started.elapsed() >= Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );

    // A frame above the limit ends the connection.
    a.send(&addr, &addr, &[0u8; 5000]).unwrap();
    let mut gone = false;
    for _ in 0..20 {
        match a.recv() {
            Ok(_) => continue,
            Err(_) => {
                gone = true;
                break;
            }
        }
    }
    assert!(gone);

    // An idle connection is closed after idle_timeout_secs.
    wait_until(|| relay.relay.snapshot().connections == 0);
    let mut idle = Client::connect(&relay.options(tls())).unwrap();
    idle.auth(&raw).unwrap();
    let started = Instant::now();
    assert!(idle.recv().is_err());
    assert!(
        started.elapsed() >= Duration::from_secs(2) && started.elapsed() < Duration::from_secs(8)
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
    let (_, id) = client.redeem(&code).unwrap();
    assert!(relay.store().revoke(&id).unwrap());
    let started = Instant::now();
    assert!(client.recv().is_err());
    assert!(started.elapsed() < Duration::from_secs(8));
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

#[test]
fn the_relay_holds_and_logs_no_plaintext_identities_or_addresses() {
    let relay = start("tls", "", "");
    let (mut a, key_a) = relay.joined(tls());
    let (mut b, _) = relay.joined(tls());
    let (sa, sb) = ([0x11u8; 32], [0x22u8; 32]);
    let addr_a = a.register(&sa).unwrap();
    let addr_b = b.register(&sb).unwrap();
    let payload = b"PLAINTEXT-MARKER device identity 0123456789";
    a.send(&addr_a, &addr_b, payload).unwrap();
    assert!(matches!(b.recv().unwrap(), Down::Deliver { .. }));

    // In memory: counts and access key ids, nothing else.
    let snapshot = relay.relay.snapshot();
    assert_eq!(snapshot.connections, 2);
    assert_eq!(snapshot.addresses, 2);
    assert_eq!(
        snapshot.key_ids,
        vec!["dev".to_string(), "dev-2".to_string()]
    );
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
        codes::hex(&addr_a),
        codes::hex(&addr_b),
        codes::hex(&sa),
        codes::hex(payload),
        String::from_utf8_lossy(payload).into_owned(),
        key_a.to_string(),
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
    let store = std::fs::read_to_string(relay.dir.join("state/store.json")).unwrap();
    assert!(!store.contains(&key_a[5..]) && !store.contains(&codes::hex(&addr_a)));
}

#[test]
fn the_example_config_is_valid() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../examples/relay.toml"
    ))
    .unwrap();
    let config = Config::parse(&text).unwrap();
    assert!(config.listen.pq_only);
}

/// Against a relay started elsewhere (the container in CI):
/// `PATINA_RELAY_SMOKE="<port> <fingerprint> <invitation code>"`, relay on 127.0.0.1.
#[test]
#[ignore = "needs a running relay; CI starts the container for it"]
fn external_relay_smoke() {
    let spec = std::env::var("PATINA_RELAY_SMOKE").expect("PATINA_RELAY_SMOKE");
    let [port, fingerprint, code] = spec.split_whitespace().collect::<Vec<_>>()[..] else {
        panic!("PATINA_RELAY_SMOKE: port fingerprint code");
    };
    let options = Options {
        host: "127.0.0.1".into(),
        port: port.parse().unwrap(),
        mode: Mode::Tls,
        fingerprint: fingerprint.into(),
        pq_only: true,
        timeout: Duration::from_secs(10),
    };
    let mut client = Client::connect(&options).unwrap();
    assert!(client.info.pq && client.info.bound);
    let (key, _) = client.redeem(code).unwrap();
    let addr = client.register(&[5; 32]).unwrap();
    client.send(&addr, &addr, b"through the container").unwrap();
    assert!(
        matches!(client.recv().unwrap(), Down::Deliver { payload, .. } if payload == b"through the container")
    );
    client.close();
    let mut again = Client::connect(&options).unwrap();
    again.auth(&codes::parse_access_key(&key).unwrap()).unwrap();
}
