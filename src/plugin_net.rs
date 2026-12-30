// SPDX-License-Identifier: GPL-3.0-or-later
//! The HTTPS client of the plugin network right: makes the requests `plugin::net::plan` checked,
//! on a plugin's behalf (`plugin::exchange`). Besides the updater, the only part of Patina that
//! talks to the network.
//!
//! HTTPS only, certificates checked against the system's trusted certificates (the CA bundle of
//! the distribution; Mozilla's roots when there is none), no redirects followed (a 3xx goes back
//! to the plugin), no cookies, short timeouts and a cap on the response. API 3 plugins get their
//! own limit and timeouts (`net::Transfer`) and gzip: Patina asks for it and undoes it, and the
//! limit holds for the compressed transfer and for what it unpacks to (no zip bomb gets through).
//! A proxy from the environment is used as for the updater. Tests talk only to `test_https.rs` with a CA
//! made in the test and never use a proxy.

use std::io::Read;
use std::time::Duration;

use ureq::config::ConfigBuilder;
use ureq::tls::{Certificate, PemItem, RootCerts};
use ureq::typestate::RequestScope;

use crate::plugin::net::{self, FetchError, Fetched, Fetcher, Method, Plan, Transfer};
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
    agent: ureq::Agent,
    total: Duration,
}

impl Net {
    /// The client for plugins: the system's trusted certificates, the proxy of the environment.
    /// Reads the CA bundle: not on the UI thread.
    pub fn new() -> Net {
        let roots = system_roots().unwrap_or(RootCerts::WebPki);
        Net::build(
            roots,
            ureq::Proxy::try_from_env(),
            ureq::config::IpFamily::Any,
            DEFAULT_TIMEOUTS,
        )
    }

    /// A client that trusts only `ca` (DER), uses no proxy and IPv4 only (the local test server).
    #[cfg(test)]
    pub fn for_tests(ca: &[u8], timeouts: Timeouts) -> Net {
        let roots = RootCerts::new_with_certs(&[Certificate::from_der(ca).to_owned()]);
        Net::build(roots, None, ureq::config::IpFamily::Ipv4Only, timeouts)
    }

