// SPDX-License-Identifier: GPL-3.0-or-later
//! The relay connections against real relays on loopback (the `patina-relay` server in this
//! process) and against a classical-only TLS relay made here.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use patina_link::relay::{relay_hello, RelayFrame};
use patina_link::sign::SigningKey;
use patina_relay::config::Config;
use patina_relay::identity::{Identity, IDENTITY_FILE};
use patina_relay::server::{self, Relay as Server};
use patina_relay::store::Store;

use super::*;
use crate::remote::paths::access::{AccessStore, Credentials, MemoryStore};
use crate::remote::paths::pool::tests::{fast, wait_for};
use crate::remote::paths::pool::{Pool, RelayState, Setup};
use crate::remote::paths::Via;
use crate::test_dir::TempDir;

/// A real relay on 127.0.0.1; stopped when dropped.
pub(crate) struct TestRelay {
    runtime: Option<tokio::runtime::Runtime>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    port: u16,
    state: PathBuf,
    fingerprint: String,
    _dir: TempDir,
}

impl Drop for TestRelay {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_secs(2));
        }
    }
}

pub(crate) fn start(mode: &str) -> TestRelay {
    let dir = TempDir::new();
    let text =
        format!("state_dir = \"state\"\n[listen]\naddress = \"127.0.0.1:0\"\nmode = \"{mode}\"\n");
    std::fs::write(dir.path().join("relay.toml"), text).unwrap();
    let config = Config::load(&dir.path().join("relay.toml")).unwrap();
    let state = config.state_dir.clone();
    let store = Store::open(&state).unwrap();
    let identity = Identity::generate().unwrap();
    std::fs::write(state.join(IDENTITY_FILE), &*identity.to_file()).unwrap();
    let fingerprint = identity.fingerprint();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let port = runtime.block_on(async {
        let listener = server::bind(&config.listen).unwrap();
        let port = listener.local_addr().unwrap().port();
        let relay = Arc::new(Server::new(config, identity, store, Arc::new(|_: &str| {})).unwrap());
        tokio::spawn(relay.serve(listener, async {
            let _ = stopped.await;
        }));
        port
    });
    TestRelay {
        runtime: Some(runtime),
        stop: Some(stop),
        port,
        state,
        fingerprint,
        _dir: dir,
    }
}

impl TestRelay {
    pub(crate) fn entry(&self, name: &str, mode: Mode) -> Relay {
        Relay {
            name: name.into(),
            host: "localhost".into(),
            port: self.port,
            mode,
            path: "/".into(),
            fingerprint: RelayFingerprint::parse(&self.fingerprint).unwrap(),
        }
    }

    fn invite(&self) -> String {
        Store::open(&self.state)
            .unwrap()
            .invite("dev", 3600, 1)
            .unwrap()
            .to_string()
    }
}

/// Redeems an invitation of `relay` into `store`, as the settings page does.
pub(crate) fn join(relay: &TestRelay, entry: &Relay, store: &MemoryStore) {
    let (key, outer) = RelayConnector.redeem(entry, true, &relay.invite()).unwrap();
    assert!(outer.pq);
    store
        .set(&entry.fingerprint, &Credentials::new(key))
        .unwrap();
}

#[test]
fn an_invitation_gives_an_access_key_and_frames_pass_the_relay() {
    let relay = start("tls");
    let entry = relay.entry("home", Mode::Tls);
    let (pc_store, laptop_store) = (MemoryStore::default(), MemoryStore::default());
    join(&relay, &entry, &pc_store);
    join(&relay, &entry, &laptop_store);
    let pc = pc_store.get(&entry.fingerprint, false).unwrap().unwrap();
    let laptop = laptop_store
        .get(&entry.fingerprint, false)
        .unwrap()
        .unwrap();
    // Different devices, different keys and addresses.
    assert_ne!(*pc.access_key, *laptop.access_key);
    assert_ne!(pc.address(), laptop.address());
    let mut a = RelayConnector
        .connect(&entry, true, &pc.access_key)
        .unwrap();
    let mut b = RelayConnector
        .connect(&entry, true, &laptop.access_key)
        .unwrap();
    // The outer layer: the strongest hybrid group, bound to this connection.
    assert!(a.outer().pq && a.outer().bound);
    assert_eq!(a.outer().group.as_deref(), Some("secp384r1MLKEM1024"));
    assert_eq!(
        a.register(&pc.address_key, &pc.address_key).unwrap(),
        pc.address()
    );
    b.register(&laptop.address_key, &laptop.address_key)
        .unwrap();
    a.send(&pc.address(), &laptop.address(), b"sealed").unwrap();
    let got = loop {
        if let Some(e) = b.recv(Duration::from_millis(50)).unwrap() {
            break e;
        }
    };
    assert_eq!(
        got,
        Event::Deliver {
            from: pc.address(),
            to: laptop.address(),
            payload: b"sealed".to_vec()
        }
    );
    // Nobody at that address: the relay says so.
    a.send(&pc.address(), &[1; 16], b"x").unwrap();
    let got = loop {
        if let Some(e) = a.recv(Duration::from_millis(50)).unwrap() {
            break e;
        }
    };
    assert_eq!(got, Event::Unreachable { to: [1; 16] });
    // Trust on first use shows the relay's identity without any key.
    let mut unknown = entry.clone();
    unknown.fingerprint = RelayFingerprint::parse(&"0".repeat(64)).unwrap();
    let (shown, outer) = RelayConnector.probe(&unknown, true).unwrap();
    assert_eq!(shown, entry.fingerprint);
    assert!(outer.pq);
    // A used invitation does not work twice.
    let code = relay.invite();
    RelayConnector.redeem(&entry, true, &code).unwrap();
    assert!(matches!(
        RelayConnector.redeem(&entry, true, &code),
        Err(LinkError::Refused(_))
    ));
}

