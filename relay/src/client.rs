//! A blocking client of the relay, for Patina and the tests. It runs the outer layer only: TLS
//! (or WebSocket behind a reverse proxy), the check of the pinned relay identity, the access
//! key, addresses and frames. What travels in `send` payloads is the caller's business (sealed
//! link frames).
//!
//! The order matters: the access key leaves the device only after the relay proved its pinned
//! identity, and in the modes where the relay terminates TLS that proof is bound to this TLS
//! connection, so nobody in between can collect access keys.

use crate::identity;
use crate::tls;
use patina_link::relay::{
    self as link, RelayAddress, RelayError, RelayFrame, StreamDecoder, MAX_RELAY_FRAME_LEN,
    MAX_TEAM_BODY_LEN, RELAY_PROTOCOL_VERSION,
};
use patina_link::{AccessKey, AddressKey};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

/// How the relay is reached.
#[derive(Debug, Clone)]
pub enum Mode {
    /// TLS terminated by the relay, length-prefixed frames.
    Tls,
    /// TLS terminated by the relay, WebSocket inside; `path` of the WebSocket URL.
    Wss { path: String },
    /// A reverse proxy with a public certificate in front (checked against `roots`), WebSocket
    /// inside. The relay hello cannot be bound to that TLS connection; it is still signed.
    Proxy {
        path: String,
        roots: Arc<rustls::RootCertStore>,
    },
    /// Plain WebSocket without TLS: only for a relay on the same machine (tests).
    PlainWs { path: String },
}

#[derive(Debug, Clone)]
pub struct Options {
    pub host: String,
    pub port: u16,
    pub mode: Mode,
    /// The fingerprint the relay must show (`identity::fingerprint`), from the invitation.
    pub fingerprint: String,
    pub timeout: Duration,
}

/// What the client learnt about the connection, for the status display.
#[derive(Debug, Clone)]
pub struct Info {
    /// The negotiated TLS key exchange group (`None` for plain WebSocket).
    pub group: Option<String>,
    /// Whether that group is a hybrid post-quantum one.
    pub pq: bool,
    /// Whether the relay's identity proof is bound to this TLS connection.
    pub bound: bool,
    pub fingerprint: String,
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Tls(String),
    /// The relay showed another identity than the pinned one, or its proof failed.
    Identity,
    /// The relay refused (unknown key, limit, an address another client holds, blocked).
    Refused(RelayError),
    /// The relay speaks another relay protocol version (it refused ours, or its hello names
    /// another one): Patina and patina-relay must be updated together.
    Version,
    /// The relay sent something that breaks the protocol.
    Protocol,
}

/// What [`Error::Version`] says (Patina shows its own translation of the same text).
pub const VERSION_MISMATCH: &str = "This relay speaks an older or newer protocol: update Patina \
     and patina-relay together (relay protocol 2 since Patina 2.3).";

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Tls(e) => write!(f, "TLS: {e}"),
            Error::Identity => write!(f, "the relay's identity does not match the pinned one"),
            Error::Refused(r) => write!(f, "the relay refused: {r:?}"),
            Error::Version => f.write_str(VERSION_MISMATCH),
            Error::Protocol => write!(f, "the relay broke the protocol"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// Accepts the relay's throwaway certificate but checks that the TLS handshake was signed with
/// its key; who the relay is, the exporter-bound identity proof decides.
#[derive(Debug)]
struct ThrowawayCert(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for ThrowawayCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not offered".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// The client TLS config: TLS 1.3, 256-bit suites, only the hybrid post-quantum groups (in every
/// mode, also to a reverse proxy).
pub fn client_config(mode: &Mode) -> Result<Arc<ClientConfig>, Error> {
    let tls_err = |e: rustls::Error| Error::Tls(e.to_string());
    let provider = Arc::new(tls::provider(tls::pq_groups()));
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(tls_err)?;
    let config = match mode {
        Mode::Proxy { roots, .. } => builder.with_root_certificates(Arc::clone(roots)),
        _ => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(ThrowawayCert(provider))),
    }
    .with_no_client_auth();
    Ok(Arc::new(config))
}

/// The TCP stream under TLS and WebSocket, with an optional deadline for all reads: every
/// read waits at most until then, so a frame dripped in byte by byte (or a TLS record) cannot
/// stretch a wait beyond it.
struct Sock {
    tcp: TcpStream,
    deadline: Option<std::time::Instant>,
}

impl Read for Sock {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(deadline) = self.deadline {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.tcp.set_read_timeout(Some(left))?;
        }
        self.tcp.read(buf)
    }
}

