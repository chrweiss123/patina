//! `patina-link`: the end-to-end protocol of Patina's remote access and live sharing.
//!
//! Everything here is pure computation over byte messages – no sockets, no threads, no clock
//! of its own (callers pass the time) – so the same code runs in Patina, in the session
//! service and in tests, and the relay (`patina-relay`) can use the framing without ever
//! touching a key.
//!
//! - [`identity`]: device identities – a root key (SLH-DSA-SHA2-256s) that certifies a hybrid
//!   device key (Ed25519 + ML-DSA-87), which certifies a static hybrid KEM key.
//! - [`kem`]: the hybrid KEM ML-KEM-1024 + FrodoKEM-1344 + X25519 (n-component combiner of
//!   Giacon–Heuer–Poettering, the shape of draft-irtf-cfrg-hybrid-kems' universal combiner).
//! - [`handshake`]: pqIKpsk1 (PQNoise) with key confirmation; [`session`]: transport with
//!   replay window and post-quantum key updates.
//! - [`pairing`]: one-time code / QR, CPace, short authentication string.
//! - [`frame`], [`relay`]: end-to-end frames and the device ↔ relay protocol.
//! - [`grants`]: trust levels, rights and their control messages.
//! - [`team`]: relay management (signed team log, roles, rights) and the end-to-end
//!   encrypted shared storage.
//!
//! The specification is `docs/protocol.md` in the repository.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod codec;
mod cpace;
pub mod error;
pub mod frame;
pub mod grants;
pub mod handshake;
pub mod identity;
pub mod kem;
pub mod pairing;
mod primitives;
pub mod relay;
pub mod session;
pub mod sign;
pub mod suite;
mod symmetric;
pub mod team;
mod wire;

pub use error::{Error, Result};
pub use frame::{FrameHeader, FrameKind};
pub use grants::{Control, Grant, Rights, TrustLevel};
pub use handshake::{Initiator, InitiatorDone, KnownPeer, PairSecret, Responder};
pub use identity::{DeviceIdentity, Fingerprint, PublicIdentity};
pub use pairing::{PairingInitiator, PairingInvite, PairingRecord, PairingResponder, Sas};
pub use relay::{
    AccessKey, AccessKeyId, AddressKey, RelayAddress, RelayError, RelayFrame, StreamDecoder,
};
pub use session::{Incoming, Limits, Role, Session, SessionInfo};
pub use suite::{Suite, PROTOCOL_VERSION};

/// Test-only access to internal primitives for the known-answer tests in `tests/`.
#[doc(hidden)]
pub mod kat {
    pub use crate::primitives::{
        hkdf_expand_pub as hkdf_expand, hkdf_extract_pub as hkdf_extract, open_pub as open,
        seal_pub as seal, sha3_256_pub as sha3_256, sha512_pub as sha512,
    };
}
