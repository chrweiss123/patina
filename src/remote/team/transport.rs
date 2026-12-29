// SPDX-License-Identifier: GPL-3.0-or-later
//! How relay management talks to a relay: [`Transport`] sends one team request and waits for
//! its reply; [`Connector`] opens a short-lived connection for that (outer TLS, the pinned
//! relay identity, then the access key – the same path as the relay connections of
//! `remote/paths/relay.rs`). Tests use a closure over an in-memory relay.
//!
//! **Limits per job.** Every job runs over a [`Bounded`] transport: an overall deadline
//! ([`JOB_DEADLINE`], besides the per-request timeout) and a cap on the log bytes fetched
//! ([`JOB_LOG_BYTES`]), so a relay (also a malicious one on first contact) cannot keep a
//! relay's management busy for long.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use patina_link::sign::VerifyingKey;
use patina_link::team::wire::{Reply, Request};
use patina_link::AccessKey;
use patina_relay::client::Client;

use crate::i18n::{fill, tr};
use crate::remote::paths::client::LinkError;
use crate::remote::paths::relays::Relay;

/// One connection for team requests.
pub trait Transport {
    /// The relay's identity key (the connection checked it against the pinned fingerprint):
    /// the team log is countersigned with it.
    fn relay_key(&self) -> &VerifyingKey;
    /// Sends `request` and waits for the reply.
    fn request(&mut self, request: &Request) -> Result<Reply, LinkError>;
    /// The job ends at `at`: a real connection is cut then, also in the middle of a reply.
    fn set_deadline(&mut self, _at: Instant) {}
    /// The time left before the job's deadline (`None`: no deadline).
    fn remaining(&self) -> Option<Duration> {
        None
    }
}

/// How long one job (a sync or an action with its syncs) may take in all.
pub const JOB_DEADLINE: Duration = Duration::from_secs(60);
/// The same for a sharing job, which also lists and downloads the shared objects (each up to
/// 100 KiB; only complete fetches are cached, so a first fetch needs the time in one go).
pub const SHARE_JOB_DEADLINE: Duration = Duration::from_secs(300);
/// The most log bytes one job fetches (the relay's whole log may be 256 MiB; a first sync of a
/// big team fits, and the cache spares fetching it again).
pub const JOB_LOG_BYTES: u64 = 64 * 1024 * 1024;

/// Which limit of a job was hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// [`JOB_DEADLINE`] (or [`SHARE_JOB_DEADLINE`]) passed.
    Deadline,
    /// More than [`JOB_LOG_BYTES`] of log came.
    LogBytes,
}

/// What the user is told when `limit` ended a job (translated).
pub fn limit_text(limit: Limit) -> String {
    match limit {
        Limit::Deadline => tr("The relay did not finish in time, so Patina stopped. Nothing unverified was used, and what verified is kept: the next sync continues there.").to_owned(),
        Limit::LogBytes => fill(
            tr("The relay sent more than {mib} MiB of management log at once, so Patina stopped. Nothing unverified was used, and what verified is kept: the next sync continues there."),
            &[("mib", &(JOB_LOG_BYTES / (1024 * 1024)).to_string())],
        ),
    }
}

/// A transport with a job's limits: requests after the deadline fail, and so does the reply
/// that brings the log bytes over the cap. [`Bounded::hit_flag`] tells which limit ended the
/// job.
pub struct Bounded {
    inner: Box<dyn Transport>,
    deadline: Instant,
    max_log: u64,
    log: u64,
    hit: Rc<Cell<Option<Limit>>>,
}

impl Bounded {
    pub fn new(mut inner: Box<dyn Transport>, deadline: Instant, max_log: u64) -> Self {
        inner.set_deadline(deadline);
        Self {
            inner,
            deadline,
            max_log,
            log: 0,
            hit: Rc::default(),
        }
    }

    /// Tells which limit ended the job, if one did (also once the transport is boxed).
    pub fn hit_flag(&self) -> Rc<Cell<Option<Limit>>> {
        Rc::clone(&self.hit)
    }

    fn stop(&mut self, limit: Limit) -> LinkError {
        self.hit.set(Some(limit));
        LinkError::Limit(limit)
    }
}

impl Transport for Bounded {
    fn relay_key(&self) -> &VerifyingKey {
        self.inner.relay_key()
    }

    fn request(&mut self, request: &Request) -> Result<Reply, LinkError> {
        if let Some(limit) = self.hit.get() {
            return Err(self.stop(limit));
        }
        if Instant::now() >= self.deadline {
            return Err(self.stop(Limit::Deadline));
        }
        let reply = self.inner.request(request);
        if Instant::now() >= self.deadline {
            return Err(self.stop(Limit::Deadline));
        }
        let reply = reply?;
        if let Reply::LogPage { entries, .. } = &reply {
            let bytes: u64 = entries.iter().map(|e| e.encode().len() as u64).sum();
            self.log = self.log.saturating_add(bytes);
            if self.log > self.max_log {
                return Err(self.stop(Limit::LogBytes));
            }
        }
        Ok(reply)
    }

    fn remaining(&self) -> Option<Duration> {
        Some(self.deadline.saturating_duration_since(Instant::now()))
    }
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
            watchdog: None,
        }))
    }
}

struct RelayTransport {
    client: Option<Client>,
    relay_key: VerifyingKey,
    next_id: u32,
    /// Dropped with the transport: the watchdog thread then ends without cutting anything.
    watchdog: Option<mpsc::Sender<()>>,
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

    fn set_deadline(&mut self, at: Instant) {
        // Per-read timeouts do not bound a relay that drips a reply byte by byte: a watchdog
        // cuts the connection at the deadline, so the waiting read fails.
        let Some(tcp) = self.client.as_ref().and_then(|c| c.shutdown_handle().ok()) else {
            return;
        };
        let (tx, rx) = mpsc::channel::<()>();
        let spawned = std::thread::Builder::new()
            .name("relay-team-deadline".into())
            .spawn(move || {
                let wait = at.saturating_duration_since(Instant::now());
                if let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(wait) {
                    let _ = tcp.shutdown(std::net::Shutdown::Both);
                }
            });
        if spawned.is_ok() {
            self.watchdog = Some(tx);
        }
    }
}

impl Drop for RelayTransport {
    fn drop(&mut self) {
        if let Some(client) = self.client.take() {
            client.close();
        }
    }
}