#[test]
fn a_new_invitation_takes_the_addresses_over_while_the_old_connection_is_open() {
    let relay = start("tls");
    let entry = relay.entry("home", Mode::Tls);
    let store = MemoryStore::default();
    join(&relay, &entry, &store);
    let old = store.get(&entry.fingerprint, false).unwrap().unwrap();
    let contact = patina_link::AddressKey::generate().unwrap();
    let mut a = RelayConnector
        .connect(&entry, true, &old.access_key)
        .unwrap();
    a.register(&old.address_key, &old.address_key).unwrap();
    let addr_c = a.register(&contact, &old.address_key).unwrap();

    // Redeemed again (as the settings page does): another access key, the same address key.
    super::super::app::redeem(
        &RelayConnector,
        &store,
        entry.clone(),
        true,
        &relay.invite(),
    )
    .unwrap();
    let new = store.get(&entry.fingerprint, false).unwrap().unwrap();
    assert_ne!(*new.access_key, *old.access_key);
    assert_eq!(new.address(), old.address());
    let mut b = RelayConnector
        .connect(&entry, true, &new.access_key)
        .unwrap();
    // No "address in use" until the old connection times out: both addresses move at once.
    assert_eq!(
        b.register(&new.address_key, &new.address_key).unwrap(),
        old.address()
    );
    assert_eq!(b.register(&contact, &new.address_key).unwrap(), addr_c);
    let closed = loop {
        match a.recv(Duration::from_millis(50)) {
            Ok(_) => continue,
            Err(e) => break e,
        }
    };
    assert!(matches!(closed, LinkError::Io(_)), "{closed:?}");
}

#[test]
fn a_relay_with_another_identity_is_refused_before_the_key_is_used() {
    let relay = start("tls");
    let mut entry = relay.entry("home", Mode::Tls);
    let store = MemoryStore::default();
    join(&relay, &entry, &store);
    let key = store.get(&entry.fingerprint, false).unwrap().unwrap();
    entry.fingerprint = RelayFingerprint::parse(&"0".repeat(64)).unwrap();
    assert_eq!(
        RelayConnector.connect(&entry, true, &key.access_key).err(),
        Some(LinkError::Identity)
    );
    assert_eq!(
        RelayConnector.redeem(&entry, true, "abcd").err(),
        Some(LinkError::Identity)
    );
}

#[test]
fn websocket_mode_works_too() {
    let relay = start("wss");
    let entry = relay.entry("ws", Mode::Wss);
    let store = MemoryStore::default();
    join(&relay, &entry, &store);
    let c = store.get(&entry.fingerprint, false).unwrap().unwrap();
    let mut link = RelayConnector.connect(&entry, true, &c.access_key).unwrap();
    assert!(link.outer().pq);
    link.register(&c.address_key, &c.address_key).unwrap();
    link.ping().unwrap();
    let got = loop {
        if let Some(e) = link.recv(Duration::from_millis(50)).unwrap() {
            break e;
        }
    };
    assert_eq!(got, Event::Pong);
}