impl Write for Sock {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tcp.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}

enum Stream {
    Tls(Box<StreamOwned<ClientConnection, Sock>>),
    Plain(Sock),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Tls(s) => s.read(buf),
            Stream::Plain(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Tls(s) => s.write(buf),
            Stream::Plain(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Tls(s) => s.flush(),
            Stream::Plain(s) => s.flush(),
        }
    }
}

enum Frames {
    /// The decoder keeps a partly received frame across read timeouts.
    Prefixed(Stream, StreamDecoder),
    Ws(Box<WebSocket<Stream>>),
}

pub struct Client {
    frames: Frames,
    tcp: TcpStream,
    pub info: Info,
    nonce: [u8; 32],
    challenge: [u8; 32],
    binding: Vec<u8>,
    /// The longest wait for an answer ([`Options::timeout`]).
    timeout: Duration,
    /// The relay's public identity key from its hello (checked against the pin).
    identity: Option<patina_link::sign::VerifyingKey>,
}

fn ws_err(e: tungstenite::Error) -> Error {
    match e {
        tungstenite::Error::Io(e) => Error::Io(e),
        other => Error::Io(io::Error::other(other.to_string())),
    }
}

impl Client {
    /// Connects and checks the relay's identity; the access key is not sent yet.
    pub fn connect(options: &Options) -> Result<Self, Error> {
        Self::open(options, true)
    }

    /// First contact with a relay added by hand: connects like [`Client::connect`] but does not
    /// compare the fingerprint with `options.fingerprint`. The hello signature is still checked
    /// against the key the relay shows (and the TLS channel binding). Sends nothing else and
    /// closes; the caller shows `info.fingerprint` to the user to confirm before pinning it.
    /// (A relay registered from a `patina-relay://` invitation needs no probe: the invitation
    /// carries the fingerprint.)
    pub fn probe(options: &Options) -> Result<Info, Error> {
        let client = Self::open(options, false)?;
        let info = client.info.clone();
        client.close();
        Ok(info)
    }

