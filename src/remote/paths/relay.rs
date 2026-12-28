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
fn options(relay: &Relay, pq_only: bool) -> Options {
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
        pq_only,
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

/// What a client error means for the paths. A handshake refused while only hybrid groups
/// were offered is reported as "not post-quantum": the relay (or a proxy) knows none of them.
fn error(e: Error, pq_only: bool) -> LinkError {
    match e {
        Error::Io(e) => LinkError::Io(e.to_string()),
        // rustls names the alert so: "received fatal alert: HandshakeFailure".
        Error::Tls(e) if pq_only && e.contains("HandshakeFailure") => LinkError::NotPq,
        Error::Tls(e) => LinkError::Io(e),
        Error::Identity => LinkError::Identity,
        // Our address is still held by the connection we lost: it frees up soon.
        Error::Refused(RelayError::AddressInUse) => LinkError::Io("address in use".into()),
        Error::Refused(RelayError::Throttled) => LinkError::Io("throttled".into()),
        Error::Refused(r) => LinkError::Refused(format!("{r:?}")),
        Error::Protocol => LinkError::Protocol,
    }
}

/// Connects and checks the identity and the outer layer; nothing secret is sent yet.
fn open(relay: &Relay, pq_only: bool) -> Result<Client, LinkError> {
    let client = Client::connect(&options(relay, pq_only)).map_err(|e| error(e, pq_only))?;
    // The client offered only hybrid groups, so this holds already; checked again because a
    // reverse proxy decides its own TLS.
    if pq_only && !client.info.pq {
        client.close();
        return Err(LinkError::NotPq);
    }
    Ok(client)
}

/// The connector of the real relays.
#[derive(Default)]
pub struct RelayConnector;

impl Connector for RelayConnector {
    fn connect(
        &self,
        relay: &Relay,
        pq_only: bool,
        access_key: &str,
    ) -> Result<Box<dyn RelayLink>, LinkError> {
        let key = AccessKey::from_code(access_key).ok_or(LinkError::NoAccessKey)?;
        let mut client = open(relay, pq_only)?;
        client.auth(&key).map_err(|e| error(e, pq_only))?;
        let outer = outer(&client.info);
        Ok(Box::new(Link {
            client,
            outer,
            pq_only,
        }))
    }

    fn redeem(
        &self,
        relay: &Relay,
        pq_only: bool,
        code: &str,
    ) -> Result<(Zeroizing<String>, OuterLayer), LinkError> {
        let mut client = open(relay, pq_only)?;
        let key = client.redeem(code).map_err(|e| error(e, pq_only))?;
        let outer = outer(&client.info);
        client.close();
        Ok((key.to_code(), outer))
    }

    fn probe(
        &self,
        relay: &Relay,
        pq_only: bool,
    ) -> Result<(RelayFingerprint, OuterLayer), LinkError> {
        let info = Client::probe(&options(relay, pq_only)).map_err(|e| error(e, pq_only))?;
        let fingerprint = RelayFingerprint::parse(&info.fingerprint).ok_or(LinkError::Protocol)?;
        Ok((fingerprint, outer(&info)))
    }
}

/// One open relay connection.
struct Link {
    client: Client,
    outer: OuterLayer,
    pq_only: bool,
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
        self.client
            .register(key, own)
            .map(|a| a.0)
            .map_err(|e| error(e, self.pq_only))
    }

    fn unregister(&mut self, addr: &Addr) -> Result<(), LinkError> {
        self.client
            .unregister(&RelayAddress(*addr))
            .map_err(|e| error(e, self.pq_only))
    }

    fn send(&mut self, from: &Addr, to: &Addr, payload: &[u8]) -> Result<(), LinkError> {
        self.client
            .send(&RelayAddress(*from), &RelayAddress(*to), payload)
            .map_err(|e| error(e, self.pq_only))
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
            // The relay may ping us: answer, as the protocol asks.
            Ok(RelayFrame::Ping(n)) => {
                self.client
                    .send_frame(&RelayFrame::Pong(n))
                    .map_err(|e| error(e, self.pq_only))?;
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
            Err(e) => Err(error(e, self.pq_only)),
        }
    }

    fn ping(&mut self) -> Result<(), LinkError> {
        self.client.ping(0).map_err(|e| error(e, self.pq_only))
    }
}

#[cfg(test)]
#[path = "relay_tests.rs"]
pub(crate) mod tests;
