// SPDX-License-Identifier: GPL-3.0-or-later
//! How relay management talks to a relay: [`Transport`] sends one team request and waits for
//! its reply; [`Connector`] opens a short-lived connection for that (outer TLS, the pinned
//! relay identity, then the access key – the same path as the relay connections of
//! `remote/paths/relay.rs`). Tests use a closure over an in-memory relay.

use std::time::Duration;

use patina_link::sign::VerifyingKey;
use patina_link::team::wire::{Reply, Request};
use patina_link::AccessKey;
use patina_relay::client::Client;

use crate::remote::paths::client::LinkError;
use crate::remote::paths::relays::Relay;

/// One connection for team requests.
pub trait Transport {
    /// The relay's identity key (the connection checked it against the pinned fingerprint):
    /// the team log is countersigned with it.
    fn relay_key(&self) -> &VerifyingKey;
    /// Sends `request` and waits for the reply.
    fn request(&mut self, request: &Request) -> Result<Reply, LinkError>;
}

/// Opens team connections.
pub trait Connector: Send + Sync {
    fn open(&self, relay: &Relay, access_key: &AccessKey) -> Result<Box<dyn Transport>, LinkError>;
}

/// The real connections (through the client of the `patina-relay` crate).
#[derive(Default)]
pub struct RelayConnector;

/// How long one team request may take in all (a log page is up to ~120 KiB).
const TIMEOUT: Duration = Duration::from_secs(30);

impl Connector for RelayConnector {
    fn open(&self, relay: &Relay, access_key: &AccessKey) -> Result<Box<dyn Transport>, LinkError> {
        use crate::remote::paths::relay::{error, open};
        let mut client = open(relay)?;
        client.auth(access_key).map_err(error)?;
        client
            .set_read_timeout(Some(TIMEOUT))
            .map_err(|e| LinkError::Io(e.to_string()))?;
        let relay_key = client.identity().cloned().ok_or(LinkError::Protocol)?;
        Ok(Box::new(RelayTransport {
            client: Some(client),
            relay_key,
            next_id: 1,
        }))
    }
}

struct RelayTransport {
    client: Option<Client>,
    relay_key: VerifyingKey,
    next_id: u32,
}

impl Transport for RelayTransport {
    fn relay_key(&self) -> &VerifyingKey {
        &self.relay_key
    }

    fn request(&mut self, request: &Request) -> Result<Reply, LinkError> {
        let client = self.client.as_mut().ok_or(LinkError::Protocol)?;
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let body = client
            .team_request(id, &request.encode())
            .map_err(crate::remote::paths::relay::error)?;
        // What a relay of the 2.3 groundwork without team functions answers.
        if body == b"team: not available" {
            return Err(LinkError::Version);
        }
        Reply::decode(&body).map_err(|_| LinkError::Protocol)
    }
}

impl Drop for RelayTransport {
    fn drop(&mut self) {
        if let Some(client) = self.client.take() {
            client.close();
        }
    }
}