    fn open(options: &Options, check_pin: bool) -> Result<Self, Error> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
        let mut tcp = None;
        for addr in (options.host.as_str(), options.port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&addr, options.timeout) {
                Ok(stream) => {
                    tcp = Some(stream);
                    break;
                }
                Err(e) => last = e,
            }
        }
        let tcp = tcp.ok_or(last)?;
        tcp.set_read_timeout(Some(options.timeout))?;
        tcp.set_write_timeout(Some(options.timeout))?;
        tcp.set_nodelay(true)?;
        let control = tcp.try_clone()?;
        let (stream, exporter, group) = match &options.mode {
            Mode::PlainWs { .. } => (
                Stream::Plain(Sock {
                    tcp,
                    deadline: None,
                }),
                None,
                None,
            ),
            mode => {
                let name = ServerName::try_from(options.host.clone())
                    .map_err(|e| Error::Tls(e.to_string()))?;
                let mut conn = ClientConnection::new(client_config(mode)?, name)
                    .map_err(|e| Error::Tls(e.to_string()))?;
                let mut tcp = tcp;
                while conn.is_handshaking() {
                    conn.complete_io(&mut tcp)
                        .map_err(|e| Error::Tls(e.to_string()))?;
                }
                let group = conn.negotiated_key_exchange_group().map(|g| g.name());
                let exporter = match mode {
                    Mode::Proxy { .. } => None,
                    _ => Some(
                        conn.export_keying_material(
                            [0u8; tls::EXPORTER_LEN],
                            tls::EXPORTER_LABEL,
                            None,
                        )
                        .map_err(|e| Error::Tls(e.to_string()))?,
                    ),
                };
                (
                    Stream::Tls(Box::new(StreamOwned::new(
                        conn,
                        Sock {
                            tcp,
                            deadline: None,
                        },
                    ))),
                    exporter,
                    group,
                )
            }
        };
        let frames = match &options.mode {
            Mode::Tls => Frames::Prefixed(stream, StreamDecoder::new()),
            Mode::Wss { path } | Mode::Proxy { path, .. } | Mode::PlainWs { path } => {
                let scheme = if matches!(options.mode, Mode::PlainWs { .. }) {
                    "ws"
                } else {
                    "wss"
                };
                let url = format!("{scheme}://{}:{}{path}", options.host, options.port);
                // The relay sends nothing but relay frames: refuse anything larger up front.
                let mut config = WebSocketConfig::default();
                config.max_message_size = Some(MAX_RELAY_FRAME_LEN);
                config.max_frame_size = Some(MAX_RELAY_FRAME_LEN);
                // Unlimited by default: pongs to a relay that pings but never reads would pile up.
                config.max_write_buffer_size = config.write_buffer_size + 2 * MAX_RELAY_FRAME_LEN;
                let (ws, _) = tungstenite::client::client_with_config(url, stream, Some(config))
                    .map_err(|e| Error::Io(io::Error::other(e.to_string())))?;
                Frames::Ws(Box::new(ws))
            }
        };
        let nonce = *crate::codes::random::<32>();
        let mut client = Client {
            frames,
            tcp: control,
            info: Info {
                pq: group.is_some_and(tls::is_pq),
                group: group.map(tls::group_name),
                bound: exporter.is_some(),
                fingerprint: String::new(),
            },
            nonce,
            challenge: [0; 32],
            binding: exporter.map(|e| e.to_vec()).unwrap_or_default(),
            timeout: options.timeout,
            identity: None,
        };
        client.send_frame(&RelayFrame::ClientHello {
            version: RELAY_PROTOCOL_VERSION,
            nonce,
        })?;
        // A relay of another version refuses our hello (a newer one) or answers with its own
        // version (an older one, which does not check ours): both are a version mismatch, not
        // a broken protocol or a wrong identity.
        let hello = match client.recv() {
            Err(Error::Refused(RelayError::UnsupportedVersion)) => return Err(Error::Version),
            other => other?,
        };
        let RelayFrame::Hello {
            identity, version, ..
        } = &hello
        else {
            return Err(Error::Protocol);
        };
        // The identity first: a stranger in between that claims another version gets an
        // identity warning, not the advice to update.
        let fingerprint = identity::fingerprint(identity);
        // A fingerprint is public; compared in constant time anyway, it costs nothing.
        let pinned =
            subtle::ConstantTimeEq::ct_eq(fingerprint.as_bytes(), options.fingerprint.as_bytes());
        if check_pin && !bool::from(pinned) {
            return Err(Error::Identity);
        }
        if *version != RELAY_PROTOCOL_VERSION {
            return Err(Error::Version);
        }
        client.challenge = link::verify_hello(&hello, identity, &nonce, &client.binding)
            .map_err(|_| Error::Identity)?;
        client.info.fingerprint = fingerprint;
        client.identity = Some(identity.clone());
        Ok(client)
    }

    /// Sends any relay frame (the methods below cover the usual ones).
    pub fn send_frame(&mut self, frame: &RelayFrame) -> Result<(), Error> {
        let frame = frame.encode();
        match &mut self.frames {
            Frames::Prefixed(s, _) => {
                let len = u32::try_from(frame.len()).map_err(|_| Error::Protocol)?;
                s.write_all(&len.to_be_bytes())?;
                s.write_all(&frame)?;
                s.flush()?;
                Ok(())
            }
            Frames::Ws(ws) => ws.send(Message::Binary(frame.into())).map_err(ws_err),
        }
    }

    /// The next frame from the relay (`Deliver`, `Unreachable`, `Pong`, ...); a refusal is an
    /// error. Waits up to the read timeout.
    ///
    /// Resumable: when the read timeout strikes in the middle of a frame, the error is
    /// `Io(WouldBlock or TimedOut)` and the bytes received so far are kept for the next call.
    pub fn recv(&mut self) -> Result<RelayFrame, Error> {
        let frame = match &mut self.frames {
            Frames::Prefixed(s, decoder) => loop {
                match decoder.next_frame() {
                    Ok(Some(frame)) => break Decoded::Frame(frame),
                    Ok(None) => {}
                    Err(_) => return Err(Error::Protocol),
                }
                let mut buf = [0u8; 16 * 1024];
                match s.read(&mut buf) {
                    Ok(0) => return Err(Error::Io(io::ErrorKind::UnexpectedEof.into())),
                    Ok(n) => decoder.push(&buf[..n]),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(Error::Io(e)),
                }
            },
            Frames::Ws(ws) => loop {
                match ws.read().map_err(ws_err)? {
                    Message::Binary(data) => break Decoded::Bytes(data.to_vec()),
                    Message::Close(_) => {
                        return Err(Error::Io(io::ErrorKind::ConnectionAborted.into()))
                    }
                    _ => continue,
                }
            },
        };
        let frame = match frame {
            Decoded::Frame(f) => f,
            Decoded::Bytes(b) => RelayFrame::decode(&b).map_err(|_| Error::Protocol)?,
        };
        match frame {
            RelayFrame::Error(reason) => Err(Error::Refused(reason)),
            frame => Ok(frame),
        }
    }

    fn expect_auth_ok(&mut self) -> Result<(), Error> {
        match self.recv()? {
            RelayFrame::AuthOk => Ok(()),
            _ => Err(Error::Protocol),
        }
    }

    /// Uses the relay with an access key: signs this connection's transcript.
    pub fn auth(&mut self, key: &AccessKey) -> Result<(), Error> {
        let frame = key
            .auth(&self.nonce, &self.challenge, &self.binding, None)
            .map_err(|_| Error::Protocol)?;
        self.send_frame(&frame)?;
        self.expect_auth_ok()
    }

    /// Redeems an invitation code with a new access key made here (it never leaves the device;
    /// keep it in the keyring). The connection is usable right away.
    pub fn redeem(&mut self, code: &str) -> Result<AccessKey, Error> {
        let key = AccessKey::generate().map_err(|_| Error::Protocol)?;
        let frame = key
            .auth(
                &self.nonce,
                &self.challenge,
                &self.binding,
                Some(code.trim()),
            )
            .map_err(|_| Error::Protocol)?;
        self.send_frame(&frame)?;
        self.expect_auth_ok()?;
        Ok(key)
    }

    /// Registers the address of `key` on this connection: signs this connection's transcript
    /// and the address, with `key` and with the address's takeover guard, which comes from
    /// `own`, this device's own address key at the relay (kept in the keyring; `key` itself for
    /// that address). A stale connection of this device that holds the address loses it to
    /// this one. Returns the address.
    pub fn register(&mut self, key: &AddressKey, own: &AddressKey) -> Result<RelayAddress, Error> {
        let frame = self.registration(key, own)?;
        let RelayFrame::Register { address, .. } = frame else {
            return Err(Error::Protocol);
        };
        self.send_frame(&frame)?;
        match self.recv()? {
            RelayFrame::Registered(a) if a == address => Ok(address),
            _ => Err(Error::Protocol),
        }
    }

    /// The registration [`Client::register`] sends, for this connection only.
    pub fn registration(&self, key: &AddressKey, own: &AddressKey) -> Result<RelayFrame, Error> {
        key.register(Some(own), &self.nonce, &self.challenge, &self.binding)
            .map_err(|_| Error::Protocol)
    }

    pub fn unregister(&mut self, addr: &RelayAddress) -> Result<(), Error> {
        self.send_frame(&RelayFrame::Unregister(*addr))
    }

    /// Passes a sealed link frame from one of our addresses to `to`.
    pub fn send(
        &mut self,
        from: &RelayAddress,
        to: &RelayAddress,
        payload: &[u8],
    ) -> Result<(), Error> {
        self.send_frame(&RelayFrame::Send {
            from: *from,
            to: *to,
            payload: payload.to_vec(),
        })
    }

    pub fn ping(&mut self, n: u64) -> Result<(), Error> {
        self.send_frame(&RelayFrame::Ping(n))
    }

    /// Sends a team request (`body` encoded by the team protocol) and waits for the
    /// [`RelayFrame::TeamReply`] with the same `id`, at most the connection's timeout in all.
    /// Replies to other ids (late answers to requests that timed out) are skipped, pings are
    /// answered; other frames are dropped, so use a connection without registered addresses
    /// for team requests. Leaves the read timeout at [`Options::timeout`].
    pub fn team_request(&mut self, id: u32, body: &[u8]) -> Result<Vec<u8>, Error> {
        if body.len() > MAX_TEAM_BODY_LEN {
            return Err(Error::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "team request too large",
            )));
        }
        self.send_frame(&RelayFrame::Team {
            id,
            body: body.to_vec(),
        })?;
        let deadline = std::time::Instant::now() + self.timeout;
        // Every read below ends by the deadline, also in the middle of a frame.
        self.sock().deadline = Some(deadline);
        let reply = loop {
            if std::time::Instant::now() >= deadline {
                break Err(Error::Io(io::ErrorKind::TimedOut.into()));
            }
            match self.recv() {
                Ok(RelayFrame::TeamReply { id: got, body }) if got == id => break Ok(body),
                Ok(RelayFrame::Ping(n)) => {
                    if let Err(e) = self.send_frame(&RelayFrame::Pong(n)) {
                        break Err(e);
                    }
                }
                Ok(_) => {}
                Err(Error::Io(e))
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => break Err(e),
            }
        };
        // Back to the connection's timeout, whatever came.
        self.sock().deadline = None;
        self.tcp.set_read_timeout(Some(self.timeout))?;
        reply
    }

    /// The TCP stream under TLS and WebSocket.
    fn sock(&mut self) -> &mut Sock {
        let stream = match &mut self.frames {
            Frames::Prefixed(stream, _) => stream,
            Frames::Ws(ws) => ws.get_mut(),
        };
        match stream {
            Stream::Tls(tls) => &mut tls.sock,
            Stream::Plain(sock) => sock,
        }
    }

    /// The relay's public identity key, as its hello showed it (its fingerprint is the pinned
    /// one unless this is a probe). The team log is countersigned with it.
    pub fn identity(&self) -> Option<&patina_link::sign::VerifyingKey> {
        self.identity.as_ref()
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.tcp.set_read_timeout(timeout)
    }

    /// A handle to the connection's socket that can end it from another thread (e.g. a
    /// watchdog at a job's deadline: `shutdown` makes the waiting read fail).
    pub fn shutdown_handle(&self) -> io::Result<TcpStream> {
        self.tcp.try_clone()
    }

    pub fn close(mut self) {
        if let Frames::Ws(ws) = &mut self.frames {
            let _ = ws.close(None);
            let _ = ws.flush();
        }
        let _ = self.tcp.shutdown(std::net::Shutdown::Both);
    }
}

