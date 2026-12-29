//! patina-relay: a relay for Patina devices that cannot reach each other directly. It forwards
//! end-to-end encrypted link frames between random per-relay addresses and stores nothing but
//! hashed invitations and access keys, and for teams their signed log and end-to-end encrypted
//! objects. See `docs/relay.md`.

#[cfg(feature = "server")]
pub mod backup;
pub mod client;
pub mod codes;
#[cfg(feature = "server")]
pub mod config;
pub mod identity;
#[cfg(feature = "server")]
pub mod limits;
#[cfg(feature = "server")]
pub mod log;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "server")]
pub mod store;
#[cfg(feature = "server")]
pub mod team;
#[cfg(feature = "server")]
pub mod teamstore;
pub mod tls;
#[cfg(feature = "server")]
pub mod transport;
