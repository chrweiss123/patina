// SPDX-License-Identifier: GPL-3.0-or-later
//! The real relay connections: [`Connector`] and [`RelayLink`] over the blocking client of the
//! `patina-relay` crate (TLS 1.3 with the strongest hybrid post-quantum group through rustls and
//! aws-lc-rs, the pinned relay identity, access keys, addresses). Only these connections use
//! aws-lc-rs; the rest of Patina keeps ring.
//!
//! The order of the checks: the relay proves its pinned identity (bound to this TLS connection
//! unless a reverse proxy terminates TLS), then the outer layer is checked against "only
//! post-quantum", and only then the access key signs this connection's transcript.

use std::io;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use patina_link::relay::{RelayAddress, RelayError, RelayFrame};
use patina_link::AccessKey;
use patina_relay::client::{Client, Error, Info, Mode as ClientMode, Options};
use zeroize::Zeroizing;

use super::client::{Connector, Event, LinkError, OuterLayer, RelayLink};
use super::relays::{Addr, Mode, Relay, RelayFingerprint};

/// How long connecting, the TLS handshake and the relay hello may take, and any single read
/// or write of a frame (up to about 50 KB with FrodoKEM handshakes, on slow links too).
const TIMEOUT: Duration = Duration::from_secs(30);

/// The public web roots for a reverse proxy in front of a relay (mode `proxy`).
fn web_roots() -> Arc<rustls::RootCertStore> {
    static ROOTS: OnceLock<Arc<rustls::RootCertStore>> = OnceLock::new();
    Arc::clone(ROOTS.get_or_init(|| {
        Arc::new(rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        })
    }))
}

/// The client's options for `relay`.
fn options(relay: &Relay) -> Options {
    let path = relay.path.clone();
    Options {
        host: relay.host.clone(),
        port: relay.port,
        mode: match relay.mode {
            Mode::Tls => ClientMode::Tls,
            Mode::Wss => ClientMode::Wss { path },
            Mode::Proxy => ClientMode::Proxy {
                path,
                roots: web_roots(),
            },
        },
        fingerprint: relay.fingerprint.as_str().to_owned(),
        timeout: TIMEOUT,
    }
}

fn outer(info: &Info) -> OuterLayer {
    OuterLayer {
        group: info.group.clone(),
        pq: info.pq,
        bound: info.bound,
    }
}

/// What a client error means for the paths. The client offers only hybrid groups, so a refused
/// handshake is reported as "not post-quantum": the relay (or a proxy) knows none of them.
pub(crate) fn error(e: Error) -> LinkError {
    match e {
        Error::Io(e) => LinkError::Io(e.to_string()),
        // rustls names the alert so: "received fatal alert: HandshakeFailure".
        Error::Tls(e) if e.contains("HandshakeFailure") => LinkError::NotPq,
        Error::Tls(e) => LinkError::Io(e),
        Error::Identity => LinkError::Identity,
        // Our address is still held by the connection we lost: it frees up soon.
        Error::Refused(RelayError::AddressInUse) => LinkError::Io("address in use".into()),
        Error::Refused(RelayError::Throttled) => LinkError::Io("throttled".into()),
        Error::Refused(RelayError::UnsupportedVersion) | Error::Version => LinkError::Version,
        Error::Refused(RelayError::Blocked) => LinkError::Refused(
            crate::i18n::tr("this device's access key is blocked at this relay").to_owned(),
        ),
        Error::Refused(RelayError::Pending) => LinkError::Refused(
            crate::i18n::tr("this device's access key waits for approval by the relay's admins")
                .to_owned(),
        ),
        Error::Refused(RelayError::AccessDenied) => LinkError::Refused(access_denied().to_owned()),
        Error::Refused(r) => LinkError::Refused(format!("{r:?}")),
        Error::Protocol => LinkError::Protocol,
    }
}

/// The relay's `AccessDenied`: at login an access key it does not know; for forwarding an
/// approved device without remote access and session sharing (the relay cannot tell us which).
fn access_denied() -> &'static str {
    crate::i18n::tr("access denied: the relay does not know this device's access key, or its admin has not enabled remote access or session sharing for this device")
}