    fn build(
        roots: RootCerts,
        proxy: Option<ureq::Proxy>,
        family: ureq::config::IpFamily,
        timeouts: Timeouts,
    ) -> Net {
        let builder = ureq::Agent::config_builder()
            .tls_config(tls_config(roots))
            .https_only(true)
            .ip_family(family)
            .proxy(proxy)
            .max_redirects(0)
            .save_redirect_history(false)
            .http_status_as_error(false)
            .max_response_header_size(net::MAX_RESPONSE_HEADER);
        let agent = timeouts
            .apply(builder)
            .user_agent(format!("patina/{} plugin", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Net {
            agent,
            total: timeouts.total,
        }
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
        // API 1 and 2 keep the client's own timeouts; API 3 brings its own.
        let v3 = transfer != Transfer::V2;
        let total = Some(limit.min(if v3 { transfer.total } else { self.total }));
        let gzip = transfer.gzip.then_some(("accept-encoding", "gzip"));
        let headers = plan
            .headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .chain(gzip)
            .chain(auth.iter().map(|(name, value)| (*name, *value)));
        let connect = v3.then_some(transfer.connect);
        let result = match plan.method {
            Method::Get | Method::Delete => {
                let mut request = if plan.method == Method::Delete {
                    self.agent.delete(&url)
                } else {
                    self.agent.get(&url)
                };
                for (name, value) in headers {
                    request = request.header(name, value);
                }
                timed(request.config(), total, connect).build().call()
            }
            Method::Post | Method::Put => {
                let mut request = if plan.method == Method::Put {
                    self.agent.put(&url)
                } else {
                    self.agent.post(&url)
                };
                for (name, value) in headers {
                    request = request.header(name, value);
                }
                let body: &[u8] = plan.body.as_deref().unwrap_or_default();
                timed(request.config(), total, connect)
                    .build()
                    .send(body)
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

/// The timeouts of one request: `total` for all of it; with `connect` (API 3) also that for the
/// connection, and waiting for the answer and each read may take as long as the whole request.
fn timed<B>(
    config: ConfigBuilder<RequestScope<B>>,
    total: Option<Duration>,
    connect: Option<Duration>,
) -> ConfigBuilder<RequestScope<B>> {
    let config = config.timeout_global(total);
    match connect {
        Some(connect) => config
            .timeout_resolve(Some(connect))
            .timeout_connect(Some(connect))
            .timeout_recv_response(total)
            .timeout_per_read(total),
        None => config,
    }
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
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::i18n::Lang;
    use crate::plugin::api::{self, Call, FetchFor};
    use crate::plugin::exchange::{self, Job};
    use crate::plugin::limits::RateLimit;
    use crate::plugin::net::{parse_host_entry, HostEntry, RawRequest};
    use crate::plugin::{CallError, Caller};
    use crate::test_https::{Leaf, Server};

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

    fn host(server: &Server) -> HostEntry {
        parse_host_entry(&format!("localhost:{}", server.port())).unwrap()
    }

    fn plan_for(server: &Server, path: &str) -> Plan {
        let approved = [host(server)];
        let request = RawRequest {
            id: "a".into(),
            url: format!("https://localhost:{}{path}", server.port()),
            headers: vec![("Accept".into(), "application/json".into())],
            ..RawRequest::default()
        };
        net::plan(&approved, &request, &[]).unwrap()
    }

    fn fetch(server: &Server, path: &str) -> Result<Fetched, FetchError> {
        Net::for_tests(server.ca(), ROOMY).fetch(&plan_for(server, path), &[], ROOMY.total)
    }

    /// `fetch` with the client's short timeouts (for `/slow`).
    fn fetch_short(server: &Server, path: &str) -> Result<Fetched, FetchError> {
        Net::for_tests(server.ca(), SHORT).fetch(&plan_for(server, path), &[], SHORT.total)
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
        let approved = [parse_host_entry(&format!("localhost:{port}")).unwrap()];
        let request = RawRequest {
            id: "a".into(),
            url: format!("https://localhost:{port}/"),
            ..RawRequest::default()
        };
        let plan = net::plan(&approved, &request, &[]).unwrap();
        let net = Net::for_tests(server.ca(), ROOMY);
        assert_eq!(
            net.fetch(&plan, &[], ROOMY.total),
            Err(FetchError::Connect)
        );
    }

    /// A plugin that asks for `/binary` and `/ok` (with `token`: `/echo-auth` with its token),
    /// then reports what it got.
    struct Plugin {
        url: String,
        token: bool,
        requests: Mutex<Vec<serde_json::Value>>,
    }

    impl Caller for Plugin {
        fn call(
            &self,
            _plugin: &str,
            input: Vec<u8>,
            _timeout: Duration,
        ) -> Result<Vec<u8>, CallError> {
            let request: serde_json::Value = serde_json::from_slice(&input).unwrap();
            let first = request["call"] == "refresh";
            self.requests.lock().unwrap().push(request);
            let answer = if first && self.token {
                serde_json::json!({"fetch": [
                    {"id": "auth", "url": format!("{}/echo-auth", self.url), "secret": true}
                ]})
            } else if first {
                serde_json::json!({"fetch": [
                    {"id": "binary", "url": format!("{}/binary", self.url)},
                    {"id": "ok", "url": format!("{}/ok", self.url)}
                ]})
            } else {
                serde_json::json!({"actions": [{"status": {"text": "done"}}]})
            };
            Ok(answer.to_string().into_bytes())
        }
    }

    fn job(server: &Server) -> Job {
        Job {
            plugin: "alarm-feed".into(),
            api: 2,
            lang: Lang::En,
            origin: FetchFor::Refresh,
            command: None,
            request: api::request_json(&Call::Refresh, 2, Lang::En),
            timeout: Duration::from_secs(5),
            hosts: vec![host(server)],
            budget: net::EXCHANGE_BUDGET,
            cancel: Arc::new(AtomicBool::new(false)),
            limiter: Arc::new(Mutex::new(RateLimit::network())),
            secrets: Vec::new(),
            settings: None,
            transfer: net::Transfer::V2,
        }
    }

    #[test]
    fn an_exchange_reaches_the_local_server_and_back() {
        let server = Server::start(Leaf::Trusted);
        let plugin = Plugin {
            url: format!("https://localhost:{}", server.port()),
            token: false,
            requests: Mutex::new(Vec::new()),
        };
        let net = Net::for_tests(server.ca(), ROOMY);
        let answer = exchange::run(job(&server), &plugin, Some(&net), None).unwrap();
        assert!(String::from_utf8(answer).unwrap().contains("done"));
        let requests = plugin.requests.lock().unwrap();
        assert_eq!(
            requests[1]["responses"],
            serde_json::json!([
                {"id": "binary", "error": "not-text"},
                {"id": "ok", "status": 200, "type": "application/json", "body": "{\"ok\":true}"}
            ])
        );
        assert_eq!(server.seen().len(), 2);
    }

    #[test]
    fn the_token_reaches_the_server_and_never_the_plugin() {
        use crate::plugin::exchange::Secret;
        use crate::plugin::secret::{MemoryStore, SecretStore, Token};
        let server = Server::start(Leaf::Trusted);
        let plugin = Plugin {
            url: format!("https://localhost:{}", server.port()),
            token: true,
            requests: Mutex::new(Vec::new()),
        };
        let store = MemoryStore::default();
        store
            .set(
                "alarm-feed",
                "unsigned",
                "x",
                &Token::new("tok3n-XYZ").unwrap(),
            )
            .unwrap();
        let mut job = job(&server);
        job.secrets = vec![(
            crate::plugin::net::SecretRef::Main,
            Secret {
                header: "Authorization".into(),
                prefix: "Bearer ".into(),
                hosts: vec![host(&server)],
                key: "unsigned".into(),
                slot: "alarm-feed".into(),
            },
        )];
        let net = Net::for_tests(server.ca(), ROOMY);
        let ran = exchange::execute(job, &plugin, Some(&net), Some(&store), None);
        assert!(ran.result.is_ok() && ran.notes.is_empty());
        let seen = server.seen();
        let auth = seen[0]
            .headers
            .iter()
            .find(|(name, _)| name == "authorization")
            .map(|(_, value)| value.as_str());
        assert_eq!(auth, Some("Bearer tok3n-XYZ"));
        let requests = plugin.requests.lock().unwrap();
        assert_eq!(
            requests[1]["responses"][0]["body"],
            format!("Bearer {}", net::SCRUBBED)
        );
        assert!(!serde_json::to_string(&*requests).unwrap().contains("tok3n"));
    }

    /// `path` with the transfer of API 3 (`transfer`) in place of API 2's.
    fn fetch_v3(server: &Server, path: &str, transfer: Transfer) -> Result<Fetched, FetchError> {
        let mut plan = plan_for(server, path);
        plan.transfer = transfer;
        Net::for_tests(server.ca(), SHORT).fetch(&plan, &[], transfer.total)
    }

    #[test]
    fn api_3_reads_16_mib_unpacks_gzip_and_stops_bombs() {
        let _large = crate::plugin::fixtures::LARGE_MEMORY
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::test_https::HUGE;
        let server = Server::start(Leaf::Trusted);
        let v3 = Transfer::v3(net::DEFAULT_RESPONSE_MIB, None, None);
        let huge = fetch_v3(&server, "/huge", v3).unwrap();
        assert_eq!(huge.body.len(), HUGE);
        assert_eq!(
            fetch_v3(&server, "/huge-plus", v3),
            Err(FetchError::TooLarge)
        );
        // The manifest's 17 MiB or more: one byte more fits.
        let more = Transfer::v3(17, None, None);
        assert_eq!(
            fetch_v3(&server, "/huge-plus", more).unwrap().body.len(),
            HUGE + 1
        );
        let seen = server.seen();
        assert!(seen.iter().all(|seen| seen
            .headers
            .iter()
            .any(|header| *header == ("accept-encoding".to_owned(), "gzip".to_owned()))));
        let unpacked = fetch_v3(&server, "/gzip", v3).unwrap();
        assert_eq!(unpacked.body, br#"{"ok":"unpacked"}"#);
        // A few KiB that unpack to more than the limit: stopped there.
        assert_eq!(
            fetch_v3(&server, "/gzip-bomb", v3),
            Err(FetchError::TooLarge)
        );
        let small = Transfer {
            max_body: 1 << 10,
            ..v3
        };
        assert_eq!(
            fetch_v3(&server, "/gzip-bomb", small),
            Err(FetchError::TooLarge)
        );
        assert_eq!(fetch_v3(&server, "/brotli", v3), Err(FetchError::Failed));
        // API 2 as before: no gzip asked for or undone, 64 KiB at most.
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
    fn api_3_requests_take_their_own_timeouts() {
        let server = Server::start(Leaf::Trusted);
        // `/slow` answers after 1.5 s: later than a 1 s request may take, and later than the
        // test client's own read timeout (0.7 s), which a 3 s request replaces.
        let short = Transfer::v3(16, Some(1), Some(1));
        assert_eq!(fetch_v3(&server, "/slow", short), Err(FetchError::Timeout));
        let long = Transfer::v3(16, Some(1), Some(3));
        assert_eq!(fetch_v3(&server, "/slow", long).unwrap().body, b"late");
        // API 2 keeps the client's timeouts.
        assert_eq!(fetch_short(&server, "/slow"), Err(FetchError::Timeout));
    }

    /// Asks for `/huge` and keeps the `fetched` request it gets.
    struct Huge {
        url: String,
        fetched: Mutex<Option<Vec<u8>>>,
    }

    impl Caller for Huge {
        fn call(
            &self,
            _plugin: &str,
            input: Vec<u8>,
            _timeout: Duration,
        ) -> Result<Vec<u8>, CallError> {
            let request: serde_json::Value = serde_json::from_slice(&input).unwrap();
            if request["call"] == "fetched" {
                *self.fetched.lock().unwrap() = Some(input);
                return Ok(br#"{"actions":[]}"#.to_vec());
            }
            let answer = serde_json::json!({"fetch": [
                {"id": "all", "url": format!("{}/huge", self.url), "timeout": 120}
            ]});
            Ok(answer.to_string().into_bytes())
        }
    }

    #[test]
    fn a_16_mib_answer_reaches_an_api_3_plugin() {
        let _large = crate::plugin::fixtures::LARGE_MEMORY
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::plugin_rt::Runtime;
        use crate::test_https::HUGE;
        let server = Server::start(Leaf::Trusted);
        let plugin = Huge {
            url: format!("https://localhost:{}", server.port()),
            fetched: Mutex::new(None),
        };
        let mut job = job(&server);
        job.api = 3;
        job.request = api::request_json(&Call::Refresh, 3, Lang::En);
        job.transfer = Transfer::v3(net::DEFAULT_RESPONSE_MIB, None, None);
        job.budget = net::exchange_budget(3);
        let net = Net::for_tests(server.ca(), ROOMY);
        exchange::run(job, &plugin, Some(&net), None).unwrap();
        let fetched = plugin.fetched.lock().unwrap().take().unwrap();
        let json: serde_json::Value = serde_json::from_slice(&fetched).unwrap();
        let body = json["responses"][0]["body"].as_str().unwrap();
        assert_eq!(body.len(), HUGE, "{}", json["responses"][0]);
        // The same request into the sandbox: a module that reads it whole and parses it.
        let runtime = Runtime::start().unwrap();
        let module = crate::plugin::fixtures::growing_wasm(4);
        runtime.load("p", module, Duration::from_secs(60)).unwrap();
        assert_eq!(
            runtime.call("p", fetched, Duration::from_secs(60)).unwrap(),
            b"}"
        );
    }

    #[test]
    fn the_system_bundle_is_read_when_there_is_one() {
        // Never connects; only builds the client the app uses.
        let _ = Net::new();
        assert!(read_bundle("/nonexistent/patina-ca.pem").is_none());
    }
}
