// SPDX-License-Identifier: GPL-3.0-or-later
//! The HTTPS client of the plugin network right: makes the requests the plugin API checked
//! (`plugin_app::api`), on a plugin's behalf. Besides the updater, the only part of Patina that
//! talks to the network.
//!
//! HTTPS only, certificates checked against the system's trusted certificates (the CA bundle of
//! the distribution; Mozilla's roots when there is none), no redirects followed (a 3xx goes back
//! to the plugin), no cookies, short timeouts and a cap on the response. Every request has its own
//! limit and timeouts (`net::Transfer`) and gzip: Patina asks for it and undoes it, and the
//! limit holds for the compressed transfer and for what it unpacks to (no zip bomb gets through).
//! A proxy from the environment is used as for the updater. Tests talk only to `test_https.rs` with a CA
//! made in the test and never use a proxy.

use std::io::Read;
use std::time::Duration;

use ureq::config::ConfigBuilder;
use ureq::tls::{Certificate, PemItem, RootCerts};
use ureq::typestate::RequestScope;

use crate::plugin::net::{self, FetchError, Fetched, Fetcher, Method, Plan};
use crate::updater::{tls_config, Timeouts};

/// Where distributions keep the bundle of trusted CA certificates (PEM): Debian and Ubuntu,
/// Fedora and RHEL, openSUSE, Arch and Alpine.
const CA_BUNDLES: [&str; 4] = [
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/ca-bundle.pem",
    "/etc/ssl/cert.pem",
];
/// A larger bundle is not read.
const MAX_BUNDLE: u64 = 4 << 20;

/// How long the steps of one plugin request may take.
const DEFAULT_TIMEOUTS: Timeouts = Timeouts {
    connect: net::CONNECT,
    read: net::READ,
    total: net::REQUEST_TOTAL,
};

/// The client (one for all plugins; it keeps connections for a short while).
pub struct Net {
    agent: LazyAgent,
    /// For a request to an address the user typed that may be public only (`Plan::public_only`):
    /// it connects to public addresses and to nothing else, whatever the name resolves to.
    strict: LazyAgent,
    /// A proxy of the environment is in use: it connects and resolves, so a public-only request
    /// has the addresses of its name looked at beforehand instead (`public_names`).
    proxied: bool,
}

/// Made on the first request (on the worker of the plugin that asks): most runs never fetch,
/// and the CA bundle is parsed into memory that stays.
type LazyAgent = std::sync::LazyLock<ureq::Agent, Box<dyn FnOnce() -> ureq::Agent + Send>>;

impl Net {
    /// The client for plugins: the system's trusted certificates, the proxy of the environment.
    /// Reads the CA bundle with the first request: not on the UI thread.
    pub fn new() -> Net {
        let proxy = ureq::Proxy::try_from_env();
        let proxied = proxy.is_some();
        let roots = || system_roots().unwrap_or(RootCerts::WebPki);
        Net {
            agent: LazyAgent::new(Box::new(move || {
                Net::build(
                    roots(),
                    proxy,
                    ureq::config::IpFamily::Any,
                    DEFAULT_TIMEOUTS,
                    false,
                )
            })),
            strict: LazyAgent::new(Box::new(move || {
                Net::build(
                    roots(),
                    None,
                    ureq::config::IpFamily::Any,
                    DEFAULT_TIMEOUTS,
                    true,
                )
            })),
            proxied,
        }
    }

    /// A client that trusts only `ca` (DER), uses no proxy and IPv4 only (the local test server).
    #[cfg(test)]
    pub fn for_tests(ca: &[u8], timeouts: Timeouts) -> Net {
        let roots = || RootCerts::new_with_certs(&[Certificate::from_der(ca).to_owned()]);
        let agent = Net::build(
            roots(),
            None,
            ureq::config::IpFamily::Ipv4Only,
            timeouts,
            false,
        );
        let strict = Net::build(
            roots(),
            None,
            ureq::config::IpFamily::Ipv4Only,
            timeouts,
            true,
        );
        Net {
            agent: LazyAgent::new(Box::new(move || agent)),
            strict: LazyAgent::new(Box::new(move || strict)),
            proxied: false,
        }
    }

