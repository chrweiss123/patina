// SPDX-License-Identifier: GPL-3.0-or-later
//! The HTTPS client of the plugin network right: makes the requests `plugin::net::plan` checked,
//! on a plugin's behalf (`plugin::exchange`). Besides the updater, the only part of Patina that
//! talks to the network.
//!
//! HTTPS only, certificates checked against the system's trusted certificates (the CA bundle of
//! the distribution; Mozilla's roots when there is none), no redirects followed (a 3xx goes back
//! to the plugin), no cookies, no compression, short timeouts and a cap on the response. A proxy
//! from the environment is used as for the updater. Tests talk only to `test_https.rs` with a CA
//! made in the test and never use a proxy.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use ureq::tls::{Certificate, PemItem, RootCerts, TlsConfig, TlsProvider};

use crate::plugin::net::{self, FetchError, Fetched, Fetcher, Method, Plan};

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

/// How long the steps of one request may take.
#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    /// Name lookup and connection setup including TLS, each.
    pub connect: Duration,
    /// Waiting for the response headers, and every single read.
    pub read: Duration,
    /// The whole request with its response.
    pub total: Duration,
}

impl Timeouts {
    pub const DEFAULT: Timeouts = Timeouts {
        connect: net::CONNECT,
        read: net::READ,
        total: net::REQUEST_TOTAL,
    };
}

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
            Timeouts::DEFAULT,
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
        // As for the updater: ring offers no post-quantum key exchange; classic TLS 1.3/1.2 it is.
        #[allow(
            deprecated,
            reason = "rustls deprecates ring for lacking post-quantum key exchange; see above"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(provider)
            .root_certs(roots)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .ip_family(family)
            .proxy(proxy)
            .max_redirects(0)
            .save_redirect_history(false)
            .http_status_as_error(false)
            .max_response_header_size(net::MAX_RESPONSE_HEADER)
            .timeout_resolve(Some(timeouts.connect))
            .timeout_connect(Some(timeouts.connect))
            .timeout_recv_response(Some(timeouts.read))
            .timeout_per_read(Some(timeouts.read))
            .timeout_global(Some(timeouts.total))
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
fn system_roots() -> Option<RootCerts> {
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

fn read_bundle(path: &str) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let mut pem = Vec::new();
    file.take(MAX_BUNDLE + 1).read_to_end(&mut pem).ok()?;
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
        auth: Option<(&str, &str)>,
        limit: Duration,
    ) -> Result<Fetched, FetchError> {
        let url = plan.url();
        let total = Some(limit.min(self.total));
        let headers = plan
            .headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .chain(auth);
        let result = match plan.method {
            Method::Get => {
                let mut request = self.agent.get(&url);
                for (name, value) in headers {
                    request = request.header(name, value);
                }
                request.config().timeout_global(total).build().call()
            }
            Method::Post => {
                let mut request = self.agent.post(&url);
                for (name, value) in headers {
                    request = request.header(name, value);
                }
                let body = plan.body.as_deref().unwrap_or_default();
                request
                    .config()
                    .timeout_global(total)
                    .build()
                    .send(body.as_bytes())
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
        let body = response
            .body_mut()
            .with_config()
            .limit(net::MAX_BODY as u64)
            .read_to_vec()
            .map_err(|error| fetch_error(&error))?;
        Ok(Fetched {
            status,
            content_type,
            location,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex;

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
        net::plan(&approved, &request, None).unwrap()
    }

    fn fetch(server: &Server, path: &str) -> Result<Fetched, FetchError> {
        Net::for_tests(server.ca(), SHORT).fetch(&plan_for(server, path), None, SHORT.total)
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
        let net = Net::for_tests(server.ca(), SHORT);
        let mut post = plan_for(&server, "/echo");
        post.method = Method::Post;
        post.body = Some("{\"q\":1}".into());
        let echoed = net.fetch(&post, None, SHORT.total).unwrap();
        assert_eq!(echoed.body, b"{\"q\":1}");
        let seen = server.seen();
        assert_eq!(
            (seen[1].method.as_str(), seen[1].body.as_slice()),
            ("POST", &b"{\"q\":1}"[..])
        );
        let failed = net
            .fetch(&plan_for(&server, "/status/500"), None, SHORT.total)
            .unwrap();
        assert_eq!((failed.status, failed.body.as_slice()), (500, &b"oops"[..]));
        // The token header goes only where it is given.
        let with = net
            .fetch(
                &plan_for(&server, "/echo-auth"),
                Some(("authorization", "Bearer tok3n")),
                SHORT.total,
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
        let net = Net::for_tests(server.ca(), SHORT);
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
        assert_eq!(fetch(&server, "/slow"), Err(FetchError::Timeout));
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
        let plan = net::plan(&approved, &request, None).unwrap();
        let net = Net::for_tests(server.ca(), SHORT);
        assert_eq!(
            net.fetch(&plan, None, SHORT.total),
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
            secret: None,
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
        let net = Net::for_tests(server.ca(), SHORT);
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
        job.secret = Some(Secret {
            header: "Authorization".into(),
            prefix: "Bearer ".into(),
            hosts: vec![host(&server)],
            key: "unsigned".into(),
        });
        let net = Net::for_tests(server.ca(), SHORT);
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

    #[test]
    fn the_system_bundle_is_read_when_there_is_one() {
        // Never connects; only builds the client the app uses.
        let _ = Net::new();
        assert!(read_bundle("/nonexistent/patina-ca.pem").is_none());
    }
}
