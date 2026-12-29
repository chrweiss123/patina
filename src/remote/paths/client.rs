// SPDX-License-Identifier: GPL-3.0-or-later
//! What the paths need from a relay connection, as two small traits: [`Connector`] opens a
//! connection to one registered relay (outer TLS, pinned identity, access key), [`RelayLink`]
//! is that connection. The real ones run the client of the `patina-relay` crate (`relay.rs`);
//! the tests use relays in memory.
//!
//! A connection only ever carries sealed link frames between random per-relay addresses: no
//! device identity, no fingerprint, nothing that is the same at two relays.

use std::time::Duration;

use zeroize::Zeroizing;

use super::relays::{Addr, Relay, RelayFingerprint};

/// The outer layer of a relay connection, for the status display.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OuterLayer {
    /// The negotiated TLS key exchange group (`None`: no TLS, a relay on this machine).
    pub group: Option<String>,
    /// Whether that group is a hybrid post-quantum one.
    pub pq: bool,
    /// Whether the relay's identity proof is bound to this TLS connection (not behind a
    /// reverse proxy).
    pub bound: bool,
}

/// What a relay sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A sealed frame for one of our addresses.
    Deliver {
        from: Addr,
        to: Addr,
        payload: Vec<u8>,
    },
    /// Nobody holds this address at the relay (the peer is not connected there).
    Unreachable { to: Addr },
    /// The answer to a ping.
    Pong,
}

/// Why a connection failed or ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// Network, TLS or a closed connection: try again later.
    Io(String),
    /// The relay showed another identity than the pinned one (red in the status, no retry).
    Identity,
    /// The outer layer has no hybrid post-quantum group (a relay or reverse proxy without one).
    NotPq,
    /// The relay refused the access key, the invitation or a request.
    Refused(String),
    /// The relay broke its protocol.
    Protocol,
    /// The relay speaks another relay protocol version: Patina and patina-relay must be
    /// updated together (no retry).
    Version,
    /// No access key for this relay in the keyring yet.
    NoAccessKey,
    /// A relay management job stopped at its time or byte limit (`remote::team::transport`).
    Limit(crate::remote::team::transport::Limit),
}

impl LinkError {
    /// Whether trying again later can help (otherwise the user has to act).
    pub fn retry(&self) -> bool {
        matches!(self, LinkError::Io(_) | LinkError::Protocol)
    }

    /// For the status display (translated).
    pub fn message(&self) -> String {
        use crate::i18n::{fill, tr};
        match self {
            LinkError::Io(e) => fill(tr("Not reachable: {error}"), &[("error", e)]),
            LinkError::Identity => {
                tr("The relay's identity does not match the pinned one.").to_owned()
            }
            LinkError::NotPq => {
                tr("The relay's outer layer is not post-quantum (refused).").to_owned()
            }
            LinkError::Refused(r) => fill(tr("The relay refused: {reason}"), &[("reason", r)]),
            LinkError::Protocol => tr("The relay broke the protocol.").to_owned(),
            LinkError::Version => tr(
                "This relay speaks an older or newer protocol: update Patina and patina-relay together (relay protocol 2 since Patina 2.3).",
            )
            .to_owned(),
            LinkError::NoAccessKey => tr("No access key for this relay yet.").to_owned(),
            LinkError::Limit(limit) => crate::remote::team::transport::limit_text(*limit),
        }
    }
}

/// One connection to a relay, after its identity was checked and the access key accepted.
pub trait RelayLink: Send {
    fn outer(&self) -> &OuterLayer;
    /// Claims the address of `key` at this relay (the relay checks a signature by the key and
    /// one by the address's takeover guard, which comes from `own`, this device's own address
    /// key there); returns the address.
    fn register(
        &mut self,
        key: &patina_link::AddressKey,
        own: &patina_link::AddressKey,
    ) -> Result<Addr, LinkError>;
    /// Gives an address of this connection back (the relay drops frames for it from then on).
    fn unregister(&mut self, addr: &Addr) -> Result<(), LinkError>;
    /// Passes a sealed frame from our address to `to`.
    fn send(&mut self, from: &Addr, to: &Addr, payload: &[u8]) -> Result<(), LinkError>;
    /// The next message, waiting at most `wait`; `Ok(None)` when nothing came.
    fn recv(&mut self, wait: Duration) -> Result<Option<Event>, LinkError>;
    fn ping(&mut self) -> Result<(), LinkError>;
}

/// Opens connections to registered relays.
pub trait Connector: Send + Sync {
    /// Connects, checks the pinned identity (before the access key leaves the device),
    /// refuses an outer layer that is not post-quantum, and authenticates with `access_key`.
    fn connect(&self, relay: &Relay, access_key: &str) -> Result<Box<dyn RelayLink>, LinkError>;

    /// Redeems a `patina-relay invite` code for an access key (to keep in the keyring).
    fn redeem(
        &self,
        relay: &Relay,
        code: &str,
    ) -> Result<(Zeroizing<String>, OuterLayer), LinkError>;

    /// The identity a relay shows, for pinning on first use (the user confirms it). Nothing
    /// but the TLS handshake and the relay's signed hello: no access key is sent.
    fn probe(&self, relay: &Relay) -> Result<(RelayFingerprint, OuterLayer), LinkError>;
}