    fn build(
        roots: RootCerts,
        proxy: Option<ureq::Proxy>,
        family: ureq::config::IpFamily,
        timeouts: Timeouts,
        public_only: bool,
    ) -> ureq::Agent {
        let builder = ureq::Agent::config_builder()
            .tls_config(tls_config(roots))
            .https_only(true)
            .ip_family(family)
            .proxy(proxy)
            .max_redirects(0)
            .save_redirect_history(false)
            .http_status_as_error(false)
            .max_response_header_size(net::MAX_RESPONSE_HEADER);
        let config = timeouts
            .apply(builder)
            .user_agent(format!("patina/{} plugin", env!("CARGO_PKG_VERSION")))
            .build();
        if public_only {
            ureq::Agent::with_parts(
                config,
                ureq::unversioned::transport::DefaultConnector::default(),
                PublicOnly,
            )
        } else {
            config.new_agent()
        }
    }
}

/// The default resolver with the addresses that are not public taken out: a name that points
/// into a private network, now or after its DNS answer changed, gets no connection.
#[derive(Debug)]
struct PublicOnly;

impl ureq::unversioned::resolver::Resolver for PublicOnly {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        use ureq::unversioned::resolver::DefaultResolver;
        let all = DefaultResolver::default().resolve(uri, config, timeout)?;
        let mut out = self.empty();
        for addr in all.iter().filter(|a| net::is_public(a.ip())) {
            out.push(*addr);
        }
        if out.is_empty() {
            Err(ureq::Error::HostNotFound)
        } else {
            Ok(out)
        }
    }
}

/// Whether every address of the host is public (behind a proxy, which does its own lookup, this
/// is the only check there is). The lookup has `limit`; a name that does not resolve in time is
/// not public.
fn public_names(host: &net::HostEntry, limit: Duration) -> bool {
    use std::net::ToSocketAddrs;
    let (name, port) = (host.name.clone(), host.port);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(
            (name.as_str(), port)
                .to_socket_addrs()
                .map(Iterator::collect::<Vec<_>>),
        );
    });
    match rx.recv_timeout(limit) {
        Ok(Ok(addrs)) => !addrs.is_empty() && addrs.iter().all(|a| net::is_public(a.ip())),
        _ => false,
    }
}

/// The CA certificates of the first bundle that holds any (`None`: no bundle found).
pub(crate) fn system_roots() -> Option<RootCerts> {
    CA_BUNDLES.iter().find_map(|path| {
        let pem = read_bundle(path)?;
        let certs: Vec<Certificate<'static>> = ureq::tls::parse_pem(&pem)
            .filter_map(|item| match item {
                Ok(PemItem::Certificate(cert)) => Some(cert),
                _ => None,
            })
            .collect();
        (!certs.is_empty()).then(|| RootCerts::new_with_certs(&certs))
    })
}

/// A CA bundle: a regular file of at most `MAX_BUNDLE` bytes (a link to one is followed).
fn read_bundle(path: &str) -> Option<Vec<u8>> {
    let pem = crate::config::read_capped_to(std::path::Path::new(path), MAX_BUNDLE).ok()?;
    (pem.len() as u64 <= MAX_BUNDLE).then_some(pem)
}

/// What a failed request tells the plugin.
fn fetch_error(error: &ureq::Error) -> FetchError {
    use std::io::ErrorKind;
    match error {
        ureq::Error::Timeout(_) => FetchError::Timeout,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => FetchError::Tls,
        // The handshake's errors come wrapped in an I/O error.
        ureq::Error::Io(io)
            if io
                .get_ref()
                .is_some_and(|inner| inner.is::<rustls::Error>()) =>
        {
            FetchError::Tls
        }
        ureq::Error::Io(io) if io.kind() == ErrorKind::TimedOut => FetchError::Timeout,
        ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::ConnectProxyFailed(_) => FetchError::Connect,
        ureq::Error::Io(io)
            if matches!(
                io.kind(),
                ErrorKind::ConnectionRefused
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::NotConnected
                    | ErrorKind::HostUnreachable
                    | ErrorKind::NetworkUnreachable
            ) =>
        {
            FetchError::Connect
        }
        ureq::Error::BodyExceedsLimit(_) | ureq::Error::LargeResponseHeader(..) => {
            FetchError::TooLarge
        }
        _ => FetchError::Failed,
    }
}