/// A received frame: already decoded (stream) or still bytes (WebSocket).
enum Decoded {
    Frame(RelayFrame),
    Bytes(Vec<u8>),
}

/// How an invitation says to reach the relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InviteMode {
    /// [`Mode::Tls`].
    Tls,
    /// [`Mode::Wss`] with `path`.
    Wss,
    /// [`Mode::Proxy`] with `path` (the caller adds the root certificates).
    Proxy,
}

/// What `patina-relay invite` prints for Patina:
/// `patina-relay://HOST[:PORT][/PATH]?mode=tls|wss|proxy&fp=FINGERPRINT&code=CODE`.
/// Redeeming it pins the fingerprint it carries, so no trust on first use is needed.
#[derive(Clone, PartialEq, Eq)]
pub struct Invitation {
    pub host: String,
    pub port: u16,
    pub path: String,
    pub mode: InviteMode,
    /// In the form of [`identity::fingerprint`].
    pub fingerprint: String,
    /// The one-time code (wiped when dropped).
    pub code: zeroize::Zeroizing<String>,
}

// The one-time code is a secret: never in a debug text.
impl std::fmt::Debug for Invitation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invitation")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("path", &self.path)
            .field("mode", &self.mode)
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl Invitation {
    /// Parses an invitation link; `None` when anything is missing or malformed.
    pub fn parse(text: &str) -> Option<Self> {
        let rest = text.trim().strip_prefix("patina-relay://")?;
        let (location, query) = rest.split_once('?')?;
        let (authority, path) = match location.find('/') {
            Some(i) => (&location[..i], location[i..].to_string()),
            None => (location, "/".to_string()),
        };
        let (mut mode, mut fingerprint, mut code) = (None, None, None);
        for pair in query.split('&') {
            match pair.split_once('=')? {
                ("mode", "tls") => mode = Some(InviteMode::Tls),
                ("mode", "wss") => mode = Some(InviteMode::Wss),
                ("mode", "proxy") => mode = Some(InviteMode::Proxy),
                ("fp", v) => fingerprint = normalize_fingerprint(v),
                ("code", v) => {
                    code =
                        crate::codes::invite_hash(v).map(|_| zeroize::Zeroizing::new(v.to_owned()))
                }
                _ => return None,
            }
        }
        let mode = mode?;
        let default_port = if mode == InviteMode::Proxy { 443 } else { 7443 };
        // An IPv6 address only in brackets: `::1:7443` could be an address or one with a port.
        let (host, port, v6) = match authority.strip_prefix('[') {
            Some(rest) => {
                let (host, after) = rest.split_once(']')?;
                let port = match after {
                    "" => default_port,
                    p => p.strip_prefix(':')?.parse().ok()?,
                };
                (host, port, true)
            }
            None => match authority.split_once(':') {
                Some((host, p)) => (host, p.parse().ok()?, false),
                None => (authority, default_port, false),
            },
        };
        let host_ok = !host.is_empty()
            && host.contains(':') == v6
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b':');
        let path_ok = path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-_.~".contains(&b));
        let (fingerprint, code) = (fingerprint?, code?);
        (host_ok && path_ok && port != 0).then(|| Invitation {
            host: host.to_string(),
            port,
            path,
            mode,
            fingerprint,
            code,
        })
    }
}