#[test]
fn the_pool_fails_over_when_a_real_relay_is_killed() {
    let one = start("tls");
    let two = start("tls");
    let entries = [one.entry("one", Mode::Tls), two.entry("two", Mode::Tls)];
    let stores = [
        Arc::new(MemoryStore::default()),
        Arc::new(MemoryStore::default()),
    ];
    for store in &stores {
        join(&one, &entries[0], store);
        join(&two, &entries[1], store);
    }
    let pools: Vec<(Pool, mpsc::Receiver<crate::remote::paths::Inbound>)> = stores
        .iter()
        .map(|store| {
            let (sink, rx) = mpsc::channel();
            let pool = Pool::start(Setup {
                relays: entries.to_vec(),
                pq_only: true,
                connector: Arc::new(RelayConnector),
                store: Arc::clone(store) as Arc<dyn AccessStore>,
                sink,
                backoff: fast(),
                contacts: crate::remote::paths::contact::none(),
            });
            (pool, rx)
        })
        .collect();
    let up = |p: &Pool| {
        p.status()
            .iter()
            .all(|(_, s)| matches!(s, RelayState::Connected { .. }))
    };
    wait_for("both pools up", || pools.iter().all(|(p, _)| up(p)));
    let (pc, _) = &pools[0];
    let (laptop, laptop_rx) = &pools[1];
    let route: Vec<(String, [u8; 16])> = ["one", "two"]
        .iter()
        .map(|r| (r.to_string(), laptop.address(r).unwrap()))
        .collect();
    assert_eq!(pc.send_to(&route, b"first".to_vec()), Ok("one".into()));
    let got = laptop_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(got.payload, b"first");
    drop(one);
    wait_for("relay one down", || {
        matches!(pc.status()[0].1, RelayState::Down { .. })
    });
    assert_eq!(pc.send_to(&route, b"second".to_vec()), Ok("two".into()));
    let got = laptop_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(got.payload, b"second");
    assert!(matches!(got.via, Via::Relay { ref relay, .. } if relay == "two"));
}

/// A relay whose TLS offers only X25519 (no post-quantum group); it answers the hello, the
/// access key and registrations, nothing else.
fn classical_relay() -> (u16, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let identity = SigningKey::generate().unwrap();
    let fingerprint = patina_relay::identity::fingerprint(&identity.verifying_key());
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".to_string()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let provider = patina_relay::tls::provider(vec![rustls::crypto::aws_lc_rs::kx_group::X25519]);
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into()),
            )
            .unwrap(),
    );
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(tcp) = stream else { return };
            let config = Arc::clone(&config);
            let identity = SigningKey::from_seed(identity.seed());
            std::thread::spawn(move || serve_classical(tcp, config, &identity));
        }
    });
    (port, fingerprint)
}

fn serve_classical(mut tcp: TcpStream, config: Arc<rustls::ServerConfig>, identity: &SigningKey) {
    let Ok(mut conn) = rustls::ServerConnection::new(config) else {
        return;
    };
    while conn.is_handshaking() {
        if conn.complete_io(&mut tcp).is_err() {
            return;
        }
    }
    let mut binding = [0u8; patina_relay::tls::EXPORTER_LEN];
    let binding = conn
        .export_keying_material(&mut binding, patina_relay::tls::EXPORTER_LABEL, None)
        .unwrap()
        .to_vec();
    let mut s = rustls::StreamOwned::new(conn, tcp);
    let read = |s: &mut rustls::StreamOwned<rustls::ServerConnection, TcpStream>| {
        let mut len = [0u8; 4];
        s.read_exact(&mut len).ok()?;
        let mut frame = vec![0u8; u32::from_be_bytes(len) as usize];
        s.read_exact(&mut frame).ok()?;
        RelayFrame::decode(&frame).ok()
    };
    let write = |s: &mut rustls::StreamOwned<rustls::ServerConnection, TcpStream>,
                 f: RelayFrame| {
        let frame = f.encode();
        let _ = s.write_all(&(frame.len() as u32).to_be_bytes());
        let _ = s.write_all(&frame);
        let _ = s.flush();
    };
    let Some(RelayFrame::ClientHello { nonce, .. }) = read(&mut s) else {
        return;
    };
    let (hello, _) = relay_hello(identity, &nonce, &binding).unwrap();
    write(&mut s, hello);
    while let Some(frame) = read(&mut s) {
        match frame {
            RelayFrame::Auth { .. } => write(&mut s, RelayFrame::AuthOk),
            RelayFrame::Register { address, .. } => write(&mut s, RelayFrame::Registered(address)),
            _ => {}
        }
    }
}

#[test]
fn only_post_quantum_refuses_a_relay_without_a_hybrid_group() {
    let (port, fingerprint) = classical_relay();
    let entry = Relay {
        name: "old".into(),
        host: "localhost".into(),
        port,
        mode: Mode::Tls,
        path: "/".into(),
        fingerprint: RelayFingerprint::parse(&fingerprint).unwrap(),
    };
    let key = patina_link::AccessKey::generate().unwrap().to_code();
    assert_eq!(
        RelayConnector.connect(&entry, true, &key).err(),
        Some(LinkError::NotPq)
    );
    assert_eq!(
        RelayConnector.redeem(&entry, true, "abcd").err(),
        Some(LinkError::NotPq)
    );
    // Without the option it connects, and the status shows the classical group.
    let mut link = RelayConnector.connect(&entry, false, &key).unwrap();
    assert_eq!(
        link.outer(),
        &OuterLayer {
            group: Some("X25519".into()),
            pq: false,
            bound: true
        }
    );
    let own = patina_link::AddressKey::generate().unwrap();
    link.register(&own, &own).unwrap();
}