impl Fetcher for Net {
    fn fetch(
        &self,
        plan: &Plan,
        auth: &[(&str, &str)],
        limit: Duration,
    ) -> Result<Fetched, FetchError> {
        let url = plan.url();
        let transfer = plan.transfer;
        let agent = match (plan.public_only, self.proxied) {
            (false, _) => &self.agent,
            (true, false) => &self.strict,
            (true, true) if public_names(&plan.host, transfer.connect) => &self.agent,
            (true, true) => return Err(FetchError::Refused),
        };
        let total = Some(limit.min(transfer.total));
        let gzip = transfer.gzip.then_some(("accept-encoding", "gzip"));
        let headers = plan
            .headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .chain(gzip)
            .chain(auth.iter().map(|(name, value)| (*name, *value)));
        let connect = transfer.connect;
        let result = match plan.method {
            Method::Get | Method::Delete => {
                let mut request = if plan.method == Method::Delete {
                    agent.delete(&url)
                } else {
                    agent.get(&url)
                };
                for (name, value) in headers {
                    request = request.header(name, value);
                }
                timed(request.config(), total, connect).build().call()
            }
            Method::Post | Method::Put => {
                let mut request = if plan.method == Method::Put {
                    agent.put(&url)
                } else {
                    agent.post(&url)
                };
                for (name, value) in headers {
                    request = request.header(name, value);
                }
                let body: &[u8] = plan.body.as_deref().unwrap_or_default();
                timed(request.config(), total, connect).build().send(body)
            }
        };
        let mut response = result.map_err(|error| fetch_error(&error))?;
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .map(|value| value.as_bytes().to_vec())
                .unwrap_or_default()
        };
        let status = response.status().as_u16();
        let content_type = header("content-type");
        let location = header("location");
        let encoding = header("content-encoding");
        let body = response
            .body_mut()
            .with_config()
            .limit(transfer.max_body as u64)
            .read_to_vec()
            .map_err(|error| fetch_error(&error))?;
        let body = if transfer.gzip {
            decoded(&encoding, body, transfer.max_body)?
        } else {
            body
        };
        Ok(Fetched {
            status,
            content_type,
            location,
            body,
        })
    }
}

/// The timeouts of one request: `total` for all of it and `connect` for the name lookup and the
/// connection; waiting for the answer and each read may take as long as the whole request.
fn timed<B>(
    config: ConfigBuilder<RequestScope<B>>,
    total: Option<Duration>,
    connect: Duration,
) -> ConfigBuilder<RequestScope<B>> {
    config
        .timeout_global(total)
        .timeout_resolve(Some(connect))
        .timeout_connect(Some(connect))
        .timeout_recv_response(total)
        .timeout_per_read(total)
}

