// SPDX-License-Identifier: GPL-3.0-or-later
//! A local HTTPS server for the tests of the plugin network right: 127.0.0.1 on a port of the
//! system's choosing, certificates made in the test (a CA and a server certificate for
//! `localhost`), never the real network. One thread answers one connection at a time; dropping
//! the server stops and joins it.
//!
//! Paths: `/ok` (JSON), `/echo` (the request body), `/echo-auth` (the `Authorization` header it
//! got), `/redirect` (302 to another server), `/big` (one byte over the plugin limit), `/binary`
//! (not UTF-8), `/slow` (answers later than the tests' read timeout), `/status/500`,
//! `/api/v1/alarms` (the open alarms as the example plugin alarm-feed reads them), `/huge`
//! (16 MiB of JSON text, the API 3 default limit), `/huge-plus` (one byte more), `/gzip`
//! (gzip-compressed JSON), `/gzip-bomb` (a few KiB that unpack to 17 MiB), `/brotli` (an
//! encoding nobody asked for), `/api/v2/alarms` (the open alarms as the example plugin alarm-list
//! reads them: [`ALARM_LIST`] alarms, about 1 MB of JSON, gzip-compressed).
//!
//! Files set with [`Server::set_file`] (the plugin repository tests) are served before these
//! paths: a status with its body; for a 3xx the body is the `Location`.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

/// How long `/slow` waits before it answers.
pub const SLOW: Duration = Duration::from_millis(1500);
const MAX_HEAD: usize = 16 << 10;

/// The certificate the server shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaf {
    /// For `localhost`, by the CA the client trusts.
    Trusted,
    /// For `other.invalid`, by the trusted CA (the name does not match).
    OtherName,
    /// For `localhost`, by a CA the client does not know.
    Untrusted,
}

/// Answers by path (`/repo/index.json`): a status and its body (for a 3xx: the `Location`).
pub type Files = Arc<Mutex<BTreeMap<String, (u16, Vec<u8>)>>>;

/// A request as the server got it (header names in lower case).
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The key exchange group of the TLS handshake (`X25519MLKEM768`).
    pub group: String,
}

pub struct Server {
    port: u16,
    ca: Vec<u8>,
    seen: Arc<Mutex<Vec<Seen>>>,
    #[allow(
        dead_code,
        reason = "the repository client is not wired into the app yet"
    )]
    files: Files,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// A CA with its own name.
fn ca(name: &str) -> (CertificateParams, KeyPair, Vec<u8>) {
    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("a CA key");
    let mut params = CertificateParams::new(Vec::<String>::new()).expect("CA parameters");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.distinguished_name.push(DnType::CommonName, name);
    let cert = params.self_signed(&key).expect("a CA certificate");
    (params, key, cert.der().to_vec())
}

/// The server's certificate for `name` by the CA, and its key (PKCS #8).
fn leaf(name: &str, ca_params: CertificateParams, ca_key: &KeyPair) -> (Vec<u8>, Vec<u8>) {
    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("a server key");
    let params = CertificateParams::new(vec![name.to_owned()]).expect("server parameters");
    let issuer = Issuer::new(ca_params, ca_key);
    let cert = params
        .signed_by(&key, &issuer)
        .expect("a server certificate");
    (cert.der().to_vec(), key.serialize_der())
}

impl Server {
    /// Starts a server that shows `leaf`.
    pub fn start(leaf_kind: Leaf) -> Server {
        Server::start_with_files(leaf_kind, Files::default())
    }