/// Whether the relay answered `AccessDenied` (see [`access_denied`]).
pub(crate) fn is_access_denied(e: &LinkError) -> bool {
    matches!(e, LinkError::Refused(r) if r == access_denied())
}

/// Connects and checks the identity and the outer layer; nothing secret is sent yet.
pub(crate) fn open(relay: &Relay) -> Result<Client, LinkError> {
    let client = Client::connect(&options(relay)).map_err(error)?;
    // The client offered only hybrid groups, so this holds already; checked again because a
    // reverse proxy decides its own TLS.
    if !client.info.pq {
        client.close();
        return Err(LinkError::NotPq);
    }
    Ok(client)
}

/// The connector of the real relays.
#[derive(Default)]
pub struct RelayConnector;

impl Connector for RelayConnector {
    fn connect(&self, relay: &Relay, access_key: &str) -> Result<Box<dyn RelayLink>, LinkError> {
        let key = AccessKey::from_code(access_key).ok_or(LinkError::NoAccessKey)?;
        let mut client = open(relay)?;
        client.auth(&key).map_err(error)?;
        let outer = outer(&client.info);
        Ok(Box::new(Link { client, outer }))
    }

    fn redeem(
        &self,
        relay: &Relay,
        code: &str,
    ) -> Result<(Zeroizing<String>, OuterLayer), LinkError> {
        let mut client = open(relay)?;
        let key = client.redeem(code).map_err(error)?;
        let outer = outer(&client.info);
        client.close();
        Ok((key.to_code(), outer))
    }

    fn probe(&self, relay: &Relay) -> Result<(RelayFingerprint, OuterLayer), LinkError> {
        let info = Client::probe(&options(relay)).map_err(error)?;
        if !info.pq {
            return Err(LinkError::NotPq);
        }
        let fingerprint = RelayFingerprint::parse(&info.fingerprint).ok_or(LinkError::Protocol)?;
        Ok((fingerprint, outer(&info)))
    }
}

/// One open relay connection.
struct Link {
    client: Client,
    outer: OuterLayer,
}

impl RelayLink for Link {
    fn outer(&self) -> &OuterLayer {
        &self.outer
    }

    fn register(
        &mut self,
        key: &patina_link::AddressKey,
        own: &patina_link::AddressKey,
    ) -> Result<Addr, LinkError> {
        self.client.register(key, own).map(|a| a.0).map_err(error)
    }

    fn unregister(&mut self, addr: &Addr) -> Result<(), LinkError> {
        self.client.unregister(&RelayAddress(*addr)).map_err(error)
    }

    fn send(&mut self, from: &Addr, to: &Addr, payload: &[u8]) -> Result<(), LinkError> {
        self.client
            .send(&RelayAddress(*from), &RelayAddress(*to), payload)
            .map_err(error)
    }

    fn recv(&mut self, wait: Duration) -> Result<Option<Event>, LinkError> {
        self.client
            .set_read_timeout(Some(wait.max(Duration::from_millis(1))))
            .map_err(|e| LinkError::Io(e.to_string()))?;
        match self.client.recv() {
            Ok(RelayFrame::Deliver { from, to, payload }) => Ok(Some(Event::Deliver {
                from: from.0,
                to: to.0,
                payload,
            })),
            Ok(RelayFrame::Unreachable(to)) => Ok(Some(Event::Unreachable { to: to.0 })),
            Ok(RelayFrame::Pong(_)) => Ok(Some(Event::Pong)),
            // A late answer to a team request that gave up waiting: not a broken protocol.
            Ok(RelayFrame::TeamReply { .. }) => Ok(None),
            // The relay may ping us: answer, as the protocol asks.
            Ok(RelayFrame::Ping(n)) => {
                self.client
                    .send_frame(&RelayFrame::Pong(n))
                    .map_err(error)?;
                Ok(None)
            }
            Ok(_) => Err(LinkError::Protocol),
            Err(Error::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(error(e)),
        }
    }

    fn ping(&mut self) -> Result<(), LinkError> {
        self.client.ping(0).map_err(error)
    }
}

#[cfg(test)]
#[path = "relay_tests.rs"]
pub(crate) mod tests;