/// A body of `encoding` unpacked: gzip, every member (at most `max` bytes in all), or as it came
/// without an encoding. Any other encoding was not asked for: a failure.
fn decoded(encoding: &[u8], body: Vec<u8>, max: usize) -> Result<Vec<u8>, FetchError> {
    let encoding = String::from_utf8_lossy(encoding)
        .trim()
        .to_ascii_lowercase();
    match encoding.as_str() {
        "" | "identity" => Ok(body),
        "gzip" | "x-gzip" => {
            let mut out = Vec::new();
            flate2::read::MultiGzDecoder::new(body.as_slice())
                .take(max as u64 + 1)
                .read_to_end(&mut out)
                .map_err(|_| FetchError::Failed)?;
            if out.len() > max {
                return Err(FetchError::TooLarge);
            }
            Ok(out)
        }
        _ => Err(FetchError::Failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::net::{parse_host_entry, HostEntry, Transfer};
    use crate::test_https::{Leaf, Server, SMALL_BODY};

    const SHORT: Timeouts = Timeouts {
        connect: Duration::from_secs(3),
        read: Duration::from_millis(700),
        total: Duration::from_secs(4),
    };
    /// The timeouts of the tests that are not about timeouts: a TLS handshake of a debug build
    /// on a busy machine (many tests at once) can take longer than `SHORT`'s read timeout.
    const ROOMY: Timeouts = Timeouts {
        connect: Duration::from_secs(10),
        read: Duration::from_secs(10),
        total: Duration::from_secs(20),
    };

    /// A small answer, no gzip, the roomy timeouts.
    const SMALL: Transfer = Transfer {
        max_body: SMALL_BODY,
        gzip: false,
        connect: ROOMY.connect,
        total: ROOMY.total,
    };

    /// The limit and gzip of a plugin request, with `connect` and `total` seconds.
    fn wide(max_body: usize, connect: u64, total: u64) -> Transfer {
        Transfer {
            max_body,
            gzip: true,
            connect: Duration::from_secs(connect),
            total: Duration::from_secs(total),
        }
    }

    fn host(server: &Server) -> HostEntry {
        parse_host_entry(&format!("localhost:{}", server.port())).unwrap()
    }

    fn plan_at(host: HostEntry, path: &str, transfer: Transfer) -> Plan {
        Plan {
            id: "a".into(),
            method: Method::Get,
            host,
            path: path.into(),
            headers: vec![("accept".into(), "application/json".into())],
            body: None,
            transfer,
            public_only: false,
        }
    }

    fn plan_for(server: &Server, path: &str) -> Plan {
        plan_at(host(server), path, SMALL)
    }

    fn fetch(server: &Server, path: &str) -> Result<Fetched, FetchError> {
        Net::for_tests(server.ca(), ROOMY).fetch(&plan_for(server, path), &[], ROOMY.total)
    }

    /// `path` with a request that may take one second (for `/slow`).
    fn fetch_short(server: &Server, path: &str) -> Result<Fetched, FetchError> {
        fetch_with(server, path, wide(SMALL_BODY, 3, 1))
    }

    /// `path` with the transfer `transfer`.
    fn fetch_with(server: &Server, path: &str, transfer: Transfer) -> Result<Fetched, FetchError> {
        let plan = plan_at(host(server), path, transfer);
        Net::for_tests(server.ca(), SHORT).fetch(&plan, &[], transfer.total)
    }

    #[test]
    fn a_public_only_plan_never_reaches_a_loopback_server() {
        let server = Server::start(Leaf::Trusted);
        let mut plan = plan_for(&server, "/ok");
        plan.public_only = true;
        let net = Net::for_tests(server.ca(), ROOMY);
        assert!(net.fetch(&plan, &[], ROOMY.total).is_err());
        assert!(
            server.seen().is_empty(),
            "the server must not see a request"
        );
        plan.public_only = false;
        assert!(net.fetch(&plan, &[], ROOMY.total).is_ok());
    }

    #[test]
    fn the_handshake_is_post_quantum_with_a_server_that_offers_it() {
        let server = Server::start(Leaf::Trusted);
        fetch(&server, "/ok").unwrap();
        assert_eq!(server.seen()[0].group, "X25519MLKEM768");
    }

    #[test]
    fn a_request_reaches_the_server_as_planned() {
        let server = Server::start(Leaf::Trusted);
        let fetched = fetch(&server, "/ok?x=1").unwrap();
        assert_eq!(fetched.status, 200);
        assert_eq!(fetched.content_type, b"application/json");
        assert_eq!(fetched.body, br#"{"ok":true}"#);
        let seen = server.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            (seen[0].method.as_str(), seen[0].path.as_str()),
            ("GET", "/ok?x=1")
        );
        let header = |name: &str| {
            seen[0]
                .headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(header("accept").as_deref(), Some("application/json"));
        assert!(header("user-agent").is_some_and(|agent| agent.starts_with("patina/")));
        assert_eq!(header("authorization"), None);
        assert_eq!(header("cookie"), None);
        assert_eq!(header("accept-encoding"), None, "no compression");
        // A POST with its body; a status of the server is a response, not an error.
        let net = Net::for_tests(server.ca(), ROOMY);
        let mut post = plan_for(&server, "/echo");
        post.method = Method::Post;
        post.body = Some(b"{\"q\":1}".to_vec());
        let echoed = net.fetch(&post, &[], ROOMY.total).unwrap();
        assert_eq!(echoed.body, b"{\"q\":1}");
        let seen = server.seen();
        assert_eq!(
            (seen[1].method.as_str(), seen[1].body.as_slice()),
            ("POST", &b"{\"q\":1}"[..])
        );
        let failed = net
            .fetch(&plan_for(&server, "/status/500"), &[], ROOMY.total)
            .unwrap();
        assert_eq!((failed.status, failed.body.as_slice()), (500, &b"oops"[..]));
        // The token header goes only where it is given.
        let with = net
            .fetch(
                &plan_for(&server, "/echo-auth"),
                &[("authorization", "Bearer tok3n")],
                ROOMY.total,
            )
            .unwrap();
        assert_eq!(with.body, b"Bearer tok3n");
    }

    #[test]
    fn only_a_certificate_of_the_trusted_ca_for_the_name_is_accepted() {
        let untrusted = Server::start(Leaf::Untrusted);
        assert_eq!(fetch(&untrusted, "/ok"), Err(FetchError::Tls));
        let other = Server::start(Leaf::OtherName);
        assert_eq!(fetch(&other, "/ok"), Err(FetchError::Tls));
        assert!(untrusted.seen().is_empty() && other.seen().is_empty());
        // Plain HTTP never leaves Patina.
        let server = Server::start(Leaf::Trusted);
        let net = Net::for_tests(server.ca(), ROOMY);
        let plain = net
            .agent
            .get(format!("http://localhost:{}/ok", server.port()))
            .call();
        assert!(matches!(plain, Err(ureq::Error::RequireHttpsOnly(_))));
        assert!(server.seen().is_empty());
    }

    #[test]
    fn redirects_large_and_slow_responses_stop_at_patinas_limits() {
        let server = Server::start(Leaf::Trusted);
        let moved = fetch(&server, "/redirect").unwrap();
        assert_eq!(moved.status, 302);
        assert_eq!(moved.location, b"https://other.invalid/x");
        assert_eq!(server.seen().len(), 1, "the redirect was not followed");
        assert_eq!(fetch(&server, "/big"), Err(FetchError::TooLarge));
        assert_eq!(fetch_short(&server, "/slow"), Err(FetchError::Timeout));
        // A port where nobody listens.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let plan = plan_at(
            parse_host_entry(&format!("localhost:{port}")).unwrap(),
            "/",
            SMALL,
        );
        let net = Net::for_tests(server.ca(), ROOMY);
        assert_eq!(net.fetch(&plan, &[], ROOMY.total), Err(FetchError::Connect));
    }

    #[test]
    fn a_request_reads_16_mib_unpacks_gzip_and_stops_bombs() {
        use crate::test_https::HUGE;
        const LIMIT: usize = patina_plugin_host::limits::MAX_RESPONSE_BODY;
        let server = Server::start(Leaf::Trusted);
        let wide16 = wide(LIMIT, 10, 60);
        let huge = fetch_with(&server, "/huge", wide16).unwrap();
        assert_eq!(huge.body.len(), HUGE);
        assert_eq!(
            fetch_with(&server, "/huge-plus", wide16),
            Err(FetchError::TooLarge)
        );
        // A limit of 17 MiB: one byte more fits.
        let more = wide(17 << 20, 10, 60);
        assert_eq!(
            fetch_with(&server, "/huge-plus", more).unwrap().body.len(),
            HUGE + 1
        );
        let seen = server.seen();
        assert!(seen.iter().all(|seen| seen
            .headers
            .iter()
            .any(|header| *header == ("accept-encoding".to_owned(), "gzip".to_owned()))));
        let unpacked = fetch_with(&server, "/gzip", wide16).unwrap();
        assert_eq!(unpacked.body, br#"{"ok":"unpacked"}"#);
        // A few KiB that unpack to more than the limit: stopped there.
        assert_eq!(
            fetch_with(&server, "/gzip-bomb", wide16),
            Err(FetchError::TooLarge)
        );
        let small = wide(1 << 10, 10, 60);
        assert_eq!(
            fetch_with(&server, "/gzip-bomb", small),
            Err(FetchError::TooLarge)
        );
        assert_eq!(
            fetch_with(&server, "/brotli", wide16),
            Err(FetchError::Failed)
        );
        // Without gzip asked for, nothing is undone and the small limit holds.
        let before = server.seen().len();
        let raw = fetch(&server, "/gzip").unwrap();
        assert!(raw.body.starts_with(&[0x1f, 0x8b]), "left as it came");
        assert!(!server.seen()[before]
            .headers
            .iter()
            .any(|(name, _)| name == "accept-encoding"));
        assert_eq!(fetch(&server, "/huge"), Err(FetchError::TooLarge));
    }

    #[test]
    fn every_member_of_a_gzip_answer_is_unpacked_within_the_limit() {
        use std::io::Write;
        let member = |data: &[u8]| {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(data).unwrap();
            encoder.finish().unwrap()
        };
        let mut body = member(b"first,");
        body.extend(member(b"second"));
        assert_eq!(
            decoded(b"gzip", body.clone(), 100).unwrap(),
            b"first,second"
        );
        // The limit holds for all members together.
        assert_eq!(decoded(b"gzip", body, 11), Err(FetchError::TooLarge));
    }

    #[test]
    fn a_request_takes_its_own_timeouts() {
        let server = Server::start(Leaf::Trusted);
        // `/slow` answers after 1.5 s: later than a 1 s request may take, and later than the
        // test client's own read timeout (0.7 s), which a 3 s request replaces.
        assert_eq!(
            fetch_with(&server, "/slow", wide(SMALL_BODY, 1, 1)),
            Err(FetchError::Timeout)
        );
        assert_eq!(
            fetch_with(&server, "/slow", wide(SMALL_BODY, 1, 3))
                .unwrap()
                .body,
            b"late"
        );
        assert_eq!(fetch_short(&server, "/slow"), Err(FetchError::Timeout));
    }

    #[test]
    fn the_system_bundle_is_read_when_there_is_one() {
        // Never connects; only builds the client the app uses (made with the first request).
        let net = Net::new();
        let _ = std::sync::LazyLock::force(&net.agent);
        assert!(read_bundle("/nonexistent/patina-ca.pem").is_none());
    }
}