    /// Starts a server that shows `leaf` and serves `files` before its fixed paths.
    pub fn start_with_files(leaf_kind: Leaf, files: Files) -> Server {
        let (ca_params, ca_key, ca_der) = ca("Patina test CA");
        let (cert, key) = match leaf_kind {
            Leaf::Trusted => leaf("localhost", ca_params, &ca_key),
            Leaf::OtherName => leaf("other.invalid", ca_params, &ca_key),
            Leaf::Untrusted => {
                let (other_params, other_key, _) = ca("Unknown test CA");
                leaf("localhost", other_params, &other_key)
            }
        };
        // The provider's default groups, as a public server offers them.
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(cert)],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
            )
            .expect("a server configuration");
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        let port = listener.local_addr().expect("the port").port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (seen, files, stop) = (seen.clone(), files.clone(), stop.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    // A thread per connection: a request the client gave up on (`/slow`) must
                    // not hold up the next one.
                    if let Ok(stream) = stream {
                        let (config, seen, files) = (config.clone(), seen.clone(), files.clone());
                        std::thread::spawn(move || serve(stream, &config, &seen, &files));
                    }
                }
            })
        };
        Server {
            port,
            ca: ca_der,
            seen,
            files,
            stop,
            thread: Some(thread),
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The trusted CA's certificate (DER).
    pub fn ca(&self) -> &[u8] {
        &self.ca
    }

    /// The requests so far, oldest first.
    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    #[allow(
        dead_code,
        reason = "the repository client is not wired into the app yet"
    )]
    /// Serves `body` with `status` at `path` from now on (for a 3xx, `body` is the `Location`).
    pub fn set_file(&self, path: &str, status: u16, body: Vec<u8>) {
        self.files
            .lock()
            .unwrap()
            .insert(path.to_owned(), (status, body));
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the thread up from `accept`.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// One connection: the TLS handshake, one request, one answer.
fn serve(
    stream: TcpStream,
    config: &Arc<rustls::ServerConfig>,
    seen: &Mutex<Vec<Seen>>,
    files: &Files,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(connection) = rustls::ServerConnection::new(config.clone()) else {
        return;
    };
    let mut tls = rustls::StreamOwned::new(connection, stream);
    // The client gives up on a certificate it does not accept: nothing arrives then.
    let Some(head) = read_head(&mut tls) else {
        return;
    };
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let path = first.next().unwrap_or_default().to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0)
        .min(MAX_HEAD);
    let mut body = vec![0; length];
    if tls.read_exact(&mut body).is_err() {
        return;
    }
    let auth = headers
        .iter()
        .find(|(name, _)| name == "authorization")
        .map(|(_, value)| value.clone())
        .unwrap_or_default();
    seen.lock().unwrap().push(Seen {
        method,
        path: path.clone(),
        headers,
        body: body.clone(),
        group: tls
            .conn
            .negotiated_key_exchange_group()
            .map(|group| format!("{:?}", group.name()))
            .unwrap_or_default(),
    });
    let route = path.split('?').next().unwrap_or_default();
    let file = files.lock().unwrap().get(route).cloned();
    let (status, extra, answer) = match file {
        Some((code, body)) => file_answer(code, body),
        None => {
            let (status, extra, answer) = route_answer(route, body, auth);
            (status.to_owned(), extra.to_owned(), answer)
        }
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
        answer.len()
    );
    let _ = tls.write_all(response.as_bytes());
    let _ = tls.write_all(&answer);
    tls.conn.send_close_notify();
    let _ = tls.flush();
}

/// The answer for a file set with [`Server::set_file`]: status line, extra headers, body.
fn file_answer(code: u16, body: Vec<u8>) -> (String, String, Vec<u8>) {
    let reason = match code {
        200 => "OK",
        301 => "Moved Permanently",
        302 => "Found",
        404 => "Not Found",
        _ => "Status",
    };
    if (300..400).contains(&code) {
        let location = String::from_utf8_lossy(&body).into_owned();
        (
            format!("{code} {reason}"),
            format!("Location: {location}\r\n"),
            Vec::new(),
        )
    } else {
        (
            format!("{code} {reason}"),
            "Content-Type: application/octet-stream\r\n".to_owned(),
            body,
        )
    }
}

