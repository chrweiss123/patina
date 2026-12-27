//! TLS 1.3 of the relay: only TLS 1.3, only 256-bit ciphers, the strongest hybrid
//! post-quantum key exchange rustls offers first, and a certificate signed with ML-DSA-87.
//!
//! The certificate is made in memory at every start and never written: clients do not trust
//! it. They trust the relay's identity key, whose signature in the relay hello covers a TLS
//! exporter value of this very connection (see `docs/relay.md`), so a man in the middle with a
//! certificate of its own cannot forward that signature. That is also why the relay needs no
//! ACME: a public certificate only matters for a reverse proxy in front (mode `ws`), and such a
//! proxy gets its own.

use rustls::crypto::aws_lc_rs::{self, cipher_suite, kx_group};
use rustls::crypto::SupportedKxGroup;
#[cfg(feature = "server")]
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
#[cfg(feature = "server")]
use rustls::ServerConfig;
#[cfg(feature = "server")]
use std::sync::Arc;

/// The label of the exporter value the relay hello signs (RFC 8446, section 7.5).
pub const EXPORTER_LABEL: &[u8] = b"EXPORTER-patina-relay-hello";
pub const EXPORTER_LEN: usize = 64;

/// Hybrid post-quantum groups, strongest first: ML-KEM-1024 with P-384, then ML-KEM-768 with
/// X25519 (what most TLS stacks offer today).
pub fn pq_groups() -> Vec<&'static dyn SupportedKxGroup> {
    vec![kx_group::SECP384R1MLKEM1024, kx_group::X25519MLKEM768]
}

/// The groups the relay accepts: the hybrid ones, and only with `pq_only` off the classical
/// ones after them.
pub fn groups(pq_only: bool) -> Vec<&'static dyn SupportedKxGroup> {
    let mut groups = pq_groups();
    if !pq_only {
        groups.extend([kx_group::X25519, kx_group::SECP384R1]);
    }
    groups
}

/// The aws-lc-rs provider cut down to TLS 1.3 suites with 256-bit keys and the given groups.
pub fn provider(groups: Vec<&'static dyn SupportedKxGroup>) -> rustls::crypto::CryptoProvider {
    let mut provider = aws_lc_rs::default_provider();
    provider.cipher_suites = vec![
        cipher_suite::TLS13_AES_256_GCM_SHA384,
        cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
    ];
    provider.kx_groups = groups;
    provider
}

#[cfg(feature = "server")]
pub fn server_config(pq_only: bool) -> Result<Arc<ServerConfig>, String> {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ML_DSA_87)
        .map_err(|e| format!("certificate key: {e}"))?;
    let cert = rcgen::CertificateParams::new(vec!["patina-relay".to_string()])
        .and_then(|params| params.self_signed(&key))
        .map_err(|e| format!("certificate: {e}"))?;
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
    let mut config = ServerConfig::builder_with_provider(Arc::new(provider(groups(pq_only))))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| format!("tls: {e}"))?
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key_der)
        .map_err(|e| format!("tls: {e}"))?;
    // No resumption: every connection runs the full (post-quantum) key exchange.
    config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    Ok(Arc::new(config))
}

/// The name of a negotiated group for status lines and tests.
pub fn group_name(group: rustls::NamedGroup) -> String {
    format!("{group:?}")
}

pub fn is_pq(group: rustls::NamedGroup) -> bool {
    pq_groups().iter().any(|g| g.name() == group)
}
