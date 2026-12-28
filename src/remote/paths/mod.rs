// SPDX-License-Identifier: GPL-3.0-or-later
//! The paths between Patina devices (see `docs/remote-paths.md`): the registered relays
//! (several at once, per paired device in the user's order, automatic failover), the direct
//! path on approved addresses, the session service as the remote end while the window is
//! closed, and the `[remote]` table of the system policy.
//!
//! The paths only carry sealed link frames (`patina-link`); they never decide who may
//! connect. That is the target device's end-to-end decision (the devices part, see
//! [`endpoint::Gatekeeper`]).

pub mod access;
pub mod app;
pub mod client;
pub mod contact;
pub mod direct;
pub mod endpoint;
pub mod links;
pub mod outgoing;
pub mod page;
pub mod pair_direct;
pub mod policy;
pub mod pool;
pub mod relay;
pub mod relays;
pub mod remote_end;
pub mod rendezvous;
pub mod shell_proto;
pub mod shells;
pub mod shells_client;

use relays::Addr;

/// The path a frame came by, and the way back.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Via {
    /// Through a registered relay, from the peer's address there.
    Relay { relay: String, peer: Addr },
    /// On a direct connection (LAN, WireGuard), by its number; `ip`: the peer's address.
    Direct { conn: u64, ip: std::net::IpAddr },
}

/// A sealed link frame that arrived.
#[derive(Debug)]
pub struct Inbound {
    pub via: Via,
    pub payload: Vec<u8>,
}