/// The answer of a fixed path: status line, extra headers, body.
fn route_answer(route: &str, body: Vec<u8>, auth: String) -> (&'static str, &'static str, Vec<u8>) {
    const JSON: &str = "Content-Type: application/json\r\n";
    const GZIP: &str = "Content-Type: application/json\r\nContent-Encoding: gzip\r\n";
    match route {
        "/huge" => ("200 OK", JSON, huge(HUGE)),
        "/huge-plus" => ("200 OK", JSON, huge(HUGE + 1)),
        "/gzip" => ("200 OK", GZIP, gzip(br#"{"ok":"unpacked"}"#)),
        "/gzip-bomb" => ("200 OK", GZIP, gzip(&vec![b' '; HUGE + (1 << 20)])),
        "/brotli" => (
            "200 OK",
            "Content-Type: application/json\r\nContent-Encoding: br\r\n",
            b"{}".to_vec(),
        ),
        "/ok" => (
            "200 OK",
            "Content-Type: application/json\r\n",
            br#"{"ok":true}"#.to_vec(),
        ),
        "/echo" => ("200 OK", "Content-Type: text/plain\r\n", body),
        "/echo-auth" => ("200 OK", "Content-Type: text/plain\r\n", auth.into_bytes()),
        "/redirect" => (
            "302 Found",
            "Location: https://other.invalid/x\r\n",
            Vec::new(),
        ),
        "/big" => (
            "200 OK",
            "Content-Type: text/plain\r\n",
            vec![b'x'; SMALL_BODY + 1],
        ),
        "/binary" => (
            "200 OK",
            "Content-Type: application/octet-stream\r\n",
            vec![0xff, 0xfe, 0xfd],
        ),
        "/slow" => {
            std::thread::sleep(SLOW);
            ("200 OK", "", b"late".to_vec())
        }
        "/status/500" => ("500 Internal Server Error", "", b"oops".to_vec()),
        // The open alarms as the example plugin alarm-feed reads them (examples/plugins).
        "/api/v1/alarms" => (
            "200 OK",
            "Content-Type: application/json\r\n",
            br#"{"alarms":[{"host":"cam-7.example.org"},{"host":"db-1.example.org"}]}"#.to_vec(),
        ),
        // The open alarms as the example plugin alarm-list reads them, compressed.
        "/api/v2/alarms" => ("200 OK", GZIP, gzip(&alarm_list())),
        _ => ("404 Not Found", "", Vec::new()),
    }
}

/// The number of alarms of `/api/v2/alarms`: a quarter of them of each severity.
pub const ALARM_LIST: usize = 4000;

/// The JSON of `/api/v2/alarms`, about 1 MB: the size of a real alarm system's answer.
pub fn alarm_list() -> Vec<u8> {
    const SEVERITIES: [&str; 4] = ["critical", "major", "minor", "info"];
    const SOURCES: [&str; 4] = ["disk", "backup", "nginx", "cron"];
    let alarms: Vec<String> = (0..ALARM_LIST)
        .map(|index| {
            format!(
                r#"{{"id":"a-{index}","host":"host-{:04}.example.com","severity":"{}","source":"{}","text":"Check {index} failed: the last three probes timed out, see the runbook of the service for the next steps","since":{},"acknowledged":false,"tags":["rack-{}","team-ops"]}}"#,
                index % 500,
                SEVERITIES[index % 4],
                SOURCES[index % 4],
                1_767_200_000 + index,
                index % 40
            )
        })
        .collect();
    format!(
        r#"{{"total":{ALARM_LIST},"alarms":[{}]}}"#,
        alarms.join(",")
    )
    .into_bytes()
}

/// What the `/big` answer exceeds by one byte: the limit of a small request.
pub const SMALL_BODY: usize = 64 << 10;

/// The size of `/huge`: the answer limit of a plugin request.
pub const HUGE: usize = 16 << 20;

/// A JSON string of `len` bytes: `"xxx…"`.
fn huge(len: usize) -> Vec<u8> {
    let mut body = vec![b'x'; len];
    body[0] = b'"';
    body[len - 1] = b'"';
    body
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// The request line and headers, up to the empty line.
fn read_head(tls: &mut impl Read) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > MAX_HEAD || tls.read(&mut byte).ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    Some(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_stops_when_dropped() {
        let server = Server::start(Leaf::Trusted);
        let port = server.port();
        assert!(!server.ca().is_empty());
        drop(server);
        // Nobody accepts on the port any more (a refused or reset connection).
        let connected = TcpStream::connect(("127.0.0.1", port));
        if let Ok(mut stream) = connected {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut buf = [0u8; 1];
            assert!(!matches!(stream.read(&mut buf), Ok(1)));
        }
    }
}