/// A fingerprint given as 64 hex digits, with or without colons, in the form of
/// [`identity::fingerprint`].
pub fn normalize_fingerprint(text: &str) -> Option<String> {
    let hex: String = text
        .chars()
        .filter(|c| *c != ':')
        .collect::<String>()
        .to_lowercase();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| {
        (0..16)
            .map(|i| &hex[i * 4..i * 4 + 4])
            .collect::<Vec<_>>()
            .join(":")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dripped_frame_cannot_stretch_a_team_request() {
        // A relay (or a stranger in between) that sends one byte of a frame now and then.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            // A frame of 1000 bytes is announced, then it drips.
            let _ = tcp.write_all(&1000u32.to_be_bytes());
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(50));
                if tcp.write_all(&[0]).is_err() {
                    break;
                }
            }
        });
        let tcp = TcpStream::connect(addr).unwrap();
        let timeout = Duration::from_millis(400);
        tcp.set_read_timeout(Some(timeout)).unwrap();
        let mut client = Client {
            frames: Frames::Prefixed(
                Stream::Plain(Sock {
                    tcp: tcp.try_clone().unwrap(),
                    deadline: None,
                }),
                StreamDecoder::new(),
            ),
            tcp,
            info: Info {
                group: None,
                pq: false,
                bound: false,
                fingerprint: String::new(),
            },
            nonce: [0; 32],
            challenge: [0; 32],
            binding: Vec::new(),
            timeout,
            identity: None,
        };
        let started = std::time::Instant::now();
        let err = client.team_request(1, b"status").unwrap_err();
        let waited = started.elapsed();
        assert!(
            matches!(&err, Error::Io(e) if e.kind() == io::ErrorKind::TimedOut),
            "{err:?}"
        );
        assert!(waited < Duration::from_millis(1500), "{waited:?}");
        // The connection's own timeout is back.
        assert_eq!(client.tcp.read_timeout().unwrap(), Some(timeout));
        drop(client);
        server.join().unwrap();
    }

    #[test]
    fn the_client_offers_only_hybrid_groups_in_every_mode() {
        let roots = Arc::new(rustls::RootCertStore::empty());
        for mode in [
            Mode::Tls,
            Mode::Wss { path: "/r".into() },
            Mode::Proxy {
                path: "/r".into(),
                roots,
            },
        ] {
            let config = client_config(&mode).unwrap();
            let groups = &config.crypto_provider().kx_groups;
            assert!(!groups.is_empty());
            assert!(groups.iter().all(|group| tls::is_pq(group.name())));
        }
    }

    #[test]
    fn invitation_links_parse_strictly() {
        let fp = "ab12".repeat(16);
        let code = "abcd-efgh-ijkm-npqr-stuv-wxyz-2345-6789";
        let link = format!("patina-relay://relay.example.org:7443?mode=tls&fp={fp}&code={code}");
        let inv = Invitation::parse(&link).unwrap();
        assert_eq!(
            (inv.host.as_str(), inv.port, inv.mode.clone()),
            ("relay.example.org", 7443, InviteMode::Tls)
        );
        assert_eq!(inv.fingerprint, normalize_fingerprint(&fp).unwrap());
        assert_eq!(inv.code.as_str(), code);
        assert!(
            !format!("{inv:?}").contains("abcd"),
            "the code in a debug text"
        );
        let proxy = Invitation::parse(&format!(
            "patina-relay://relay.example.org/patina?mode=proxy&fp={fp}&code={code}"
        ))
        .unwrap();
        assert_eq!((proxy.port, proxy.path.as_str()), (443, "/patina"));
        let v6 = Invitation::parse(&format!(
            "patina-relay://[fd00::1]:7000?mode=wss&fp={fp}&code={code}"
        ))
        .unwrap();
        assert_eq!((v6.host.as_str(), v6.port), ("fd00::1", 7000));
        let v6 = Invitation::parse(&format!(
            "patina-relay://[fd00::1]?mode=tls&fp={fp}&code={code}"
        ))
        .unwrap();
        assert_eq!((v6.host.as_str(), v6.port), ("fd00::1", 7443));
        for bad in [
            format!("https://relay?mode=tls&fp={fp}&code={code}"),
            format!("patina-relay://relay?mode=tls&fp=ab12&code={code}"),
            format!("patina-relay://relay?mode=tls&fp={fp}&code=short"),
            format!("patina-relay://relay?mode=udp&fp={fp}&code={code}"),
            format!("patina-relay://re lay?mode=tls&fp={fp}&code={code}"),
            format!("patina-relay://relay;rm?mode=tls&fp={fp}&code={code}"),
            format!("patina-relay://relay?mode=tls&fp={fp}"),
            // IPv6 only in brackets: `::1:7443` could be an address or one with a port.
            format!("patina-relay://fd00::1?mode=tls&fp={fp}&code={code}"),
            format!("patina-relay://::1:7443?mode=tls&fp={fp}&code={code}"),
            format!("patina-relay://[fd00::1]x?mode=tls&fp={fp}&code={code}"),
            format!("patina-relay://[relay]?mode=tls&fp={fp}&code={code}"),
        ] {
            assert_eq!(Invitation::parse(&bad), None, "{bad}");
        }
    }
}
